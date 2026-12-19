/* SPDX-License-Identifier: MPL-2.0 */
//! Read-only planning, recovery classification and file observation for one
//! additional-content file.
//!
//! The planner turns the #376 install review into a deterministic decision. It
//! selects no writable path, reads no file beyond the inventory snapshot the
//! caller already holds, and performs no download, install or provider-rights
//! decision. `Ready` is a point-in-time statement, not a capability: an
//! eventual executor must revalidate the destination under its own lock.
//!
//! Two #376 review outcomes need an explicit planner order:
//!
//! - A kind/target mismatch is `Blocked(TargetMismatch)`. Target shape is
//!   therefore checked before the review, which would otherwise return
//!   `Review(TargetMismatch)` first and make the refusal unreachable.
//! - A missing SHA-512 is `Blocked(DigestMissing)`. `InstallReviewReason` has no
//!   digest variant, and a missing digest describes malformed caller input
//!   rather than an inventory condition.

use crate::additional_install::{
    review_additional_content_install, ExistingContent, InstallReview, InstallReviewReason,
    InstallTarget, NameAlias,
};
use crate::content::{ordinary, ContentCategory, ContentEntry};
use crate::{targets, WorldId};
use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt};
use carbon_compat::content_target::{ContentScope, ContentTargetIssue};
use carbon_compat::{
    is_safe_path_component, paths, ContentKind, FileOrigin, Sha1Digest, Sha512Digest,
};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest, Sha512};
use std::fmt;
use std::io::Read;
use uuid::Uuid;

/// Exact-version file identity for one additional-content transfer.
///
/// The name, size, digests and origin come from the fresh exact-version
/// metadata; nothing is guessed from a URL or file name. Digests stay as text
/// because [`carbon_compat::FileIdentity`] is not serializable and a missing
/// SHA-512 must remain representable as a refusal.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContentTransfer {
    pub file_name: String,
    pub size: u64,
    /// Required SHA-512. Absent or malformed text is `DigestMissing`.
    pub sha512: String,
    pub sha1: Option<String>,
    /// Canonical HTTPS origin declared for these exact bytes.
    pub origin: FileOrigin,
}

/// Recorded catalog verdict. Evidence, not authority.
///
/// This is a caller-supplied record of an `Eligible` acquisition verdict. The
/// planner checks origin equality and HTTPS, but it cannot re-derive source
/// rights; authority stays with `carbon_catalog::acquisition_eligibility`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProviderConsent {
    /// `SourceId` as text.
    pub source: String,
    pub offer_id: String,
    pub generation: u64,
    pub file_origin: FileOrigin,
}

/// The authorization a plan was built from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InstallAuthorization {
    /// A caller-supplied record of a provider eligibility verdict.
    Provider(ProviderConsent),
    /// Deterministic fixture authorization. A release build cannot name it.
    #[cfg(test)]
    Synthetic,
}

/// An explicit reason a plan is refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContentInstallBlocker {
    /// The #376 review's own target issue, preserved unchanged.
    Target(ContentTargetIssue),
    /// No authorization value was supplied.
    ConsentMissing,
    /// The recorded consent origin does not match the transfer origin.
    OriginMismatch,
    /// The transfer origin is not an HTTPS origin.
    OriginNotHttps,
    /// The transfer carries no usable SHA-512.
    DigestMissing,
    /// The target shape does not match the content kind.
    TargetMismatch,
}

/// A deterministic, read-only install decision.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ContentInstallDecision {
    /// The plan is eligible. Nothing has been written or downloaded.
    Ready(ContentInstallPlan),
    /// The destination already holds an aliased name; replacement needs an
    /// explicit caller decision and is never implicit.
    Conflict {
        target: InstallTarget,
        file_name: String,
        existing: ContentEntry,
        alias: NameAlias,
    },
    /// The destination snapshot cannot prove absence or representability.
    Review {
        target: Option<InstallTarget>,
        file_name: String,
        reason: InstallReviewReason,
    },
    /// The request is refused before any destination work.
    Blocked {
        target: Option<InstallTarget>,
        blocker: ContentInstallBlocker,
    },
}

/// One eligible install. It carries no transaction identity: stage and backup
/// names belong to the executor that creates them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContentInstallPlan {
    pub target: InstallTarget,
    pub transfer: ContentTransfer,
    pub authorization: InstallAuthorization,
}

/// Plan one additional-content install without touching the filesystem.
///
/// `kind` is the catalog's validated content kind, `target` the requested
/// destination and `existing` a read-only inventory snapshot of that same
/// destination. The planner reuses
/// [`review_additional_content_install`](crate::review_additional_content_install)
/// for target and name comparison and adds its own `.zip` transfer policy,
/// authorization record checks and digest presence check.
///
/// The target shape is checked first, then the snapshot must describe exactly
/// the requested target. After that the #376 review is preserved unchanged.
pub fn plan_content_install(
    kind: ContentKind,
    target: InstallTarget,
    transfer: ContentTransfer,
    authorization: Option<InstallAuthorization>,
    existing: Option<&ExistingContent>,
) -> ContentInstallDecision {
    // Target shape first: the review maps a kind mismatch to
    // Review(TargetMismatch), so running it first would shadow this refusal.
    if !target_accepts(kind, &target) {
        return ContentInstallDecision::Blocked {
            target: Some(target),
            blocker: ContentInstallBlocker::TargetMismatch,
        };
    }
    // The review derives its target from `existing`. A snapshot of another
    // destination must never yield a plan for `target`.
    if existing.is_some_and(|existing| existing.target() != &target) {
        return ContentInstallDecision::Blocked {
            target: Some(target),
            blocker: ContentInstallBlocker::TargetMismatch,
        };
    }

    match review_additional_content_install(kind, &transfer.file_name, None, existing) {
        InstallReview::Blocked { target, issue } => {
            return ContentInstallDecision::Blocked {
                target,
                blocker: ContentInstallBlocker::Target(issue),
            };
        }
        InstallReview::Review {
            target,
            file_name,
            reason,
        } => {
            return ContentInstallDecision::Review {
                target,
                file_name,
                reason,
            };
        }
        InstallReview::Conflict {
            target,
            file_name,
            existing,
            alias,
        } => {
            return ContentInstallDecision::Conflict {
                target,
                file_name,
                existing,
                alias,
            };
        }
        InstallReview::Ready { .. } => {}
    }

    // The review already proved a bounded, safe leaf for this destination.
    // The archive-only policy is the planner's own, additional rule.
    if !zip_archive(&transfer.file_name) {
        return ContentInstallDecision::Review {
            target: Some(target),
            file_name: transfer.file_name,
            reason: InstallReviewReason::UnrepresentableFileName,
        };
    }

    let Some(authorization) = authorization else {
        return ContentInstallDecision::Blocked {
            target: Some(target),
            blocker: ContentInstallBlocker::ConsentMissing,
        };
    };
    match &authorization {
        InstallAuthorization::Provider(consent) => {
            if !consent.file_origin.matches_origin(transfer.origin.as_str()) {
                return ContentInstallDecision::Blocked {
                    target: Some(target),
                    blocker: ContentInstallBlocker::OriginMismatch,
                };
            }
        }
        #[cfg(test)]
        InstallAuthorization::Synthetic => {}
    }
    if !transfer.origin.is_https() {
        return ContentInstallDecision::Blocked {
            target: Some(target),
            blocker: ContentInstallBlocker::OriginNotHttps,
        };
    }
    if Sha512Digest::parse(&transfer.sha512).is_err() {
        return ContentInstallDecision::Blocked {
            target: Some(target),
            blocker: ContentInstallBlocker::DigestMissing,
        };
    }

    ContentInstallDecision::Ready(ContentInstallPlan {
        target,
        transfer,
        authorization,
    })
}

/// The canonical target shape for a content kind.
///
/// A world accepts only datapacks, and an instance accepts only the category
/// of its kind. `Instance{DataPacks}` is constructible but never accepted.
fn target_accepts(kind: ContentKind, target: &InstallTarget) -> bool {
    match (ContentScope::for_kind(kind), target) {
        (Some(ContentScope::World), InstallTarget::World { .. }) => true,
        (Some(ContentScope::Instance), InstallTarget::Instance { category, .. }) => {
            ContentCategory::for_kind(kind) == Some(*category)
        }
        _ => false,
    }
}

/// Whether the file name is a `.zip` archive, compared ASCII case-insensitively.
fn zip_archive(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
}

/// The fixed personal-library document that records one pending install.
///
/// The name is shared with the executor so the codec and the publisher cannot
/// drift apart. `profile_bootstrap::publish` accepts this stem and requires the
/// sibling next name to be the stem plus `.next`.
pub const CONTENT_INSTALL_INDEX: &str = "content-install.json";
/// The staged sibling of [`CONTENT_INSTALL_INDEX`].
pub const CONTENT_INSTALL_NEXT: &str = "content-install.next";
/// Upper bound for one encoded journal.
///
/// A worst-case display name of 120 characters costs at most 720 bytes when
/// JSON-escaped. The target (a UUID plus a category or a bounded directory
/// label), the keys, the transaction UUID and a SHA-512 plus optional SHA-1
/// stay well below 1 KiB, so 8 KiB leaves several KiB of headroom while staying
/// far below the publisher's own 4 MiB index cap.
pub const MAX_CONTENT_INSTALL_BYTES: usize = 8192;

