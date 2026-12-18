//! Public B2/B3 composition fixture for additional-content installs.
//!
//! Test-only evidence: this file composes the shipped B2 journal codec and
//! pure recovery classifier with the shipped B3 read-only file observer. It
//! never publishes a journal, never renames a stage into a destination, never
//! opens the personal library lock and never contacts a provider.
//!
//! It is deliberately an integration test so it may use only the public
//! `carbon_profiles` contract. That also records whether the next
//! implementation can be built without new exports.

use carbon_profiles::{
    classify_content_install_recovery, observe_content_file, ContentCategory,
    ContentFileObservation, ContentIdentity, ContentInstallJournal, ContentInstallTarget,
    ContentInstallTargetKind, ContentPresence, ObservedFileIdentity, RecoveryDecision,
    TargetPresence,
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
fn validated_journal(bytes: &[u8]) -> ContentInstallJournal {
    let encoded = journal_for(bytes).encode().unwrap();
    ContentInstallJournal::decode(&encoded).unwrap()
}

/// Stage names are derived from the transaction UUID.
///
/// No production helper exists yet; B4b must add one derivation shared by the
/// executor and recovery so a journal can never name a stage it did not create.
fn stage_name(journal: &ContentInstallJournal) -> String {
    format!(".carbon-content-install-{}.stage", journal.transaction)
}

/// Turn a complete observation into the identity the classifier compares.
///
/// The observer always records SHA-1, so this mapping is lossless for an
/// observed file. It is fixture-local on purpose: the production mapping is a
/// B4b decision.
fn recorded(observed: &ObservedFileIdentity) -> ContentIdentity {
    ContentIdentity {
        size: observed.size(),
        sha512: observed.sha512().as_str().to_owned(),
        sha1: Some(observed.sha1().as_str().to_owned()),
    }
}

/// The fixture's presence mapping.
///
/// `Exceeded` and `Unavailable` have no agreed presence yet; deciding them
/// here would pre-empt B4b, so the fixture refuses instead of guessing.
fn presence(observation: ContentFileObservation) -> ContentPresence {
    match observation {
        ContentFileObservation::Absent => ContentPresence::Absent,
        ContentFileObservation::Exact(observed) => ContentPresence::Exact(recorded(&observed)),
        ContentFileObservation::Different(observed) => {
            ContentPresence::Different(recorded(&observed))
        }
        ContentFileObservation::Exceeded | ContentFileObservation::Unavailable => {
            panic!("the B4a fixture does not decide this presence mapping")
        }
    }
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
    let journal = validated_journal(PACK_BYTES);
    let stage = stage_name(&journal);
    fixture.write_stage(&stage, PACK_BYTES);

    let observation = observe_content_file(&fixture.stage_dir, &stage, &journal.identity);
    let ContentFileObservation::Exact(observed) = observation else {
        panic!("expected an exact stage observation, got something else");
    };
    assert_eq!(observed.size(), journal.identity.size);
    assert!(observed.matches(&journal.identity));

    let decision = classify_content_install_recovery(
        &journal,
        TargetPresence::Present,
        ContentPresence::Absent,
        presence(ContentFileObservation::Exact(observed)),
    );
    assert_eq!(decision, RecoveryDecision::ReadyToCommit);
}
