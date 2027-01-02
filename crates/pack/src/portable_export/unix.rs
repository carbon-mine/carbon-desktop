use super::*;

impl SourceDir {
    pub(super) fn open_root(root: &Path) -> Result<Self, Reason> {
        use std::{
            ffi::CString,
            os::unix::{ffi::OsStrExt, io::FromRawFd},
        };
        let root =
            CString::new(root.as_os_str().as_bytes()).map_err(|_| Reason::UnreadableEntry)?;
        // SAFETY: `root` is a NUL-terminated path and the flags are constants.
        let fd = unsafe {
            libc::open(
                root.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(open_reason(std::io::Error::last_os_error()));
        }
        // SAFETY: `fd` is a new descriptor owned by this function only.
        Ok(Self {
            dir: unsafe { File::from_raw_fd(fd) },
        })
    }

    /// Enumerate at most `allowance` names, each classified without following a
    /// link, and report whether the directory holds more.
    ///
    /// Reading stops at the first name beyond the allowance, so a directory with
    /// many entries cannot cost memory or CPU in proportion to its full size
    /// before the scan limit is reported. A name that disappears between the
    /// listing and its metadata lookup is returned as [`Child::Vanished`] rather
    /// than dropped here, so the caller can decide whether policy already
    /// excludes it.
    pub(super) fn read_entries(
        &self,
        allowance: usize,
    ) -> Result<(Vec<(OsString, Child)>, bool), Reason> {
        use std::os::unix::{ffi::OsStrExt, io::AsRawFd};

        // A fresh open of the directory itself provides a stream that starts at
        // the beginning and does not disturb another stream's position (`dup`
        // would share the offset). `closedir` owns exactly this descriptor, so
        // the caller's handle stays usable.
        // SAFETY: `self.dir` is an open directory descriptor and `c"."` is a
        // NUL-terminated name that refers to the directory itself.
        let fresh = unsafe {
            libc::openat(
                self.dir.as_raw_fd(),
                c".".as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if fresh < 0 {
            return Err(Reason::UnreadableEntry);
        }
        // SAFETY: `fresh` is an open descriptor and `fdopendir` owns it on
        // success.
        let stream = unsafe { libc::fdopendir(fresh) };
        if stream.is_null() {
            // SAFETY: nothing owns the descriptor here and it is still open.
            unsafe { libc::close(fresh) };
            return Err(Reason::UnreadableEntry);
        }
        let listed = (|| -> Result<(Vec<(OsString, Child)>, bool), Reason> {
            let mut entries = Vec::new();
            // `readdir` reports a read error the same way as the end of the
            // listing and signals it only through `errno`. The slot is therefore
            // cleared before every call and inspected only when the call returns
            // null, so a listing that failed halfway is never mistaken for a
            // complete one. Where no errno accessor is known, enumeration fails
            // closed instead of trusting an unverifiable end.
            let errno = errno_slot();
            if errno.is_null() {
                return Err(Reason::UnreadableEntry);
            }
            loop {
                // SAFETY: `errno` is this thread's errno slot, which stays valid
                // for the life of the thread.
                unsafe { *errno = 0 };
                // SAFETY: `stream` is an open directory stream owned by this
                // call. The result points into the stream's own buffer, so the
                // name is copied before the next call and the pointer is never
                // kept.
                let found = unsafe { libc::readdir(stream) };
                if found.is_null() {
                    // SAFETY: `errno` is this thread's slot and was cleared
                    // immediately before the call, so a nonzero value belongs to
                    // this call rather than to an earlier syscall.
                    if unsafe { *errno } != 0 {
                        return Err(Reason::UnreadableEntry);
                    }
                    return Ok((entries, false));
                }
                // SAFETY: `found` is the record the stream returned and owns
                // until its next call. A record can be shorter than
                // `libc::dirent`, so only the address of the `d_name` field is
                // formed, with `&raw const`, and the name is copied out before
                // the next call can reuse the stream's buffer. No reference to
                // the whole record or the whole array is created.
                let Some(name) = (unsafe { dirent_name(&raw const (*found).d_name) }) else {
                    return Err(Reason::UnreadableEntry);
                };
                if name == b"." || name == b".." {
                    continue;
                }
                if entries.len() >= allowance {
                    return Ok((entries, true));
                }
                let name = OsStr::from_bytes(&name);
                match self.child(name)? {
                    Some(child) => entries.push((name.to_owned(), child)),
                    // Vanished: never dropped here. The caller decides whether
                    // the export policy already excludes the path, and reports
                    // every other disappearance as an omission.
                    None => entries.push((name.to_owned(), Child::Vanished)),
                }
            }
        })();
        // SAFETY: the stream is open, owned by this call and not used again.
        unsafe { libc::closedir(stream) };
        listed
    }

    /// Classify one child from this directory handle without following it.
    ///
    /// `Ok(None)` means the name was listed but has since been removed. The
    /// enumeration reports that as [`Child::Vanished`] instead of dropping it;
    /// every other inspection failure is an error.
    pub(super) fn child(&self, name: &OsStr) -> Result<Option<Child>, Reason> {
        use std::{
            ffi::CString,
            os::unix::{ffi::OsStrExt, io::AsRawFd},
        };
        let name = CString::new(name.as_bytes()).map_err(|_| Reason::UnreadableEntry)?;
        // SAFETY: `stat` is plain data that `fstatat` fills in completely.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: `self.dir` is an open directory descriptor, `name` is one
        // component inside it, and `AT_SYMLINK_NOFOLLOW` collects a link's own
        // metadata instead of following it.
        let found = unsafe {
            libc::fstatat(
                self.dir.as_raw_fd(),
                name.as_ptr(),
                &mut stat,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if found != 0 {
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT) {
                return Ok(None);
            }
            return Err(Reason::UnreadableEntry);
        }
        // `st_mode` and the `S_IF*` constants share the platform's `mode_t`, so
        // this stays portable without a cast that clippy rejects on Linux.
        let format = stat.st_mode & libc::S_IFMT;
        if format == libc::S_IFLNK {
            return Ok(Some(Child::Link));
        }
        if format == libc::S_IFDIR {
            return Ok(Some(Child::Dir));
        }
        if format == libc::S_IFREG {
            return Ok(Some(Child::File {
                len: u64::try_from(stat.st_size).unwrap_or(0),
            }));
        }
        // Devices, sockets and FIFOs are never opened, as before.
        Ok(Some(Child::Link))
    }

    /// Open a child directory relative to this handle.
    pub(super) fn open_child(&self, name: &OsStr) -> Result<Self, Reason> {
        use std::{
            ffi::CString,
            os::unix::{
                ffi::OsStrExt,
                io::{AsRawFd, FromRawFd},
            },
        };
        let name = CString::new(name.as_bytes()).map_err(|_| Reason::UnreadableEntry)?;
        // SAFETY: `self.dir` is an open directory descriptor and `name` is one
        // component inside it; `O_NOFOLLOW` refuses a replaced link.
        let fd = unsafe {
            libc::openat(
                self.dir.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(open_reason(std::io::Error::last_os_error()));
        }
        // SAFETY: `fd` is a new descriptor owned by this function only.
        Ok(Self {
            dir: unsafe { File::from_raw_fd(fd) },
        })
    }

    /// Open one child file relative to this handle.
    pub(super) fn open_file(&self, name: &OsStr) -> Result<(File, Metadata), Reason> {
        use std::{
            ffi::CString,
            os::unix::{
                ffi::OsStrExt,
                io::{AsRawFd, FromRawFd},
            },
        };
        let name = CString::new(name.as_bytes()).map_err(|_| Reason::UnreadableEntry)?;
        // SAFETY: as `open_child`; `O_NONBLOCK` keeps a replaced FIFO from
        // blocking the open.
        let fd = unsafe {
            libc::openat(
                self.dir.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(open_reason(std::io::Error::last_os_error()));
        }
        // SAFETY: `fd` is a new descriptor owned by this function only.
        let file = unsafe { File::from_raw_fd(fd) };
        let meta = file.metadata().map_err(|_| Reason::UnreadableEntry)?;
        use std::os::unix::fs::MetadataExt;
        if !ordinary(&meta) || meta.nlink() != 1 {
            return Err(Reason::LinkedEntry);
        }
        if !meta.is_file() {
            return Err(Reason::UnreadableEntry);
        }
        Ok((file, meta))
    }
}

fn open_reason(error: std::io::Error) -> Reason {
    if error.raw_os_error() == Some(libc::ELOOP) {
        Reason::LinkedEntry
    } else {
        Reason::UnreadableEntry
    }
}

/// This thread's `errno` slot, or null where no accessor is known.
///
/// `readdir` reports a failed enumeration only through `errno`, so the slot has
/// to be cleared before a call and read after a null result. A platform without
/// an accessor yields null, and the caller fails closed rather than treating an
/// unverifiable end as a complete listing.
fn errno_slot() -> *mut libc::c_int {
    #[cfg(any(target_os = "linux", target_os = "emscripten", target_os = "l4re"))]
    {
        // SAFETY: the platform's errno accessor returns the calling thread's
        // slot, which stays valid until that thread exits.
        unsafe { libc::__errno_location() }
    }
    // Bionic, unlike glibc, exports its thread's errno slot as `__errno`.
    #[cfg(target_os = "android")]
    {
        // SAFETY: as above: this is the platform's errno accessor.
        unsafe { libc::__errno() }
    }
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "tvos",
        target_os = "watchos",
        target_os = "visionos",
        target_os = "freebsd",
        target_os = "dragonfly"
    ))]
    {
        // SAFETY: as above: this is the platform's errno accessor.
        unsafe { libc::__error() }
    }
    #[cfg(any(target_os = "netbsd", target_os = "openbsd"))]
    {
        // SAFETY: as above: this is the platform's errno accessor.
        unsafe { libc::__errno() }
    }
    #[cfg(not(any(
        target_os = "android",
        target_os = "linux",
        target_os = "emscripten",
        target_os = "l4re",
        target_os = "macos",
        target_os = "ios",
        target_os = "tvos",
        target_os = "watchos",
        target_os = "visionos",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "netbsd",
        target_os = "openbsd"
    )))]
    {
        std::ptr::null_mut()
    }
}