/// The journal version this codec reads and writes.
const CONTENT_INSTALL_VERSION: u32 = 1;

/// The target shape recorded in a journal.
///
/// The wire form is one flat object so an unknown key is always refused rather
/// than silently accepted by a nested alternative. Which optional fields are
/// legal is decided in [`ContentInstallTarget::install_target`], not by serde.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentInstallTarget {
    pub kind: ContentInstallTargetKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<ContentCategory>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
}

/// The two additional-content destinations a journal can name.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContentInstallTargetKind {
    Instance,
    World,
}

impl ContentInstallTarget {
    /// The validated install target, or a refusal for any other shape.
    ///
    /// An instance target carries exactly a profile and a resource-pack or
    /// shader-pack category; the datapacks instance folder is never a valid
    /// destination. A world target carries exactly an instance and a bounded
    /// save directory. Both reuse the target types the planner already uses.
    pub fn install_target(&self) -> Result<InstallTarget, ContentInstallJournalError> {
        match self.kind {
            ContentInstallTargetKind::Instance => {
                if self.instance.is_some() || self.directory.is_some() {
                    return Err(ContentInstallJournalError::InvalidTarget);
                }
                let profile = self
                    .profile
                    .ok_or(ContentInstallJournalError::InvalidTarget)?;
                let category = self
                    .category
                    .ok_or(ContentInstallJournalError::InvalidTarget)?;
                let kind = match category {
                    ContentCategory::ResourcePacks => ContentKind::ResourcePack,
                    ContentCategory::ShaderPacks => ContentKind::ShaderPack,
                    ContentCategory::DataPacks => {
                        return Err(ContentInstallJournalError::InvalidTarget);
                    }
                };
                let target = InstallTarget::Instance { profile, category };
                target_accepts(kind, &target)
                    .then_some(target)
                    .ok_or(ContentInstallJournalError::InvalidTarget)
            }
            ContentInstallTargetKind::World => {
                if self.profile.is_some() || self.category.is_some() {
                    return Err(ContentInstallJournalError::InvalidTarget);
                }
                let instance = self
                    .instance
                    .ok_or(ContentInstallJournalError::InvalidTarget)?;
                let directory = self
                    .directory
                    .as_deref()
                    .ok_or(ContentInstallJournalError::InvalidTarget)?;
                if !valid_world_directory(directory) {
                    return Err(ContentInstallJournalError::InvalidTarget);
                }
                Ok(InstallTarget::world(WorldId::new(instance, directory)))
            }
        }
    }
}

/// A world directory is a bounded label that is one path component.
///
/// This mirrors [`crate::content::world_data_packs`], which matches the label
/// against one save entry, and additionally refuses separators so a journal can
/// never point outside the saves directory.
fn valid_world_directory(directory: &str) -> bool {
    targets::valid_label(directory, 255)
        && directory != "."
        && directory != ".."
        && !directory.contains(['/', '\\'])
}

/// The exact bytes a journal expects at its destination.
///
/// This is a wire DTO, not [`carbon_compat::FileIdentity`]: the digest text is
/// kept so an absent or malformed digest stays representable as a refusal, and
/// the catalog type stays in memory. The executor hashes the destination and
/// compares it with this record; a name match alone is never a match.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentIdentity {
    pub size: u64,
    /// Required SHA-512, lowercase hexadecimal.
    pub sha512: String,
    /// Optional SHA-1, lowercase hexadecimal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha1: Option<String>,
}

impl ContentIdentity {
    /// Whether two identities describe the same exact bytes.
    ///
    /// Size and SHA-512 must agree. A recorded SHA-1 must agree too; if only
    /// one side records SHA-1 the identities are not proven equal, so the
    /// classifier keeps the ambiguity instead of guessing.
    pub fn matches(&self, other: &Self) -> bool {
        self.size == other.size
            && self.sha512 == other.sha512
            && match (&self.sha1, &other.sha1) {
                (Some(left), Some(right)) => left == right,
                (None, None) => true,
                _ => false,
            }
    }
}

/// A complete, bounded read of one ordinary file.
///
/// The digests use the same typed wrappers as
/// [`carbon_compat::FileIdentity`], so a future executor can compare an
/// observation with an in-memory catalog identity without re-parsing text.
/// A local observation says nothing about provider origin or authorization.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservedFileIdentity {
    size: u64,
    sha1: Sha1Digest,
    sha512: Sha512Digest,
}

impl ObservedFileIdentity {
    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn sha1(&self) -> &Sha1Digest {
        &self.sha1
    }

    pub fn sha512(&self) -> &Sha512Digest {
        &self.sha512
    }

    /// Whether this complete observation proves `expected`.
    ///
    /// Digest parsers accept either case. Compare the canonical observed
    /// digests against each check present in the expected record. The
    /// separate journal-to-journal comparison remains strict.
    pub fn matches(&self, expected: &ContentIdentity) -> bool {
        self.size == expected.size
            && self.sha512.as_str().eq_ignore_ascii_case(&expected.sha512)
            && expected
                .sha1
                .as_deref()
                .is_none_or(|sha1| self.sha1.as_str().eq_ignore_ascii_case(sha1))
    }
}

/// One bounded, no-follow observation of a file named under a capability.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ContentFileObservation {
    /// No entry with this name exists in the directory.
    Absent,
    /// An ordinary regular file was read completely and matches `expected`.
    Exact(ObservedFileIdentity),
    /// An ordinary regular file was read completely but does not match.
    Different(ObservedFileIdentity),
    /// The entry is larger than `expected.size`. At most one byte past the
    /// bound was read, so no complete identity is claimed.
    Exceeded,
    /// A symbolic link, reparse point, directory, special file, unsafe name or an
    /// unreadable entry. Nothing was followed and no identity is claimed.
    Unavailable,
}

/// One ordinary file opened relative to a pinned directory.
enum OrdinaryFile {
    /// No entry with this name exists.
    Absent,
    /// An ordinary regular file, pinned by its opened handle.
    Open(cap_std::fs::File),
    /// A symbolic link, reparse point, directory, special file, unsafe name or an
    /// unreadable entry. Nothing was followed.
    Unavailable,
}

/// Open one ordinary regular file under `folder` without following links.
///
/// The pre-open metadata check refuses symbolic links, reparse points,
/// directories and special files. The handle metadata check confirms that the
/// opened handle is an ordinary regular file.
fn open_ordinary_file(folder: &cap_std::fs::Dir, file_name: &str) -> OrdinaryFile {
    if !is_safe_path_component(file_name) {
        return OrdinaryFile::Unavailable;
    }
    let metadata = match folder.symlink_metadata(file_name) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return OrdinaryFile::Absent;
        }
        Err(_) => return OrdinaryFile::Unavailable,
    };
    if !metadata.is_file() || !ordinary(&metadata) {
        return OrdinaryFile::Unavailable;
    }
    let mut options = cap_std::fs::OpenOptions::new();
    options.read(true);
    options.follow(FollowSymlinks::No);
    // Do not wait for a writer if the entry becomes a FIFO before open.
    #[cfg(unix)]
    cap_fs_ext::OpenOptionsSyncExt::nonblock(&mut options, true);
    let file = match folder.open_with(file_name, &options) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return OrdinaryFile::Absent;
        }
        Err(_) => return OrdinaryFile::Unavailable,
    };
    match file.metadata() {
        Ok(metadata) if metadata.is_file() && ordinary(&metadata) => OrdinaryFile::Open(file),
        _ => OrdinaryFile::Unavailable,
    }
}

/// Observe one file name under `folder` without following links.
///
/// The read is bounded by `expected.size`: at most one byte beyond it is
/// consumed. `Exact` requires the complete file and agreement of size,
/// SHA-512 and, when the expected record carries one, SHA-1. A name match
/// alone is never a match, and a digest of a prefix is never reported as a
/// file identity.
pub fn observe_content_file(
    folder: &cap_std::fs::Dir,
    file_name: &str,
    expected: &ContentIdentity,
) -> ContentFileObservation {
    let mut file = match open_ordinary_file(folder, file_name) {
        OrdinaryFile::Open(file) => file,
        OrdinaryFile::Absent => return ContentFileObservation::Absent,
        OrdinaryFile::Unavailable => return ContentFileObservation::Unavailable,
    };

    let mut sha1 = Sha1::new();
    let mut sha512 = Sha512::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut read_total = 0u64;
    let limit = expected.size.saturating_add(1);
    while read_total < limit {
        let want = (limit - read_total).min(buffer.len() as u64) as usize;
        match file.read(&mut buffer[..want]) {
            Ok(0) => break,
            Ok(read) => {
                sha1.update(&buffer[..read]);
                sha512.update(&buffer[..read]);
                read_total += read as u64;
            }
            Err(_) => return ContentFileObservation::Unavailable,
        }
    }
    if read_total > expected.size {
        return ContentFileObservation::Exceeded;
    }

    let observed = ObservedFileIdentity {
        size: read_total,
        sha1: Sha1Digest::parse(&hex::encode(sha1.finalize()))
            .expect("a SHA-1 digest is 40 lowercase hex digits"),
        sha512: Sha512Digest::parse(&hex::encode(sha512.finalize()))
            .expect("a SHA-512 digest is 128 lowercase hex digits"),
    };
    if observed.matches(expected) {
        ContentFileObservation::Exact(observed)
    } else {
        ContentFileObservation::Different(observed)
    }
}

