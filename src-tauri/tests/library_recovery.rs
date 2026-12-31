// SPDX-License-Identifier: MPL-2.0
//! Black-box integration tests for the public `carbon_desktop::library_migration` API.
//!
//! Uses only disposable temporary directories and synthetic fixtures. Never touches
//! live user library roots and never launches real game processes.

use carbon_desktop::library_migration::{
    execute_library_migration, inspect_rollback_saves, inventory_library, reclaim_stale_stages,
    resolve_gpui_source_from_roots, resolve_tauri_destination_from_roots,
    verify_migrated_destination, DataPlatform, ExcludedReason, MigrationError, MigrationOptions,
    MIGRATION_RECEIPT_FILE, SOURCE_SCHEMA_GPUI_V1, STAGE_PREFIX,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    path::Path,
    sync::{atomic::AtomicBool, Arc},
};
use uuid::Uuid;

/// Lock filename created inside staging directories by `library_migration`.
/// Not re-exported publicly; kept here strictly to simulate orphaned/active stages.
const STAGE_LOCK_NAME: &str = ".carbon-migration-stage.lock";

#[derive(Clone, Debug, Eq, PartialEq)]
enum TreeEntry {
    Dir,
    File { len: u64, sha256: String },
}

struct SeededIds {
    local: Uuid,
    imported: Uuid,
    account_registry_file: String,
    runtime_dir: String,
}

fn temp_root() -> tempfile::TempDir {
    let base = std::env::temp_dir().canonicalize().unwrap();
    tempfile::tempdir_in(base).unwrap()
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn confirmed_options() -> MigrationOptions {
    MigrationOptions {
        user_confirmed: true,
        space_margin_bytes: 0,
        include_shared_caches: true,
        expected_inventory_digest: None,
        cancel: None,
    }
}

fn snapshot_tree(root: &Path) -> BTreeMap<String, TreeEntry> {
    let mut out = BTreeMap::new();
    snapshot_dir(root, "", &mut out);
    out
}

fn snapshot_dir(root: &Path, rel_dir: &str, out: &mut BTreeMap<String, TreeEntry>) {
    let dir = if rel_dir.is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel_dir)
    };
    let mut names = Vec::new();
    for entry in fs::read_dir(&dir).unwrap() {
        let entry = entry.unwrap();
        names.push(entry.file_name().into_string().unwrap());
    }
    names.sort();
    for name in names {
        let rel = if rel_dir.is_empty() {
            name.clone()
        } else {
            format!("{rel_dir}/{name}")
        };
        let abs = dir.join(&name);
        let meta = fs::symlink_metadata(&abs).unwrap();
        assert!(
            !meta.file_type().is_symlink(),
            "unexpected symlink in disposable fixture tree: {rel}"
        );
        if meta.is_dir() {
            out.insert(rel.clone(), TreeEntry::Dir);
            snapshot_dir(root, &rel, out);
        } else {
            assert!(
                meta.is_file(),
                "unexpected non-regular entry in disposable fixture tree: {rel}"
            );
            let bytes = fs::read(&abs).unwrap();
            out.insert(
                rel,
                TreeEntry::File {
                    len: bytes.len() as u64,
                    sha256: sha256_hex(&bytes),
                },
            );
        }
    }
}

fn stage_entries_in(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.starts_with(STAGE_PREFIX) {
            found.push(name);
        }
    }
    found.sort();
    found
}

