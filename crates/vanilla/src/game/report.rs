//! Bounded, read-only summary over the shared `game-files-v1` metadata layer.
//!
//! This packet inspects existing generations, active receipts and the presence
//! of shared objects named by those generations. It assumes a stable,
//! single-writer, app-owned store snapshot. Only manifest and receipt leaf
//! files are opened without following links and checked again at open; their
//! path-based parents are checked before enumeration but are not pinned, and
//! object status is a stat observation. This is not a race-free view under
//! concurrent repair and is not a security boundary. The summary never hashes
//! payload bytes, takes a lock, writes, or scans another app-owned root.
//!
//! The summary is a local diagnostic. It omits roots, logical paths, version
//! strings, profile identifiers and payload digests. It reports coverage and
//! counts only, so the launcher can render it directly; presence remains
//! unverified and the observation is a local snapshot rather than a health or
//! repair verdict.

use super::{
    cache,
    plan::{safe_path, supported_label, MAX_LIBRARIES, MAX_UNIQUE_OBJECTS},
    Receipt, RECEIPT_BYTES,
};
use crate::valid_digest;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs::{self, OpenOptions},
    io::{self, Read},
    path::Path,
};
use uuid::Uuid;

pub(super) const GENERATION_LIMIT: usize = 1024;
pub(super) const RECEIPT_LIMIT: usize = 1024;
const MANIFEST_LIMIT: u64 = 32 * 1024 * 1024;
pub(super) const TOTAL_MANIFEST_LIMIT: u64 = 64 * 1024 * 1024;
pub(super) const REFERENCE_LIMIT: usize = 65_536;
/// Writer schema maximum: 32,768 asset paths + 2,048 libraries to 2 paths +
/// client/index/log. Repeated paths may share one object digest.
pub(super) const PLAN_PATH_LIMIT: usize = MAX_UNIQUE_OBJECTS + 2 * MAX_LIBRARIES + 3;

/// Coverage of the requested local snapshot. This is not a health verdict:
/// malformed or missing findings may still exist in a readable snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GameFileStoreState {
    /// The app-owned store directory does not exist for this library.
    NotPrepared,
    /// Every in-scope directory was readable and enumeration stayed in bounds.
    Readable,
    /// A bound omitted entries, bytes or references, or a fixed section is
    /// missing from an existing store.
    Partial,
    /// A directory or artifact could not be inspected safely.
    Unavailable,
}