/// What one read-only inspection of the pending install journal found.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ContentInstallJournalInspection {
    /// No canonical record. A staged `.next` sibling is outside this observation.
    /// The inspector only reads [`CONTENT_INSTALL_INDEX`].
    Absent,
    /// The canonical record was read completely and accepted by the codec.
    Validated(ContentInstallJournal),
    /// The canonical record was readable but refused by the codec.
    Refused(ContentInstallJournalError),
    /// The canonical name is a symbolic link, reparse point, directory, special file,
    /// unsafe name or an unreadable entry. Nothing was followed or changed.
    Unavailable,
}

/// Inspect the pending install journal in an already pinned personal
/// directory.
///
/// This is explicitly invoked and strictly read-only: it never initializes
/// the directory, reads or changes the profile index, takes a lifecycle lock,
/// publishes or removes a journal, or runs recovery. At most
/// [`MAX_CONTENT_INSTALL_BYTES`] plus one byte is read, so an oversized record
/// is refused without being loaded.
pub fn inspect_content_install_journal(
    folder: &cap_std::fs::Dir,
) -> ContentInstallJournalInspection {
    let file = match open_ordinary_file(folder, CONTENT_INSTALL_INDEX) {
        OrdinaryFile::Open(file) => file,
        OrdinaryFile::Absent => return ContentInstallJournalInspection::Absent,
        OrdinaryFile::Unavailable => return ContentInstallJournalInspection::Unavailable,
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_CONTENT_INSTALL_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return ContentInstallJournalInspection::Unavailable;
    }
    match ContentInstallJournal::decode(&bytes) {
        Ok(journal) => ContentInstallJournalInspection::Validated(journal),
        Err(error) => ContentInstallJournalInspection::Refused(error),
    }
}

/// One bounded, offline recovery record for a pending additional-content
/// install.
///
/// It deliberately carries no origin, provider, source, offer, generation,
/// consent or authorization: those are in-memory planner inputs and recovery
/// never re-derives rights. It also carries no absolute path, display label,
/// timestamp or profile name. The destination path is derived by the executor
/// from [`ContentInstallTarget::install_target`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContentInstallJournal {
    pub version: u32,
    pub transaction: Uuid,
    pub target: ContentInstallTarget,
    pub file_name: String,
    pub identity: ContentIdentity,
}

impl ContentInstallJournal {
    /// The stage leaf for this transaction, independent of the pack's name.
    pub fn stage_name(&self) -> String {
        format!(".carbon-content-install-{}.stage", self.transaction)
    }

    /// Project a bounded observation for this journal's stage or destination
    /// into the evidence used by [`classify_content_install_recovery`].
    ///
    /// Recheck the observed size and digests against this journal even for
    /// an exact match. Only then retain the journal's digest spelling and
    /// optional SHA-1 for the classifier's strict identity comparison.
    pub fn recovery_presence(&self, observation: &ContentFileObservation) -> ContentPresence {
        match observation {
            ContentFileObservation::Absent => ContentPresence::Absent,
            ContentFileObservation::Exact(observed) if observed.matches(&self.identity) => {
                ContentPresence::Exact(self.identity.clone())
            }
            ContentFileObservation::Exact(observed)
            | ContentFileObservation::Different(observed) => {
                ContentPresence::Different(ContentIdentity {
                    size: observed.size(),
                    sha512: observed.sha512().as_str().to_owned(),
                    sha1: Some(observed.sha1().as_str().to_owned()),
                })
            }
            ContentFileObservation::Exceeded | ContentFileObservation::Unavailable => {
                ContentPresence::Unsafe
            }
        }
    }

    /// The validated install target this journal names.
    pub fn target(&self) -> Result<InstallTarget, ContentInstallJournalError> {
        self.target.install_target()
    }

    /// Check every field without touching the filesystem.
    pub fn validate(&self) -> Result<(), ContentInstallJournalError> {
        if self.version != CONTENT_INSTALL_VERSION {
            return Err(ContentInstallJournalError::UnsupportedVersion);
        }
        if self.transaction.get_version() != Some(uuid::Version::Random) {
            return Err(ContentInstallJournalError::InvalidTransaction);
        }
        let target = self.target()?;
        let file_name = &self.file_name;
        if crate::content::display_name(file_name).is_none()
            || !is_safe_path_component(file_name)
            || !zip_archive(file_name)
            || !paths::valid_path(&format!("{}/{}", target.folder(), file_name))
        {
            return Err(ContentInstallJournalError::InvalidFileName);
        }
        if Sha512Digest::parse(&self.identity.sha512).is_err()
            || self
                .identity
                .sha1
                .as_deref()
                .is_some_and(|sha1| Sha1Digest::parse(sha1).is_err())
        {
            return Err(ContentInstallJournalError::InvalidDigest);
        }
        Ok(())
    }

    /// Encode this journal, refusing anything that is not a valid record or
    /// that would exceed [`MAX_CONTENT_INSTALL_BYTES`].
    pub fn encode(&self) -> Result<Vec<u8>, ContentInstallJournalError> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|_| ContentInstallJournalError::Malformed)?;
        if bytes.len() > MAX_CONTENT_INSTALL_BYTES {
            return Err(ContentInstallJournalError::TooLarge);
        }
        Ok(bytes)
    }

    /// Decode one bounded journal.
    ///
    /// The bound is checked before parsing, so an oversized document is
    /// refused without being interpreted.
    pub fn decode(bytes: &[u8]) -> Result<Self, ContentInstallJournalError> {
        if bytes.len() > MAX_CONTENT_INSTALL_BYTES {
            return Err(ContentInstallJournalError::TooLarge);
        }
        let journal: Self =
            serde_json::from_slice(bytes).map_err(|_| ContentInstallJournalError::Malformed)?;
        journal.validate()?;
        Ok(journal)
    }
}

/// An explicit reason a journal is refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContentInstallJournalError {
    /// The encoded document exceeds [`MAX_CONTENT_INSTALL_BYTES`].
    TooLarge,
    /// The bytes are not the exact journal JSON shape.
    Malformed,
    /// `version` is not the supported journal version (1).
    UnsupportedVersion,
    /// `transaction` is not a v4 UUID.
    InvalidTransaction,
    /// The target fields do not form one accepted destination.
    InvalidTarget,
    /// The file name is unsafe, unbounded or not a `.zip`.
    InvalidFileName,
    /// The SHA-512 is missing or malformed, or a recorded SHA-1 is malformed.
    InvalidDigest,
}

impl fmt::Display for ContentInstallJournalError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::TooLarge => "The content install journal is too large.",
            Self::Malformed => "The content install journal is malformed.",
            Self::UnsupportedVersion => "The content install journal version is unsupported.",
            Self::InvalidTransaction => "The content install journal transaction is invalid.",
            Self::InvalidTarget => "The content install journal target is invalid.",
            Self::InvalidFileName => "The content install journal file name is invalid.",
            Self::InvalidDigest => "The content install journal digest is invalid.",
        })
    }
}

impl std::error::Error for ContentInstallJournalError {}

/// What the executor observed at the target directory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TargetPresence {
    /// The target directory exists and is usable.
    Present,
    /// The target directory does not exist.
    Missing,
    /// The target exists but is not a usable directory (a link, a file or an
    /// unreadable path).
    Invalid,
}

/// What the executor observed at the destination or stage path.
///
/// `Exact` and `Different` are the caller's comparison with the journal
/// identity; the carried identity is retained so the classifier can compare
/// stage and destination itself. `Unsafe` covers a link, a special file, an
/// unreadable path or a file that exceeded the observation bound.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ContentPresence {
    Absent,
    Exact(ContentIdentity),
    Different(ContentIdentity),
    Unsafe,
}

/// Why recovery cannot complete without a human or a later retry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryReason {
    /// The journal target or the observed target is not usable.
    InvalidTarget,
    /// The journal target directory is gone.
    MissingTarget,
    /// The destination is unsafe to inspect or touch.
    UnsafeDestination,
    /// The destination changed and must not be replaced or deleted.
    DifferentDestination,
    /// The destination claims to be exact but does not match the journal.
    DestinationDiffers,
    /// The stage does not hold the journal's exact bytes.
    StageDiffers,
    /// The stage is unsafe to inspect or remove.
    UnsafeStage,
}

/// The pure recovery decision.
///
/// No variant removes or replaces a destination. `Completed { remove_stage:
/// true }` is the only cleanup this contract allows, and only when both the
/// destination and the stage hold the journal's exact identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryDecision {
    /// The transaction is already settled. Remove the stage only when asked.
    Completed { remove_stage: bool },
    /// The destination is absent and the stage holds the exact bytes, so a
    /// no-replace commit may proceed.
    ReadyToCommit,
    /// Neither destination nor stage exists; nothing is left to do.
    RolledBack,
    /// Preserve the journal and every artifact; never retry with a replace.
    NeedsAttention(RecoveryReason),
    /// The target or the destination cannot be safely handled now.
    Unavailable(RecoveryReason),
}

