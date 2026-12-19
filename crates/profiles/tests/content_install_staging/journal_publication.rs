// SPDX-License-Identifier: MPL-2.0
//! One private, pinned directory per case. These checks cover the namespace
//! transition only. They do not establish recovery authority, concurrency
//! control over a shared scratch name, or survival after power loss.

use super::*;
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, File, OpenOptions};
use carbon_profiles::CONTENT_INSTALL_NEXT;
use std::io::{self, Read, Write};

#[cfg(windows)]
use super::windows_no_replace::in_disposable_cwd;
#[cfg(windows)]
pub(super) use super::windows_no_replace::publish_journal;
#[cfg(windows)]
use windows_sys::Win32::Foundation::STATUS_OBJECT_NAME_COLLISION as OCCUPIED;

#[cfg(unix)]
const OCCUPIED: rustix::io::Errno = rustix::io::Errno::EXIST;

fn personal() -> (tempfile::TempDir, Dir) {
    let temp = tempfile::tempdir().unwrap();
    let root = Dir::open_ambient_dir(temp.path(), cap_std::ambient_authority()).unwrap();
    root.create_dir("personal").unwrap();
    let dir = root.open_dir_nofollow("personal").unwrap();
    (temp, dir)
}

pub(super) fn create_record(dir: &Dir, name: &str, bytes: &[u8]) -> io::Result<(u64, u64)> {
    let mut options = OpenOptions::new();
    options
        .write(true)
        .create_new(true)
        .follow(FollowSymlinks::No);
    let mut file = dir.open_with(name, &options)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(identity_of(&file))
}

fn open_record(dir: &Dir, name: &str) -> File {
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    dir.open_with(name, &options).unwrap()
}

pub(super) fn read_record(dir: &Dir, name: &str, bytes: &[u8]) -> (u64, u64) {
    let file = open_record(dir, name);
    let id = identity_of(&file);
    let mut actual = Vec::new();
    file.take(bytes.len() as u64 + 1)
        .read_to_end(&mut actual)
        .unwrap();
    assert_eq!(actual, bytes);
    id
}

fn assert_record(dir: &Dir, name: &str, expected: (u64, u64), bytes: &[u8]) {
    assert_eq!(read_record(dir, name, bytes), expected);
}

#[cfg(unix)]
pub(super) fn publish_journal(dir: &Dir, scratch_id: (u64, u64)) -> rustix::io::Result<()> {
    // This fixture exclusively owns the source name throughout the rename.
    let scratch = open_record(dir, CONTENT_INSTALL_NEXT);
    assert_eq!(identity_of(&scratch), scratch_id);
    rustix::fs::renameat_with(
        dir,
        CONTENT_INSTALL_NEXT,
        dir,
        CONTENT_INSTALL_INDEX,
        rustix::fs::RenameFlags::NOREPLACE,
    )
}

#[test]
fn occupied_scratch_stays_intact_without_a_canonical_record() {
    let (_temp, dir) = personal();
    let partial = b"unfinished synthetic write";
    let original = create_record(&dir, CONTENT_INSTALL_NEXT, partial).unwrap();
    let bytes = journal_for(PACK_BYTES).encode().unwrap();
    let error = create_record(&dir, CONTENT_INSTALL_NEXT, &bytes).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert_record(&dir, CONTENT_INSTALL_NEXT, original, partial);
    assert_eq!(
        inspect_content_install_journal(&dir),
        ContentInstallJournalInspection::Absent
    );
}

