//! Windows primitives for handle-verified source reads.
//!
//! Win32 has no `openat`. A child is opened by pathname with
//! `FILE_FLAG_OPEN_REPARSE_POINT`, so a link at the last component is opened
//! as a link and refused instead of followed, and a directory is listed
//! through its own handle with `GetFileInformationByHandleEx`. The opened
//! object must then prove two things before it is used: its canonical path
//! lies inside the instance root, and its canonical parent is the directory
//! handle that named it. The second check is what refuses a component that
//! became a junction to another directory *inside* the same instance between
//! the listing and the open, which a root-contents check alone would accept.

use super::*;
use std::{
    ffi::c_void,
    io,
    os::windows::{ffi::OsStringExt, raw::HANDLE},
};

pub(super) const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
pub(super) const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
pub(super) const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
pub(super) const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_FULL_DIR_INFO: i32 = 14;
const FILE_FULL_DIR_RESTART_INFO: i32 = 15;
const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
const ERROR_MORE_DATA: i32 = 234;
const ERROR_NO_MORE_FILES: i32 = 18;
/// `FILE_FULL_DIR_INFO` is this many bytes before the variable file name.
const DIR_HEADER: usize = 68;

#[link(name = "kernel32")]
extern "system" {
    fn GetFileInformationByHandleEx(
        handle: HANDLE,
        class: i32,
        info: *mut c_void,
        size: u32,
    ) -> i32;
    fn GetFileInformationByHandle(handle: HANDLE, info: *mut ByHandleFileInformation) -> i32;
    fn GetFinalPathNameByHandleW(handle: HANDLE, path: *mut u16, len: u32, flags: u32) -> u32;
}

/// `BY_HANDLE_FILE_INFORMATION`, whose `FILETIME` fields stay two `u32`s so
/// the C layout is reproduced exactly.
#[repr(C)]
struct ByHandleFileInformation {
    file_attributes: u32,
    creation_time: [u32; 2],
    last_access_time: [u32; 2],
    last_write_time: [u32; 2],
    volume_serial_number: u32,
    file_size_high: u32,
    file_size_low: u32,
    number_of_links: u32,
    file_index_high: u32,
    file_index_low: u32,
}

fn file_info(handle: HANDLE) -> Result<ByHandleFileInformation, Reason> {
    // SAFETY: `info` is plain data that the call fills completely.
    let mut info: ByHandleFileInformation = unsafe { std::mem::zeroed() };
    // SAFETY: `handle` is an open object handle owned by the caller and
    // `info` is writable storage of the declared size.
    let ok = unsafe { GetFileInformationByHandle(handle, &mut info) };
    if ok == 0 {
        return Err(Reason::UnreadableEntry);
    }
    Ok(info)
}

pub(super) fn identity(handle: HANDLE) -> Result<RootIdentity, Reason> {
    let info = file_info(handle)?;
    Ok(RootIdentity {
        volume: u64::from(info.volume_serial_number),
        index: (u64::from(info.file_index_high) << 32) | u64::from(info.file_index_low),
    })
}

/// One successful listing call, decoded.
pub(super) struct Batch {
    /// Named entries, with `.` and `..` already removed.
    pub(super) entries: Vec<(OsString, Child)>,
    /// The allowance was reached before another name.
    pub(super) exceeded: bool,
    /// `ERROR_NO_MORE_FILES` was reported, so the enumeration ended.
    ///
    /// An empty `entries` list cannot stand in for this: `.` and `..` are
    /// filtered out above, so a batch that named only them is empty while
    /// later batches may still exist.
    pub(super) done: bool,
}

/// Outcome of one directory listing call.
pub(super) enum Listing {
    /// One batch of directory information.
    Batch(Batch),
    /// The buffer cannot hold the next part of the listing.
    TooSmall,
}