/// Classify one observed recovery state without touching the filesystem.
///
/// The table is ordered: an unusable target or destination wins over a stage
/// observation, and a different destination always wins over the stage. The
/// journal's identity anchors every comparison, so a caller label alone never
/// proves that the destination or stage is the expected file.
pub fn classify_content_install_recovery(
    journal: &ContentInstallJournal,
    target: TargetPresence,
    destination: ContentPresence,
    stage: ContentPresence,
) -> RecoveryDecision {
    if journal.target().is_err() {
        return RecoveryDecision::Unavailable(RecoveryReason::InvalidTarget);
    }
    match target {
        TargetPresence::Invalid => {
            return RecoveryDecision::Unavailable(RecoveryReason::InvalidTarget);
        }
        TargetPresence::Missing => {
            return RecoveryDecision::Unavailable(RecoveryReason::MissingTarget);
        }
        TargetPresence::Present => {}
    }
    match destination {
        ContentPresence::Unsafe => {
            return RecoveryDecision::Unavailable(RecoveryReason::UnsafeDestination);
        }
        ContentPresence::Different(_) => {
            return RecoveryDecision::NeedsAttention(RecoveryReason::DifferentDestination);
        }
        ContentPresence::Exact(identity) => {
            if !identity.matches(&journal.identity) {
                return RecoveryDecision::NeedsAttention(RecoveryReason::DestinationDiffers);
            }
            return match stage {
                ContentPresence::Absent => RecoveryDecision::Completed {
                    remove_stage: false,
                },
                ContentPresence::Exact(staged) if staged.matches(&journal.identity) => {
                    RecoveryDecision::Completed { remove_stage: true }
                }
                ContentPresence::Exact(_) | ContentPresence::Different(_) => {
                    RecoveryDecision::NeedsAttention(RecoveryReason::StageDiffers)
                }
                ContentPresence::Unsafe => {
                    RecoveryDecision::NeedsAttention(RecoveryReason::UnsafeStage)
                }
            };
        }
        ContentPresence::Absent => {}
    }
    match stage {
        ContentPresence::Absent => RecoveryDecision::RolledBack,
        ContentPresence::Exact(staged) if staged.matches(&journal.identity) => {
            RecoveryDecision::ReadyToCommit
        }
        ContentPresence::Exact(_) | ContentPresence::Different(_) => {
            RecoveryDecision::NeedsAttention(RecoveryReason::StageDiffers)
        }
        ContentPresence::Unsafe => RecoveryDecision::Unavailable(RecoveryReason::UnsafeStage),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{content_inventory, world_data_packs, ContentEntryKind, WorldId};
    use std::{fs, path::Path, path::PathBuf};
    use uuid::Uuid;

    fn profile(root: &Path) -> Uuid {
        crate::seed_review_library(root, false).unwrap();
        crate::list(root).unwrap()[0].id
    }

    fn game(root: &Path, id: Uuid) -> PathBuf {
        root.join("instances-v1").join(id.to_string()).join("game")
    }

    fn instance(root: &Path, id: Uuid, kind: ContentKind) -> ExistingContent {
        let inventory = content_inventory(root, id).unwrap();
        ExistingContent::from_inventory(&inventory, id, kind).unwrap()
    }

    fn world(root: &Path, world: &WorldId) -> ExistingContent {
        let folder = world_data_packs(root, world).unwrap();
        ExistingContent::from_world(&folder, world.clone())
    }

    fn transfer(name: &str) -> ContentTransfer {
        transfer_from(
            name,
            FileOrigin::https("https://cdn.example.test/content.zip").unwrap(),
        )
    }

    fn transfer_from(name: &str, origin: FileOrigin) -> ContentTransfer {
        ContentTransfer {
            file_name: name.into(),
            size: 123,
            sha512: "a".repeat(128),
            sha1: None,
            origin,
        }
    }

    fn synthetic() -> Option<InstallAuthorization> {
        Some(InstallAuthorization::Synthetic)
    }

    fn instance_target(id: Uuid, category: ContentCategory) -> InstallTarget {
        InstallTarget::Instance {
            profile: id,
            category,
        }
    }

    fn tree(root: &Path) -> Vec<(PathBuf, Option<u64>)> {
        fn walk(base: &Path, directory: &Path, out: &mut Vec<(PathBuf, Option<u64>)>) {
            for entry in fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                let relative = path.strip_prefix(base).unwrap().to_path_buf();
                let metadata = fs::symlink_metadata(&path).unwrap();
                if metadata.is_dir() {
                    out.push((relative, None));
                    walk(base, &path, out);
                } else {
                    out.push((relative, Some(metadata.len())));
                }
            }
        }
        let mut out = Vec::new();
        walk(root, root, &mut out);
        out.sort();
        out
    }

    /// A read-only revalidation must leave no transaction artifact behind.
    fn assert_no_install_artifacts(root: &Path) {
        for (relative, _) in tree(root) {
            let name = relative.file_name().unwrap().to_string_lossy();
            assert!(
                !name.starts_with(".carbon-")
                    && !name.ends_with(".stage")
                    && !name.ends_with(".backup")
                    && !name.contains("content-install"),
                "unexpected install artifact: {relative:?}"
            );
        }
    }

    #[test]
    fn revalidates_a_planned_instance_target_under_the_writer_lock() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();

        let target = InstallTarget::instance(id, ContentKind::ResourcePack).unwrap();
        let (_lock, _library) = crate::storage::open(root).unwrap();

        let inventory = crate::content::content_inventory_locked(root, id).unwrap();
        let content =
            ExistingContent::from_inventory(&inventory, id, ContentKind::ResourcePack).unwrap();
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer("Forest.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Ready(ContentInstallPlan {
                target: target.clone(),
                transfer: transfer("Forest.zip"),
                authorization: InstallAuthorization::Synthetic,
            })
        );

        // A file created while the writer lock is held is seen by the next
        // inventory, so the plan is re-decided from fresh state.
        fs::write(packs.join("Forest.zip"), b"inert").unwrap();
        let inventory = crate::content::content_inventory_locked(root, id).unwrap();
        let content =
            ExistingContent::from_inventory(&inventory, id, ContentKind::ResourcePack).unwrap();
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer("Forest.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Conflict {
                target,
                file_name: "Forest.zip".into(),
                existing: ContentEntry {
                    name: "Forest.zip".into(),
                    kind: ContentEntryKind::Zip,
                },
                alias: NameAlias::ExactName,
            }
        );
        assert_no_install_artifacts(root);
    }

    #[test]
    fn revalidates_a_planned_world_target_under_the_writer_lock() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let save = game(root, id).join("saves").join("Valley");
        fs::create_dir_all(&save).unwrap();
        fs::write(save.join("level.dat"), b"synthetic save marker").unwrap();
        let packs = save.join("datapacks");
        fs::create_dir(&packs).unwrap();
        let world = WorldId::new(id, "Valley");

        let target = InstallTarget::world(world.clone());
        let (_lock, _library) = crate::storage::open(root).unwrap();

        let folder = crate::content::world_data_packs_locked(root, &world).unwrap();
        let content = ExistingContent::from_world(&folder, world.clone());
        assert_eq!(
            plan_content_install(
                ContentKind::DataPack,
                target.clone(),
                transfer("Forest.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Ready(ContentInstallPlan {
                target: target.clone(),
                transfer: transfer("Forest.zip"),
                authorization: InstallAuthorization::Synthetic,
            })
        );

        fs::write(packs.join("Forest.zip"), b"inert").unwrap();
        let folder = crate::content::world_data_packs_locked(root, &world).unwrap();
        let content = ExistingContent::from_world(&folder, world);
        assert_eq!(
            plan_content_install(
                ContentKind::DataPack,
                target,
                transfer("Forest.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Conflict {
                target: InstallTarget::world(WorldId::new(id, "Valley")),
                file_name: "Forest.zip".into(),
                existing: ContentEntry {
                    name: "Forest.zip".into(),
                    kind: ContentEntryKind::Zip,
                },
                alias: NameAlias::ExactName,
            }
        );
        assert_no_install_artifacts(root);
    }

    #[test]
    fn target_shape_is_checked_before_the_review() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let shader = game(root, id).join("shaderpacks");
        fs::create_dir_all(&shader).unwrap();
        fs::write(shader.join("Forest.zip"), []).unwrap();

        let shader_content = instance(root, id, ContentKind::ShaderPack);
        // #376 alone returns Review(TargetMismatch) for this pair...
        assert!(matches!(
            crate::review_additional_content_install(
                ContentKind::ResourcePack,
                "Forest.zip",
                None,
                Some(&shader_content),
            ),
            InstallReview::Review {
                reason: InstallReviewReason::TargetMismatch,
                ..
            }
        ));
        // ...so the planner refuses the impossible target before it is shadowed.
        let shader_target = instance_target(id, ContentCategory::ShaderPacks);
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                shader_target.clone(),
                transfer("Forest.zip"),
                synthetic(),
                Some(&shader_content),
            ),
            ContentInstallDecision::Blocked {
                target: Some(shader_target),
                blocker: ContentInstallBlocker::TargetMismatch,
            }
        );

        // A datapack never installs into an instance, even the datapacks one.
        let data_target = instance_target(id, ContentCategory::DataPacks);
        assert_eq!(
            plan_content_install(
                ContentKind::DataPack,
                data_target.clone(),
                transfer("Forest.zip"),
                synthetic(),
                None,
            ),
            ContentInstallDecision::Blocked {
                target: Some(data_target),
                blocker: ContentInstallBlocker::TargetMismatch,
            }
        );

        // A world target is only for datapacks.
        let valley = WorldId::new(id, "Valley");
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                InstallTarget::world(valley.clone()),
                transfer("Forest.zip"),
                synthetic(),
                None,
            ),
            ContentInstallDecision::Blocked {
                target: Some(InstallTarget::world(valley)),
                blocker: ContentInstallBlocker::TargetMismatch,
            }
        );

        // Kinds outside the additional-content flow accept no target.
        for kind in [ContentKind::Mod, ContentKind::Modpack, ContentKind::Plugin] {
            assert!(matches!(
                plan_content_install(
                    kind,
                    instance_target(id, ContentCategory::ResourcePacks),
                    transfer("Forest.zip"),
                    synthetic(),
                    None,
                ),
                ContentInstallDecision::Blocked {
                    blocker: ContentInstallBlocker::TargetMismatch,
                    ..
                }
            ));
        }
    }

    #[test]
    fn an_inventory_snapshot_for_another_target_is_blocked() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        for directory in ["Valley", "Peaks"] {
            let save = game(root, id).join("saves").join(directory);
            fs::create_dir_all(&save).unwrap();
            fs::write(save.join("level.dat"), b"synthetic save marker").unwrap();
        }
        let valley = WorldId::new(id, "Valley");
        let peaks = WorldId::new(id, "Peaks");
        let valley_content = world(root, &valley);

        // #376 alone would plan Valley from a Valley snapshot...
        assert!(matches!(
            crate::review_additional_content_install(
                ContentKind::DataPack,
                "Forest.zip",
                None,
                Some(&valley_content),
            ),
            InstallReview::Ready { .. }
        ));
        // ...so a Peaks request must refuse a Valley snapshot.
        assert_eq!(
            plan_content_install(
                ContentKind::DataPack,
                InstallTarget::world(peaks.clone()),
                transfer("Forest.zip"),
                synthetic(),
                Some(&valley_content),
            ),
            ContentInstallDecision::Blocked {
                target: Some(InstallTarget::world(peaks)),
                blocker: ContentInstallBlocker::TargetMismatch,
            }
        );
    }

    #[test]
    fn a_complete_empty_or_unrelated_destination_is_ready() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        fs::create_dir_all(game(root, id)).unwrap();

        let target = InstallTarget::instance(id, ContentKind::ResourcePack).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer("Forest.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Ready(ContentInstallPlan {
                target: target.clone(),
                transfer: transfer("Forest.zip"),
                authorization: InstallAuthorization::Synthetic,
            })
        );

        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        fs::write(packs.join("Birch.zip"), []).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);
        for name in ["Forest.zip", "Forest.ZIP"] {
            assert!(matches!(
                plan_content_install(
                    ContentKind::ResourcePack,
                    target.clone(),
                    transfer(name),
                    synthetic(),
                    Some(&content),
                ),
                ContentInstallDecision::Ready(_)
            ));
        }
    }

    #[test]
    fn conflicts_from_the_shared_review_are_preserved() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        fs::write(packs.join("Forest.zip"), []).unwrap();
        fs::write(packs.join("Birch.ZIP"), []).unwrap();
        fs::create_dir(packs.join("Spruce")).unwrap();

        let content = instance(root, id, ContentKind::ResourcePack);
        let target = InstallTarget::instance(id, ContentKind::ResourcePack).unwrap();
        let entry = |name: &str, kind| ContentEntry {
            name: name.into(),
            kind,
        };
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer("Forest.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Conflict {
                target: target.clone(),
                file_name: "Forest.zip".into(),
                existing: entry("Forest.zip", ContentEntryKind::Zip),
                alias: NameAlias::ExactName,
            }
        );
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer("birch.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Conflict {
                target: target.clone(),
                file_name: "birch.zip".into(),
                existing: entry("Birch.ZIP", ContentEntryKind::Zip),
                alias: NameAlias::CaseOnly,
            }
        );
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target,
                transfer("Spruce.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Conflict {
                target: InstallTarget::instance(id, ContentKind::ResourcePack).unwrap(),
                file_name: "Spruce.zip".into(),
                existing: entry("Spruce", ContentEntryKind::Directory),
                alias: NameAlias::PackIdentity,
            }
        );
    }

    #[test]
    fn incomplete_and_unavailable_inventories_are_reviewed() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        for index in 0..300 {
            fs::write(packs.join(format!("pack-{index:03}.zip")), []).unwrap();
        }
        let target = InstallTarget::instance(id, ContentKind::ResourcePack).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer("Forest.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Review {
                target: Some(target.clone()),
                file_name: "Forest.zip".into(),
                reason: InstallReviewReason::IncompleteInventory,
            }
        );

        let other = tempfile::tempdir().unwrap();
        let root = other.path();
        let id = profile(root);
        let game = game(root, id);
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("resourcepacks"), b"not a directory").unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                InstallTarget::instance(id, ContentKind::ResourcePack).unwrap(),
                transfer("Forest.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Review {
                target: Some(InstallTarget::instance(id, ContentKind::ResourcePack).unwrap()),
                file_name: "Forest.zip".into(),
                reason: InstallReviewReason::UnavailableInventory,
            }
        );

        // A missing game root is unavailable, never an empty folder.
        let missing = tempfile::tempdir().unwrap();
        let root = missing.path();
        let id = profile(root);
        let content = instance(root, id, ContentKind::ShaderPack);
        assert_eq!(
            plan_content_install(
                ContentKind::ShaderPack,
                InstallTarget::instance(id, ContentKind::ShaderPack).unwrap(),
                transfer("Soft.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Review {
                target: Some(InstallTarget::instance(id, ContentKind::ShaderPack).unwrap()),
                file_name: "Soft.zip".into(),
                reason: InstallReviewReason::UnavailableInventory,
            }
        );
        assert!(!root.join("instances-v1").exists());
    }

    #[test]
    fn a_review_target_issue_is_preserved_as_a_blocker() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        // A well-shaped world target without a readable snapshot still cannot
        // prove the world exists, so #376 blocks the missing selection.
        assert_eq!(
            plan_content_install(
                ContentKind::DataPack,
                InstallTarget::world(WorldId::new(id, "Valley")),
                transfer("Forest.zip"),
                synthetic(),
                None,
            ),
            ContentInstallDecision::Blocked {
                target: None,
                blocker: ContentInstallBlocker::Target(ContentTargetIssue::MissingWorldSelection),
            }
        );
    }

    #[test]
    fn only_zip_file_names_are_planned() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        fs::create_dir_all(game(root, id)).unwrap();
        let target = InstallTarget::instance(id, ContentKind::ResourcePack).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);
        for name in ["Forest.jar", "Forest", ".zip", "Forest.tar.gz"] {
            assert_eq!(
                plan_content_install(
                    ContentKind::ResourcePack,
                    target.clone(),
                    transfer(name),
                    synthetic(),
                    Some(&content),
                ),
                ContentInstallDecision::Review {
                    target: Some(target.clone()),
                    file_name: name.into(),
                    reason: InstallReviewReason::UnrepresentableFileName,
                }
            );
        }
    }

    #[test]
    fn missing_consent_is_blocked() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        fs::create_dir_all(game(root, id)).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                InstallTarget::instance(id, ContentKind::ResourcePack).unwrap(),
                transfer("Forest.zip"),
                None,
                Some(&content),
            ),
            ContentInstallDecision::Blocked {
                target: Some(InstallTarget::instance(id, ContentKind::ResourcePack).unwrap()),
                blocker: ContentInstallBlocker::ConsentMissing,
            }
        );
    }

    #[test]
    fn provider_consent_must_match_an_https_transfer() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        fs::create_dir_all(game(root, id)).unwrap();
        let target = InstallTarget::instance(id, ContentKind::ResourcePack).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);
        let origin = FileOrigin::https("https://cdn.example.test/pack.zip").unwrap();
        let consent = ProviderConsent {
            source: "synthetic-source".into(),
            offer_id: "offer-1".into(),
            generation: 7,
            file_origin: origin.clone(),
        };

        // Path and query are not part of the origin identity.
        assert!(matches!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer_from("Forest.zip", origin),
                Some(InstallAuthorization::Provider(consent.clone())),
                Some(&content),
            ),
            ContentInstallDecision::Ready(_)
        ));

        let other = ProviderConsent {
            file_origin: FileOrigin::https("https://other.example.test/pack.zip").unwrap(),
            ..consent
        };
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer("Forest.zip"),
                Some(InstallAuthorization::Provider(other)),
                Some(&content),
            ),
            ContentInstallDecision::Blocked {
                target: Some(target.clone()),
                blocker: ContentInstallBlocker::OriginMismatch,
            }
        );

        // The transfer origin itself must still pass the HTTPS policy.
        let http = FileOrigin::declared("http://cdn.example.test/pack.zip").unwrap();
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer_from("Forest.zip", http),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Blocked {
                target: Some(target),
                blocker: ContentInstallBlocker::OriginNotHttps,
            }
        );
    }

    #[test]
    fn a_missing_or_malformed_sha512_is_a_hard_blocker() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        fs::create_dir_all(game(root, id)).unwrap();
        let target = InstallTarget::instance(id, ContentKind::ResourcePack).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);

        for bad in ["", "abc", &"z".repeat(128)] {
            let mut transfer = transfer("Forest.zip");
            transfer.sha512 = bad.into();
            assert_eq!(
                plan_content_install(
                    ContentKind::ResourcePack,
                    target.clone(),
                    transfer,
                    synthetic(),
                    Some(&content),
                ),
                ContentInstallDecision::Blocked {
                    target: Some(target.clone()),
                    blocker: ContentInstallBlocker::DigestMissing,
                }
            );
        }
    }

    #[test]
    fn a_world_target_reuses_the_world_inventory() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        for directory in ["Valley", "Peaks"] {
            let save = game(root, id).join("saves").join(directory);
            fs::create_dir_all(&save).unwrap();
            fs::write(save.join("level.dat"), b"synthetic save marker").unwrap();
        }
        let valley_packs = game(root, id).join("saves/Valley/datapacks");
        fs::create_dir_all(&valley_packs).unwrap();
        fs::write(valley_packs.join("Forest.zip"), []).unwrap();

        let valley = WorldId::new(id, "Valley");
        let peaks = WorldId::new(id, "Peaks");
        let valley_content = world(root, &valley);
        let peaks_content = world(root, &peaks);
        assert_eq!(
            plan_content_install(
                ContentKind::DataPack,
                InstallTarget::world(valley.clone()),
                transfer("Forest.zip"),
                synthetic(),
                Some(&valley_content),
            ),
            ContentInstallDecision::Conflict {
                target: InstallTarget::world(valley),
                file_name: "Forest.zip".into(),
                existing: ContentEntry {
                    name: "Forest.zip".into(),
                    kind: ContentEntryKind::Zip,
                },
                alias: NameAlias::ExactName,
            }
        );
        assert_eq!(
            plan_content_install(
                ContentKind::DataPack,
                InstallTarget::world(peaks.clone()),
                transfer("Forest.zip"),
                synthetic(),
                Some(&peaks_content),
            ),
            ContentInstallDecision::Ready(ContentInstallPlan {
                target: InstallTarget::world(peaks),
                transfer: transfer("Forest.zip"),
                authorization: InstallAuthorization::Synthetic,
            })
        );

        // An unreadable world stays a review, not an empty destination.
        let unavailable =
            ExistingContent::unavailable(InstallTarget::world(WorldId::new(id, "Missing")));
        assert!(matches!(
            plan_content_install(
                ContentKind::DataPack,
                InstallTarget::world(WorldId::new(id, "Missing")),
                transfer("Forest.zip"),
                synthetic(),
                Some(&unavailable),
            ),
            ContentInstallDecision::Review {
                reason: InstallReviewReason::UnavailableInventory,
                ..
            }
        ));
    }

    #[test]
    fn planning_writes_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        fs::write(packs.join("Forest.zip"), b"inert").unwrap();

        let before = tree(root);
        let target = InstallTarget::instance(id, ContentKind::ResourcePack).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);
        for name in [
            "Forest.zip",
            "Forest",
            "forest.zip",
            "Birch.zip",
            "Birch.jar",
        ] {
            let _ = plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer(name),
                synthetic(),
                Some(&content),
            );
        }
        assert_eq!(tree(root), before);
    }
}

