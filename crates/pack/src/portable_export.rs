//! Deterministic portable-profile ZIP export. Unlike [`crate::export`], this
//! format embeds local content and is not a Modrinth `.mrpack`.
//!
//! One classification plan is the single source of truth for the preview and the
//! archive writer. Every candidate entry under an instance is classified as
//! included, excluded or omitted with an explicit reason, so a file is never
//! skipped silently. Classification is deny-by-default: only game-owned portable
//! content is included, personal data requires an explicit opt-in, and anything
//! unknown is omitted. The writer re-verifies every planned byte and publishes a
//! complete archive through a same-directory temporary file: an atomic hard link
//! that refuses an existing destination, or a single rename when replacement was
//! explicitly confirmed.
use crate::{
    archive_entry_name, open_archive, register_path, valid_path, MAX_ARCHIVE, MAX_ENTRIES,
    MAX_INDEX,
};
use carbon_compat::LoaderSpec;
use carbon_profiles::Profile;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    fs::{self, File, Metadata, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use zip::{write::SimpleFileOptions, CompressionMethod, DateTime, System, ZipWriter};

/// Versioned identifier carried by the manifest so format changes are detectable.
pub const EXPORT_FORMAT: &str = "carbon-profile-export/v1";
/// Fixed manifest name. It is always the first archive member.
pub const EXPORT_MANIFEST: &str = "carbon-export.json";

const MAX_DEPTH: usize = 32;
const MAX_SCANNED: usize = MAX_ENTRIES * 4;

/// Explicit opt-in for personal data. Every category defaults to excluded.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PersonalData {
    pub saves: bool,
    pub screenshots: bool,
    pub options: bool,
    pub config: bool,
    pub resource_packs: bool,
}

/// Personal category that caused a decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum PersonalKind {
    Saves,
    Screenshots,
    Options,
    Config,
    ResourcePacks,
}

impl PersonalKind {
    fn code(self) -> u8 {
        match self {
            Self::Saves => 1,
            Self::Screenshots => 2,
            Self::Options => 3,
            Self::Config => 4,
            Self::ResourcePacks => 5,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Saves => "world saves",
            Self::Screenshots => "screenshots",
            Self::Options => "game options",
            Self::Config => "configuration",
            Self::ResourcePacks => "resource packs",
        }
    }
}

/// What happens to one candidate entry.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Decision {
    /// Written into the archive.
    Included,
    /// Deliberately left out because of a documented policy.
    Excluded,
    /// Left out because it cannot be exported safely. Never silent.
    Omitted,
}

impl Decision {
    fn code(self) -> u8 {
        match self {
            Self::Included => 1,
            Self::Excluded => 2,
            Self::Omitted => 3,
        }
    }
}

/// Why an entry was included, excluded or omitted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    /// Mods and shader packs travel with the portable profile.
    PortableContent,
    /// Personal data the player explicitly selected.
    PersonalDataIncluded(PersonalKind),
    /// Personal data stays local unless the player opts in.
    PersonalDataNotSelected(PersonalKind),
    /// The import receipt is regenerated rather than exported.
    ImportReceipt,
    /// Internal Carbon sidecars never leave the machine.
    InternalSidecar,
    /// Launcher runtime, shared game files and account metadata are not bundled.
    LauncherRuntime,
    /// Logs and crash reports can contain secrets and are never exported.
    Diagnostics,
    /// Unknown content is denied by default.
    UnknownContent,
    /// Links and special files are never followed.
    LinkedEntry,
    /// A path that Windows or the archive format cannot represent safely.
    UnsafeName,
    /// Two entries collide as files or directories on a case-insensitive target.
    CaseCollision,
    /// The entry could not be read while preparing the preview.
    UnreadableEntry,
    /// A single entry exceeds the archive byte budget.
    ExceedsBudget,
    /// A folder is nested deeper than the export can represent.
    TooDeep,
}

impl Reason {
    fn code(self) -> u8 {
        match self {
            Self::PortableContent => 1,
            Self::PersonalDataIncluded(_) => 2,
            Self::PersonalDataNotSelected(_) => 3,
            Self::ImportReceipt => 4,
            Self::InternalSidecar => 5,
            Self::LauncherRuntime => 6,
            Self::Diagnostics => 7,
            Self::UnknownContent => 8,
            Self::LinkedEntry => 9,
            Self::UnsafeName => 10,
            Self::CaseCollision => 11,
            Self::UnreadableEntry => 12,
            Self::ExceedsBudget => 13,
            Self::TooDeep => 14,
        }
    }

    fn kind_code(self) -> u8 {
        match self {
            Self::PersonalDataIncluded(kind) | Self::PersonalDataNotSelected(kind) => kind.code(),
            _ => 0,
        }
    }

    /// Stable text for the preview. Never contains a local path or file content.
    pub fn message(self) -> String {
        match self {
            Self::PortableContent => "Portable client content.".into(),
            Self::PersonalDataIncluded(kind) => {
                format!("Included because {} were selected.", kind.label())
            }
            Self::PersonalDataNotSelected(kind) => format!(
                "{} are personal data and stay local unless selected.",
                kind.label()
            ),
            Self::ImportReceipt => "Import receipt is regenerated, not exported.".into(),
            Self::InternalSidecar => "Internal Carbon sidecar is never exported.".into(),
            Self::LauncherRuntime => {
                "Launcher runtime, shared game files and account metadata are not bundled.".into()
            }
            Self::Diagnostics => {
                "Logs and diagnostics may contain secrets and are not exported.".into()
            }
            Self::UnknownContent => "Unknown instance content is omitted by default.".into(),
            Self::LinkedEntry => "Links and special files are never followed.".into(),
            Self::UnsafeName => {
                "The file name cannot be stored in an archive Carbon can import.".into()
            }
            Self::CaseCollision => {
                "The path collides with another entry on a case-insensitive system.".into()
            }
            Self::UnreadableEntry => {
                "The entry could not be read while preparing the preview.".into()
            }
            Self::ExceedsBudget => "The entry does not fit inside the 16 MiB export limit.".into(),
            Self::TooDeep => "The folder is nested deeper than a portable export supports.".into(),
        }
    }
}

/// One classified candidate, relative to the instance folder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExportEntry {
    /// Normalized relative path using `/` separators.
    pub path: String,
    pub decision: Decision,
    pub reason: Reason,
    /// Exact source size for included entries, zero otherwise.
    pub size: u64,
    /// SHA-256 of the exact bytes previewed, `None` unless included.
    pub sha256: Option<String>,
}

