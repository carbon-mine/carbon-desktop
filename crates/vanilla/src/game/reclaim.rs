//! Read-only, dry-run reachability reporting over the app-owned game-file
//! and metadata caches.
//!
//! [`reclaim_report`] walks the fixed roots `carbon_vanilla` owns —
//! `game-files-v1` and `vanilla-metadata-v1` — and classifies every content
//! object as referenced by a reachable receipt or generation, unreferenced by
//! every such source, or indeterminate. It never repairs, deletes, locks or
//! creates anything: the scan only opens metadata leaf files and hashes object
//! payloads, refusing linked or special files at every step, and it reports
//! relative paths plus content digests only.
//!
//! Classification fails closed. A missing, unreadable or unparseable reference
//! source, a fixed section missing from an existing store, a missing or
//! unreadable object directory, an enumeration bound, an unexpected entry
//! name, or a payload hash that cannot be reproduced all move
//! the affected root into [`ReclaimState::Indeterminate`]; an indeterminate
//! root contributes no bytes to the bucket totals, because bucket numbers are
//! only meaningful for fully resolved roots. Receipts are protected app-owned
//! state and are never candidates themselves; the protected instance content
//! roots (`instances-v1`, `world-backups-v1`) are never traversed for
//! reclaimability and only reported as protected, absent or unavailable.
//!
//! This is a diagnostic snapshot of app-owned storage, not a security
//! boundary and not a race-free view of concurrent mutation. Digests are
//! content hashes of files the app wrote; no profile identifiers, hostnames,
//! absolute paths, tokens or keyring details leave this service.

#[cfg(test)]
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;

use serde::Serialize;
use sha1::{Digest, Sha1};
use uuid::Uuid;

use super::{
    cache,
    plan::MAX_OBJECT,
    report::{
        dir_status, generation_parts, list_directory, ordinary_file_status, read_manifest,
        read_receipt, section_listing, valid_receipt, BoundedRead, DirStatus, GenerationManifest,
        Listing, GENERATION_LIMIT, RECEIPT_LIMIT, TOTAL_MANIFEST_LIMIT,
    },
    Receipt,
};
use crate::{valid_digest, Pin, VERSION_LIMIT};

/// Version of the [`ReclaimReport`] wire shape. Bump when buckets, statuses
/// or entry fields change meaning, so a stored dry-run stays interpretable.
pub const RECLAIM_REPORT_SCHEMA_VERSION: u32 = 1;

/// Aggregate coverage of a dry-run report. `Indeterminate` means at least one
/// reference source, directory or payload could not be inspected safely; the
/// per-object findings stay listed, but bucket totals only cover roots whose
/// state is [`ReclaimState::Resolved`].
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ReclaimState {
    /// At least one scanned root resolved and neither root is
    /// indeterminate; a root that is not prepared does not block the
    /// aggregate. Only resolved roots contribute bytes to the buckets.
    Resolved,
    /// The store roots exist but the scan is incomplete or unsafe to
    /// interpret; no deletion decision may be derived from this report.
    Indeterminate,
    /// Neither app-owned root exists for this library root.
    #[default]
    NotPrepared,
}

/// Aggregate byte buckets for every fully resolved root. Bytes are payload
/// sizes observed at scan time.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReclaimBuckets {
    /// Every object byte observed under resolved roots.
    pub total_bytes: u64,
    /// Bytes referenced by a reachable receipt, generation or pin.
    pub reachable_bytes: u64,
    /// Bytes not referenced by any reachable source. Diagnostic candidates
    /// only: this is never an authorized deletion set.
    pub reclaimable_bytes: u64,
    /// Damaged and indeterminate object bytes, which are preserved and
    /// reported, never reclaimed.
    pub protected_bytes: u64,
    /// Reserved for leased content in a later slice; always zero in S1.
    pub leased_bytes: u64,
}

/// Dry-run reachability report over the app-owned roots.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReclaimReport {
    pub schema_version: u32,
    pub state: ReclaimState,
    pub buckets: ReclaimBuckets,
    pub game_files: RootReclaim,
    pub metadata: RootReclaim,
    /// Fixed protected roots. Never scanned for reclaimability.
    pub protected_roots: Vec<ProtectedRoot>,
}

/// Per-root reachability findings. `objects` is keyed by content digest in
/// deterministic order; entries exist for scanned objects and for referenced
/// digests whose object is missing.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RootReclaim {
    /// [`ReclaimState::Resolved`] only when every reference source and object
    /// directory was inspected within bounds.
    pub state: ReclaimState,
    pub counts: RootCounts,
    pub objects: BTreeMap<String, ObjectEntry>,
}

/// Counts for one root. The split mirrors the contract statuses: referenced
/// objects survive reclaim, unreferenced intact objects are diagnostic
/// candidates, damaged objects are preserved and reported, and indeterminate
/// objects prove the root cannot be fully classified.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RootCounts {
    /// Generation manifests that parsed, validated and entered the graph.
    pub generations: usize,
    /// Active receipts that parsed, validated and entered the graph.
    pub receipts: usize,
    /// Receipts whose named generation is absent or does not match. The
    /// receipt is protected, but its references cannot be trusted.
    pub dangling_receipts: usize,
    /// Unique client JAR digests, whose bytes live in `clients/` outside
    /// these roots and are therefore never classified here.
    pub deferred_clients: usize,
    /// Generation manifests matched by no active receipt. They stay in the
    /// graph: their digests are still protected.
    pub orphaned_generations: usize,
    /// Pinned versions that parsed and validated in the metadata root.
    pub versions: usize,
    /// Version entries that exist but are unreadable, unparseable or fail
    /// pin validation; damaged pins are preserved and reported.
    pub damaged_pins: usize,
    pub objects: ObjectCounts,
}

/// Per-status object counts for one root.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectCounts {
    /// Unique objects observed on disk and classified.
    pub scanned: usize,
    /// On-disk objects referenced by a reachable source, including damaged
    /// ones.
    pub referenced: usize,
    /// Referenced digests with no object on disk.
    pub referenced_missing: usize,
    /// Referenced objects whose payload hash does not match the digest.
    pub referenced_damaged: usize,
    /// On-disk intact objects no reachable source references.
    pub unreferenced: usize,
    /// Unreferenced objects whose payload hash does not match their name.
    pub unreferenced_damaged: usize,
    /// Objects that could not be classified safely.
    pub indeterminate: usize,
    /// Directory entries that are not valid app-owned object names, such as
    /// staging residue; they are never classified.
    pub unrecognized: usize,
}

/// Classification of one object. The order of the variants mirrors the
/// contract statuses verified/missing/damaged/unreferenced.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ObjectStatus {
    /// Present and intact; a reachable source references it.
    Referenced,
    /// A reachable source names it, but no object bytes are on disk.
    ReferencedMissing,
    /// Present, referenced, but the payload hash does not match the digest.
    /// Preserved and reported, never reclaimed.
    ReferencedDamaged,
    /// Present and intact, referenced by no reachable source.
    Unreferenced,
    /// Present but its payload hash does not match the digest and no
    /// reachable source references it. Preserved and reported.
    UnreferencedDamaged,
    /// The object could not be classified safely.
    Indeterminate,
}

impl ObjectStatus {
    /// True only for intact, unreferenced objects. This is a diagnostic
    /// classification, never an authorization to delete.
    pub fn is_reclaim_candidate(self) -> bool {
        matches!(self, ObjectStatus::Unreferenced)
    }
}

/// One classified object. `path` is relative to the library root and names
/// only app-owned storage; `bytes` is the observed payload size.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectEntry {
    pub digest: String,
    pub path: String,
    pub status: ObjectStatus,
    pub bytes: Option<u64>,
}

