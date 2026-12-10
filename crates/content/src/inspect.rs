use crate::{
    model::ContentIndex, store, ContentEntry, ContentError, ContentSource, MAX_ENTRIES,
    MAX_FILE_BYTES,
};
use carbon_compat::{is_safe_path_component, ContentKind, Sha1Digest, Sha512Digest};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};
use uuid::Uuid;

/// The reconciliation state of one managed record against the filesystem.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContentState {
    /// The file is in the expected location with the recorded size.
    Ready,
    /// A regular file exists without a record.
    Untracked,
    /// The record exists but no file is in either content location.
    Missing,
    /// A file is in the expected location but its size differs.
    Damaged,
    /// The other content location or a case-insensitive alias owns the name.
    NameConflict,
    /// The record names a content kind this version does not manage.
    UnsupportedKind,
    /// A previous enable or disable rename stopped partway.
    Interrupted,
}

/// Counts for the content list header. All categories are disjoint.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ContentCounts {
    pub ready: usize,
    pub untracked: usize,
    pub missing: usize,
    pub damaged: usize,
    pub name_conflicts: usize,
    pub unsupported: usize,
    pub interrupted: usize,
}

/// A bounded, user-readable observation from inspection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContentNote {
    pub subject: String,
    pub reason: NoteReason,
}

impl ContentNote {
    pub fn message(&self) -> &'static str {
        self.reason.message()
    }
}

/// Why inspection produced a note.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NoteReason {
    /// The profile has no `instances-v1/<id>` directory yet.
    InstanceMissing,
    /// The instance has files but no sidecar.
    IndexMissing,
    /// A directory entry name is not UTF-8.
    NonUtf8Name,
    /// A symlink, junction or other reparse point was ignored.
    LinkedEntry,
    /// A directory entry is not a regular file.
    NotAFile,
    /// Two names differ only by ASCII case.
    CaseAlias,
    /// A file in `content-disabled/` has no record.
    OrphanDisabled,
    /// Two records have byte-identical SHA-512 values.
    DuplicateBytes,
}

impl NoteReason {
    pub fn message(self) -> &'static str {
        match self {
            Self::InstanceMissing => "This profile has no prepared instance directory yet.",
            Self::IndexMissing => {
                "No managed content index exists yet. Files in game/mods are untracked."
            }
            Self::NonUtf8Name => "A file name is not valid UTF-8 and is not managed.",
            Self::LinkedEntry => {
                "A symlink or reparse point was ignored; only ordinary files are managed."
            }
            Self::NotAFile => "A directory entry is not a regular file and is not managed.",
            Self::CaseAlias => "File names differ only by letter case and cannot be managed.",
            Self::OrphanDisabled => {
                "A disabled file has no record. Re-enable or remove it outside the content list."
            }
            Self::DuplicateBytes => "Another managed file has identical contents.",
        }
    }
}

/// One row in the content list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContentRow {
    pub filename: String,
    pub kind: ContentKind,
    pub state: ContentState,
    pub enabled: bool,
    pub size: u64,
    pub source: ContentSource,
}

/// A regular file in `game/mods` with no record.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UntrackedFile {
    pub filename: String,
    pub size: u64,
}

/// The complete read-only view of one instance's managed content.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContentSnapshot {
    pub profile_id: Uuid,
    pub instance_present: bool,
    pub index_present: bool,
    pub generation: u64,
    pub entries: Vec<ContentRow>,
    pub untracked: Vec<UntrackedFile>,
    pub notes: Vec<ContentNote>,
    pub counts: ContentCounts,
}

/// Streaming digest result for one existing content file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileVerification {
    pub filename: String,
    pub size: u64,
    pub sha1: Sha1Digest,
    pub sha512: Sha512Digest,
    /// Whether a record exists and both digests match it.
    pub matched: bool,
}