impl ExportEntry {
    /// Human-readable preview line. Contains only the relative path and a fixed reason.
    pub fn summary(&self) -> String {
        format!("{} — {}", self.path.escape_debug(), self.reason.message())
    }
}

/// The profile fields a portable archive may carry. No UUID or local path.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanProfile {
    pub name: String,
    pub minecraft: String,
    #[serde(default)]
    pub loader: Option<String>,
}

// Reject both Unix and Windows path spellings regardless of the export host.
fn path_like(value: &str) -> bool {
    value.contains(['/', '\\'])
        || matches!(value, "." | "..")
        || matches!(value.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic())
}

impl PlanProfile {
    fn validate(&self) -> Result<(), String> {
        if path_like(&self.name)
            || path_like(&self.minecraft)
            || carbon_profiles::normalized_name(&self.name)? != self.name
            || carbon_compat::GameVersion::parse(&self.minecraft).is_err()
            || self.loader.as_deref().is_some_and(|value| {
                !value.split_once(' ').is_some_and(|(key, version)| {
                    !path_like(version) && LoaderSpec::from_pack_dependency(key, version).is_ok()
                })
            })
        {
            return Err("Invalid portable profile metadata.".into());
        }
        Ok(())
    }
}

/// One archive member described by the manifest.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ManifestFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    format: String,
    profile: PlanProfile,
    personal_data: PersonalData,
    files: Vec<ManifestFile>,
    excluded: usize,
    omitted: usize,
}

/// Deterministic snapshot of what would leave the machine.
#[derive(Clone, Debug)]
pub struct ExportPlan {
    /// Portable projection of the profile.
    pub profile: PlanProfile,
    /// Opt-in state the plan was generated with.
    pub personal_data: PersonalData,
    /// Every candidate, ordered by normalized relative path.
    pub entries: Vec<ExportEntry>,
    /// Exact manifest bytes the writer will store first.
    pub manifest: Vec<u8>,
    /// Sum of the included source sizes.
    pub included_bytes: u64,
    /// Binds the preview to the write. Any plan edit is refused.
    pub digest: String,
    /// Limit breaches that block publication. Empty when the plan is writable.
    pub problems: Vec<String>,
    /// OS identity of the instance root the preview opened. The writer refuses
    /// a root with a different identity, so a pathname moved or reused between
    /// the preview and the write cannot substitute another directory.
    root: RootIdentity,
}

impl ExportPlan {
    /// Entries selected for the archive, in write order.
    pub fn included(&self) -> impl Iterator<Item = &ExportEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.decision == Decision::Included)
    }

    /// Entries deliberately excluded by policy.
    pub fn excluded(&self) -> impl Iterator<Item = &ExportEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.decision == Decision::Excluded)
    }

    /// Entries refused for safety or readability.
    pub fn omitted(&self) -> impl Iterator<Item = &ExportEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.decision == Decision::Omitted)
    }
}

/// Result of a successful publication.
#[derive(Debug, Eq, PartialEq)]
pub struct ExportOutcome {
    /// Number of archive members including the manifest.
    pub entries: usize,
    /// Logical bytes written, before compression.
    pub bytes: u64,
    /// Plan digest that was written.
    pub digest: String,
}

/// Manifest projection returned when reading an archive back.
#[derive(Debug, Eq, PartialEq)]
pub struct ExportReview {
    pub name: String,
    pub minecraft: String,
    pub loader: Option<String>,
    pub personal_data: PersonalData,
    pub files: Vec<String>,
    pub excluded: usize,
    pub omitted: usize,
}

/// One directory entry, classified from metadata taken without following it.
#[derive(Clone, Copy, Debug)]
enum Child {
    /// A symbolic link, junction, reparse point or other special entry. It is
    /// reported and never enumerated into, opened or read.
    Link,
    Dir,
    File {
        len: u64,
    },
    /// The name was listed a moment ago and its own metadata now reports that
    /// it is gone. Only the Unix walk classifies a name with a second lookup,
    /// so only Unix can observe this between the listing and the lookup.
    #[cfg(unix)]
    Vanished,
}

/// Stable OS identity of an opened object.
///
/// A pathname is never part of the comparison: the volume (device) and the file
/// index (inode) together identify the object itself, so a name that was moved,
/// recreated or reused no longer matches. The writer uses this to prove the root
/// it opened is the root the preview opened, and staging cleanup uses it to
/// prove the name still refers to the file this call created.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RootIdentity {
    /// Volume serial (Windows) or device number (Unix).
    volume: u64,
    /// File index (Windows) or inode number (Unix).
    index: u64,
}

/// Identity of an open file or directory handle.
#[cfg(unix)]
fn handle_identity(file: &File) -> Result<RootIdentity, Reason> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata().map_err(|_| Reason::UnreadableEntry)?;
    Ok(RootIdentity {
        volume: meta.dev(),
        index: meta.ino(),
    })
}

/// Identity of an open file or directory handle.
#[cfg(windows)]
fn handle_identity(file: &File) -> Result<RootIdentity, Reason> {
    use std::os::windows::io::AsRawHandle;
    windows::identity(file.as_raw_handle())
}

#[cfg(not(any(unix, windows)))]
fn handle_identity(_: &File) -> Result<RootIdentity, Reason> {
    Err(Reason::UnreadableEntry)
}

/// Re-open without following a substituted link before publication or cleanup.
fn path_identity(path: &Path) -> Result<RootIdentity, Reason> {
    let file = crate::overrides::open_regular(path).map_err(|_| Reason::UnreadableEntry)?;
    handle_identity(&file)
}

/// A directory opened as a handle, and the only way a source is resolved.
///
/// The preview and the writer both reach an instance through this type: the
/// instance root is opened once, a directory is enumerated from its own handle,
/// and a child is opened relative to the handle of the directory that listed it.
/// A component swapped for a link between a listing and a read therefore cannot
/// redirect an enumeration, a metadata lookup or a content read outside the
/// instance. Unix opens children with `openat`, classifies them with `fstatat`
/// and lists them through `fdopendir`. Windows has no relative open, so a child
/// is opened by pathname and the opened object must then prove it is a direct
/// child of the handle that listed it, not merely somewhere inside the instance,
/// before it is used.
struct SourceDir {
    #[cfg(any(unix, windows))]
    dir: File,
    /// Canonical path of this directory, taken from its own handle, as raw
    /// UTF-16 units. Windows has no relative open, so the child is opened by
    /// joining this name; the open is then verified against it.
    #[cfg(windows)]
    at: Vec<u16>,
    /// Canonical path of the instance root, as raw UTF-16 units: the containment
    /// boundary every non-Unix open is checked against.
    #[cfg(windows)]
    boundary: Vec<u16>,
}