#[cfg(test)]
mod journal_tests {
    use super::*;
    use std::fs;

    fn profile() -> Uuid {
        Uuid::parse_str("11111111-1111-4111-8111-111111111111").unwrap()
    }

    fn world_instance() -> Uuid {
        Uuid::parse_str("22222222-2222-4222-8222-222222222222").unwrap()
    }

    fn transaction() -> Uuid {
        Uuid::parse_str("33333333-3333-4333-8333-333333333333").unwrap()
    }

    fn instance_target() -> ContentInstallTarget {
        ContentInstallTarget {
            kind: ContentInstallTargetKind::Instance,
            profile: Some(profile()),
            category: Some(ContentCategory::ResourcePacks),
            instance: None,
            directory: None,
        }
    }

    fn world_target() -> ContentInstallTarget {
        ContentInstallTarget {
            kind: ContentInstallTargetKind::World,
            profile: None,
            category: None,
            instance: Some(world_instance()),
            directory: Some("Valley".into()),
        }
    }

    fn identity() -> ContentIdentity {
        ContentIdentity {
            size: 12345,
            sha512: "a".repeat(128),
            sha1: Some("b".repeat(40)),
        }
    }

    fn journal() -> ContentInstallJournal {
        ContentInstallJournal {
            version: 1,
            transaction: transaction(),
            target: instance_target(),
            file_name: "Forest.zip".into(),
            identity: identity(),
        }
    }

