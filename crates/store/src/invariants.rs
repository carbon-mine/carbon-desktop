//! Store safety invariants: containment, backup publication, reader leases and redaction.
//!
//! Every check runs against a disposable temporary root and inspects only crate-owned paths.
//! These are unit checks, not evidence about game processes, native filesystem views or gameplay.

use super::*;
use tempfile::TempDir;
use Action::*;
use InstanceId::{Overlap, Repeat, Sample};

fn root() -> TempDir {
    tempfile::tempdir().unwrap()
}

fn apply_ok(root: &Path, action: Action) -> Snapshot {
    apply(root, action).unwrap()
}

fn view(snapshot: &Snapshot, id: InstanceId) -> &InstanceView {
    snapshot.instances.iter().find(|p| p.id == id).unwrap()
}

fn backup_path(root: &Path, id: InstanceId) -> PathBuf {
    root.join("backups")
        .join(format!("{}-before-b.json", id.key()))
}

fn staged_b(root: &Path) {
    apply_ok(root, CreateSample);
    apply_ok(root, Action::Review { instance: Sample });
    apply_ok(root, Stage { instance: Sample });
}

#[cfg(unix)]
fn create_directory_link(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn create_directory_link(target: &Path, link: &Path) -> bool {
    // A symlink needs SeCreateSymbolicLinkPrivilege, which an ordinary desktop user lacks. A
    // junction is an equally refused reparse point and is available without elevation.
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

fn link_directory(target: &Path, link: &Path) -> bool {
    if create_directory_link(target, link) {
        return true;
    }
    eprintln!("skipping linked-path check: this host cannot create a directory link");
    false
}

#[cfg(unix)]
fn remove_directory_link(link: &Path) {
    let _ = fs::remove_file(link);
}

#[cfg(windows)]
fn remove_directory_link(link: &Path) {
    let _ = fs::remove_dir(link);
}

#[test]
fn store_refuses_roots_and_slots_that_are_not_normal_directories_or_files() {
    let temp = root();
    let as_file = temp.path().join("store-is-a-file");
    fs::write(&as_file, b"not a store").unwrap();
    let error = snapshot(&as_file).unwrap_err();
    assert!(error.contains("normal directory"), "{error}");

    let store = temp.path().join("store");
    fs::create_dir(&store).unwrap();
    fs::write(store.join("players"), b"not a directory").unwrap();
    assert!(snapshot(&store).unwrap_err().contains("normal directory"));

    let index_as_dir = temp.path().join("index-as-dir");
    fs::create_dir(&index_as_dir).unwrap();
    fs::create_dir(index_as_dir.join("library.json")).unwrap();
    assert!(snapshot(&index_as_dir)
        .unwrap_err()
        .contains("regular file"));
}

#[test]
fn store_refuses_linked_roots_and_store_directories() {
    let temp = root();
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let outside_text = outside.to_string_lossy().into_owned();

    let real = temp.path().join("real-store");
    fs::create_dir(&real).unwrap();
    let linked = temp.path().join("linked-root");
    if !link_directory(&real, &linked) {
        return;
    }
    let error = snapshot(&linked).unwrap_err();
    assert!(
        error.contains("Links and reparse points are refused"),
        "{error}"
    );
    assert!(!error.contains(outside_text.as_str()), "{error}");
    assert_eq!(fs::read_dir(&real).unwrap().count(), 0);

    for name in ["objects", "players", "backups"] {
        let store = temp.path().join(format!("store-{name}"));
        fs::create_dir(&store).unwrap();
        if !link_directory(&outside, &store.join(name)) {
            return;
        }
        let error = snapshot(&store).unwrap_err();
        assert!(
            error.contains("Links and reparse points are refused"),
            "{error}"
        );
        assert!(!error.contains(outside_text.as_str()), "{error}");
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    }
}

#[test]
fn store_refuses_a_linked_library_lock() {
    let temp = root();
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let store = temp.path().join("store");
    fs::create_dir(&store).unwrap();
    if !link_directory(&outside, &store.join("library.lock")) {
        return;
    }
    let error = snapshot(&store).unwrap_err();
    assert!(error.contains("regular file"), "{error}");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
}

#[test]
fn actions_refuse_a_linked_player_directory() {
    let temp = root();
    let root = temp.path().join("store");
    apply_ok(&root, CreateSample);
    let published = fs::read(root.join("library.json")).unwrap();
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let player = root.join("players").join(Sample.key());
    fs::remove_dir_all(&player).unwrap();
    if !link_directory(&outside, &player) {
        return;
    }
    let error = apply(&root, EditSave { instance: Sample }).unwrap_err();
    assert!(
        error.contains("Links and reparse points are refused"),
        "{error}"
    );
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    assert_eq!(fs::read(root.join("library.json")).unwrap(), published);
}

#[test]
fn content_lease_refuses_a_linked_lock_file() {
    let temp = root();
    let root = temp.path().join("store");
    apply_ok(&root, CreateSample);
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let lock = root.join("players").join(Sample.key()).join("content.lock");
    if !link_directory(&outside, &lock) {
        return;
    }
    let error = acquire_content_lease(&root, Sample).err().unwrap();
    assert!(error.contains("regular file"), "{error}");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
}

#[test]
fn content_leases_are_shared_but_block_exclusive_activation() {
    let temp = root();
    let root = temp.path();
    staged_b(root);
    let first = acquire_content_lease(root, Sample).unwrap();
    let second = acquire_content_lease(root, Sample).unwrap();

    let error = apply(root, Activate { instance: Sample }).unwrap_err();
    assert!(error.contains("content reader"), "{error}");
    assert_eq!(view(&snapshot(root).unwrap(), Sample).phase, Phase::Staged);

    drop(first);
    let error = apply(root, Activate { instance: Sample }).unwrap_err();
    assert!(error.contains("content reader"), "{error}");

    drop(second);
    let active = apply_ok(root, Activate { instance: Sample });
    assert_eq!(view(&active, Sample).generation, Generation::B);
}

#[test]
fn content_lease_is_scoped_to_its_instance() {
    let temp = root();
    let root = temp.path();
    apply_ok(root, CreateSample);
    apply_ok(root, CreateRepeat);
    apply_ok(root, Action::Review { instance: Repeat });
    apply_ok(root, Stage { instance: Repeat });

    let missing = acquire_content_lease(root, Overlap).err().unwrap();
    assert!(
        missing.contains("Create this fixture instance"),
        "{missing}"
    );

    let lease = acquire_content_lease(root, Sample).unwrap();
    let active = apply_ok(root, Activate { instance: Repeat });
    assert_eq!(view(&active, Repeat).generation, Generation::B);
    assert_eq!(view(&active, Sample).generation, Generation::A);
    drop(lease);
}

#[test]
fn activation_records_pre_b_player_state_and_refreshes_the_backup() {
    let temp = root();
    let root = temp.path();
    apply_ok(root, CreateSample);
    apply_ok(root, EditSave { instance: Sample });
    apply_ok(root, EditSetting { instance: Sample });
    apply_ok(root, Action::Review { instance: Sample });
    apply_ok(root, Stage { instance: Sample });
    assert!(
        !backup_path(root, Sample).exists(),
        "staging must not publish the backup"
    );

    apply_ok(root, Activate { instance: Sample });
    let backup: Backup = read_json(&backup_path(root, Sample)).unwrap();
    assert_eq!((backup.world.revision, backup.setting), (1, 1));

    let rolled = apply_ok(root, Rollback { instance: Sample });
    assert_eq!(view(&rolled, Sample).generation, Generation::A);
    let backup: Backup = read_json(&backup_path(root, Sample)).unwrap();
    assert_eq!((backup.world.revision, backup.setting), (1, 1));

    apply_ok(root, EditSave { instance: Sample });
    apply_ok(root, EditSetting { instance: Sample });
    apply_ok(root, Action::Review { instance: Sample });
    apply_ok(root, Stage { instance: Sample });
    let active = apply_ok(root, Activate { instance: Sample });
    assert_eq!(view(&active, Sample).generation, Generation::B);
    let backup: Backup = read_json(&backup_path(root, Sample)).unwrap();
    assert_eq!((backup.world.revision, backup.setting), (2, 2));
    assert_eq!(view(&active, Sample).save_revision, 2);
    assert_eq!(view(&active, Sample).setting, 2);
}

#[test]
fn refused_activation_preserves_the_published_backup_and_world_state() {
    let temp = root();
    let root = temp.path();
    apply_ok(root, CreateSample);
    apply_ok(root, EditSave { instance: Sample });
    apply_ok(root, Action::Review { instance: Sample });
    apply_ok(root, Stage { instance: Sample });
    apply_ok(root, Activate { instance: Sample });
    let published = fs::read(backup_path(root, Sample)).unwrap();

    apply_ok(root, Rollback { instance: Sample });
    apply_ok(root, EditSave { instance: Sample });
    apply_ok(root, Action::Review { instance: Sample });
    apply_ok(root, Stage { instance: Sample });
    apply_ok(root, SimulateMissing { instance: Sample });

    let error = apply(root, Activate { instance: Sample }).unwrap_err();
    assert!(error.contains("rollback"), "{error}");
    assert_eq!(fs::read(backup_path(root, Sample)).unwrap(), published);
    let state = snapshot(root).unwrap();
    assert_eq!(view(&state, Sample).generation, Generation::A);
    assert_eq!(view(&state, Sample).save_revision, 2);

    apply_ok(root, Repair { instance: Sample });
    apply_ok(root, Activate { instance: Sample });
    let backup: Backup = read_json(&backup_path(root, Sample)).unwrap();
    assert_eq!((backup.world.revision, backup.setting), (2, 0));
}

#[test]
fn malformed_backup_blocks_activation_and_is_preserved() {
    let temp = root();
    let root = temp.path();
    let marker = "REDACTION-MARKER-BACKUP";
    staged_b(root);
    let path = backup_path(root, Sample);
    fs::write(&path, marker).unwrap();

    let error = apply(root, Activate { instance: Sample }).unwrap_err();
    assert!(error.contains("unreadable"), "{error}");
    assert!(!error.contains(marker), "{error}");
    assert_eq!(fs::read(&path).unwrap(), marker.as_bytes());
    let state = snapshot(root).unwrap();
    assert_eq!(view(&state, Sample).generation, Generation::A);
    assert_eq!(view(&state, Sample).phase, Phase::Staged);

    fs::remove_file(&path).unwrap();
    apply_ok(root, Activate { instance: Sample });
    let backup: Backup = read_json(&path).unwrap();
    assert_eq!((backup.world.revision, backup.setting), (0, 0));
}

#[test]
fn interrupted_backup_scratch_is_discarded_before_publish() {
    let temp = root();
    let root = temp.path();
    apply_ok(root, CreateSample);
    apply_ok(root, EditSave { instance: Sample });
    apply_ok(root, Action::Review { instance: Sample });
    apply_ok(root, Stage { instance: Sample });
    let scratch = root.join("backups").join(".fixture-write.tmp");
    fs::write(&scratch, b"interrupted").unwrap();

    apply_ok(root, Activate { instance: Sample });
    assert!(!scratch.exists());
    let backup: Backup = read_json(&backup_path(root, Sample)).unwrap();
    assert_eq!((backup.world.revision, backup.setting), (1, 0));
}

#[test]
fn backup_slot_must_be_a_regular_file() {
    let temp = root();
    let root = temp.path();
    staged_b(root);
    let path = backup_path(root, Sample);
    fs::create_dir(&path).unwrap();

    let error = apply(root, Activate { instance: Sample }).unwrap_err();
    assert!(error.contains("regular file"), "{error}");
    assert!(path.is_dir());
    assert_eq!(
        view(&snapshot(root).unwrap(), Sample).generation,
        Generation::A
    );

    fs::remove_dir(&path).unwrap();
    apply_ok(root, Activate { instance: Sample });
}

#[test]
fn backup_slot_refuses_a_linked_entry() {
    let temp = root();
    let root = temp.path();
    staged_b(root);
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    if !link_directory(&outside, &backup_path(root, Sample)) {
        return;
    }

    let error = apply(root, Activate { instance: Sample }).unwrap_err();
    assert!(error.contains("regular file"), "{error}");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    assert_eq!(
        view(&snapshot(root).unwrap(), Sample).generation,
        Generation::A
    );
}

#[test]
fn rollback_refuses_a_linked_library_index() {
    let temp = root();
    let root = temp.path();
    apply_ok(root, CreateSample);
    apply_ok(root, Action::Review { instance: Sample });
    apply_ok(root, Stage { instance: Sample });
    apply_ok(root, Activate { instance: Sample });
    let index = root.join("library.json");
    let published = fs::read(&index).unwrap();
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::remove_file(&index).unwrap();
    if !link_directory(&outside, &index) {
        return;
    }

    let error = apply(root, Rollback { instance: Sample }).unwrap_err();
    assert!(error.contains("regular file"), "{error}");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);

    remove_directory_link(&index);
    fs::write(&index, published).unwrap();
    let rolled = apply_ok(root, Rollback { instance: Sample });
    assert_eq!(view(&rolled, Sample).generation, Generation::A);
}

#[test]
fn failures_do_not_disclose_store_root_or_player_contents() {
    let temp = root();
    let root = temp.path().join("store");
    let marker = "REDACTION-MARKER-6f0c";
    let root_text = temp.path().to_string_lossy().into_owned();
    let mut errors = Vec::new();

    errors.push(apply(&root, EditSave { instance: Sample }).unwrap_err());
    apply_ok(&root, CreateSample);
    let player = root.join("players").join(Sample.key());
    fs::write(player.join("settings.json"), marker).unwrap();
    errors.push(snapshot(&root).unwrap_err());
    fs::write(player.join("settings.json"), b"0").unwrap();
    fs::write(player.join("sample-save.json"), marker).unwrap();
    errors.push(snapshot(&root).unwrap_err());
    fs::write(
        player.join("sample-save.json"),
        b"{\"revision\":0,\"requires_b\":false}",
    )
    .unwrap();
    apply_ok(&root, Action::Review { instance: Sample });
    apply_ok(&root, Stage { instance: Sample });
    fs::write(backup_path(&root, Sample), marker).unwrap();
    errors.push(apply(&root, Activate { instance: Sample }).unwrap_err());
    fs::remove_file(backup_path(&root, Sample)).unwrap();
    apply_ok(&root, Activate { instance: Sample });
    fs::write(root.join("library.json"), marker).unwrap();
    errors.push(snapshot(&root).unwrap_err());

    assert_eq!(errors.len(), 5);
    for error in &errors {
        assert!(!error.is_empty());
        assert!(!error.contains(root_text.as_str()), "{error}");
        assert!(!error.contains(marker), "{error}");
    }
}