/// List the next batch of a directory from its handle.
///
/// `restart` starts the enumeration again from the first entry, so a result
/// never depends on a previous call's position. Otherwise the call continues
/// from where this handle's last successful batch stopped. One successful
/// call can return only part of a directory, so the caller keeps asking until
/// `ERROR_NO_MORE_FILES` is reported; that error is the only end marker.
pub(super) fn list(
    handle: HANDLE,
    restart: bool,
    size: usize,
    allowance: usize,
) -> Result<Listing, Reason> {
    let class = if restart {
        FILE_FULL_DIR_RESTART_INFO
    } else {
        FILE_FULL_DIR_INFO
    };
    let mut buffer = vec![0u8; size];
    // SAFETY: `buffer` is `size` writable bytes and `handle` is an open
    // directory handle owned by the caller.
    let ok = unsafe {
        GetFileInformationByHandleEx(handle, class, buffer.as_mut_ptr().cast(), size as u32)
    };
    if ok == 0 {
        return match io::Error::last_os_error().raw_os_error().unwrap_or(0) {
            ERROR_NO_MORE_FILES => Ok(Listing::Batch(Batch {
                entries: Vec::new(),
                exceeded: false,
                done: true,
            })),
            ERROR_INSUFFICIENT_BUFFER | ERROR_MORE_DATA => Ok(Listing::TooSmall),
            _ => Err(Reason::UnreadableEntry),
        };
    }
    let (entries, exceeded) = entries(&buffer, allowance)?;
    Ok(Listing::Batch(Batch {
        entries,
        exceeded,
        done: false,
    }))
}

/// Names and kinds from one listing, stopping at `allowance` and reporting
/// whether another entry followed.
pub(super) fn entries(
    buffer: &[u8],
    allowance: usize,
) -> Result<(Vec<(OsString, Child)>, bool), Reason> {
    let mut entries = Vec::new();
    let mut record = buffer;
    loop {
        // FILE_FULL_DIR_INFO has a 68-byte prefix followed by variable-length
        // UTF-16. Decode only the fields we need, even on an unaligned buffer.
        let header = record
            .first_chunk::<DIR_HEADER>()
            .ok_or(Reason::UnreadableEntry)?;
        let next = u32::from_le_bytes(header[0..4].try_into().unwrap()) as usize;
        let size = i64::from_le_bytes(header[40..48].try_into().unwrap());
        let attributes = u32::from_le_bytes(header[56..60].try_into().unwrap());
        let length = u32::from_le_bytes(header[60..64].try_into().unwrap()) as usize;
        if length == 0 || !length.is_multiple_of(2) || length > record.len() - DIR_HEADER {
            return Err(Reason::UnreadableEntry);
        }
        let name_end = DIR_HEADER + length;
        // Decode the UTF-16LE filename byte-by-byte into an owned, aligned
        // Vec<u16>. The source buffer is only byte-aligned, so borrowing it
        // directly as &[u16] would violate slice::from_raw_parts alignment
        // requirements. Byte-pair decoding preserves every code unit
        // (including unpaired surrogates) and makes the LE contract explicit.
        let mut name = Vec::with_capacity(length / 2);
        for chunk in record[DIR_HEADER..name_end].as_chunks::<2>().0 {
            name.push(u16::from_le_bytes(*chunk));
        }
        let dot = u16::from(b'.');
        if name != [dot] && name != [dot, dot] {
            if entries.len() >= allowance {
                return Ok((entries, true));
            }
            entries.push((OsString::from_wide(&name), child_from(attributes, size)));
        }
        if next == 0 {
            return Ok((entries, false));
        }
        if next < name_end || next > record.len() {
            return Err(Reason::UnreadableEntry);
        }
        record = &record[next..];
    }
}

/// Canonical path of an open object, as raw UTF-16 units.
pub(super) fn canonical(handle: HANDLE) -> Result<Vec<u16>, Reason> {
    // A zero-length buffer asks the API how much the path needs.
    // SAFETY: a null buffer with a zero length writes nothing.
    let needed = unsafe { GetFinalPathNameByHandleW(handle, std::ptr::null_mut(), 0, 0) };
    if needed == 0 {
        return Err(Reason::UnreadableEntry);
    }
    let mut path = vec![0u16; needed as usize + 1];
    // SAFETY: `path` holds `needed` units plus room for the terminator.
    let written =
        unsafe { GetFinalPathNameByHandleW(handle, path.as_mut_ptr(), path.len() as u32, 0) };
    if written == 0 || written as usize >= path.len() {
        return Err(Reason::UnreadableEntry);
    }
    path.truncate(written as usize);
    Ok(path)
}

