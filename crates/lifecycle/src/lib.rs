// SPDX-License-Identifier: MPL-2.0
//! The app-owned cooperative lock shared by instance lifecycle mutations
//! (archive, restore, remove, clone) and the content/sample leases they must
//! exclude.
//!
//! The lock lives at `personal/lifecycle.lock`, never follows a link or reparse
//! point, and refuses anything that is not an ordinary regular file. Every
//! existing component of the root path is inspected first, so a linked or
//! reparse-point root cannot redirect the lock outside the library. A caller
//! that holds the shared guard is advertising activity on the library; a
//! caller that holds the exclusive guard is performing a lifecycle mutation.
//! Both acquisitions are non-blocking: contention is reported as
//! [`LifecycleError::Busy`] so callers can fail closed without waiting.
//!
//! The exclusive acquisition creates the file when the library has not created
//! it yet, matching "created at library init". Shared acquisition never creates
//! it: a missing lock is a library that has not been initialized and is
//! refused rather than manufactured.

pub mod reservation;
pub mod world_writer;

use std::{
    fs::{self, File, Metadata, OpenOptions, TryLockError},
    io,
    path::Path,
};

const PERSONAL: &str = "personal";
const LOCK: &str = "lifecycle.lock";

/// Why the lifecycle lock could not be acquired.
#[derive(Debug)]
pub enum LifecycleError {
    /// Another lifecycle writer or an active lease holds the lock. Callers
    /// fail closed without waiting or writing.
    Busy,
    /// The lock is missing where it must already exist, or the path is a link,
    /// reparse point or special file.
    Unavailable,
    /// The lock path could not be inspected or opened.
    Io(io::Error),
}

impl std::fmt::Display for LifecycleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Busy => "An instance operation is already running.",
            Self::Unavailable => {
                "The instance library is not initialized for lifecycle operations."
            }
            Self::Io(_) => "Could not access the instance lifecycle lock.",
        })
    }
}

impl std::error::Error for LifecycleError {}

/// A held lifecycle lock. Dropping it releases the OS lock. The guard carries
/// no path and is safe to keep for the whole transaction it protects.
#[derive(Debug)]
pub struct LifecycleLock {
    _file: File,
    #[cfg(unix)]
    owner_process: u32,
}

#[cfg(unix)]
impl Drop for LifecycleLock {
    fn drop(&mut self) {
        // A concurrently forked child can reference this open description until
        // exec. Only the process that acquired it may end the owner's lease.
        if self.owner_process == std::process::id() {
            let _ = self._file.unlock();
        }
    }
}

/// Hold the lifecycle lock exclusively for the duration of a mutation.
///
/// On a fresh library, publishes the empty profile index under the profile
/// writer lock before creating `personal/lifecycle.lock`. A missing index in
/// an initialized or unexplained directory is refused. Links, reparse points
/// and special files fail closed. Contention reports [`LifecycleError::Busy`].
pub fn try_exclusive(root: &Path) -> Result<LifecycleLock, LifecycleError> {
    ordinary_root(root)?;
    let personal = root.join(PERSONAL);
    if !ordinary_directory(&personal)? {
        create_personal(&personal)?;
        if !ordinary_directory(&personal)? {
            return Err(LifecycleError::Unavailable);
        }
    }
    carbon_profile_bootstrap::prepare_for_lifecycle(&personal).map_err(|error| match error {
        carbon_profile_bootstrap::AdmissionError::Busy => LifecycleError::Busy,
        carbon_profile_bootstrap::AdmissionError::Unavailable => LifecycleError::Unavailable,
    })?;
    let file = open_lock(&personal.join(LOCK), true)?;
    lock(file, false)
}

/// Hold the lifecycle lock shared while reading content or running a sample.
///
/// The library must already have created the lock, so a missing, linked or
/// special path fails closed instead of being manufactured. Any exclusive
/// holder reports [`LifecycleError::Busy`].
pub fn try_shared(root: &Path) -> Result<LifecycleLock, LifecycleError> {
    ordinary_root(root)?;
    let personal = root.join(PERSONAL);
    if !ordinary_directory(&personal)? {
        return Err(LifecycleError::Unavailable);
    }
    let file = open_lock(&personal.join(LOCK), false)?;
    lock(file, true)
}