    fn value(journal: &ContentInstallJournal) -> serde_json::Value {
        serde_json::to_value(journal).unwrap()
    }

    fn decode_value(
        value: serde_json::Value,
    ) -> Result<ContentInstallJournal, ContentInstallJournalError> {
        ContentInstallJournal::decode(&serde_json::to_vec(&value).unwrap())
    }

    #[test]
    fn journal_round_trips_and_stays_below_the_bound() {
        let mut instance = journal();
        assert_eq!(
            instance.target().unwrap(),
            InstallTarget::Instance {
                profile: profile(),
                category: ContentCategory::ResourcePacks,
            }
        );
        let bytes = instance.encode().unwrap();
        assert!(bytes.len() <= MAX_CONTENT_INSTALL_BYTES);
        assert_eq!(ContentInstallJournal::decode(&bytes).unwrap(), instance);

        instance.target = world_target();
        instance.identity.sha1 = None;
        assert_eq!(
            instance.target().unwrap(),
            InstallTarget::world(WorldId::new(world_instance(), "Valley"))
        );
        let bytes = instance.encode().unwrap();
        assert!(bytes.len() <= MAX_CONTENT_INSTALL_BYTES);
        assert_eq!(ContentInstallJournal::decode(&bytes).unwrap(), instance);

        // A 120-character display name is the worst case the inventory allows.
        let mut longest = journal();
        longest.file_name = format!("{}.zip", "a".repeat(116));
        assert_eq!(longest.file_name.len(), 120);
        assert!(longest.encode().unwrap().len() <= MAX_CONTENT_INSTALL_BYTES);
    }

    #[test]
    fn journal_wire_shape_is_exact_and_carries_no_authorization() {
        let text = String::from_utf8(journal().encode().unwrap()).unwrap();
        assert_eq!(
            text,
            format!(
                concat!(
                    "{{\"version\":1,\"transaction\":\"{}\",",
                    "\"target\":{{\"kind\":\"instance\",\"profile\":\"{}\",",
                    "\"category\":\"resourcePacks\"}},",
                    "\"fileName\":\"Forest.zip\",",
                    "\"identity\":{{\"size\":12345,\"sha512\":\"{}\",\"sha1\":\"{}\"}}}}"
                ),
                transaction(),
                profile(),
                identity().sha512,
                identity().sha1.unwrap(),
            )
        );
        // No planner authorization or acquisition record leaks into the wire.
        for forbidden in [
            "origin",
            "authorization",
            "provider",
            "consent",
            "source",
            "offer",
            "generation",
        ] {
            let key = format!("\"{forbidden}\"");
            assert!(!text.contains(&key), "unexpected field: {forbidden}");
        }
    }

    #[test]
    fn journal_rejects_unknown_fields_and_wrong_shapes() {
        let mut unknown = value(&journal());
        unknown["origin"] = "https://cdn.example.test/content.zip".into();
        assert_eq!(
            decode_value(unknown),
            Err(ContentInstallJournalError::Malformed)
        );

        let mut unknown_target = value(&journal());
        unknown_target["target"]["folder"] = "resourcepacks".into();
        assert_eq!(
            decode_value(unknown_target),
            Err(ContentInstallJournalError::Malformed)
        );

        let mut unknown_identity = value(&journal());
        unknown_identity["identity"]["sha256"] = "c".repeat(64).into();
        assert_eq!(
            decode_value(unknown_identity),
            Err(ContentInstallJournalError::Malformed)
        );

        // An instance target carries no world fields.
        let mut instance_with_directory = value(&journal());
        instance_with_directory["target"]["directory"] = "Valley".into();
        assert_eq!(
            decode_value(instance_with_directory),
            Err(ContentInstallJournalError::InvalidTarget)
        );

        // The instance datapacks folder is never an additional-content target.
        let mut instance_datapacks = value(&journal());
        instance_datapacks["target"]["category"] = "dataPacks".into();
        assert_eq!(
            decode_value(instance_datapacks),
            Err(ContentInstallJournalError::InvalidTarget)
        );

        let mut missing_category = value(&journal());
        missing_category["target"]
            .as_object_mut()
            .unwrap()
            .remove("category");
        assert_eq!(
            decode_value(missing_category),
            Err(ContentInstallJournalError::InvalidTarget)
        );

        // A world target carries no instance category.
        let mut world = journal();
        world.target = world_target();
        world.identity.sha1 = None;
        let mut world_with_category = value(&world);
        world_with_category["target"]["category"] = "dataPacks".into();
        assert_eq!(
            decode_value(world_with_category),
            Err(ContentInstallJournalError::InvalidTarget)
        );

        let mut world_missing_directory = value(&world);
        world_missing_directory["target"]
            .as_object_mut()
            .unwrap()
            .remove("directory");
        assert_eq!(
            decode_value(world_missing_directory),
            Err(ContentInstallJournalError::InvalidTarget)
        );

        for directory in ["..", ".", "a/b", "a\\b"] {
            let mut escaped = value(&world);
            escaped["target"]["directory"] = directory.into();
            assert_eq!(
                decode_value(escaped),
                Err(ContentInstallJournalError::InvalidTarget),
                "{directory}"
            );
        }

        let mut unknown_kind = value(&journal());
        unknown_kind["target"]["kind"] = "mod".into();
        assert_eq!(
            decode_value(unknown_kind),
            Err(ContentInstallJournalError::Malformed)
        );

        let mut missing_sha512 = value(&journal());
        missing_sha512["identity"]
            .as_object_mut()
            .unwrap()
            .remove("sha512");
        assert_eq!(
            decode_value(missing_sha512),
            Err(ContentInstallJournalError::Malformed)
        );
    }