fn seed_gpui_library(root: &Path) -> SeededIds {
    let local = Uuid::new_v4();
    let imported = Uuid::new_v4();
    let server_id = Uuid::new_v4();
    let folder_id = Uuid::new_v4();
    let targets_rev = Uuid::new_v4();
    let folder_rev = Uuid::new_v4();
    let account_registry_file = format!("accounts-{}.json", "c".repeat(32));
    let runtime_dir = format!("java-25-{}", "b".repeat(64));

    let profiles = json!({
        "version": 1,
        "profiles": [
            {
                "id": local,
                "name": "Local survival",
                "version": "26.3",
                "memoryMiB": 2048,
                "windowWidth": 1280,
                "windowHeight": 720
            },
            {
                "id": imported,
                "name": "Imported pack",
                "version": "1.21.1",
                "memoryMiB": 4096,
                "windowWidth": 1280,
                "windowHeight": 720,
                "importedPack": {
                    "name": "Imported pack",
                    "loader": null,
                    "pendingFiles": 2
                }
            }
        ]
    });
    write_file(
        &root.join("personal/profiles.json"),
        &serde_json::to_vec(&profiles).unwrap(),
    );
    write_file(&root.join("personal/initialized"), b"");
    write_file(&root.join("personal/profiles.lock"), b"");
    write_file(&root.join("personal/lifecycle.lock"), b"");
    write_file(
        &root.join("personal/library-mode.json"),
        br#"{"version":1,"mode":"worlds"}"#,
    );
    write_file(
        &root.join("personal/java.json"),
        &serde_json::to_vec(&json!({ local.to_string(): "Managed" })).unwrap(),
    );
    write_file(
        &root.join("personal/folders.json"),
        &serde_json::to_vec(&json!({
            "version": 1,
            "revision": folder_rev,
            "folders": [{
                "id": folder_id,
                "label": "Favorites",
                "scope": "instances",
                "members": [{ "kind": "instance", "id": local }]
            }]
        }))
        .unwrap(),
    );
    write_file(
        &root.join(format!("personal/targets-{local}.json")),
        &serde_json::to_vec(&json!({
            "revision": targets_rev,
            "selected": { "kind": "server", "id": server_id },
            "destinations": [{
                "id": server_id,
                "name": "Home server",
                "address": "example.org"
            }],
            "world_labels": {
                "Harbour": "Harbour Base"
            }
        }))
        .unwrap(),
    );

    let local_inst = root.join(format!("instances-v1/{local}"));
    write_file(&local_inst.join("view.lock"), b"");
    write_file(&local_inst.join("game/options.txt"), b"gamma:1.0\n");
    write_file(
        &local_inst.join("game/saves/Harbour/level.dat"),
        b"harbour-v1",
    );
    write_file(&local_inst.join("game/saves/Harbour/session.lock"), b"");
    write_file(
        &local_inst.join("game/backups/harbour-backup.zip"),
        b"backup-v1",
    );
    write_file(&local_inst.join("game/mods/sample.jar"), b"mod-bytes");
    write_file(&local_inst.join("protected-state-v1/marker"), b"host-bound");
    write_file(&local_inst.join(".protected-state-host-v1/lease.lock"), b"");

    let imported_inst = root.join(format!("instances-v1/{imported}"));
    write_file(&imported_inst.join("game/config/pack.toml"), b"pack=true");

    write_file(&root.join("world-backups-v1/world-backup.zip"), b"wb-v1");

    write_file(
        &root.join("library.json"),
        &serde_json::to_vec(&json!({
            "version": 1,
            "instances": {
                "sample": { "generation": "A", "phase": "idle", "prepared": 0 }
            },
            "source_bytes": 100,
            "reused_bytes": 0
        }))
        .unwrap(),
    );
    write_file(&root.join("library.lock"), b"");
    write_file(&root.join("objects/obj-a"), b"object-a");
    write_file(&root.join("players/sample/settings.json"), b"0");
    write_file(
        &root.join("players/sample/sample-save.json"),
        br#"{"revision":1,"requires_b":false}"#,
    );
    write_file(&root.join("players/sample/content.lock"), b"");
    write_file(&root.join("backups/sample-before-b.json"), b"{}");

    write_file(&root.join("vanilla-metadata-v1/cache.lock"), b"");
    write_file(&root.join("vanilla-metadata-v1/objects/meta"), b"meta");
    write_file(&root.join("game-files-v1/prepare.lock"), b"");
    write_file(
        &root.join(format!("game-files-v1/active/{local}.json")),
        &serde_json::to_vec(&json!({
            "format": 1,
            "profileId": local,
            "version": "26.3",
            "metadataSha1": "a".repeat(40),
            "platform": "windows-x86_64"
        }))
        .unwrap(),
    );
    write_file(&root.join("java-25.lock"), b"");
    write_file(
        &root.join(format!("{runtime_dir}/home/release")),
        br#"JAVA_VERSION="25.0.0""#,
    );

    write_file(&root.join("shell-appearance.json"), br#""dark""#);
    write_file(
        &root.join("shell-placement.json"),
        br#"{"x":100.0,"y":50.0,"width":1368.0,"height":808.0,"maximized":false}"#,
    );
    write_file(
        &root.join("home-order.json"),
        &serde_json::to_vec(&json!({
            "version": 1,
            "pinned": [local],
            "recent": [imported]
        }))
        .unwrap(),
    );

    // Excluded legacy playback, lock, and vault/auth entries.
    write_file(
        &root.join("home-scenery.json"),
        br#"{"last":"cherry-avenue","paused":true,"personal_worlds":false}"#,
    );
    write_file(&root.join("account-vault.lock"), b"");
    write_file(
        &root.join(&account_registry_file),
        br#"{"active":null,"accounts":[]}"#,
    );
    write_file(
        &root.join("account-client.json"),
        &serde_json::to_vec(&json!({ "clientId": Uuid::new_v4() })).unwrap(),
    );
    write_file(
        &root.join("synthetic-credentials.json"),
        br#"{"credentials":{"slot":"secret"}}"#,
    );

    SeededIds {
        local,
        imported,
        account_registry_file,
        runtime_dir,
    }
}

#[test]
fn disposable_seeded_gpui_copy_round_trip_and_source_preservation() {
    let base = temp_root();
    let fake_data_home = base.path().join("synthetic-local-data");
    let platform = if cfg!(windows) {
        DataPlatform::Windows
    } else {
        DataPlatform::Unix
    };
    let src = resolve_gpui_source_from_roots(
        platform,
        Some(&fake_data_home),
        Some(&fake_data_home),
        Some(&fake_data_home),
    )
    .unwrap();
    let dst = resolve_tauri_destination_from_roots(
        platform,
        Some(&fake_data_home),
        Some(&fake_data_home),
        Some(&fake_data_home),
    )
    .unwrap();
    let dst_parent = dst.parent().unwrap();
    fs::create_dir_all(dst_parent).unwrap();

    let ids = seed_gpui_library(&src);
    let source_before = snapshot_tree(&src);

    let inv = inventory_library(&src, &dst, &confirmed_options()).unwrap();
    assert!(inv.has_personal_library);
    assert!(inv.has_fixture_store);
    assert!(inv.has_game_files);
    assert!(inv.has_metadata_cache);
    assert!(inv.has_managed_runtimes);
    assert_eq!(inv.profile_count, 2);
    assert!(inv.reauthentication_required);
    assert!(inv.legacy_playback_excluded);
    assert!(inv.has_sufficient_space());
    assert_eq!(inv.inventory_digest.len(), 64);
    assert!(inv.stale_stages_in_destination_parent.is_empty());
    assert!(!dst.exists());
    assert!(stage_entries_in(dst_parent).is_empty());
    assert_eq!(snapshot_tree(&src), source_before);

    let mut execute_opts = confirmed_options();
    execute_opts.expected_inventory_digest = Some(inv.inventory_digest);
    let report = execute_library_migration(&src, &dst, &execute_opts).unwrap();
    assert!(report.source_retained);
    assert!(!report.auto_activated);
    assert_eq!(report.receipt.source_schema, SOURCE_SCHEMA_GPUI_V1);
    assert_eq!(report.receipt.profile_count, 2);
    assert!(!report.receipt.vault_migrated);
    assert!(report.receipt.reauthentication_required);
    assert!(report.receipt.legacy_playback_excluded);
    assert!(stage_entries_in(dst_parent).is_empty());

    assert!(report
        .excluded_entries
        .iter()
        .any(|e| e.reason == ExcludedReason::VaultOrAuth));
    assert!(report
        .excluded_entries
        .iter()
        .any(|e| e.reason == ExcludedReason::LegacyPlayback));
    assert!(report
        .excluded_entries
        .iter()
        .any(|e| e.reason == ExcludedReason::LockFile));
    assert!(report
        .excluded_entries
        .iter()
        .any(|e| e.reason == ExcludedReason::ProtectedHostState));

    let verified = verify_migrated_destination(&dst).unwrap();
    assert_eq!(verified, report.receipt);
    assert!(dst.join(MIGRATION_RECEIPT_FILE).is_file());

    // Expected user data copied verbatim.
    for rel in [
        "personal/profiles.json".to_owned(),
        format!("instances-v1/{}/game/options.txt", ids.local),
        format!("instances-v1/{}/game/saves/Harbour/level.dat", ids.local),
        format!("instances-v1/{}/game/backups/harbour-backup.zip", ids.local),
        format!("instances-v1/{}/game/mods/sample.jar", ids.local),
        format!("instances-v1/{}/game/config/pack.toml", ids.imported),
        "world-backups-v1/world-backup.zip".to_owned(),
        "library.json".to_owned(),
        "players/sample/sample-save.json".to_owned(),
        format!("{}/home/release", ids.runtime_dir),
        "shell-appearance.json".to_owned(),
        "shell-placement.json".to_owned(),
        "home-order.json".to_owned(),
    ] {
        assert_eq!(
            fs::read(dst.join(&rel)).unwrap(),
            fs::read(src.join(&rel)).unwrap(),
            "migrated file diverged at {rel}"
        );
    }

    // Secrets, locks, legacy playback, and host-bound state never copied.
    for excluded in [
        "home-scenery.json".to_owned(),
        "account-vault.lock".to_owned(),
        ids.account_registry_file,
        "account-client.json".to_owned(),
        "synthetic-credentials.json".to_owned(),
        "personal/profiles.lock".to_owned(),
        "personal/lifecycle.lock".to_owned(),
        "library.lock".to_owned(),
        "java-25.lock".to_owned(),
        format!("instances-v1/{}/view.lock", ids.local),
        format!("instances-v1/{}/game/saves/Harbour/session.lock", ids.local),
        format!("instances-v1/{}/protected-state-v1", ids.local),
        format!("instances-v1/{}/.protected-state-host-v1", ids.local),
    ] {
        assert!(
            !dst.join(&excluded).exists(),
            "excluded entry should not appear in destination: {excluded}"
        );
    }

    // Re-running against the published destination refuses overwrite and preserves both trees.
    let dst_before_conflict = snapshot_tree(&dst);
    let err = execute_library_migration(&src, &dst, &confirmed_options()).unwrap_err();
    assert!(matches!(err, MigrationError::DestinationConflict { .. }));
    assert_eq!(snapshot_tree(&dst), dst_before_conflict);
    assert_eq!(snapshot_tree(&src), source_before);
}

#[test]
fn cancellation_and_guard_rejections_allow_clean_retry_preserving_source() {
    let base = temp_root();
    let src = base.path().join("gpui-src");
    let dst_parent = base.path().join("tauri-data");
    fs::create_dir_all(&dst_parent).unwrap();
    let dst = dst_parent.join("library-v1");
    seed_gpui_library(&src);
    let source_before = snapshot_tree(&src);

    let cancelled_opts = MigrationOptions {
        cancel: Some(Arc::new(AtomicBool::new(true))),
        ..confirmed_options()
    };
    assert!(matches!(
        inventory_library(&src, &dst, &cancelled_opts),
        Err(MigrationError::Cancelled)
    ));
    assert!(matches!(
        execute_library_migration(&src, &dst, &cancelled_opts),
        Err(MigrationError::Cancelled)
    ));
    assert!(!dst.exists());
    assert!(stage_entries_in(&dst_parent).is_empty());
    assert_eq!(snapshot_tree(&src), source_before);

    // Unconfirmed execution fails closed before writing.
    assert!(matches!(
        execute_library_migration(&src, &dst, &MigrationOptions::default()),
        Err(MigrationError::ValidationFailed { .. })
    ));
    assert!(!dst.exists());

    // Stale inventory digest fails closed before publishing.
    let stale_digest_opts = MigrationOptions {
        expected_inventory_digest: Some("0".repeat(64)),
        ..confirmed_options()
    };
    assert!(matches!(
        execute_library_migration(&src, &dst, &stale_digest_opts),
        Err(MigrationError::SourceModified { .. })
    ));
    assert!(!dst.exists());
    assert!(stage_entries_in(&dst_parent).is_empty());
    assert_eq!(snapshot_tree(&src), source_before);

    // Clean retry with a fresh non-cancelled flag and matching digest succeeds.
    let retry_inv = inventory_library(&src, &dst, &confirmed_options()).unwrap();
    let retry_opts = MigrationOptions {
        expected_inventory_digest: Some(retry_inv.inventory_digest),
        cancel: Some(Arc::new(AtomicBool::new(false))),
        ..confirmed_options()
    };
    let report = execute_library_migration(&src, &dst, &retry_opts).unwrap();
    assert_eq!(verify_migrated_destination(&dst).unwrap(), report.receipt);
    assert!(stage_entries_in(&dst_parent).is_empty());
    assert_eq!(snapshot_tree(&src), source_before);

    // A cancelled retry against an already-published destination still leaves both untouched.
    let dst_before = snapshot_tree(&dst);
    assert!(matches!(
        execute_library_migration(&src, &dst, &cancelled_opts),
        Err(MigrationError::Cancelled)
    ));
    assert_eq!(snapshot_tree(&dst), dst_before);
    assert_eq!(snapshot_tree(&src), source_before);
}

#[test]
fn missing_destination_parent_inventory_and_retry_after_parent_creation() {
    let base = temp_root();
    let src = base.path().join("gpui-src");
    let app_root = base.path().join("fresh-tauri-root");
    let dst_parent = app_root.join("nested");
    let dst = dst_parent.join("library-v1");
    seed_gpui_library(&src);
    let source_before = snapshot_tree(&src);

    let inv_before = inventory_library(&src, &dst, &confirmed_options()).unwrap();
    assert!(!app_root.exists());
    assert!(inv_before.stale_stages_in_destination_parent.is_empty());
    assert_eq!(snapshot_tree(&src), source_before);

    // Execution fails closed when parent does not yet exist and creates nothing.
    assert!(matches!(
        execute_library_migration(&src, &dst, &confirmed_options()),
        Err(MigrationError::Io { .. })
    ));
    assert!(!app_root.exists());
    assert_eq!(snapshot_tree(&src), source_before);

    // Creating the parent lets the retry reuse the prior inventory digest.
    fs::create_dir_all(&dst_parent).unwrap();
    let inv_after = inventory_library(&src, &dst, &confirmed_options()).unwrap();
    assert_eq!(inv_before.inventory_digest, inv_after.inventory_digest);

    let bound_opts = MigrationOptions {
        expected_inventory_digest: Some(inv_before.inventory_digest),
        ..confirmed_options()
    };
    let report = execute_library_migration(&src, &dst, &bound_opts).unwrap();
    assert_eq!(verify_migrated_destination(&dst).unwrap(), report.receipt);
    assert!(stage_entries_in(&dst_parent).is_empty());
    assert_eq!(snapshot_tree(&src), source_before);
}

#[test]
fn interrupted_stage_safe_cleanup_skips_active_and_unverified_stages() {
    let base = temp_root();
    let src = base.path().join("gpui-src");
    let dst_parent = base.path().join("tauri-data");
    fs::create_dir_all(&dst_parent).unwrap();
    let dst = dst_parent.join("library-v1");
    seed_gpui_library(&src);
    let source_before = snapshot_tree(&src);

    let orphan_name = format!("{STAGE_PREFIX}orphan");
    let orphan_dir = dst_parent.join(&orphan_name);
    write_file(&orphan_dir.join("partial.bin"), b"stale");
    drop(
        OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(orphan_dir.join(STAGE_LOCK_NAME))
            .unwrap(),
    );

    let active_name = format!("{STAGE_PREFIX}active");
    let active_dir = dst_parent.join(&active_name);
    fs::create_dir_all(&active_dir).unwrap();
    let active_lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(active_dir.join(STAGE_LOCK_NAME))
        .unwrap();
    active_lock.try_lock().unwrap();
    write_file(&active_dir.join("in-flight.bin"), b"active");

    let unmarked_name = format!("{STAGE_PREFIX}unmarked");
    let unmarked_dir = dst_parent.join(&unmarked_name);
    write_file(&unmarked_dir.join("keep.bin"), b"unverified");

    let stray_file_name = format!("{STAGE_PREFIX}file");
    let stray_file = dst_parent.join(&stray_file_name);
    write_file(&stray_file, b"not-a-dir");

    // Inventory detects and warns about stale stages without removing them.
    let inv = inventory_library(&src, &dst, &confirmed_options()).unwrap();
    let mut expected_stale = vec![
        active_name.clone(),
        orphan_name.clone(),
        stray_file_name.clone(),
        unmarked_name.clone(),
    ];
    expected_stale.sort();
    assert_eq!(inv.stale_stages_in_destination_parent, expected_stale);
    assert!(inv
        .warnings
        .iter()
        .any(|w| w.contains("stale staging director")));
    assert!(
        orphan_dir.exists() && active_dir.exists() && unmarked_dir.exists() && stray_file.exists()
    );

    // Migration publishes cleanly while leaving pre-existing stages untouched.
    let report = execute_library_migration(&src, &dst, &confirmed_options()).unwrap();
    assert_eq!(verify_migrated_destination(&dst).unwrap(), report.receipt);
    assert_eq!(stage_entries_in(&dst_parent), expected_stale);

    // Reclaim removes only the unlocked marked orphan stage.
    let first_reclaim = reclaim_stale_stages(&dst_parent).unwrap();
    assert_eq!(first_reclaim.reclaimed, vec![orphan_name]);
    assert_eq!(first_reclaim.skipped_active, vec![active_name.clone()]);
    let mut expected_unverified = vec![stray_file_name.clone(), unmarked_name.clone()];
    expected_unverified.sort();
    let mut actual_unverified = first_reclaim.skipped_unverified;
    actual_unverified.sort();
    assert_eq!(actual_unverified, expected_unverified);
    assert!(first_reclaim.errors.is_empty());
    assert!(!orphan_dir.exists());
    assert!(active_dir.exists() && unmarked_dir.exists() && stray_file.exists());

    // Once the active stage lock is released, it becomes safely reclaimable.
    drop(active_lock);
    let second_reclaim = reclaim_stale_stages(&dst_parent).unwrap();
    assert_eq!(second_reclaim.reclaimed, vec![active_name]);
    assert!(second_reclaim.skipped_active.is_empty());
    let mut actual_unverified_2 = second_reclaim.skipped_unverified;
    actual_unverified_2.sort();
    assert_eq!(actual_unverified_2, expected_unverified);
    assert!(second_reclaim.errors.is_empty());
    assert!(!active_dir.exists());
    assert_eq!(
        fs::read(unmarked_dir.join("keep.bin")).unwrap(),
        b"unverified"
    );
    assert_eq!(fs::read(&stray_file).unwrap(), b"not-a-dir");

    assert_eq!(verify_migrated_destination(&dst).unwrap(), report.receipt);
    assert_eq!(snapshot_tree(&src), source_before);
}

#[test]
fn interrupted_source_markers_and_locked_source_fail_closed_then_retry() {
    let base = temp_root();
    let src = base.path().join("gpui-src");
    let dst_parent = base.path().join("tauri-data");
    fs::create_dir_all(&dst_parent).unwrap();
    let dst = dst_parent.join("library-v1");
    seed_gpui_library(&src);
    let clean_source = snapshot_tree(&src);

    let stray_stage_marker = format!("{STAGE_PREFIX}stray/part");
    for marker in [
        "personal/pack-import.json",
        "personal/profiles.next",
        "instances-v1/.clone-00000000-0000-4000-8000-000000000002/part",
        stray_stage_marker.as_str(),
    ] {
        let marker_path = src.join(marker);
        write_file(&marker_path, b"interrupted");
        let err = execute_library_migration(&src, &dst, &confirmed_options()).unwrap_err();
        assert!(
            matches!(err, MigrationError::PartialCopyDetected { .. }),
            "expected PartialCopyDetected for {marker}, got {err:?}"
        );
        assert!(!dst.exists());
        assert!(stage_entries_in(&dst_parent).is_empty());
        fs::remove_file(&marker_path).unwrap();
        if let Some(parent) = marker_path.parent() {
            if parent != src && parent != src.join("personal") {
                fs::remove_dir(parent).unwrap();
            }
        }
    }
    assert_eq!(snapshot_tree(&src), clean_source);

    // Concurrent source writer lock blocks migration without leaving artifacts.
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .open(src.join("personal/profiles.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    assert!(matches!(
        execute_library_migration(&src, &dst, &confirmed_options()),
        Err(MigrationError::ConcurrentAccess { .. })
    ));
    assert!(!dst.exists());
    assert!(stage_entries_in(&dst_parent).is_empty());
    drop(lock);

    // After markers are cleared and lock released, retry publishes cleanly.
    let report = execute_library_migration(&src, &dst, &confirmed_options()).unwrap();
    assert_eq!(verify_migrated_destination(&dst).unwrap(), report.receipt);
    assert!(stage_entries_in(&dst_parent).is_empty());
    assert_eq!(snapshot_tree(&src), clean_source);
}

#[test]
fn rollback_save_divergence_reports_modified_added_and_removed_saves() {
    let base = temp_root();
    let src = base.path().join("gpui-src");
    let dst_parent = base.path().join("tauri-data");
    fs::create_dir_all(&dst_parent).unwrap();
    let dst = dst_parent.join("library-v1");
    let ids = seed_gpui_library(&src);
    let source_before = snapshot_tree(&src);

    execute_library_migration(&src, &dst, &confirmed_options()).unwrap();

    // Immediately after migration, rollback needs no divergence confirmation.
    let clean = inspect_rollback_saves(&src, &dst).unwrap();
    assert!(clean.source_retained);
    assert!(clean.newer_or_modified_saves.is_empty());
    assert!(clean.added_in_migrated.is_empty());
    assert!(clean.removed_in_migrated.is_empty());
    assert!(!clean.requires_explicit_confirmation);

    // Diverge only the migrated copy across all inspected save/backup/options roots.
    let harbour_save = format!("instances-v1/{}/game/saves/Harbour/level.dat", ids.local);
    let options_txt = format!("instances-v1/{}/game/options.txt", ids.local);
    let removed_backup = format!("instances-v1/{}/game/backups/harbour-backup.zip", ids.local);
    let added_world = format!("instances-v1/{}/game/saves/Meadow/level.dat", ids.local);
    let world_backup = "world-backups-v1/world-backup.zip".to_owned();
    let player_save = "players/sample/sample-save.json".to_owned();

    write_file(&dst.join(&harbour_save), b"harbour-v2-newer");
    write_file(&dst.join(&options_txt), b"gamma:2.0\n");
    write_file(&dst.join(&world_backup), b"wb-v2");
    write_file(
        &dst.join(&player_save),
        br#"{"revision":2,"requires_b":true}"#,
    );
    write_file(&dst.join(&added_world), b"meadow-v1");
    fs::remove_file(dst.join(&removed_backup)).unwrap();

    // Non-inspected files and lock files must not trigger false rollback diffs.
    write_file(&dst.join("players/sample/settings.json"), b"9");
    write_file(
        &dst.join(format!(
            "instances-v1/{}/game/config/pack.toml",
            ids.imported
        )),
        b"pack=false",
    );
    write_file(
        &dst.join(format!(
            "instances-v1/{}/game/saves/Harbour/session.lock",
            ids.local
        )),
        b"lock-noise",
    );

    let diverged = inspect_rollback_saves(&src, &dst).unwrap();
    assert!(diverged.source_retained);
    assert!(diverged.requires_explicit_confirmation);

    let mut expected_modified = vec![harbour_save, options_txt, player_save, world_backup];
    expected_modified.sort();
    let mut actual_modified = diverged.newer_or_modified_saves;
    actual_modified.sort();
    assert_eq!(actual_modified, expected_modified);
    assert_eq!(diverged.added_in_migrated, vec![added_world]);
    assert_eq!(diverged.removed_in_migrated, vec![removed_backup]);

    // Migrated destination no longer matches receipt, while source stays untouched.
    assert!(matches!(
        verify_migrated_destination(&dst),
        Err(MigrationError::IntegrityMismatch { .. })
    ));
    assert!(matches!(
        inspect_rollback_saves(&src, &src),
        Err(MigrationError::OverlappingRoots)
    ));
    assert_eq!(snapshot_tree(&src), source_before);
}