/// A fixed root that is never a reclaim candidate.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ProtectedRootStatus {
    /// Present; contents are protected app-owned or user data.
    Protected,
    /// The root does not exist for this library root.
    Absent,
    /// The root could not be inspected safely.
    Unavailable,
}

/// One protected root observation.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtectedRoot {
    pub root: &'static str,
    pub status: ProtectedRootStatus,
    pub reason: &'static str,
}

/// Digests a scan reaches through reference sources, plus whether any source
/// had to be skipped. Inserting beyond [`REFERENCE_LIMIT`] fails the set
/// closed rather than dropping references silently.
#[derive(Default)]
struct References {
    digests: BTreeSet<String>,
    fail_closed: bool,
}

impl References {
    fn insert(&mut self, digest: &str) {
        if !valid_digest(digest) {
            self.fail_closed = true;
            return;
        }
        if self.digests.len() >= REFERENCE_LIMIT && !self.digests.contains(digest) {
            self.fail_closed = true;
            return;
        }
        self.digests.insert(digest.to_owned());
    }
}

/// Upper bounds for reclaim enumeration. They match the report contract so a
/// dry run degrades the same way a status report does.
const OBJECT_LIMIT: usize = 32_768;
const SHARD_LIMIT: usize = 256;
/// Reference ceiling per root; mirrors the report graph budget.
const REFERENCE_LIMIT: usize = 65_536;

/// The app-owned roots this scan speaks for, and the protected roots it
/// deliberately never traverses.
const GAME_FILES_ROOT: &str = "game-files-v1";
const METADATA_ROOT: &str = "vanilla-metadata-v1";
const INSTANCES_ROOT: &str = "instances-v1";
const WORLD_BACKUPS_ROOT: &str = "world-backups-v1";

/// Object layout of a scanned root.
#[derive(Clone, Copy)]
enum Layout {
    /// `objects/<2-hex shard>/<sha1>`: the game-files cache.
    Sharded,
    /// `objects/<sha1>`: the metadata cache.
    Flat,
}

impl Layout {
    /// App-owned path of an object, relative to the library root.
    fn report_path(self, digest: &str) -> String {
        match self {
            Layout::Sharded => {
                format!("game-files-v1/objects/{}/{}", &digest[..2], digest)
            }
            Layout::Flat => format!("vanilla-metadata-v1/objects/{}", digest),
        }
    }

    /// Directory that stores objects for this layout.
    fn objects_dir(self, store: &Path) -> std::path::PathBuf {
        match self {
            Layout::Sharded => store.join("game-files-v1").join("objects"),
            Layout::Flat => store.join("vanilla-metadata-v1").join("objects"),
        }
    }

    /// Payload size cap used when re-hashing objects for damage checks.
    fn content_cap(self) -> u64 {
        match self {
            Layout::Sharded => MAX_OBJECT,
            Layout::Flat => VERSION_LIMIT,
        }
    }
}

/// True for a shard directory name: exactly two lowercase hex digits, the
/// prefix every stored digest under it must start with.
fn valid_shard(name: &str) -> bool {
    name.len() == 2
        && name
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Digest encoded by an object file name, which must also sit in the shard
/// directory named by its first two hex digits.
fn object_name_digest(shard: &str, name: &str) -> Option<String> {
    let digest = valid_digest(name).then(|| name.to_owned())?;
    digest.starts_with(shard).then_some(digest)
}

/// Observation of one object file on disk, before classification.
struct ObservedEntry {
    bytes: u64,
    damaged: Option<bool>,
}

/// Everything seen in the objects tree of a root.
#[derive(Default)]
struct Observed {
    /// Present objects keyed by digest, in deterministic order.
    entries: BTreeMap<String, ObservedEntry>,
    unrecognized: usize,
    fail_closed: bool,
}

// Test-only override for the bounded directory readers. A test names one
// directory whose enumerations must report `truncated`, exercising the
// over-limit fail-closed paths that synthetic fixtures cannot reach with
// real directory sizes. The state is thread-local, so parallel tests never
// observe each other's override, and production builds never force
// truncation.
#[cfg(test)]
thread_local! {
    static FORCE_TRUNCATED: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// Applies [`FORCE_TRUNCATED`]; a no-op outside test builds.
#[cfg(test)]
fn force_truncated_listing(path: &Path, listing: &mut Listing) {
    FORCE_TRUNCATED.with(|slot| {
        if slot.borrow().as_deref() == Some(path) {
            listing.truncated = true;
        }
    });
}

/// Applies [`FORCE_TRUNCATED`]; a no-op outside test builds.
#[cfg(not(test))]
fn force_truncated_listing(_path: &Path, _listing: &mut Listing) {}

/// Bounded enumeration wrapper used everywhere the scan lists a directory.
/// In test builds it consults [`FORCE_TRUNCATED`] so tests can exercise the
/// over-limit handling without directories that large.
fn scan_listing(path: &Path, limit: usize) -> Listing {
    let mut listing = list_directory(path, limit);
    force_truncated_listing(path, &mut listing);
    listing
}

/// [`section_listing`] wrapper carrying the same test-only truncation
/// override as [`scan_listing`]. The enclosing app-owned root's status
/// gates the listing, so a linked or special root is never traversed and a
/// fixed section is only enumerated when the root itself is present.
fn scan_section(path: &Path, root_status: DirStatus, limit: usize) -> Listing {
    let mut listing = section_listing(path, root_status, limit);
    force_truncated_listing(path, &mut listing);
    listing
}

/// Walk the objects tree of a root. Only ordinary files with valid app-owned
/// names are recorded; anything else is unrecognized staging residue and
/// never classified. Enumerations are bounded; an over-limit tree or an
/// unreadable directory fails the scan closed.
fn observe_objects(
    objects_dir: &Path,
    layout: Layout,
    cancelled: &dyn Fn() -> bool,
) -> Option<Observed> {
    if cancelled() {
        return None;
    }
    let mut observed = Observed::default();
    let mut shards = vec![String::new()];
    if matches!(layout, Layout::Sharded) {
        let listing = scan_listing(objects_dir, SHARD_LIMIT);
        if listing.status != DirStatus::Present || listing.truncated {
            observed.fail_closed = true;
            return Some(observed);
        }
        shards.clear();
        for name in listing.names {
            if cancelled() {
                return None;
            }
            let Some(name) = name.to_str() else {
                observed.fail_closed = true;
                continue;
            };
            if !valid_shard(name) {
                observed.unrecognized += 1;
                continue;
            }
            shards.push(name.to_owned());
        }
    }
    for shard in &shards {
        if cancelled() {
            return None;
        }
        let shard_dir = if shard.is_empty() {
            objects_dir.to_path_buf()
        } else {
            objects_dir.join(shard)
        };
        let listing = scan_listing(&shard_dir, OBJECT_LIMIT);
        if listing.status != DirStatus::Present || listing.truncated {
            observed.fail_closed = true;
            continue;
        }
        for name in &listing.names {
            if cancelled() {
                return None;
            }
            let Some(name) = name.to_str() else {
                observed.fail_closed = true;
                continue;
            };
            let Some(digest) = object_name_digest(shard, name) else {
                observed.unrecognized += 1;
                continue;
            };
            let path = shard_dir.join(name);
            if ordinary_file_status(&path) != DirStatus::Present {
                // Not an ordinary file: linked or special entries are never
                // read, and their presence fails the scan closed.
                observed.fail_closed = true;
                continue;
            }
            let len = match fs::metadata(&path) {
                Ok(meta) => meta.len(),
                Err(_) => {
                    observed.fail_closed = true;
                    continue;
                }
            };
            observed.entries.insert(
                digest,
                ObservedEntry {
                    bytes: len,
                    damaged: None,
                },
            );
            if observed.entries.len() > OBJECT_LIMIT {
                observed.fail_closed = true;
                return Some(observed);
            }
        }
    }
    Some(observed)
}

/// Whether a present object's bytes hash back to its digest. `Ok(false)`
/// covers both mismatching content and oversized payloads: either way the
/// bytes no longer match the name. Read failures are indeterminate.
fn object_matches_digest(path: &Path, digest: &str, cap: u64) -> Result<bool, ()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(_) => return Err(()),
    };
    if !meta.is_file() || !cache::ordinary(&meta) {
        return Err(());
    }
    if meta.len() > cap {
        return Ok(false);
    }
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(_) => return Err(()),
    };
    let mut hasher = Sha1::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(_) => return Err(()),
        };
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()) == digest)
}

