//! Disposable additional-content staging and publication evidence.
//!
//! Test-only evidence: this file composes the shipped B2 journal codec and
//! pure recovery classifier with the read-only journal and file observers.
//! Only the no-replace tests move a synthetic stage or pending journal. No test
//! opens the personal library lock, recovers a live transaction or contacts a provider.
//!
//! Exercise the public `carbon_profiles` contract without fixture-local
//! identity conversions or recovery decisions.
//! The separate world_copy_publication fixture reuses the native rename
//! helpers for directories, without applying the content journal to worlds.

use carbon_profiles::{
    classify_content_install_recovery, inspect_content_install_journal, observe_content_file,
    ContentCategory, ContentFileObservation, ContentIdentity, ContentInstallJournal,
    ContentInstallJournalInspection, ContentInstallTarget, ContentInstallTargetKind,
    ContentPresence, RecoveryDecision, RecoveryReason, TargetPresence, CONTENT_INSTALL_INDEX,
};
use sha1::Sha1;
use sha2::{Digest, Sha512};
use std::path::PathBuf;
use uuid::Uuid;

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[path = "content_install_staging/destination_reopen.rs"]
mod destination_reopen;

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[path = "content_install_staging/fixture_child.rs"]
mod fixture_child;

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[path = "content_install_staging/journal_publication.rs"]
mod journal_publication;

#[cfg(windows)]
#[path = "content_install_staging/windows_no_replace.rs"]
mod windows_no_replace;

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[path = "content_install_staging/world_copy_publication.rs"]
mod world_copy_publication;

const PACK_BYTES: &[u8] = b"synthetic staged resource pack";

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn identity_of(file: &cap_std::fs::File) -> (u64, u64) {
    use cap_fs_ext::MetadataExt;

    let meta = file.metadata().unwrap();
    assert!(meta.is_file());
    assert_eq!(meta.nlink(), 1);
    assert_ne!(meta.ino(), 0);
    (meta.dev(), meta.ino())
}

fn identity(bytes: &[u8]) -> ContentIdentity {
    ContentIdentity {
        size: bytes.len() as u64,
        sha512: hex::encode(Sha512::digest(bytes)),
        sha1: Some(hex::encode(Sha1::digest(bytes))),
    }
}

fn profile() -> Uuid {
    Uuid::parse_str("11111111-1111-4111-8111-111111111111").unwrap()
}

fn transaction() -> Uuid {
    Uuid::parse_str("33333333-3333-4333-8333-333333333333").unwrap()
}

/// The journal shape the executor will publish for an instance target.
fn journal_for(bytes: &[u8]) -> ContentInstallJournal {
    ContentInstallJournal {
        version: 1,
        transaction: transaction(),
        target: ContentInstallTarget {
            kind: ContentInstallTargetKind::Instance,
            profile: Some(profile()),
            category: Some(ContentCategory::ResourcePacks),
            instance: None,
            directory: None,
        },
        file_name: "Forest.zip".into(),
        identity: identity(bytes),
    }
}

/// Round-trip through the real codec so the scenario starts from a journal
/// that `decode` + `validate` accepted.
fn validated_journal(journal: &ContentInstallJournal) -> ContentInstallJournal {
    let encoded = journal.encode().unwrap();
    ContentInstallJournal::decode(&encoded).unwrap()
}

struct Fixture {
    // Keeps the disposable directory alive for the duration of the test.
    _temp: tempfile::TempDir,
    root: PathBuf,
    stage_dir: cap_std::fs::Dir,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_path_buf();
        let stage_path = root.join("instances-v1");
        std::fs::create_dir_all(&stage_path).unwrap();
        let stage_dir =
            cap_std::fs::Dir::open_ambient_dir(&stage_path, cap_std::ambient_authority()).unwrap();
        Self {
            _temp: temp,
            root,
            stage_dir,
        }
    }

    fn stage_path(&self, name: &str) -> PathBuf {
        self.root.join("instances-v1").join(name)
    }

    fn write_stage(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.stage_path(name), bytes).unwrap();
    }
}

#[test]
fn validated_journal_anchors_a_complete_stage_read() {
    let fixture = Fixture::new();
    let journal = validated_journal(&journal_for(PACK_BYTES));
    let stage = journal.stage_name();
    assert_eq!(
        stage,
        ".carbon-content-install-33333333-3333-4333-8333-333333333333.stage"
    );
    fixture.write_stage(&stage, PACK_BYTES);

    let observation = observe_content_file(&fixture.stage_dir, &stage, &journal.identity);
    let ContentFileObservation::Exact(observed) = &observation else {
        panic!("expected an exact stage observation, got something else");
    };
    assert_eq!(observed.size(), journal.identity.size);
    assert!(observed.matches(&journal.identity));

    let decision = classify_content_install_recovery(
        &journal,
        TargetPresence::Present,
        ContentPresence::Absent,
        journal.recovery_presence(&observation),
    );
    assert_eq!(decision, RecoveryDecision::ReadyToCommit);
}