fn lock(file: File, shared: bool) -> Result<LifecycleLock, LifecycleError> {
    let acquired = if shared {
        file.try_lock_shared()
    } else {
        file.try_lock()
    };
    acquired.map_err(|error| match error {
        TryLockError::WouldBlock => LifecycleError::Busy,
        TryLockError::Error(error) => LifecycleError::Io(error),
    })?;
    Ok(LifecycleLock {
        _file: file,
        #[cfg(unix)]
        owner_process: std::process::id(),
    })
}

fn ordinary(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.file_type().is_symlink()
}

fn ordinary_file(meta: &Metadata) -> bool {
    ordinary(meta) && meta.is_file()
}

fn ordinary_directory(path: &Path) -> Result<bool, LifecycleError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && ordinary(&meta) => Ok(true),
        Ok(_) => Err(LifecycleError::Unavailable),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(LifecycleError::Io(error)),
    }
}

/// Refuse a root whose existing components are not ordinary directories.
///
/// Inspecting only `root/personal` would miss a linked component above it:
/// creating the lock would then write through the link into an unrelated
/// directory. Ancestors are checked with `symlink_metadata`, so a symlink or
/// reparse point is refused without following it. A missing component is not
/// an error here; the concrete creation failure is reported by the caller. The
/// `NotADirectory` case covers a regular file occupying an ancestor on Unix,
/// where the operating system cannot host a library below it.
fn ordinary_root(root: &Path) -> Result<(), LifecycleError> {
    for ancestor in root.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        match fs::symlink_metadata(ancestor) {
            Ok(meta) if meta.is_dir() && ordinary(&meta) => {}
            Ok(_) => return Err(LifecycleError::Unavailable),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) if error.kind() == io::ErrorKind::NotADirectory => {
                return Err(LifecycleError::Unavailable)
            }
            Err(error) => return Err(LifecycleError::Io(error)),
        }
    }
    Ok(())
}

fn create_personal(path: &Path) -> Result<(), LifecycleError> {
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        builder
    };
    #[cfg(not(unix))]
    let builder = fs::DirBuilder::new();
    match builder.create(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(LifecycleError::Io(error)),
    }
}