/// Hash-check every present object. Damage is observed, not repaired; only
/// ordinary files are opened, and a read that cannot complete fails the
/// classification closed for the whole root.
fn hash_observed(
    store: &Path,
    layout: Layout,
    observed: &mut Observed,
    cancelled: &dyn Fn() -> bool,
) -> Option<()> {
    let cap = layout.content_cap();
    for (digest, entry) in observed.entries.iter_mut() {
        if cancelled() {
            return None;
        }
        let path = store.join(layout.report_path(digest));
        entry.damaged = Some(match object_matches_digest(&path, digest, cap) {
            Ok(matches) => !matches,
            Err(_) => {
                observed.fail_closed = true;
                continue;
            }
        });
    }
    Some(())
}

/// Reference sources gathered for one scanned root, plus the counts that
/// describe how many sources entered the graph. Sources that had to be
/// skipped fail the set closed instead of dropping their references.
#[derive(Default)]
struct Sources {
    references: References,
    generations: usize,
    receipts: usize,
    dangling_receipts: usize,
    deferred_clients: usize,
    orphaned_generations: usize,
    versions: usize,
    damaged_pins: usize,
    /// Metadata documents named by the generation manifests that entered
    /// the graph. Only the game root populates it; the metadata scan
    /// consumes it as a reference source.
    manifest_metadata: BTreeSet<String>,
    /// True when a generation manifest could not be inspected, or a valid
    /// receipt named a generation outside the index: the set above may
    /// then be missing a document. Game-only failures never set it.
    metadata_incomplete: bool,
}

/// Reference sources for the game-files root, gathered from the generation
/// manifests and the active receipts that name them. A receipt naming a
/// generation that is absent or no longer parses is counted as dangling and
/// contributes no references; the generation manifests themselves are the
/// reference source, so an orphaned manifest still protects its digests.
/// The manifests' metadata documents ride along in
/// [`Sources::manifest_metadata`], and [`Sources::metadata_incomplete`]
/// records whether that set may be missing a document. Returns `None` only
/// when the run was cancelled.
fn game_file_sources(store: &Path, cancelled: &dyn Fn() -> bool) -> Option<Sources> {
    let mut sources = Sources::default();
    let mut client_digests = BTreeSet::new();

    // A fixed section missing from an existing store is corruption, not an
    // empty store: the section must be present and readable before any
    // object can be classified (mirrors the report contract).
    let game_root_status = dir_status(&store.join(GAME_FILES_ROOT));
    let game_root_present = game_root_status == DirStatus::Present;

    // Generation manifests: `generations/<platform>-<pin>.json`.
    let generations_dir = store.join("game-files-v1").join("generations");
    let listing = scan_section(&generations_dir, game_root_status, GENERATION_LIMIT);
    // Generation keys that parsed, with the manifest version each names,
    // for orphan accounting once receipts are read.
    let mut named = BTreeMap::new();
    if listing.status == DirStatus::Present {
        if listing.truncated {
            sources.references.fail_closed = true;
            sources.metadata_incomplete = true;
        }
        let mut budget = TOTAL_MANIFEST_LIMIT;
        for name in &listing.names {
            if cancelled() {
                return None;
            }
            let Some(name) = name.to_str() else {
                sources.references.fail_closed = true;
                sources.metadata_incomplete = true;
                continue;
            };
            let Some((platform, pin)) = generation_parts(name) else {
                sources.references.fail_closed = true;
                sources.metadata_incomplete = true;
                continue;
            };
            match read_manifest(&generations_dir.join(name), &mut budget, cancelled) {
                BoundedRead::Bytes(bytes) => {
                    match serde_json::from_slice::<GenerationManifest>(&bytes) {
                        Ok(manifest) if manifest.valid(platform, pin) => {
                            sources.generations += 1;
                            named.insert(format!("{platform}-{pin}"), manifest.version.clone());
                            // The client JAR lives in `clients/`, outside both
                            // scanned roots; its digest is validated and
                            // counted, never classified.
                            if valid_digest(&manifest.client_sha1) {
                                client_digests.insert(manifest.client_sha1.clone());
                            } else {
                                sources.references.fail_closed = true;
                            }
                            sources
                                .manifest_metadata
                                .insert(manifest.metadata_sha1.clone());
                            for digest in manifest.paths.values() {
                                // The canonical client JAR is stored under
                                // `clients/`, outside the scanned roots: it is
                                // counted as a deferred client, never as a
                                // sharded reference (mirrors the report).
                                if digest == &manifest.client_sha1 {
                                    continue;
                                }
                                sources.references.insert(digest);
                            }
                        }
                        Ok(_) | Err(_) => {
                            sources.references.fail_closed = true;
                            sources.metadata_incomplete = true;
                        }
                    }
                }
                BoundedRead::Absent
                | BoundedRead::Unavailable
                | BoundedRead::TooLarge
                | BoundedRead::OverBudget => {
                    sources.references.fail_closed = true;
                    sources.metadata_incomplete = true;
                }
                BoundedRead::Cancelled => return None,
            }
        }
        sources.orphaned_generations = named.len();
    } else if listing.status == DirStatus::Unavailable || game_root_present {
        // Present store root with an absent fixed section: fail closed. No
        // manifest was inspected, so the metadata set is incomplete too.
        sources.references.fail_closed = true;
        sources.metadata_incomplete = true;
    }
    game_receipt_counts(store, &named, game_root_status, &mut sources, cancelled)?;
    sources.deferred_clients = client_digests.len();
    Some(sources)
}

