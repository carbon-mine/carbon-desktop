//! Publication of a migrated instance through the shared import journal.
//!
//! A migration reads a user-selected launcher instance and writes a new Carbon
//! instance. The source is untrusted input and is never modified: every copied
//! destination is validated as an instance path, and the whole source subtree is
//! hashed before and after the copy so a source that changes mid-publication is
//! refused instead of being published half-old and half-new.
use crate::{create_instance, NewProfile, Profile};
use carbon_compat::paths::{register_path, valid_path};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

/// Largest number of source entries one migration walk may visit.
pub const MAX_MIGRATION_ENTRIES: usize = 65_536;

/// One source directory copied into the new instance's `game` directory.
///
/// `source` is relative to the migration source root (for example
/// `minecraft/mods`); `destination` is relative to `instances-v1/<new-id>/game`
/// (for example `mods`). Both are `/`-separated and are validated again when the
/// migration is published.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MigrationTree {
    pub source: String,
    pub destination: String,
}

const UNAVAILABLE: &str = "The migration source is unavailable.";
const NOT_A_DIRECTORY: &str = "The migration source is not a directory.";
const LINKED: &str = "Migration refuses a linked source entry.";
const UNSUPPORTED_ENTRY: &str =
    "The migration source contains an entry that is not a regular file or directory.";
const TOO_LARGE: &str = "The migration source exceeds the supported entry limit.";
const NOT_UTF8: &str = "The migration source contains a path that is not valid UTF-8.";
const UNSAFE_DESTINATION: &str = "The migration destination is not a safe instance path.";
const CHANGED: &str =
    "The migration source changed while it was being copied. Nothing was published; try again.";
const CHANGED_SINCE_REVIEW: &str =
    "The migration source changed since it was reviewed. Nothing was published; review it again.";
const MISSING_SELECTED: &str =
    "The migration source is missing a selected directory. Nothing was published; review it again.";
const EMPTY_SELECTED: &str =
    "The migration source selected directory contains no files. Nothing was published; review it again.";

/// Publish one migrated instance and return its saved profile.
///
/// `reviewed_digest` is [`source_digest`] of `source` taken when the preview
/// that the player confirmed was shown. Publication refuses when the source no
/// longer matches it, so a file added, removed or changed after review is never
/// copied silently. Every selected tree must also still exist and contain at
/// least one file; a missing or empty one refuses before staging instead of
/// publishing a smaller instance.
///
/// A fresh version-4 identity is always allocated: any identity carried by
/// `record` is ignored, so a source identity can never be adopted. Content is
/// copied under the bounded staging directory and renamed by the shared import
/// journal, so an interruption reopens as the previous complete library or as
/// the completed instance.
pub fn publish_migration(
    root: &Path,
    record: NewProfile,
    source: &Path,
    trees: &[MigrationTree],
    reviewed_digest: &str,
) -> Result<Profile, String> {
    publish_migration_with(root, record, source, trees, reviewed_digest, |_| Ok(()))
}

/// Publication with one in-crate observation point between the copy and the
/// final source hash. Tests use it to simulate a changed source or a process
/// interruption; production callers use [`publish_migration`].
pub(crate) fn publish_migration_with(
    root: &Path,
    mut record: NewProfile,
    source: &Path,
    trees: &[MigrationTree],
    reviewed_digest: &str,
    after_copy: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<Profile, String> {
    let mut destinations = BTreeMap::new();
    let mut files = Vec::new();
    let mut entries = 0;
    for tree in trees {
        collect_tree(source, tree, &mut destinations, &mut files, &mut entries)?;
    }

    // The digest is taken now but compared with the review-time value, so it
    // binds this publication to the inventory the player saw. The same value is
    // the baseline for the mid-copy check below.
    let before = source_digest(source)?;
    if before != reviewed_digest {
        return Err(CHANGED_SINCE_REVIEW.into());
    }

    // The migration always owns the identity it publishes.
    record.id = None;
    create_instance(root, record, |stage| {
        let game = stage.join("game");
        fs::create_dir_all(&game)
            .map_err(|_| "Could not create the migrated instance directory.".to_string())?;
        for (file, destination) in &files {
            let target = game.join(join_relative(destination));
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)
                    .map_err(|_| "Could not create a migrated content directory.".to_string())?;
            }
            fs::copy(file, &target).map_err(|_| {
                "Could not copy one selected file from the migration source.".to_string()
            })?;
        }
        after_copy(&game)?;
        if source_digest(source)? != before {
            return Err(CHANGED.into());
        }
        Ok(())
    })
}

