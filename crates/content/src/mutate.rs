use crate::{
    inspect::{content_file, open_local_source, reconcile, snapshot, Listing},
    model::{ContentEntry, ContentIndex, ContentSource},
    store, ContentError, ContentSnapshot,
};
use carbon_compat::{is_safe_path_component, ContentKind, Sha1Digest, Sha512Digest};
use serde::Serialize;
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::Path,
};
use uuid::Uuid;

/// Add one local `.jar` from outside the instance into `game/mods` and record
/// it as enabled with a `Local` source.
///
/// The destination is created exclusively and hashed while it is copied, so a
/// failed or oversized source leaves no file and no record. `expected_generation`
/// is the generation the caller read; a different stored generation is refused
/// as [`ContentError::Stale`].
pub fn add_local(
    root: &Path,
    profile_id: Uuid,
    expected_generation: u64,
    source: &Path,
) -> Result<ContentSnapshot, ContentError> {
    let filename = source
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or(ContentError::InvalidFilename)?;
    safe_name(filename)?;
    let instance = store::instance_dir(root, profile_id)?;
    let _lease = store::exclusive_lease(&instance)?;
    let mut index = store::read_index(&instance)?.unwrap_or_else(ContentIndex::empty);
    if index.generation() != expected_generation {
        return Err(ContentError::Stale);
    }
    if index
        .entries()
        .iter()
        .any(|entry| entry.filename().eq_ignore_ascii_case(filename))
    {
        return Err(ContentError::NameConflict);
    }

    let mods = instance.join("game").join("mods");
    let disabled = instance.join("content-disabled");
    let lower = filename.to_ascii_lowercase();
    for dir in [&mods, &disabled] {
        let listing = Listing::read(dir, "content")?;
        if listing.lower.contains_key(&lower) {
            return Err(ContentError::NameConflict);
        }
    }

    let (mut input, declared) = open_local_source(source)?;
    store::ensure_dir(&instance.join("game"))?;
    store::ensure_dir(&mods)?;
    let destination = mods.join(filename);
    let mut output = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&destination)
    {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(ContentError::NameConflict);
        }
        Err(error) => return Err(ContentError::Io(error)),
    };
    let copied = store::copy_and_hash(&mut input, &mut output);
    drop(output);
    let (size, sha1, sha512) = match copied {
        Ok(values) => values,
        Err(error) => {
            remove_partial(&destination, &mods);
            return Err(error);
        }
    };
    if size != declared {
        remove_partial(&destination, &mods);
        return Err(ContentError::SizeMismatch);
    }
    if let Err(error) = store::sync_dir(&mods) {
        remove_partial(&destination, &mods);
        return Err(error);
    }
    let sha1 = Sha1Digest::parse(&sha1).map_err(|_| ContentError::IndexInvalid)?;
    let sha512 = Sha512Digest::parse(&sha512).map_err(|_| ContentError::IndexInvalid)?;
    index.entries.push(ContentEntry {
        filename: filename.to_owned(),
        kind: ContentKind::Mod,
        size,
        sha1,
        sha512,
        source: ContentSource::Local,
        enabled: true,
        pinned_at: None,
        installed_at: store::now_unix(),
    });
    index.generation = index
        .generation
        .checked_add(1)
        .ok_or(ContentError::LimitExceeded)?;
    if let Err(error) = store::publish_index(&instance, &index) {
        let published = store::read_index(&instance)
            .ok()
            .flatten()
            .is_some_and(|current| current.find(filename).is_some());
        if !published {
            remove_partial(&destination, &mods);
        }
        return Err(error);
    }
    snapshot(&instance, profile_id, Some(&index))
}

/// Move a mod between `game/mods` and `content-disabled`.
///
/// The file is re-digested before the rename. Repeating the same state is a
/// no-op that returns the current snapshot without bumping the generation.
pub fn set_enabled(
    root: &Path,
    profile_id: Uuid,
    expected_generation: u64,
    filename: &str,
    enabled: bool,
) -> Result<ContentSnapshot, ContentError> {
    safe_name(filename)?;
    let instance = store::instance_dir(root, profile_id)?;
    let _lease = store::exclusive_lease(&instance)?;
    let mut index = store::read_index(&instance)?.ok_or(ContentError::IndexMissing)?;
    if index.generation() != expected_generation {
        return Err(ContentError::Stale);
    }
    reconcile(&instance, &index)?;
    let Some(position) = index
        .entries
        .iter()
        .position(|entry| entry.filename == filename)
    else {
        return Err(ContentError::MissingFile);
    };
    let (was_enabled, expected_size, expected_sha1, expected_sha512, kind) = {
        let entry = &index.entries[position];
        (
            entry.enabled,
            entry.size,
            entry.sha1.clone(),
            entry.sha512.clone(),
            entry.kind,
        )
    };
    if kind != ContentKind::Mod {
        return Err(ContentError::UnsupportedKind);
    }
    if was_enabled == enabled {
        return snapshot(&instance, profile_id, Some(&index));
    }
    let mods = instance.join("game").join("mods");
    let disabled = instance.join("content-disabled");
    let (in_mods, in_disabled) = content_file(&instance, filename)?;
    let source = if was_enabled { in_mods } else { in_disabled };
    let source = source.ok_or(ContentError::MissingFile)?;
    let source_dir = if was_enabled {
        mods.clone()
    } else {
        disabled.clone()
    };
    let target_dir = if was_enabled { &disabled } else { &mods };
    let target = target_dir.join(filename);
    if expected_size != fs::metadata(&source).map_err(ContentError::Io)?.len() {
        return Err(ContentError::SizeMismatch);
    }
    let (size, sha1, sha512) = store::hash_file(&source)?;
    if size != expected_size {
        return Err(ContentError::SizeMismatch);
    }
    if sha1 != expected_sha1.as_str() || sha512 != expected_sha512.as_str() {
        return Err(ContentError::DigestMismatch);
    }
    store::ensure_dir(target_dir)?;
    match fs::symlink_metadata(&target) {
        Ok(_) => return Err(ContentError::NameConflict),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(ContentError::Io(error)),
    }
    fs::rename(&source, &target).map_err(ContentError::Io)?;
    store::sync_dir(&source_dir)?;
    store::sync_dir(target_dir)?;
    index.entries[position].enabled = enabled;
    index.generation = index
        .generation
        .checked_add(1)
        .ok_or(ContentError::LimitExceeded)?;
    store::publish_index(&instance, &index)?;
    snapshot(&instance, profile_id, Some(&index))
}