/// Counts active receipts and marks which named generations are reachable
/// through them. Receipts never contribute references directly — the named
/// generation manifest does — so this pass only refines the dangling and
/// orphaned counts. A receipt is only active when the manifest it names
/// also claims the receipt's version, mirroring the report contract. A
/// receipt that cannot be read or parsed is a missing reference source and
/// fails the scan closed. Returns `None` only when the run was cancelled.
fn game_receipt_counts(
    store: &Path,
    named: &BTreeMap<String, String>,
    root_status: DirStatus,
    sources: &mut Sources,
    cancelled: &dyn Fn() -> bool,
) -> Option<()> {
    let active_dir = store.join("game-files-v1").join("active");
    let listing = scan_section(&active_dir, root_status, RECEIPT_LIMIT);
    if listing.status != DirStatus::Present {
        if listing.status == DirStatus::Unavailable || root_status == DirStatus::Present {
            // Present store root with an absent fixed section: fail closed.
            sources.references.fail_closed = true;
        }
        return Some(());
    }
    if listing.truncated {
        sources.references.fail_closed = true;
    }
    let mut reachable = BTreeSet::new();
    for name in &listing.names {
        if cancelled() {
            return None;
        }
        let Some(name) = name.to_str() else {
            sources.references.fail_closed = true;
            continue;
        };
        let Some(stem) = name.strip_suffix(".json") else {
            sources.references.fail_closed = true;
            continue;
        };
        // A receipt file name must be the profile identifier it declares;
        // anything else is residue whose generation claim is unverifiable.
        let Ok(profile_id) = Uuid::parse_str(stem) else {
            sources.references.fail_closed = true;
            continue;
        };
        match read_receipt(&active_dir.join(name), cancelled) {
            BoundedRead::Bytes(bytes) => match serde_json::from_slice::<Receipt>(&bytes) {
                Ok(receipt) if valid_receipt(&receipt, profile_id) => {
                    sources.receipts += 1;
                    let key = format!("{}-{}", receipt.platform, receipt.metadata_sha1);
                    match named.get(&key) {
                        Some(version) if version == &receipt.version => {
                            reachable.insert(key);
                        }
                        Some(_) => {
                            // The manifest is present but describes another
                            // version: the receipt's view of the generation
                            // cannot be trusted, so the receipt is dangling
                            // and the scan fails closed. The manifest itself
                            // was inspected, so its metadata document is
                            // still known.
                            sources.references.fail_closed = true;
                            sources.dangling_receipts += 1;
                        }
                        None => {
                            // A valid receipt proves its generation is
                            // active, so the manifest it names being
                            // unreadable or absent is a missing reference
                            // source: the scan fails closed instead of
                            // offering that generation's bytes — and the
                            // metadata document that generation names may be
                            // hidden from this scan.
                            sources.references.fail_closed = true;
                            sources.dangling_receipts += 1;
                            sources.metadata_incomplete = true;
                        }
                    }
                }
                Ok(_) | Err(_) => sources.references.fail_closed = true,
            },
            BoundedRead::Absent
            | BoundedRead::Unavailable
            | BoundedRead::TooLarge
            | BoundedRead::OverBudget => sources.references.fail_closed = true,
            BoundedRead::Cancelled => return None,
        }
    }
    sources.orphaned_generations -= reachable.len();
    Some(())
}

/// Reference sources for the metadata root: every pinned version leaf under
/// `vanilla-metadata-v1/versions` plus the version-metadata objects the game
/// generation manifests name. An unreadable or unparseable pin is counted as
/// damaged and fails the scan closed; the metadata objects named by valid
/// manifests are referenced even when no receipt currently reaches their
/// generation. Their completeness rides with the game scan: a game-only
/// failure that could have left a named document out of the set fails the
/// metadata scan closed too. Returns `None` only when the run was cancelled.
fn metadata_sources(
    store: &Path,
    game_sources: &Sources,
    cancelled: &dyn Fn() -> bool,
) -> Option<Sources> {
    let mut sources = Sources::default();

    // As in the game root: a fixed section missing from an existing store is
    // corruption, not an empty store (mirrors the report contract).
    let metadata_root_status = dir_status(&store.join(METADATA_ROOT));
    let metadata_root_present = metadata_root_status == DirStatus::Present;

    let versions_dir = store.join("vanilla-metadata-v1").join("versions");
    let listing = scan_section(&versions_dir, metadata_root_status, GENERATION_LIMIT);
    if listing.status == DirStatus::Present {
        if listing.truncated {
            sources.references.fail_closed = true;
        }
        for name in &listing.names {
            if cancelled() {
                return None;
            }
            let Some(name) = name.to_str() else {
                sources.references.fail_closed = true;
                continue;
            };
            let Some(stem) = name.strip_suffix(".json") else {
                sources.references.fail_closed = true;
                continue;
            };
            match read_receipt(&versions_dir.join(name), cancelled) {
                BoundedRead::Bytes(bytes) => match serde_json::from_slice::<Pin>(&bytes) {
                    Ok(pin) if pin.valid_for(stem, &pin.kind) && !pin.kind.is_empty() => {
                        sources.versions += 1;
                        sources.references.insert(&pin.sha1);
                    }
                    Ok(_) | Err(_) => {
                        sources.damaged_pins += 1;
                        sources.references.fail_closed = true;
                    }
                },
                BoundedRead::Absent
                | BoundedRead::Unavailable
                | BoundedRead::TooLarge
                | BoundedRead::OverBudget => {
                    sources.damaged_pins += 1;
                    sources.references.fail_closed = true;
                }
                BoundedRead::Cancelled => return None,
            }
        }
    } else if listing.status == DirStatus::Unavailable || metadata_root_present {
        // Present store root with an absent fixed section: fail closed.
        sources.references.fail_closed = true;
    }

    // The metadata documents the game generation manifests named. Their
    // completeness rides with the game scan: a game-only failure — a
    // truncated generation listing, an uninspectable manifest, a valid
    // receipt naming a generation outside the index — could have left a
    // named document out of the set, so the metadata scan fails closed
    // rather than offering such a document's bytes as reclaimable.
    // Failures of the game root's own objects never downgrade it.
    if game_sources.metadata_incomplete {
        sources.references.fail_closed = true;
    }
    for digest in &game_sources.manifest_metadata {
        sources.references.insert(digest);
    }
    Some(sources)
}

/// Scan one fixed root: observe its objects, hash-check them and classify
/// them against the gathered references. A root that is absent is reported
/// as not prepared; anything else that cannot be inspected fails closed.
/// Returns `None` only when the run was cancelled.
fn scan_root(
    store: &Path,
    root: &'static str,
    layout: Layout,
    sources: &Sources,
    cancelled: &dyn Fn() -> bool,
) -> Option<RootReclaim> {
    let root_status = dir_status(&store.join(root));
    if root_status != DirStatus::Present {
        return Some(root_absent_or_unavailable(root_status));
    }
    let mut observed = observe_objects(&layout.objects_dir(store), layout, cancelled)?;
    hash_observed(store, layout, &mut observed, cancelled)?;
    Some(classify(layout, sources, observed))
}

/// A root whose directory could not be found or inspected. Absent means the
/// store was never prepared for this library root; any other status means
/// the scan cannot speak for that root at all.
fn root_absent_or_unavailable(root_status: DirStatus) -> RootReclaim {
    RootReclaim {
        state: match root_status {
            DirStatus::Absent => ReclaimState::NotPrepared,
            _ => ReclaimState::Indeterminate,
        },
        ..RootReclaim::default()
    }
}

