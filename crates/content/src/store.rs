use crate::{
    model::{INDEX_FILE, INDEX_NEXT},
    ContentError, ContentIndex, MAX_INDEX_BYTES,
};
use sha1::{Digest as Sha1DigestTrait, Sha1};
use sha2::{Digest as Sha512DigestTrait, Sha512};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

pub(crate) fn invalid(message: &'static str) -> ContentError {
    ContentError::Io(io::Error::new(io::ErrorKind::InvalidData, message))
}

/// Whether metadata describes an ordinary file or directory rather than a
/// symlink, junction or other reparse point.
pub(crate) fn ordinary(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}

pub(crate) fn optional_instance_dir(
    root: &Path,
    profile_id: Uuid,
) -> Result<Option<PathBuf>, ContentError> {
    let instances = root.join("instances-v1");
    let instance = instances.join(profile_id.to_string());
    for path in [&instances, &instance] {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_dir() && ordinary(&meta) => {}
            Ok(_) => return Err(ContentError::NoInstance),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(ContentError::Io(error)),
        }
    }
    Ok(Some(instance))
}

pub(crate) fn instance_dir(root: &Path, profile_id: Uuid) -> Result<PathBuf, ContentError> {
    optional_instance_dir(root, profile_id)?.ok_or(ContentError::NoInstance)
}

/// Take the same lease `prepare_instance_view` uses, when it exists.
///
/// A freshly imported pack has never prepared a private vanilla view and has no
/// `view.lock`. Inspection still succeeds read-only in that state; nothing can
/// be mutating the instance through Carbon because the lease file is absent.
pub(crate) fn shared_lease(instance: &Path) -> Result<Option<File>, ContentError> {
    let path = instance.join("view.lock");
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(ContentError::Io(error)),
    };
    if !meta.is_file() || !ordinary(&meta) {
        return Err(invalid("instance lease is not an ordinary file"));
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .map_err(ContentError::Io)?;
    file.try_lock_shared().map_err(|_| ContentError::Busy)?;
    Ok(Some(file))
}

/// Take the exclusive instance lease, creating it when the instance has never
/// prepared a private view.
pub(crate) fn exclusive_lease(instance: &Path) -> Result<File, ContentError> {
    let path = instance.join("view.lock");
    let missing = match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && ordinary(&meta) => false,
        Ok(_) => return Err(invalid("instance lease is not an ordinary file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
        Err(error) => return Err(ContentError::Io(error)),
    };
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    if missing {
        options.create_new(true);
    }
    let file = options.open(&path).map_err(ContentError::Io)?;
    file.try_lock().map_err(|_| ContentError::Busy)?;
    Ok(file)
}

pub(crate) fn ensure_dir(path: &Path) -> Result<(), ContentError> {
    #[cfg(unix)]
    let created = {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)
    };
    #[cfg(not(unix))]
    let created = fs::create_dir(path);
    match created {
        Ok(()) => sync_dir(
            path.parent()
                .ok_or_else(|| invalid("directory has no parent"))?,
        )?,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(ContentError::Io(error)),
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && ordinary(&meta) => Ok(()),
        Ok(_) => Err(invalid("content directory is not an ordinary directory")),
        Err(error) => Err(ContentError::Io(error)),
    }
}

pub(crate) fn sync_dir(path: &Path) -> Result<(), ContentError> {
    #[cfg(unix)]
    File::open(path)
        .and_then(|file| file.sync_all())
        .map_err(ContentError::Io)?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

pub(crate) fn regular_file(path: &Path) -> Result<bool, ContentError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && ordinary(&meta) => Ok(true),
        Ok(_) => Err(invalid("content file is not an ordinary file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(ContentError::Io(error)),
    }
}

/// Read and parse the sidecar, bounded to one MiB plus one byte.
pub(crate) fn read_index(instance: &Path) -> Result<Option<ContentIndex>, ContentError> {
    let path = instance.join(INDEX_FILE);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(ContentError::Io(error)),
    };
    if !meta.is_file() || !ordinary(&meta) {
        return Err(ContentError::IndexInvalid);
    }
    let mut bytes = Vec::new();
    File::open(&path)
        .and_then(|file| file.take(MAX_INDEX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(ContentError::Io)?;
    if bytes.len() as u64 > MAX_INDEX_BYTES {
        return Err(ContentError::IndexOversized);
    }
    Ok(Some(ContentIndex::parse(&bytes)?))
}

/// Publish the sidecar with write-next, fsync, rename and directory fsync.
pub(crate) fn publish_index(instance: &Path, index: &ContentIndex) -> Result<(), ContentError> {
    let bytes = index.to_bytes()?;
    let path = instance.join(INDEX_FILE);
    let next = instance.join(INDEX_NEXT);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && ordinary(&meta) => {}
        Ok(_) => return Err(ContentError::IndexInvalid),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(ContentError::Io(error)),
    }
    match fs::symlink_metadata(&next) {
        Ok(meta) if meta.is_file() && ordinary(&meta) => {
            fs::remove_file(&next).map_err(ContentError::Io)?;
        }
        Ok(_) => return Err(invalid("interrupted index write is not an ordinary file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(ContentError::Io(error)),
    }
    let mut file = File::create_new(&next).map_err(ContentError::Io)?;
    file.write_all(&bytes)
        .and_then(|_| file.sync_all())
        .map_err(ContentError::Io)?;
    drop(file);
    fs::rename(&next, &path).map_err(ContentError::Io)?;
    sync_dir(instance)
}

/// Hash one existing regular file with bounded streaming reads.
pub(crate) fn hash_file(path: &Path) -> Result<(u64, String, String), ContentError> {
    let mut file = File::open(path).map_err(ContentError::Io)?;
    let meta = file.metadata().map_err(ContentError::Io)?;
    if meta.len() > crate::MAX_FILE_BYTES {
        return Err(ContentError::LimitExceeded);
    }
    let mut sha1 = <Sha1 as Sha1DigestTrait>::new();
    let mut sha512 = <Sha512 as Sha512DigestTrait>::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = file.read(&mut buffer).map_err(ContentError::Io)?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > crate::MAX_FILE_BYTES {
            return Err(ContentError::LimitExceeded);
        }
        Sha1DigestTrait::update(&mut sha1, &buffer[..read]);
        Sha512DigestTrait::update(&mut sha512, &buffer[..read]);
    }
    Ok((
        total,
        hex::encode(&Sha1DigestTrait::finalize(sha1)[..]),
        hex::encode(&Sha512DigestTrait::finalize(sha512)[..]),
    ))
}

/// Copy bounded input while hashing it, for a newly created destination.
pub(crate) fn copy_and_hash(
    input: &mut impl Read,
    output: &mut impl Write,
) -> Result<(u64, String, String), ContentError> {
    let mut sha1 = <Sha1 as Sha1DigestTrait>::new();
    let mut sha512 = <Sha512 as Sha512DigestTrait>::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = input.read(&mut buffer).map_err(ContentError::Io)?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > crate::MAX_FILE_BYTES {
            return Err(ContentError::LimitExceeded);
        }
        Sha1DigestTrait::update(&mut sha1, &buffer[..read]);
        Sha512DigestTrait::update(&mut sha512, &buffer[..read]);
        output
            .write_all(&buffer[..read])
            .map_err(ContentError::Io)?;
    }
    Ok((
        total,
        hex::encode(&Sha1DigestTrait::finalize(sha1)[..]),
        hex::encode(&Sha512DigestTrait::finalize(sha512)[..]),
    ))
}

pub(crate) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}