#[cfg(unix)]
mod unix;

#[cfg(windows)]
mod windows;

/// Without a verified handle walk there is no containment to rely on, so
/// instance reads are refused rather than resolved by pathname after a check.
#[cfg(not(any(unix, windows)))]
impl SourceDir {
    fn open_root(_: &Path) -> Result<Self, Reason> {
        Err(Reason::UnreadableEntry)
    }

    fn read_entries(&self, _: usize) -> Result<(Vec<(OsString, Child)>, bool), Reason> {
        Err(Reason::UnreadableEntry)
    }

    fn open_child(&self, _: &OsStr) -> Result<Self, Reason> {
        Err(Reason::UnreadableEntry)
    }

    fn open_file(&self, _: &OsStr) -> Result<(File, Metadata), Reason> {
        Err(Reason::UnreadableEntry)
    }
}

#[cfg(any(unix, windows))]
impl SourceDir {
    /// OS identity of the directory this handle refers to.
    fn identity(&self) -> Result<RootIdentity, Reason> {
        handle_identity(&self.dir)
    }
}

#[cfg(not(any(unix, windows)))]
impl SourceDir {
    fn identity(&self) -> Result<RootIdentity, Reason> {
        Err(Reason::UnreadableEntry)
    }
}

struct Scan {
    personal: PersonalData,
    entries: Vec<ExportEntry>,
    scanned: usize,
    overflow: bool,
}

impl Scan {
    fn walk(&mut self, dir: &SourceDir, rel: &str, depth: usize) -> Result<(), String> {
        let allowance = MAX_SCANNED.saturating_sub(self.scanned);
        let (mut children, exceeded) = dir
            .read_entries(allowance)
            .map_err(|_| "Could not inspect the instance folder.")?;
        if exceeded {
            // The remaining allowance cannot hold this directory, so stop the
            // whole walk without classifying any of its names. The reported
            // subset then never depends on filesystem enumeration order.
            self.overflow = true;
            return Ok(());
        }
        // Reserve the entire listing before descending. Otherwise pending
        // siblings would each spend an allowance already used by a subtree.
        self.scanned += children.len();
        children.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, child) in children {
            if self.overflow {
                return Ok(());
            }
            let Some(display) = name.to_str() else {
                let path = child_path(rel, &name.to_string_lossy());
                self.entries.push(omitted(path, Reason::UnsafeName));
                continue;
            };
            let path = child_path(rel, display);
            match child {
                Child::Link => self.entries.push(omitted(path, Reason::LinkedEntry)),
                #[cfg(unix)]
                Child::Vanished => {
                    if let Some(entry) = vanished_entry(path, self.personal) {
                        self.entries.push(entry);
                    }
                }
                Child::Dir => {
                    if depth >= MAX_DEPTH {
                        self.entries.push(omitted(path, Reason::TooDeep));
                        continue;
                    }
                    // Descend through the handle of the directory that listed
                    // this name, so the child cannot be redirected by a swap.
                    let next = dir.open_child(&name).map_err(|reason| match reason {
                        Reason::LinkedEntry => {
                            "The instance folder changed during the preview. Preview again."
                                .to_string()
                        }
                        _ => "Could not inspect the instance folder.".to_string(),
                    })?;
                    self.walk(&next, &path, depth + 1)?;
                }
                Child::File { len } => {
                    let (decision, reason) = classify(&path, self.personal);
                    let mut entry = ExportEntry {
                        path,
                        decision,
                        reason,
                        size: 0,
                        sha256: None,
                    };
                    if decision == Decision::Included {
                        if valid_path(&entry.path) {
                            entry.size = len;
                        } else {
                            entry.decision = Decision::Omitted;
                            entry.reason = Reason::UnsafeName;
                        }
                    }
                    self.entries.push(entry);
                }
            }
        }
        Ok(())
    }
}

fn child_path(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    }
}

fn omitted(path: String, reason: Reason) -> ExportEntry {
    ExportEntry {
        path,
        decision: Decision::Omitted,
        reason,
        size: 0,
        sha256: None,
    }
}

/// How a name that vanished between the listing and its metadata lookup is
/// reported.
///
/// A rotated log can disappear without changing what the export would contain,
/// so a path the policy already excludes is skipped. Anything else — included
/// content and unknown content alike — could have been exported, so its
/// disappearance is reported as an omission instead of silently shrinking the
/// preview.
#[cfg(unix)]
fn vanished_entry(path: String, personal: PersonalData) -> Option<ExportEntry> {
    (classify(&path, personal).0 != Decision::Excluded)
        .then(|| omitted(path, Reason::UnreadableEntry))
}

fn project(profile: &Profile) -> PlanProfile {
    PlanProfile {
        name: profile.name.clone(),
        minecraft: profile.version.id().to_owned(),
        loader: profile
            .imported_pack
            .as_ref()
            .and_then(|pack| pack.loader.as_ref())
            .map(ToString::to_string),
    }
}

fn personal_decision(enabled: bool, kind: PersonalKind) -> (Decision, Reason) {
    if enabled {
        (Decision::Included, Reason::PersonalDataIncluded(kind))
    } else {
        (Decision::Excluded, Reason::PersonalDataNotSelected(kind))
    }
}

