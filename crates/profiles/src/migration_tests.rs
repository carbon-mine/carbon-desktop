use super::*;
use crate::migration::publish_migration_with;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use uuid::Uuid;

fn tree(source: &str, destination: &str) -> MigrationTree {
    MigrationTree {
        source: source.into(),
        destination: destination.into(),
    }
}

fn build_source(root: &Path) {
    for (path, bytes) in [
        (
            "instance.cfg",
            &b"[General]\nInstanceType=OneSix\nname=Forest Migration\n"[..],
        ),
        (
            "mmc-pack.json",
            &br#"{"formatVersion":1,"components":[{"uid":"net.minecraft","version":"1.20.1"}]}"#[..],
        ),
        ("minecraft/mods/alpha.jar", b"synthetic mod alpha"),
        ("minecraft/config/forest.toml", b"mode = 'fixture'\n"),
        ("minecraft/saves/Alpha/level.dat", b"synthetic level"),
        ("minecraft/options.txt", b"fov:0.5\n"),
    ] {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
}

fn game_dir(root: &Path, profile: &Profile) -> PathBuf {
    root.join("instances-v1")
        .join(profile.id.to_string())
        .join("game")
}

fn instance_inventory(path: &Path, relative: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(path).unwrap() {
        let entry = entry.unwrap();
        let child = relative.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            instance_inventory(&entry.path(), &child, found);
        } else {
            found.push(child);
        }
    }
}

#[test]
fn source_digest_tracks_content_names_and_additions() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    build_source(&source);
    let first = source_digest(&source).unwrap();
    assert_eq!(first, source_digest(&source).unwrap());
    assert_eq!(first.len(), 64);
    assert!(first
        .bytes()
        .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()));

    fs::write(source.join("minecraft/options.txt"), b"changed\n").unwrap();
    let second = source_digest(&source).unwrap();
    assert_ne!(first, second);

    fs::rename(
        source.join("minecraft/options.txt"),
        source.join("minecraft/options.bak"),
    )
    .unwrap();
    let third = source_digest(&source).unwrap();
    assert_ne!(second, third);

    fs::write(source.join("minecraft/added.txt"), b"").unwrap();
    assert_ne!(third, source_digest(&source).unwrap());
}

#[test]
fn migration_publishes_a_fresh_confined_instance_and_leaves_the_source_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let source = temp.path().join("source");
    build_source(&source);
    let before = source_digest(&source).unwrap();
    let source_identity = Uuid::new_v4();
    let address = ServerAddress::parse("play.example.invalid").unwrap();
    let record = NewProfile::new("  Forest Migration  ", VanillaVersion::Release1_20_1)
        .with_id(source_identity)
        .with_memory(4096)
        .with_window(1280, 720)
        .with_server_address(Some(address.clone()));

    let profile = publish_migration(
        &root,
        record,
        &source,
        &[
            tree("minecraft/mods", "mods"),
            tree("minecraft/saves", "saves"),
        ],
        &before,
    )
    .unwrap();

    // The source identity is never adopted.
    assert_ne!(profile.id, source_identity);
    assert_eq!(profile.id.get_version(), Some(uuid::Version::Random));
    assert_eq!(profile.name, "Forest Migration");
    assert_eq!(profile.version, VanillaVersion::Release1_20_1);
    assert_eq!(profile.memory_mib, 4096);
    assert_eq!((profile.window_width, profile.window_height), (1280, 720));
    assert_eq!(profile.server_address, Some(address));
    assert_eq!(profile.imported_pack, None);

    let game = game_dir(&root, &profile);
    assert_eq!(
        fs::read(game.join("mods/alpha.jar")).unwrap(),
        b"synthetic mod alpha"
    );
    assert_eq!(
        fs::read(game.join("saves/Alpha/level.dat")).unwrap(),
        b"synthetic level"
    );
    assert!(!game.join("options.txt").exists());
    assert_eq!(list(&root).unwrap(), vec![profile.clone()]);
    assert_eq!(source_digest(&source).unwrap(), before);
    assert!(!root.join("personal/pack-import.json").exists());

    // Every entry this publication wrote stays inside the one game directory.
    let mut found = Vec::new();
    instance_inventory(&root.join("instances-v1"), Path::new(""), &mut found);
    let expected = PathBuf::from(profile.id.to_string()).join("game");
    assert!(!found.is_empty());
    assert!(
        found.iter().all(|path| path.starts_with(&expected)
            || path == &PathBuf::from(profile.id.to_string()).join(".carbon-import-complete")),
        "{found:?}"
    );
}