/// Inspect one profile's managed content without writing anything.
pub fn inspect(root: &Path, profile_id: Uuid) -> Result<ContentSnapshot, ContentError> {
    let Some(instance) = store::optional_instance_dir(root, profile_id)? else {
        return Ok(ContentSnapshot {
            profile_id,
            instance_present: false,
            index_present: false,
            generation: 0,
            entries: Vec::new(),
            untracked: Vec::new(),
            notes: vec![note(profile_id.to_string(), NoteReason::InstanceMissing)],
            counts: ContentCounts::default(),
        });
    };
    let _lease = store::shared_lease(&instance)?;
    let index = store::read_index(&instance)?;
    // Missing game storage is empty. Refuse links before reaching game/mods.
    ordinary_directory(&instance.join("game"))?;
    snapshot_with_scan_limit(&instance, profile_id, index.as_ref(), Some(MAX_ENTRIES))
}

/// Re-digest one file and compare it with its record when one exists.
pub fn verify(
    root: &Path,
    profile_id: Uuid,
    filename: &str,
) -> Result<FileVerification, ContentError> {
    if !is_safe_path_component(filename) {
        return Err(ContentError::InvalidFilename);
    }
    let instance = store::instance_dir(root, profile_id)?;
    let _lease = store::shared_lease(&instance)?;
    let index = store::read_index(&instance)?.ok_or(ContentError::IndexMissing)?;
    let entry = index.find(filename);
    if entry.is_some_and(|entry| entry.kind() != ContentKind::Mod) {
        return Err(ContentError::UnsupportedKind);
    }
    let mods = instance.join("game").join("mods");
    let disabled = instance.join("content-disabled");
    let in_mods = store::regular_file(&mods.join(filename))?;
    let in_disabled = store::regular_file(&disabled.join(filename))?;
    let path = match (in_mods, in_disabled) {
        (true, true) => return Err(ContentError::NameConflict),
        (true, false) => mods.join(filename),
        (false, true) => disabled.join(filename),
        (false, false) => return Err(ContentError::MissingFile),
    };
    let (size, sha1, sha512) = store::hash_file(&path)?;
    let sha1 = Sha1Digest::parse(&sha1).map_err(|_| ContentError::IndexInvalid)?;
    let sha512 = Sha512Digest::parse(&sha512).map_err(|_| ContentError::IndexInvalid)?;
    let matched = match entry {
        Some(entry) => {
            if entry.size() != size {
                return Err(ContentError::SizeMismatch);
            }
            if entry.sha1() != &sha1 || entry.sha512() != &sha512 {
                return Err(ContentError::DigestMismatch);
            }
            true
        }
        None => false,
    };
    Ok(FileVerification {
        filename: filename.to_owned(),
        size,
        sha1,
        sha512,
        matched,
    })
}

pub(crate) fn note(subject: impl Into<String>, reason: NoteReason) -> ContentNote {
    ContentNote {
        subject: subject.into(),
        reason,
    }
}

/// Build a snapshot from an already-read index.
pub(crate) fn snapshot(
    instance: &Path,
    profile_id: Uuid,
    index: Option<&ContentIndex>,
) -> Result<ContentSnapshot, ContentError> {
    snapshot_with_scan_limit(instance, profile_id, index, None)
}