/// Deny-by-default classification of one game-owned path.
fn classify(path: &str, personal: PersonalData) -> (Decision, Reason) {
    // Carbon stages files inside content directories too, including mods/.
    if path.split('/').any(|part| part.starts_with(".carbon-")) {
        return (Decision::Excluded, Reason::InternalSidecar);
    }
    let Some(rest) = path.strip_prefix("game/") else {
        return match path {
            "pack.sha256" | crate::INDEX | crate::overrides::OVERRIDES_RECEIPT => {
                (Decision::Excluded, Reason::ImportReceipt)
            }
            _ => (Decision::Omitted, Reason::UnknownContent),
        };
    };
    let (top, nested) = rest
        .split_once('/')
        .map_or((rest, false), |(top, _)| (top, true));
    match top {
        "mods" | "shaderpacks" if nested => (Decision::Included, Reason::PortableContent),
        "saves" if nested => personal_decision(personal.saves, PersonalKind::Saves),
        "screenshots" if nested => {
            personal_decision(personal.screenshots, PersonalKind::Screenshots)
        }
        "options.txt" | "optionsof.txt" | "optionsshaders.txt" if !nested => {
            personal_decision(personal.options, PersonalKind::Options)
        }
        "config" | "defaultconfigs" if nested => {
            personal_decision(personal.config, PersonalKind::Config)
        }
        "resourcepacks" if nested => {
            personal_decision(personal.resource_packs, PersonalKind::ResourcePacks)
        }
        "logs" | "crash-reports" | "debug" => (Decision::Excluded, Reason::Diagnostics),
        "assets" | "libraries" | "versions" | "bin" | "natives" | "usercache" | "realmsclient"
        | "game-files-v1" | "backup" | "backups" | "downloads" => {
            (Decision::Excluded, Reason::LauncherRuntime)
        }
        "launcher_profiles.json"
        | "launcher_accounts.json"
        | "launcher_msa_credentials.bin"
        | "launcher_settings.json"
        | "servers.dat"
        | "servers.dat_old"
        | "usercache.json"
        | "version.json"
        | "known_packs.json"
        | "realms_persistence.json" => (Decision::Excluded, Reason::LauncherRuntime),
        _ => (Decision::Omitted, Reason::UnknownContent),
    }
}

fn ordinary(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & windows::FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}

fn open_ordinary(path: &Path) -> Result<(File, Metadata), Reason> {
    let file = crate::overrides::open_regular(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::InvalidInput {
            Reason::LinkedEntry
        } else {
            Reason::UnreadableEntry
        }
    })?;
    let meta = file.metadata().map_err(|_| Reason::UnreadableEntry)?;
    Ok((file, meta))
}

/// Open a planned source file through the instance's directory handles.
///
/// The instance can change between the preview and the write, so a directory
/// that was ordinary while scanning could become a link. Every component is
/// therefore opened relative to the handle of the root the caller already
/// opened — never by repeating the instance pathname — with links refused, so a
/// content read cannot escape the instance, or reach a different directory that
/// now answers to the instance pathname, under that race.
fn open_source(root: &SourceDir, rel: &str) -> Result<(File, Metadata), Reason> {
    let parts: Vec<&str> = rel.split('/').collect();
    if parts.is_empty()
        || parts
            .iter()
            .any(|part| part.is_empty() || *part == "." || *part == "..")
    {
        return Err(Reason::UnreadableEntry);
    }
    let (leaf, ancestors) = parts.split_last().ok_or(Reason::UnreadableEntry)?;
    let mut dir: Option<SourceDir> = None;
    for part in ancestors {
        let parent = dir.as_ref().unwrap_or(root);
        dir = Some(parent.open_child(OsStr::new(part))?);
    }
    match dir {
        Some(dir) => dir.open_file(OsStr::new(leaf)),
        None => root.open_file(OsStr::new(leaf)),
    }
}

fn sync_directory(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    return File::open(path)?.sync_all();
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

/// Case-folded view of the archive paths, mirroring the importer's rule: a
/// duplicate leaf, two spellings of one directory, or a file that is also a
/// directory prefix cannot be restored on a case-insensitive target.
#[derive(Default)]
struct PathTree {
    /// Lowercase prefix -> (first spelling, is leaf).
    keys: BTreeMap<String, (String, bool)>,
    /// Lowercase prefixes that collide in any of those ways.
    conflicts: BTreeSet<String>,
}

impl PathTree {
    fn insert(&mut self, path: &str) {
        let parts: Vec<&str> = path.split('/').collect();
        let mut prefix = String::new();
        for (position, part) in parts.iter().enumerate() {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            let leaf = position + 1 == parts.len();
            let key = prefix.to_lowercase();
            match self.keys.get(&key).cloned() {
                None => {
                    self.keys.insert(key, (prefix.clone(), leaf));
                }
                Some((spelling, existing_leaf)) => {
                    if spelling != prefix || existing_leaf != leaf || existing_leaf && leaf {
                        self.conflicts.insert(key);
                    }
                }
            }
        }
    }
}

fn resolve_collisions(entries: &mut [ExportEntry]) {
    let mut tree = PathTree::default();
    for entry in entries.iter().filter(|e| e.decision == Decision::Included) {
        tree.insert(&entry.path);
    }
    if tree.conflicts.is_empty() {
        return;
    }
    for entry in entries.iter_mut() {
        if entry.decision != Decision::Included {
            continue;
        }
        let mut prefix = String::new();
        let mut collides = false;
        for part in entry.path.split('/') {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            if tree.conflicts.contains(&prefix.to_lowercase()) {
                collides = true;
                break;
            }
        }
        if collides {
            entry.decision = Decision::Omitted;
            entry.reason = Reason::CaseCollision;
            entry.size = 0;
            entry.sha256 = None;
        }
    }
}

fn hash_source(
    root: &SourceDir,
    entry: &mut ExportEntry,
    remaining: &mut u64,
) -> Result<(), Reason> {
    let (file, meta) = open_source(root, &entry.path)?;
    if meta.len() != entry.size {
        return Err(Reason::UnreadableEntry);
    }
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    let mut file = file.take(entry.size + 1);
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|_| Reason::UnreadableEntry)?;
        if read == 0 {
            break;
        }
        // Charge every byte actually read, including a read that later fails,
        // so repeated short reads cannot exceed the preview budget.
        *remaining = remaining.saturating_sub(read as u64);
        total = total.saturating_add(read as u64);
        if total > entry.size {
            return Err(Reason::UnreadableEntry);
        }
        hasher.update(&buffer[..read]);
    }
    if total != entry.size {
        return Err(Reason::UnreadableEntry);
    }
    entry.sha256 = Some(hex::encode(hasher.finalize()));
    Ok(())
}

