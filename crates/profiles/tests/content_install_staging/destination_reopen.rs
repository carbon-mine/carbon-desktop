// SPDX-License-Identifier: MPL-2.0
//! Fresh read-only observation around a destination rename in a private fixture.
//! Controlled process exit provides no evidence about power-loss durability.

use super::journal_publication::{create_record, publish_journal, read_record};
#[cfg(unix)]
use super::unix_no_replace::publish_destination;
#[cfg(windows)]
use super::windows_no_replace::{move_no_replace, open_source};
use super::*;
use cap_fs_ext::{DirExt, MetadataExt};
use cap_std::fs::Dir;
use carbon_profiles::{InstallTarget, CONTENT_INSTALL_NEXT};
use std::io::{self, Write};

const CWD: &str = "CARBON_PROFILES_DESTINATION_REOPEN_CWD";
const STEP: &str = "CARBON_PROFILES_DESTINATION_REOPEN_STEP";
const PREFIX: &str = "carbon-destination-reopen-";

fn target_dir(stages: &Dir, journal: &ContentInstallJournal, create: bool) -> Dir {
    let target = journal.target().unwrap();
    let InstallTarget::Instance { profile, .. } = &target else {
        panic!("expected a synthetic instance resource pack");
    };
    let profile = profile.to_string();
    if create {
        stages
            .create_dir_all(format!("{profile}/game/{}", target.folder()))
            .unwrap();
    }
    let target = stages
        .open_dir_nofollow(profile)
        .unwrap()
        .open_dir_nofollow("game")
        .unwrap()
        .open_dir_nofollow(target.folder())
        .unwrap();
    assert_eq!(
        target.dir_metadata().unwrap().dev(),
        stages.dir_metadata().unwrap().dev()
    );
    target
}

fn receipt(step: &str, journal_id: (u64, u64), content_id: (u64, u64)) {
    println!("checkpoint {step} journal={journal_id:?} content={content_id:?}");
    io::stdout().flush().unwrap();
}

fn stop(root: &Dir, step: &str, after: bool) -> ! {
    assert!(root.entries().unwrap().next().is_none());
    root.create_dir("personal").unwrap();
    root.create_dir("instances-v1").unwrap();
    let personal = root.open_dir_nofollow("personal").unwrap();
    let stages = root.open_dir_nofollow("instances-v1").unwrap();
    let journal = journal_for(PACK_BYTES);
    let target = target_dir(&stages, &journal, true);
    let stage = journal.stage_name();
    let content_id = create_record(&stages, &stage, PACK_BYTES).unwrap();
    let journal_id =
        create_record(&personal, CONTENT_INSTALL_NEXT, &journal.encode().unwrap()).unwrap();
    publish_journal(&personal, journal_id).expect("no-replace journal publication failed");
    assert_eq!(
        inspect_content_install_journal(&personal),
        ContentInstallJournalInspection::Validated(journal.clone())
    );
    // The exact exit status and the fresh reader's checks establish which
    // checkpoint was reached. Flush the identities before the destination move.
    receipt(step, journal_id, content_id);
    if after {
        #[cfg(unix)]
        publish_destination(&stages, &stage, &target, &journal.file_name)
            .expect("no-replace destination publication failed");
        #[cfg(windows)]
        let source = open_source(&stages, &stage, content_id);
        #[cfg(windows)]
        move_no_replace(&source, &target, &journal.file_name)
            .expect("no-replace destination publication failed");
        std::process::exit(52);
    }
    std::process::exit(51);
}

fn inspect(root: &Dir, step: &str, after: bool) {
    let personal = root.open_dir_nofollow("personal").unwrap();
    let stages = root.open_dir_nofollow("instances-v1").unwrap();
    let expected = journal_for(PACK_BYTES);
    let bytes = expected.encode().unwrap();
    let journal_id = read_record(&personal, CONTENT_INSTALL_INDEX, &bytes);
    let ContentInstallJournalInspection::Validated(journal) =
        inspect_content_install_journal(&personal)
    else {
        panic!("expected the original published journal");
    };
    assert_eq!(journal, expected);
    let target = target_dir(&stages, &journal, false);
    let stage = journal.stage_name();
    let name = journal.file_name.as_str();
    let observe = |dir: &Dir, leaf: &str| {
        journal.recovery_presence(&observe_content_file(dir, leaf, &journal.identity))
    };
    let destination = observe(&target, name);
    let staged = observe(&stages, &stage);
    let exact = ContentPresence::Exact(journal.identity.clone());
    let (decision, present_dir, present, absent_dir, absent) = if after {
        assert_eq!(destination, exact);
        assert_eq!(staged, ContentPresence::Absent);
        (
            RecoveryDecision::Completed {
                remove_stage: false,
            },
            &target,
            name,
            &stages,
            stage.as_str(),
        )
    } else {
        assert_eq!(destination, ContentPresence::Absent);
        assert_eq!(staged, exact);
        (
            RecoveryDecision::ReadyToCommit,
            &stages,
            stage.as_str(),
            &target,
            name,
        )
    };
    assert_eq!(
        classify_content_install_recovery(&journal, TargetPresence::Present, destination, staged),
        decision
    );
    let content_id = read_record(present_dir, present, PACK_BYTES);
    assert_eq!(
        absent_dir.symlink_metadata(absent).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(
        read_record(&personal, CONTENT_INSTALL_INDEX, &bytes),
        journal_id
    );
    assert_eq!(
        personal
            .symlink_metadata(CONTENT_INSTALL_NEXT)
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotFound
    );
    receipt(step, journal_id, content_id);
}

fn checkpoint_ids<'a>(stdout: &'a str, step: &str) -> &'a str {
    let prefix = format!("checkpoint {step} ");
    let mut receipts = stdout
        .lines()
        .filter_map(|line| line.split_once(prefix.as_str()).map(|(_, ids)| ids));
    let ids = receipts.next().unwrap();
    assert!(ids.starts_with("journal=(") && ids.contains(" content=("));
    assert!(receipts.next().is_none());
    ids
}

#[test]
fn restart_around_destination_publication() {
    const TEST: &str = "destination_reopen::restart_around_destination_publication";
    if let Some(expected) = std::env::var_os(CWD) {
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
            "child did not start in the disposable destination directory"
        );
        let root = Dir::open_ambient_dir(".", cap_std::ambient_authority()).unwrap();
        let step = std::env::var(STEP).unwrap();
        match step.as_str() {
            "stop-before" => stop(&root, &step, false),
            "stop-after" => stop(&root, &step, true),
            "read-before" => inspect(&root, &step, false),
            "read-after" => inspect(&root, &step, true),
            _ => panic!("unknown destination checkpoint"),
        }
        return;
    }

    for (writer, exit, reader) in [
        ("stop-before", 51, "read-before"),
        ("stop-after", 52, "read-after"),
    ] {
        let temp = tempfile::Builder::new().prefix(PREFIX).tempdir().unwrap();
        let cwd = temp.path().canonicalize().unwrap();
        let run = |step: &str, code| {
            fixture_child::run(
                TEST,
                temp.path(),
                code,
                &format!("checkpoint {step} "),
                |cmd| {
                    cmd.env(CWD, &cwd).env(STEP, step);
                },
            )
        };
        let stopped = run(writer, exit);
        let reopened = run(reader, 0);
        assert_eq!(
            checkpoint_ids(&stopped, writer),
            checkpoint_ids(&reopened, reader)
        );
    }
}
