// SPDX-License-Identifier: MPL-2.0
//! Tauri bridge for GPUI's instance server binding editor (`view.rs::server_details`,
//! `main.rs::server_editor`/`copy_server`, and `popup.rs::Kind::Server`).
//!
//! This surface manages only `Profile.server_address` in `personal/profiles.json`
//! and is distinct from local saved destinations (`target_editor.rs` /
//! `personal/targets-<id>.json`). All address normalization, validation, locking,
//! linked-directory refusal, and compare-and-swap checks stay inside
//! `carbon_profiles`. Every command validates the invoking main window and a
//! random (v4) profile identity, performs no DNS or network requests, and accepts
//! or returns no filesystem paths.

use crate::Library;
use carbon_profiles::{
    existing_profile, set_server_address, Profile, ServerAddress, ServerJoinReadiness,
};
use serde::Serialize;
use std::path::Path;
use tauri::{State, WebviewWindow};
use uuid::{Uuid, Version};

const MAIN_WINDOW_ONLY: &str = "Server binding commands are only available to the main window.";
const INVALID_PROFILE_ID: &str = "Invalid profile identity. Reload the profile library.";
const MISSING_PROFILE: &str = "This personal profile is unavailable. Reload the profile library.";
const STALE_SERVER_ADDRESS: &str =
    "The server address changed in another window. Reload this instance and try again.";
const COPY_CHANGED: &str = "The server address changed. Review the updated address before copying.";
const COPY_REMOVED: &str = "The server address was removed in another window.";
const INTERRUPTED_READ: &str = "Reading the server binding was interrupted.";
const INTERRUPTED_SAVE: &str = "Saving the server address was interrupted.";
const INTERRUPTED_COPY: &str = "Verifying the server address was interrupted.";

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerBindingDto {
    pub profile_id: Uuid,
    pub server_address: Option<String>,
    pub pack_summary: Option<String>,
    pub readiness: ServerJoinReadiness,
    pub readiness_message: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerBindingMutationDto {
    pub binding: ServerBindingDto,
    pub changed: bool,
    pub message: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerAddressCopyDto {
    pub address: String,
}

fn ensure_main_label(label: &str) -> Result<(), String> {
    if label != "main" {
        return Err(MAIN_WINDOW_ONLY.to_owned());
    }
    Ok(())
}

fn ensure_main(window: &WebviewWindow) -> Result<(), String> {
    ensure_main_label(window.label())
}

fn ensure_random_profile_id(profile_id: Uuid) -> Result<(), String> {
    if profile_id.get_version() != Some(Version::Random) {
        return Err(INVALID_PROFILE_ID.to_owned());
    }
    Ok(())
}

async fn blocking<T: Send + 'static>(
    interrupted: &'static str,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| interrupted.to_owned())?
}

fn pack_summary(profile: &Profile) -> Option<String> {
    profile.server_address.as_ref()?;
    Some(profile.imported_pack.as_ref().map_or_else(
        || format!("Local pack: Vanilla {}", profile.version.id()),
        |pack| {
            format!(
                "Local pack: {} · Minecraft {}{} · {} pending file{}",
                pack.name,
                profile.version.id(),
                pack.loader
                    .as_ref()
                    .map_or_else(String::new, |loader| format!(" · {loader}")),
                pack.pending_files,
                if pack.pending_files == 1 { "" } else { "s" },
            )
        },
    ))
}

fn to_binding_dto(profile: &Profile) -> ServerBindingDto {
    let readiness = profile.server_join_readiness();
    ServerBindingDto {
        profile_id: profile.id,
        server_address: profile.server_address.as_ref().map(ToString::to_string),
        pack_summary: pack_summary(profile),
        readiness,
        readiness_message: readiness.message(),
    }
}

fn load_server_binding(root: &Path, profile_id: Uuid) -> Result<ServerBindingDto, String> {
    ensure_random_profile_id(profile_id)?;
    let profile = existing_profile(root, profile_id)?.ok_or_else(|| MISSING_PROFILE.to_owned())?;
    Ok(to_binding_dto(&profile))
}

fn save_server_binding_impl(
    root: &Path,
    profile_id: Uuid,
    expected_address: Option<&str>,
    address: &str,
) -> Result<ServerBindingMutationDto, String> {
    ensure_random_profile_id(profile_id)?;
    let expected = match expected_address {
        None => None,
        Some(raw) => Some(ServerAddress::parse(raw).map_err(|_| STALE_SERVER_ADDRESS.to_owned())?),
    };
    let next_address = ServerAddress::parse_optional(address)?;
    if existing_profile(root, profile_id)?.is_none() {
        return Err(MISSING_PROFILE.to_owned());
    }
    let updated = set_server_address(root, profile_id, expected.as_ref(), next_address)?;
    let message = updated.message();
    Ok(ServerBindingMutationDto {
        binding: to_binding_dto(&updated.profile),
        changed: updated.changed,
        message,
    })
}

fn verify_server_copy(
    root: &Path,
    profile_id: Uuid,
    expected_address: &str,
) -> Result<ServerAddressCopyDto, String> {
    ensure_random_profile_id(profile_id)?;
    let expected = ServerAddress::parse(expected_address).map_err(|_| COPY_CHANGED.to_owned())?;
    let profile = existing_profile(root, profile_id)?.ok_or_else(|| MISSING_PROFILE.to_owned())?;
    match profile.server_address.as_ref() {
        Some(current) if current == &expected => Ok(ServerAddressCopyDto {
            address: expected.to_string(),
        }),
        Some(_) => Err(COPY_CHANGED.to_owned()),
        None => Err(COPY_REMOVED.to_owned()),
    }
}

#[tauri::command]
pub async fn read_server_binding(
    window: WebviewWindow,
    root: State<'_, Library>,
    profile_id: Uuid,
) -> Result<ServerBindingDto, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    blocking(INTERRUPTED_READ, move || {
        load_server_binding(&path, profile_id)
    })
    .await
}

