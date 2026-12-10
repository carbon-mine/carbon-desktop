// SPDX-License-Identifier: MPL-2.0
//! First publication of the private version-1 profile index. Both profile
//! storage and lifecycle admission use the same missing-index predicate and
//! file publication protocol. Existing records stay with the profile service.
use std::{
    fs::{self, File, Metadata, OpenOptions, TryLockError},
    io::{self, Write},
    path::Path,
};

pub const MAX_INDEX_BYTES: u64 = 4 * 1024 * 1024;
pub const INDEX: &str = "profiles.json";
pub const NEXT: &str = "profiles.next";
pub const LOCK: &str = "profiles.lock";
const EMPTY_INDEX: &[u8] = br#"{"version":1,"profiles":[]}"#;

pub fn ordinary(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}

pub fn regular_file(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(m) if ordinary(&m) && m.is_file() => Ok(true),
        Ok(_) => {
            Err("Expected a regular profile file. Links and special files are refused.".into())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("Could not inspect the personal profile library.".into()),
    }
}

pub fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    return File::open(path)?.sync_all();
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

/// Publish a private sidecar under the caller's profile-writer lock. Callers
/// use schema names such as `profiles.json` or a UUID-scoped targets sidecar.
pub fn publish(dir: &Path, index_name: &str, next_name: &str, bytes: &[u8]) -> Result<(), String> {
    let stem = index_name.strip_suffix(".json").unwrap_or_default();
    if stem.is_empty()
        || !stem
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        || next_name.strip_suffix(".next") != Some(stem)
    {
        return Err("Invalid personal library document name.".into());
    }
    if bytes.len() as u64 > MAX_INDEX_BYTES {
        return Err("The personal library is too large to save this change.".into());
    }
    let index = dir.join(index_name);
    regular_file(&index)?;
    let next = dir.join(next_name);
    if regular_file(&next)? {
        fs::remove_file(&next).map_err(|_| "Could not release the interrupted profile write.")?;
    }
    let mut file = File::create_new(&next).map_err(|_| "Could not stage personal profiles.")?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|_| {
            "Could not finish writing personal profiles. The previous index remains active."
        })?;
    drop(file);
    fs::rename(next, index)
        .map_err(|_| "Could not publish personal profiles. Reload before retrying.")?;
    sync_directory(dir)
        .map_err(|_| "The profile index was replaced but durability could not be confirmed. Reload before retrying.".into())
}

/// Open the shared profile-writer lock without truncating it or following its leaf.
pub fn open_writer(dir: &Path) -> Result<File, String> {
    let path = dir.join(LOCK);
    regular_file(&path)?;
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000);
    }
    let file = options
        .open(path)
        .map_err(|_| "Could not open the personal library lock.")?;
    let meta = file
        .metadata()
        .map_err(|_| "Could not inspect the personal library lock.")?;
    if !ordinary(&meta) || !meta.is_file() {
        return Err("Expected a regular personal library lock.".into());
    }
    Ok(file)
}

/// The caller holds the profile writer lock. Refuse every previously
/// initialized or unexplained missing index. No lifecycle-file exception.
pub fn seed_missing_index(dir: &Path) -> Result<(), String> {
    check_missing_index(dir)?;
    publish(dir, INDEX, NEXT, EMPTY_INDEX)
}

fn check_missing_index(dir: &Path) -> Result<(), String> {
    if regular_file(&dir.join("initialized"))? {
        return Err("The personal profile index is missing. Restore it from a backup.".into());
    }
    for entry in fs::read_dir(dir).map_err(|_| "Could not inspect the personal directory.")? {
        let name = entry
            .map_err(|_| "Could not inspect personal directory contents.")?
            .file_name();
        if name != LOCK && name != NEXT {
            return Err(
                "Missing profile index beside existing data. Preserve the directory.".into(),
            );
        }
    }
    Ok(())
}

pub enum AdmissionError {
    Busy,
    Unavailable,
}

/// Called before the first lifecycle lock is published, outside its guard.
/// The optional nonblocking profile lock is released before lifecycle acquisition.
pub fn prepare_for_lifecycle(dir: &Path) -> Result<(), AdmissionError> {
    let index = dir.join(INDEX);
    if regular_file(&index).map_err(|_| AdmissionError::Unavailable)? {
        return Ok(());
    }
    // With no existing writer lock, refuse unexplained data before adding a
    // coordination file. A concurrently starting profile writer creates that
    // lock first; recheck its existence before reporting a stale observation.
    if !regular_file(&dir.join(LOCK)).map_err(|_| AdmissionError::Unavailable)?
        && check_missing_index(dir).is_err()
        && !regular_file(&dir.join(LOCK)).map_err(|_| AdmissionError::Unavailable)?
    {
        return Err(AdmissionError::Unavailable);
    }
    let lock = open_writer(dir).map_err(|_| AdmissionError::Unavailable)?;
    lock.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => AdmissionError::Busy,
        TryLockError::Error(_) => AdmissionError::Unavailable,
    })?;
    if !regular_file(&index).map_err(|_| AdmissionError::Unavailable)? {
        // Leave recovery of a pre-existing profile publication to its owner.
        if regular_file(&dir.join(NEXT)).map_err(|_| AdmissionError::Unavailable)? {
            return Err(AdmissionError::Unavailable);
        }
        seed_missing_index(dir).map_err(|_| AdmissionError::Unavailable)?;
    }
    // A fork may retain the underlying file description after this handle
    // closes. Finish the writer handoff before acquiring the lifecycle guard.
    lock.unlock().map_err(|_| AdmissionError::Unavailable)
}
