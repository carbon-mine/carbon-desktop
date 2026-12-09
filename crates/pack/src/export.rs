//! Preview and deterministic export of an imported pack instance to `.mrpack`.
//!
//! A `.mrpack` is a reference format: `modrinth.index.json` declares every
//! artifact by path, size, hashes, download origins and environment, and the
//! consuming launcher downloads the bytes. Export therefore preserves the
//! declared references exactly; it never embeds, downloads or re-hashes
//! artifact bytes into the index.
//!
//! Only overrides recorded by [`crate::overrides`] can be exported, and only
//! with explicit opt-in. Everything else under `game/` is untracked personal
//! content: it is counted for the preview but never written to an archive.
//!
//! Preview and write share one plan. [`export_instance`] builds the plan and
//! writes it immediately; [`export_reviewed`] refuses a write when the instance
//! changed after the supplied [`ExportReview`].
//!
//! The written `modrinth.index.json` is a semantic round-trip, not a byte copy
//! of the stored JSON: every field and every artifact reference is preserved,
//! but the `files` array is sorted by path so equal instances export equal
//! archives.

use crate::{
    check_game_path, label, overrides, valid_path, Artifact, Index, INDEX, MAX_ARCHIVE,
    MAX_ENTRIES, MAX_INDEX, MAX_UNPACKED,
};
use carbon_compat::{GameVersion, Sha1Digest, Sha512Digest};
use overrides::{OverrideLayer, ReceiptError};
use serde_json::Value;
use sha1::{Digest as _, Sha1};
use sha2::{Digest as _, Sha256, Sha512};
use std::{
    collections::BTreeSet,
    fmt,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;
use zip::{
    write::{SimpleFileOptions, ZipWriter},
    CompressionMethod, DateTime, System,
};

/// The number of `game/` entries inspected while counting untracked files.
const MAX_SCANNED_ENTRIES: usize = 10_000;
const MAX_SCAN_DEPTH: usize = 16;
const SNAPSHOT_NAMESPACE: &[u8] = b"carbon-pack-export-v1";

/// What an export review must include in the archive.
///
/// Every flag defaults to the conservative choice: no overrides, no omissions
/// and no overwrite.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ExportOptions {
    /// Include the overrides recorded in `pack.overrides.json`.
    pub include_pack_overrides: bool,
    /// Allow missing or edited overrides to be omitted from the archive.
    pub allow_override_omissions: bool,
    /// Replace an existing destination file.
    pub replace: bool,
}

/// A user-facing condition the preview must show.
///
/// Warnings never contain a local path, a file name or a personal value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExportWarning {
    ArtifactAbsent,
    ArtifactMismatch,
    OverrideMissing,
    OverrideDrifted,
    UntrackedFilesIgnored,
    LegacyReceipt,
    LossyLoader,
    EmptyIndex,
}

impl ExportWarning {
    /// The sentence rendered next to this warning; it carries no local path.
    pub fn message(self) -> &'static str {
        match self {
            Self::ArtifactAbsent => {
                "Some pack files are not present locally. The export keeps their declared download references."
            }
            Self::ArtifactMismatch => {
                "Some local pack files do not match their declared hashes. The export keeps the declared references."
            }
            Self::OverrideMissing => {
                "Some imported pack overrides are missing from this instance."
            }
            Self::OverrideDrifted => {
                "Some imported pack overrides were edited in this instance."
            }
            Self::UntrackedFilesIgnored => {
                "Files in game/ that are not part of the imported pack will not be exported."
            }
            Self::LegacyReceipt => {
                "This instance has no pack override receipt, so its files cannot be treated as pack content."
            }
            Self::LossyLoader => {
                "The pack loader could not be matched to the instance metadata."
            }
            Self::EmptyIndex => "The pack index lists no downloadable files.",
        }
    }
}

/// Why an export could not be planned or written.
///
/// Messages are user-facing and never contain a local path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExportError {
    InstanceUnavailable,
    IndexUnavailable,
    IndexInvalid,
    InvalidReceipt,
    ReceiptMismatch,
    LegacyInstance,
    RequiresOverrideOptIn,
    OverrideMissing,
    OverrideDrifted,
    SourceChanged,
    DestinationExists,
    InvalidDestination,
    LimitExceeded,
    WriteFailed,
}