fn snapshot_with_scan_limit(
    instance: &Path,
    profile_id: Uuid,
    index: Option<&ContentIndex>,
    scan_limit: Option<usize>,
) -> Result<ContentSnapshot, ContentError> {
    let mods =
        Listing::read_with_limit(&instance.join("game").join("mods"), "game/mods", scan_limit)?;
    let disabled = Listing::read_with_limit(
        &instance.join("content-disabled"),
        "content-disabled",
        scan_limit,
    )?;
    let index_present = index.is_some();
    let empty = ContentIndex::empty();
    let index = index.unwrap_or(&empty);
    let mut notes = Vec::new();
    if !index_present {
        notes.push(note(crate::INDEX_FILE, NoteReason::IndexMissing));
    }
    notes.extend(mods.notes.iter().cloned());
    notes.extend(disabled.notes.iter().cloned());

    let mut tracked = BTreeSet::new();
    let mut rows = Vec::with_capacity(index.entries().len());
    let mut counts = ContentCounts::default();
    for entry in index.entries() {
        tracked.insert(entry.filename().to_ascii_lowercase());
        let state = classify(entry, &mods, &disabled);
        match state {
            ContentState::Ready => counts.ready += 1,
            ContentState::Missing => counts.missing += 1,
            ContentState::Damaged => counts.damaged += 1,
            ContentState::NameConflict => counts.name_conflicts += 1,
            ContentState::UnsupportedKind => counts.unsupported += 1,
            ContentState::Interrupted => counts.interrupted += 1,
            ContentState::Untracked => {}
        }
        rows.push(ContentRow {
            filename: entry.filename().to_owned(),
            kind: entry.kind(),
            state,
            enabled: entry.enabled(),
            size: entry.size(),
            source: entry.source().clone(),
        });
    }

    let mut untracked = Vec::new();
    for (name, size) in &mods.exact {
        if !tracked.contains(&name.to_ascii_lowercase()) {
            untracked.push(UntrackedFile {
                filename: name.clone(),
                size: *size,
            });
        }
    }
    counts.untracked = untracked.len();
    for name in disabled.exact.keys() {
        if !tracked.contains(&name.to_ascii_lowercase()) {
            notes.push(note(name.clone(), NoteReason::OrphanDisabled));
        }
    }

    let mut by_digest: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for entry in index.entries() {
        by_digest
            .entry(entry.sha512().as_str())
            .or_default()
            .push(entry.filename());
    }
    for names in by_digest.values().filter(|names| names.len() > 1) {
        for name in names {
            notes.push(note(*name, NoteReason::DuplicateBytes));
        }
    }

    rows.sort_by(|left, right| {
        left.filename
            .to_ascii_lowercase()
            .cmp(&right.filename.to_ascii_lowercase())
            .then_with(|| left.filename.cmp(&right.filename))
    });
    untracked.sort_by(|left, right| {
        left.filename
            .to_ascii_lowercase()
            .cmp(&right.filename.to_ascii_lowercase())
            .then_with(|| left.filename.cmp(&right.filename))
    });

    Ok(ContentSnapshot {
        profile_id,
        instance_present: true,
        index_present,
        generation: index.generation(),
        entries: rows,
        untracked,
        notes,
        counts,
    })
}

fn classify(entry: &ContentEntry, mods: &Listing, disabled: &Listing) -> ContentState {
    if entry.kind() != ContentKind::Mod {
        return ContentState::UnsupportedKind;
    }
    let name = entry.filename();
    let lower = name.to_ascii_lowercase();
    let in_mods = mods.exact.get(name).copied();
    let in_disabled = disabled.exact.get(name).copied();
    if in_mods.is_some() && in_disabled.is_some() {
        return ContentState::NameConflict;
    }
    if entry.enabled() {
        if let Some(size) = in_mods {
            return if size == entry.size() {
                ContentState::Ready
            } else {
                ContentState::Damaged
            };
        }
        if in_disabled.is_some() {
            return ContentState::Interrupted;
        }
    } else {
        if let Some(size) = in_disabled {
            return if size == entry.size() {
                ContentState::Ready
            } else {
                ContentState::Damaged
            };
        }
        if in_mods.is_some() {
            return ContentState::Interrupted;
        }
    }
    if mods.lower.contains_key(&lower) || disabled.lower.contains_key(&lower) {
        return ContentState::NameConflict;
    }
    ContentState::Missing
}

/// Refuse every known interruption before a mutation renames or rewrites.
pub(crate) fn reconcile(instance: &Path, index: &ContentIndex) -> Result<(), ContentError> {
    let mods = Listing::read(&instance.join("game").join("mods"), "game/mods")?;
    let disabled = Listing::read(&instance.join("content-disabled"), "content-disabled")?;
    for entry in index.entries() {
        if entry.kind() != ContentKind::Mod {
            continue;
        }
        let lower = entry.filename().to_ascii_lowercase();
        let in_mods = mods.exact.contains_key(entry.filename());
        let in_disabled = disabled.exact.contains_key(entry.filename());
        if in_mods && in_disabled {
            return Err(ContentError::NameConflict);
        }
        if entry.enabled() && in_disabled {
            return Err(ContentError::Interrupted);
        }
        if !entry.enabled() && in_mods {
            return Err(ContentError::Interrupted);
        }
        let expected = if entry.enabled() { &mods } else { &disabled };
        if expected
            .lower
            .get(&lower)
            .is_some_and(|names| names.iter().any(|name| name != entry.filename()))
        {
            return Err(ContentError::NameConflict);
        }
    }
    Ok(())
}

