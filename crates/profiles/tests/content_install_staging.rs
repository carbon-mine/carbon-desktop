//! Public B2/B3 composition fixture for additional-content installs.
//!
//! Test-only evidence: this file composes the shipped B2 journal codec and
//! pure recovery classifier with the shipped B3 read-only file observer. It
//! never publishes a journal, never renames a stage into a destination, never
//! opens the personal library lock and never contacts a provider.
//!
//! Exercise the public `carbon_profiles` contract without fixture-local
//! identity conversions or recovery decisions.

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

const PACK_BYTES: &[u8] = b"synthetic staged resource pack";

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
