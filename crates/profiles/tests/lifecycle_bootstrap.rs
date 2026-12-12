// SPDX-License-Identifier: MPL-2.0
use carbon_lifecycle::{try_exclusive, LifecycleError};
use carbon_profiles::{change, list, ProfileAction, VanillaVersion};
use std::{fs, path::Path, sync::Barrier, thread};

fn fixture() -> tempfile::TempDir {
    tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap()
}

fn names(dir: &Path) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    names
}

#[test]
fn either_first_owner_and_reopen_preserve_the_same_version_one_index() {
    let profile_first = fixture();
    let guard_first = fixture();
    assert!(list(profile_first.path()).unwrap().is_empty());
    drop(try_exclusive(profile_first.path()).unwrap());
    let held = try_exclusive(guard_first.path()).unwrap();
    assert!(list(guard_first.path()).unwrap().is_empty());
    drop(held);
    assert!(list(guard_first.path()).unwrap().is_empty());
    let read = |root: &Path| fs::read(root.join("personal/profiles.json")).unwrap();
    assert_eq!(read(profile_first.path()), read(guard_first.path()));
    assert_eq!(read(guard_first.path()), br#"{"version":1,"profiles":[]}"#);
}

#[test]
fn an_existing_instance_survives_first_lifecycle_admission_byte_for_byte() {
    let root = fixture();
    let profile = change(
        root.path(),
        ProfileAction::Create {
            name: "Bootstrap canary".into(),
            version: VanillaVersion::Release1_20_4,
            memory_mib: 2048,
            window_width: 1280,
            window_height: 720,
        },
    )
    .unwrap()
    .remove(0);
    let index = root.path().join("personal/profiles.json");
    let before = fs::read(&index).unwrap();
    let held = try_exclusive(root.path()).unwrap();
    assert_eq!(list(root.path()).unwrap()[0].id, profile.id);
    drop(held);
    assert_eq!(fs::read(index).unwrap(), before);
}

#[test]
fn a_missing_index_with_unexplained_or_initialized_data_stays_missing() {
    for label in ["initialized", "foreign-data", "lifecycle.lock"] {
        let root = fixture();
        let dir = root.path().join("personal");
        fs::create_dir(&dir).unwrap();
        let data: &[u8] = if label == "foreign-data" {
            b"existing"
        } else {
            b""
        };
        fs::write(dir.join(label), data).unwrap();
        let before = names(&dir);
        assert!(matches!(
            try_exclusive(root.path()),
            Err(LifecycleError::Unavailable)
        ));
        assert_eq!(names(&dir), before);
        assert!(list(root.path()).is_err());
        assert_eq!(fs::read(dir.join(label)).unwrap(), data);
        assert!(!dir.join("profiles.json").exists());
    }
}

#[cfg(unix)]
#[test]
fn linked_profile_index_and_writer_lock_never_initialize_a_foreign_file() {
    for name in ["profiles.json", "profiles.lock"] {
        let root = fixture();
        let dir = root.path().join("personal");
        fs::create_dir(&dir).unwrap();
        let canary = root.path().join("canary");
        fs::write(&canary, b"foreign").unwrap();
        std::os::unix::fs::symlink(&canary, dir.join(name)).unwrap();
        assert!(matches!(
            try_exclusive(root.path()),
            Err(LifecycleError::Unavailable)
        ));
        assert!(fs::symlink_metadata(dir.join(name)).unwrap().is_symlink());
        assert!(!dir.join("lifecycle.lock").exists());
        assert_eq!(fs::read(canary).unwrap(), b"foreign");
    }
}

#[test]
fn an_interrupted_profile_write_and_a_malformed_index_are_preserved() {
    let root = fixture();
    let dir = root.path().join("personal");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("profiles.next"), b"interrupted").unwrap();
    assert!(matches!(
        try_exclusive(root.path()),
        Err(LifecycleError::Unavailable)
    ));
    assert_eq!(fs::read(dir.join("profiles.next")).unwrap(), b"interrupted");
    assert!(!dir.join("profiles.json").exists());
    fs::write(dir.join("profiles.json"), b"malformed").unwrap();
    drop(try_exclusive(root.path()).unwrap());
    assert!(list(root.path()).is_err());
    assert_eq!(fs::read(dir.join("profiles.json")).unwrap(), b"malformed");
    assert_eq!(fs::read(dir.join("profiles.next")).unwrap(), b"interrupted");
    assert!(!dir.join("initialized").exists());
}

#[test]
fn competing_first_opens_yield_one_complete_index_and_retry_after_contention() {
    let root = fixture();
    let root = root.path();
    let go = Barrier::new(2);
    thread::scope(|scope| {
        let profiles = scope.spawn(|| {
            go.wait();
            list(root)
        });
        go.wait();
        match try_exclusive(root) {
            Ok(guard) => drop(guard),
            Err(LifecycleError::Busy) => {}
            Err(other) => panic!("unexpected first-open error: {other}"),
        }
        assert!(profiles.join().unwrap().unwrap().is_empty());
    });
    drop(try_exclusive(root).unwrap());
    assert!(list(root).unwrap().is_empty());
    assert!(!root.join("personal/profiles.next").exists());
}

#[test]
fn an_existing_profile_writer_is_busy_without_publishing_a_lifecycle_lock() {
    let root = fixture();
    let dir = root.path().join("personal");
    fs::create_dir(&dir).unwrap();
    let lock = fs::File::create_new(dir.join("profiles.lock")).unwrap();
    lock.lock().unwrap();
    assert!(matches!(
        try_exclusive(root.path()),
        Err(LifecycleError::Busy)
    ));
    assert!(!dir.join("lifecycle.lock").exists());
    assert!(!dir.join("profiles.json").exists());
    drop(lock);
    drop(try_exclusive(root.path()).unwrap());
    assert!(list(root.path()).unwrap().is_empty());
}