#[test]
fn migration_retry_creates_an_independent_instance() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let source = temp.path().join("source");
    build_source(&source);
    let record = || NewProfile::new("Forest Migration", VanillaVersion::Release1_20_1);
    let trees = [tree("minecraft/mods", "mods")];
    let reviewed = source_digest(&source).unwrap();

    let first = publish_migration(&root, record(), &source, &trees, &reviewed).unwrap();
    let first_file = game_dir(&root, &first).join("mods/alpha.jar");
    let first_bytes = fs::read(&first_file).unwrap();
    let second = publish_migration(&root, record(), &source, &trees, &reviewed).unwrap();

    assert_ne!(first.id, second.id);
    assert_eq!(fs::read(&first_file).unwrap(), first_bytes);
    assert_eq!(
        fs::read(game_dir(&root, &second).join("mods/alpha.jar")).unwrap(),
        first_bytes
    );
    assert_eq!(list(&root).unwrap(), vec![first, second]);
}

#[test]
fn migration_refuses_a_source_that_changes_during_copy() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let source = temp.path().join("source");
    build_source(&source);
    let reviewed = source_digest(&source).unwrap();
    let error = publish_migration_with(
        &root,
        NewProfile::new("Forest Migration", VanillaVersion::Release1_20_1),
        &source,
        &[tree("minecraft/mods", "mods")],
        &reviewed,
        |_| {
            fs::write(source.join("instance.cfg"), b"changed during copy").unwrap();
            Ok(())
        },
    )
    .unwrap_err();

    assert!(error.contains("changed"), "{error}");
    assert!(list(&root).unwrap().is_empty());
    assert_eq!(fs::read_dir(root.join("instances-v1")).unwrap().count(), 0);
    assert!(!root.join("personal/pack-import.json").exists());
}

#[test]
fn migration_refuses_a_missing_selected_tree_before_staging() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let source = temp.path().join("source");
    build_source(&source);
    let reviewed = source_digest(&source).unwrap();

    let error = publish_migration(
        &root,
        NewProfile::new("Forest Migration", VanillaVersion::Release1_20_1),
        &source,
        &[tree("minecraft/absent", "absent")],
        &reviewed,
    )
    .unwrap_err();

    assert!(error.contains("missing a selected directory"), "{error}");
    // The refusal happened before any staging or library directory existed.
    assert!(!root.exists());
}

#[test]
fn migration_refuses_an_empty_selected_world_before_staging() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let source = temp.path().join("source");
    build_source(&source);
    // The world exists and is selected, but it contains only directories, so
    // no file would ever be copied from it.
    fs::create_dir_all(source.join("minecraft/saves/Empty/region")).unwrap();
    let reviewed = source_digest(&source).unwrap();

    let error = publish_migration(
        &root,
        NewProfile::new("Forest Migration", VanillaVersion::Release1_20_1),
        &source,
        &[tree("minecraft/saves/Empty", "saves/Empty")],
        &reviewed,
    )
    .unwrap_err();

    assert!(error.contains("contains no files"), "{error}");
    // The refusal happened before any staging or library directory existed.
    assert!(!root.exists());
}

#[test]
fn migration_refuses_a_source_that_changed_since_review() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let source = temp.path().join("source");
    build_source(&source);
    let reviewed = source_digest(&source).unwrap();
    // `options.txt` is not in the selected tree, so only the reviewed-inventory
    // binding can notice it; the mid-copy hash alone would not.
    fs::write(
        source.join("minecraft/options.txt"),
        b"changed after review",
    )
    .unwrap();

    let error = publish_migration(
        &root,
        NewProfile::new("Forest Migration", VanillaVersion::Release1_20_1),
        &source,
        &[tree("minecraft/mods", "mods")],
        &reviewed,
    )
    .unwrap_err();

    assert!(error.contains("changed since it was reviewed"), "{error}");
    assert!(!root.exists());
}

#[test]
fn migration_copies_only_the_selected_world() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let source = temp.path().join("source");
    build_source(&source);
    fs::create_dir_all(source.join("minecraft/saves/Beta")).unwrap();
    fs::write(source.join("minecraft/saves/Beta/level.dat"), b"beta").unwrap();
    let reviewed = source_digest(&source).unwrap();

    let profile = publish_migration(
        &root,
        NewProfile::new("Forest Migration", VanillaVersion::Release1_20_1),
        &source,
        &[
            tree("minecraft/mods", "mods"),
            tree("minecraft/saves/Alpha", "saves/Alpha"),
        ],
        &reviewed,
    )
    .unwrap();

    let game = game_dir(&root, &profile);
    assert_eq!(
        fs::read(game.join("saves/Alpha/level.dat")).unwrap(),
        b"synthetic level"
    );
    assert!(!game.join("saves/Beta").exists());
}