/// Whether `child` is the `root` object itself or lies below it.
///
/// Windows path comparison ignores case. Only ASCII letters are folded here,
/// so an unusual non-ASCII spelling is refused instead of accepted and a read
/// never falls outside the boundary.
fn folded(unit: u16) -> u16 {
    if (u16::from(b'A')..=u16::from(b'Z')).contains(&unit) {
        unit | 0x20
    } else {
        unit
    }
}

/// The path without trailing separators, so `C:\a` and `C:\a\` compare equal.
fn trimmed(path: &[u16]) -> &[u16] {
    let separator = u16::from(b'\\');
    let mut end = path.len();
    while end > 0 && path[end - 1] == separator {
        end -= 1;
    }
    &path[..end]
}

/// Whether `child` is the `root` object itself or lies below it.
pub(super) fn within(root: &[u16], child: &[u16]) -> bool {
    let root = trimmed(root);
    let separator = u16::from(b'\\');
    if root.is_empty() || child.len() < root.len() {
        return false;
    }
    if !child[..root.len()]
        .iter()
        .map(|unit| folded(*unit))
        .eq(root.iter().map(|unit| folded(*unit)))
    {
        return false;
    }
    child.len() == root.len() || child[root.len()] == separator
}

/// Whether two canonical paths name the same directory.
///
/// `GetFinalPathNameByHandleW` returns one spelling per object on a volume,
/// so this is an identity test on directories: a directory cannot be hard
/// linked on Windows, unlike a file.
pub(super) fn same(left: &[u16], right: &[u16]) -> bool {
    let left = trimmed(left);
    let right = trimmed(right);
    left.len() == right.len()
        && left
            .iter()
            .map(|unit| folded(*unit))
            .eq(right.iter().map(|unit| folded(*unit)))
}

/// The parent directory of a canonical path, without a trailing separator.
///
/// A canonical path is absolute, so the final separator separates the leaf
/// name. The result is `None` for a path that has no parent component.
pub(super) fn parent_of(path: &[u16]) -> Option<&[u16]> {
    let separator = u16::from(b'\\');
    let index = path.iter().rposition(|unit| *unit == separator)?;
    if index == 0 || index + 1 >= path.len() {
        return None;
    }
    Some(&path[..index])
}

fn child_from(attributes: u32, len: i64) -> Child {
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        Child::Link
    } else if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
        Child::Dir
    } else {
        Child::File {
            len: u64::try_from(len).unwrap_or(0),
        }
    }
}

/// Open a directory as a handle that refuses a reparse point at its own name.
pub(super) fn open_dir_handle(path: &Path) -> Result<File, Reason> {
    use std::os::windows::fs::OpenOptionsExt;
    let mut options = OpenOptions::new();
    options
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
    let file = options.open(path).map_err(|_| Reason::UnreadableEntry)?;
    let meta = file.metadata().map_err(|_| Reason::UnreadableEntry)?;
    if !ordinary(&meta) {
        return Err(Reason::LinkedEntry);
    }
    if !meta.is_dir() {
        return Err(Reason::UnreadableEntry);
    }
    Ok(file)
}

/// The path named by raw UTF-16 units taken from a canonical handle name.
fn path_of(units: &[u16]) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    PathBuf::from(OsString::from_wide(units))
}

/// Refuse an object that is not a direct child of the directory that named it.
///
/// The canonical path of an open handle describes the object the handle refers
/// to. If a component was replaced by a junction or another link after the
/// listing, the resolved parent is no longer the held directory: either the
/// object lies outside the instance, or it is a different directory inside it.
/// Containment alone accepts the second case, so both are required.
fn require_child_of(boundary: &[u16], parent: &[u16], child: &[u16]) -> Result<(), Reason> {
    if !within(boundary, child) {
        return Err(Reason::LinkedEntry);
    }
    if !parent_of(child).is_some_and(|found| same(found, parent)) {
        return Err(Reason::LinkedEntry);
    }
    Ok(())
}