fn compute_digest(
    profile: &PlanProfile,
    personal: PersonalData,
    root: RootIdentity,
    entries: &[ExportEntry],
    manifest: &[u8],
    problems: &[String],
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(EXPORT_FORMAT.as_bytes());
    hasher.update([0]);
    // Bind the exact instance object the preview read, so a plan cannot be
    // paired with a different directory that answers to the same pathname.
    hasher.update(root.volume.to_le_bytes());
    hasher.update(root.index.to_le_bytes());
    hasher.update([0]);
    hasher.update(profile.name.as_bytes());
    hasher.update([0]);
    hasher.update(profile.minecraft.as_bytes());
    hasher.update([0]);
    hasher.update(profile.loader.as_deref().unwrap_or_default().as_bytes());
    hasher.update([0]);
    hasher.update([
        personal.saves as u8,
        personal.screenshots as u8,
        personal.options as u8,
        personal.config as u8,
        personal.resource_packs as u8,
    ]);
    for entry in entries {
        hasher.update(entry.path.as_bytes());
        hasher.update([0, entry.decision.code()]);
        hasher.update([entry.reason.code(), entry.reason.kind_code()]);
        hasher.update(entry.size.to_le_bytes());
        hasher.update(entry.sha256.as_deref().unwrap_or_default().as_bytes());
        hasher.update([0]);
    }
    hasher.update(manifest);
    // Bind the blocking state too, so clearing a reported problem cannot turn a
    // partial preview into a writable plan.
    for problem in problems {
        hasher.update(problem.as_bytes());
        hasher.update([0]);
    }
    hex::encode(hasher.finalize())
}

/// Classify an instance into a deterministic export plan.
///
/// Reads file metadata and content hashes only; it never writes, follows a link
/// or starts a network request. Re-run after any change to the instance or the
/// profile so both preview and write see the same snapshot.
pub fn plan_export(
    instance: &Path,
    profile: &Profile,
    personal: PersonalData,
) -> Result<ExportPlan, String> {
    let profile = project(profile);
    profile.validate()?;
    match fs::symlink_metadata(instance) {
        Ok(meta) if ordinary(&meta) && meta.is_dir() => {}
        Ok(_) => return Err("The selected instance is not an ordinary folder.".into()),
        Err(_) => return Err("The selected instance folder is unavailable.".into()),
    }
    // The authoritative root: every source read below is resolved against this
    // handle, so the check above is only an early, friendlier refusal.
    let root = SourceDir::open_root(instance).map_err(|reason| match reason {
        Reason::LinkedEntry => "The selected instance is not an ordinary folder.",
        _ => "The selected instance folder is unavailable.",
    })?;
    // The identity of the object this handle names, not of the pathname: the
    // writer compares it before it reads a single planned file.
    let identity = root
        .identity()
        .map_err(|_| "The selected instance folder is unavailable.")?;
    let mut scan = Scan {
        personal,
        entries: Vec::new(),
        scanned: 0,
        overflow: false,
    };
    scan.walk(&root, "", 0)?;
    let mut entries = scan.entries;
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    resolve_collisions(&mut entries);
    // Keep distinct omissions that share a display path: two undecodable names
    // can render identically, and dropping one would undercount them.
    entries.dedup_by(|a, b| {
        a.path == b.path && (a.decision != Decision::Omitted || b.decision != Decision::Omitted)
    });

    let mut problems = Vec::new();
    if scan.overflow {
        problems.push("The instance contains more entries than the export limit allows.".into());
    }
    // Reading is bounded by the archive budget, so a large instance cannot make
    // the preview read unbounded data. Files beyond the budget are omitted with
    // an explicit reason and block publication.
    let mut remaining = MAX_ARCHIVE;
    let mut over_budget = false;
    for entry in entries
        .iter_mut()
        .filter(|entry| entry.decision == Decision::Included)
    {
        if entry.size > remaining {
            entry.decision = Decision::Omitted;
            entry.reason = Reason::ExceedsBudget;
            entry.size = 0;
            if !over_budget {
                over_budget = true;
                problems.push("The selected files exceed the 16 MiB export limit.".into());
            }
            continue;
        }
        if let Err(reason) = hash_source(&root, entry, &mut remaining) {
            entry.decision = Decision::Omitted;
            entry.reason = reason;
            entry.size = 0;
            entry.sha256 = None;
            continue;
        }
    }

    let included_bytes = entries
        .iter()
        .filter(|entry| entry.decision == Decision::Included)
        .fold(0u64, |total, entry| total.saturating_add(entry.size));
    let files: Vec<ManifestFile> = entries
        .iter()
        .filter(|entry| entry.decision == Decision::Included)
        .map(|entry| ManifestFile {
            path: entry.path.clone(),
            size: entry.size,
            sha256: entry.sha256.clone().unwrap_or_default(),
        })
        .collect();
    let manifest = Manifest {
        format: EXPORT_FORMAT.to_owned(),
        profile: profile.clone(),
        personal_data: personal,
        files,
        excluded: entries
            .iter()
            .filter(|entry| entry.decision == Decision::Excluded)
            .count(),
        omitted: entries
            .iter()
            .filter(|entry| entry.decision == Decision::Omitted)
            .count(),
    };
    let manifest =
        serde_json::to_vec(&manifest).map_err(|_| "Could not encode the export manifest.")?;
    let included_entries = entries
        .iter()
        .filter(|entry| entry.decision == Decision::Included)
        .count();
    if included_entries
        .checked_add(1)
        .is_some_and(|count| count > MAX_ENTRIES)
    {
        problems.push(format!(
            "The export contains more than {MAX_ENTRIES} entries."
        ));
    }
    if manifest.len() as u64 > MAX_INDEX {
        problems.push("The export manifest exceeds the 256 KiB limit.".into());
    }
    if included_bytes.saturating_add(manifest.len() as u64) > MAX_ARCHIVE {
        problems.push("The selected files exceed the 16 MiB export limit.".into());
    }
    let digest = compute_digest(&profile, personal, identity, &entries, &manifest, &problems);
    Ok(ExportPlan {
        profile,
        personal_data: personal,
        entries,
        manifest,
        included_bytes,
        digest,
        problems,
        root: identity,
    })
}

/// Resolve intermediate links and check directory identities rather than
/// string prefixes (case aliases and alternate volume spellings can differ).
/// A personal ZIP saved under e.g. game/shaderpacks would become default
/// content on the next export, even with all opt-ins turned off.
fn output_directory(parent: &Path, instance: RootIdentity) -> Result<PathBuf, String> {
    let unavailable = "The export folder is unavailable.";
    let resolved = fs::canonicalize(parent).map_err(|_| unavailable)?;
    for ancestor in resolved.ancestors() {
        let identity = SourceDir::open_root(ancestor)
            .and_then(|dir| dir.identity())
            .map_err(|_| unavailable)?;
        if identity == instance {
            return Err("Choose an export folder outside the instance.".into());
        }
    }
    Ok(resolved)
}