/// Redacted, bounded summary of the app-owned `game-files-v1` store.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameFileStoreSummary {
    pub state: GameFileStoreState,
    pub generations: StoreGenerationCounts,
    pub receipts: StoreReceiptCounts,
    pub objects: StoreObjectCounts,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreGenerationCounts {
    pub scanned: usize,
    /// The entry exists and matched bounded, schema-shaped checks; no payload
    /// digest was verified.
    pub present_unverified: usize,
    pub malformed: usize,
    pub unavailable: usize,
    pub limit_reached: usize,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreReceiptCounts {
    pub scanned: usize,
    /// The receipt and its referenced generation matched bounded checks; no
    /// payload digest was verified.
    pub present_unverified: usize,
    pub malformed: usize,
    pub unavailable: usize,
    pub missing_generation: usize,
    pub malformed_generation: usize,
    pub unavailable_generation: usize,
    pub limit_reached: usize,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreObjectCounts {
    /// In-scope logical references, including repeated paths.
    pub referenced: usize,
    /// Unique in-scope digests checked for presence.
    pub unique: usize,
    /// The object path exists; no payload digest was verified.
    pub present_unverified: usize,
    pub missing: usize,
    pub unavailable: usize,
    /// Client JAR references whose bytes live outside this packet's scope.
    pub deferred: usize,
    pub truncated: bool,
}

/// Read the fixed `game-files-v1` metadata roots without creating, repairing or
/// deleting anything. Findings are returned as counts; unsafe or unreadable
/// storage is reported as unavailable rather than followed. This is intended
/// for a stable app-owned snapshot, not a race-free view of concurrent repair.
/// Returns `None` when `cancelled` becomes true. The result is a local support
/// snapshot: presence is unverified and no path, digest or profile identifier
/// leaves this service.
pub fn game_file_store_summary(
    root: &Path,
    cancelled: impl Fn() -> bool,
) -> Option<GameFileStoreSummary> {
    if cancelled() {
        return None;
    }
    let base = root.join("game-files-v1");
    let root_status = dir_status(&base);
    let mut manifest_budget = TOTAL_MANIFEST_LIMIT;

    let generations = scan_generations(&base, root_status, &mut manifest_budget, &cancelled)?;
    if cancelled() {
        return None;
    }
    let (receipts, receipts_container) = scan_receipts(
        &base,
        root_status,
        &generations.index,
        generations.container,
        generations.listing_truncated,
        &cancelled,
    )?;
    if cancelled() {
        return None;
    }
    let (objects, objects_container) = scan_objects(&base, root_status, &generations, &cancelled)?;
    if cancelled() {
        return None;
    }
    let state = store_state(
        root_status,
        generations.container,
        receipts_container,
        objects_container,
        &generations.counts,
        &receipts,
        &objects,
    );

    Some(GameFileStoreSummary {
        state,
        generations: generations.counts,
        receipts,
        objects,
    })
}

fn store_state(
    root_status: DirStatus,
    generations_container: SectionState,
    receipts_container: SectionState,
    objects_container: SectionState,
    generations: &StoreGenerationCounts,
    receipts: &StoreReceiptCounts,
    objects: &StoreObjectCounts,
) -> GameFileStoreState {
    if root_status == DirStatus::Absent {
        return GameFileStoreState::NotPrepared;
    }
    let unavailable = root_status == DirStatus::Unavailable
        || generations_container == SectionState::Unavailable
        || receipts_container == SectionState::Unavailable
        || objects_container == SectionState::Unavailable
        || generations.unavailable > 0
        || receipts.unavailable > 0
        || receipts.unavailable_generation > 0
        || objects.unavailable > 0;
    if unavailable {
        return GameFileStoreState::Unavailable;
    }
    let partial = generations.truncated
        || receipts.truncated
        || objects.truncated
        || generations.limit_reached > 0
        || receipts.limit_reached > 0
        || generations_container == SectionState::Absent
        || receipts_container == SectionState::Absent
        || objects_container == SectionState::Absent;
    if partial {
        GameFileStoreState::Partial
    } else {
        GameFileStoreState::Readable
    }
}

/// Whether a fixed app-owned directory could be observed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SectionState {
    Present,
    Absent,
    Unavailable,
}

/// Result for one generation or object reference.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ArtifactStatus {
    PresentUnverified,
    Missing,
    Malformed,
    Unavailable,
    LimitReached,
}

/// Receipt-specific outcome, including the referenced generation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReceiptStatus {
    PresentUnverified,
    MissingGeneration,
    MalformedGeneration,
    UnavailableGeneration,
    LimitReached,
}

struct GenerationScan {
    counts: StoreGenerationCounts,
    container: SectionState,
    index: BTreeMap<String, GenerationEntry>,
    listing_truncated: bool,
    referenced: usize,
    unique_objects: BTreeSet<String>,
    reference_truncated: bool,
    deferred: usize,
}

struct GenerationEntry {
    status: ArtifactStatus,
    version: Option<String>,
}

impl GenerationEntry {
    fn observed(status: ArtifactStatus) -> Self {
        Self {
            status,
            version: None,
        }
    }
}