impl fmt::Display for ExportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InstanceUnavailable => {
                "This instance is unavailable. Reload the profile library."
            }
            Self::IndexUnavailable => "This instance has no readable Modrinth pack index.",
            Self::IndexInvalid => "The saved pack index is not a supported Modrinth pack.",
            Self::InvalidReceipt => "The pack override receipt is invalid and cannot be exported.",
            Self::ReceiptMismatch => "The pack override receipt does not belong to this pack.",
            Self::LegacyInstance => {
                "This instance predates override provenance and cannot be exported."
            }
            Self::RequiresOverrideOptIn => {
                "Include the imported pack overrides to export them, or leave them out."
            }
            Self::OverrideMissing => {
                "An imported pack override is missing. Re-import the pack or allow omissions."
            }
            Self::OverrideDrifted => {
                "An imported pack override was edited. Re-import the pack or allow omissions."
            }
            Self::SourceChanged => {
                "The instance changed after the preview. Preview the export again."
            }
            Self::DestinationExists => "A file already exists at the chosen export destination.",
            Self::InvalidDestination => "Choose a file destination for the export.",
            Self::LimitExceeded => "The export exceeds the supported pack limits.",
            Self::WriteFailed => "Could not write the export. Check free disk space.",
        })
    }
}

impl std::error::Error for ExportError {}

/// The classification of one declared artifact's local bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocalState {
    PresentVerified,
    PresentMismatch,
    Absent,
}

/// One override selected for the archive.
#[derive(Clone, Debug)]
struct PlannedOverride {
    path: String,
    layer: OverrideLayer,
    size: u64,
    sha256: overrides::Sha256Digest,
}

/// The single plan shared by preview and write.
struct Plan {
    review: ExportReview,
    index_json: Vec<u8>,
    overrides: Vec<PlannedOverride>,
    strict_omission: Option<ExportError>,
    input_bytes: u64,
    game: PathBuf,
}

/// Everything the preview may show about one planned export.
///
/// It carries counts, warnings and the opt-in gate. It never carries a local
/// path, an untracked file name or a credential.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExportReview {
    pub profile_name: String,
    pub version: String,
    pub loader: Option<String>,
    pub game_version: String,
    pub artifact_count: usize,
    pub artifact_present_verified: usize,
    pub artifact_present_mismatch: usize,
    pub artifact_absent: usize,
    pub override_count: usize,
    pub override_omitted: usize,
    pub untracked_count: usize,
    pub referenced_bytes: u64,
    pub override_bytes: u64,
    pub warnings: Vec<ExportWarning>,
    /// `true` when the receipt has overrides and the caller has not opted in.
    pub requires_override_opt_in: bool,
    /// `true` only when the write would be accepted as reviewed.
    pub can_export: bool,
    snapshot: String,
}

impl ExportReview {
    /// The stable digest of the exact source state this review described.
    ///
    /// [`export_reviewed`] compares it immediately before writing.
    pub fn source_snapshot(&self) -> &str {
        &self.snapshot
    }
}

/// The published result of an export.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExportOutcome {
    pub destination: PathBuf,
    pub bytes: u64,
    pub entries: usize,
    pub artifact_refs: usize,
    pub overrides: usize,
    pub omissions: usize,
    pub sha256: String,
}

/// Build the preview for one instance without writing anything.
pub fn review_export(
    root: &Path,
    profile_id: Uuid,
    options: &ExportOptions,
) -> Result<ExportReview, ExportError> {
    Ok(build_plan(root, profile_id, options)?.review)
}

/// Review the instance and write the planned archive in one step.
///
/// The plan is built and consumed together, so preview and write cannot
/// disagree. Use [`export_reviewed`] to enforce a previously shown preview.
pub fn export_instance(
    root: &Path,
    profile_id: Uuid,
    options: &ExportOptions,
    destination: &Path,
) -> Result<ExportOutcome, ExportError> {
    let plan = build_plan(root, profile_id, options)?;
    write_plan(&plan, options, destination)
}

/// Write the archive only if `review` still describes the instance's state.
///
/// A changed index or receipt is refused with [`ExportError::SourceChanged`]
/// and nothing is written; the caller must preview again.
pub fn export_reviewed(
    root: &Path,
    profile_id: Uuid,
    options: &ExportOptions,
    review: &ExportReview,
    destination: &Path,
) -> Result<ExportOutcome, ExportError> {
    let plan = build_plan(root, profile_id, options)?;
    if plan.review.snapshot != review.snapshot {
        return Err(ExportError::SourceChanged);
    }
    write_plan(&plan, options, destination)
}