/// Publish the plan as a bounded ZIP archive.
///
/// Refuses a profile or plan that changed since the preview, a stale source
/// file, an unsafe or duplicate member, a limit breach, and an existing
/// destination unless `replace` is set. The archive is written to a
/// same-directory temporary file, synced and published atomically. The caller
/// must choose a trusted output directory; publication and cleanup use pathnames.
pub fn write_export(
    plan: &ExportPlan,
    profile: &Profile,
    instance: &Path,
    destination: &Path,
    replace: bool,
) -> Result<ExportOutcome, String> {
    if project(profile) != plan.profile {
        return Err("The profile changed after the preview. Preview again.".into());
    }
    let expected = compute_digest(
        &plan.profile,
        plan.personal_data,
        plan.root,
        &plan.entries,
        &plan.manifest,
        &plan.problems,
    );
    if expected != plan.digest {
        return Err("The export preview no longer matches this plan. Preview again.".into());
    }
    if !plan.problems.is_empty() {
        return Err(plan.problems.join(" "));
    }
    if !destination.is_absolute() {
        return Err("Choose an absolute destination file for the export.".into());
    }
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or("Choose a folder for the export.")?;
    let name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty() && !name.contains(['/', '\\']))
        .ok_or("Choose a valid file name for the export.")?;
    match fs::symlink_metadata(parent) {
        Ok(meta) if ordinary(&meta) && meta.is_dir() => {}
        _ => return Err("The export folder is unavailable.".into()),
    }
    let parent = output_directory(parent, plan.root)?;
    let destination = parent.join(name);
    match fs::symlink_metadata(&destination) {
        Ok(meta) => {
            if !ordinary(&meta) || !meta.is_file() {
                return Err("Choose a regular file path for the export.".into());
            }
            if !replace {
                return Err(
                    "A file already exists at the chosen export path. Confirm replacement.".into(),
                );
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err("Could not inspect the chosen export path.".into()),
    };

    let mut tree = BTreeMap::new();
    let mut included = 0usize;
    let mut total = 0u64;
    for entry in plan.included() {
        if !valid_path(&entry.path)
            || classify(&entry.path, plan.personal_data).0 != Decision::Included
            || entry.sha256.as_deref().is_none_or(str::is_empty)
        {
            return Err(
                "The export plan contains an unsafe or incomplete entry. Preview again.".into(),
            );
        }
        register_path(&mut tree, &entry.path)?;
        included += 1;
        total = total
            .checked_add(entry.size)
            .ok_or("The export is too large for this format.")?;
    }
    if included
        .checked_add(1)
        .is_none_or(|count| count > MAX_ENTRIES)
    {
        return Err(format!(
            "The export contains more than {MAX_ENTRIES} entries."
        ));
    }
    if total != plan.included_bytes {
        return Err("The export size changed after the preview. Preview again.".into());
    }
    if plan.manifest.len() as u64 > MAX_INDEX {
        return Err("The export manifest exceeds the 256 KiB limit.".into());
    }
    let logical = total.saturating_add(plan.manifest.len() as u64);
    if logical > MAX_ARCHIVE {
        return Err("The export exceeds the 16 MiB archive limit.".into());
    }

    // Reserve a sibling temp file this call exclusively owns. A deterministic
    // name could belong to another writer, so nothing pre-existing is removed,
    // reused or truncated here.
    //
    // The root the archive is written from is opened once and retained, so every
    // source is resolved relative to this handle rather than to a pathname that
    // another directory could answer to by now.
    let root = SourceDir::open_root(instance).map_err(|reason| match reason {
        Reason::LinkedEntry => "The selected instance is not an ordinary folder.",
        _ => "The selected instance folder is unavailable.",
    })?;
    // The preview and the write must read the same object, not merely the same
    // pathname. The plan carries the identity of the root the preview opened;
    // a pathname that now names a different directory is refused before any
    // planned file is read or any output is created.
    let opened = root
        .identity()
        .map_err(|_| "The selected instance folder is unavailable.".to_string())?;
    if opened != plan.root {
        return Err("The instance folder changed after the preview. Preview again.".into());
    }
    let (staging, file) = reserve_temp(&parent, &destination)?;
    if let Err(error) = write_archive(plan, &root, file) {
        staging.remove();
        return Err(error);
    }
    let published = staging.publish(&destination, replace);
    // Test-only seam: let a deterministic peer recreate the staging pathname
    // after publication, before this call decides whether to clean it up.
    #[cfg(test)]
    STAGING_PEER_HOOK.with(|hook| {
        if let Some(hook) = hook.borrow().as_ref() {
            hook(&staging.path);
        }
    });
    // A replacement rename moves the reserved entry onto the destination, so
    // the staging pathname is free again and may already name a file another
    // writer created. Otherwise remove the staging entry only while the name
    // still resolves to the exact file this call reserved.
    if !matches!(&published, Ok(StagingOwnership::Released)) {
        staging.remove();
    }
    published?;
    sync_directory(&parent)
        .map_err(|_| "The export was written but its folder could not be confirmed.".to_string())?;
    Ok(ExportOutcome {
        entries: included + 1,
        bytes: logical,
        digest: plan.digest.clone(),
    })
}

/// A staging entry this call reserved, with the identity of the file it created.
///
/// Cleanup is path-based because no portable handle-relative unlink exists, so
/// the identity is what separates the entry this call owns from a file a peer
/// substituted at the same name.
struct Staging {
    path: PathBuf,
    identity: RootIdentity,
}

impl Staging {
    fn publish(&self, destination: &Path, replace: bool) -> Result<StagingOwnership, String> {
        if path_identity(&self.path) != Ok(self.identity) {
            return Err("The temporary export file changed before publication.".into());
        }
        publish_export(&self.path, destination, replace)
    }

    /// Remove the staging entry only while the name still resolves to the file
    /// this call created.
    ///
    /// The pathname is opened without following a link and its identity is
    /// compared with the reservation, so a peer that recreated or replaced the
    /// name cannot make this cleanup delete its file. When identity cannot be
    /// established, nothing is unlinked and the entry is left behind.
    fn remove(&self) {
        if path_identity(&self.path) != Ok(self.identity) {
            return;
        }
        let _ = fs::remove_file(&self.path);
    }
}

/// Reserve a uniquely named sibling file this call exclusively owns.
///
/// The staging name is deliberately short and independent of the destination
/// basename. Embedding a legal but long destination component could push this
/// sibling name past the filesystem's per-component limit, making a valid
/// destination unexportable. A deterministic name could belong to another
/// writer, so nothing pre-existing is removed, reused or truncated here. A
/// candidate that names the chosen destination is skipped so staging never
/// writes at the final pathname.
///
/// Identity acquisition happens here rather than in the caller so the
/// reservation owns its entry from the moment `create_new` succeeds: a lookup
/// failure discards the created file instead of leaking it.
fn reserve_temp(parent: &Path, destination: &Path) -> Result<(Staging, File), String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    reserve_temp_with(parent, destination, std::process::id(), || {
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    })
}