fn scan_generations(
    base: &Path,
    root_status: DirStatus,
    manifest_budget: &mut u64,
    cancelled: &dyn Fn() -> bool,
) -> Option<GenerationScan> {
    let generations_dir = base.join("generations");
    let listing = section_listing(&generations_dir, root_status, GENERATION_LIMIT);
    let mut counts = StoreGenerationCounts {
        truncated: listing.truncated,
        ..StoreGenerationCounts::default()
    };
    let mut index = BTreeMap::new();
    let mut unique_objects = BTreeSet::new();
    let mut referenced = 0usize;
    let mut deferred = 0usize;
    let mut reference_truncated = false;

    for name in listing.names {
        if cancelled() {
            return None;
        }
        counts.scanned += 1;
        let path = generations_dir.join(&name);
        let Some(name) = name.to_str() else {
            counts.malformed += 1;
            continue;
        };
        let Some((platform, pin)) = generation_parts(name) else {
            counts.malformed += 1;
            continue;
        };
        let key = format!("{platform}-{pin}");
        match read_manifest(&path, manifest_budget, cancelled) {
            BoundedRead::Cancelled => return None,
            BoundedRead::Absent | BoundedRead::Unavailable => {
                counts.unavailable += 1;
                index.insert(key, GenerationEntry::observed(ArtifactStatus::Unavailable));
            }
            BoundedRead::TooLarge | BoundedRead::OverBudget => {
                counts.limit_reached += 1;
                counts.truncated = true;
                index.insert(key, GenerationEntry::observed(ArtifactStatus::LimitReached));
            }
            BoundedRead::Bytes(raw) => match serde_json::from_slice::<GenerationManifest>(&raw) {
                Ok(manifest) if manifest.valid(platform, pin) => {
                    counts.present_unverified += 1;
                    index.insert(
                        key,
                        GenerationEntry {
                            status: ArtifactStatus::PresentUnverified,
                            version: Some(manifest.version.clone()),
                        },
                    );
                    deferred += 1;
                    for digest in manifest.paths.values() {
                        if digest == &manifest.client_sha1 {
                            continue;
                        }
                        referenced += 1;
                        if unique_objects.contains(digest) {
                            continue;
                        }
                        if unique_objects.len() >= REFERENCE_LIMIT {
                            reference_truncated = true;
                            continue;
                        }
                        unique_objects.insert(digest.clone());
                    }
                }
                _ => {
                    counts.malformed += 1;
                    index.insert(key, GenerationEntry::observed(ArtifactStatus::Malformed));
                }
            },
        }
    }

    Some(GenerationScan {
        counts,
        container: listing.status.into(),
        index,
        listing_truncated: listing.truncated,
        referenced,
        unique_objects,
        reference_truncated,
        deferred,
    })
}

fn scan_receipts(
    base: &Path,
    root_status: DirStatus,
    generations: &BTreeMap<String, GenerationEntry>,
    generations_container: SectionState,
    generation_listing_truncated: bool,
    cancelled: &dyn Fn() -> bool,
) -> Option<(StoreReceiptCounts, SectionState)> {
    let active_dir = base.join("active");
    let listing = section_listing(&active_dir, root_status, RECEIPT_LIMIT);
    let mut counts = StoreReceiptCounts {
        truncated: listing.truncated,
        ..StoreReceiptCounts::default()
    };

    for name in listing.names {
        if cancelled() {
            return None;
        }
        counts.scanned += 1;
        let path = active_dir.join(&name);
        let Some(name) = name.to_str() else {
            counts.malformed += 1;
            continue;
        };
        let Some(stem) = name.strip_suffix(".json") else {
            counts.malformed += 1;
            continue;
        };
        let Ok(profile_id) = Uuid::parse_str(stem) else {
            counts.malformed += 1;
            continue;
        };
        match read_receipt(&path, cancelled) {
            BoundedRead::Cancelled => return None,
            BoundedRead::Absent | BoundedRead::Unavailable => counts.unavailable += 1,
            BoundedRead::TooLarge | BoundedRead::OverBudget => {
                counts.limit_reached += 1;
                counts.truncated = true;
            }
            BoundedRead::Bytes(raw) => match serde_json::from_slice::<Receipt>(&raw) {
                Ok(receipt) if valid_receipt(&receipt, profile_id) => {
                    let status = receipt_status(
                        &receipt,
                        generations,
                        generations_container,
                        generation_listing_truncated,
                    );
                    count_receipt(&mut counts, status);
                }
                _ => counts.malformed += 1,
            },
        }
    }

    Some((counts, listing.status.into()))
}