    #[test]
    fn journal_rejects_bad_names_digests_version_and_transaction() {
        let mut version = value(&journal());
        version["version"] = 2.into();
        assert_eq!(
            decode_value(version),
            Err(ContentInstallJournalError::UnsupportedVersion)
        );

        let mut transaction = value(&journal());
        transaction["transaction"] = "33333333-3333-1333-8333-333333333333".into();
        assert_eq!(
            decode_value(transaction),
            Err(ContentInstallJournalError::InvalidTransaction)
        );

        for name in [
            "Forest.jar",
            "Forest",
            ".zip",
            "../Forest.zip",
            "Forest/zip",
            "CON.zip",
        ] {
            let mut bad_name = value(&journal());
            bad_name["fileName"] = name.into();
            assert_eq!(
                decode_value(bad_name),
                Err(ContentInstallJournalError::InvalidFileName),
                "{name}"
            );
        }

        for sha512 in ["", "abc", &"z".repeat(128)] {
            let mut bad_digest = value(&journal());
            bad_digest["identity"]["sha512"] = sha512.into();
            assert_eq!(
                decode_value(bad_digest),
                Err(ContentInstallJournalError::InvalidDigest),
                "{sha512}"
            );
        }

        for sha1 in ["", "abc", &"z".repeat(40)] {
            let mut bad_digest = value(&journal());
            bad_digest["identity"]["sha1"] = sha1.into();
            assert_eq!(
                decode_value(bad_digest),
                Err(ContentInstallJournalError::InvalidDigest),
                "{sha1}"
            );
        }
    }

    #[test]
    fn journal_decode_refuses_oversized_bytes() {
        assert_eq!(
            ContentInstallJournal::decode(&vec![b' '; MAX_CONTENT_INSTALL_BYTES + 1]),
            Err(ContentInstallJournalError::TooLarge)
        );
        let mut padded = journal().encode().unwrap();
        padded.resize(MAX_CONTENT_INSTALL_BYTES + 1, b' ');
        assert_eq!(
            ContentInstallJournal::decode(&padded),
            Err(ContentInstallJournalError::TooLarge)
        );
    }

    #[test]
    fn journal_names_are_publishable() {
        let temp = tempfile::tempdir().unwrap();
        let bytes = journal().encode().unwrap();
        carbon_profile_bootstrap::publish(
            temp.path(),
            CONTENT_INSTALL_INDEX,
            CONTENT_INSTALL_NEXT,
            &bytes,
        )
        .unwrap();
        assert_eq!(
            std::fs::read(temp.path().join(CONTENT_INSTALL_INDEX)).unwrap(),
            bytes
        );
        assert!(!temp.path().join(CONTENT_INSTALL_NEXT).exists());
    }

    #[test]
    fn decision_table_preserves_ambiguity_and_never_replaces() {
        let journal = journal();
        let expected = journal.identity.clone();
        let other = ContentIdentity {
            size: expected.size + 1,
            ..expected.clone()
        };
        let no_sha1 = ContentIdentity {
            sha1: None,
            ..expected.clone()
        };
        let present = TargetPresence::Present;
        let exact = || ContentPresence::Exact(expected.clone());
        let different = || ContentPresence::Different(other.clone());
        let absent = || ContentPresence::Absent;
        let unsafe_presence = || ContentPresence::Unsafe;

        assert_eq!(
            classify_content_install_recovery(
                &journal,
                TargetPresence::Invalid,
                absent(),
                absent()
            ),
            RecoveryDecision::Unavailable(RecoveryReason::InvalidTarget)
        );
        assert_eq!(
            classify_content_install_recovery(
                &journal,
                TargetPresence::Missing,
                absent(),
                absent()
            ),
            RecoveryDecision::Unavailable(RecoveryReason::MissingTarget)
        );
        assert_eq!(
            classify_content_install_recovery(&journal, present, unsafe_presence(), absent()),
            RecoveryDecision::Unavailable(RecoveryReason::UnsafeDestination)
        );
        assert_eq!(
            classify_content_install_recovery(&journal, present, different(), absent()),
            RecoveryDecision::NeedsAttention(RecoveryReason::DifferentDestination)
        );
        assert_eq!(
            classify_content_install_recovery(&journal, present, exact(), absent()),
            RecoveryDecision::Completed {
                remove_stage: false
            }
        );
        assert_eq!(
            classify_content_install_recovery(&journal, present, exact(), exact()),
            RecoveryDecision::Completed { remove_stage: true }
        );
        assert_eq!(
            classify_content_install_recovery(
                &journal,
                present,
                exact(),
                ContentPresence::Exact(other.clone())
            ),
            RecoveryDecision::NeedsAttention(RecoveryReason::StageDiffers)
        );
        // A missing SHA-1 on one side is not proof of sameness.
        assert_eq!(
            classify_content_install_recovery(
                &journal,
                present,
                exact(),
                ContentPresence::Exact(no_sha1)
            ),
            RecoveryDecision::NeedsAttention(RecoveryReason::StageDiffers)
        );
        assert_eq!(
            classify_content_install_recovery(&journal, present, exact(), different()),
            RecoveryDecision::NeedsAttention(RecoveryReason::StageDiffers)
        );
        assert_eq!(
            classify_content_install_recovery(&journal, present, exact(), unsafe_presence()),
            RecoveryDecision::NeedsAttention(RecoveryReason::UnsafeStage)
        );
        assert_eq!(
            classify_content_install_recovery(&journal, present, absent(), exact()),
            RecoveryDecision::ReadyToCommit
        );
        assert_eq!(
            classify_content_install_recovery(
                &journal,
                present,
                absent(),
                ContentPresence::Exact(other.clone())
            ),
            RecoveryDecision::NeedsAttention(RecoveryReason::StageDiffers)
        );
        assert_eq!(
            classify_content_install_recovery(&journal, present, absent(), different()),
            RecoveryDecision::NeedsAttention(RecoveryReason::StageDiffers)
        );
        assert_eq!(
            classify_content_install_recovery(&journal, present, absent(), unsafe_presence()),
            RecoveryDecision::Unavailable(RecoveryReason::UnsafeStage)
        );
        assert_eq!(
            classify_content_install_recovery(&journal, present, absent(), absent()),
            RecoveryDecision::RolledBack
        );
        assert_eq!(
            classify_content_install_recovery(
                &journal,
                present,
                ContentPresence::Exact(other.clone()),
                absent()
            ),
            RecoveryDecision::NeedsAttention(RecoveryReason::DestinationDiffers)
        );

        // An invalid journal target is unavailable even if the observation lies.
        let mut invalid = journal.clone();
        invalid.target.category = Some(ContentCategory::DataPacks);
        assert_eq!(
            classify_content_install_recovery(&invalid, present, exact(), exact()),
            RecoveryDecision::Unavailable(RecoveryReason::InvalidTarget)
        );

        // Exhaustive invariant: a stage is removed only after both paths were
        // proven to be the journal's exact bytes. No branch touches a different
        // destination, and no branch removes a destination at all.
        let destinations = [
            absent(),
            exact(),
            ContentPresence::Exact(other.clone()),
            different(),
            unsafe_presence(),
        ];
        let stages = [
            absent(),
            exact(),
            ContentPresence::Exact(other.clone()),
            different(),
            unsafe_presence(),
        ];
        for target in [
            TargetPresence::Present,
            TargetPresence::Missing,
            TargetPresence::Invalid,
        ] {
            for destination in &destinations {
                for stage in &stages {
                    if let RecoveryDecision::Completed { remove_stage } =
                        classify_content_install_recovery(
                            &journal,
                            target,
                            destination.clone(),
                            stage.clone(),
                        )
                    {
                        assert!(matches!(destination, ContentPresence::Exact(_)));
                        assert_eq!(remove_stage, matches!(stage, ContentPresence::Exact(_)));
                    }
                }
            }
        }
    }
    fn pinned() -> (tempfile::TempDir, cap_std::fs::Dir) {
        let temp = tempfile::tempdir().unwrap();
        let dir =
            cap_std::fs::Dir::open_ambient_dir(temp.path(), cap_std::ambient_authority()).unwrap();
        (temp, dir)
    }