fn reserve_temp_with(
    parent: &Path,
    destination: &Path,
    process: u32,
    mut next_sequence: impl FnMut() -> u64,
) -> Result<(Staging, File), String> {
    for _ in 0..16 {
        let name = staging_name(process, next_sequence());
        if destination
            .file_name()
            .is_some_and(|chosen| chosen.to_string_lossy().eq_ignore_ascii_case(&name))
        {
            continue;
        }
        let temp = parent.join(&name);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        match options.open(&temp) {
            Ok(file) => {
                // `create_new` created this entry and this call has not renamed
                // or unlinked it, so a reservation that cannot be identified is
                // still this call's to discard rather than leak.
                let Some(identity) = handle_identity(&file).ok() else {
                    discard_reserved(&temp, &file);
                    return Err("Could not start the export file.".into());
                };
                return Ok((
                    Staging {
                        path: temp,
                        identity,
                    },
                    file,
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err("Could not start the export file.".into()),
        }
    }
    Err("Could not reserve a temporary export file.".into())
}

/// Discard a reservation whose identity could not be established.
///
/// The entry belongs to this call because `create_new` created the name and
/// nothing has released it since, so it is removed instead of leaking and
/// making a retry accumulate empty staging files. The unlink stays verified:
/// the name is removed only while it resolves to the exact file this call
/// created, so a pathname a peer substituted is left in place. When that cannot
/// be proven, nothing is unlinked.
fn discard_reserved(path: &Path, file: &File) {
    let (Ok(opened), Ok(named)) = (handle_identity(file), path_identity(path)) else {
        return;
    };
    if opened == named {
        let _ = fs::remove_file(path);
    }
}

fn staging_name(process: u32, sequence: u64) -> String {
    format!(".carbon-export-{process:x}-{sequence:x}.carbon-export-tmp")
}

/// Who owns the reserved staging entry after a publication attempt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StagingOwnership {
    /// Publication left the entry at its staging pathname. This call still owns
    /// that entry and must remove it, whether publication succeeded through a
    /// hard link or failed.
    Owned,
    /// A replacement rename moved the entry onto the destination. The staging
    /// pathname was released and may already name a file this call never
    /// created, so it must not be unlinked.
    Released,
}

/// Publish the finished temporary archive.
///
/// With `replace`, one rename swaps in the new archive and leaves the previous
/// one untouched if it fails. Without `replace`, a hard link refuses an existing
/// destination atomically, so a file created after the earlier check is never
/// overwritten. If the link cannot be created (for example on a filesystem
/// without hard links), publication fails closed rather than falling back to a
/// check-then-rename that could replace a concurrently created file.
///
/// The returned [`StagingOwnership`] tells the caller whether the staging entry
/// is still its own to remove or was consumed by the rename.
fn publish_export(
    temp: &Path,
    destination: &Path,
    replace: bool,
) -> Result<StagingOwnership, String> {
    publish_export_with(temp, destination, replace, create_hard_link)
}

fn create_hard_link(temp: &Path, destination: &Path) -> std::io::Result<()> {
    fs::hard_link(temp, destination)
}

fn publish_export_with(
    temp: &Path,
    destination: &Path,
    replace: bool,
    link: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<StagingOwnership, String> {
    if replace {
        return replace_archive(temp, destination)
            .map(|()| StagingOwnership::Released)
            .map_err(|_| "Could not publish the export file.".to_string());
    }
    match link(temp, destination) {
        Ok(()) => Ok(StagingOwnership::Owned),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            Err("A file appeared at the chosen export path. Confirm replacement.".into())
        }
        Err(_) => Err("Could not publish the export safely. Nothing was overwritten.".into()),
    }
}

/// Replace the destination in one step.
///
/// Windows can transiently refuse to replace a file a scanner or indexer is
/// reading, so the swap is retried briefly; a final failure leaves the previous
/// archive untouched.
fn replace_archive(temp: &Path, destination: &Path) -> std::io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::rename(temp, destination) {
            Ok(()) => return Ok(()),
            Err(error) if attempt < 5 && transient_replace_error(&error) => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(error) => return Err(error),
        }
    }
}

fn transient_replace_error(error: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        use std::io::ErrorKind;
        // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION.
        error.kind() == ErrorKind::PermissionDenied || matches!(error.raw_os_error(), Some(32 | 33))
    }
    #[cfg(not(windows))]
    {
        let _ = error;
        false
    }
}

fn write_archive(plan: &ExportPlan, root: &SourceDir, file: File) -> Result<(), String> {
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(DateTime::default())
        .system(System::Unix)
        .unix_permissions(0o600);
    let failed = || "Could not write the export file.".to_string();
    zip.start_file(EXPORT_MANIFEST, options)
        .map_err(|_| failed())?;
    zip.write_all(&plan.manifest).map_err(|_| failed())?;
    for entry in plan.included() {
        let (mut source, meta) = open_source(root, &entry.path).map_err(|reason| {
            format!(
                "An exported file became unavailable ({}). Preview again.",
                reason.message()
            )
        })?;
        if meta.len() != entry.size {
            return Err("An exported file changed after the preview. Preview again.".into());
        }
        zip.start_file(&entry.path, options).map_err(|_| failed())?;
        let mut hasher = Sha256::new();
        let mut buffer = [0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let read = source.read(&mut buffer).map_err(|_| failed())?;
            if read == 0 {
                break;
            }
            total = total.saturating_add(read as u64);
            if total > entry.size {
                return Err("An exported file changed after the preview. Preview again.".into());
            }
            hasher.update(&buffer[..read]);
            zip.write_all(&buffer[..read]).map_err(|_| failed())?;
        }
        if total != entry.size
            || entry.sha256.as_deref() != Some(hex::encode(hasher.finalize()).as_str())
        {
            return Err("An exported file changed after the preview. Preview again.".into());
        }
    }
    let file = zip.finish().map_err(|_| failed())?;
    file.sync_all().map_err(|_| failed())?;
    // Measure the handle that just wrote and synced the archive, not the
    // staging pathname: another writer with directory access could swap that
    // entry once a path lookup is used.
    let written = file.metadata().map_err(|_| failed())?;
    if written.len() > MAX_ARCHIVE {
        return Err("The export exceeds the 16 MiB archive limit.".into());
    }
    Ok(())
}