fn scan_objects(
    base: &Path,
    root_status: DirStatus,
    generations: &GenerationScan,
    cancelled: &dyn Fn() -> bool,
) -> Option<(StoreObjectCounts, SectionState)> {
    let objects_dir = base.join("objects");
    let container: SectionState = if root_status == DirStatus::Present {
        dir_status(&objects_dir).into()
    } else {
        root_status.into()
    };
    let mut counts = StoreObjectCounts {
        referenced: generations.referenced,
        unique: generations.unique_objects.len(),
        deferred: generations.deferred,
        truncated: generations.reference_truncated || generations.listing_truncated,
        ..StoreObjectCounts::default()
    };
    let mut shard: Option<(String, DirStatus)> = None;

    for digest in &generations.unique_objects {
        if cancelled() {
            return None;
        }
        let prefix = digest[..2].to_owned();
        if container == SectionState::Present
            && shard.as_ref().is_none_or(|(current, _)| current != &prefix)
        {
            shard = Some((prefix.clone(), dir_status(&objects_dir.join(&prefix))));
        }
        let status = match container {
            SectionState::Absent => ArtifactStatus::Missing,
            SectionState::Unavailable => ArtifactStatus::Unavailable,
            SectionState::Present => match shard.as_ref().map(|(_, status)| *status) {
                Some(DirStatus::Present) => {
                    match ordinary_file_status(&objects_dir.join(&prefix).join(digest)) {
                        DirStatus::Present => ArtifactStatus::PresentUnverified,
                        DirStatus::Absent => ArtifactStatus::Missing,
                        DirStatus::Unavailable => ArtifactStatus::Unavailable,
                    }
                }
                Some(DirStatus::Absent) => ArtifactStatus::Missing,
                Some(DirStatus::Unavailable) => ArtifactStatus::Unavailable,
                None => ArtifactStatus::Unavailable,
            },
        };
        match status {
            ArtifactStatus::PresentUnverified => counts.present_unverified += 1,
            ArtifactStatus::Missing => counts.missing += 1,
            ArtifactStatus::Unavailable => counts.unavailable += 1,
            ArtifactStatus::Malformed | ArtifactStatus::LimitReached => {}
        }
    }

    Some((counts, container))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct GenerationManifest {
    format: u32,
    pub(super) version: String,
    pub(super) metadata_sha1: String,
    platform: String,
    pub(super) client_sha1: String,
    #[serde(deserialize_with = "bounded_paths")]
    classpath: Vec<String>,
    #[serde(deserialize_with = "bounded_paths")]
    native_archives: Vec<String>,
    #[serde(deserialize_with = "bounded_object_map")]
    pub(super) paths: BTreeMap<String, String>,
}

impl GenerationManifest {
    pub(super) fn valid(&self, platform: &str, pin: &str) -> bool {
        self.format == 1
            && supported_label(&self.platform)
            && self.platform == platform
            && self.metadata_sha1 == pin
            && safe_version(&self.version)
            && valid_digest(&self.client_sha1)
            && self.paths.len() <= PLAN_PATH_LIMIT
            && self.classpath.len() <= MAX_LIBRARIES
            && self.native_archives.len() <= MAX_LIBRARIES
            && !self.paths.is_empty()
            && self.has_canonical_client()
            && self
                .paths
                .iter()
                .all(|(path, digest)| valid_manifest_path(path) && valid_digest(digest))
            && self
                .classpath
                .iter()
                .all(|path| self.paths.contains_key(path))
            && self
                .native_archives
                .iter()
                .all(|path| self.paths.contains_key(path))
    }

    /// The writer always records the client JAR at this exact logical path.
    fn has_canonical_client(&self) -> bool {
        let path = format!("versions/{0}/{0}.jar", self.version);
        self.paths.get(&path) == Some(&self.client_sha1)
    }
}

/// Bound the manifest path vector during deserialization, before validation can
/// run. The writer caps each library list at `MAX_LIBRARIES`.
fn bounded_paths<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<String>, D::Error> {
    struct BoundedPaths;
    impl<'de> serde::de::Visitor<'de> for BoundedPaths {
        type Value = Vec<String>;
        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(formatter, "at most {MAX_LIBRARIES} paths")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> Result<Self::Value, A::Error> {
            let mut values = Vec::new();
            while let Some(value) = seq.next_element::<String>()? {
                if values.len() >= MAX_LIBRARIES {
                    return Err(serde::de::Error::custom("too many library paths"));
                }
                values.push(value);
            }
            Ok(values)
        }
    }
    deserializer.deserialize_seq(BoundedPaths)
}

/// Bound the manifest path map during deserialization so a syntactically small
/// file cannot force unbounded map growth before schema validation.
fn bounded_object_map<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    struct BoundedMap;
    impl<'de> serde::de::Visitor<'de> for BoundedMap {
        type Value = BTreeMap<String, String>;
        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(formatter, "at most {PLAN_PATH_LIMIT} unique paths")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut values = BTreeMap::new();
            while let Some((key, value)) = map.next_entry::<String, String>()? {
                if values.len() >= PLAN_PATH_LIMIT || values.insert(key, value).is_some() {
                    return Err(serde::de::Error::custom("duplicate or too many paths"));
                }
            }
            Ok(values)
        }
    }
    deserializer.deserialize_map(BoundedMap)
}