#[test]
fn migration_refuses_unsafe_and_colliding_destinations_before_copy() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let source = temp.path().join("source");
    build_source(&source);
    let record = || NewProfile::new("Forest Migration", VanillaVersion::Release1_20_1);

    let reviewed = source_digest(&source).unwrap();
    let error = publish_migration(
        &root,
        record(),
        &source,
        &[tree("minecraft/mods", "../escape")],
        &reviewed,
    )
    .unwrap_err();
    assert!(error.contains("safe instance path"), "{error}");

    fs::write(source.join("minecraft/config/alpha.jar"), b"collides").unwrap();
    let reviewed = source_digest(&source).unwrap();
    let error = publish_migration(
        &root,
        record(),
        &source,
        &[
            tree("minecraft/mods", "mods"),
            tree("minecraft/config", "mods"),
        ],
        &reviewed,
    )
    .unwrap_err();
    assert!(error.contains("collide"), "{error}");

    fs::write(source.join("minecraft/mods/CON.jar"), b"device").unwrap();
    let reviewed = source_digest(&source).unwrap();
    let error = publish_migration(
        &root,
        record(),
        &source,
        &[tree("minecraft/mods", "mods")],
        &reviewed,
    )
    .unwrap_err();
    assert!(error.contains("safe instance path"), "{error}");

    // Every refusal happened before the library or a staging directory existed.
    assert!(!root.exists());
}

#[cfg(unix)]
#[test]
fn migration_refuses_a_link_in_the_source() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let source = temp.path().join("source");
    let outside = temp.path().join("outside");
    build_source(&source);
    let reviewed = source_digest(&source).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), b"outside data").unwrap();
    symlink(&outside, source.join("minecraft/mods/linked")).unwrap();

    assert!(source_digest(&source).unwrap_err().contains("linked"));
    assert!(publish_migration(
        &root,
        NewProfile::new("Forest Migration", VanillaVersion::Release1_20_1),
        &source,
        &[tree("minecraft/mods", "mods")],
        &reviewed,
    )
    .unwrap_err()
    .contains("linked"));
    assert_eq!(fs::read(outside.join("keep")).unwrap(), b"outside data");
    assert!(!root.exists());
}

#[test]
fn process_migration_interruption_helper() {
    let Some(root) = std::env::var_os("CARBON_PROFILE_TEST_MIGRATION_ROOT") else {
        return;
    };
    let source = std::env::var_os("CARBON_PROFILE_TEST_MIGRATION_SOURCE").unwrap();
    let trees = [tree("minecraft/mods", "mods")];
    let reviewed = source_digest(Path::new(&source)).unwrap();
    let _ = publish_migration_with(
        Path::new(&root),
        NewProfile::new("Interrupted migration", VanillaVersion::Release1_20_1),
        Path::new(&source),
        &trees,
        &reviewed,
        |_| std::process::exit(41),
    );
}

fn leave_migration_interrupted(root: &Path, source: &Path) {
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "migration_tests::process_migration_interruption_helper",
        ])
        .env("CARBON_PROFILE_TEST_MIGRATION_ROOT", root)
        .env("CARBON_PROFILE_TEST_MIGRATION_SOURCE", source)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(41));
}

#[test]
fn interrupted_migration_recovers_the_previous_library_and_a_retry_is_independent() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let source = temp.path().join("source");
    build_source(&source);
    let existing = create_instance(
        &root,
        NewProfile::new("Personal world", VanillaVersion::Release26_3),
        |stage| {
            fs::create_dir(stage.join("game")).unwrap();
            fs::write(stage.join("game/keep.txt"), b"keep").unwrap();
            Ok(())
        },
    )
    .unwrap();
    let save = game_dir(&root, &existing).join("keep.txt");

    leave_migration_interrupted(&root, &source);
    let instances = root.join("instances-v1");
    let stages: Vec<_> = fs::read_dir(&instances)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.to_string_lossy().starts_with(".pack-"))
        .collect();
    assert_eq!(stages.len(), 1);
    let interrupted = stages[0]
        .to_string_lossy()
        .trim_start_matches(".pack-")
        .to_string();
    let stage = instances.join(&stages[0]);
    assert!(root.join("personal/pack-import.json").is_file());
    assert!(stage.join("game/mods/alpha.jar").is_file());

    assert_eq!(list(&root).unwrap(), vec![existing.clone()]);
    assert!(!instances.join(&interrupted).exists());
    assert!(!root.join("personal/pack-import.json").exists());
    assert_eq!(fs::read(&save).unwrap(), b"keep");

    let reviewed = source_digest(&source).unwrap();
    let retried = publish_migration(
        &root,
        NewProfile::new("Forest Migration", VanillaVersion::Release1_20_1),
        &source,
        &[tree("minecraft/mods", "mods")],
        &reviewed,
    )
    .unwrap();
    assert_ne!(retried.id, existing.id);
    assert_eq!(list(&root).unwrap(), vec![existing, retried]);
}