/// Read and validate an archive produced by [`write_export`].
/// Integrity checks do not establish publisher identity or trust in embedded content.
pub fn review_export(bytes: &[u8]) -> Result<ExportReview, String> {
    let mut zip = open_archive(bytes)?;
    // Carbon reads names from the central directory, so a local header that
    // spells the same member differently would make the review attest a path
    // that another consumer of the archive does not see.
    zip.validate_header_consistency()
        .map_err(|_| "Export contains inconsistent ZIP headers.".to_string())?;
    let mut tree = BTreeMap::new();
    for index in 0..zip.len() {
        let entry = zip
            .by_index_raw(index)
            .map_err(|_| "Could not inspect an export entry.")?;
        let name = archive_entry_name(&entry)?;
        if !entry.is_file()
            || entry
                .unix_mode()
                .is_some_and(|mode| mode & 0o170000 == 0o040000)
        {
            return Err("Export contains a non-file entry.".into());
        }
        register_path(&mut tree, &name)
            .map_err(|_| "Export contains conflicting archive paths.")?;
    }
    let entry = zip
        .by_name(EXPORT_MANIFEST)
        .map_err(|_| "Missing or unreadable export manifest.")?;
    if entry.size() > MAX_INDEX {
        return Err("Export manifest exceeds the 256 KiB limit.".into());
    }
    let mut data = Vec::new();
    entry
        .take(MAX_INDEX + 1)
        .read_to_end(&mut data)
        .map_err(|_| "Could not read the complete export manifest.")?;
    if data.len() as u64 > MAX_INDEX {
        return Err("Export manifest exceeds the 256 KiB limit.".into());
    }
    let manifest: Manifest =
        serde_json::from_slice(&data).map_err(|_| "Invalid export manifest fields.")?;
    if manifest.format != EXPORT_FORMAT {
        return Err("Unsupported export format.".into());
    }
    manifest.profile.validate()?;
    if manifest.files.len() + 1 != zip.len() {
        return Err("Export file list does not match its archive.".into());
    }
    // The stored ZIP is already capped, but its declared members are not: bound
    // the logical size before hashing so a heavily compressed archive cannot
    // force far more decompression than the writable limit allows.
    let declared = manifest
        .files
        .iter()
        .try_fold(data.len() as u64, |sum, file| sum.checked_add(file.size));
    if declared.is_none_or(|sum| sum > MAX_ARCHIVE) {
        return Err("The export exceeds the 16 MiB archive limit.".into());
    }
    let mut expected = BTreeSet::new();
    for file in &manifest.files {
        if !valid_path(&file.path) || !expected.insert(file.path.clone()) {
            return Err("Invalid or duplicate file descriptor in the export manifest.".into());
        }
        // A descriptor must agree with the opt-in flags it was exported under.
        if classify(&file.path, manifest.personal_data).0 != Decision::Included {
            return Err("Export manifest lists a file outside its inclusion policy.".into());
        }
        let mut entry = zip
            .by_name(&file.path)
            .map_err(|_| "Export manifest lists a missing file.")?;
        if entry.size() != file.size {
            return Err("Export file size does not match its manifest.".into());
        }
        // Hash the member bytes so an archive altered in place, at an unchanged
        // size, cannot pass review. The archive and every member are already
        // capped by the 16 MiB / 256 KiB / entry limits.
        let mut hasher = Sha256::new();
        let mut buffer = [0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let read = entry
                .read(&mut buffer)
                .map_err(|_| "Could not read the complete export file.")?;
            if read == 0 {
                break;
            }
            total = total.saturating_add(read as u64);
            if total > file.size {
                return Err("Export file size does not match its manifest.".into());
            }
            hasher.update(&buffer[..read]);
        }
        if total != file.size {
            return Err("Export file size does not match its manifest.".into());
        }
        if hex::encode(hasher.finalize()) != file.sha256 {
            return Err("Export file content does not match its manifest.".into());
        }
    }
    Ok(ExportReview {
        name: manifest.profile.name,
        minecraft: manifest.profile.minecraft,
        loader: manifest.profile.loader,
        personal_data: manifest.personal_data,
        files: manifest.files.into_iter().map(|file| file.path).collect(),
        excluded: manifest.excluded,
        omitted: manifest.omitted,
    })
}

/// Read a bounded export file from disk and validate it.
pub fn review_export_file(path: &Path) -> Result<ExportReview, String> {
    let (file, meta) = open_ordinary(path).map_err(|reason| reason.message())?;
    if meta.len() > MAX_ARCHIVE {
        return Err("Export exceeds the 16 MiB limit.".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_ARCHIVE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read the export file.".to_string())?;
    if bytes.len() as u64 > MAX_ARCHIVE {
        return Err("Export exceeds the 16 MiB limit.".into());
    }
    review_export(&bytes)
}

#[cfg(test)]
type StagingPeerHook = Box<dyn Fn(&Path)>;

#[cfg(test)]
thread_local! {
    // Test-only seam invoked after publication and before staging cleanup.
    // Thread-local so a concurrently running test never sees another test's
    // hook, and compiled out of every non-test build.
    static STAGING_PEER_HOOK: std::cell::RefCell<Option<StagingPeerHook>> =
        const { std::cell::RefCell::new(None) };
    static STAGING_PEER_PATH: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn set_staging_peer_hook(hook: Option<StagingPeerHook>) {
    STAGING_PEER_HOOK.with(|slot| *slot.borrow_mut() = hook);
}

#[cfg(test)]
mod tests;
