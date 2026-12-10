// SPDX-License-Identifier: MPL-2.0
//! Read admission against cooperating vanilla writers for an already pinned world.
//!
//! The operation service supplies the ordinary world handle and holds its
//! lifecycle and run reservations first. This guard covers the existing
//! session.lock file identity. It cannot exclude writers that ignore that lock
//! or supply transaction, process-drain, or snapshot guarantees.

use cap_fs_ext::MetadataExt;
use cap_std::fs::{Dir, File, Metadata};

const MARKER: &str = "session.lock";

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum WorldWriterError {
    Busy,
    Unavailable,
    Unsupported,
}

impl std::fmt::Display for WorldWriterError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Busy => "Another process holds the world lock. Close the world and retry.",
            Self::Unavailable => "The existing world lock could not be verified.",
            Self::Unsupported => "This platform or filesystem cannot verify the world lock.",
        })
    }
}

impl std::error::Error for WorldWriterError {}

#[derive(PartialEq, Eq)]
struct Identity {
    device: u64,
    file: u64,
}

pub struct WorldReadGuard<'a> {
    world: &'a Dir,
    marker: File,
    identity: Identity,
}

impl<'a> WorldReadGuard<'a> {
    /// Use an existing ordinary marker without reading or writing its bytes.
    /// Keep every relevant guard until after the source read and its recheck.
    /// The caller owns resolution of the pinned world and its parent hierarchy.
    pub fn try_acquire(world: &'a Dir) -> Result<Self, WorldWriterError> {
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = world;
            Err(WorldWriterError::Unsupported)
        }
        #[cfg(any(windows, target_os = "linux"))]
        {
            use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt};
            use cap_std::fs::OpenOptions;

            let unavailable = WorldWriterError::Unavailable;
            let world_metadata = world.dir_metadata().map_err(|_| unavailable)?;
            if !world_metadata.is_dir() || !ordinary(&world_metadata) {
                return Err(unavailable);
            }

            let identity = named_identity(world)?;
            if identity.device != world_metadata.dev() {
                return Err(unavailable);
            }
            let mut options = OpenOptions::new();
            options.read(true).follow(FollowSymlinks::No);
            #[cfg(target_os = "linux")]
            {
                use cap_std::fs::OpenOptionsExt;
                options.custom_flags(libc::O_NONBLOCK | libc::O_NOATIME);
            }
            #[cfg(windows)]
            {
                use cap_std::fs::OpenOptionsExt;
                use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
                options.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
            }
            let marker = world.open_with(MARKER, &options).map_err(|_| unavailable)?;
            if marker_identity(&marker.metadata().map_err(|_| unavailable)?)? != identity {
                return Err(unavailable);
            }
            let marker = platform::lock_read(world, marker)?;
            let guard = Self {
                world,
                marker,
                identity,
            };
            guard.verify()?;
            Ok(guard)
        }
    }

    /// Revalidate the name against the held file before consuming the read.
    /// A failed check requires discarding the result, never recreating a marker.
    pub fn verify(&self) -> Result<(), WorldWriterError> {
        let metadata = self
            .marker
            .metadata()
            .map_err(|_| WorldWriterError::Unavailable)?;
        if marker_identity(&metadata)? != self.identity
            || named_identity(self.world)? != self.identity
        {
            return Err(WorldWriterError::Unavailable);
        }
        Ok(())
    }
}

fn named_identity(world: &Dir) -> Result<Identity, WorldWriterError> {
    let metadata = world
        .symlink_metadata(MARKER)
        .map_err(|_| WorldWriterError::Unavailable)?;
    marker_identity(&metadata)
}

fn marker_identity(metadata: &Metadata) -> Result<Identity, WorldWriterError> {
    let file = metadata.ino();
    if !metadata.is_file() || !ordinary(metadata) || metadata.nlink() != 1 || file == 0 {
        return Err(WorldWriterError::Unavailable);
    }
    Ok(Identity {
        device: metadata.dev(),
        file,
    })
}