/// Classify every observed object and build the per-root findings. When any
/// reference source or object observation failed closed, every classification
/// is downgraded to indeterminate: partial knowledge must never look like a
/// safe deletion set. Referenced digests with no object on disk stay visible
/// as missing entries.
fn classify(layout: Layout, sources: &Sources, observed: Observed) -> RootReclaim {
    let fail_closed = sources.references.fail_closed || observed.fail_closed;
    let mut objects = BTreeMap::new();
    for (digest, entry) in &observed.entries {
        let status = if fail_closed || entry.damaged.is_none() {
            ObjectStatus::Indeterminate
        } else {
            let referenced = sources.references.digests.contains(digest);
            match (referenced, entry.damaged) {
                (true, Some(false)) => ObjectStatus::Referenced,
                (true, Some(true)) => ObjectStatus::ReferencedDamaged,
                (false, Some(false)) => ObjectStatus::Unreferenced,
                (false, Some(true)) => ObjectStatus::UnreferencedDamaged,
                _ => ObjectStatus::Indeterminate,
            }
        };
        objects.insert(
            digest.clone(),
            ObjectEntry {
                digest: digest.clone(),
                path: layout.report_path(digest),
                status,
                bytes: Some(entry.bytes),
            },
        );
    }
    if !fail_closed {
        for digest in &sources.references.digests {
            if !observed.entries.contains_key(digest) {
                objects.insert(
                    digest.clone(),
                    ObjectEntry {
                        digest: digest.clone(),
                        path: layout.report_path(digest),
                        status: ObjectStatus::ReferencedMissing,
                        bytes: None,
                    },
                );
                // Counted below with the other statuses.
            }
        }
    }
    let mut counts = RootCounts {
        generations: sources.generations,
        receipts: sources.receipts,
        dangling_receipts: sources.dangling_receipts,
        deferred_clients: sources.deferred_clients,
        orphaned_generations: sources.orphaned_generations,
        versions: sources.versions,
        damaged_pins: sources.damaged_pins,
        objects: ObjectCounts {
            scanned: observed.entries.len(),
            unrecognized: observed.unrecognized,
            ..ObjectCounts::default()
        },
    };
    for entry in objects.values() {
        match entry.status {
            ObjectStatus::Referenced => counts.objects.referenced += 1,
            ObjectStatus::ReferencedMissing => counts.objects.referenced_missing += 1,
            ObjectStatus::ReferencedDamaged => {
                counts.objects.referenced += 1;
                counts.objects.referenced_damaged += 1;
            }
            ObjectStatus::Unreferenced => counts.objects.unreferenced += 1,
            ObjectStatus::UnreferencedDamaged => {
                counts.objects.unreferenced += 1;
                counts.objects.unreferenced_damaged += 1;
            }
            ObjectStatus::Indeterminate => counts.objects.indeterminate += 1,
        }
    }
    RootReclaim {
        state: if fail_closed {
            ReclaimState::Indeterminate
        } else {
            ReclaimState::Resolved
        },
        counts,
        objects,
    }
}

/// Build the dry-run reachability report for one library store. Read-only by
/// construction: the scan only opens reference leaf files and hashes object
/// payloads, and it never creates, repairs, locks or deletes anything. The
/// protected instance and world-backup roots are observed but never entered.
/// Returns `None` only when `cancelled` becomes true.
pub fn reclaim_report(store: &Path, cancelled: impl Fn() -> bool) -> Option<ReclaimReport> {
    if cancelled() {
        return None;
    }
    let game_sources = game_file_sources(store, &cancelled)?;
    let metadata_sources = metadata_sources(store, &game_sources, &cancelled)?;
    let game_files = scan_root(
        store,
        GAME_FILES_ROOT,
        Layout::Sharded,
        &game_sources,
        &cancelled,
    )?;
    let metadata = scan_root(
        store,
        METADATA_ROOT,
        Layout::Flat,
        &metadata_sources,
        &cancelled,
    )?;
    let protected_roots = vec![
        protected_root(store, INSTANCES_ROOT),
        protected_root(store, WORLD_BACKUPS_ROOT),
    ];

    let state = if game_files.state == ReclaimState::Indeterminate
        || metadata.state == ReclaimState::Indeterminate
    {
        ReclaimState::Indeterminate
    } else if game_files.state == ReclaimState::NotPrepared
        && metadata.state == ReclaimState::NotPrepared
    {
        ReclaimState::NotPrepared
    } else {
        ReclaimState::Resolved
    };

    // Bucket totals are only meaningful for fully resolved roots; an
    // indeterminate or not-prepared root contributes no bytes.
    let mut buckets = ReclaimBuckets::default();
    for root in [&game_files, &metadata] {
        if root.state != ReclaimState::Resolved {
            continue;
        }
        for entry in root.objects.values() {
            let Some(bytes) = entry.bytes else {
                continue;
            };
            buckets.total_bytes += bytes;
            match entry.status {
                ObjectStatus::Referenced => buckets.reachable_bytes += bytes,
                // Damaged bytes are preserved whether or not they are
                // referenced, so they are never counted as reachable; the
                // buckets stay disjoint and sum to the total.
                ObjectStatus::ReferencedDamaged | ObjectStatus::UnreferencedDamaged => {
                    buckets.protected_bytes += bytes;
                }
                ObjectStatus::Unreferenced => buckets.reclaimable_bytes += bytes,
                ObjectStatus::Indeterminate => buckets.protected_bytes += bytes,
                ObjectStatus::ReferencedMissing => {}
            }
        }
    }

    if cancelled() {
        return None;
    }
    Some(ReclaimReport {
        schema_version: RECLAIM_REPORT_SCHEMA_VERSION,
        state,
        buckets,
        game_files,
        metadata,
        protected_roots,
    })
}