fn exercise(competitor: Option<ContentInstallJournal>) {
    let (_temp, dir) = personal();
    let journal = journal_for(PACK_BYTES);
    let bytes = journal.encode().unwrap();
    let scratch_id = create_record(&dir, CONTENT_INSTALL_NEXT, &bytes).unwrap();
    assert_record(&dir, CONTENT_INSTALL_NEXT, scratch_id, &bytes);
    assert_eq!(
        inspect_content_install_journal(&dir),
        ContentInstallJournalInspection::Absent
    );

    // Introduce a distinct transaction after the inspector has seen absence.
    let conflict = competitor.map(|other| {
        let original = other.encode().unwrap();
        let id = create_record(&dir, CONTENT_INSTALL_INDEX, &original).unwrap();
        (other, original, id)
    });
    let result = publish_journal(&dir, scratch_id);
    let observed = inspect_content_install_journal(&dir);
    if result.is_err() {
        assert_record(&dir, CONTENT_INSTALL_NEXT, scratch_id, &bytes);
    }
    if let Some((other, original, id)) = conflict {
        assert_record(&dir, CONTENT_INSTALL_INDEX, id, &original);
        assert_eq!(observed, ContentInstallJournalInspection::Validated(other));
        assert_eq!(result, Err(OCCUPIED));
    } else {
        if result.is_err() {
            assert_eq!(observed, ContentInstallJournalInspection::Absent);
        }
        result.expect("same-directory no-replace journal publication unavailable");
        assert_record(&dir, CONTENT_INSTALL_INDEX, scratch_id, &bytes);
        assert_eq!(
            observed,
            ContentInstallJournalInspection::Validated(journal)
        );
        assert_eq!(
            dir.symlink_metadata(CONTENT_INSTALL_NEXT)
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
    }
}

#[test]
fn publishes_the_synced_scratch_record() {
    #[cfg(windows)]
    in_disposable_cwd(
        "journal_publication::publishes_the_synced_scratch_record",
        || exercise(None),
    );
    #[cfg(unix)]
    exercise(None);
}

#[test]
fn late_journal_collision_preserves_both_records() {
    fn collision() {
        let mut other = journal_for(b"different synthetic pack");
        other.transaction = Uuid::parse_str("44444444-4444-4444-8444-444444444444").unwrap();
        exercise(Some(other));
    }
    #[cfg(windows)]
    in_disposable_cwd(
        "journal_publication::late_journal_collision_preserves_both_records",
        collision,
    );
    #[cfg(unix)]
    collision();
}

const RESTART_CWD: &str = "CARBON_PROFILES_RESTART_CWD";
const RESTART_STEP: &str = "CARBON_PROFILES_RESTART_STEP";

fn restart_child(step: &str) {
    let root = Dir::open_ambient_dir(".", cap_std::ambient_authority()).unwrap();
    let journal = journal_for(PACK_BYTES);
    let bytes = journal.encode().unwrap();
    match step {
        "stop-before" | "stop-after" => {
            assert!(root.entries().unwrap().next().is_none());
            root.create_dir("personal").unwrap();
            let dir = root.open_dir_nofollow("personal").unwrap();
            let id = create_record(&dir, CONTENT_INSTALL_NEXT, &bytes).unwrap();
            let code = if step == "stop-before" {
                41
            } else {
                publish_journal(&dir, id).expect("no-replace publication failed");
                42
            };
            // Report the identity of the scratch file, then leave without
            // running destructors or a cleanup/recovery pass.
            println!("checkpoint {step} {id:?}");
            io::stdout().flush().unwrap();
            std::process::exit(code);
        }
        "read-before" | "read-after" => {
            let dir = root.open_dir_nofollow("personal").unwrap();
            let (present, absent, expected) = if step == "read-before" {
                (
                    CONTENT_INSTALL_NEXT,
                    CONTENT_INSTALL_INDEX,
                    ContentInstallJournalInspection::Absent,
                )
            } else {
                (
                    CONTENT_INSTALL_INDEX,
                    CONTENT_INSTALL_NEXT,
                    ContentInstallJournalInspection::Validated(journal),
                )
            };
            let id = identity_of(&dir.open(present).unwrap());
            assert_record(&dir, present, id, &bytes);
            assert_eq!(inspect_content_install_journal(&dir), expected);
            assert_record(&dir, present, id, &bytes);
            assert_eq!(
                dir.symlink_metadata(absent).unwrap_err().kind(),
                io::ErrorKind::NotFound
            );
            println!("checkpoint {step} {id:?}");
        }
        _ => panic!("unknown journal checkpoint"),
    }
}

// A separate reader starts only after the writer's exact exit was observed.
// This models process exit, not a system crash, a concurrent writer or a lease.
#[test]
fn restart_around_journal_publication() {
    const TEST: &str = "journal_publication::restart_around_journal_publication";
    const PREFIX: &str = "carbon-journal-restart-";
    if let Some(expected) = std::env::var_os(RESTART_CWD) {
        let cwd = std::fs::canonicalize(".").unwrap();
        let temp_root = std::env::temp_dir().canonicalize().unwrap();
        assert!(
            cwd.as_os_str() == expected.as_os_str()
                && cwd.parent() == Some(temp_root.as_path())
                && cwd
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(PREFIX),
            "child did not start in the disposable restart directory"
        );
        restart_child(&std::env::var(RESTART_STEP).unwrap());
        return;
    }

    for (writer, exit, reader, name) in [
        ("stop-before", 41, "read-before", CONTENT_INSTALL_NEXT),
        ("stop-after", 42, "read-after", CONTENT_INSTALL_INDEX),
    ] {
        let temp = tempfile::Builder::new().prefix(PREFIX).tempdir().unwrap();
        let run = |step: &str, code| {
            fixture_child::run(
                TEST,
                temp.path(),
                code,
                &format!("checkpoint {step} "),
                |cmd| {
                    cmd.env(RESTART_CWD, temp.path().canonicalize().unwrap())
                        .env(RESTART_STEP, step);
                },
            )
        };
        let stopped = run(writer, exit);
        let inspected = run(reader, 0);
        let root = Dir::open_ambient_dir(temp.path(), cap_std::ambient_authority()).unwrap();
        let dir = root.open_dir_nofollow("personal").unwrap();
        let id = identity_of(&dir.open(name).unwrap());
        assert!(stopped.contains(&format!("checkpoint {writer} {id:?}")));
        assert!(inspected.contains(&format!("checkpoint {reader} {id:?}")));
    }
}