#[tauri::command]
pub async fn save_server_binding(
    window: WebviewWindow,
    root: State<'_, Library>,
    profile_id: Uuid,
    expected_address: Option<String>,
    address: String,
) -> Result<ServerBindingMutationDto, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    blocking(INTERRUPTED_SAVE, move || {
        save_server_binding_impl(&path, profile_id, expected_address.as_deref(), &address)
    })
    .await
}

#[tauri::command]
pub async fn copy_server_address(
    window: WebviewWindow,
    root: State<'_, Library>,
    profile_id: Uuid,
    expected_address: String,
) -> Result<ServerAddressCopyDto, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    blocking(INTERRUPTED_COPY, move || {
        verify_server_copy(&path, profile_id, &expected_address)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_profiles::{
        change_instance_targets, import_instance, list, ImportedPack, LoaderSpec, ProfileAction,
        TargetAction, VanillaVersion,
    };
    use std::fs;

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
    fn main_window_and_random_id_guards_reject_untrusted_callers() {
        assert!(ensure_main_label("main").is_ok());
        for label in ["", "account", "popup", "MAIN", "main-2"] {
            assert_eq!(ensure_main_label(label).unwrap_err(), MAIN_WINDOW_ONLY);
        }

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        for invalid in [Uuid::nil(), Uuid::from_u128(42)] {
            assert_eq!(
                load_server_binding(&root, invalid).unwrap_err(),
                INVALID_PROFILE_ID
            );
            assert_eq!(
                save_server_binding_impl(&root, invalid, None, "play.example.org").unwrap_err(),
                INVALID_PROFILE_ID
            );
            assert_eq!(
                verify_server_copy(&root, invalid, "play.example.org").unwrap_err(),
                INVALID_PROFILE_ID
            );
        }
        assert!(!root.exists(), "invalid ID checks must not touch disk");
    }

    #[test]
    fn reads_are_read_only_and_match_gpui_pack_and_readiness_state() {
        let temp = tempfile::tempdir().unwrap();
        let uninitialized = temp.path().join("missing-root");
        let id = Uuid::new_v4();
        assert_eq!(
            load_server_binding(&uninitialized, id).unwrap_err(),
            MISSING_PROFILE
        );
        assert_eq!(
            save_server_binding_impl(&uninitialized, id, None, "play.example.org").unwrap_err(),
            MISSING_PROFILE
        );
        assert_eq!(
            verify_server_copy(&uninitialized, id, "play.example.org").unwrap_err(),
            MISSING_PROFILE
        );
        assert!(!uninitialized.exists(), "must not initialize missing root");

        let root = temp.path().join("library");
        let vanilla = create_profile(&root, "Meadow");
        let unbound = load_server_binding(&root, vanilla.id).unwrap();
        assert_eq!(unbound.profile_id, vanilla.id);
        assert_eq!(unbound.server_address, None);
        assert_eq!(unbound.pack_summary, None);
        assert_eq!(unbound.readiness, ServerJoinReadiness::NoServer);
        assert_eq!(
            unbound.readiness_message,
            ServerJoinReadiness::NoServer.message()
        );

        let wire = serde_json::to_value(&unbound).unwrap();
        assert_eq!(wire["profileId"], vanilla.id.to_string());
        assert_eq!(wire["serverAddress"], serde_json::Value::Null);
        assert_eq!(wire["packSummary"], serde_json::Value::Null);
        assert_eq!(wire["readiness"], "noServer");
        assert!(wire["readinessMessage"].is_string());
        assert!(!serde_json::to_string(&unbound)
            .unwrap()
            .contains(&root.display().to_string()));

        let bound = save_server_binding_impl(&root, vanilla.id, None, "play.example.org").unwrap();
        assert_eq!(
            bound.binding.pack_summary.as_deref(),
            Some("Local pack: Vanilla 26.3")
        );
        assert_eq!(
            bound.binding.readiness,
            ServerJoinReadiness::ProtectedLaunchUnavailable
        );

        let ready_pack = import_instance(
            &root,
            Uuid::new_v4(),
            VanillaVersion::Release1_21_1,
            ImportedPack {
                name: "Clean Pack".to_owned(),
                loader: None,
                pending_files: 0,
            },
            |_| Ok(()),
        )
        .unwrap();
        let ready_pack_bound =
            save_server_binding_impl(&root, ready_pack.id, None, "clean.example.org").unwrap();
        assert_eq!(
            ready_pack_bound.binding.pack_summary.as_deref(),
            Some("Local pack: Clean Pack · Minecraft 1.21.1 · 0 pending files")
        );
        assert_eq!(
            ready_pack_bound.binding.readiness,
            ServerJoinReadiness::ProtectedLaunchUnavailable
        );

        let one_pending = import_instance(
            &root,
            Uuid::new_v4(),
            VanillaVersion::Release1_20_4,
            ImportedPack {
                name: "Pending Pack".to_owned(),
                loader: None,
                pending_files: 1,
            },
            |_| Ok(()),
        )
        .unwrap();
        let one_pending_bound =
            save_server_binding_impl(&root, one_pending.id, None, "pending.example.org").unwrap();
        assert_eq!(
            one_pending_bound.binding.pack_summary.as_deref(),
            Some("Local pack: Pending Pack · Minecraft 1.20.4 · 1 pending file")
        );
        assert_eq!(
            one_pending_bound.binding.readiness,
            ServerJoinReadiness::UnqualifiedPack
        );

        let loader_pack = import_instance(
            &root,
            Uuid::new_v4(),
            VanillaVersion::Release1_21_1,
            ImportedPack {
                name: "Modded Pack".to_owned(),
                loader: Some(LoaderSpec::from_pack_dependency("fabric-loader", "0.16.10").unwrap()),
                pending_files: 2,
            },
            |_| Ok(()),
        )
        .unwrap();
        let loader_bound =
            save_server_binding_impl(&root, loader_pack.id, None, "modded.example.org").unwrap();
        assert_eq!(
            loader_bound.binding.pack_summary.as_deref(),
            Some("Local pack: Modded Pack · Minecraft 1.21.1 · fabric-loader 0.16.10 · 2 pending files")
        );
        assert_eq!(
            loader_bound.binding.readiness,
            ServerJoinReadiness::UnqualifiedPack
        );
    }

    #[test]
    fn save_normalizes_updates_noops_and_clears_distinct_from_local_targets() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let profile = create_profile(&root, "Coast");
        let targets_file = root
            .join("personal")
            .join(format!("targets-{}.json", profile.id));

        change_instance_targets(
            &root,
            profile.id,
            None,
            TargetAction::SaveDestination {
                id: None,
                name: "Saved local".to_owned(),
                address: ServerAddress::parse("saved.example.org").unwrap(),
            },
        )
        .unwrap();
        let targets_before = fs::read(&targets_file).unwrap();

        let saved =
            save_server_binding_impl(&root, profile.id, None, "  PLAY.Example.ORG  ").unwrap();
        assert!(saved.changed);
        assert_eq!(saved.message, "Server address saved.");
        assert_eq!(
            saved.binding.server_address.as_deref(),
            Some("play.example.org")
        );

        let noop = save_server_binding_impl(
            &root,
            profile.id,
            Some("play.example.org"),
            "PLAY.EXAMPLE.ORG",
        )
        .unwrap();
        assert!(!noop.changed);
        assert_eq!(noop.message, "No server address changes.");
        assert_eq!(
            noop.binding.server_address.as_deref(),
            Some("play.example.org")
        );

        let ipv6 = save_server_binding_impl(
            &root,
            profile.id,
            Some("play.example.org"),
            "[2001:0DB8::0001]:25565",
        )
        .unwrap();
        assert!(ipv6.changed);
        assert_eq!(ipv6.message, "Server address saved.");
        assert_eq!(
            ipv6.binding.server_address.as_deref(),
            Some("[2001:db8::1]:25565")
        );

        let cleared =
            save_server_binding_impl(&root, profile.id, Some("[2001:db8::1]:25565"), "   ")
                .unwrap();
        assert!(cleared.changed);
        assert_eq!(cleared.message, "Server address removed.");
        assert_eq!(cleared.binding.server_address, None);
        assert_eq!(cleared.binding.pack_summary, None);
        assert_eq!(cleared.binding.readiness, ServerJoinReadiness::NoServer);

        let after_profile = &list(&root).unwrap()[0];
        assert_eq!(after_profile.name, profile.name);
        assert_eq!(after_profile.memory_mib, profile.memory_mib);
        assert_eq!(after_profile.window_width, profile.window_width);
        assert_eq!(after_profile.window_height, profile.window_height);
        assert_eq!(after_profile.icon_id, profile.icon_id);
        assert_eq!(after_profile.server_address, None);
        assert_eq!(
            fs::read(&targets_file).unwrap(),
            targets_before,
            "server binding must never modify local saved destinations"
        );
    }

    #[test]
    fn save_rejects_invalid_addresses_and_malformed_expected_values() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let profile = create_profile(&root, "Guarded");
        let index_path = root.join("personal/profiles.json");
        let before = fs::read(&index_path).unwrap();

        let too_long = "a".repeat(261);
        for invalid in [
            "\tplay.example.org",
            "https://play.example.org",
            "play.example.org/path",
            "play.example.org?query",
            "play.example.org#frag",
            "user@play.example.org",
            "play.example.org:0",
            "play.example.org:65536",
            "2001:db8::1",
            "s\u{e9}rver.example",
            too_long.as_str(),
        ] {
            assert!(
                save_server_binding_impl(&root, profile.id, None, invalid).is_err(),
                "{invalid:?}"
            );
        }

        for bad_expected in ["", "   ", "https://bad.example", "bad:0"] {
            assert_eq!(
                save_server_binding_impl(&root, profile.id, Some(bad_expected), "play.example.org")
                    .unwrap_err(),
                STALE_SERVER_ADDRESS,
                "{bad_expected:?}"
            );
        }
        assert_eq!(fs::read(&index_path).unwrap(), before);
    }

    #[test]
    fn save_checks_expected_address_for_concurrent_edits() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let profile = create_profile(&root, "Concurrent");

        save_server_binding_impl(&root, profile.id, None, "first.example.org").unwrap();
        let stale_set =
            save_server_binding_impl(&root, profile.id, None, "second.example.org").unwrap_err();
        assert_eq!(stale_set, STALE_SERVER_ADDRESS);

        let stale_clear =
            save_server_binding_impl(&root, profile.id, Some("other.example.org"), "").unwrap_err();
        assert_eq!(stale_clear, STALE_SERVER_ADDRESS);

        let current = load_server_binding(&root, profile.id).unwrap();
        assert_eq!(current.server_address.as_deref(), Some("first.example.org"));

        let replaced = save_server_binding_impl(
            &root,
            profile.id,
            Some("first.example.org"),
            "second.example.org",
        )
        .unwrap();
        assert_eq!(
            replaced.binding.server_address.as_deref(),
            Some("second.example.org")
        );
    }

    #[test]
    fn copy_verifies_current_binding_and_distinguishes_changed_or_removed() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let profile = create_profile(&root, "Copy");

        assert_eq!(
            verify_server_copy(&root, profile.id, "play.example.org").unwrap_err(),
            COPY_REMOVED
        );
        assert_eq!(
            verify_server_copy(&root, profile.id, "https://bad.example").unwrap_err(),
            COPY_CHANGED
        );

        save_server_binding_impl(&root, profile.id, None, "play.example.org").unwrap();
        let verified = verify_server_copy(&root, profile.id, "PLAY.EXAMPLE.ORG").unwrap();
        assert_eq!(verified.address, "play.example.org");

        assert_eq!(
            verify_server_copy(&root, profile.id, "other.example.org").unwrap_err(),
            COPY_CHANGED
        );

        save_server_binding_impl(&root, profile.id, Some("play.example.org"), "").unwrap();
        assert_eq!(
            verify_server_copy(&root, profile.id, "play.example.org").unwrap_err(),
            COPY_REMOVED
        );
    }

    #[test]
    fn linked_library_root_is_refused_for_read_save_and_copy() {
        let outside = tempfile::tempdir().unwrap();
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("library");
        link_directory(outside.path(), &root);
        let id = Uuid::new_v4();

        assert!(load_server_binding(&root, id)
            .unwrap_err()
            .contains("Linked directories are refused"));
        assert!(
            save_server_binding_impl(&root, id, None, "play.example.org")
                .unwrap_err()
                .contains("Linked directories are refused")
        );
        assert!(verify_server_copy(&root, id, "play.example.org")
            .unwrap_err()
            .contains("Linked directories are refused"));
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    }
}