pub(super) fn valid_receipt(receipt: &Receipt, profile_id: Uuid) -> bool {
    receipt.format == 1
        && receipt.profile_id == profile_id
        && safe_version(&receipt.version)
        && valid_digest(&receipt.metadata_sha1)
        && supported_label(&receipt.platform)
}

fn receipt_status(
    receipt: &Receipt,
    generations: &BTreeMap<String, GenerationEntry>,
    container: SectionState,
    generation_listing_truncated: bool,
) -> ReceiptStatus {
    let platform = receipt.platform.clone();
    let metadata_sha1 = receipt.metadata_sha1.clone();
    let key = format!("{platform}-{metadata_sha1}");
    match generations.get(&key) {
        Some(entry) => match entry.status {
            ArtifactStatus::PresentUnverified
                if entry.version.as_deref() == Some(receipt.version.as_str()) =>
            {
                ReceiptStatus::PresentUnverified
            }
            ArtifactStatus::PresentUnverified | ArtifactStatus::Malformed => {
                ReceiptStatus::MalformedGeneration
            }
            ArtifactStatus::Unavailable => ReceiptStatus::UnavailableGeneration,
            ArtifactStatus::LimitReached => ReceiptStatus::LimitReached,
            ArtifactStatus::Missing => {
                missing_generation_status(container, generation_listing_truncated)
            }
        },
        None => missing_generation_status(container, generation_listing_truncated),
    }
}

fn missing_generation_status(
    container: SectionState,
    generation_listing_truncated: bool,
) -> ReceiptStatus {
    match container {
        SectionState::Absent => ReceiptStatus::MissingGeneration,
        SectionState::Unavailable => ReceiptStatus::UnavailableGeneration,
        SectionState::Present if generation_listing_truncated => ReceiptStatus::LimitReached,
        SectionState::Present => ReceiptStatus::MissingGeneration,
    }
}

fn count_receipt(receipts: &mut StoreReceiptCounts, status: ReceiptStatus) {
    match status {
        ReceiptStatus::PresentUnverified => receipts.present_unverified += 1,
        ReceiptStatus::MissingGeneration => receipts.missing_generation += 1,
        ReceiptStatus::MalformedGeneration => receipts.malformed_generation += 1,
        ReceiptStatus::UnavailableGeneration => receipts.unavailable_generation += 1,
        ReceiptStatus::LimitReached => {
            receipts.limit_reached += 1;
            receipts.truncated = true;
        }
    }
}

pub(super) fn generation_parts(name: &str) -> Option<(&str, &str)> {
    let stem = name.strip_suffix(".json")?;
    let (platform, pin) = stem.rsplit_once('-')?;
    (supported_label(platform) && valid_digest(pin)).then_some((platform, pin))
}

fn safe_version(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && !value.chars().any(char::is_control)
}

/// The writer validates each Mojang library path, asset index id or logging id
/// at no more than 512 bytes, then stores it under a fixed prefix (and, for the
/// asset index, a fixed `.json` suffix). A writer-valid stored path can
/// therefore be longer than 512 bytes. Match those rules exactly: a library
/// suffix keeps the normal multi-component rule; an index or logging id is one
/// safe component. Leave every other path on the normal rule.
fn valid_manifest_path(path: &str) -> bool {
    if let Some(library) = path.strip_prefix("libraries/") {
        return safe_path(library);
    }
    if let Some(index) = path.strip_prefix("assets/indexes/") {
        return index
            .strip_suffix(".json")
            .is_some_and(|id| safe_path(id) && !id.contains('/'));
    }
    if let Some(log) = path.strip_prefix("assets/log_configs/") {
        return safe_path(log) && !log.contains('/');
    }
    safe_path(path)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DirStatus {
    Present,
    Absent,
    Unavailable,
}

impl From<DirStatus> for SectionState {
    fn from(value: DirStatus) -> Self {
        match value {
            DirStatus::Present => Self::Present,
            DirStatus::Absent => Self::Absent,
            DirStatus::Unavailable => Self::Unavailable,
        }
    }
}

pub(super) fn dir_status(path: &Path) -> DirStatus {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && cache::ordinary(&meta) => DirStatus::Present,
        Ok(_) => DirStatus::Unavailable,
        Err(error) if error.kind() == io::ErrorKind::NotFound => DirStatus::Absent,
        Err(_) => DirStatus::Unavailable,
    }
}

