// SPDX-License-Identifier: MPL-2.0
//! Read-only Tauri bridge for the frozen GPUI Content tab and world data packs.
//!
//! All storage inspection, symlink/reparse-point refusal, bounded scanning and
//! lock handling remain in `carbon-profiles` and `carbon-content`. This module
//! exposes read-only inventory commands only; mutation operations in
//! `carbon-content` (`add_local`, `set_enabled`, `remove`, `verify`) are
//! intentionally not exposed because the frozen GPUI Content tab is read-only.
//!
//! Every command requires the `main` window and a random (v4) profile UUID.
//! No filesystem path, raw OS error, digest, archive member, or unsanitized
//! note subject crosses the IPC boundary.

use crate::Library;
use carbon_content::{ContentError, ContentSnapshot, ContentState as ModState, NoteReason};
use carbon_profiles::{
    ContentCategory, ContentEntryKind, ContentFolder, ContentFolderState, ContentInventory,
    ContentRootState, WorldId,
};
use serde::Serialize;
use std::path::Path;
use tauri::{State, WebviewWindow};
use uuid::{Uuid, Version};

const INVALID_PROFILE_ID: &str = "Invalid profile identity. Reload the profile library.";
const PACKS_READ_ERROR: &str =
    "Resource packs and shader packs could not be read. Refresh content to try again.";