fn build_plan(root: &Path, profile_id: Uuid, options: &ExportOptions) -> Result<Plan, ExportError> {
    let profile = carbon_profiles::existing_profile(root, profile_id)
        .map_err(|_| ExportError::InstanceUnavailable)?
        .ok_or(ExportError::InstanceUnavailable)?;
    let instance = root.join("instances-v1").join(profile_id.to_string());
    let index_bytes =
        read_bounded(&instance, INDEX, MAX_INDEX).map_err(|_| ExportError::IndexUnavailable)?;
    let (mut index_value, index) = parse_index(&index_bytes)?;
    let receipt = overrides::read_receipt(&instance).map_err(map_receipt_error)?;
    let receipt_bytes = read_bounded(
        &instance,
        overrides::OVERRIDES_RECEIPT,
        overrides::MAX_OVERRIDE_RECEIPT,
    )
    .map_err(|_| ExportError::InvalidReceipt)?;

    let game_version = index
        .dependencies
        .get("minecraft")
        .cloned()
        .ok_or(ExportError::IndexInvalid)?;
    let loader = profile
        .imported_pack
        .as_ref()
        .and_then(|pack| pack.loader.as_ref())
        .map(|loader| loader.to_string());

    let mut warnings = Vec::new();
    if index.files.is_empty() {
        warnings.push(ExportWarning::EmptyIndex);
    }
    let index_declares_loader = index.dependencies.keys().any(|kind| kind != "minecraft");
    if index_declares_loader != loader.is_some() {
        warnings.push(ExportWarning::LossyLoader);
    }

    let game = instance.join("game");
    let mut listed_paths = BTreeSet::new();
    let mut referenced_bytes = 0u64;
    let mut verified = 0usize;
    let mut mismatched = 0usize;
    let mut absent = 0usize;
    for artifact in &index.files {
        listed_paths.insert(artifact.path.to_ascii_lowercase());
        referenced_bytes = referenced_bytes
            .checked_add(artifact.file_size)
            .ok_or(ExportError::LimitExceeded)?;
        if referenced_bytes > (1u64 << 40) {
            return Err(ExportError::LimitExceeded);
        }
        match local_state(&game, artifact) {
            LocalState::PresentVerified => verified += 1,
            LocalState::PresentMismatch => mismatched += 1,
            LocalState::Absent => absent += 1,
        }
    }
    if absent > 0 {
        warnings.push(ExportWarning::ArtifactAbsent);
    }
    if mismatched > 0 {
        warnings.push(ExportWarning::ArtifactMismatch);
    }

    let mut planned = Vec::with_capacity(receipt.entries.len());
    let mut missing = 0usize;
    let mut drifted = 0usize;
    let mut override_bytes = 0u64;
    let mut strict_omission = None;
    for entry in &receipt.entries {
        listed_paths.insert(entry.path.to_ascii_lowercase());
        match override_state(&game, entry) {
            Ok(()) => {
                override_bytes = override_bytes
                    .checked_add(entry.size)
                    .ok_or(ExportError::LimitExceeded)?;
                planned.push(PlannedOverride {
                    path: entry.path.clone(),
                    layer: entry.layer,
                    size: entry.size,
                    sha256: entry.sha256.clone(),
                });
            }
            Err(LocalState::Absent) => {
                missing += 1;
                if !options.allow_override_omissions {
                    strict_omission.get_or_insert(ExportError::OverrideMissing);
                }
            }
            Err(LocalState::PresentMismatch) => {
                drifted += 1;
                if !options.allow_override_omissions {
                    strict_omission.get_or_insert(ExportError::OverrideDrifted);
                }
            }
            Err(LocalState::PresentVerified) => unreachable!("verified override is an error"),
        }
    }
    if missing > 0 {
        warnings.push(ExportWarning::OverrideMissing);
    }
    if drifted > 0 {
        warnings.push(ExportWarning::OverrideDrifted);
    }
    planned.sort_by(|left, right| left.path.cmp(&right.path));

    let untracked = count_untracked(&game, &listed_paths);
    if untracked > 0 {
        warnings.push(ExportWarning::UntrackedFilesIgnored);
    }

    let index_json = sorted_index(&mut index_value)?;
    let snapshot = source_snapshot(
        profile_id,
        &profile.name,
        &index.version_id,
        loader.as_deref().unwrap_or_default(),
        &game_version,
        &index_bytes,
        &receipt_bytes,
    );
    let requires_override_opt_in = !receipt.entries.is_empty() && !options.include_pack_overrides;
    let can_export = !requires_override_opt_in && strict_omission.is_none();
    let overridden = missing + drifted;
    let input_bytes = (index_json.len() as u64)
        .checked_add(override_bytes)
        .ok_or(ExportError::LimitExceeded)?;
    let review = ExportReview {
        profile_name: profile.name,
        version: index.version_id,
        loader,
        game_version,
        artifact_count: index.files.len(),
        artifact_present_verified: verified,
        artifact_present_mismatch: mismatched,
        artifact_absent: absent,
        override_count: receipt.entries.len(),
        override_omitted: overridden,
        untracked_count: untracked,
        referenced_bytes,
        override_bytes,
        warnings,
        requires_override_opt_in,
        can_export,
        snapshot,
    };
    Ok(Plan {
        review,
        index_json,
        overrides: planned,
        strict_omission,
        input_bytes,
        game,
    })
}