#[test]
fn exact_reads_preserve_journal_digest_case_and_optional_sha1() {
    let fixture = Fixture::new();
    let mut record = journal_for(PACK_BYTES);
    record.identity.sha512.make_ascii_uppercase();
    let sha1 = record.identity.sha1.take().unwrap().to_ascii_uppercase();
    fixture.write_stage(&record.stage_name(), PACK_BYTES);

    for sha1 in [Some(sha1), None] {
        record.identity.sha1 = sha1;
        let journal = validated_journal(&record);
        let observation =
            observe_content_file(&fixture.stage_dir, &journal.stage_name(), &journal.identity);
        let stage = journal.recovery_presence(&observation);
        assert_eq!(stage, ContentPresence::Exact(journal.identity.clone()));
        assert_eq!(
            classify_content_install_recovery(
                &journal,
                TargetPresence::Present,
                ContentPresence::Absent,
                stage
            ),
            RecoveryDecision::ReadyToCommit
        );
    }
}

#[test]
fn recorded_sha1_mismatch_preserves_the_observed_identity_even_for_a_prior_exact_read() {
    let fixture = Fixture::new();
    let mut record = journal_for(PACK_BYTES);
    let stage = record.stage_name();
    fixture.write_stage(&stage, PACK_BYTES);
    let prior = observe_content_file(&fixture.stage_dir, &stage, &record.identity);
    assert!(matches!(prior, ContentFileObservation::Exact(_)));

    record.identity.sha1 = identity(b"different bytes").sha1;
    let journal = validated_journal(&record);
    let current = observe_content_file(&fixture.stage_dir, &stage, &journal.identity);
    assert!(matches!(current, ContentFileObservation::Different(_)));
    for observation in [prior, current] {
        let presence = journal.recovery_presence(&observation);
        assert_eq!(presence, ContentPresence::Different(identity(PACK_BYTES)));
        assert_eq!(
            classify_content_install_recovery(
                &journal,
                TargetPresence::Present,
                ContentPresence::Absent,
                presence
            ),
            RecoveryDecision::NeedsAttention(RecoveryReason::StageDiffers)
        );
    }
}

#[test]
fn incomplete_observations_block_recovery_on_either_side() {
    let fixture = Fixture::new();
    let journal = validated_journal(&journal_for(PACK_BYTES));
    let stage = journal.stage_name();
    let observe = || observe_content_file(&fixture.stage_dir, &stage, &journal.identity);
    let absent = journal.recovery_presence(&observe());
    assert_eq!(absent, ContentPresence::Absent);
    fixture.write_stage(&stage, PACK_BYTES);
    let exact = journal.recovery_presence(&observe());
    fixture.write_stage(&stage, &[0; PACK_BYTES.len() + 1]);
    let exceeded = observe();
    assert_eq!(exceeded, ContentFileObservation::Exceeded);
    fixture.stage_dir.create_dir("folder").unwrap();
    let unavailable = observe_content_file(&fixture.stage_dir, "folder", &journal.identity);
    assert_eq!(unavailable, ContentFileObservation::Unavailable);

    for observation in [exceeded, unavailable] {
        let unsafe_entry = journal.recovery_presence(&observation);
        assert_eq!(unsafe_entry, ContentPresence::Unsafe);
        let classify = |destination, stage| {
            classify_content_install_recovery(&journal, TargetPresence::Present, destination, stage)
        };
        assert_eq!(
            classify(unsafe_entry.clone(), exact.clone()),
            RecoveryDecision::Unavailable(RecoveryReason::UnsafeDestination)
        );
        assert_eq!(
            classify(absent.clone(), unsafe_entry.clone()),
            RecoveryDecision::Unavailable(RecoveryReason::UnsafeStage)
        );
        assert_eq!(
            classify(exact.clone(), unsafe_entry),
            RecoveryDecision::NeedsAttention(RecoveryReason::UnsafeStage)
        );
    }
}

