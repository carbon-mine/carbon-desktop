// SPDX-License-Identifier: MPL-2.0
//! Tauri bridge for the frozen GPUI profile icon picker and rendering support.
//!
//! All icon catalog lookup, automatic fallback selection, validation, locking,
//! linked-directory refusal, and atomic persistence stay inside
//! `carbon_profiles::icons`. Commands accept only a validated random profile
//! UUID and bounded built-in icon identifiers; no filesystem path, URL, or
//! custom image payload crosses the IPC boundary.

use crate::Library;
use carbon_profiles::{
    icons::{catalog, displayed, set_icon, IconDraft, InstanceIcon},
    Profile,
};
use serde::Serialize;
use std::path::Path;
use tauri::{State, WebviewWindow};
use uuid::{Uuid, Version};

const INVALID_PROFILE_ID: &str = "Invalid profile identity. Reload the profile library.";
const MISSING_PROFILE: &str = "This personal profile is unavailable. Reload the profile library.";
const INVALID_ICON_CHOICE: &str = "Choose an icon from the built-in collection.";
const STALE_ICON_CHOICE: &str =
    "This instance’s icon changed in another window. Reopen the picker to use the latest choice.";
const UNAVAILABLE_ASSET: &str = "The built-in icon asset is unavailable.";
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const MAX_ICON_ID_BYTES: usize = 128;
const MAX_ICON_PNG_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileIconDto {
    pub profile_id: Uuid,
    /// Exact persisted preference (`None` when automatic selection applies).
    pub saved_icon_id: Option<String>,
    /// True when `saved_icon_id` is not present in this build's icon catalog.
    pub unavailable_choice: bool,
    /// Resolved built-in icon ID currently displayed for the profile.
    pub icon_id: &'static str,
    pub label: &'static str,
    /// Validated `data:image/png;base64,...` URL from the embedded catalog.
    pub data_url: String,
    /// Automatic fallback ID when `saved_icon_id` is `None`.
    pub automatic_id: &'static str,
    pub automatic_label: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IconChoiceDto {
    pub id: &'static str,
    pub label: &'static str,
    pub data_url: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IconPickerSnapshot {
    pub profile: ProfileIconDto,
    pub choices: Vec<IconChoiceDto>,
}

fn ensure_main(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Profile icon commands are only available to the main window.".to_owned());
    }
    Ok(())
}

fn ensure_random_profile_id(profile_id: Uuid) -> Result<(), String> {
    if profile_id.get_version() != Some(Version::Random) {
        return Err(INVALID_PROFILE_ID.to_owned());
    }
    Ok(())
}

fn validate_icon_input(value: Option<&str>, message: &'static str) -> Result<(), String> {
    if let Some(id) = value {
        if id.len() > MAX_ICON_ID_BYTES || id.chars().any(char::is_control) {
            return Err(message.to_owned());
        }
    }
    Ok(())
}

fn encode_base64_into(bytes: &[u8], out: &mut String) {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode_string(bytes, out);
}

fn png_data_url(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() < 33 || bytes.len() > MAX_ICON_PNG_BYTES || !bytes.starts_with(PNG_SIGNATURE) {
        return Err(UNAVAILABLE_ASSET.to_owned());
    }
    let mut out = String::with_capacity(22 + bytes.len().div_ceil(3) * 4);
    out.push_str("data:image/png;base64,");
    encode_base64_into(bytes, &mut out);
    Ok(out)
}

fn automatic_icon(profile: &Profile) -> &'static InstanceIcon {
    let mut draft = IconDraft::new(profile);
    draft.choose(0);
    draft.preview()
}

fn profile_icon_dto(profile: &Profile) -> Result<ProfileIconDto, String> {
    let draft = IconDraft::new(profile);
    let shown = displayed(profile);
    let auto = automatic_icon(profile);
    Ok(ProfileIconDto {
        profile_id: profile.id,
        saved_icon_id: profile.icon_id.clone(),
        unavailable_choice: draft.unavailable_choice(),
        icon_id: shown.id,
        label: shown.label,
        data_url: png_data_url(shown.png)?,
        automatic_id: auto.id,
        automatic_label: auto.label,
    })
}

fn catalog_dtos() -> Result<Vec<IconChoiceDto>, String> {
    catalog()
        .iter()
        .map(|icon| {
            Ok(IconChoiceDto {
                id: icon.id,
                label: icon.label,
                data_url: png_data_url(icon.png)?,
            })
        })
        .collect()
}