    /// Sorted (name, bytes or directory marker) snapshot of one flat folder.
    fn entries(root: &std::path::Path) -> Vec<(String, Option<Vec<u8>>)> {
        let mut out: Vec<_> = fs::read_dir(root)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                let bytes = path.is_file().then(|| fs::read(&path).unwrap());
                (name, bytes)
            })
            .collect();
        out.sort();
        out
    }

    #[test]
    fn inspection_accepts_a_canonical_record_and_preserves_the_folder() {
        let (temp, dir) = pinned();
        let journal = journal();
        fs::write(
            temp.path().join(CONTENT_INSTALL_INDEX),
            journal.encode().unwrap(),
        )
        .unwrap();
        // A staged sibling is never consulted while the canonical record exists.
        fs::write(temp.path().join(CONTENT_INSTALL_NEXT), b"staged").unwrap();
        let before = entries(temp.path());
        assert_eq!(
            inspect_content_install_journal(&dir),
            ContentInstallJournalInspection::Validated(journal)
        );
        assert_eq!(entries(temp.path()), before);
    }

    #[test]
    fn inspection_is_absent_without_the_canonical_record() {
        let (temp, dir) = pinned();
        assert_eq!(
            inspect_content_install_journal(&dir),
            ContentInstallJournalInspection::Absent
        );
        assert_eq!(entries(temp.path()), Vec::new());

        // A staged `.next` only is not a pending canonical record.
        fs::write(
            temp.path().join(CONTENT_INSTALL_NEXT),
            journal().encode().unwrap(),
        )
        .unwrap();
        let before = entries(temp.path());
        assert_eq!(
            inspect_content_install_journal(&dir),
            ContentInstallJournalInspection::Absent
        );
        assert_eq!(entries(temp.path()), before);
        assert!(!temp.path().join(CONTENT_INSTALL_INDEX).exists());
    }

    #[test]
    fn inspection_refuses_readable_but_invalid_records() {
        let (temp, dir) = pinned();
        let path = temp.path().join(CONTENT_INSTALL_INDEX);

        fs::write(&path, b"not a journal").unwrap();
        let before = entries(temp.path());
        assert_eq!(
            inspect_content_install_journal(&dir),
            ContentInstallJournalInspection::Refused(ContentInstallJournalError::Malformed)
        );
        assert_eq!(entries(temp.path()), before);

        fs::write(&path, vec![b' '; MAX_CONTENT_INSTALL_BYTES + 1]).unwrap();
        let before = entries(temp.path());
        assert_eq!(
            inspect_content_install_journal(&dir),
            ContentInstallJournalInspection::Refused(ContentInstallJournalError::TooLarge)
        );
        assert_eq!(entries(temp.path()), before);

        let mut unsupported = value(&journal());
        unsupported["version"] = 2.into();
        fs::write(&path, serde_json::to_vec(&unsupported).unwrap()).unwrap();
        assert_eq!(
            inspect_content_install_journal(&dir),
            ContentInstallJournalInspection::Refused(
                ContentInstallJournalError::UnsupportedVersion
            )
        );
    }

    #[test]
    fn inspection_reports_a_directory_as_unavailable() {
        let (temp, dir) = pinned();
        fs::create_dir(temp.path().join(CONTENT_INSTALL_INDEX)).unwrap();
        let before = entries(temp.path());
        assert_eq!(
            inspect_content_install_journal(&dir),
            ContentInstallJournalInspection::Unavailable
        );
        assert_eq!(entries(temp.path()), before);
    }

    #[cfg(unix)]
    #[test]
    fn inspection_never_follows_a_link() {
        use std::os::unix::fs::symlink;

        let (temp, dir) = pinned();
        let outside = temp.path().join("outside.json");
        fs::write(&outside, journal().encode().unwrap()).unwrap();
        symlink(&outside, temp.path().join(CONTENT_INSTALL_INDEX)).unwrap();
        let before = entries(temp.path());
        assert_eq!(
            inspect_content_install_journal(&dir),
            ContentInstallJournalInspection::Unavailable
        );
        assert_eq!(entries(temp.path()), before);
    }
}

#[cfg(test)]
mod observation_tests {
    use super::*;
    use std::fs;

    fn identity(bytes: &[u8]) -> ContentIdentity {
        ContentIdentity {
            size: bytes.len() as u64,
            sha512: hex::encode(Sha512::digest(bytes)),
            sha1: Some(hex::encode(Sha1::digest(bytes))),
        }
    }

    fn fixture() -> (tempfile::TempDir, cap_std::fs::Dir) {
        let temp = tempfile::tempdir().unwrap();
        let dir =
            cap_std::fs::Dir::open_ambient_dir(temp.path(), cap_std::ambient_authority()).unwrap();
        (temp, dir)
    }

    #[test]
    fn exact_regular_file_matches_its_identity() {
        let (temp, dir) = fixture();
        fs::write(temp.path().join("pack.zip"), b"synthetic pack").unwrap();
        let expected = identity(b"synthetic pack");
        match observe_content_file(&dir, "pack.zip", &expected) {
            ContentFileObservation::Exact(observed) => {
                assert_eq!(observed.size(), expected.size);
                assert_eq!(observed.sha512().as_str(), expected.sha512);
                assert_eq!(observed.sha1().as_str(), expected.sha1.as_deref().unwrap());
                assert!(observed.matches(&expected));
            }
            other => panic!("expected an exact observation, got {other:?}"),
        }
    }

    #[test]
    fn same_size_different_bytes_is_different() {
        let (temp, dir) = fixture();
        fs::write(temp.path().join("pack.zip"), b"synthetic PACk").unwrap();
        let expected = identity(b"synthetic pack");
        match observe_content_file(&dir, "pack.zip", &expected) {
            ContentFileObservation::Different(observed) => {
                assert_eq!(observed.size(), expected.size);
                assert!(!observed.matches(&expected));
            }
            other => panic!("expected a different observation, got {other:?}"),
        }
    }

    #[test]
    fn shorter_file_is_different_with_its_true_size() {
        let (temp, dir) = fixture();
        fs::write(temp.path().join("pack.zip"), b"short").unwrap();
        let expected = identity(b"a longer synthetic pack");
        match observe_content_file(&dir, "pack.zip", &expected) {
            ContentFileObservation::Different(observed) => {
                assert_eq!(observed.size(), 5);
                assert_eq!(observed.sha512().as_str(), identity(b"short").sha512);
            }
            other => panic!("expected a different observation, got {other:?}"),
        }
    }

    #[test]
    fn larger_file_is_exceeded_without_a_partial_identity() {
        let (temp, dir) = fixture();
        fs::write(temp.path().join("pack.zip"), vec![7u8; 64 * 1024 + 1]).unwrap();
        let expected = identity(b"tiny");
        assert_eq!(
            observe_content_file(&dir, "pack.zip", &expected),
            ContentFileObservation::Exceeded
        );
    }

    #[test]
    fn missing_name_is_absent() {
        let (_temp, dir) = fixture();
        assert_eq!(
            observe_content_file(&dir, "pack.zip", &identity(b"anything")),
            ContentFileObservation::Absent
        );
    }

    #[test]
    fn directory_and_unsafe_names_are_unavailable() {
        let (temp, dir) = fixture();
        fs::create_dir(temp.path().join("folder")).unwrap();
        assert_eq!(
            observe_content_file(&dir, "folder", &identity(b"anything")),
            ContentFileObservation::Unavailable
        );
        fs::write(temp.path().join("outside.zip"), b"outside").unwrap();
        assert_eq!(
            observe_content_file(&dir, "../outside.zip", &identity(b"outside")),
            ContentFileObservation::Unavailable
        );
    }

    #[test]
    fn a_complete_observation_proves_an_expected_record_without_sha1() {
        let (temp, dir) = fixture();
        fs::write(temp.path().join("pack.zip"), b"payload").unwrap();
        let mut expected = identity(b"payload");
        expected.sha1 = None;
        match observe_content_file(&dir, "pack.zip", &expected) {
            ContentFileObservation::Exact(observed) => {
                assert!(observed.matches(&expected));
            }
            other => panic!("expected an exact observation, got {other:?}"),
        }
    }

    #[test]
    fn complete_multibuffer_read_accepts_either_digest_case() {
        let (temp, dir) = fixture();
        let bytes = vec![7u8; 64 * 1024 + 1];
        fs::write(temp.path().join("pack.zip"), &bytes).unwrap();
        let mut expected = identity(&bytes);
        expected.sha512.make_ascii_uppercase();
        expected.sha1.as_mut().unwrap().make_ascii_uppercase();
        assert!(matches!(
            observe_content_file(&dir, "pack.zip", &expected),
            ContentFileObservation::Exact(_)
        ));
    }

    #[test]
    fn a_recorded_sha1_must_agree_even_when_size_and_sha512_match() {
        let (temp, dir) = fixture();
        fs::write(temp.path().join("pack.zip"), b"payload").unwrap();
        let mut expected = identity(b"payload");
        expected.sha1 = identity(b"another payload").sha1;
        assert!(matches!(
            observe_content_file(&dir, "pack.zip", &expected),
            ContentFileObservation::Different(_)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn link_is_unavailable_and_never_followed() {
        use std::os::unix::fs::symlink;

        let (temp, dir) = fixture();
        let target = temp.path().join("target.zip");
        fs::write(&target, b"payload").unwrap();
        symlink(&target, temp.path().join("link.zip")).unwrap();
        assert_eq!(
            observe_content_file(&dir, "link.zip", &identity(b"payload")),
            ContentFileObservation::Unavailable
        );
    }
}