impl SourceDir {
    pub(super) fn open_root(root: &Path) -> Result<Self, Reason> {
        use std::os::windows::io::AsRawHandle;
        let dir = open_dir_handle(root)?;
        // SAFETY: `dir` is an open handle owned by this value.
        let at = canonical(dir.as_raw_handle())?;
        Ok(Self {
            dir,
            boundary: at.clone(),
            at,
        })
    }

    pub(super) fn read_entries(
        &self,
        allowance: usize,
    ) -> Result<(Vec<(OsString, Child)>, bool), Reason> {
        use std::os::windows::io::AsRawHandle;
        self.read_entries_with(allowance, |restart, size, remaining| {
            // SAFETY: `self.dir` is an open directory handle owned by this value.
            list(self.dir.as_raw_handle(), restart, size, remaining)
        })
    }

    /// Enumerate through `list` until the API reports `ERROR_NO_MORE_FILES`.
    ///
    /// A successful batch that named only `.` and `..` has an empty entry list
    /// but is not the end of the enumeration, so only the batch's `done` marker
    /// ends the walk. Splitting the loop from the API call keeps that rule
    /// testable without a directory that produces such a batch.
    pub(super) fn read_entries_with(
        &self,
        allowance: usize,
        mut list: impl FnMut(bool, usize, usize) -> Result<Listing, Reason>,
    ) -> Result<(Vec<(OsString, Child)>, bool), Reason> {
        // Directories in a game instance are small. The buffer is doubled until
        // one entry fits and never past this cap; a batch larger than the cap is
        // reported as an overflow, so the preview blocks instead of deciding on
        // a partial listing.
        const MAX_LISTING: usize = 4 * 1024 * 1024;
        let mut size = 64 * 1024;
        let mut names: Vec<(OsString, Child)> = Vec::new();
        // The first call restarts the enumeration; every later call on the same
        // handle continues it where the previous batch stopped.
        let mut restart = true;
        loop {
            // The allowance carries across batches: a listing that needs one more
            // name than the remaining allowance stops the whole walk.
            let remaining = allowance.saturating_sub(names.len());
            let batch = loop {
                match list(restart, size, remaining)? {
                    Listing::Batch(batch) => break batch,
                    Listing::TooSmall if size < MAX_LISTING => size *= 2,
                    Listing::TooSmall => return Ok((names, true)),
                }
            };
            restart = false;
            let Batch {
                entries: batch,
                exceeded,
                done,
            } = batch;
            names.extend(batch);
            if exceeded {
                return Ok((names, true));
            }
            if done {
                return Ok((names, false));
            }
            // Not `done`: the batch ended at the buffer's last record, or held
            // only `.` and `..`. Another batch may follow, so ask for it.
        }
    }

    fn verify_child(&self, child: &[u16]) -> Result<(), Reason> {
        use std::os::windows::io::AsRawHandle;
        // A different directory may now occupy the cached parent pathname.
        let parent = canonical(self.dir.as_raw_handle())?;
        if parent != self.at {
            return Err(Reason::LinkedEntry);
        }
        require_child_of(&self.boundary, &parent, child)
    }

    pub(super) fn open_child(&self, name: &OsStr) -> Result<Self, Reason> {
        use std::os::windows::io::AsRawHandle;
        let dir = open_dir_handle(&path_of(&self.at).join(name))?;
        // SAFETY: `dir` is an open handle owned by this value.
        let at = canonical(dir.as_raw_handle())?;
        // A component that became a junction between the listing and this open
        // is refused, including one that points at another directory inside the
        // same instance: the opened directory is not a child of this handle.
        self.verify_child(&at)?;
        Ok(Self {
            dir,
            at,
            boundary: self.boundary.clone(),
        })
    }

    pub(super) fn open_file(&self, name: &OsStr) -> Result<(File, Metadata), Reason> {
        use std::os::windows::io::AsRawHandle;
        let (file, meta) = open_ordinary(&path_of(&self.at).join(name))?;
        // SAFETY: `file` is an open handle owned by this value.
        let at = canonical(file.as_raw_handle())?;
        self.verify_child(&at)?;
        if file_info(file.as_raw_handle())?.number_of_links != 1 {
            return Err(Reason::LinkedEntry);
        }
        Ok((file, meta))
    }
}