const WORLD_UNAVAILABLE: &str = "This world is unavailable. Refresh the world library.";
const MAX_VISIBLE_MOD_ROWS: usize = 256;
const MAX_LABEL_CHARS: usize = 120;
const MAX_WORLD_DIR_CHARS: usize = 255;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ContentCategoryDto {
    #[serde(rename = "resourcePacks")]
    Resource,
    #[serde(rename = "shaderPacks")]
    Shader,
    #[serde(rename = "dataPacks")]
    Data,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ContentFolderStateDto {
    Listed,
    Empty,
    Missing,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ContentEntryKindDto {
    Directory,
    Zip,
    File,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentEntryDto {
    pub name: String,
    pub kind: ContentEntryKindDto,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentFolderDto {
    pub category: ContentCategoryDto,
    pub label: &'static str,
    pub state: ContentFolderStateDto,
    pub entries: Vec<ContentEntryDto>,
    pub omitted: bool,
    pub scan_limited: bool,
    pub skipped: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ContentRootStateDto {
    Present,
    Missing,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentInventoryDto {
    pub game_root: ContentRootStateDto,
    pub folders: Vec<ContentFolderDto>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModRowDto {
    pub label: String,
    pub status: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModsInventoryDto {
    pub instance_present: bool,
    pub rows: Vec<ModRowDto>,
    pub total_count: usize,
    pub notes: Vec<&'static str>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum ModsReadDto {
    Ready { inventory: ModsInventoryDto },
    Error { message: &'static str },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum PacksReadDto {
    Ready { inventory: ContentInventoryDto },
    Error { message: &'static str },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceContentDto {
    pub profile_id: Uuid,
    pub mods: ModsReadDto,
    pub packs: PacksReadDto,
}

fn ensure_main(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Content commands are only available to the main window.".to_owned());
    }
    Ok(())
}

fn ensure_random_profile_id(profile_id: Uuid) -> Result<(), String> {
    if profile_id.get_version() != Some(Version::Random) {
        return Err(INVALID_PROFILE_ID.to_owned());
    }
    Ok(())
}

fn is_disallowed_format_char(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}

fn sanitize_label(name: &str) -> String {
    name.chars()
        .take(MAX_LABEL_CHARS)
        .map(|ch| {
            if is_disallowed_format_char(ch) {
                '\u{fffd}'
            } else {
                ch
            }
        })
        .collect()
}

fn validate_world_directory(directory: &str) -> Result<(), String> {
    let count = directory.chars().count();
    if count == 0
        || count > MAX_WORLD_DIR_CHARS
        || directory == "."
        || directory == ".."
        || directory.contains(['/', '\\'])
        || directory.chars().any(is_disallowed_format_char)
    {
        return Err(WORLD_UNAVAILABLE.to_owned());
    }
    Ok(())
}

fn mod_inventory_status(state: ModState, enabled: bool) -> String {
    let recorded = if enabled { "Enabled" } else { "Disabled" };
    let issue = match state {
        ModState::Ready => return recorded.to_owned(),
        ModState::Untracked => return "Untracked file".to_owned(),
        ModState::Missing => "Missing file",
        ModState::Damaged => "Size changed",
        ModState::NameConflict => "Name conflict",
        ModState::UnsupportedKind => "Unsupported type",
        ModState::Interrupted => "Change interrupted",
    };
    format!("{recorded}, {issue}")
}

fn mods_error_message(error: &ContentError) -> &'static str {
    match error {
        ContentError::Busy => "Mods are in use. Refresh content when the instance is idle.",
        ContentError::IndexInvalid | ContentError::IndexOversized => {
            "The managed mod index could not be read."
        }
        ContentError::LimitExceeded => "The mod inventory exceeds the supported scan limit.",
        _ => "The mod inventory could not be read. Refresh content to try again.",
    }
}

fn mods_inventory_dto(snapshot: ContentSnapshot) -> ModsInventoryDto {
    let total_count = snapshot.entries.len() + snapshot.untracked.len();
    let tracked = snapshot.entries.into_iter().map(|entry| ModRowDto {
        label: sanitize_label(&entry.filename),
        status: mod_inventory_status(entry.state, entry.enabled),
    });
    let untracked = snapshot.untracked.into_iter().map(|entry| ModRowDto {
        label: sanitize_label(&entry.filename),
        status: "Untracked file".to_owned(),
    });
    let rows = tracked
        .chain(untracked)
        .take(MAX_VISIBLE_MOD_ROWS)
        .collect();

    let mut notes = snapshot
        .notes
        .into_iter()
        .filter(|note| {
            !matches!(
                note.reason,
                NoteReason::InstanceMissing | NoteReason::IndexMissing
            )
        })
        .map(|note| note.message())
        .collect::<Vec<_>>();
    notes.sort_unstable();
    notes.dedup();

    ModsInventoryDto {
        instance_present: snapshot.instance_present,
        rows,
        total_count,
        notes,
    }
}

fn mods_read_dto(result: Result<ContentSnapshot, ContentError>) -> ModsReadDto {
    match result {
        Ok(snapshot) => ModsReadDto::Ready {
            inventory: mods_inventory_dto(snapshot),
        },
        Err(error) => ModsReadDto::Error {
            message: mods_error_message(&error),
        },
    }
}

fn folder_dto(folder: ContentFolder) -> ContentFolderDto {
    let label = folder.category.label();
    let category = match folder.category {
        ContentCategory::ResourcePacks => ContentCategoryDto::Resource,
        ContentCategory::ShaderPacks => ContentCategoryDto::Shader,
        ContentCategory::DataPacks => ContentCategoryDto::Data,
    };
    let state = match folder.state {
        ContentFolderState::Listed => ContentFolderStateDto::Listed,
        ContentFolderState::Empty => ContentFolderStateDto::Empty,
        ContentFolderState::Missing => ContentFolderStateDto::Missing,
        ContentFolderState::Unavailable => ContentFolderStateDto::Unavailable,
    };
    let entries = folder
        .entries
        .into_iter()
        .map(|entry| ContentEntryDto {
            name: sanitize_label(&entry.name),
            kind: match entry.kind {
                ContentEntryKind::Directory => ContentEntryKindDto::Directory,
                ContentEntryKind::Zip => ContentEntryKindDto::Zip,
                ContentEntryKind::File => ContentEntryKindDto::File,
            },
        })
        .collect();
    ContentFolderDto {
        category,
        label,
        state,
        entries,
        omitted: folder.omitted,
        scan_limited: folder.scan_limited,
        skipped: folder.skipped,
    }
}

fn inventory_dto(inventory: ContentInventory) -> ContentInventoryDto {
    let game_root = match inventory.game_root {
        ContentRootState::Present => ContentRootStateDto::Present,
        ContentRootState::Missing => ContentRootStateDto::Missing,
    };
    ContentInventoryDto {
        game_root,
        folders: inventory.folders.into_iter().map(folder_dto).collect(),
    }
}

fn sanitize_world_packs_error(error: &str) -> String {
    if error.is_empty()
        || error.contains(['/', '\\'])
        || error.chars().any(is_disallowed_format_char)
    {
        return WORLD_UNAVAILABLE.to_owned();
    }
    error.to_owned()
}

fn load_instance_content(root: &Path, profile_id: Uuid) -> Result<InstanceContentDto, String> {
    ensure_random_profile_id(profile_id)?;
    let packs_result = carbon_profiles::content_inventory(root, profile_id);
    // Match GPUI `load_content`: only inspect managed mods after the profile's
    // own pack inventory confirms the instance path is valid and readable.
    let mods_result = match &packs_result {
        Ok(_) => carbon_content::inspect(root, profile_id),
        Err(_) => Err(ContentError::NoInstance),
    };
    let packs = match packs_result {
        Ok(inventory) => PacksReadDto::Ready {
            inventory: inventory_dto(inventory),
        },
        Err(_) => PacksReadDto::Error {
            message: PACKS_READ_ERROR,
        },
    };
    Ok(InstanceContentDto {
        profile_id,
        mods: mods_read_dto(mods_result),
        packs,
    })
}

fn load_world_data_packs(
    root: &Path,
    profile_id: Uuid,
    directory: &str,
) -> Result<ContentFolderDto, String> {
    ensure_random_profile_id(profile_id)?;
    validate_world_directory(directory)?;
    let world = WorldId::new(profile_id, directory);
    let folder = carbon_profiles::world_data_packs(root, &world)
        .map_err(|error| sanitize_world_packs_error(&error))?;
    Ok(folder_dto(folder))
}

async fn blocking<T: Send + 'static>(
    interrupted: &'static str,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| interrupted.to_owned())?
}

#[tauri::command]
pub async fn read_instance_content(
    window: WebviewWindow,
    root: State<'_, Library>,
    profile_id: Uuid,
) -> Result<InstanceContentDto, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    blocking("Reading content folders was interrupted.", move || {
        load_instance_content(&path, profile_id)
    })
    .await
}

#[tauri::command]
pub async fn read_world_data_packs(
    window: WebviewWindow,
    root: State<'_, Library>,
    profile_id: Uuid,
    directory: String,
) -> Result<ContentFolderDto, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    blocking("Reading local data packs was interrupted.", move || {
        load_world_data_packs(&path, profile_id, &directory)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn seed_profile(root: &Path) -> Uuid {
        carbon_profiles::seed_review_library(root, false).unwrap();
        carbon_profiles::list(root).unwrap()[0].id
    }

    fn write_save(root: &Path, instance: Uuid, directory: &str) -> std::path::PathBuf {
        let save = root
            .join("instances-v1")
            .join(instance.to_string())
            .join("game/saves")
            .join(directory);
        fs::create_dir_all(&save).unwrap();
        fs::write(save.join("level.dat"), b"synthetic save marker").unwrap();
        save
    }

    #[cfg(unix)]
    fn link_directory(target: &Path, link: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }

    #[cfg(windows)]
    fn link_directory(target: &Path, link: &Path) -> bool {
        use std::process::{Command, Stdio};
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return true;
        }
        Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    #[test]
    fn mod_inventory_reports_recorded_state_alongside_reconciliation() {
        for (state, issue) in [
            (ModState::Missing, "Missing file"),
            (ModState::Damaged, "Size changed"),
            (ModState::NameConflict, "Name conflict"),
            (ModState::UnsupportedKind, "Unsupported type"),
            (ModState::Interrupted, "Change interrupted"),
        ] {
            assert_eq!(
                mod_inventory_status(state, true),
                format!("Enabled, {issue}")
            );
            assert_eq!(
                mod_inventory_status(state, false),
                format!("Disabled, {issue}")
            );
        }
        assert_eq!(mod_inventory_status(ModState::Ready, true), "Enabled");
        assert_eq!(mod_inventory_status(ModState::Ready, false), "Disabled");
        assert_eq!(
            mod_inventory_status(ModState::Untracked, false),
            "Untracked file"
        );
    }

    #[test]
    fn mods_error_messages_never_leak_io_paths() {
        assert_eq!(
            mods_error_message(&ContentError::Busy),
            "Mods are in use. Refresh content when the instance is idle."
        );
        assert_eq!(
            mods_error_message(&ContentError::IndexInvalid),
            "The managed mod index could not be read."
        );
        assert_eq!(
            mods_error_message(&ContentError::IndexOversized),
            "The managed mod index could not be read."
        );
        assert_eq!(
            mods_error_message(&ContentError::LimitExceeded),
            "The mod inventory exceeds the supported scan limit."
        );
        let io_error = ContentError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "/secret/private/path/mods/mod.jar",
        ));
        let message = mods_error_message(&io_error);
        assert_eq!(
            message,
            "The mod inventory could not be read. Refresh content to try again."
        );
        assert!(!message.contains("secret"));
    }

    #[test]
    fn sanitize_label_replaces_controls_bidi_marks_and_bounds_length() {
        let raw = format!("mod\u{202e}txt\n\0\u{2066}{}", "a".repeat(200));
        let clean = sanitize_label(&raw);
        assert_eq!(clean.chars().count(), MAX_LABEL_CHARS);
        assert!(clean.starts_with("mod\u{fffd}txt\u{fffd}\u{fffd}\u{fffd}"));
        assert!(!clean.chars().any(is_disallowed_format_char));
    }

    #[test]
    fn mods_dto_filters_expected_notes_dedups_omits_subjects_and_caps_rows() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let id = seed_profile(&root);
        let instance = root.join("instances-v1").join(id.to_string());
        let mods = instance.join("game/mods");
        let disabled = instance.join("content-disabled");
        fs::create_dir_all(&mods).unwrap();
        fs::create_dir_all(&disabled).unwrap();
        fs::write(mods.join("mod-000.jar"), b"0123456789ab").unwrap();
        fs::write(disabled.join("mod-001.jar"), b"0123456789ab").unwrap();
        fs::write(mods.join("extra.jar"), b"extra").unwrap();

        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.jar"), b"outside").unwrap();
        let has_link = link_directory(outside.path(), &mods.join("outside-link-secret"));

        let entries: Vec<serde_json::Value> = (0..260)
            .map(|n| {
                serde_json::json!({
                    "filename": format!("mod-{n:03}.jar"),
                    "kind": "mod",
                    "size": 12,
                    "sha1": format!("{n:040x}"),
                    "sha512": format!("{:0128x}", n % 2),
                    "source": { "kind": "local" },
                    "enabled": n % 2 == 0,
                    "installedAt": 1
                })
            })
            .collect();
        let index = serde_json::json!({
            "format": 1,
            "generation": 1,
            "entries": entries
        });
        fs::write(
            instance.join("content-index.json"),
            serde_json::to_vec(&index).unwrap(),
        )
        .unwrap();

        let snapshot = carbon_content::inspect(&root, id).unwrap();
        let dto = mods_inventory_dto(snapshot);
        assert_eq!(dto.total_count, 261);
        assert_eq!(dto.rows.len(), MAX_VISIBLE_MOD_ROWS);
        assert_eq!(dto.rows[0].status, "Enabled");
        assert_eq!(dto.rows[1].status, "Disabled");
        assert_eq!(dto.rows[2].status, "Enabled, Missing file");
        assert!(dto
            .notes
            .contains(&"Another managed file has identical contents."));
        assert_eq!(
            dto.notes
                .iter()
                .filter(|note| **note == "Another managed file has identical contents.")
                .count(),
            1
        );
        if has_link {
            assert!(dto.notes.contains(
                &"A symlink or reparse point was ignored; only ordinary files are managed."
            ));
        }
        let wire = serde_json::to_string(&dto).unwrap();
        assert!(!wire.contains("content-index.json"));
        assert!(!wire.contains("content-disabled"));
        assert!(!wire.contains("outside-link-secret"));
        assert!(!wire.contains(&root.to_string_lossy().into_owned()));
    }

    #[test]
    fn instance_content_refuses_invalid_profile_ids_and_uninitialized_root() {
        let temp = tempfile::tempdir().unwrap();
        let uninitialized = temp.path().join("missing-root");
        for bad_id in [Uuid::nil(), Uuid::from_u128(42)] {
            assert_eq!(
                load_instance_content(&uninitialized, bad_id).unwrap_err(),
                INVALID_PROFILE_ID
            );
            assert_eq!(
                load_world_data_packs(&uninitialized, bad_id, "Valley").unwrap_err(),
                INVALID_PROFILE_ID
            );
        }

        let id = Uuid::new_v4();
        let missing = load_instance_content(&uninitialized, id).unwrap();
        assert_eq!(missing.profile_id, id);
        assert_eq!(
            missing.packs,
            PacksReadDto::Error {
                message: PACKS_READ_ERROR
            }
        );
        assert_eq!(
            missing.mods,
            ModsReadDto::Error {
                message: "The mod inventory could not be read. Refresh content to try again."
            }
        );
        assert!(!uninitialized.exists(), "read must not initialize a root");
    }

    #[test]
    fn instance_content_is_read_only_lists_mods_and_packs_and_isolates_index_error() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let id = seed_profile(&root);

        // Missing game folder reports missing root cleanly without creating it.
        let initial = load_instance_content(&root, id).unwrap();
        assert!(!root.join("instances-v1").exists());
        match &initial.packs {
            PacksReadDto::Ready { inventory } => {
                assert_eq!(inventory.game_root, ContentRootStateDto::Missing);
                assert_eq!(inventory.folders.len(), 2);
                assert_eq!(inventory.folders[0].state, ContentFolderStateDto::Missing);
                assert_eq!(inventory.folders[1].state, ContentFolderStateDto::Missing);
            }
            PacksReadDto::Error { .. } => panic!("expected ready missing-root packs"),
        }
        match &initial.mods {
            ModsReadDto::Ready { inventory } => {
                assert!(!inventory.instance_present);
                assert!(inventory.rows.is_empty());
                assert_eq!(inventory.total_count, 0);
                assert!(inventory.notes.is_empty());
            }
            ModsReadDto::Error { .. } => panic!("expected empty ready mods"),
        }

        // Populate files without any sidecar or lock.
        let instance = root.join("instances-v1").join(id.to_string());
        let game = instance.join("game");
        fs::create_dir_all(game.join("mods")).unwrap();
        fs::create_dir_all(game.join("resourcepacks/Custom")).unwrap();
        fs::create_dir_all(game.join("shaderpacks")).unwrap();
        fs::write(game.join("mods/alpha.jar"), b"inert-jar").unwrap();
        fs::write(game.join("resourcepacks/Forest.zip"), b"inert-zip").unwrap();
        fs::write(game.join("resourcepacks/Notes.txt"), b"notes").unwrap();
        fs::write(game.join("shaderpacks/Soft.ZIP"), b"inert-shader").unwrap();

        let populated = load_instance_content(&root, id).unwrap();
        assert!(!instance.join("content-index.json").exists());
        assert!(!instance.join("view.lock").exists());
        match &populated.mods {
            ModsReadDto::Ready { inventory } => {
                assert!(inventory.instance_present);
                assert_eq!(inventory.total_count, 1);
                assert_eq!(
                    inventory.rows,
                    vec![ModRowDto {
                        label: "alpha.jar".to_owned(),
                        status: "Untracked file".to_owned(),
                    }]
                );
            }
            ModsReadDto::Error { .. } => panic!("expected ready mods with untracked jar"),
        }
        match &populated.packs {
            PacksReadDto::Ready { inventory } => {
                assert_eq!(inventory.game_root, ContentRootStateDto::Present);
                assert_eq!(inventory.folders[0].category, ContentCategoryDto::Resource);
                assert_eq!(inventory.folders[0].entries.len(), 3);
                assert_eq!(inventory.folders[1].category, ContentCategoryDto::Shader);
                assert_eq!(inventory.folders[1].entries.len(), 1);
            }
            PacksReadDto::Error { .. } => panic!("expected ready packs"),
        }

        // Corrupt mod index fails mods only while packs remain readable.
        fs::write(instance.join("content-index.json"), b"not-valid-json").unwrap();
        let partial = load_instance_content(&root, id).unwrap();
        assert_eq!(
            partial.mods,
            ModsReadDto::Error {
                message: "The managed mod index could not be read."
            }
        );
        assert!(matches!(partial.packs, PacksReadDto::Ready { .. }));

        let wire = serde_json::to_string(&partial).unwrap();
        assert!(!wire.contains(&root.to_string_lossy().into_owned()));
        assert!(!wire.contains("instances-v1"));
    }

    #[test]
    fn world_data_packs_validates_inputs_distinguishes_instances_and_stays_read_only() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        carbon_profiles::seed_review_library(&root, true).unwrap();
        let profiles = carbon_profiles::list(&root).unwrap();
        let (first, second) = (profiles[0].id, profiles[1].id);

        for invalid in [
            "",
            ".",
            "..",
            "../Valley",
            "a/b",
            "a\\b",
            "bad\0name",
            "bad\u{202e}name",
            &"x".repeat(MAX_WORLD_DIR_CHARS + 1),
        ] {
            assert_eq!(
                load_world_data_packs(&root, first, invalid).unwrap_err(),
                WORLD_UNAVAILABLE
            );
        }

        let first_save = write_save(&root, first, "Valley");
        let second_save = write_save(&root, second, "Valley");

        let missing = load_world_data_packs(&root, first, "Valley").unwrap();
        assert_eq!(missing.category, ContentCategoryDto::Data);
        assert_eq!(missing.label, "Data packs");
        assert_eq!(missing.state, ContentFolderStateDto::Missing);
        assert!(!first_save.join("datapacks").exists());

        fs::create_dir(first_save.join("datapacks")).unwrap();
        assert_eq!(
            load_world_data_packs(&root, first, "Valley").unwrap().state,
            ContentFolderStateDto::Empty
        );

        fs::write(first_save.join("datapacks/rivers.zip"), b"inert").unwrap();
        fs::create_dir(first_save.join("datapacks/local-pack")).unwrap();
        fs::create_dir(second_save.join("datapacks")).unwrap();
        fs::write(second_save.join("datapacks/sand.zip"), b"inert").unwrap();

        let first_listed = load_world_data_packs(&root, first, "Valley").unwrap();
        assert_eq!(first_listed.state, ContentFolderStateDto::Listed);
        assert_eq!(first_listed.entries.len(), 2);
        assert_eq!(
            first_listed.entries[0],
            ContentEntryDto {
                name: "local-pack".to_owned(),
                kind: ContentEntryKindDto::Directory,
            }
        );
        assert_eq!(
            first_listed.entries[1],
            ContentEntryDto {
                name: "rivers.zip".to_owned(),
                kind: ContentEntryKindDto::Zip,
            }
        );
        let second_listed = load_world_data_packs(&root, second, "Valley").unwrap();
        assert_eq!(second_listed.entries.len(), 1);
        assert_eq!(second_listed.entries[0].name, "sand.zip");

        let wire = serde_json::to_string(&first_listed).unwrap();
        assert!(!wire.contains(&root.to_string_lossy().into_owned()));
        assert!(!wire.contains("instances-v1"));

        // Over-limit world data packs report truncation and cap entries at 256.
        let many_save = write_save(&root, first, "Crowded");
        let many_packs = many_save.join("datapacks");
        fs::create_dir(&many_packs).unwrap();
        for n in 0..260 {
            fs::write(many_packs.join(format!("pack-{n:03}.zip")), []).unwrap();
        }
        let limited = load_world_data_packs(&root, first, "Crowded").unwrap();
        assert!(limited.omitted && limited.scan_limited);
        assert_eq!(limited.entries.len(), 256);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn linked_instance_or_datapacks_directory_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let id = seed_profile(&root);
        fs::create_dir_all(outside.path().join("game/resourcepacks")).unwrap();
        fs::write(
            outside.path().join("game/resourcepacks/Outside.zip"),
            b"outside",
        )
        .unwrap();

        let instance = root.join("instances-v1").join(id.to_string());
        fs::create_dir_all(instance.parent().unwrap()).unwrap();
        if !link_directory(outside.path(), &instance) {
            return;
        }
        let linked = load_instance_content(&root, id).unwrap();
        assert!(matches!(linked.packs, PacksReadDto::Error { .. }));
        assert!(matches!(linked.mods, ModsReadDto::Error { .. }));
        let wire = serde_json::to_string(&linked).unwrap();
        assert!(!wire.contains("Outside.zip"));

        // Fresh unlinked profile with a linked datapacks folder.
        let clean_temp = tempfile::tempdir().unwrap();
        let clean_root = clean_temp.path().join("library");
        let clean_id = seed_profile(&clean_root);
        let save = write_save(&clean_root, clean_id, "Valley");
        let packs = save.join("datapacks");
        if !link_directory(&outside.path().join("game/resourcepacks"), &packs) {
            return;
        }
        let folder = load_world_data_packs(&clean_root, clean_id, "Valley").unwrap();
        assert_eq!(folder.state, ContentFolderStateDto::Unavailable);
        assert!(folder.entries.is_empty());
    }
}