/// SHA-256 of the complete source subtree, rendered as lowercase hex.
///
/// Directory names, file names, lengths and file bytes are all hashed in sorted
/// order, so a rename, an added file or a changed byte produces a different
/// digest. Links and special entries are refused rather than followed.
pub fn source_digest(root: &Path) -> Result<String, String> {
    let metadata = fs::symlink_metadata(root).map_err(|_| UNAVAILABLE.to_string())?;
    if is_link(&metadata) {
        return Err(LINKED.into());
    }
    if !metadata.is_dir() {
        return Err(NOT_A_DIRECTORY.into());
    }
    let mut entries = Vec::new();
    collect_entries(root, Path::new(""), &mut entries)?;
    entries.sort();

    let mut hasher = Sha256::new();
    for relative in entries {
        let absolute = root.join(&relative);
        let metadata = fs::symlink_metadata(&absolute).map_err(|_| UNAVAILABLE.to_string())?;
        hasher.update(path_bytes(&relative));
        hasher.update([0]);
        if metadata.is_dir() {
            hasher.update(b"d");
        } else if metadata.is_file() {
            hasher.update(b"f");
            hasher.update(metadata.len().to_le_bytes());
            let mut file = File::open(&absolute).map_err(|_| UNAVAILABLE.to_string())?;
            let mut buffer = [0u8; 64 * 1024];
            loop {
                let read = file
                    .read(&mut buffer)
                    .map_err(|_| UNAVAILABLE.to_string())?;
                if read == 0 {
                    break;
                }
                hasher.update(&buffer[..read]);
            }
        } else {
            return Err(UNSUPPORTED_ENTRY.into());
        }
        hasher.update([0xff]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn collect_entries(
    directory: &Path,
    relative: &Path,
    entries: &mut Vec<PathBuf>,
) -> Result<(), String> {
    for name in sorted_names(directory)? {
        let child = directory.join(&name);
        let child_relative = relative.join(&name);
        let metadata = fs::symlink_metadata(&child).map_err(|_| UNAVAILABLE.to_string())?;
        if is_link(&metadata) {
            return Err(LINKED.into());
        }
        if entries.len() >= MAX_MIGRATION_ENTRIES {
            return Err(TOO_LARGE.into());
        }
        entries.push(child_relative.clone());
        if metadata.is_dir() {
            collect_entries(&child, &child_relative, entries)?;
        }
    }
    Ok(())
}

fn collect_tree(
    source_root: &Path,
    tree: &MigrationTree,
    destinations: &mut BTreeMap<String, (String, bool)>,
    files: &mut Vec<(PathBuf, String)>,
    entries: &mut usize,
) -> Result<(), String> {
    if !valid_path(&tree.source) || !valid_path(&tree.destination) {
        return Err(UNSAFE_DESTINATION.into());
    }
    let root = source_root.join(join_relative(&tree.source));
    let metadata = match fs::symlink_metadata(&root) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(MISSING_SELECTED.into());
        }
        Err(_) => return Err(UNAVAILABLE.into()),
    };
    if is_link(&metadata) {
        return Err(LINKED.into());
    }
    if !metadata.is_dir() {
        return Err(NOT_A_DIRECTORY.into());
    }
    if !valid_path(&tree.destination) {
        return Err(UNSAFE_DESTINATION.into());
    }
    // An empty selected directory would be reported as selected and then
    // silently omitted from the published instance, so refuse it instead.
    let collected = files.len();
    collect_files(
        &root,
        Path::new(""),
        &tree.destination,
        destinations,
        files,
        entries,
    )?;
    if files.len() == collected {
        return Err(EMPTY_SELECTED.into());
    }
    Ok(())
}

fn collect_files(
    directory: &Path,
    relative: &Path,
    destination_root: &str,
    destinations: &mut BTreeMap<String, (String, bool)>,
    files: &mut Vec<(PathBuf, String)>,
    entries: &mut usize,
) -> Result<(), String> {
    for name in sorted_names(directory)? {
        let child = directory.join(&name);
        let child_relative = relative.join(&name);
        let metadata = fs::symlink_metadata(&child).map_err(|_| UNAVAILABLE.to_string())?;
        if is_link(&metadata) {
            return Err(LINKED.into());
        }
        if *entries >= MAX_MIGRATION_ENTRIES {
            return Err(TOO_LARGE.into());
        }
        *entries += 1;
        if metadata.is_dir() {
            collect_files(
                &child,
                &child_relative,
                destination_root,
                destinations,
                files,
                entries,
            )?;
        } else if metadata.is_file() {
            let destination = format!("{destination_root}/{}", slash_path(&child_relative)?);
            if !valid_path(&destination) {
                return Err(UNSAFE_DESTINATION.into());
            }
            register_path(destinations, &destination)?;
            files.push((child, destination));
        } else {
            return Err(UNSUPPORTED_ENTRY.into());
        }
    }
    Ok(())
}

fn sorted_names(directory: &Path) -> Result<Vec<OsString>, String> {
    let mut names = fs::read_dir(directory)
        .map_err(|_| UNAVAILABLE.to_string())?
        .map(|entry| {
            entry
                .map(|entry| entry.file_name())
                .map_err(|_| UNAVAILABLE.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    names.sort();
    Ok(names)
}

fn slash_path(relative: &Path) -> Result<String, String> {
    let mut value = String::new();
    for component in relative.components() {
        let part = component.as_os_str().to_str().ok_or(NOT_UTF8)?;
        if !value.is_empty() {
            value.push('/');
        }
        value.push_str(part);
    }
    Ok(value)
}

fn join_relative(value: &str) -> PathBuf {
    let mut path = PathBuf::new();
    for part in value.split('/') {
        path.push(part);
    }
    path
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn path_bytes(path: &Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        path.as_os_str()
            .encode_wide()
            .flat_map(|unit| unit.to_le_bytes())
            .collect()
    }
}