pub(super) fn ordinary_file_status(path: &Path) -> DirStatus {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && cache::ordinary(&meta) => DirStatus::Present,
        Ok(_) => DirStatus::Unavailable,
        Err(error) if error.kind() == io::ErrorKind::NotFound => DirStatus::Absent,
        Err(_) => DirStatus::Unavailable,
    }
}

pub(super) struct Listing {
    pub(super) status: DirStatus,
    pub(super) names: Vec<OsString>,
    pub(super) truncated: bool,
}

pub(super) fn section_listing(path: &Path, root_status: DirStatus, limit: usize) -> Listing {
    if root_status == DirStatus::Present {
        list_directory(path, limit)
    } else {
        Listing {
            status: root_status,
            names: Vec::new(),
            truncated: false,
        }
    }
}

pub(super) fn list_directory(path: &Path, limit: usize) -> Listing {
    let status = dir_status(path);
    if status != DirStatus::Present {
        return Listing {
            status,
            names: Vec::new(),
            truncated: false,
        };
    }
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(_) => {
            return Listing {
                status: DirStatus::Unavailable,
                names: Vec::new(),
                truncated: false,
            }
        }
    };
    let mut names = Vec::new();
    let mut truncated = false;
    let mut status = DirStatus::Present;
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                status = DirStatus::Unavailable;
                break;
            }
        };
        if names.len() == limit {
            truncated = true;
            break;
        }
        names.push(entry.file_name());
    }
    names.sort();
    Listing {
        status,
        names,
        truncated,
    }
}

pub(super) enum BoundedRead {
    Cancelled,
    Absent,
    Unavailable,
    TooLarge,
    OverBudget,
    Bytes(Vec<u8>),
}

pub(super) fn read_manifest(
    path: &Path,
    budget: &mut u64,
    cancelled: &dyn Fn() -> bool,
) -> BoundedRead {
    read_bounded(path, MANIFEST_LIMIT, Some(budget), cancelled)
}

pub(super) fn read_receipt(path: &Path, cancelled: &dyn Fn() -> bool) -> BoundedRead {
    read_bounded(path, RECEIPT_BYTES, None, cancelled)
}

fn read_bounded(
    path: &Path,
    hard_limit: u64,
    mut budget: Option<&mut u64>,
    cancelled: &dyn Fn() -> bool,
) -> BoundedRead {
    if cancelled() {
        return BoundedRead::Cancelled;
    }
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return BoundedRead::Absent,
        Err(_) => return BoundedRead::Unavailable,
    };
    if !meta.is_file() || !cache::ordinary(&meta) {
        return BoundedRead::Unavailable;
    }
    if meta.len() > hard_limit {
        return BoundedRead::TooLarge;
    }
    let remaining = budget.as_deref().copied().unwrap_or(hard_limit);
    let limit = hard_limit.min(remaining);
    if meta.len() > limit {
        return BoundedRead::OverBudget;
    }

    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return BoundedRead::Absent,
        Err(_) => return BoundedRead::Unavailable,
    };
    let opened = match file.metadata() {
        Ok(metadata) => metadata,
        Err(_) => return BoundedRead::Unavailable,
    };
    if !opened.is_file() || !cache::ordinary(&opened) || !same_snapshot(&meta, &opened) {
        return BoundedRead::Unavailable;
    }

    read_limited(file, hard_limit, limit, &mut budget, cancelled)
}

/// Best-effort size and modification-time check at open. This is not file
/// identity and does not detect every replacement or a change after the read.
fn same_snapshot(before: &fs::Metadata, opened: &fs::Metadata) -> bool {
    if before.len() != opened.len() {
        return false;
    }
    match (before.modified(), opened.modified()) {
        (Ok(before), Ok(opened)) => before == opened,
        _ => false,
    }
}