fn ordinary(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use cap_std::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    !metadata.is_symlink()
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{Dir, File, WorldWriterError};
    use std::{io, io::Read, mem::MaybeUninit, os::fd::AsRawFd};

    const MOUNTINFO_LIMIT: u64 = 1024 * 1024;

    pub(super) fn lock_read(world: &Dir, marker: File) -> Result<File, WorldWriterError> {
        let mount = mount_id(&marker)?;
        if mount_id(world)? != mount || !is_ext4_mount(mount)? {
            return Err(WorldWriterError::Unsupported);
        }
        // Zero start and length cover the file from its start through future EOF.
        // SAFETY: the zero representation is valid for libc::flock. The kernel
        // receives a live fd and a pointer to the struct for this call only.
        let mut lock: libc::flock = unsafe { std::mem::zeroed() };
        lock.l_type = libc::F_RDLCK as libc::c_short;
        lock.l_whence = libc::SEEK_SET as libc::c_short;
        if unsafe { libc::fcntl(marker.as_raw_fd(), libc::F_OFD_SETLK, &lock) } == -1 {
            return Err(match io::Error::last_os_error().raw_os_error() {
                Some(libc::EACCES | libc::EAGAIN) => WorldWriterError::Busy,
                Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP) => {
                    WorldWriterError::Unsupported
                }
                _ => WorldWriterError::Unavailable,
            });
        }
        Ok(marker)
    }

    fn mount_id(handle: &impl AsRawFd) -> Result<u64, WorldWriterError> {
        let mut metadata = MaybeUninit::<libc::statx>::uninit();
        // SAFETY: AT_EMPTY_PATH operates on the still-open fd and writes
        // statx output into the sized buffer. Read it only after success.
        let result = unsafe {
            libc::statx(
                handle.as_raw_fd(),
                c"".as_ptr(),
                libc::AT_EMPTY_PATH | libc::AT_SYMLINK_NOFOLLOW,
                libc::STATX_MNT_ID,
                metadata.as_mut_ptr(),
            )
        };
        if result != 0 {
            return Err(WorldWriterError::Unsupported);
        }
        let metadata = unsafe { metadata.assume_init() };
        if metadata.stx_mask & libc::STATX_MNT_ID == 0 {
            return Err(WorldWriterError::Unsupported);
        }
        Ok(metadata.stx_mnt_id)
    }

    fn is_ext4_mount(mount: u64) -> Result<bool, WorldWriterError> {
        let mut table = Vec::new();
        std::fs::File::open("/proc/self/mountinfo")
            .and_then(|file| file.take(MOUNTINFO_LIMIT + 1).read_to_end(&mut table))
            .map_err(|_| WorldWriterError::Unsupported)?;
        if table.len() as u64 > MOUNTINFO_LIMIT {
            return Err(WorldWriterError::Unsupported);
        }
        let mount = mount.to_string();
        Ok(table.split(|byte| *byte == b'\n').any(|line| {
            let mut fields = line.split(|byte| *byte == b' ');
            fields.next() == Some(mount.as_bytes())
                && fields.find(|field| *field == b"-").is_some()
                && fields.next() == Some(b"ext4")
        }))
    }
}

#[cfg(windows)]
mod platform {
    use super::{Dir, File, WorldWriterError};
    use std::{fs::TryLockError, os::windows::io::AsRawHandle, ptr::null_mut};
    use windows_sys::Win32::{
        Storage::FileSystem::{
            GetDriveTypeW, GetFinalPathNameByHandleW, GetVolumeInformationByHandleW,
            FILE_NAME_OPENED, VOLUME_NAME_GUID,
        },
        System::WindowsProgramming::DRIVE_FIXED,
    };

    pub(super) fn lock_read(_world: &Dir, marker: File) -> Result<File, WorldWriterError> {
        let marker = marker.into_std();
        if !fixed_ntfs(&marker) {
            return Err(WorldWriterError::Unsupported);
        }
        // Rust currently implements this operation with a shared LockFileEx
        // lock. It overlaps the range used by the qualified Java writer.
        marker.try_lock_shared().map_err(|error| match error {
            TryLockError::WouldBlock => WorldWriterError::Busy,
            TryLockError::Error(_) => WorldWriterError::Unavailable,
        })?;
        Ok(File::from_std(marker))
    }

    fn fixed_ntfs(marker: &std::fs::File) -> bool {
        let mut filesystem = [0u16; 16];
        // SAFETY: the file and named output array are live; other outputs
        // are optional and deliberately omitted.
        let queried = unsafe {
            GetVolumeInformationByHandleW(
                marker.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                filesystem.as_mut_ptr(),
                filesystem.len() as u32,
            )
        };
        if queried == 0 || filesystem[..5] != [78, 84, 70, 83, 0] {
            return false;
        }
        // Windows does not provide volume GUID paths for network shares.
        let mut path = vec![0u16; 32_768];
        // SAFETY: the path buffer covers the requested number of WCHARs.
        let len = unsafe {
            GetFinalPathNameByHandleW(
                marker.as_raw_handle(),
                path.as_mut_ptr(),
                path.len() as u32,
                VOLUME_NAME_GUID | FILE_NAME_OPENED,
            )
        } as usize;
        if len == 0 || len >= path.len() {
            return false;
        }
        let prefix: Vec<u16> = r"\\?\Volume{".encode_utf16().collect();
        let Some(suffix) = path[..len].strip_prefix(prefix.as_slice()) else {
            return false;
        };
        let Some(end) = suffix.iter().position(|unit| *unit == b'\\' as u16) else {
            return false;
        };
        if end == 0 || suffix[end - 1] != b'}' as u16 {
            return false;
        }
        path[prefix.len() + end + 1] = 0;
        // SAFETY: path is now a NUL-terminated volume root including its slash.
        unsafe { GetDriveTypeW(path.as_ptr()) == DRIVE_FIXED }
    }
}