/// Observe a protected root without entering it. Presence is the only fact
/// reported; contents are never traversed for reclaimability.
fn protected_root(store: &Path, root: &'static str) -> ProtectedRoot {
    let (status, reason) = match dir_status(&store.join(root)) {
        DirStatus::Present => (
            ProtectedRootStatus::Protected,
            "protected app-owned or user data; never scanned",
        ),
        DirStatus::Absent => (ProtectedRootStatus::Absent, "no such root for this library"),
        DirStatus::Unavailable => (
            ProtectedRootStatus::Unavailable,
            "could not be inspected safely",
        ),
    };
    ProtectedRoot {
        root,
        status,
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const PLATFORM: &str = "windows-x86_64";
    const VERSION: &str = "1.20.4";
    const PROFILE_ID: &str = "7b0e4a56-1d2e-4c3f-9a8b-1234567890ab";

    /// Synthetic fixture digests are real SHA-1 sums of fixture bytes only.
    /// Nothing here reads or writes a real app-data directory.
    fn digest(bytes: &[u8]) -> String {
        hex::encode(Sha1::digest(bytes))
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    fn fixture_json(value: &serde_json::Value) -> Vec<u8> {
        serde_json::to_vec(value).unwrap()
    }

    /// Fixture store rooted at a synthetic temporary directory. Marked as
    /// fixture data: it is never a real app-data directory.
    struct FixtureStore {
        #[allow(dead_code)]
        temp: tempfile::TempDir,
        root: PathBuf,
    }

    impl FixtureStore {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("fixture-app-root");
            // The store root carries every fixed section from the start,
            // mirroring the layout a real store has: an existing store is
            // never missing one.
            fs::create_dir_all(root.join(GAME_FILES_ROOT).join("objects")).unwrap();
            fs::create_dir_all(root.join(GAME_FILES_ROOT).join("generations")).unwrap();
            fs::create_dir_all(root.join(GAME_FILES_ROOT).join("active")).unwrap();
            fs::create_dir_all(root.join(METADATA_ROOT).join("objects")).unwrap();
            fs::create_dir_all(root.join(METADATA_ROOT).join("versions")).unwrap();
            Self { temp, root }
        }

        fn generation(&self, pin: &str, client: &[u8], libraries: &[&[u8]]) {
            let mut paths = serde_json::Map::new();
            paths.insert(
                format!("versions/{VERSION}/{VERSION}.jar"),
                serde_json::Value::String(digest(client)),
            );
            for (index, bytes) in libraries.iter().enumerate() {
                paths.insert(
                    format!("libraries/{index}.jar"),
                    serde_json::Value::String(digest(bytes)),
                );
            }
            let raw = fixture_json(&serde_json::json!({
                "format": 1,
                "version": VERSION,
                "metadataSha1": pin,
                "platform": PLATFORM,
                "clientSha1": digest(client),
                "classpath": [],
                "nativeArchives": [],
                "paths": paths,
            }));
            let name = format!("{PLATFORM}-{pin}.json");
            write_file(
                &self
                    .root
                    .join(GAME_FILES_ROOT)
                    .join("generations")
                    .join(name),
                &raw,
            );
        }

        fn receipt(&self, pin: &str) {
            self.receipt_with_version(pin, VERSION);
        }

        fn receipt_with_version(&self, pin: &str, version: &str) {
            let raw = fixture_json(&serde_json::json!({
                "format": 1,
                "profileId": PROFILE_ID,
                "version": version,
                "metadataSha1": pin,
                "platform": PLATFORM,
            }));
            let name = format!("{PROFILE_ID}.json");
            write_file(
                &self.root.join(GAME_FILES_ROOT).join("active").join(name),
                &raw,
            );
        }

        fn game_object(&self, bytes: &[u8], damaged: bool) -> String {
            let digest = digest(bytes);
            let body = if damaged {
                b"corrupted fixture payload".to_vec()
            } else {
                bytes.to_vec()
            };
            let path = self
                .root
                .join(GAME_FILES_ROOT)
                .join("objects")
                .join(&digest[..2])
                .join(&digest);
            write_file(&path, &body);
            digest
        }

        fn metadata_object(&self, bytes: &[u8]) -> String {
            let digest = digest(bytes);
            let path = self.root.join(METADATA_ROOT).join("objects").join(&digest);
            write_file(&path, bytes);
            digest
        }

        fn version_pin(&self, id: &str, referenced: &[u8]) {
            let sha1 = digest(referenced);
            self.version_pin_with_url(
                id,
                referenced,
                &format!("https://piston-meta.mojang.com/v1/packages/{sha1}/{id}.json"),
            );
        }

        fn version_pin_with_url(&self, id: &str, referenced: &[u8], url: &str) {
            let sha1 = digest(referenced);
            let raw = fixture_json(&serde_json::json!({
                "id": id,
                "type": "release",
                "url": url,
                "sha1": sha1,
            }));
            let name = format!("{id}.json");
            write_file(
                &self.root.join(METADATA_ROOT).join("versions").join(name),
                &raw,
            );
        }
    }

    fn report(root: &Path) -> ReclaimReport {
        reclaim_report(root, || false).expect("fixture report completes")
    }

    fn object_status(entry: &ObjectEntry) -> ObjectStatus {
        entry.status
    }

    #[test]
    fn unreferenced_metadata_object_is_reported_as_reclaimable() {
        let fixture = FixtureStore::new();
        let referenced = b"referenced metadata";
        let orphan = b"orphaned metadata";
        fixture.version_pin("1.20.4", referenced);
        fixture.metadata_object(referenced);
        fixture.metadata_object(orphan);

        let before = tree_snapshot(&fixture.root);
        let value = report(&fixture.root);
        let after = tree_snapshot(&fixture.root);

        assert_eq!(before, after, "S1 scope: report runs must not mutate");
        assert_eq!(value.state, ReclaimState::Resolved);
        let metadata = &value.metadata;
        assert_eq!(metadata.state, ReclaimState::Resolved);
        assert_eq!(
            object_status(&metadata.objects[&digest(orphan)]),
            ObjectStatus::Unreferenced
        );
        assert_eq!(
            object_status(&metadata.objects[&digest(referenced)]),
            ObjectStatus::Referenced
        );
        assert_eq!(
            metadata.counts.objects.unreferenced, 1,
            "exactly one reclaim candidate is reported"
        );
        assert_eq!(
            value.buckets.reclaimable_bytes,
            orphan.len() as u64,
            "only the orphan counts as reclaimable"
        );
    }

    #[test]
    fn shared_game_object_referenced_by_an_active_receipt_is_reported_reachable() {
        let fixture = FixtureStore::new();
        let client = b"fixture client bytes";
        let library = b"shared library bytes";
        let pin = digest(b"generation metadata document");
        // The canonical client JAR is stored under `clients/`, outside the
        // scanned roots, so only the library is written as a sharded object.
        fixture.game_object(library, false);
        fixture.generation(&pin, client, &[library]);
        fixture.receipt(&pin);

        let value = report(&fixture.root);

        assert_eq!(value.state, ReclaimState::Resolved);
        assert_eq!(value.game_files.counts.receipts, 1);
        assert_eq!(value.game_files.counts.orphaned_generations, 0);
        assert_eq!(value.game_files.counts.dangling_receipts, 0);
        assert_eq!(value.game_files.counts.deferred_clients, 1);
        let library_entry = &value.game_files.objects[&digest(library)];
        assert_eq!(object_status(library_entry), ObjectStatus::Referenced);
        assert!(
            !value.game_files.objects.contains_key(&digest(client)),
            "the client JAR lives outside the scanned roots and is never classified"
        );
        assert_eq!(
            value.game_files.counts.objects.unreferenced, 0,
            "no game object is a reclaim candidate"
        );
        assert_eq!(value.buckets.reclaimable_bytes, 0);
        assert_eq!(value.buckets.reachable_bytes, library.len() as u64);
    }

    #[test]
    fn dangling_receipt_fails_the_scan_closed() {
        let fixture = FixtureStore::new();
        let library = b"dangling receipt library bytes";
        fixture.game_object(library, false);
        // A valid receipt naming a generation whose manifest is absent from
        // `generations/`: the receipt proves the generation is active, so the
        // scan must fail closed instead of offering its objects.
        let pin = digest(b"dangling receipt generation manifest");
        fixture.receipt(&pin);

        let value = report(&fixture.root);

        assert_eq!(value.state, ReclaimState::Indeterminate);
        assert_eq!(value.game_files.state, ReclaimState::Indeterminate);
        assert_eq!(value.game_files.counts.receipts, 1);
        assert_eq!(value.game_files.counts.dangling_receipts, 1);
        let entry = &value.game_files.objects[&digest(library)];
        assert_eq!(object_status(entry), ObjectStatus::Indeterminate);
        assert_eq!(value.buckets.reclaimable_bytes, 0);
    }

    #[test]
    fn dangling_receipt_hides_its_metadata_document() {
        let fixture = FixtureStore::new();
        // The generation manifest is absent, so the metadata document it
        // names is invisible to this scan. Its bytes sit in the metadata
        // root and must never be reported as reclaimable.
        let document = b"dangling receipt generation manifest";
        let pin = digest(document);
        fixture.metadata_object(document);
        let orphan = b"unrelated dangling receipt orphan";
        fixture.metadata_object(orphan);
        fixture.receipt(&pin);

        let value = report(&fixture.root);

        assert_eq!(value.state, ReclaimState::Indeterminate);
        assert_eq!(value.metadata.state, ReclaimState::Indeterminate);
        assert_eq!(
            object_status(&value.metadata.objects[&pin]),
            ObjectStatus::Indeterminate,
            "the receipt-named metadata document is never a reclaim candidate"
        );
        assert_eq!(
            object_status(&value.metadata.objects[&digest(orphan)]),
            ObjectStatus::Indeterminate
        );
        assert_eq!(value.buckets.reclaimable_bytes, 0);
    }

    #[test]
    fn uninspectable_generation_manifest_marks_metadata_indeterminate() {
        let fixture = FixtureStore::new();
        // A generation manifest that exists but cannot be parsed: its named
        // metadata document cannot enter the reference set, so the metadata
        // scan must fail closed rather than offer that document's bytes.
        let document = b"uninspectable generation manifest document";
        let pin = digest(document);
        fixture.metadata_object(document);
        let orphan = b"unrelated uninspectable manifest orphan";
        fixture.metadata_object(orphan);
        let name = format!("{PLATFORM}-{pin}.json");
        write_file(
            &fixture
                .root
                .join(GAME_FILES_ROOT)
                .join("generations")
                .join(name),
            b"not a generation manifest",
        );

        let value = report(&fixture.root);

        assert_eq!(value.state, ReclaimState::Indeterminate);
        assert_eq!(value.metadata.state, ReclaimState::Indeterminate);
        assert_eq!(
            object_status(&value.metadata.objects[&pin]),
            ObjectStatus::Indeterminate
        );
        assert_eq!(
            object_status(&value.metadata.objects[&digest(orphan)]),
            ObjectStatus::Indeterminate
        );
        assert_eq!(value.buckets.reclaimable_bytes, 0);
    }

    #[test]
    fn game_only_failure_keeps_complete_metadata_references_resolved() {
        let fixture = FixtureStore::new();
        // A game-root failure that leaves the generation graph complete
        // (the manifest parsed, the receipt file is garbage): the metadata
        // root keeps resolving and its unreferenced orphan stays a
        // diagnostic candidate.
        let client = b"game only failure client";
        let document = b"game only failure metadata document";
        let pin = digest(document);
        fixture.generation(&pin, client, &[]);
        fixture.metadata_object(document);
        write_file(
            &fixture
                .root
                .join(GAME_FILES_ROOT)
                .join("active")
                .join(format!("{PROFILE_ID}.json")),
            b"not a receipt",
        );
        let orphan = b"game only failure orphan";
        fixture.metadata_object(orphan);

        let value = report(&fixture.root);

        assert_eq!(value.state, ReclaimState::Indeterminate);
        assert_eq!(value.game_files.state, ReclaimState::Indeterminate);
        assert_eq!(value.metadata.state, ReclaimState::Resolved);
        assert_eq!(
            object_status(&value.metadata.objects[&pin]),
            ObjectStatus::Referenced,
            "the manifest-named metadata document is still referenced"
        );
        assert_eq!(
            object_status(&value.metadata.objects[&digest(orphan)]),
            ObjectStatus::Unreferenced
        );
        assert_eq!(
            value.buckets.reclaimable_bytes,
            orphan.len() as u64,
            "a complete metadata reference set is not downgraded by game-only failures"
        );
    }

    #[test]
    fn receipt_version_mismatch_is_a_dangling_receipt() {
        let fixture = FixtureStore::new();
        let client = b"version mismatch client";
        let library = b"version mismatch library";
        let pin = digest(b"version mismatch metadata document");
        fixture.game_object(library, false);
        fixture.generation(&pin, client, &[library]);
        // The receipt's own fields are valid, but it claims a version the
        // named manifest does not describe: the receipt is dangling and the
        // scan fails closed.
        fixture.receipt_with_version(&pin, "9.9.9-mismatch");

        let value = report(&fixture.root);

        assert_eq!(value.state, ReclaimState::Indeterminate);
        assert_eq!(value.game_files.state, ReclaimState::Indeterminate);
        assert_eq!(value.game_files.counts.receipts, 1);
        assert_eq!(value.game_files.counts.dangling_receipts, 1);
        assert_eq!(value.game_files.counts.deferred_clients, 1);
        assert_eq!(
            object_status(&value.game_files.objects[&digest(library)]),
            ObjectStatus::Indeterminate
        );
        assert_eq!(value.buckets.reclaimable_bytes, 0);
    }

    #[test]
    fn pin_with_unapproved_url_is_damaged() {
        let fixture = FixtureStore::new();
        // A pin whose URL does not match an approved mirror path: it counts
        // as a damaged pin and fails the scan closed, never a validated
        // version.
        let referenced = b"unapproved url pin target";
        fixture.version_pin_with_url(
            VERSION,
            referenced,
            "https://unapproved.example/v1/packages/invalid",
        );
        fixture.metadata_object(referenced);
        let orphan = b"unapproved url orphan";
        fixture.metadata_object(orphan);

        let value = report(&fixture.root);

        assert_eq!(value.state, ReclaimState::Indeterminate);
        assert_eq!(value.metadata.state, ReclaimState::Indeterminate);
        assert_eq!(value.metadata.counts.versions, 0);
        assert_eq!(value.metadata.counts.damaged_pins, 1);
        assert_eq!(
            object_status(&value.metadata.objects[&digest(referenced)]),
            ObjectStatus::Indeterminate
        );
        assert_eq!(value.buckets.reclaimable_bytes, 0);
    }

    #[test]
    fn cancelled_scan_reports_nothing() {
        let fixture = FixtureStore::new();
        let client = b"cancelled scan client";
        let pin = digest(b"cancelled scan metadata document");
        fixture.generation(&pin, client, &[]);
        fixture.receipt(&pin);
        fixture.metadata_object(b"cancelled scan orphan");

        assert!(
            reclaim_report(&fixture.root, || true).is_none(),
            "a cancelled scan yields no report"
        );
        let empty = tempfile::tempdir().unwrap();
        assert!(
            reclaim_report(empty.path(), || true).is_none(),
            "cancellation is honoured before any root is inspected"
        );
    }

    #[test]
    fn leased_or_active_view_content_is_reported_protected() {
        let fixture = FixtureStore::new();
        let client = b"active view client";
        let pin = digest(b"active view metadata");
        fixture.generation(&pin, client, &[]);
        fixture.receipt(&pin);

        // A profile view directory must never be classified, only observed.
        write_file(
            &fixture
                .root
                .join(INSTANCES_ROOT)
                .join(PROFILE_ID)
                .join("content")
                .join("copy.bin"),
            b"private view bytes",
        );

        let value = report(&fixture.root);

        let protected = value
            .protected_roots
            .iter()
            .find(|root| root.root == INSTANCES_ROOT)
            .expect("instances root is observed");
        assert_eq!(protected.status, ProtectedRootStatus::Protected);
        // The instance copy's digest must never surface as a reclaim
        // candidate: view content is protected app-owned state, never
        // classified as unreferenced. (The previous assertion here checked
        // that no key was empty, which no digest can satisfy by construction.)
        let copy_digest = digest(b"private view bytes");
        assert!(
            !value
                .game_files
                .objects
                .values()
                .any(|entry| entry.digest == copy_digest && entry.status.is_reclaim_candidate()),
            "the instance copy digest is never reported reclaimable"
        );
        assert_eq!(
            value.buckets.reclaimable_bytes, 0,
            "view content is never reported reclaimable"
        );
    }

    #[test]
    fn reclaimable_report_schema_has_all_buckets() {
        let fixture = FixtureStore::new();
        let orphan = b"unreferenced metadata bytes";
        fixture.metadata_object(orphan);

        let value = report(&fixture.root);

        assert_eq!(value.schema_version, RECLAIM_REPORT_SCHEMA_VERSION);
        assert_eq!(value.schema_version, 1);
        assert_eq!(value.buckets.total_bytes, orphan.len() as u64);
        assert_eq!(value.buckets.reachable_bytes, 0);
        assert_eq!(value.buckets.reclaimable_bytes, orphan.len() as u64);
        assert_eq!(value.buckets.protected_bytes, 0);
        assert_eq!(value.buckets.leased_bytes, 0);
        assert_eq!(
            value.buckets.total_bytes,
            value.buckets.reachable_bytes
                + value.buckets.reclaimable_bytes
                + value.buckets.protected_bytes
                + value.buckets.leased_bytes,
            "buckets are disjoint and account for every observed byte"
        );
    }

    #[test]
    fn damaged_but_referenced_artifact_is_reported_not_deleted() {
        let fixture = FixtureStore::new();
        let client = b"damaged artifact client";
        let library = b"damaged artifact library";
        let pin = digest(b"damaged artifact metadata");
        fixture.game_object(library, true);
        fixture.generation(&pin, client, &[library]);
        fixture.receipt(&pin);

        let before = tree_snapshot(&fixture.root);
        let value = report(&fixture.root);
        let after = tree_snapshot(&fixture.root);

        assert_eq!(before, after, "damaged artifacts are reported, not deleted");
        let entry = &value.game_files.objects[&digest(library)];
        assert_eq!(object_status(entry), ObjectStatus::ReferencedDamaged);
        assert_eq!(value.game_files.counts.objects.referenced_damaged, 1);
        assert_eq!(entry.bytes, Some(b"corrupted fixture payload".len() as u64));
        assert_eq!(
            value.buckets.protected_bytes,
            b"corrupted fixture payload".len() as u64,
            "damaged-but-referenced bytes stay protected"
        );
        assert_eq!(value.buckets.reclaimable_bytes, 0);
    }

    #[test]
    fn world_backup_root_is_excluded_from_reclaim_scan() {
        let fixture = FixtureStore::new();
        let backup = b"player world backup bytes";
        write_file(
            &fixture
                .root
                .join(WORLD_BACKUPS_ROOT)
                .join("backup-archive.bin"),
            backup,
        );
        let referenced = b"referenced metadata for exclusion";
        fixture.version_pin("1.20.4", referenced);
        fixture.metadata_object(referenced);

        let before = tree_snapshot(&fixture.root);
        let value = report(&fixture.root);
        let after = tree_snapshot(&fixture.root);

        assert_eq!(before, after);
        let protected = value
            .protected_roots
            .iter()
            .find(|root| root.root == WORLD_BACKUPS_ROOT)
            .expect("world backup root is observed");
        assert_eq!(protected.status, ProtectedRootStatus::Protected);
        assert_eq!(value.buckets.reclaimable_bytes, 0);
    }

    #[test]
    fn report_run_does_not_modify_the_fixture_tree() {
        let fixture = FixtureStore::new();
        let orphan = b"read-only fixture orphan";
        let client = b"read-only fixture client";
        let pin = digest(b"read-only fixture metadata");
        fixture.metadata_object(orphan);
        fixture.generation(&pin, client, &[]);
        fixture.receipt(&pin);

        let before = tree_snapshot(&fixture.root);
        let first = report(&fixture.root);
        let middle = tree_snapshot(&fixture.root);
        let second = report(&fixture.root);
        let after = tree_snapshot(&fixture.root);

        assert_eq!(before, middle);
        assert_eq!(middle, after);
        assert_eq!(first, second, "reports are deterministic for a fixed tree");
    }

    #[test]
    fn truncated_listing_fails_the_scan_closed() {
        let fixture = FixtureStore::new();
        let client = b"truncation fixture client";
        let library = b"truncation fixture library";
        let pin = digest(b"truncation fixture metadata");
        fixture.game_object(library, false);
        fixture.generation(&pin, client, &[library]);
        fixture.receipt(&pin);
        let referenced = b"truncation fixture pin target";
        fixture.version_pin(VERSION, referenced);
        fixture.metadata_object(referenced);
        let orphan = b"truncation fixture orphan";
        fixture.metadata_object(orphan);

        // Baseline: both roots resolve and only the metadata orphan is a
        // candidate.
        let baseline = report(&fixture.root);
        assert_eq!(baseline.state, ReclaimState::Resolved);
        assert_eq!(baseline.game_files.state, ReclaimState::Resolved);
        assert_eq!(baseline.metadata.state, ReclaimState::Resolved);
        assert_eq!(baseline.buckets.reclaimable_bytes, orphan.len() as u64);

        // Forcing `truncated` on one directory at a time exercises every
        // enumeration's over-limit handling; synthetic fixtures cannot
        // create a directory that large. The forced root must report
        // indeterminate with no object classified reclaimable. The
        // unaffected root still resolves, so the global bucket keeps
        // exactly the unaffected root's orphan bytes — proof that the
        // truncated root contributed none.
        let shard = &digest(library)[..2];
        let targets = [
            (fixture.root.join(GAME_FILES_ROOT).join("objects"), "game"),
            (
                fixture
                    .root
                    .join(GAME_FILES_ROOT)
                    .join("objects")
                    .join(shard),
                "game",
            ),
            (
                fixture.root.join(GAME_FILES_ROOT).join("generations"),
                "generations",
            ),
            (fixture.root.join(GAME_FILES_ROOT).join("active"), "game"),
            (fixture.root.join(METADATA_ROOT).join("objects"), "metadata"),
            (
                fixture.root.join(METADATA_ROOT).join("versions"),
                "metadata",
            ),
        ];
        for (target, affected) in targets {
            FORCE_TRUNCATED.with(|slot| *slot.borrow_mut() = Some(target.clone()));
            let value = report(&fixture.root);
            FORCE_TRUNCATED.with(|slot| *slot.borrow_mut() = None);

            let affected_root = if affected == "metadata" {
                &value.metadata
            } else {
                &value.game_files
            };
            assert_eq!(
                value.state,
                ReclaimState::Indeterminate,
                "aggregate state fails closed when {affected} listings truncate"
            );
            assert_eq!(
                affected_root.state,
                ReclaimState::Indeterminate,
                "{affected} root fails closed"
            );
            assert!(
                affected_root
                    .objects
                    .values()
                    .all(|entry| entry.status == ObjectStatus::Indeterminate),
                "every {affected} object is indeterminate, never reclaimable"
            );
            // A truncated `generations` listing can hide a named metadata
            // document, so the metadata root fails closed too and no root
            // resolves.
            let expected = if affected == "game" {
                orphan.len() as u64
            } else {
                0
            };
            assert_eq!(
                value.buckets.reclaimable_bytes, expected,
                "the truncated {affected} root contributes no reclaimable bytes"
            );
        }
    }

    #[test]
    fn missing_reference_section_fails_the_root_closed() {
        // A fixed section missing from an existing store is corruption, not
        // an empty store: the report contract degrades such a store to
        // partial, so the scan must fail the affected root closed and never
        // offer its bytes as reclaimable.
        for (section, affected) in [
            ("generations", "game"),
            ("active", "game"),
            ("versions", "metadata"),
        ] {
            let fixture = FixtureStore::new();
            let client = b"missing section client";
            let pin = digest(b"missing section metadata");
            fixture.generation(&pin, client, &[]);
            fixture.receipt(&pin);
            let referenced = b"missing section pin target";
            fixture.version_pin(VERSION, referenced);
            fixture.metadata_object(referenced);

            let baseline = report(&fixture.root);
            assert_eq!(baseline.state, ReclaimState::Resolved);
            assert_eq!(baseline.buckets.reclaimable_bytes, 0);

            let section_dir = if section == "versions" {
                fixture.root.join(METADATA_ROOT).join(section)
            } else {
                fixture.root.join(GAME_FILES_ROOT).join(section)
            };
            fs::remove_dir_all(&section_dir).unwrap();

            let value = report(&fixture.root);
            let affected_root = if affected == "game" {
                &value.game_files
            } else {
                &value.metadata
            };
            assert_eq!(
                value.state,
                ReclaimState::Indeterminate,
                "aggregate state fails closed when {section} is missing"
            );
            assert_eq!(
                affected_root.state,
                ReclaimState::Indeterminate,
                "missing {section} fails the {affected} root closed"
            );
            assert_eq!(
                value.buckets.reclaimable_bytes, 0,
                "a store with a missing fixed section offers no reclaim candidates"
            );
        }
    }

    fn tree_snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
        fn walk(base: &Path, dir: &Path, snapshot: &mut BTreeMap<String, Vec<u8>>) {
            let mut entries: Vec<_> = fs::read_dir(dir)
                .unwrap()
                .map(|entry| entry.unwrap())
                .collect();
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let path = entry.path();
                let relative = path
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                let meta = fs::symlink_metadata(&path).unwrap();
                if meta.is_dir() {
                    snapshot.insert(format!("{relative}/"), Vec::new());
                    walk(base, &path, snapshot);
                } else {
                    snapshot.insert(relative, fs::read(&path).unwrap());
                }
            }
        }
        let mut snapshot = BTreeMap::new();
        walk(root, root, &mut snapshot);
        snapshot
    }
}