/// Remove a managed mod without deleting its bytes.
///
/// The file is renamed into `removed/<batch>/` with a manifest before the
/// record is dropped. A missing file still drops the record; a name that exists
/// without a record is refused as untracked; an unmanaged kind is refused.
pub fn remove(
    root: &Path,
    profile_id: Uuid,
    expected_generation: u64,
    filename: &str,
) -> Result<ContentSnapshot, ContentError> {
    safe_name(filename)?;
    let instance = store::instance_dir(root, profile_id)?;
    let _lease = store::exclusive_lease(&instance)?;
    let mut index = store::read_index(&instance)?.ok_or(ContentError::IndexMissing)?;
    if index.generation() != expected_generation {
        return Err(ContentError::Stale);
    }
    reconcile(&instance, &index)?;
    let Some(position) = index
        .entries
        .iter()
        .position(|entry| entry.filename == filename)
    else {
        let (in_mods, in_disabled) = content_file(&instance, filename)?;
        if in_mods.is_some() || in_disabled.is_some() {
            return Err(ContentError::Untracked);
        }
        return snapshot(&instance, profile_id, Some(&index));
    };
    let entry = index.entries[position].clone();
    if entry.pinned_at.is_some() {
        return Err(ContentError::Pinned);
    }
    if entry.kind != ContentKind::Mod {
        return Err(ContentError::UnsupportedKind);
    }
    let (in_mods, in_disabled) = content_file(&instance, filename)?;
    let (source, source_dir) = match (in_mods, in_disabled) {
        (Some(_), Some(_)) => return Err(ContentError::NameConflict),
        (Some(source), None) => (Some(source), instance.join("game").join("mods")),
        (None, Some(source)) => (Some(source), instance.join("content-disabled")),
        (None, None) => (None, instance.join("game").join("mods")),
    };
    if let Some(source) = source {
        let removed = instance.join("removed");
        store::ensure_dir(&removed)?;
        let batch = removed.join(Uuid::new_v4().to_string());
        store::ensure_dir(&batch)?;
        write_manifest(&batch, &entry)?;
        let target = batch.join(filename);
        match fs::symlink_metadata(&target) {
            Ok(_) => return Err(ContentError::NameConflict),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(ContentError::Io(error)),
        }
        fs::rename(&source, &target).map_err(ContentError::Io)?;
        store::sync_dir(&source_dir)?;
        store::sync_dir(&batch)?;
        store::sync_dir(&removed)?;
    }
    index.entries.remove(position);
    index.generation = index
        .generation
        .checked_add(1)
        .ok_or(ContentError::LimitExceeded)?;
    store::publish_index(&instance, &index)?;
    snapshot(&instance, profile_id, Some(&index))
}

fn safe_name(filename: &str) -> Result<(), ContentError> {
    if !is_safe_path_component(filename) || !filename.to_ascii_lowercase().ends_with(".jar") {
        return Err(ContentError::InvalidFilename);
    }
    Ok(())
}

fn remove_partial(path: &Path, dir: &Path) {
    let _ = fs::remove_file(path);
    let _ = store::sync_dir(dir);
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Manifest<'a> {
    format: u32,
    filename: &'a str,
    size: u64,
    sha1: &'a str,
    sha512: &'a str,
    source: &'a ContentSource,
    removed_at: u64,
}

fn write_manifest(batch: &Path, entry: &ContentEntry) -> Result<(), ContentError> {
    let manifest = Manifest {
        format: 1,
        filename: entry.filename(),
        size: entry.size(),
        sha1: entry.sha1().as_str(),
        sha512: entry.sha512().as_str(),
        source: entry.source(),
        removed_at: store::now_unix(),
    };
    let bytes = serde_json::to_vec(&manifest).map_err(|_| ContentError::IndexInvalid)?;
    if bytes.len() as u64 > 64 * 1024 {
        return Err(ContentError::LimitExceeded);
    }
    let path = batch.join("manifest.json");
    let mut file = File::create_new(&path).map_err(ContentError::Io)?;
    file.write_all(&bytes)
        .and_then(|_| file.sync_all())
        .map_err(ContentError::Io)?;
    store::sync_dir(batch)
}
