// SPDX-License-Identifier: MPL-2.0
use cap_std::{ambient_authority, fs::Dir};
use carbon_lifecycle::reservation::{Reservation, ReservationKind, ReservationState, ReserveError};
use std::{env, fs, path::Path, process::Command};
use uuid::Uuid;

const MARKER: &str = ".carbon-reservation-v1";
const INSTANCE: &str = "644833be-294c-4a23-8aff-a6ab6ae5ff7b";
const OPERATION: &str = "819cccfe-9cdb-4eea-8751-41b03af12910";
const DESTINATION: &str = "9a38e9a1-9c0b-45c7-b26a-a825253d2246";

fn id(value: &str) -> Uuid {
    Uuid::parse_str(value).unwrap()
}

fn reservation(kind: ReservationKind) -> Reservation {
    Reservation::new(kind, id(OPERATION), id(INSTANCE), id(DESTINATION)).unwrap()
}

fn open(path: &Path) -> Dir {
    Dir::open_ambient_dir(path, ambient_authority()).unwrap()
}

#[test]
fn no_clobber_and_read_only_inspection_across_restarts() {
    let root = tempfile::tempdir().unwrap();
    let leaf = root.path().join(DESTINATION);
    let record = reservation(ReservationKind::Backup);
    fs::write(root.path().join("sibling-canary"), b"keep").unwrap();
    assert_eq!(record.inspect(&open(root.path())), ReservationState::Absent);
    drop(record.reserve(&open(root.path())).unwrap());
    let original = fs::read(leaf.join(MARKER)).unwrap();
    let reopened = open(root.path());
    assert_eq!(record.inspect(&reopened), ReservationState::Matching);
    assert_eq!(
        record.reserve(&reopened).unwrap_err(),
        ReserveError::Occupied
    );
    let other_operation = Reservation::new(
        ReservationKind::Backup,
        Uuid::new_v4(),
        id(INSTANCE),
        id(DESTINATION),
    )
    .unwrap();
    let other_instance = Reservation::new(
        ReservationKind::Backup,
        id(OPERATION),
        Uuid::new_v4(),
        id(DESTINATION),
    )
    .unwrap();
    assert_eq!(
        other_operation.inspect(&reopened),
        ReservationState::Unproven
    );
    assert_eq!(
        other_instance.inspect(&reopened),
        ReservationState::Unproven
    );
    assert_eq!(fs::read(leaf.join(MARKER)).unwrap(), original);
    assert_eq!(
        fs::read(root.path().join("sibling-canary")).unwrap(),
        b"keep"
    );
}

#[test]
fn clone_and_backup_have_separate_names_and_private_identities() {
    let root = tempfile::tempdir().unwrap();
    let parent = open(root.path());
    let clone = reservation(ReservationKind::CloneStage);
    let backup = reservation(ReservationKind::Backup);
    drop(clone.reserve(&parent).unwrap());
    assert_eq!(clone.inspect(&parent), ReservationState::Matching);
    assert_eq!(backup.inspect(&parent), ReservationState::Absent);
    let original = fs::read(
        root.path()
            .join(format!(".clone-{DESTINATION}"))
            .join(MARKER),
    )
    .unwrap();
    let duplicate = root.path().join(DESTINATION);
    fs::create_dir(&duplicate).unwrap();
    fs::write(duplicate.join(MARKER), original).unwrap();
    assert_eq!(backup.inspect(&parent), ReservationState::Unproven);
}

#[test]
fn copied_marker_fails_even_with_the_same_journal_ids() {
    let root = tempfile::tempdir().unwrap();
    let parent = open(root.path());
    let record = reservation(ReservationKind::Backup);
    drop(record.reserve(&parent).unwrap());
    let leaf = root.path().join(DESTINATION);
    let original = root.path().join("retained-original");
    fs::rename(&leaf, &original).unwrap();
    fs::create_dir(&leaf).unwrap();
    fs::copy(original.join(MARKER), leaf.join(MARKER)).unwrap();
    assert_eq!(record.inspect(&parent), ReservationState::Unproven);
    assert!(original.join(MARKER).is_file());
    assert!(leaf.join(MARKER).is_file());
}