#[test]
fn validated_pending_journal_feeds_b4b_recovery_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let personal = temp.path().join("personal");
    std::fs::create_dir(&personal).unwrap();
    let personal_dir =
        cap_std::fs::Dir::open_ambient_dir(&personal, cap_std::ambient_authority()).unwrap();

    let journal = validated_journal(&journal_for(PACK_BYTES));
    std::fs::write(
        personal.join(CONTENT_INSTALL_INDEX),
        journal.encode().unwrap(),
    )
    .unwrap();

    let ContentInstallJournalInspection::Validated(inspected) =
        inspect_content_install_journal(&personal_dir)
    else {
        panic!("expected a validated pending journal");
    };
    assert_eq!(inspected, journal);

    let stage_path = temp.path().join("instances-v1");
    std::fs::create_dir(&stage_path).unwrap();
    let stage_dir =
        cap_std::fs::Dir::open_ambient_dir(&stage_path, cap_std::ambient_authority()).unwrap();
    std::fs::write(stage_path.join(inspected.stage_name()), PACK_BYTES).unwrap();
    let observation =
        observe_content_file(&stage_dir, &inspected.stage_name(), &inspected.identity);
    assert_eq!(
        classify_content_install_recovery(
            &inspected,
            TargetPresence::Present,
            ContentPresence::Absent,
            inspected.recovery_presence(&observation),
        ),
        RecoveryDecision::ReadyToCommit
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unix_no_replace {
    use super::*;
    use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
    use cap_std::fs::{Dir, OpenOptions};
    use rustix::fs::{renameat_with, RenameFlags};
    use rustix::io::Errno;
    use std::io::Write;

    pub(super) fn publish_destination(
        stages: &Dir,
        stage: &str,
        target: &Dir,
        name: &str,
    ) -> rustix::io::Result<()> {
        renameat_with(stages, stage, target, name, RenameFlags::NOREPLACE)
    }

    fn seed_file(dir: &Dir, name: &str, bytes: &[u8]) {
        let mut options = OpenOptions::new();
        options
            .write(true)
            .create_new(true)
            .follow(FollowSymlinks::No);
        let mut file = dir.open_with(name, &options).unwrap();
        file.write_all(bytes).unwrap();
        file.sync_all().unwrap();
        assert_eq!(file.metadata().unwrap().nlink(), 1);
    }

    // Both pinned parents and every stage name are private to this test.
    // No production lease, crash durability or cross-device fallback is implied.
    fn exercise_move(competitor: Option<&[u8]>) {
        let fixture = Fixture::new();
        let root = Dir::open_ambient_dir(&fixture.root, cap_std::ambient_authority()).unwrap();
        root.create_dir("personal").unwrap();
        let personal = root.open_dir_nofollow("personal").unwrap();
        let bytes = journal_for(PACK_BYTES).encode().unwrap();
        seed_file(&personal, CONTENT_INSTALL_INDEX, &bytes);
        let inspect = || {
            assert_eq!(personal.read(CONTENT_INSTALL_INDEX).unwrap(), bytes);
            let ContentInstallJournalInspection::Validated(journal) =
                inspect_content_install_journal(&personal)
            else {
                panic!("expected the original validated pending journal");
            };
            journal
        };
        let journal = inspect();
        let stages = &fixture.stage_dir;
        let stage = journal.stage_name();
        seed_file(stages, &stage, PACK_BYTES);
        let destination = journal.target().unwrap();
        let carbon_profiles::InstallTarget::Instance { profile, .. } = &destination else {
            panic!("expected the fixture's instance target");
        };
        let relative = format!("{profile}/game/{}", destination.folder());
        stages.create_dir_all(&relative).unwrap();
        let target = stages.open_dir_nofollow(&relative).unwrap();
        assert_eq!(
            stages.dir_metadata().unwrap().dev(),
            target.dir_metadata().unwrap().dev()
        );

        let decision = |record: &ContentInstallJournal| {
            let observe = |dir: &Dir, name: &str| {
                record.recovery_presence(&observe_content_file(dir, name, &record.identity))
            };
            classify_content_install_recovery(
                record,
                TargetPresence::Present,
                observe(&target, &record.file_name),
                observe(stages, &record.stage_name()),
            )
        };
        assert_eq!(decision(&journal), RecoveryDecision::ReadyToCommit);
        let name = journal.file_name.as_str();
        // The collision happens after observation so a preflight existence
        // check alone cannot satisfy the test.
        if let Some(existing) = competitor {
            seed_file(&target, name, existing);
        }
        let moved = publish_destination(stages, &stage, &target, name);
        let reopened = inspect();
        if moved.is_err() {
            assert_eq!(stages.read(&stage).unwrap(), PACK_BYTES);
        }
        if let Some(existing) = competitor {
            assert_eq!(target.read(name).unwrap(), existing);
            assert_eq!(moved, Err(Errno::EXIST));
            assert_eq!(
                decision(&reopened),
                RecoveryDecision::NeedsAttention(RecoveryReason::DifferentDestination)
            );
        } else {
            if moved.is_err() {
                assert_eq!(decision(&reopened), RecoveryDecision::ReadyToCommit);
            }
            moved.expect("no-replace publication unavailable on this filesystem");
            assert_eq!(target.read(name).unwrap(), PACK_BYTES);
            assert_eq!(
                decision(&reopened),
                RecoveryDecision::Completed {
                    remove_stage: false
                }
            );
        }
    }

    #[test]
    fn publishes_a_complete_stage_and_preserves_the_journal() {
        exercise_move(None);
    }

    #[test]
    fn late_collision_preserves_the_destination_stage_and_journal() {
        exercise_move(Some(b"another pack"));
    }
}