fn open_lock(path: &Path, may_create: bool) -> Result<File, LifecycleError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if ordinary_file(&meta) => {}
        Ok(_) => return Err(LifecycleError::Unavailable),
        Err(error) if error.kind() == io::ErrorKind::NotFound && may_create => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(LifecycleError::Unavailable)
        }
        Err(error) => return Err(LifecycleError::Io(error)),
    }

    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .create(may_create)
        .truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .mode(0o600);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options.open(path).map_err(LifecycleError::Io)?;
    let meta = file.metadata().map_err(LifecycleError::Io)?;
    if !ordinary_file(&meta) {
        return Err(LifecycleError::Unavailable);
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn lock_path(root: &Path) -> PathBuf {
        root.join(PERSONAL).join(LOCK)
    }

    /// A host temp path can enter through an alias, such as `/var` on macOS.
    /// Start synthetic roots in the named directory without relaxing the
    /// component checks these tests exercise.
    fn fixture_root() -> tempfile::TempDir {
        let parent = std::env::temp_dir().canonicalize().unwrap();
        tempfile::tempdir_in(parent).unwrap()
    }

    #[test]
    fn exclusive_creates_an_ordinary_lock_and_excludes_everyone() {
        let root = fixture_root();
        let guard = try_exclusive(root.path()).unwrap();
        assert!(root.path().join(PERSONAL).is_dir());
        assert!(lock_path(root.path()).is_file());
        assert!(matches!(
            try_exclusive(root.path()),
            Err(LifecycleError::Busy)
        ));
        assert!(matches!(try_shared(root.path()), Err(LifecycleError::Busy)));
        drop(guard);
        assert!(try_shared(root.path()).is_ok());
    }

    #[test]
    fn shared_readers_coexist_and_exclude_a_writer() {
        let root = fixture_root();
        drop(try_exclusive(root.path()).unwrap());
        let first = try_shared(root.path()).unwrap();
        let second = try_shared(root.path()).unwrap();
        assert!(matches!(
            try_exclusive(root.path()),
            Err(LifecycleError::Busy)
        ));
        drop(first);
        drop(second);
        assert!(try_exclusive(root.path()).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn guard_release_does_not_wait_for_an_inherited_open_description() {
        let root = fixture_root();
        let writer = try_exclusive(root.path()).unwrap();
        let inherited = writer._file.try_clone().unwrap();
        // A copied guard in a different process may close its descriptor but
        // must not explicitly unlock the original process's description.
        drop(LifecycleLock {
            _file: inherited.try_clone().unwrap(),
            owner_process: std::process::id().wrapping_add(1),
        });
        assert!(matches!(try_shared(root.path()), Err(LifecycleError::Busy)));
        drop(writer);
        let first = try_shared(root.path()).unwrap();
        let second = try_shared(root.path()).unwrap();
        let inherited_reader = first._file.try_clone().unwrap();
        drop(first);
        // The independent second reader still owns its own open description.
        assert!(matches!(
            try_exclusive(root.path()),
            Err(LifecycleError::Busy)
        ));
        drop(second);
        let _new_owner = try_exclusive(root.path()).unwrap();
        drop((inherited, inherited_reader));
    }

    #[test]
    fn shared_acquisition_never_manufactures_an_absent_library() {
        let root = fixture_root();
        assert!(matches!(
            try_shared(root.path()),
            Err(LifecycleError::Unavailable)
        ));
        assert!(!root.path().join(PERSONAL).exists());
    }

    #[test]
    fn a_directory_at_the_lock_path_is_refused() {
        let root = fixture_root();
        fs::create_dir_all(lock_path(root.path())).unwrap();
        assert!(matches!(
            try_exclusive(root.path()),
            Err(LifecycleError::Unavailable)
        ));
        assert!(matches!(
            try_shared(root.path()),
            Err(LifecycleError::Unavailable)
        ));
    }

    #[test]
    fn a_file_at_the_root_path_is_refused() {
        let base = fixture_root();
        let file = base.path().join("root-file");
        fs::write(&file, b"not a directory").unwrap();
        assert!(matches!(
            try_exclusive(&file),
            Err(LifecycleError::Unavailable)
        ));
        assert!(matches!(
            try_shared(&file),
            Err(LifecycleError::Unavailable)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_root_is_refused_without_creating_the_lock() {
        use std::os::unix::fs::symlink;

        let base = fixture_root();
        let physical = base.path().join("physical");
        fs::create_dir(&physical).unwrap();
        let alias = base.path().join("alias");
        symlink(&physical, &alias).unwrap();

        // The root itself is a link: acquiring through it would write the lock
        // and its directory into the link target.
        assert!(matches!(
            try_exclusive(&alias),
            Err(LifecycleError::Unavailable)
        ));
        assert!(matches!(
            try_shared(&alias),
            Err(LifecycleError::Unavailable)
        ));
        assert!(!physical.join(PERSONAL).exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_intermediate_component_is_refused() {
        use std::os::unix::fs::symlink;

        let base = fixture_root();
        let physical = base.path().join("physical");
        fs::create_dir(&physical).unwrap();
        let alias = base.path().join("alias");
        symlink(&physical, &alias).unwrap();

        // The link is above the supplied root, so its metadata alone looks
        // absent. Walking the intermediate components must still refuse it.
        let nested = alias.join("nested");
        assert!(matches!(
            try_exclusive(&nested),
            Err(LifecycleError::Unavailable)
        ));
        assert!(matches!(
            try_shared(&nested),
            Err(LifecycleError::Unavailable)
        ));
        assert!(!physical.join("nested").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_lock_is_refused_without_following_it() {
        use std::os::unix::fs::symlink;

        let root = fixture_root();
        let personal = root.path().join(PERSONAL);
        fs::create_dir(&personal).unwrap();
        let target = root.path().join("target");
        fs::write(&target, b"not the lock").unwrap();
        symlink(&target, personal.join(LOCK)).unwrap();
        assert!(matches!(
            try_exclusive(root.path()),
            Err(LifecycleError::Unavailable)
        ));
        assert!(matches!(
            try_shared(root.path()),
            Err(LifecycleError::Unavailable)
        ));
    }
}
