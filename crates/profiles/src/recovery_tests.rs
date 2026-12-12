/* SPDX-License-Identifier: MPL-2.0 */

//! CDESK-48 slice 3 acceptance coverage: player data survives upgrades and
//! reinstalls, and malformed personal data is preserved rather than repaired.
//!
//! This module is test-only. Every library root is a disposable synthetic
//! tempdir created by [`synthetic_root`]; nothing here reads or writes a real
//! app-data directory, and no production behavior is changed.

use super::*;
use std::fs;

const PLAYER_SAVE: &[u8] = b"player's synthetic level data";
const PACK_BYTES: &[u8] = b"synthetic resource pack bytes";

/// A disposable synthetic library root. The caller keeps the returned `TempDir`
/// alive for the whole test; dropping it removes the root.
fn synthetic_root() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

/// Everything the acceptance tests need from one populated root.
struct Seeded {
    profile: Profile,
    java: PathBuf,
    save: PathBuf,
    pack: PathBuf,
}

/// Populate one synthetic root through the public APIs: a profile with real
/// instance player data, a Java choice, the library mode, a folder containing
/// the instance, and a labeled launch target.
fn populate(root: &Path) -> Seeded {
    let profile = create_instance(
        root,
        NewProfile::new("Personal world", VanillaVersion::Release26_3),
        |stage| {
            let game = stage.join("game");
            let save = game.join("saves").join("My world");
            fs::create_dir_all(&save).map_err(|error| error.to_string())?;
            fs::write(save.join("level.dat"), PLAYER_SAVE).map_err(|error| error.to_string())?;
            let packs = game.join("resourcepacks");
            fs::create_dir_all(&packs).map_err(|error| error.to_string())?;
            fs::write(packs.join("Bright.zip"), PACK_BYTES).map_err(|error| error.to_string())?;
            Ok(())
        },
    )
    .unwrap();
    let java = root.join("runtime").join("java-21");
    fs::create_dir_all(&java).unwrap();
    select_java(
        root,
        profile.id,
        VanillaVersion::Release26_3,
        JavaChoice::Directory(java.clone()),
    )
    .unwrap();
    set_library_mode(root, LibraryMode::Instances).unwrap();
    let snapshot = change_folders(
        root,
        None,
        FolderAction::Create {
            scope: FolderScope::Instances,
            label: "Favourites".into(),
        },
    )
    .unwrap();
    change_folders(
        root,
        snapshot.revision,
        FolderAction::File {
            id: snapshot.folders[0].id,
            members: vec![FolderMember::Instance { id: profile.id }],
        },
    )
    .unwrap();
    change_instance_targets(
        root,
        profile.id,
        None,
        TargetAction::LabelWorld {
            directory: "My world".into(),
            label: Some("Home".into()),
        },
    )
    .unwrap();
    let game = root
        .join("instances-v1")
        .join(profile.id.to_string())
        .join("game");
    Seeded {
        profile,
        java,
        save: game.join("saves").join("My world").join("level.dat"),
        pack: game.join("resourcepacks").join("Bright.zip"),
    }
}