fn ordinary_directory(path: &Path) -> Result<bool, ContentError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && store::ordinary(&meta) => Ok(true),
        Ok(_) => Err(store::invalid(
            "content location is not an ordinary directory",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(ContentError::Io(error)),
    }
}

/// Directory listing used by inspection and reconciliation.
pub(crate) struct Listing {
    /// Exact name to size for ordinary regular files.
    pub(crate) exact: BTreeMap<String, u64>,
    /// Lowercase name to every exact spelling.
    pub(crate) lower: BTreeMap<String, Vec<String>>,
    pub(crate) notes: Vec<ContentNote>,
}

impl Listing {
    pub(crate) fn read(dir: &Path, subject: &str) -> Result<Self, ContentError> {
        Self::read_with_limit(dir, subject, None)
    }

    fn read_with_limit(
        dir: &Path,
        subject: &str,
        scan_limit: Option<usize>,
    ) -> Result<Self, ContentError> {
        let mut listing = Self {
            exact: BTreeMap::new(),
            lower: BTreeMap::new(),
            notes: Vec::new(),
        };
        if !ordinary_directory(dir)? {
            return Ok(listing);
        }
        for (index, item) in fs::read_dir(dir).map_err(ContentError::Io)?.enumerate() {
            if scan_limit.is_some_and(|limit| index == limit) {
                return Err(ContentError::LimitExceeded);
            }
            let item = item.map_err(ContentError::Io)?;
            let name = match item.file_name().into_string() {
                Ok(name) => name,
                Err(_) => {
                    listing.notes.push(note(
                        format!("{subject}/<non-UTF-8>"),
                        NoteReason::NonUtf8Name,
                    ));
                    continue;
                }
            };
            let meta = fs::symlink_metadata(item.path()).map_err(ContentError::Io)?;
            if !store::ordinary(&meta) {
                listing.notes.push(note(name, NoteReason::LinkedEntry));
                continue;
            }
            if !meta.is_file() {
                listing.notes.push(note(name, NoteReason::NotAFile));
                continue;
            }
            let lower = name.to_ascii_lowercase();
            if let Some(names) = listing.lower.get(&lower) {
                if names.iter().any(|existing| existing != &name) {
                    listing
                        .notes
                        .push(note(name.clone(), NoteReason::CaseAlias));
                }
            }
            listing.exact.insert(name.clone(), meta.len());
            listing.lower.entry(lower).or_default().push(name);
        }
        Ok(listing)
    }
}

/// Resolve one safe filename inside an existing instance.
pub(crate) fn content_file(
    instance: &Path,
    filename: &str,
) -> Result<(Option<PathBuf>, Option<PathBuf>), ContentError> {
    let mods = instance.join("game").join("mods");
    let disabled = instance.join("content-disabled");
    let in_mods = store::regular_file(&mods.join(filename))?;
    let in_disabled = store::regular_file(&disabled.join(filename))?;
    Ok((
        in_mods.then(|| mods.join(filename)),
        in_disabled.then(|| disabled.join(filename)),
    ))
}

/// Open a local source only after confirming it is an ordinary regular file.
pub(crate) fn open_local_source(source: &Path) -> Result<(File, u64), ContentError> {
    let name = source
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or(ContentError::InvalidFilename)?;
    if !name.to_ascii_lowercase().ends_with(".jar") {
        return Err(ContentError::UnsupportedKind);
    }
    let meta = fs::symlink_metadata(source).map_err(ContentError::Io)?;
    if !meta.is_file() || !store::ordinary(&meta) {
        return Err(ContentError::InvalidFilename);
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(ContentError::LimitExceeded);
    }
    let file = File::open(source).map_err(ContentError::Io)?;
    let opened = file.metadata().map_err(ContentError::Io)?;
    if !opened.is_file() || opened.len() != meta.len() {
        return Err(ContentError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            "local content changed while it was opened",
        )));
    }
    Ok((file, meta.len()))
}