#[test]
fn missing_partial_trailing_oversized_and_hard_linked_markers_are_preserved() {
    let root = tempfile::tempdir().unwrap();
    let parent = open(root.path());
    let record = reservation(ReservationKind::Backup);
    drop(record.reserve(&parent).unwrap());
    let marker = root.path().join(DESTINATION).join(MARKER);
    let bytes = fs::read(&marker).unwrap();
    let alias = root.path().join("marker-alias");
    fs::hard_link(&marker, &alias).unwrap();
    assert_eq!(record.inspect(&parent), ReservationState::Unproven);
    assert_eq!(fs::read(&alias).unwrap(), bytes);
    fs::remove_file(&alias).unwrap();
    assert_eq!(record.inspect(&parent), ReservationState::Matching);
    for invalid in [
        bytes[..bytes.len() - 1].to_vec(),
        [bytes.as_slice(), b"x"].concat(),
        vec![0; 65_536],
    ] {
        fs::write(&marker, &invalid).unwrap();
        assert_eq!(record.inspect(&parent), ReservationState::Unproven);
        assert_eq!(fs::read(&marker).unwrap(), invalid);
    }
    fs::remove_file(&marker).unwrap();
    assert_eq!(record.inspect(&parent), ReservationState::Unproven);
    assert_eq!(record.reserve(&parent).unwrap_err(), ReserveError::Occupied);
    assert!(!marker.exists());
    fs::create_dir(&marker).unwrap();
    assert_eq!(record.inspect(&parent), ReservationState::Unproven);
    assert!(marker.is_dir());
}

#[cfg(unix)]
#[test]
fn linked_reservation_and_marker_do_not_resolve_to_their_targets() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let parent = open(root.path());
    let record = reservation(ReservationKind::Backup);
    let leaf = root.path().join(DESTINATION);
    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join(MARKER), b"foreign").unwrap();
    symlink(other.path(), &leaf).unwrap();
    assert_eq!(record.inspect(&parent), ReservationState::Unproven);
    assert_eq!(record.reserve(&parent).unwrap_err(), ReserveError::Occupied);
    fs::remove_file(&leaf).unwrap();
    fs::create_dir(&leaf).unwrap();
    symlink(other.path().join(MARKER), leaf.join(MARKER)).unwrap();
    assert_eq!(record.inspect(&parent), ReservationState::Unproven);
    assert_eq!(fs::read(other.path().join(MARKER)).unwrap(), b"foreign");
}

#[test]
fn only_distinct_random_rfc_uuids_are_admitted() {
    let kind = ReservationKind::Backup;
    let operation = id(OPERATION);
    let instance = id(INSTANCE);
    assert!(Reservation::new(kind, operation, instance, instance).is_none());
    assert!(Reservation::new(kind, operation, operation, instance).is_none());
    assert!(Reservation::new(kind, operation, instance, operation).is_none());
    assert!(Reservation::new(kind, Uuid::nil(), instance, id(DESTINATION)).is_none());
    assert!(Reservation::new(
        kind,
        id("819cccfe-9cdb-4eea-0751-41b03af12910"),
        instance,
        id(DESTINATION)
    )
    .is_none());
}

#[cfg(windows)]
#[test]
fn a_junction_cannot_stand_in_for_a_reserved_directory() {
    use std::os::windows::fs::MetadataExt;
    let root = tempfile::tempdir().unwrap();
    let parent = open(root.path());
    let record = reservation(ReservationKind::Backup);
    let target = tempfile::tempdir().unwrap();
    let leaf = root.path().join(DESTINATION);
    fs::write(target.path().join("canary"), b"keep").unwrap();
    let created = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command",
            "$ErrorActionPreference='Stop'; $null=New-Item -ItemType Junction -Path $env:CARBON_TEST_LINK -Target $env:CARBON_TEST_TARGET"])
        .env("CARBON_TEST_LINK", &leaf)
        .env("CARBON_TEST_TARGET", target.path())
        .output().unwrap();
    assert!(created.status.success(), "fixture junction creation failed");
    assert_ne!(
        fs::symlink_metadata(&leaf).unwrap().file_attributes() & 0x400,
        0
    );
    assert_eq!(record.inspect(&parent), ReservationState::Unproven);
    assert!(record.reserve(&parent).is_err());
    assert_eq!(fs::read(target.path().join("canary")).unwrap(), b"keep");
    assert!(!target.path().join(MARKER).exists());
}

const CHILD_DIR: &str = "CARBON_LIFECYCLE_TEST_RESERVATION_DIR";

#[test]
fn reserve_in_child() {
    let Some(path) = env::var_os(CHILD_DIR) else {
        return;
    };
    let result = reservation(ReservationKind::Backup).reserve(&open(Path::new(&path)));
    // Intentionally exit without destructors. The parent reopens the journal's target.
    std::process::exit(match result {
        Ok(_) => 41,
        Err(ReserveError::Occupied) => 42,
        Err(_) => 43,
    });
}

#[test]
fn only_one_process_reserves_the_name_and_exit_preserves_the_marker() {
    let root = tempfile::tempdir().unwrap();
    let spawn = || {
        Command::new(env::current_exe().unwrap())
            .args(["--exact", "reserve_in_child"])
            .env(CHILD_DIR, root.path())
            .spawn()
            .unwrap()
    };
    let mut first = spawn();
    let mut second = spawn();
    let mut results = [first.wait().unwrap().code(), second.wait().unwrap().code()];
    results.sort();
    assert_eq!(results, [Some(41), Some(42)]);
    assert_eq!(
        reservation(ReservationKind::Backup).inspect(&open(root.path())),
        ReservationState::Matching
    );
}