async fn blocking<T: Send + 'static>(
    interrupted: &'static str,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| interrupted.to_owned())?
}

fn load_profile_icon(root: &Path, profile_id: Uuid) -> Result<ProfileIconDto, String> {
    ensure_random_profile_id(profile_id)?;
    let profile = carbon_profiles::existing_profile(root, profile_id)?
        .ok_or_else(|| MISSING_PROFILE.to_owned())?;
    profile_icon_dto(&profile)
}

fn load_icon_picker(root: &Path, profile_id: Uuid) -> Result<IconPickerSnapshot, String> {
    let profile = load_profile_icon(root, profile_id)?;
    let choices = catalog_dtos()?;
    Ok(IconPickerSnapshot { profile, choices })
}

fn save_icon(
    root: &Path,
    profile_id: Uuid,
    expected_icon_id: Option<&str>,
    choice: Option<&str>,
) -> Result<ProfileIconDto, String> {
    ensure_random_profile_id(profile_id)?;
    validate_icon_input(expected_icon_id, STALE_ICON_CHOICE)?;
    validate_icon_input(choice, INVALID_ICON_CHOICE)?;
    if carbon_profiles::existing_profile(root, profile_id)?.is_none() {
        return Err(MISSING_PROFILE.to_owned());
    }
    let saved = set_icon(root, profile_id, expected_icon_id, choice)?;
    profile_icon_dto(&saved)
}

#[tauri::command]
pub async fn read_profile_icon(
    window: WebviewWindow,
    root: State<'_, Library>,
    profile_id: Uuid,
) -> Result<ProfileIconDto, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    blocking("Reading the instance icon was interrupted.", move || {
        load_profile_icon(&path, profile_id)
    })
    .await
}

#[tauri::command]
pub async fn read_profile_icon_picker(
    window: WebviewWindow,
    root: State<'_, Library>,
    profile_id: Uuid,
) -> Result<IconPickerSnapshot, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    blocking("Opening the icon picker was interrupted.", move || {
        load_icon_picker(&path, profile_id)
    })
    .await
}