fn read_limited(
    reader: impl Read,
    hard_limit: u64,
    limit: u64,
    budget: &mut Option<&mut u64>,
    cancelled: &dyn Fn() -> bool,
) -> BoundedRead {
    let mut reader = reader.take(limit + 1);
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        if cancelled() {
            return BoundedRead::Cancelled;
        }
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                charge_budget(budget, read as u64);
                bytes.extend_from_slice(&buffer[..read]);
                if bytes.len() as u64 > limit {
                    return if limit == hard_limit {
                        BoundedRead::TooLarge
                    } else {
                        BoundedRead::OverBudget
                    };
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return BoundedRead::Unavailable,
        }
    }
    BoundedRead::Bytes(bytes)
}

fn charge_budget(budget: &mut Option<&mut u64>, bytes: u64) {
    if let Some(remaining) = budget.as_deref_mut() {
        *remaining = remaining.saturating_sub(bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, Cursor, Read};

    struct PartialRead(bool);

    impl Read for PartialRead {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.0 {
                return Err(io::Error::other("synthetic read failure"));
            }
            self.0 = true;
            buffer[..3].copy_from_slice(b"abc");
            Ok(3)
        }
    }

    #[test]
    fn aggregate_budget_is_shared_across_manifests() {
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first.json");
        let second = temp.path().join("second.json");
        fs::write(&first, b"123456").unwrap();
        fs::write(&second, b"123456").unwrap();

        let mut budget = 10;
        assert!(matches!(
            read_bounded(&first, 32, Some(&mut budget), &(|| false)),
            BoundedRead::Bytes(_)
        ));
        assert_eq!(budget, 4);
        assert!(matches!(
            read_bounded(&second, 32, Some(&mut budget), &(|| false)),
            BoundedRead::OverBudget
        ));
        assert_eq!(budget, 4);
    }

    #[test]
    fn budget_is_charged_when_a_read_grows_past_the_limit() {
        let mut remaining = 100;
        let mut budget = Some(&mut remaining);
        let result = read_limited(Cursor::new(vec![0u8; 10]), 8, 8, &mut budget, &(|| false));
        assert!(matches!(result, BoundedRead::TooLarge));
        assert_eq!(remaining, 91);

        let mut remaining = 100;
        let mut budget = Some(&mut remaining);
        let result = read_limited(Cursor::new(vec![0u8; 10]), 32, 5, &mut budget, &(|| false));
        assert!(matches!(result, BoundedRead::OverBudget));
        assert_eq!(remaining, 94);
    }

    #[test]
    fn budget_is_charged_for_bytes_read_before_a_partial_error() {
        let mut remaining = 100;
        let mut budget = Some(&mut remaining);
        let result = read_limited(PartialRead(false), 32, 32, &mut budget, &(|| false));
        assert!(matches!(result, BoundedRead::Unavailable));
        assert_eq!(remaining, 97);
    }

    #[test]
    fn cancelled_reads_stop_before_opening() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("manifest.json");
        fs::write(&path, b"{}").unwrap();
        let mut budget = 32;
        assert!(matches!(
            read_bounded(&path, 32, Some(&mut budget), &|| true),
            BoundedRead::Cancelled
        ));
        assert_eq!(budget, 32);
    }

    #[test]
    fn manifest_parse_bounds_collections_before_validation() {
        let mut paths = BTreeMap::new();
        for index in 0..=PLAN_PATH_LIMIT {
            paths.insert(format!("assets/{index}.jar"), "a".repeat(40));
        }
        let raw = serde_json::to_vec(&serde_json::json!({
            "format": 1,
            "version": "1.20.4",
            "metadataSha1": "b".repeat(40),
            "platform": "linux-x86_64",
            "clientSha1": "c".repeat(40),
            "classpath": [],
            "nativeArchives": [],
            "paths": paths
        }))
        .unwrap();
        assert!(serde_json::from_slice::<GenerationManifest>(&raw).is_err());

        let classpath: Vec<String> = (0..=MAX_LIBRARIES)
            .map(|index| format!("libraries/{index}.jar"))
            .collect();
        let raw = serde_json::to_vec(&serde_json::json!({
            "format": 1,
            "version": "1.20.4",
            "metadataSha1": "b".repeat(40),
            "platform": "linux-x86_64",
            "clientSha1": "c".repeat(40),
            "classpath": classpath,
            "nativeArchives": [],
            "paths": {"versions/1.20.4/1.20.4.jar": "c".repeat(40)}
        }))
        .unwrap();
        assert!(serde_json::from_slice::<GenerationManifest>(&raw).is_err());
    }

    #[test]
    fn manifest_paths_allow_only_writer_length_prefixed_keys() {
        let long = "a".repeat(512);
        let library = format!("libraries/{long}");
        let index = format!("assets/indexes/{long}.json");
        let log = format!("assets/log_configs/{long}");
        assert!(library.len() > 512);
        assert!(index.len() > 512);
        assert!(log.len() > 512);
        assert!(valid_manifest_path(&library));
        assert!(valid_manifest_path(&index));
        assert!(valid_manifest_path(&log));

        assert!(!valid_manifest_path(&format!(
            "libraries/{}",
            "a".repeat(513)
        )));
        assert!(!valid_manifest_path(&format!(
            "assets/indexes/{}.json",
            "a".repeat(513)
        )));
        assert!(!valid_manifest_path(&format!(
            "assets/log_configs/{}",
            "a".repeat(513)
        )));

        assert!(valid_manifest_path("libraries/group/example.jar"));
        assert!(valid_manifest_path("assets/indexes/1.20.4.json"));
        assert!(valid_manifest_path("assets/log_configs/client.xml"));
        assert!(valid_manifest_path("assets/objects/aa/abcdef"));
        assert!(!valid_manifest_path(&format!("assets/{}", "a".repeat(512))));
        assert!(!valid_manifest_path("libraries/../escape.jar"));
        assert!(!valid_manifest_path("assets/indexes/missing-suffix"));
        assert!(!valid_manifest_path("assets/indexes/group/index.json"));
        assert!(!valid_manifest_path("assets/log_configs/group/client.xml"));
        assert!(!valid_manifest_path("assets/log_configs/../escape"));
    }

    #[test]
    fn store_state_describes_coverage_not_health() {
        fn state(
            root: DirStatus,
            generations: &StoreGenerationCounts,
            receipts: &StoreReceiptCounts,
            objects: &StoreObjectCounts,
            generation_container: SectionState,
            receipt_container: SectionState,
            object_container: SectionState,
        ) -> GameFileStoreState {
            super::store_state(
                root,
                generation_container,
                receipt_container,
                object_container,
                generations,
                receipts,
                objects,
            )
        }

        let generations = StoreGenerationCounts::default();
        let receipts = StoreReceiptCounts::default();
        let objects = StoreObjectCounts::default();
        assert_eq!(
            state(
                DirStatus::Absent,
                &generations,
                &receipts,
                &objects,
                SectionState::Absent,
                SectionState::Absent,
                SectionState::Absent,
            ),
            GameFileStoreState::NotPrepared
        );

        let mut generations = StoreGenerationCounts::default();
        assert_eq!(
            state(
                DirStatus::Present,
                &generations,
                &receipts,
                &objects,
                SectionState::Present,
                SectionState::Present,
                SectionState::Present,
            ),
            GameFileStoreState::Readable
        );

        // Malformed and missing findings do not change coverage.
        generations.malformed = 3;
        assert_eq!(
            state(
                DirStatus::Present,
                &generations,
                &receipts,
                &objects,
                SectionState::Present,
                SectionState::Present,
                SectionState::Present,
            ),
            GameFileStoreState::Readable
        );

        generations.truncated = true;
        assert_eq!(
            state(
                DirStatus::Present,
                &generations,
                &receipts,
                &objects,
                SectionState::Present,
                SectionState::Present,
                SectionState::Present,
            ),
            GameFileStoreState::Partial
        );

        generations.truncated = false;
        generations.unavailable = 1;
        assert_eq!(
            state(
                DirStatus::Present,
                &generations,
                &receipts,
                &objects,
                SectionState::Present,
                SectionState::Present,
                SectionState::Present,
            ),
            GameFileStoreState::Unavailable
        );

        assert_eq!(
            state(
                DirStatus::Present,
                &StoreGenerationCounts::default(),
                &receipts,
                &objects,
                SectionState::Present,
                SectionState::Present,
                SectionState::Absent,
            ),
            GameFileStoreState::Partial
        );
    }
}