/// Sorted (file name, bytes) snapshot of every app-owned file in `personal/`,
/// covering the index, the lock, the initialization marker and every sidecar.
fn personal_files(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut names: Vec<String> = fs::read_dir(root.join("personal"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|name| {
            let bytes = fs::read(root.join("personal").join(&name)).unwrap();
            (name, bytes)
        })
        .collect()
}

#[test]
fn upgrade_reread_on_the_same_root_preserves_every_app_owned_byte() {
    let temp = synthetic_root();
    let root = temp.path();
    let seeded = populate(root);

    let before = personal_files(root);
    let names: Vec<&str> = before.iter().map(|(name, _)| name.as_str()).collect();
    // The harness really did populate the index, sidecars and marker.
    assert!(names.contains(&"profiles.json"));
    assert!(names.contains(&"java.json"));
    assert!(names.contains(&"folders.json"));
    assert!(names.contains(&"library-mode.json"));
    assert!(names.contains(&"initialized"));
    assert!(names.iter().any(|name| name.starts_with("targets-")));
    let save_before = fs::read(&seeded.save).unwrap();
    let pack_before = fs::read(&seeded.pack).unwrap();

    // A later run of the app (the upgrade case) rereads the same root through
    // the public surface and sees the same data.
    let profiles = list(root).unwrap();
    assert_eq!(profiles, vec![seeded.profile.clone()]);
    let (version, java) = java_choice(root, seeded.profile.id).unwrap();
    assert_eq!(version, VanillaVersion::Release26_3);
    assert_eq!(java, Some(JavaChoice::Directory(seeded.java.clone())));
    let snapshot = folders(root).unwrap();
    assert_eq!(snapshot.folders.len(), 1);
    assert_eq!(snapshot.folders[0].label, "Favourites");
    assert_eq!(snapshot.folders[0].members.len(), 1);
    assert_eq!(library_mode(root).unwrap(), LibraryMode::Instances);
    let targets = instance_targets(root, seeded.profile.id).unwrap();
    assert_eq!(targets.worlds.len(), 1);
    assert_eq!(targets.worlds[0].key, TargetKey::World("My world".into()));
    assert_eq!(targets.worlds[0].name, "Home");
    assert!(targets.missing_labels.is_empty());
    let library = world_library(root).unwrap();
    assert!(library.issues.is_empty());
    assert_eq!(library.worlds.len(), 1);
    assert_eq!(library.worlds[0].id.instance, seeded.profile.id);
    assert_eq!(library.worlds[0].id.directory, "My world");
    assert_eq!(library.worlds[0].display_name, "Home");
    let inventory = content_inventory(root, seeded.profile.id).unwrap();
    assert_eq!(inventory.game_root, ContentRootState::Present);
    assert_eq!(inventory.folders[0].state, ContentFolderState::Listed);
    assert_eq!(
        inventory.folders[0]
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["Bright.zip"]
    );

    // Reading published no scratch file and changed no app-owned byte.
    assert_eq!(personal_files(root), before);
    assert_eq!(fs::read(&seeded.save).unwrap(), save_before);
    assert_eq!(fs::read(&seeded.pack).unwrap(), pack_before);
    assert!(!root.join("personal").join("profiles.next").exists());
}

#[test]
fn reinstall_over_an_existing_root_reopens_without_reinitialising() {
    let temp = synthetic_root();
    let root = temp.path();
    let seeded = populate(root);
    let index = root.join("personal").join("profiles.json");
    let before = personal_files(root);
    let save_before = fs::read(&seeded.save).unwrap();
    let pack_before = fs::read(&seeded.pack).unwrap();

    // A reinstall points a fresh app run at the same existing data root.
    let profiles = list(root).unwrap();
    assert_eq!(profiles, vec![seeded.profile.clone()]);

    // The existing index was recovered, not re-initialised or rewritten.
    assert_eq!(personal_files(root), before);
    assert!(root.join("personal").join("initialized").is_file());
    assert!(!root.join("personal").join("profiles.next").exists());

    // Player data is intact and still discoverable, with its saved preferences.
    assert_eq!(fs::read(&seeded.save).unwrap(), save_before);
    assert_eq!(fs::read(&seeded.pack).unwrap(), pack_before);
    let library = world_library(root).unwrap();
    assert_eq!(library.worlds.len(), 1);
    assert_eq!(library.worlds[0].id.directory, "My world");
    let (_, java) = java_choice(root, seeded.profile.id).unwrap();
    assert_eq!(java, Some(JavaChoice::Directory(seeded.java.clone())));

    // A botched reinstall that loses the index is an inconsistency, not a
    // first launch: the open is refused and nothing is reinvented.
    fs::remove_file(&index).unwrap();
    let error = list(root).expect_err("a missing index beside data must be refused");
    assert!(
        error.contains("The personal profile index is missing"),
        "{error}"
    );
    assert!(!index.exists());
    assert!(!root.join("personal").join("profiles.next").exists());
    assert!(root.join("personal").join("initialized").is_file());
    assert_eq!(fs::read(&seeded.save).unwrap(), save_before);
}

#[test]
fn a_missing_index_beside_existing_data_is_reported_not_reinitialised() {
    let temp = synthetic_root();
    let root = temp.path();
    // An interrupted first launch left sidecar data but no index or marker.
    fs::create_dir_all(root.join("personal")).unwrap();
    fs::write(
        root.join("personal").join("java.json"),
        b"{\"profiles\":{}}",
    )
    .unwrap();

    let error = list(root).expect_err("existing data must block a fresh first launch");
    assert!(
        error.contains("Missing profile index beside existing data"),
        "{error}"
    );
    // No fresh index, marker or scratch file was invented beside the data.
    assert!(!root.join("personal").join("profiles.json").exists());
    assert!(!root.join("personal").join("initialized").exists());
    assert!(!root.join("personal").join("profiles.next").exists());
    // The leftover data is preserved verbatim.
    assert_eq!(
        fs::read(root.join("personal").join("java.json")).unwrap(),
        b"{\"profiles\":{}}"
    );
}

#[test]
fn corrupt_index_during_reinstall_is_preserved_and_reported_not_repaired() {
    let temp = synthetic_root();
    let root = temp.path();
    let seeded = populate(root);
    let index = root.join("personal").join("profiles.json");
    // Truncated JSON: exactly the shape an interrupted reinstall could leave.
    let corrupt: &[u8] = b"{\"version\":1,\"profiles\":[";
    fs::write(&index, corrupt).unwrap();
    let before = personal_files(root);

    // The first contact reports the damage instead of repairing it.
    let error = list(root).expect_err("a corrupt index must be reported");
    assert!(error.contains("unreadable"), "{error}");
    assert!(
        error.contains("Restore the library from a backup"),
        "{error}"
    );
    assert_eq!(fs::read(&index).unwrap(), corrupt);

    // A user action through the same open path fails closed without overwriting.
    let action = ProfileAction::Create {
        name: "Second instance".into(),
        version: VanillaVersion::Release1_21_1,
        memory_mib: 2048,
        window_width: 1280,
        window_height: 720,
    };
    let error = change(root, action).expect_err("writes must fail closed on a corrupt index");
    assert!(error.contains("unreadable"), "{error}");
    assert_eq!(fs::read(&index).unwrap(), corrupt);

    // Nothing was repaired, staged or deleted: every app-owned byte, sidecar
    // and player file is untouched.
    assert_eq!(personal_files(root), before);
    assert!(!root.join("personal").join("profiles.next").exists());
    assert!(!root.join("personal").join("pack-import.json").exists());
    assert_eq!(fs::read(&seeded.save).unwrap(), PLAYER_SAVE);
    assert_eq!(fs::read(&seeded.pack).unwrap(), PACK_BYTES);
}

/// Create a directory link without elevation. A junction is a reparse point
/// and is refused exactly like a symbolic link; this mirrors the helper the
/// content-scan tests already use.
#[cfg(windows)]
fn link_directory(target: &Path, link: &Path) -> bool {
    if std::os::windows::fs::symlink_dir(target, link).is_ok() {
        return true;
    }
    std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Same helper on Unix, where a symbolic link needs no privilege.
#[cfg(unix)]
fn link_directory(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[test]
fn linked_entries_inside_an_instance_tree_are_skipped_without_being_followed() {
    let temp = synthetic_root();
    let outside = synthetic_root();
    let root = temp.path();
    let seeded = populate(root);

    // Player data outside the root that a link must never reach.
    let leak_world = outside.path().join("Leaked world");
    fs::create_dir_all(&leak_world).unwrap();
    fs::write(leak_world.join("level.dat"), b"outside world bytes").unwrap();
    let leak_packs = outside.path().join("Leaked packs");
    fs::create_dir_all(&leak_packs).unwrap();
    fs::write(leak_packs.join("Leaked.zip"), b"outside pack bytes").unwrap();

    let game = root
        .join("instances-v1")
        .join(seeded.profile.id.to_string())
        .join("game");
    // A linked save directory entry is excluded from the scans.
    if !link_directory(&leak_world, &game.join("saves").join("Leaked")) {
        eprintln!("skipping linked-entry check: this host cannot create a directory link");
        return;
    }
    // A linked pack entry is skipped, and a linked category folder is
    // reported as unavailable rather than followed. The two links are
    // attempted independently, so a host that can create one but not the
    // other still verifies every assertion that does not depend on the
    // missing link.
    let pack_link = link_directory(&leak_packs, &game.join("resourcepacks").join("Leaked"));
    let category_link = link_directory(&leak_packs, &game.join("shaderpacks"));
    if !pack_link {
        eprintln!("skipping linked-entry check: this host cannot create a directory link");
    }
    if !category_link {
        eprintln!("skipping linked-category check: this host cannot create a directory link");
    }

    // The saves scan reports only the ordinary world; the linked entry is not
    // followed and does not surface as a world or as a scan issue.
    let library = world_library(root).unwrap();
    assert!(library.issues.is_empty());
    assert_eq!(library.worlds.len(), 1);
    assert_eq!(library.worlds[0].id.instance, seeded.profile.id);
    assert_eq!(library.worlds[0].id.directory, "My world");
    let targets = instance_targets(root, seeded.profile.id).unwrap();
    assert!(targets.world_issue.is_none());
    assert_eq!(targets.worlds.len(), 1);
    assert_eq!(targets.worlds[0].key, TargetKey::World("My world".into()));

    // The content scan reports only the ordinary pack, and the linked
    // category folder is refused and reported, not followed.
    let inventory = content_inventory(root, seeded.profile.id).unwrap();
    assert_eq!(inventory.game_root, ContentRootState::Present);
    if pack_link {
        let packs = &inventory.folders[0];
        assert_eq!(packs.state, ContentFolderState::Listed);
        assert_eq!(
            packs
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["Bright.zip"]
        );
    }
    if category_link {
        assert_eq!(inventory.folders[1].state, ContentFolderState::Unavailable);
        assert!(inventory.folders[1].entries.is_empty());
    }

    // Nothing outside the root was followed, and the links themselves were
    // never replaced or repaired.
    assert_eq!(
        fs::read(leak_world.join("level.dat")).unwrap(),
        b"outside world bytes"
    );
    assert_eq!(
        fs::read(leak_packs.join("Leaked.zip")).unwrap(),
        b"outside pack bytes"
    );
    #[cfg(unix)]
    assert!(fs::symlink_metadata(game.join("saves").join("Leaked"))
        .unwrap()
        .is_symlink());
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        assert_ne!(
            fs::symlink_metadata(game.join("saves").join("Leaked"))
                .unwrap()
                .file_attributes()
                & 0x400,
            0
        );
    }
}