fn map_receipt_error(error: ReceiptError) -> ExportError {
    match error {
        ReceiptError::LegacyInstance => ExportError::LegacyInstance,
        ReceiptError::SourceMismatch => ExportError::ReceiptMismatch,
        _ => ExportError::InvalidReceipt,
    }
}

fn read_bounded(instance: &Path, name: &str, limit: u64) -> Result<Vec<u8>, ExportError> {
    let file =
        overrides::open_regular(&instance.join(name)).map_err(|_| ExportError::WriteFailed)?;
    let meta = file.metadata().map_err(|_| ExportError::WriteFailed)?;
    if meta.len() > limit {
        return Err(ExportError::LimitExceeded);
    }
    let mut data = Vec::new();
    file.take(limit)
        .read_to_end(&mut data)
        .map_err(|_| ExportError::WriteFailed)?;
    Ok(data)
}

fn parse_index(bytes: &[u8]) -> Result<(Value, Index), ExportError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| ExportError::IndexInvalid)?;
    let index: Index = serde_json::from_slice(bytes).map_err(|_| ExportError::IndexInvalid)?;
    if index.format_version != 1
        || index.game != "minecraft"
        || !label(&index.name)
        || !label(&index.version_id)
        || index.files.len() > MAX_ENTRIES
    {
        return Err(ExportError::IndexInvalid);
    }
    GameVersion::parse(
        index
            .dependencies
            .get("minecraft")
            .ok_or(ExportError::IndexInvalid)?,
    )
    .map_err(|_| ExportError::IndexInvalid)?;
    let mut seen = BTreeSet::new();
    for artifact in &index.files {
        if !valid_path(&artifact.path)
            || !seen.insert(artifact.path.to_ascii_lowercase())
            || Sha1Digest::parse(declared_sha1(artifact).ok_or(ExportError::IndexInvalid)?).is_err()
            || Sha512Digest::parse(declared_sha512(artifact).ok_or(ExportError::IndexInvalid)?)
                .is_err()
        {
            return Err(ExportError::IndexInvalid);
        }
        if !artifact.env.iter().all(|(key, value)| {
            matches!(key.as_str(), "client" | "server")
                && matches!(value.as_str(), "required" | "optional" | "unsupported")
        }) {
            return Err(ExportError::IndexInvalid);
        }
        if artifact.env.get("client").map(String::as_str) != Some("unsupported") {
            check_game_path(&artifact.path).map_err(|_| ExportError::IndexInvalid)?;
        }
        let downloads_ok = !artifact.downloads.is_empty()
            && artifact.downloads.iter().all(|origin| {
                url::Url::parse(origin).is_ok_and(|url| {
                    url.scheme() == "https"
                        && url.host().is_some()
                        && url.username().is_empty()
                        && url.password().is_none()
                })
            });
        if !downloads_ok {
            return Err(ExportError::IndexInvalid);
        }
    }
    Ok((value, index))
}

fn declared_sha1(artifact: &Artifact) -> Option<&str> {
    artifact.hashes.get("sha1").map(String::as_str)
}

fn declared_sha512(artifact: &Artifact) -> Option<&str> {
    artifact.hashes.get("sha512").map(String::as_str)
}

