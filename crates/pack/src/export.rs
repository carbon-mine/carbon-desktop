//! Deterministic portable-profile export.
//!
//! One classification plan is the single source of truth for the preview and the
//! archive writer. Every candidate entry under an instance is classified as
//! included, excluded or omitted with an explicit reason, so a file is never
//! skipped silently. Classification is deny-by-default: only game-owned portable
//! content is included, personal data requires an explicit opt-in, and anything
//! unknown is omitted. The writer re-verifies every planned byte and publishes a
//! complete archive through a same-directory temporary file and rename.
use crate::{valid_path, MAX_ARCHIVE, MAX_ENTRIES, MAX_INDEX};
use carbon_profiles::Profile;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, Metadata, OpenOptions},
    io::{Cursor, Read, Write},
    path::Path,
};
use zip::{write::SimpleFileOptions, CompressionMethod, DateTime, ZipArchive, ZipWriter};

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
        format!("{} — {}", self.path, self.reason.message())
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

struct Scan<'a> {
    root: &'a Path,
    personal: PersonalData,
    entries: Vec<ExportEntry>,
    scanned: usize,
    overflow: bool,
}

impl Scan<'_> {
    fn walk(&mut self, rel: &str, depth: usize) -> Result<(), String> {
        let dir = if rel.is_empty() {
            self.root.to_path_buf()
        } else {
            self.root.join(rel)
        };
        let mut names = fs::read_dir(&dir)
            .map_err(|_| "Could not inspect the instance folder.")?
            .map(|entry| {
                entry
                    .map(|entry| entry.file_name())
                    .map_err(|_| "Could not inspect an instance entry.")
            })
            .collect::<Result<Vec<_>, _>>()?;
        names.sort();
        for name in names {
            self.scanned += 1;
            if self.scanned > MAX_SCANNED {
                self.overflow = true;
                return Ok(());
            }
            let Some(display) = name.to_str() else {
                let path = child_path(rel, &name.to_string_lossy());
                self.entries.push(omitted(path, Reason::UnsafeName));
                continue;
            };
            let path = child_path(rel, display);
            let source = self.root.join(&path);
            let meta = fs::symlink_metadata(&source)
                .map_err(|_| "Could not inspect an instance entry.")?;
            if !ordinary(&meta) {
                self.entries.push(omitted(path, Reason::LinkedEntry));
                continue;
            }
            if meta.is_dir() {
                if depth >= MAX_DEPTH {
                    self.entries.push(omitted(path, Reason::UnsafeName));
                    continue;
                }
                self.walk(&path, depth + 1)?;
            } else if meta.is_file() {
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
                        entry.size = meta.len();
                    } else {
                        entry.decision = Decision::Omitted;
                        entry.reason = Reason::UnsafeName;
                    }
                }
                self.entries.push(entry);
            } else {
                self.entries.push(omitted(path, Reason::LinkedEntry));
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

fn project(profile: &Profile) -> PlanProfile {
    PlanProfile {
        name: profile.name.clone(),
        minecraft: profile.version.id().to_owned(),
        loader: profile
            .imported_pack
            .as_ref()
            .and_then(|pack| pack.loader.clone()),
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
    let Some(rest) = path.strip_prefix("game/") else {
        return match path {
            ".carbon-import-complete" => (Decision::Excluded, Reason::InternalSidecar),
            "pack.sha256" | "modrinth.index.json" => (Decision::Excluded, Reason::ImportReceipt),
            _ => (Decision::Omitted, Reason::UnknownContent),
        };
    };
    let mut parts = rest.split('/');
    let top = parts.next().unwrap_or_default();
    if top.starts_with(".carbon-") {
        return (Decision::Excluded, Reason::InternalSidecar);
    }
    match top {
        "mods" | "shaderpacks" => (Decision::Included, Reason::PortableContent),
        "saves" => personal_decision(personal.saves, PersonalKind::Saves),
        "screenshots" => personal_decision(personal.screenshots, PersonalKind::Screenshots),
        "options.txt" | "optionsof.txt" | "optionsshaders.txt" => {
            personal_decision(personal.options, PersonalKind::Options)
        }
        "config" | "defaultconfigs" => personal_decision(personal.config, PersonalKind::Config),
        "resourcepacks" => personal_decision(personal.resource_packs, PersonalKind::ResourcePacks),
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
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}

fn open_ordinary(path: &Path) -> Result<(File, Metadata), Reason> {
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
        options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options.open(path).map_err(|_| Reason::UnreadableEntry)?;
    let meta = file.metadata().map_err(|_| Reason::UnreadableEntry)?;
    if !ordinary(&meta) {
        return Err(Reason::LinkedEntry);
    }
    if !meta.is_file() {
        return Err(Reason::UnreadableEntry);
    }
    Ok((file, meta))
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

/// Reject entries that collide as files or directories on a case-insensitive target.
fn resolve_collisions(entries: &mut [ExportEntry]) {
    // Key -> (leaf occurrences, directory usages). Two leaves alias on a
    // case-insensitive target, and a leaf that is also a directory prefix cannot
    // be extracted there either.
    let mut kinds: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for entry in entries.iter().filter(|e| e.decision == Decision::Included) {
        let mut prefix = String::new();
        for part in entry.path.split('/') {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            let kind = kinds.entry(prefix.to_lowercase()).or_insert((0, 0));
            if prefix == entry.path {
                kind.0 += 1;
            } else {
                kind.1 += 1;
            }
        }
    }
    let conflicts: BTreeSet<String> = kinds
        .iter()
        .filter(|(_, (leaves, dirs))| *leaves > 1 || (*leaves > 0 && *dirs > 0))
        .map(|(key, _)| key.clone())
        .collect();
    if conflicts.is_empty() {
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
            if conflicts.contains(&prefix.to_lowercase()) {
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

fn hash_source(root: &Path, entry: &mut ExportEntry) -> Result<(), Reason> {
    let (mut file, meta) = open_ordinary(&root.join(&entry.path))?;
    if meta.len() != entry.size {
        return Err(Reason::UnreadableEntry);
    }
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|_| Reason::UnreadableEntry)?;
        if read == 0 {
            break;
        }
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
    entries: &[ExportEntry],
    manifest: &[u8],
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(EXPORT_FORMAT.as_bytes());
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
    match fs::symlink_metadata(instance) {
        Ok(meta) if ordinary(&meta) && meta.is_dir() => {}
        Ok(_) => return Err("The selected instance is not an ordinary folder.".into()),
        Err(_) => return Err("The selected instance folder is unavailable.".into()),
    }
    let mut scan = Scan {
        root: instance,
        personal,
        entries: Vec::new(),
        scanned: 0,
        overflow: false,
    };
    scan.walk("", 0)?;
    let mut entries = scan.entries;
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    resolve_collisions(&mut entries);
    entries.dedup_by(|a, b| a.path == b.path);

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
        if let Err(reason) = hash_source(instance, entry) {
            entry.decision = Decision::Omitted;
            entry.reason = reason;
            entry.size = 0;
            entry.sha256 = None;
            continue;
        }
        remaining -= entry.size;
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
    let profile = project(profile);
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
    let digest = compute_digest(&profile, personal, &entries, &manifest);
    Ok(ExportPlan {
        profile,
        personal_data: personal,
        entries,
        manifest,
        included_bytes,
        digest,
        problems,
    })
}

/// Publish the plan as a bounded ZIP archive.
///
/// Refuses a profile or plan that changed since the preview, a stale source
/// file, an unsafe or duplicate member, a limit breach, and an existing
/// destination unless `replace` is set. The archive is written to a
/// same-directory temporary file, synced and renamed, so a partial archive is
/// never published.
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
        &plan.entries,
        &plan.manifest,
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
    let existing = match fs::symlink_metadata(destination) {
        Ok(meta) => {
            if !ordinary(&meta) || !meta.is_file() {
                return Err("Choose a regular file path for the export.".into());
            }
            if !replace {
                return Err(
                    "A file already exists at the chosen export path. Confirm replacement.".into(),
                );
            }
            true
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => return Err("Could not inspect the chosen export path.".into()),
    };

    let mut seen = BTreeSet::new();
    let mut total = 0u64;
    for entry in plan.included() {
        if !valid_path(&entry.path) || entry.sha256.as_deref().is_none_or(str::is_empty) {
            return Err(
                "The export plan contains an unsafe or incomplete entry. Preview again.".into(),
            );
        }
        if !seen.insert(entry.path.to_lowercase()) {
            return Err("The export plan contains duplicate archive paths.".into());
        }
        total = total
            .checked_add(entry.size)
            .ok_or("The export is too large for this format.")?;
    }
    if seen
        .len()
        .checked_add(1)
        .is_none_or(|count| count > MAX_ENTRIES)
    {
        return Err(format!(
            "The export contains more than {MAX_ENTRIES} entries."
        ));
    }
    if plan.manifest.len() as u64 > MAX_INDEX {
        return Err("The export manifest exceeds the 256 KiB limit.".into());
    }
    let logical = total.saturating_add(plan.manifest.len() as u64);
    if logical > MAX_ARCHIVE {
        return Err("The export exceeds the 16 MiB archive limit.".into());
    }

    let temp = parent.join(format!(".{name}.carbon-export-tmp"));
    if fs::symlink_metadata(&temp).is_ok() {
        fs::remove_file(&temp)
            .map_err(|_| "Could not release an interrupted export.".to_string())?;
    }
    if let Err(error) = write_archive(plan, instance, &temp) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    if !replace && fs::symlink_metadata(destination).is_ok() {
        let _ = fs::remove_file(&temp);
        return Err("A file appeared at the chosen export path. Confirm replacement.".into());
    }
    if existing {
        fs::remove_file(destination)
            .map_err(|_| "Could not replace the existing export file.".to_string())?;
    }
    fs::rename(&temp, destination).map_err(|_| "Could not publish the export file.".to_string())?;
    sync_directory(parent)
        .map_err(|_| "The export was written but its folder could not be confirmed.".to_string())?;
    Ok(ExportOutcome {
        entries: seen.len() + 1,
        bytes: logical,
        digest: plan.digest.clone(),
    })
}

fn write_archive(plan: &ExportPlan, instance: &Path, temp: &Path) -> Result<(), String> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temp)
        .map_err(|_| "Could not start the export file.".to_string())?;
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(DateTime::default());
    let failed = || "Could not write the export file.".to_string();
    zip.start_file(EXPORT_MANIFEST, options)
        .map_err(|_| failed())?;
    zip.write_all(&plan.manifest).map_err(|_| failed())?;
    for entry in plan.included() {
        let (mut source, meta) = open_ordinary(&instance.join(&entry.path)).map_err(|reason| {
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
    drop(file);
    let written = fs::metadata(temp).map_err(|_| failed())?;
    if written.len() > MAX_ARCHIVE {
        return Err("The export exceeds the 16 MiB archive limit.".into());
    }
    Ok(())
}

/// Read and validate an archive produced by [`write_export`].
pub fn review_export(bytes: &[u8]) -> Result<ExportReview, String> {
    if bytes.len() as u64 > MAX_ARCHIVE {
        return Err("Export exceeds the 16 MiB limit.".into());
    }
    let mut zip =
        ZipArchive::new(Cursor::new(bytes)).map_err(|_| "Invalid export ZIP directory.")?;
    if zip.is_empty()
        || zip.len() > MAX_ENTRIES
        || zip.has_duplicate_names()
        || zip.offset() != 0
        || zip
            .has_overlapping_entries()
            .map_err(|_| "Invalid export entries.")?
    {
        return Err("Export contains duplicate, overlapping or unsupported entries.".into());
    }
    let mut names = BTreeSet::new();
    for index in 0..zip.len() {
        let entry = zip
            .by_index_raw(index)
            .map_err(|_| "Could not inspect an export entry.")?;
        let raw = std::str::from_utf8(entry.name_raw()).map_err(|_| "Unsupported export name.")?;
        let name = raw.strip_suffix('/').unwrap_or(raw);
        let mode = entry.unix_mode().unwrap_or_default() & 0o170000;
        if !valid_path(name)
            || !names.insert(name.to_lowercase())
            || entry.encrypted()
            || !matches!(mode, 0 | 0o100000)
        {
            return Err("Export contains an unsafe, duplicate or linked entry.".into());
        }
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
    let mut expected = BTreeSet::new();
    for file in &manifest.files {
        if !valid_path(&file.path) || !expected.insert(file.path.clone()) {
            return Err("Invalid or duplicate file descriptor in the export manifest.".into());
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
    if names.len() != expected.len() + 1 {
        return Err("Export file list does not match its archive.".into());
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
mod tests {
    use super::*;
    use carbon_profiles::{ImportedPack, VanillaVersion};
    use std::path::PathBuf;
    use uuid::Uuid;

    fn profile() -> Profile {
        Profile {
            icon_id: None,
            imported_pack: Some(ImportedPack {
                name: "Fixture".into(),
                loader: Some("fabric-loader 0.16.10".into()),
                pending_files: 0,
            }),
            server_address: None,
            id: Uuid::new_v4(),
            name: "Fixture".into(),
            version: VanillaVersion::Release1_21_1,
            memory_mib: 2048,
            window_width: 1280,
            window_height: 720,
        }
    }

    fn write(root: &Path, rel: &str, bytes: &[u8]) -> PathBuf {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    fn instance() -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("instance");
        write(&root, "game/mods/alpha.jar", b"alpha");
        write(&root, "game/mods/Beta.jar", b"beta");
        write(&root, "game/shaderpacks/pack.zip", b"shader");
        write(&root, "game/config/settings.json", b"config");
        write(&root, "game/options.txt", b"options");
        write(&root, "game/saves/world/level.dat", b"world");
        write(&root, "game/screenshots/shot.png", b"shot");
        write(&root, "game/resourcepacks/pack.zip", b"rp");
        write(&root, "game/logs/latest.log", b"CANARY-LOG-SECRET");
        write(&root, "game/launcher_accounts.json", b"CANARY-ACCOUNT");
        write(&root, "game/assets/objects/blob", b"runtime");
        write(&root, "pack.sha256", b"receipt");
        write(&root, "modrinth.index.json", b"index");
        write(&root, "game/unknown.dat", b"unknown");
        temp
    }

    fn included(plan: &ExportPlan) -> Vec<String> {
        plan.included().map(|entry| entry.path.clone()).collect()
    }

    #[test]
    fn classification_is_deterministic_and_explains_every_decision() {
        let temp = instance();
        let root = temp.path().join("instance");
        let profile = profile();
        let first = plan_export(&root, &profile, PersonalData::default()).unwrap();
        let second = plan_export(&root, &profile, PersonalData::default()).unwrap();
        assert_eq!(first.digest, second.digest);
        assert_eq!(first.manifest, second.manifest);
        assert_eq!(first.entries, second.entries);
        assert!(first.problems.is_empty(), "{:?}", first.problems);

        // Portable content only, sorted by relative path.
        assert_eq!(
            included(&first),
            vec![
                "game/mods/Beta.jar".to_owned(),
                "game/mods/alpha.jar".to_owned(),
                "game/shaderpacks/pack.zip".to_owned(),
            ]
        );
        let reason = |path: &str| {
            first
                .entries
                .iter()
                .find(|entry| entry.path == path)
                .unwrap()
                .reason
        };
        assert_eq!(
            reason("game/config/settings.json"),
            Reason::PersonalDataNotSelected(PersonalKind::Config)
        );
        assert_eq!(
            reason("game/saves/world/level.dat"),
            Reason::PersonalDataNotSelected(PersonalKind::Saves)
        );
        assert_eq!(reason("game/logs/latest.log"), Reason::Diagnostics);
        assert_eq!(reason("game/assets/objects/blob"), Reason::LauncherRuntime);
        assert_eq!(reason("pack.sha256"), Reason::ImportReceipt);
        assert_eq!(reason("game/unknown.dat"), Reason::UnknownContent);
        // Personal omissions are explicit, never silent.
        assert!(first.entries.iter().all(
            |entry| entry.decision == Decision::Included || !entry.reason.message().is_empty()
        ));
    }

    #[test]
    fn personal_data_is_opt_in_category_by_category() {
        let temp = instance();
        let root = temp.path().join("instance");
        let profile = profile();
        let selected = PersonalData {
            saves: true,
            ..PersonalData::default()
        };
        let plan = plan_export(&root, &profile, selected).unwrap();
        let files = included(&plan);
        assert!(files.contains(&"game/saves/world/level.dat".to_owned()));
        assert!(!files.iter().any(|path| path.contains("screenshots")));
        assert!(!files.iter().any(|path| path.contains("config/")));
        assert!(plan.personal_data.saves);
        assert!(!plan.personal_data.config);
    }

    #[test]
    fn preview_equals_write_and_round_trips() {
        let temp = instance();
        let root = temp.path().join("instance");
        let profile = profile();
        let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
        let destination = temp.path().join("export.zip");
        let outcome = write_export(&plan, &profile, &root, &destination, false).unwrap();
        assert_eq!(outcome.entries, plan.included().count() + 1);
        assert_eq!(outcome.digest, plan.digest);

        let bytes = fs::read(&destination).unwrap();
        let review = review_export(&bytes).unwrap();
        let mut expected = included(&plan);
        expected.sort();
        assert_eq!(review.files, expected);
        assert_eq!(review.name, "Fixture");
        assert_eq!(review.minecraft, "1.21.1");
        assert_eq!(review.loader.as_deref(), Some("fabric-loader 0.16.10"));
        assert_eq!(review.excluded, plan.excluded().count());
        assert_eq!(review.omitted, plan.omitted().count());

        // Every archive member equals the previewed bytes.
        let mut zip = ZipArchive::new(Cursor::new(&bytes)).unwrap();
        for entry in plan.included() {
            let mut member = zip.by_name(&entry.path).unwrap();
            let mut data = Vec::new();
            member.read_to_end(&mut data).unwrap();
            assert_eq!(
                hex::encode(Sha256::digest(&data)),
                entry.sha256.clone().unwrap()
            );
            assert_eq!(data.len() as u64, entry.size);
        }

        // Two runs of the same fixture produce byte-identical archives.
        let second = temp.path().join("export-again.zip");
        write_export(&plan, &profile, &root, &second, false).unwrap();
        assert_eq!(bytes, fs::read(&second).unwrap());
    }

    #[test]
    fn archive_never_carries_secrets_or_local_paths() {
        let temp = instance();
        let root = temp.path().join("instance");
        let profile = profile();
        let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
        let destination = temp.path().join("export.zip");
        write_export(&plan, &profile, &root, &destination, false).unwrap();
        let bytes = fs::read(&destination).unwrap();
        let mut zip = ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let mut text = String::new();
        for index in 0..zip.len() {
            let mut member = zip.by_index(index).unwrap();
            let mut data = Vec::new();
            member.read_to_end(&mut data).unwrap();
            text.push_str(&String::from_utf8_lossy(&data));
        }
        assert!(!text.contains("CANARY-LOG-SECRET"));
        assert!(!text.contains("CANARY-ACCOUNT"));
        assert!(!text.contains("launcher_accounts"));
        assert!(!text.contains("latest.log"));
        let root_text = root.to_string_lossy();
        assert!(!text.contains(root_text.as_ref()));
        assert!(!String::from_utf8_lossy(&plan.manifest).contains(root_text.as_ref()));
        let preview: String = plan.entries.iter().map(ExportEntry::summary).collect();
        assert!(!preview.contains("CANARY"));
    }

    #[test]
    fn writer_refuses_a_source_changed_after_the_preview() {
        let temp = instance();
        let root = temp.path().join("instance");
        let profile = profile();
        let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
        write(&root, "game/mods/alpha.jar", b"alpha-changed");
        let destination = temp.path().join("export.zip");
        let error = write_export(&plan, &profile, &root, &destination, false).unwrap_err();
        assert!(error.contains("Preview again"), "{error}");
        assert!(!destination.exists());
        assert!(fs::read_dir(temp.path()).unwrap().all(|entry| !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("tmp")));
    }

    #[test]
    fn destination_is_never_replaced_without_confirmation() {
        let temp = instance();
        let root = temp.path().join("instance");
        let profile = profile();
        let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
        let destination = temp.path().join("export.zip");
        write_export(&plan, &profile, &root, &destination, false).unwrap();
        let original = fs::read(&destination).unwrap();
        let error = write_export(&plan, &profile, &root, &destination, false).unwrap_err();
        assert!(error.contains("already exists"), "{error}");
        assert_eq!(fs::read(&destination).unwrap(), original);
        write_export(&plan, &profile, &root, &destination, true).unwrap();
        assert_eq!(fs::read(&destination).unwrap(), original);
    }

    #[test]
    fn writer_refuses_a_profile_changed_after_the_preview() {
        let temp = instance();
        let root = temp.path().join("instance");
        let profile = profile();
        let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
        let mut changed = profile.clone();
        changed.imported_pack.as_mut().unwrap().loader = Some("quilt-loader 0.1".into());
        let destination = temp.path().join("export.zip");
        let error = write_export(&plan, &changed, &root, &destination, false).unwrap_err();
        assert!(error.contains("profile changed"), "{error}");
        assert!(!destination.exists());
    }

    #[test]
    fn writer_refuses_a_tampered_plan() {
        let temp = instance();
        let root = temp.path().join("instance");
        let profile = profile();
        let mut plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
        plan.entries
            .push(omitted("../outside".into(), Reason::PortableContent));
        let destination = temp.path().join("export.zip");
        let error = write_export(&plan, &profile, &root, &destination, false).unwrap_err();
        assert!(error.contains("Preview again"), "{error}");
        assert!(!destination.exists());
    }

    fn plan_profile() -> PlanProfile {
        PlanProfile {
            name: "Fixture".into(),
            minecraft: "1.21.1".into(),
            loader: None,
        }
    }

    #[test]
    fn writer_refuses_unsafe_paths_even_in_a_self_consistent_plan() {
        let profile = Profile {
            imported_pack: None,
            ..profile()
        };
        let entries = vec![ExportEntry {
            path: "../outside".into(),
            decision: Decision::Included,
            reason: Reason::PortableContent,
            size: 1,
            sha256: Some(hex::encode(Sha256::digest(b"x"))),
        }];
        let personal = PersonalData::default();
        let manifest = b"{}".to_vec();
        let projected = project(&profile);
        let plan = ExportPlan {
            profile: projected.clone(),
            personal_data: personal,
            digest: compute_digest(&projected, personal, &entries, &manifest),
            entries,
            manifest,
            included_bytes: 1,
            problems: Vec::new(),
        };
        let temp = tempfile::tempdir().unwrap();
        let instance = temp.path().join("instance");
        fs::create_dir(&instance).unwrap();
        let error = write_export(
            &plan,
            &profile,
            &instance,
            &temp.path().join("export.zip"),
            false,
        )
        .unwrap_err();
        assert!(error.contains("unsafe"), "{error}");
    }

    #[test]
    fn unsafe_paths_and_device_names_are_refused() {
        for path in [
            "../saves",
            "/absolute",
            "C:/config",
            "game/a//b",
            "game/a/./b",
            "game/a/../b",
            "game/mods/con.jar",
            "game/mods/LPT1.txt",
            "game/mods/trailing.",
            "game/mods/trailing ",
            "game\\mods\\x.jar",
            "game/mods/star*.jar",
            "game/mods/pipe|.jar",
            "game/mods/bidi\u{202e}txt",
            "game/mods/ünïcode (1).jar",
        ] {
            assert!(!crate::valid_path(path), "{path}");
        }
        for path in [
            "game/mods/alpha.jar",
            "game/config/settings.json",
            "game/mods/Alpha (1) [x].jar",
        ] {
            assert!(crate::valid_path(path), "{path}");
        }
    }

    #[test]
    fn exported_names_always_satisfy_the_import_policy() {
        let temp = instance();
        let root = temp.path().join("instance");
        write(&root, "game/mods/ünïcode.jar", b"unicode");
        write(&root, "game/mods/Büxi (1).jar", b"unicode");
        let profile = profile();
        let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
        // Names the importer rejects are omitted with an explicit reason, never written.
        for path in ["game/mods/ünïcode.jar", "game/mods/Büxi (1).jar"] {
            let entry = plan
                .entries
                .iter()
                .find(|entry| entry.path == path)
                .unwrap();
            assert_eq!(entry.decision, Decision::Omitted);
            assert_eq!(entry.reason, Reason::UnsafeName);
        }
        let destination = temp.path().join("export.zip");
        write_export(&plan, &profile, &root, &destination, false).unwrap();
        let bytes = fs::read(&destination).unwrap();
        let mut zip = ZipArchive::new(Cursor::new(&bytes)).unwrap();
        assert!(!zip.is_empty());
        for index in 0..zip.len() {
            let entry = zip.by_index_raw(index).unwrap();
            let raw = std::str::from_utf8(entry.name_raw()).unwrap();
            let name = raw.strip_suffix('/').unwrap_or(raw);
            assert!(crate::valid_path(name), "member {name} is not importable");
        }
        for entry in plan.included() {
            assert!(
                crate::valid_path(&entry.path),
                "planned {} is not importable",
                entry.path
            );
        }
    }

    #[test]
    fn collisions_are_omitted_not_silently_written() {
        let mut entries = vec![
            ExportEntry {
                path: "game/mods/Alpha.jar".into(),
                decision: Decision::Included,
                reason: Reason::PortableContent,
                size: 1,
                sha256: Some("a".into()),
            },
            ExportEntry {
                path: "game/mods/alpha.jar".into(),
                decision: Decision::Included,
                reason: Reason::PortableContent,
                size: 1,
                sha256: Some("b".into()),
            },
            ExportEntry {
                path: "game/config/alpha.jar".into(),
                decision: Decision::Excluded,
                reason: Reason::PersonalDataNotSelected(PersonalKind::Config),
                size: 0,
                sha256: None,
            },
        ];
        resolve_collisions(&mut entries);
        assert_eq!(entries[0].decision, Decision::Omitted);
        assert_eq!(entries[1].decision, Decision::Omitted);
        assert_eq!(entries[0].reason, Reason::CaseCollision);
        assert_eq!(entries[1].reason, Reason::CaseCollision);
        // An excluded entry cannot collide inside the archive.
        assert_eq!(entries[2].decision, Decision::Excluded);
    }

    #[test]
    fn file_and_directory_prefix_collisions_are_omitted() {
        let mut entries = vec![
            ExportEntry {
                path: "game/mods/tree".into(),
                decision: Decision::Included,
                reason: Reason::PortableContent,
                size: 1,
                sha256: Some("a".into()),
            },
            ExportEntry {
                path: "game/mods/TREE/nested.jar".into(),
                decision: Decision::Included,
                reason: Reason::PortableContent,
                size: 1,
                sha256: Some("b".into()),
            },
        ];
        resolve_collisions(&mut entries);
        assert_eq!(entries[0].decision, Decision::Omitted);
        assert_eq!(entries[1].decision, Decision::Omitted);
    }

    #[test]
    fn bounds_are_rejected_before_publish() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("instance");
        write(&root, "game/mods/alpha.jar", b"alpha");
        let big = root.join("game/mods/big.jar");
        File::create(&big)
            .unwrap()
            .set_len(MAX_ARCHIVE + 1)
            .unwrap();
        let profile = profile();
        let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
        assert!(plan
            .problems
            .iter()
            .any(|problem| problem.contains("16 MiB")));
        let destination = temp.path().join("export.zip");
        let error = write_export(&plan, &profile, &root, &destination, false).unwrap_err();
        assert!(error.contains("16 MiB"), "{error}");
        assert!(!destination.exists());

        let entries: Vec<ExportEntry> = (0..=MAX_ENTRIES)
            .map(|index| ExportEntry {
                path: format!("game/mods/{index}.jar"),
                decision: Decision::Included,
                reason: Reason::PortableContent,
                size: 1,
                sha256: Some(hex::encode(Sha256::digest(b"a"))),
            })
            .collect();
        let manifest = b"{}".to_vec();
        let plan = ExportPlan {
            profile: plan_profile(),
            personal_data: PersonalData::default(),
            digest: compute_digest(
                &plan_profile(),
                PersonalData::default(),
                &entries,
                &manifest,
            ),
            entries,
            manifest,
            included_bytes: 1,
            problems: Vec::new(),
        };
        let mut plain = profile.clone();
        plain.imported_pack = None;
        let error = write_export(&plan, &plain, &root, &destination, false).unwrap_err();
        assert!(error.contains("entries"), "{error}");
    }

    #[test]
    fn unreadable_entries_are_reported_not_silently_skipped() {
        let temp = instance();
        let root = temp.path().join("instance");
        let profile = profile();
        let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
        assert!(plan.omitted().any(|entry| entry.path == "game/unknown.dat"));
        assert!(plan
            .excluded()
            .any(|entry| entry.path == "game/config/settings.json"));
        assert!(plan.included_bytes <= MAX_ARCHIVE);
        // Dropping a source after planning refuses the write instead of publishing a partial set.
        fs::remove_file(root.join("game/mods/alpha.jar")).unwrap();
        let error =
            write_export(&plan, &profile, &root, &temp.path().join("e.zip"), false).unwrap_err();
        assert!(error.contains("unavailable"), "{error}");
        assert!(!temp.path().join("e.zip").exists());
    }

    #[cfg(unix)]
    #[test]
    fn links_are_never_followed() {
        use std::os::unix::fs::symlink;
        let temp = instance();
        let root = temp.path().join("instance");
        let outside = temp.path().join("outside.jar");
        fs::write(&outside, b"CANARY-LINK").unwrap();
        symlink(&outside, root.join("game/mods/link.jar")).unwrap();
        symlink(temp.path(), root.join("game/mods/linkdir")).unwrap();
        let profile = profile();
        let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
        let link = plan
            .entries
            .iter()
            .find(|entry| entry.path == "game/mods/link.jar")
            .unwrap();
        assert_eq!(link.decision, Decision::Omitted);
        assert_eq!(link.reason, Reason::LinkedEntry);
        assert!(plan
            .entries
            .iter()
            .any(|entry| entry.path == "game/mods/linkdir" && entry.reason == Reason::LinkedEntry));
        let destination = temp.path().join("export.zip");
        write_export(&plan, &profile, &root, &destination, false).unwrap();
        let bytes = fs::read(&destination).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("CANARY-LINK"));
    }

    #[test]
    fn review_rejects_a_member_altered_at_the_same_size() {
        let manifest = Manifest {
            format: EXPORT_FORMAT.to_owned(),
            profile: plan_profile(),
            personal_data: PersonalData::default(),
            files: vec![ManifestFile {
                path: "game/mods/alpha.jar".into(),
                size: 5,
                sha256: hex::encode(Sha256::digest(b"alpha")),
            }],
            excluded: 0,
            omitted: 0,
        };
        let manifest = serde_json::to_vec(&manifest).unwrap();
        let build = |content: &[u8]| {
            let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
            zip.start_file(EXPORT_MANIFEST, SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&manifest).unwrap();
            zip.start_file("game/mods/alpha.jar", SimpleFileOptions::default())
                .unwrap();
            zip.write_all(content).unwrap();
            zip.finish().unwrap().into_inner()
        };
        assert!(review_export(&build(b"alpha")).is_ok());
        // Same declared and stored size, different bytes.
        assert_eq!(b"alphb".len(), 5);
        let error = review_export(&build(b"alphb")).unwrap_err();
        assert!(error.contains("content"), "{error}");
    }

    #[test]
    fn review_rejects_malformed_archives() {
        assert!(review_export(b"not a zip").is_err());
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(EXPORT_MANIFEST, SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"{}").unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        assert!(review_export(&bytes).is_err());
    }
}