#[tauri::command]
pub async fn save_profile_icon(
    window: WebviewWindow,
    root: State<'_, Library>,
    profile_id: Uuid,
    expected_icon_id: Option<String>,
    choice: Option<String>,
) -> Result<ProfileIconDto, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    blocking("Saving the instance icon was interrupted.", move || {
        save_icon(
            &path,
            profile_id,
            expected_icon_id.as_deref(),
            choice.as_deref(),
        )
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_profiles::{list, ImportedPack, ProfileAction, ServerAddress, VanillaVersion};
    use std::{collections::HashSet, fs};

    fn create_profile(root: &Path, name: &str) -> Profile {
        carbon_profiles::change(
            root,
            ProfileAction::Create {
                name: name.to_owned(),
                version: VanillaVersion::Release26_3,
                memory_mib: 2048,
                window_width: 1280,
                window_height: 720,
            },
        )
        .unwrap()
        .into_iter()
        .find(|profile| profile.name == name)
        .unwrap()
    }

    fn write_icon_id(root: &Path, id: Uuid, value: Option<&str>) {
        let path = root.join("personal").join("profiles.json");
        let mut json: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let wanted = id.to_string();
        let profile = json["profiles"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|profile| profile["id"].as_str() == Some(wanted.as_str()))
            .expect("profile row");
        match value {
            Some(icon) => profile["iconId"] = serde_json::Value::String(icon.into()),
            None => {
                profile.as_object_mut().unwrap().remove("iconId");
            }
        }
        fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    }

    #[cfg(unix)]
    fn link_directory(target: &Path, link: &Path) {
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    #[cfg(windows)]
    fn link_directory(target: &Path, link: &Path) {
        use std::process::{Command, Stdio};
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return;
        }
        let status = Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("run mklink for the reparse-point fixture");
        assert!(status.success(), "create a directory junction fixture");
    }

    #[cfg(not(any(unix, windows)))]
    fn link_directory(_target: &Path, _link: &Path) {
        panic!("linked-directory fixture is unsupported on this platform");
    }

    #[test]
    fn base64_matches_rfc4648_vectors() {
        for (input, expected) in [
            (b"".as_slice(), ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg=="),
            (b"fooba", "Zm9vYmE="),
            (b"foobar", "Zm9vYmFy"),
        ] {
            let mut out = String::new();
            encode_base64_into(input, &mut out);
            assert_eq!(out, expected);
        }
    }

    #[test]
    fn png_data_url_refuses_non_png_or_oversized_bytes() {
        assert_eq!(png_data_url(b"not-a-png").unwrap_err(), UNAVAILABLE_ASSET);
        let mut oversized = PNG_SIGNATURE.to_vec();
        oversized.resize(MAX_ICON_PNG_BYTES + 1, 0);
        assert_eq!(png_data_url(&oversized).unwrap_err(), UNAVAILABLE_ASSET);
    }

    #[test]
    fn catalog_data_urls_cover_all_builtin_icons_with_unique_ids() {
        let items = catalog_dtos().unwrap();
        assert_eq!(items.len(), 16);
        let mut ids = HashSet::new();
        for item in &items {
            assert!(ids.insert(item.id), "duplicate icon id {}", item.id);
            assert!(item.data_url.starts_with("data:image/png;base64,"));
            assert!(item.data_url.len() <= 22 + MAX_ICON_PNG_BYTES.div_ceil(3) * 4);
        }
    }

    #[test]
    fn reads_are_read_only_and_follow_automatic_icon_rules() {
        let temp = tempfile::tempdir().unwrap();
        let uninitialized = temp.path().join("uninitialized");
        assert_eq!(
            load_profile_icon(&uninitialized, Uuid::new_v4()).unwrap_err(),
            MISSING_PROFILE
        );
        assert!(!uninitialized.exists(), "read must not initialize a root");

        let root = temp.path().join("library");
        let vanilla = create_profile(&root, "Meadow");
        let dto = load_profile_icon(&root, vanilla.id).unwrap();
        assert_eq!(dto.icon_id, "block");
        assert_eq!(dto.automatic_id, "block");
        assert_eq!(dto.saved_icon_id, None);
        assert!(!dto.unavailable_choice);
        assert!(dto.data_url.starts_with("data:image/png;base64,"));

        let wire = serde_json::to_value(&dto).unwrap();
        assert_eq!(wire["profileId"], vanilla.id.to_string());
        assert_eq!(wire["iconId"], "block");
        assert_eq!(wire["savedIconId"], serde_json::Value::Null);
        assert_eq!(wire["unavailableChoice"], false);
        assert_eq!(wire["automaticId"], "block");
        assert!(wire["dataUrl"].is_string());

        let packed = carbon_profiles::import_instance(
            &root,
            Uuid::new_v4(),
            VanillaVersion::Release1_21_1,
            ImportedPack {
                name: "Pack".to_owned(),
                loader: None,
                pending_files: 0,
            },
            |_| Ok(()),
        )
        .unwrap();
        let packed_dto = load_profile_icon(&root, packed.id).unwrap();
        assert_eq!(packed_dto.icon_id, "pack");
        assert_eq!(packed_dto.automatic_id, "pack");

        carbon_profiles::set_server_address(
            &root,
            packed.id,
            None,
            Some(ServerAddress::parse("play.example.org").unwrap()),
        )
        .unwrap();
        let picker = load_icon_picker(&root, packed.id).unwrap();
        assert_eq!(picker.profile.icon_id, "beacon");
        assert_eq!(picker.profile.automatic_id, "beacon");
        assert_eq!(picker.choices.len(), 16);
    }

    #[test]
    fn save_icon_refuses_missing_or_uninitialized_root_without_creating_files() {
        let temp = tempfile::tempdir().unwrap();
        let id = Uuid::new_v4();

        let missing = temp.path().join("missing-root");
        assert_eq!(
            load_profile_icon(&missing, id).unwrap_err(),
            MISSING_PROFILE
        );
        assert_eq!(load_icon_picker(&missing, id).unwrap_err(), MISSING_PROFILE);
        assert_eq!(
            save_icon(&missing, id, None, Some("fox")).unwrap_err(),
            MISSING_PROFILE
        );
        assert!(
            !missing.exists(),
            "save_icon must not create a missing root"
        );

        let uninitialized = temp.path().join("uninitialized-root");
        fs::create_dir(&uninitialized).unwrap();
        assert_eq!(
            save_icon(&uninitialized, id, None, Some("fox")).unwrap_err(),
            MISSING_PROFILE
        );
        assert_eq!(
            fs::read_dir(&uninitialized).unwrap().count(),
            0,
            "save_icon must not initialize an uninitialized root"
        );
    }

    #[test]
    fn save_icon_sets_replaces_resets_and_survives_reopen() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let profile = create_profile(&root, "Coast");

        let fox = save_icon(&root, profile.id, None, Some("fox")).unwrap();
        assert_eq!(fox.saved_icon_id.as_deref(), Some("fox"));
        assert_eq!(fox.icon_id, "fox");
        assert!(!fox.unavailable_choice);

        let same = save_icon(&root, profile.id, Some("fox"), Some("fox")).unwrap();
        assert_eq!(same, fox);

        let pine = save_icon(&root, profile.id, Some("fox"), Some("pine")).unwrap();
        assert_eq!(pine.saved_icon_id.as_deref(), Some("pine"));
        assert_eq!(pine.icon_id, "pine");

        let cleared = save_icon(&root, profile.id, Some("pine"), None).unwrap();
        assert_eq!(cleared.saved_icon_id, None);
        assert_eq!(cleared.icon_id, "block");
        assert_eq!(list(&root).unwrap()[0].icon_id, None);
    }

    #[test]
    fn save_icon_refuses_invalid_ids_paths_and_bounded_input_violations() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let profile = create_profile(&root, "Guarded");
        let index_path = root.join("personal/profiles.json");
        let before = fs::read(&index_path).unwrap();

        for invalid_id in [Uuid::nil(), Uuid::from_u128(7)] {
            assert_eq!(
                load_profile_icon(&root, invalid_id).unwrap_err(),
                INVALID_PROFILE_ID
            );
            assert_eq!(
                save_icon(&root, invalid_id, None, Some("fox")).unwrap_err(),
                INVALID_PROFILE_ID
            );
        }

        assert_eq!(
            load_profile_icon(&root, Uuid::new_v4()).unwrap_err(),
            MISSING_PROFILE
        );
        assert!(save_icon(&root, Uuid::new_v4(), None, Some("fox"))
            .unwrap_err()
            .contains("unavailable"));

        let oversized = "a".repeat(MAX_ICON_ID_BYTES + 1);
        for choice in [
            "",
            "future-icon",
            "block.png",
            "../block",
            "..\\block",
            "instances/block",
            "C:\\icon.png",
            "Block",
            " fox",
            "fox ",
            "bad\0id",
            oversized.as_str(),
        ] {
            assert_eq!(
                save_icon(&root, profile.id, None, Some(choice)).unwrap_err(),
                INVALID_ICON_CHOICE,
                "{choice:?}"
            );
        }

        assert_eq!(
            save_icon(&root, profile.id, Some(oversized.as_str()), Some("fox")).unwrap_err(),
            STALE_ICON_CHOICE
        );
        assert_eq!(
            save_icon(&root, profile.id, Some("bad\nid"), Some("fox")).unwrap_err(),
            STALE_ICON_CHOICE
        );
        assert_eq!(fs::read(&index_path).unwrap(), before);
    }

    #[test]
    fn save_icon_checks_concurrency_and_preserves_unknown_future_icon() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let profile = create_profile(&root, "Future");
        write_icon_id(&root, profile.id, Some("future-icon"));

        let read = load_profile_icon(&root, profile.id).unwrap();
        assert_eq!(read.saved_icon_id.as_deref(), Some("future-icon"));
        assert!(read.unavailable_choice);
        assert_eq!(read.icon_id, "block");

        let conflict = save_icon(&root, profile.id, None, Some("../block")).unwrap_err();
        assert_eq!(conflict, STALE_ICON_CHOICE);

        let preserved =
            save_icon(&root, profile.id, Some("future-icon"), Some("future-icon")).unwrap();
        assert_eq!(preserved.saved_icon_id.as_deref(), Some("future-icon"));
        assert!(preserved.unavailable_choice);

        let reset = save_icon(&root, profile.id, Some("future-icon"), None).unwrap();
        assert_eq!(reset.saved_icon_id, None);
        assert!(!reset.unavailable_choice);
        assert_eq!(reset.icon_id, "block");
    }

    #[test]
    fn linked_library_root_is_refused_for_read_and_write() {
        let outside = tempfile::tempdir().unwrap();
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("library");
        link_directory(outside.path(), &root);

        assert!(load_profile_icon(&root, Uuid::new_v4())
            .unwrap_err()
            .contains("Linked directories are refused"));
        assert!(save_icon(&root, Uuid::new_v4(), None, Some("fox"))
            .unwrap_err()
            .contains("Linked directories are refused"));
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    }
}