/// Sort only the `files` array; every other index field is preserved verbatim.
fn sorted_index(value: &mut Value) -> Result<Vec<u8>, ExportError> {
    let files = value
        .get_mut("files")
        .and_then(Value::as_array_mut)
        .ok_or(ExportError::IndexInvalid)?;
    files.sort_by(|left, right| path_of(left).cmp(path_of(right)));
    serde_json::to_vec(value).map_err(|_| ExportError::IndexInvalid)
}

fn path_of(value: &Value) -> &str {
    value
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn local_state(game: &Path, artifact: &Artifact) -> LocalState {
    let Ok(file) = overrides::open_regular(&game.join(&artifact.path)) else {
        return LocalState::Absent;
    };
    let Ok(meta) = file.metadata() else {
        return LocalState::Absent;
    };
    if meta.len() != artifact.file_size {
        return LocalState::PresentMismatch;
    }
    let (Some(sha1), Some(sha512)) = (declared_sha1(artifact), declared_sha512(artifact)) else {
        return LocalState::PresentMismatch;
    };
    match hash_stream(file) {
        Ok((local_sha1, local_sha512)) if local_sha1 == sha1 && local_sha512 == sha512 => {
            LocalState::PresentVerified
        }
        _ => LocalState::PresentMismatch,
    }
}

/// `Ok(())` when the recorded override bytes are still present unchanged.
fn override_state(game: &Path, entry: &overrides::OverrideEntry) -> Result<(), LocalState> {
    let Ok(file) = overrides::open_regular(&game.join(&entry.path)) else {
        return Err(LocalState::Absent);
    };
    let Ok(meta) = file.metadata() else {
        return Err(LocalState::Absent);
    };
    if meta.len() != entry.size {
        return Err(LocalState::PresentMismatch);
    }
    let mut hasher = Sha256::new();
    let mut remaining = entry.size;
    let mut buffer = vec![0u8; 16 * 1024];
    let mut file = file;
    while remaining > 0 {
        let want = remaining.min(buffer.len() as u64) as usize;
        let read = file
            .read(&mut buffer[..want])
            .map_err(|_| LocalState::PresentMismatch)?;
        if read == 0 {
            return Err(LocalState::PresentMismatch);
        }
        hasher.update(&buffer[..read]);
        remaining -= read as u64;
    }
    if hex::encode(hasher.finalize()) == entry.sha256.as_str() {
        Ok(())
    } else {
        Err(LocalState::PresentMismatch)
    }
}

fn hash_stream(mut file: File) -> Result<(String, String), ()> {
    let mut sha1 = Sha1::new();
    let mut sha512 = Sha512::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|_| ())?;
        if read == 0 {
            break;
        }
        sha1.update(&buffer[..read]);
        sha512.update(&buffer[..read]);
    }
    Ok((hex::encode(sha1.finalize()), hex::encode(sha512.finalize())))
}

fn source_snapshot(
    profile_id: Uuid,
    name: &str,
    version: &str,
    loader: &str,
    game_version: &str,
    index_bytes: &[u8],
    receipt_bytes: &[u8],
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(SNAPSHOT_NAMESPACE);
    let parts = [
        profile_id.to_string(),
        name.to_owned(),
        version.to_owned(),
        loader.to_owned(),
        game_version.to_owned(),
        hex::encode(Sha256::digest(index_bytes)),
        hex::encode(Sha256::digest(receipt_bytes)),
    ];
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    hex::encode(hasher.finalize())
}

/// Count regular files under `game/` that no receipt entry or declared
/// artifact accounts for. Names and paths are never returned.
fn count_untracked(game: &Path, known: &BTreeSet<String>) -> usize {
    let mut visited = 0usize;
    let mut untracked = 0usize;
    walk_untracked(game, "", 0, known, &mut visited, &mut untracked);
    untracked
}

fn walk_untracked(
    directory: &Path,
    prefix: &str,
    depth: usize,
    known: &BTreeSet<String>,
    visited: &mut usize,
    untracked: &mut usize,
) {
    if depth > MAX_SCAN_DEPTH || *visited >= MAX_SCANNED_ENTRIES {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        if *visited >= MAX_SCANNED_ENTRIES {
            return;
        }
        *visited += 1;
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.is_empty() || name.contains('/') || name.contains('\\') {
            continue;
        }
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if kind.is_dir() {
            walk_untracked(&entry.path(), &path, depth + 1, known, visited, untracked);
        } else if kind.is_file() && !known.contains(&path.to_ascii_lowercase()) {
            *untracked += 1;
        }
    }
}