/// Copy the NUL-terminated name at a `dirent`'s `d_name` field address.
///
/// `readdir` returns the record itself, unlike the deprecated `readdir_r`'s
/// caller-supplied buffer, and that record can be shorter than a full
/// `libc::dirent`. The caller therefore takes the field address with
/// `&raw const` instead of forming a reference to the whole record or to the
/// whole array. The scan stops at the first NUL and at the array's own bound, so
/// a record without a terminator is refused instead of read past, and the bytes
/// are copied so the caller never keeps a pointer into the stream's buffer
/// across a `readdir` call.
///
/// # Safety
///
/// `name` must point at the `d_name` array of a record returned by the most
/// recent `readdir` call on a stream that has not been read again, so its bytes
/// stay valid until this function returns.
unsafe fn dirent_name<const N: usize>(name: *const [libc::c_char; N]) -> Option<Vec<u8>> {
    let bytes = name.cast::<u8>();
    for len in 0..N {
        // SAFETY: the caller guarantees `bytes` addresses the record's own
        // `d_name` array, and `len` stays below that array's declared length.
        if unsafe { bytes.add(len).read() } == 0 {
            // SAFETY: the first `len` bytes were just read from the same array
            // and every bit pattern is a valid `u8`.
            return Some(unsafe { std::slice::from_raw_parts(bytes, len) }.to_vec());
        }
    }
    None
}