fn archive_name(entry: &PlannedOverride) -> String {
    match entry.layer {
        OverrideLayer::Common => format!("overrides/{}", entry.path),
        OverrideLayer::Client => format!("client-overrides/{}", entry.path),
    }
}

fn file_options() -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(
            DateTime::from_date_and_time(2020, 1, 1, 0, 0, 0)
                .expect("the fixed ZIP timestamp is valid"),
        )
        .system(System::Unix)
        .unix_permissions(0o644)
}

fn write_plan(
    plan: &Plan,
    options: &ExportOptions,
    destination: &Path,
) -> Result<ExportOutcome, ExportError> {
    if plan.review.requires_override_opt_in {
        return Err(ExportError::RequiresOverrideOptIn);
    }
    if let Some(error) = plan.strict_omission {
        return Err(error);
    }
    if 1 + plan.overrides.len() > MAX_ENTRIES || plan.input_bytes > MAX_UNPACKED {
        return Err(ExportError::LimitExceeded);
    }
    let name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or(ExportError::InvalidDestination)?;
    let parent = match destination.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    match fs::symlink_metadata(destination) {
        Ok(meta) => {
            if !options.replace || !meta.file_type().is_file() {
                return Err(ExportError::DestinationExists);
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(ExportError::WriteFailed),
    }
    let temporary = parent.join(format!(".{name}.tmp-{}", Uuid::new_v4()));
    let file = File::create_new(&temporary).map_err(|_| ExportError::WriteFailed)?;
    if let Err(error) = write_archive(file, plan) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    let length = match fs::metadata(&temporary) {
        Ok(meta) => meta.len(),
        Err(_) => {
            let _ = fs::remove_file(&temporary);
            return Err(ExportError::WriteFailed);
        }
    };
    if length > MAX_ARCHIVE {
        let _ = fs::remove_file(&temporary);
        return Err(ExportError::LimitExceeded);
    }
    let bytes = match fs::read(&temporary) {
        Ok(bytes) => bytes,
        Err(_) => {
            let _ = fs::remove_file(&temporary);
            return Err(ExportError::WriteFailed);
        }
    };
    if bytes.len() as u64 != length {
        let _ = fs::remove_file(&temporary);
        return Err(ExportError::WriteFailed);
    }
    let sha256 = hex::encode(Sha256::digest(&bytes));
    if fs::rename(&temporary, destination).is_err() {
        let _ = fs::remove_file(&temporary);
        return Err(ExportError::WriteFailed);
    }
    Ok(ExportOutcome {
        destination: destination.to_path_buf(),
        bytes: length,
        entries: 1 + plan.overrides.len(),
        artifact_refs: plan.review.artifact_count,
        overrides: plan.overrides.len(),
        omissions: plan.review.override_omitted,
        sha256,
    })
}

fn write_archive(file: File, plan: &Plan) -> Result<(), ExportError> {
    let mut zip = ZipWriter::new(file);
    zip.start_file(INDEX, file_options())
        .map_err(|_| ExportError::WriteFailed)?;
    zip.write_all(&plan.index_json)
        .map_err(|_| ExportError::WriteFailed)?;
    let mut buffer = vec![0u8; 64 * 1024];
    for entry in &plan.overrides {
        zip.start_file(archive_name(entry), file_options())
            .map_err(|_| ExportError::WriteFailed)?;
        let mut input = overrides::open_regular(&plan.game.join(&entry.path))
            .map_err(|_| ExportError::SourceChanged)?;
        let mut hasher = Sha256::new();
        let mut copied = 0u64;
        loop {
            let read = input
                .read(&mut buffer)
                .map_err(|_| ExportError::WriteFailed)?;
            if read == 0 {
                break;
            }
            copied += read as u64;
            if copied > entry.size {
                return Err(ExportError::SourceChanged);
            }
            hasher.update(&buffer[..read]);
            zip.write_all(&buffer[..read])
                .map_err(|_| ExportError::WriteFailed)?;
        }
        if copied != entry.size || hex::encode(hasher.finalize()) != entry.sha256.as_str() {
            return Err(ExportError::SourceChanged);
        }
    }
    let file = zip.finish().map_err(|_| ExportError::WriteFailed)?;
    file.sync_all().map_err(|_| ExportError::WriteFailed)
}

#[cfg(test)]
mod tests;
