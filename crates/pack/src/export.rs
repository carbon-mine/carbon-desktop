//! Deterministic portable-profile export.
//!
//! One classification plan is the single source of truth for the preview and the
//! archive writer. Every candidate entry under an instance is classified as
//! included, excluded or omitted with an explicit reason, so a file is never
//! skipped silently. Classification is deny-by-default: only game-owned portable
//! content is included, personal data requires an explicit opt-in, and anything
//! unknown is omitted. The writer re-verifies every planned byte and publishes a
//! complete archive through a same-directory temporary file: an atomic hard link
//! that refuses an existing destination, or a single rename when replacement was
//! explicitly confirmed.
use crate::{valid_path, MAX_ARCHIVE, MAX_ENTRIES, MAX_INDEX};
use carbon_profiles::Profile;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    fs::{self, File, Metadata, OpenOptions},
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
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
    /// A folder is nested deeper than the export can represent.
    TooDeep,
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
            Self::TooDeep => 14,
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
            Self::TooDeep => "The folder is nested deeper than a portable export supports.".into(),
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
    /// OS identity of the instance root the preview opened. The writer refuses
    /// a root with a different identity, so a pathname moved or reused between
    /// the preview and the write cannot substitute another directory.
    root: RootIdentity,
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

/// One directory entry, classified from metadata taken without following it.
#[derive(Clone, Copy, Debug)]
enum Child {
    /// A symbolic link, junction, reparse point or other special entry. It is
    /// reported and never enumerated into, opened or read.
    Link,
    Dir,
    File {
        len: u64,
    },
    /// The name was listed a moment ago and its own metadata now reports that
    /// it is gone. Only the Unix walk classifies a name with a second lookup,
    /// so only Unix can observe this between the listing and the lookup.
    #[cfg(unix)]
    Vanished,
}

/// Stable OS identity of an opened object.
///
/// A pathname is never part of the comparison: the volume (device) and the file
/// index (inode) together identify the object itself, so a name that was moved,
/// recreated or reused no longer matches. The writer uses this to prove the root
/// it opened is the root the preview opened, and staging cleanup uses it to
/// prove the name still refers to the file this call created.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RootIdentity {
    /// Volume serial (Windows) or device number (Unix).
    volume: u64,
    /// File index (Windows) or inode number (Unix).
    index: u64,
}

/// Identity of an open file or directory handle.
#[cfg(unix)]
fn handle_identity(file: &File) -> Result<RootIdentity, Reason> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata().map_err(|_| Reason::UnreadableEntry)?;
    Ok(RootIdentity {
        volume: meta.dev(),
        index: meta.ino(),
    })
}

/// Identity of an open file or directory handle.
#[cfg(windows)]
fn handle_identity(file: &File) -> Result<RootIdentity, Reason> {
    use std::os::windows::io::AsRawHandle;
    let (volume, index) = windows::identity(file.as_raw_handle())?;
    Ok(RootIdentity { volume, index })
}

#[cfg(not(any(unix, windows)))]
fn handle_identity(_: &File) -> Result<RootIdentity, Reason> {
    Err(Reason::UnreadableEntry)
}

/// Identity of the object a pathname currently resolves to.
///
/// The last component is opened without following it, so a link that replaced
/// the name is inspected as a link and cannot redirect this lookup. Cleanup
/// compares the result with the identity of the file it created before it
/// unlinks the name.
#[cfg(unix)]
fn path_identity(path: &Path) -> Result<RootIdentity, Reason> {
    use std::{
        ffi::CString,
        os::unix::{ffi::OsStrExt, io::FromRawFd},
    };
    let name = CString::new(path.as_os_str().as_bytes()).map_err(|_| Reason::UnreadableEntry)?;
    // SAFETY: `name` is NUL-terminated. `O_NOFOLLOW` opens a link itself instead
    // of its target, and `O_NONBLOCK` keeps a replaced FIFO from blocking.
    let fd = unsafe {
        libc::open(
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(Reason::UnreadableEntry);
    }
    // SAFETY: `fd` is a new descriptor owned by this function only.
    let file = unsafe { File::from_raw_fd(fd) };
    handle_identity(&file)
}

#[cfg(windows)]
fn path_identity(path: &Path) -> Result<RootIdentity, Reason> {
    use std::os::windows::fs::OpenOptionsExt;
    let mut options = OpenOptions::new();
    options
        .read(true)
        .custom_flags(windows::FILE_FLAG_OPEN_REPARSE_POINT);
    let file = options.open(path).map_err(|_| Reason::UnreadableEntry)?;
    handle_identity(&file)
}

#[cfg(not(any(unix, windows)))]
fn path_identity(_: &Path) -> Result<RootIdentity, Reason> {
    Err(Reason::UnreadableEntry)
}

/// A directory opened as a handle, and the only way a source is resolved.
///
/// The preview and the writer both reach an instance through this type: the
/// instance root is opened once, a directory is enumerated from its own handle,
/// and a child is opened relative to the handle of the directory that listed it.
/// A component swapped for a link between a listing and a read therefore cannot
/// redirect an enumeration, a metadata lookup or a content read outside the
/// instance. Unix opens children with `openat`, classifies them with `fstatat`
/// and lists them through `fdopendir`. Windows has no relative open, so a child
/// is opened by pathname and the opened object must then prove it is a direct
/// child of the handle that listed it, not merely somewhere inside the instance,
/// before it is used.
struct SourceDir {
    #[cfg(any(unix, windows))]
    dir: File,
    /// Canonical path of this directory, taken from its own handle, as raw
    /// UTF-16 units. Windows has no relative open, so the child is opened by
    /// joining this name; the open is then verified against it.
    #[cfg(windows)]
    at: Vec<u16>,
    /// Canonical path of the instance root, as raw UTF-16 units: the containment
    /// boundary every non-Unix open is checked against.
    #[cfg(windows)]
    boundary: Vec<u16>,
}

#[cfg(unix)]
impl SourceDir {
    fn open_root(root: &Path) -> Result<Self, Reason> {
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
    fn read_entries(&self, allowance: usize) -> Result<(Vec<(OsString, Child)>, bool), Reason> {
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
    fn child(&self, name: &OsStr) -> Result<Option<Child>, Reason> {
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
    fn open_child(&self, name: &OsStr) -> Result<Self, Reason> {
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
    fn open_file(&self, name: &OsStr) -> Result<(File, Metadata), Reason> {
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
        if !ordinary(&meta) {
            return Err(Reason::LinkedEntry);
        }
        if !meta.is_file() {
            return Err(Reason::UnreadableEntry);
        }
        Ok((file, meta))
    }
}

#[cfg(unix)]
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
#[cfg(unix)]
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
#[cfg(unix)]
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

#[cfg(windows)]
mod windows {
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

    /// Volume serial and file index of an open object.
    pub(super) fn identity(handle: HANDLE) -> Result<(u64, u64), Reason> {
        // SAFETY: `info` is plain data that the call fills completely.
        let mut info: ByHandleFileInformation = unsafe { std::mem::zeroed() };
        // SAFETY: `handle` is an open object handle owned by the caller and
        // `info` is writable storage of the declared size.
        let ok = unsafe { GetFileInformationByHandle(handle, &mut info) };
        if ok == 0 {
            return Err(Reason::UnreadableEntry);
        }
        let index = (u64::from(info.file_index_high) << 32) | u64::from(info.file_index_low);
        Ok((u64::from(info.volume_serial_number), index))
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

    /// `FILE_FULL_DIR_INFO` without the trailing file name.
    ///
    /// The kernel's header is 68 bytes wide; the last field here is alignment
    /// padding so an unaligned read never runs past the header.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct FullDirHeader {
        next_entry_offset: u32,
        file_index: u32,
        creation_time: i64,
        last_access_time: i64,
        last_write_time: i64,
        change_time: i64,
        end_of_file: i64,
        allocation_size: i64,
        file_attributes: u32,
        file_name_length: u32,
        ea_size: u32,
        padding: u32,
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
        let mut offset = 0usize;
        loop {
            let header_end = offset
                .checked_add(std::mem::size_of::<FullDirHeader>())
                .ok_or(Reason::UnreadableEntry)?;
            if header_end > buffer.len() {
                return Err(Reason::UnreadableEntry);
            }
            // SAFETY: the header lies inside `buffer`, and the copy is unaligned
            // so the buffer's alignment does not matter.
            let header: FullDirHeader =
                unsafe { std::ptr::read_unaligned(buffer.as_ptr().add(offset).cast()) };
            let length = header.file_name_length as usize;
            let name_end = offset
                .checked_add(DIR_HEADER)
                .and_then(|start| start.checked_add(length))
                .ok_or(Reason::UnreadableEntry)?;
            if name_end > buffer.len() || !length.is_multiple_of(2) {
                return Err(Reason::UnreadableEntry);
            }
            // Decode the UTF-16LE filename byte-by-byte into an owned, aligned
            // Vec<u16>. The source buffer is only byte-aligned, so borrowing it
            // directly as &[u16] would violate slice::from_raw_parts alignment
            // requirements. Byte-pair decoding preserves every code unit
            // (including unpaired surrogates) and makes the LE contract explicit.
            let mut name = Vec::with_capacity(length / 2);
            for chunk in buffer[offset + DIR_HEADER..name_end].as_chunks::<2>().0 {
                name.push(u16::from_le_bytes(*chunk));
            }
            let dot = u16::from(b'.');
            if name != [dot] && name != [dot, dot] {
                if entries.len() >= allowance {
                    return Ok((entries, true));
                }
                entries.push((
                    OsString::from_wide(&name),
                    super::child_from(header.file_attributes, header.end_of_file),
                ));
            }
            if header.next_entry_offset == 0 {
                return Ok((entries, false));
            }
            let next = header.next_entry_offset as usize;
            if next == 0 {
                return Err(Reason::UnreadableEntry);
            }
            offset += next;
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
}

#[cfg(windows)]
fn child_from(attributes: u32, len: i64) -> Child {
    if attributes & windows::FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        Child::Link
    } else if attributes & windows::FILE_ATTRIBUTE_DIRECTORY != 0 {
        Child::Dir
    } else {
        Child::File {
            len: u64::try_from(len).unwrap_or(0),
        }
    }
}

/// Open a directory as a handle that refuses a reparse point at its own name.
#[cfg(windows)]
fn open_dir_handle(path: &Path) -> Result<File, Reason> {
    use std::os::windows::fs::OpenOptionsExt;
    let mut options = OpenOptions::new();
    options
        .read(true)
        .custom_flags(windows::FILE_FLAG_BACKUP_SEMANTICS | windows::FILE_FLAG_OPEN_REPARSE_POINT);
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
#[cfg(windows)]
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
#[cfg(windows)]
fn require_child_of(boundary: &[u16], parent: &[u16], child: &[u16]) -> Result<(), Reason> {
    if !windows::within(boundary, child) {
        return Err(Reason::LinkedEntry);
    }
    if !windows::parent_of(child).is_some_and(|found| windows::same(found, parent)) {
        return Err(Reason::LinkedEntry);
    }
    Ok(())
}

#[cfg(windows)]
impl SourceDir {
    fn open_root(root: &Path) -> Result<Self, Reason> {
        use std::os::windows::io::AsRawHandle;
        let dir = open_dir_handle(root)?;
        // SAFETY: `dir` is an open handle owned by this value.
        let at = windows::canonical(dir.as_raw_handle())?;
        Ok(Self {
            dir,
            boundary: at.clone(),
            at,
        })
    }

    fn read_entries(&self, allowance: usize) -> Result<(Vec<(OsString, Child)>, bool), Reason> {
        use std::os::windows::io::AsRawHandle;
        self.read_entries_with(allowance, |restart, size, remaining| {
            // SAFETY: `self.dir` is an open directory handle owned by this value.
            windows::list(self.dir.as_raw_handle(), restart, size, remaining)
        })
    }

    /// Enumerate through `list` until the API reports `ERROR_NO_MORE_FILES`.
    ///
    /// A successful batch that named only `.` and `..` has an empty entry list
    /// but is not the end of the enumeration, so only the batch's `done` marker
    /// ends the walk. Splitting the loop from the API call keeps that rule
    /// testable without a directory that produces such a batch.
    fn read_entries_with(
        &self,
        allowance: usize,
        mut list: impl FnMut(bool, usize, usize) -> Result<windows::Listing, Reason>,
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
                    windows::Listing::Batch(batch) => break batch,
                    windows::Listing::TooSmall if size < MAX_LISTING => size *= 2,
                    windows::Listing::TooSmall => return Ok((names, true)),
                }
            };
            restart = false;
            let windows::Batch {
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

    fn open_child(&self, name: &OsStr) -> Result<Self, Reason> {
        use std::os::windows::io::AsRawHandle;
        let dir = open_dir_handle(&path_of(&self.at).join(name))?;
        // SAFETY: `dir` is an open handle owned by this value.
        let at = windows::canonical(dir.as_raw_handle())?;
        // A component that became a junction between the listing and this open
        // is refused, including one that points at another directory inside the
        // same instance: the opened directory is not a child of this handle.
        require_child_of(&self.boundary, &self.at, &at)?;
        Ok(Self {
            dir,
            at,
            boundary: self.boundary.clone(),
        })
    }

    fn open_file(&self, name: &OsStr) -> Result<(File, Metadata), Reason> {
        use std::os::windows::io::AsRawHandle;
        let (file, meta) = open_ordinary(&path_of(&self.at).join(name))?;
        // SAFETY: `file` is an open handle owned by this value.
        let at = windows::canonical(file.as_raw_handle())?;
        require_child_of(&self.boundary, &self.at, &at)?;
        Ok((file, meta))
    }
}

/// Without a verified handle walk there is no containment to rely on, so
/// instance reads are refused rather than resolved by pathname after a check.
#[cfg(not(any(unix, windows)))]
impl SourceDir {
    fn open_root(_: &Path) -> Result<Self, Reason> {
        Err(Reason::UnreadableEntry)
    }

    fn read_entries(&self, _: usize) -> Result<(Vec<(OsString, Child)>, bool), Reason> {
        Err(Reason::UnreadableEntry)
    }

    fn open_child(&self, _: &OsStr) -> Result<Self, Reason> {
        Err(Reason::UnreadableEntry)
    }

    fn open_file(&self, _: &OsStr) -> Result<(File, Metadata), Reason> {
        Err(Reason::UnreadableEntry)
    }
}

#[cfg(any(unix, windows))]
impl SourceDir {
    /// OS identity of the directory this handle refers to.
    fn identity(&self) -> Result<RootIdentity, Reason> {
        handle_identity(&self.dir)
    }
}

#[cfg(not(any(unix, windows)))]
impl SourceDir {
    fn identity(&self) -> Result<RootIdentity, Reason> {
        Err(Reason::UnreadableEntry)
    }
}

struct Scan {
    personal: PersonalData,
    entries: Vec<ExportEntry>,
    scanned: usize,
    overflow: bool,
}

impl Scan {
    fn walk(&mut self, dir: &SourceDir, rel: &str, depth: usize) -> Result<(), String> {
        let allowance = MAX_SCANNED.saturating_sub(self.scanned);
        let (mut children, exceeded) = dir
            .read_entries(allowance)
            .map_err(|_| "Could not inspect the instance folder.")?;
        if exceeded {
            // The remaining allowance cannot hold this directory, so stop the
            // whole walk without classifying any of its names. The reported
            // subset then never depends on filesystem enumeration order.
            self.overflow = true;
            return Ok(());
        }
        children.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, child) in children {
            if self.overflow {
                return Ok(());
            }
            self.scanned += 1;
            let Some(display) = name.to_str() else {
                let path = child_path(rel, &name.to_string_lossy());
                self.entries.push(omitted(path, Reason::UnsafeName));
                continue;
            };
            let path = child_path(rel, display);
            match child {
                Child::Link => self.entries.push(omitted(path, Reason::LinkedEntry)),
                #[cfg(unix)]
                Child::Vanished => {
                    if let Some(entry) = vanished_entry(path, self.personal) {
                        self.entries.push(entry);
                    }
                }
                Child::Dir => {
                    if depth >= MAX_DEPTH {
                        self.entries.push(omitted(path, Reason::TooDeep));
                        continue;
                    }
                    // Descend through the handle of the directory that listed
                    // this name, so the child cannot be redirected by a swap.
                    let next = dir.open_child(&name).map_err(|reason| match reason {
                        Reason::LinkedEntry => {
                            "The instance folder changed during the preview. Preview again."
                                .to_string()
                        }
                        _ => "Could not inspect the instance folder.".to_string(),
                    })?;
                    self.walk(&next, &path, depth + 1)?;
                }
                Child::File { len } => {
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
                            entry.size = len;
                        } else {
                            entry.decision = Decision::Omitted;
                            entry.reason = Reason::UnsafeName;
                        }
                    }
                    self.entries.push(entry);
                }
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

/// How a name that vanished between the listing and its metadata lookup is
/// reported.
///
/// A rotated log can disappear without changing what the export would contain,
/// so a path the policy already excludes is skipped. Anything else — included
/// content and unknown content alike — could have been exported, so its
/// disappearance is reported as an omission instead of silently shrinking the
/// preview.
#[cfg(unix)]
fn vanished_entry(path: String, personal: PersonalData) -> Option<ExportEntry> {
    (classify(&path, personal).0 != Decision::Excluded)
        .then(|| omitted(path, Reason::UnreadableEntry))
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
        if meta.file_attributes() & windows::FILE_ATTRIBUTE_REPARSE_POINT != 0 {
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

/// Open a planned source file through the instance's directory handles.
///
/// The instance can change between the preview and the write, so a directory
/// that was ordinary while scanning could become a link. Every component is
/// therefore opened relative to the handle of the root the caller already
/// opened — never by repeating the instance pathname — with links refused, so a
/// content read cannot escape the instance, or reach a different directory that
/// now answers to the instance pathname, under that race.
fn open_source(root: &SourceDir, rel: &str) -> Result<(File, Metadata), Reason> {
    let parts: Vec<&str> = rel.split('/').collect();
    if parts.is_empty()
        || parts
            .iter()
            .any(|part| part.is_empty() || *part == "." || *part == "..")
    {
        return Err(Reason::UnreadableEntry);
    }
    let (leaf, ancestors) = parts.split_last().ok_or(Reason::UnreadableEntry)?;
    let mut dir: Option<SourceDir> = None;
    for part in ancestors {
        let parent = dir.as_ref().unwrap_or(root);
        dir = Some(parent.open_child(OsStr::new(part))?);
    }
    match dir {
        Some(dir) => dir.open_file(OsStr::new(leaf)),
        None => root.open_file(OsStr::new(leaf)),
    }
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

/// Case-folded view of the archive paths, mirroring the importer's rule: a
/// duplicate leaf, two spellings of one directory, or a file that is also a
/// directory prefix cannot be restored on a case-insensitive target.
#[derive(Default)]
struct PathTree {
    /// Lowercase prefix -> (first spelling, is leaf).
    keys: BTreeMap<String, (String, bool)>,
    /// Lowercase prefixes that collide in any of those ways.
    conflicts: BTreeSet<String>,
}

impl PathTree {
    fn insert(&mut self, path: &str) {
        let parts: Vec<&str> = path.split('/').collect();
        let mut prefix = String::new();
        for (position, part) in parts.iter().enumerate() {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            let leaf = position + 1 == parts.len();
            let key = prefix.to_lowercase();
            match self.keys.get(&key).cloned() {
                None => {
                    self.keys.insert(key, (prefix.clone(), leaf));
                }
                Some((spelling, existing_leaf)) => {
                    if spelling != prefix || existing_leaf != leaf || existing_leaf && leaf {
                        self.conflicts.insert(key);
                    }
                }
            }
        }
    }
}

fn resolve_collisions(entries: &mut [ExportEntry]) {
    let mut tree = PathTree::default();
    for entry in entries.iter().filter(|e| e.decision == Decision::Included) {
        tree.insert(&entry.path);
    }
    if tree.conflicts.is_empty() {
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
            if tree.conflicts.contains(&prefix.to_lowercase()) {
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

fn hash_source(
    root: &SourceDir,
    entry: &mut ExportEntry,
    remaining: &mut u64,
) -> Result<(), Reason> {
    let (mut file, meta) = open_source(root, &entry.path)?;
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
        // Charge every byte actually read, including a read that later fails,
        // so repeated short reads cannot exceed the preview budget.
        *remaining = remaining.saturating_sub(read as u64);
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
    root: RootIdentity,
    entries: &[ExportEntry],
    manifest: &[u8],
    problems: &[String],
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(EXPORT_FORMAT.as_bytes());
    hasher.update([0]);
    // Bind the exact instance object the preview read, so a plan cannot be
    // paired with a different directory that answers to the same pathname.
    hasher.update(root.volume.to_le_bytes());
    hasher.update(root.index.to_le_bytes());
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
    // Bind the blocking state too, so clearing a reported problem cannot turn a
    // partial preview into a writable plan.
    for problem in problems {
        hasher.update(problem.as_bytes());
        hasher.update([0]);
    }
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
    // The authoritative root: every source read below is resolved against this
    // handle, so the check above is only an early, friendlier refusal.
    let root = SourceDir::open_root(instance).map_err(|reason| match reason {
        Reason::LinkedEntry => "The selected instance is not an ordinary folder.",
        _ => "The selected instance folder is unavailable.",
    })?;
    // The identity of the object this handle names, not of the pathname: the
    // writer compares it before it reads a single planned file.
    let identity = root
        .identity()
        .map_err(|_| "The selected instance folder is unavailable.")?;
    let mut scan = Scan {
        personal,
        entries: Vec::new(),
        scanned: 0,
        overflow: false,
    };
    scan.walk(&root, "", 0)?;
    let mut entries = scan.entries;
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    resolve_collisions(&mut entries);
    // Keep distinct omissions that share a display path: two undecodable names
    // can render identically, and dropping one would undercount them.
    entries.dedup_by(|a, b| {
        a.path == b.path && (a.decision != Decision::Omitted || b.decision != Decision::Omitted)
    });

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
        if let Err(reason) = hash_source(&root, entry, &mut remaining) {
            entry.decision = Decision::Omitted;
            entry.reason = reason;
            entry.size = 0;
            entry.sha256 = None;
            continue;
        }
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
    let digest = compute_digest(&profile, personal, identity, &entries, &manifest, &problems);
    Ok(ExportPlan {
        profile,
        personal_data: personal,
        entries,
        manifest,
        included_bytes,
        digest,
        problems,
        root: identity,
    })
}

/// Publish the plan as a bounded ZIP archive.
///
/// Refuses a profile or plan that changed since the preview, a stale source
/// file, an unsafe or duplicate member, a limit breach, and an existing
/// destination unless `replace` is set. The archive is written to a
/// same-directory temporary file, synced and published atomically, so a partial
/// archive is never published.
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
        plan.root,
        &plan.entries,
        &plan.manifest,
        &plan.problems,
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
    destination
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty() && !name.contains(['/', '\\']))
        .ok_or("Choose a valid file name for the export.")?;
    match fs::symlink_metadata(parent) {
        Ok(meta) if ordinary(&meta) && meta.is_dir() => {}
        _ => return Err("The export folder is unavailable.".into()),
    }
    match fs::symlink_metadata(destination) {
        Ok(meta) => {
            if !ordinary(&meta) || !meta.is_file() {
                return Err("Choose a regular file path for the export.".into());
            }
            if !replace {
                return Err(
                    "A file already exists at the chosen export path. Confirm replacement.".into(),
                );
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err("Could not inspect the chosen export path.".into()),
    };

    let mut tree = PathTree::default();
    let mut included = 0usize;
    let mut total = 0u64;
    for entry in plan.included() {
        if !valid_path(&entry.path) || entry.sha256.as_deref().is_none_or(str::is_empty) {
            return Err(
                "The export plan contains an unsafe or incomplete entry. Preview again.".into(),
            );
        }
        tree.insert(&entry.path);
        included += 1;
        total = total
            .checked_add(entry.size)
            .ok_or("The export is too large for this format.")?;
    }
    if !tree.conflicts.is_empty() {
        return Err("The export plan contains duplicate or colliding archive paths.".into());
    }
    if included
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

    // Reserve a sibling temp file this call exclusively owns. A deterministic
    // name could belong to another writer, so nothing pre-existing is removed,
    // reused or truncated here.
    //
    // The root the archive is written from is opened once and retained, so every
    // source is resolved relative to this handle rather than to a pathname that
    // another directory could answer to by now.
    let root = SourceDir::open_root(instance).map_err(|reason| match reason {
        Reason::LinkedEntry => "The selected instance is not an ordinary folder.",
        _ => "The selected instance folder is unavailable.",
    })?;
    // The preview and the write must read the same object, not merely the same
    // pathname. The plan carries the identity of the root the preview opened;
    // a pathname that now names a different directory is refused before any
    // planned file is read or any output is created.
    let opened = root
        .identity()
        .map_err(|_| "The selected instance folder is unavailable.".to_string())?;
    if opened != plan.root {
        return Err("The instance folder changed after the preview. Preview again.".into());
    }
    let (staging, file) = reserve_temp(parent, destination)?;
    if let Err(error) = write_archive(plan, &root, file) {
        staging.remove();
        return Err(error);
    }
    let published = publish_export(&staging.path, destination, replace);
    // Test-only seam: let a deterministic peer recreate the staging pathname
    // after publication, before this call decides whether to clean it up.
    #[cfg(test)]
    STAGING_PEER_HOOK.with(|hook| {
        if let Some(hook) = hook.borrow().as_ref() {
            hook(&staging.path);
        }
    });
    // A replacement rename moves the reserved entry onto the destination, so
    // the staging pathname is free again and may already name a file another
    // writer created. Otherwise remove the staging entry only while the name
    // still resolves to the exact file this call reserved.
    if !matches!(&published, Ok(StagingOwnership::Released)) {
        staging.remove();
    }
    published?;
    sync_directory(parent)
        .map_err(|_| "The export was written but its folder could not be confirmed.".to_string())?;
    Ok(ExportOutcome {
        entries: included + 1,
        bytes: logical,
        digest: plan.digest.clone(),
    })
}

/// A staging entry this call reserved, with the identity of the file it created.
///
/// Cleanup is path-based because no portable handle-relative unlink exists, so
/// the identity is what separates the entry this call owns from a file a peer
/// substituted at the same name.
struct Staging {
    path: PathBuf,
    identity: RootIdentity,
}

impl Staging {
    /// Remove the staging entry only while the name still resolves to the file
    /// this call created.
    ///
    /// The pathname is opened without following a link and its identity is
    /// compared with the reservation, so a peer that recreated or replaced the
    /// name cannot make this cleanup delete its file. When identity cannot be
    /// established, nothing is unlinked and the entry is left behind.
    fn remove(&self) {
        if path_identity(&self.path) != Ok(self.identity) {
            return;
        }
        let _ = fs::remove_file(&self.path);
    }
}

/// Reserve a uniquely named sibling file this call exclusively owns.
///
/// The staging name is deliberately short and independent of the destination
/// basename. Embedding a legal but long destination component could push this
/// sibling name past the filesystem's per-component limit, making a valid
/// destination unexportable. A deterministic name could belong to another
/// writer, so nothing pre-existing is removed, reused or truncated here. A
/// candidate that names the chosen destination is skipped so staging never
/// writes at the final pathname.
///
/// Identity acquisition happens here rather than in the caller so the
/// reservation owns its entry from the moment `create_new` succeeds: a lookup
/// failure discards the created file instead of leaking it.
fn reserve_temp(parent: &Path, destination: &Path) -> Result<(Staging, File), String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    reserve_temp_with(parent, destination, std::process::id(), || {
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    })
}

fn reserve_temp_with(
    parent: &Path,
    destination: &Path,
    process: u32,
    mut next_sequence: impl FnMut() -> u64,
) -> Result<(Staging, File), String> {
    for _ in 0..16 {
        let name = staging_name(process, next_sequence());
        if destination
            .file_name()
            .is_some_and(|chosen| chosen.to_string_lossy().eq_ignore_ascii_case(&name))
        {
            continue;
        }
        let temp = parent.join(&name);
        match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => {
                // `create_new` created this entry and this call has not renamed
                // or unlinked it, so a reservation that cannot be identified is
                // still this call's to discard rather than leak.
                let Some(identity) = handle_identity(&file).ok() else {
                    discard_reserved(&temp, &file);
                    return Err("Could not start the export file.".into());
                };
                return Ok((
                    Staging {
                        path: temp,
                        identity,
                    },
                    file,
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err("Could not start the export file.".into()),
        }
    }
    Err("Could not reserve a temporary export file.".into())
}

/// Discard a reservation whose identity could not be established.
///
/// The entry belongs to this call because `create_new` created the name and
/// nothing has released it since, so it is removed instead of leaking and
/// making a retry accumulate empty staging files. The unlink stays verified:
/// the name is removed only while it resolves to the exact file this call
/// created, so a pathname a peer substituted is left in place. When that cannot
/// be proven, nothing is unlinked.
fn discard_reserved(path: &Path, file: &File) {
    let (Ok(opened), Ok(named)) = (handle_identity(file), path_identity(path)) else {
        return;
    };
    if opened == named {
        let _ = fs::remove_file(path);
    }
}

fn staging_name(process: u32, sequence: u64) -> String {
    format!(".carbon-export-{process:x}-{sequence:x}.carbon-export-tmp")
}

/// Who owns the reserved staging entry after a publication attempt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StagingOwnership {
    /// Publication left the entry at its staging pathname. This call still owns
    /// that entry and must remove it, whether publication succeeded through a
    /// hard link or failed.
    Owned,
    /// A replacement rename moved the entry onto the destination. The staging
    /// pathname was released and may already name a file this call never
    /// created, so it must not be unlinked.
    Released,
}

/// Publish the finished temporary archive.
///
/// With `replace`, one rename swaps in the new archive and leaves the previous
/// one untouched if it fails. Without `replace`, a hard link refuses an existing
/// destination atomically, so a file created after the earlier check is never
/// overwritten. If the link cannot be created (for example on a filesystem
/// without hard links), publication fails closed rather than falling back to a
/// check-then-rename that could replace a concurrently created file.
///
/// The returned [`StagingOwnership`] tells the caller whether the staging entry
/// is still its own to remove or was consumed by the rename.
fn publish_export(
    temp: &Path,
    destination: &Path,
    replace: bool,
) -> Result<StagingOwnership, String> {
    publish_export_with(temp, destination, replace, create_hard_link)
}

fn create_hard_link(temp: &Path, destination: &Path) -> std::io::Result<()> {
    fs::hard_link(temp, destination)
}

fn publish_export_with(
    temp: &Path,
    destination: &Path,
    replace: bool,
    link: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<StagingOwnership, String> {
    if replace {
        return replace_archive(temp, destination)
            .map(|()| StagingOwnership::Released)
            .map_err(|_| "Could not publish the export file.".to_string());
    }
    match link(temp, destination) {
        Ok(()) => Ok(StagingOwnership::Owned),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            Err("A file appeared at the chosen export path. Confirm replacement.".into())
        }
        Err(_) => Err("Could not publish the export safely. Nothing was overwritten.".into()),
    }
}

/// Replace the destination in one step.
///
/// Windows can transiently refuse to replace a file a scanner or indexer is
/// reading, so the swap is retried briefly; a final failure leaves the previous
/// archive untouched.
fn replace_archive(temp: &Path, destination: &Path) -> std::io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::rename(temp, destination) {
            Ok(()) => return Ok(()),
            Err(error) if attempt < 5 && transient_replace_error(&error) => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(error) => return Err(error),
        }
    }
}

fn transient_replace_error(error: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        use std::io::ErrorKind;
        // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION.
        error.kind() == ErrorKind::PermissionDenied || matches!(error.raw_os_error(), Some(32 | 33))
    }
    #[cfg(not(windows))]
    {
        let _ = error;
        false
    }
}

fn write_archive(plan: &ExportPlan, root: &SourceDir, file: File) -> Result<(), String> {
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(DateTime::default());
    let failed = || "Could not write the export file.".to_string();
    zip.start_file(EXPORT_MANIFEST, options)
        .map_err(|_| failed())?;
    zip.write_all(&plan.manifest).map_err(|_| failed())?;
    for entry in plan.included() {
        let (mut source, meta) = open_source(root, &entry.path).map_err(|reason| {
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
    // Measure the handle that just wrote and synced the archive, not the
    // staging pathname: another writer with directory access could swap that
    // entry once a path lookup is used.
    let written = file.metadata().map_err(|_| failed())?;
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
    // Carbon reads names from the central directory, so a local header that
    // spells the same member differently would make the review attest a path
    // that another consumer of the archive does not see.
    zip.validate_header_consistency()
        .map_err(|_| "Export contains inconsistent ZIP headers.".to_string())?;
    let mut tree = PathTree::default();
    let mut members = 0usize;
    for index in 0..zip.len() {
        let entry = zip
            .by_index_raw(index)
            .map_err(|_| "Could not inspect an export entry.")?;
        let raw = std::str::from_utf8(entry.name_raw()).map_err(|_| "Unsupported export name.")?;
        let name = raw.strip_suffix('/').unwrap_or(raw);
        let mode = entry.unix_mode().unwrap_or_default() & 0o170000;
        if !valid_path(name) || entry.encrypted() || !matches!(mode, 0 | 0o100000) {
            return Err("Export contains an unsafe, duplicate or linked entry.".into());
        }
        tree.insert(name);
        members += 1;
    }
    // Reject the same case-folded duplicate, alias and file/directory-prefix
    // conflicts the planner refuses to produce.
    if !tree.conflicts.is_empty() {
        return Err("Export contains conflicting archive paths.".into());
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
    // The stored ZIP is already capped, but its declared members are not: bound
    // the logical size before hashing so a heavily compressed archive cannot
    // force far more decompression than the writable limit allows.
    let declared = manifest
        .files
        .iter()
        .try_fold(data.len() as u64, |sum, file| sum.checked_add(file.size));
    if declared.is_none_or(|sum| sum > MAX_ARCHIVE) {
        return Err("The export exceeds the 16 MiB archive limit.".into());
    }
    let mut expected = BTreeSet::new();
    for file in &manifest.files {
        if !valid_path(&file.path) || !expected.insert(file.path.clone()) {
            return Err("Invalid or duplicate file descriptor in the export manifest.".into());
        }
        // A descriptor must agree with the opt-in flags it was exported under.
        if classify(&file.path, manifest.personal_data).0 != Decision::Included {
            return Err("Export manifest lists a file outside its inclusion policy.".into());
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
    if members != expected.len() + 1 {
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
type StagingPeerHook = Box<dyn Fn(&Path)>;

#[cfg(test)]
thread_local! {
    // Test-only seam invoked after publication and before staging cleanup.
    // Thread-local so a concurrently running test never sees another test's
    // hook, and compiled out of every non-test build.
    static STAGING_PEER_HOOK: std::cell::RefCell<Option<StagingPeerHook>> =
        const { std::cell::RefCell::new(None) };
    static STAGING_PEER_PATH: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn set_staging_peer_hook(hook: Option<StagingPeerHook>) {
    STAGING_PEER_HOOK.with(|slot| *slot.borrow_mut() = hook);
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
        let temp = tempfile::tempdir().unwrap();
        let instance = temp.path().join("instance");
        fs::create_dir(&instance).unwrap();
        let root = SourceDir::open_root(&instance).unwrap().identity().unwrap();
        let plan = ExportPlan {
            profile: projected.clone(),
            personal_data: personal,
            digest: compute_digest(&projected, personal, root, &entries, &manifest, &[]),
            entries,
            manifest,
            included_bytes: 1,
            problems: Vec::new(),
            root,
        };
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
            "game/mods/Ã¼nÃ¯code (1).jar",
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
        write(&root, "game/mods/Ã¼nÃ¯code.jar", b"unicode");
        write(&root, "game/mods/BÃ¼xi (1).jar", b"unicode");
        let profile = profile();
        let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
        // Names the importer rejects are omitted with an explicit reason, never written.
        for path in ["game/mods/Ã¼nÃ¯code.jar", "game/mods/BÃ¼xi (1).jar"] {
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
        let identity = SourceDir::open_root(&root).unwrap().identity().unwrap();
        let plan = ExportPlan {
            profile: plan_profile(),
            personal_data: PersonalData::default(),
            digest: compute_digest(
                &plan_profile(),
                PersonalData::default(),
                identity,
                &entries,
                &manifest,
                &[],
            ),
            entries,
            manifest,
            included_bytes: 1,
            problems: Vec::new(),
            root: identity,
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

    #[cfg(unix)]
    #[test]
    fn a_swapped_source_directory_is_not_followed() {
        use std::os::unix::fs::symlink;
        let temp = instance();
        let root = temp.path().join("instance");
        let profile = profile();
        let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();

        // Replace a scanned directory with a link to a tree holding same-sized
        // files. Opening the planned path must fail rather than read outside.
        let mods = root.join("game/mods");
        fs::rename(&mods, root.join("game/mods-kept")).unwrap();
        let outside = temp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("alpha.jar"), b"other").unwrap();
        fs::write(outside.join("Beta.jar"), b"beta").unwrap();
        symlink(&outside, &mods).unwrap();

        assert!(open_source(&SourceDir::open_root(&root).unwrap(), "game/mods/alpha.jar").is_err());
        let destination = temp.path().join("export.zip");
        let error = write_export(&plan, &profile, &root, &destination, false).unwrap_err();
        assert!(error.contains("Preview again"), "{error}");
        assert!(!destination.exists());
    }

    // The writer opens its own root after the preview, so the pathname could
    // now answer to a different directory object. The plan carries the
    // previewed root's identity, and a different object is refused even when
    // every planned file exists with byte-identical content.
    #[cfg(any(unix, windows))]
    #[test]
    fn writer_refuses_a_root_replaced_at_the_same_path() {
        let temp = instance();
        let root = temp.path().join("instance");
        let profile = profile();
        let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();

        fs::rename(&root, temp.path().join("instance-moved")).unwrap();
        for (path, bytes) in [
            ("game/mods/Beta.jar", b"beta".as_slice()),
            ("game/mods/alpha.jar", b"alpha".as_slice()),
            ("game/shaderpacks/pack.zip", b"shader".as_slice()),
        ] {
            write(&root, path, bytes);
        }
        assert!(root.exists());

        let destination = temp.path().join("export.zip");
        let error = write_export(&plan, &profile, &root, &destination, false).unwrap_err();
        assert!(error.contains("changed after the preview"), "{error}");
        assert!(!destination.exists());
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

    fn review_bytes(files: &[(&str, &[u8])], personal: PersonalData) -> Vec<u8> {
        let manifest = Manifest {
            format: EXPORT_FORMAT.to_owned(),
            profile: plan_profile(),
            personal_data: personal,
            files: files
                .iter()
                .map(|(path, data)| ManifestFile {
                    path: (*path).to_owned(),
                    size: data.len() as u64,
                    sha256: hex::encode(Sha256::digest(data)),
                })
                .collect(),
            excluded: 0,
            omitted: 0,
        };
        let manifest = serde_json::to_vec(&manifest).unwrap();
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(EXPORT_MANIFEST, SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&manifest).unwrap();
        for (path, data) in files {
            zip.start_file(*path, SimpleFileOptions::default()).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn review_rejects_a_local_header_name_that_differs_from_the_central_directory() {
        let bytes = review_bytes(
            &[("game/mods/alpha.jar", b"alpha".as_slice())],
            PersonalData::default(),
        );
        // A writer-produced archive is the control: both headers agree.
        review_export(&bytes).unwrap();

        let header = {
            let mut zip = ZipArchive::new(Cursor::new(bytes.as_slice())).unwrap();
            let entry = zip.by_name("game/mods/alpha.jar").unwrap();
            assert_eq!(entry.name_raw(), b"game/mods/alpha.jar".as_slice());
            entry.header_start() as usize
        };
        // Local file header: 30 fixed bytes, then the member name.
        let name = header + 30;
        assert_eq!(&bytes[name..name + 19], &b"game/mods/alpha.jar"[..]);
        let mut edited = bytes.clone();
        // Same length and still ordinary: only the local spelling differs.
        edited[name..name + 19].copy_from_slice(b"game/mods/bravo.jar");
        assert_ne!(edited, bytes);
        let error = review_export(&edited).unwrap_err();
        assert!(error.contains("inconsistent"), "{error}");
    }

    #[test]
    fn directory_scan_stops_at_the_remaining_allowance() {
        let temp = tempfile::tempdir().unwrap();
        for index in 0..10 {
            write(temp.path(), &format!("entry-{index}"), b"x");
        }
        let dir = SourceDir::open_root(temp.path()).unwrap();
        let (entries, exceeded) = dir.read_entries(3).unwrap();
        assert!(exceeded);
        assert_eq!(entries.len(), 3);
        let (entries, exceeded) = dir.read_entries(10).unwrap();
        assert!(!exceeded);
        assert_eq!(entries.len(), 10);
        let (entries, exceeded) = dir.read_entries(0).unwrap();
        assert!(exceeded);
        assert!(entries.is_empty());
    }

    // `readdir` reports a failure only through `errno`, so the slot is cleared
    // before every call. A clean end therefore stays clean even after an earlier
    // failed syscall left a value behind.
    #[cfg(unix)]
    #[test]
    fn a_clean_end_of_a_listing_is_not_a_read_error() {
        use std::os::unix::ffi::OsStrExt;
        let temp = tempfile::tempdir().unwrap();
        write(temp.path(), "kept.jar", b"kept");
        let missing = temp.path().join("missing");
        // Leave a failed syscall's errno behind, as any earlier call can.
        // SAFETY: the path is NUL-terminated below and opened read-only.
        let failed = unsafe {
            let name = std::ffi::CString::new(missing.as_os_str().as_bytes()).unwrap();
            libc::open(name.as_ptr(), libc::O_RDONLY)
        };
        assert!(failed < 0);
        let dir = SourceDir::open_root(temp.path()).unwrap();
        let (entries, exceeded) = dir.read_entries(10).unwrap();
        assert!(!exceeded);
        assert_eq!(entries.len(), 1);
    }

    // A name can be listed and then removed before its metadata is read, as a
    // rotating log does. The enumeration still reports the name as vanished
    // rather than dropping it; the walk decides what that means.
    #[cfg(unix)]
    #[test]
    fn a_listed_entry_that_vanished_is_reported_not_dropped() {
        let temp = tempfile::tempdir().unwrap();
        write(temp.path(), "kept.jar", b"kept");
        let dir = SourceDir::open_root(temp.path()).unwrap();
        assert!(matches!(dir.child(OsStr::new("rotated.log")), Ok(None)));
        // Other inspection failures still surface instead of being skipped.
        assert_eq!(
            dir.child(OsStr::new("bad\0name")).unwrap_err(),
            Reason::UnreadableEntry
        );
        let (entries, exceeded) = dir.read_entries(10).unwrap();
        assert!(!exceeded);
        assert_eq!(entries.len(), 1);
    }

    // Only content the policy already excludes may disappear without a trace.
    // Anything else could have been exported, so its disappearance is reported
    // instead of silently shrinking the preview.
    #[cfg(unix)]
    #[test]
    fn a_vanished_entry_is_reported_unless_policy_excludes_it() {
        let personal = PersonalData::default();
        assert!(vanished_entry("game/logs/latest.log".to_owned(), personal).is_none());
        assert!(vanished_entry("game/assets/objects/blob".to_owned(), personal).is_none());
        let omitted = vanished_entry("game/mods/alpha.jar".to_owned(), personal).unwrap();
        assert_eq!(omitted.decision, Decision::Omitted);
        assert_eq!(omitted.reason, Reason::UnreadableEntry);
        assert!(vanished_entry("game/unknown.dat".to_owned(), personal).is_some());
        let selected = PersonalData {
            saves: true,
            ..PersonalData::default()
        };
        assert!(vanished_entry("game/saves/world/level.dat".to_owned(), selected).is_some());
        let not_selected = PersonalData::default();
        assert!(vanished_entry("game/saves/world/level.dat".to_owned(), not_selected).is_none());
    }

    // One successful `GetFileInformationByHandleEx` call returns only the entries
    // that fit its buffer, so a directory larger than one batch must be read to
    // the end and the scan allowance must carry across batches.
    #[cfg(windows)]
    #[test]
    fn windows_enumeration_continues_past_the_first_batch() {
        let temp = tempfile::tempdir().unwrap();
        // 600 names of 79 characters need roughly 136 KiB of directory records,
        // more than the first 64 KiB batch can hold.
        let name = |index: usize| format!("{index:04}-{}.jar", "e".repeat(70));
        for index in 0..600 {
            write(temp.path(), &name(index), b"x");
        }
        let dir = SourceDir::open_root(temp.path()).unwrap();
        let (entries, exceeded) = dir.read_entries(MAX_SCANNED).unwrap();
        assert!(!exceeded, "the whole directory fits the allowance");
        assert_eq!(entries.len(), 600);
        let (entries, exceeded) = dir.read_entries(300).unwrap();
        assert!(exceeded, "the allowance was exceeded in a later batch");
        assert_eq!(entries.len(), 300);
    }

    // `.` and `..` are removed from a batch before it is returned, so a batch
    // that named only them is empty. Emptiness is not the end of the
    // enumeration: only `ERROR_NO_MORE_FILES` is, so the next batch must still
    // be requested and its name returned.
    #[cfg(windows)]
    #[test]
    fn a_dot_only_batch_does_not_end_windows_enumeration() {
        use std::collections::VecDeque;

        // One `FILE_FULL_DIR_INFO` record: 68 header bytes plus the name.
        fn record(name: &str, next: u32) -> Vec<u8> {
            let units: Vec<u16> = name.encode_utf16().collect();
            let mut record = vec![0u8; 68 + units.len() * 2];
            record[0..4].copy_from_slice(&next.to_le_bytes());
            record[60..64].copy_from_slice(&(units.len() as u32 * 2).to_le_bytes());
            for (index, unit) in units.iter().enumerate() {
                record[68 + index * 2..70 + index * 2].copy_from_slice(&unit.to_le_bytes());
            }
            record
        }
        // A successful call: `done` stays false whatever the batch held.
        let parsed = |names: &[(&str, u32)]| {
            let mut buffer = Vec::new();
            for (name, next) in names {
                buffer.extend(record(name, *next));
            }
            let (entries, exceeded) = windows::entries(&buffer, 10).unwrap();
            windows::Listing::Batch(windows::Batch {
                entries,
                exceeded,
                done: false,
            })
        };

        let dot_only = parsed(&[(".", 70), ("..", 0)]);
        let real = parsed(&[("real.jar", 0)]);
        let end = windows::Listing::Batch(windows::Batch {
            entries: Vec::new(),
            exceeded: false,
            done: true,
        });
        let mut batches = VecDeque::from([dot_only, real, end]);

        let temp = tempfile::tempdir().unwrap();
        let dir = SourceDir::open_root(temp.path()).unwrap();
        let mut calls = 0;
        let (entries, exceeded) = dir
            .read_entries_with(10, |_, _, _| {
                calls += 1;
                Ok(batches.pop_front().expect("batches exhausted"))
            })
            .unwrap();
        assert_eq!(calls, 3, "the empty batch must not end the walk");
        assert!(!exceeded);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, OsString::from("real.jar"));
    }

    #[test]
    fn entries_are_classified_from_the_directory_handle() {
        let temp = tempfile::tempdir().unwrap();
        write(temp.path(), "file.jar", b"abcde");
        fs::create_dir(temp.path().join("nested")).unwrap();
        let dir = SourceDir::open_root(temp.path()).unwrap();
        // The listing comes from the handle and carries every entry's kind and
        // size, so classification never resolves a pathname after a check.
        let (entries, exceeded) = dir.read_entries(10).unwrap();
        assert!(!exceeded);
        assert_eq!(entries.len(), 2, "{entries:?}");
        let kind = |name: &str| {
            entries
                .iter()
                .find(|(entry, _)| entry.to_str() == Some(name))
                .map(|(_, child)| child)
        };
        assert!(matches!(kind("file.jar"), Some(Child::File { len: 5 })));
        assert!(matches!(kind("nested"), Some(Child::Dir)));
        // Descending goes through the parent handle, not a joined pathname.
        let nested = dir.open_child(OsStr::new("nested")).unwrap();
        let (entries, exceeded) = nested.read_entries(10).unwrap();
        assert!(!exceeded);
        assert!(entries.is_empty());
    }

    /// Create a directory link. Unix uses `symlink`; Windows uses a junction,
    /// which needs no privilege. Returns false where the platform refuses.
    fn link_dir(target: &Path, link: &Path) -> bool {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, link).is_ok();
        #[cfg(windows)]
        {
            std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .map(|output| output.status.success())
                .unwrap_or(false)
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (target, link);
            false
        }
    }

    #[test]
    fn a_link_in_the_middle_is_never_enumerated_or_read() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("instance");
        write(&root, "game/mods/alpha.jar", b"alpha");
        let outside = temp.path().join("outside");
        write(&outside, "mods/sentinel.jar", b"CANARY-OUTSIDE");
        // Replace a real directory with a link to a tree outside the instance.
        fs::remove_dir_all(root.join("game/mods")).unwrap();
        if !link_dir(&outside, &root.join("game/mods")) {
            // The platform refuses to create the link, so the scenario cannot be
            // built here.
            return;
        }
        let plan = plan_export(&root, &profile(), PersonalData::default()).unwrap();
        // The link is reported and never entered: no name from the outside tree
        // reaches the preview or the archive.
        assert!(plan
            .entries
            .iter()
            .any(|entry| entry.path == "game/mods" && entry.reason == Reason::LinkedEntry));
        assert!(plan
            .entries
            .iter()
            .all(|entry| !entry.path.contains("sentinel")));
        assert!(plan.included().next().is_none(), "{:?}", included(&plan));
        let destination = temp.path().join("export.zip");
        write_export(&plan, &profile(), &root, &destination, false).unwrap();
        let bytes = fs::read(&destination).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("CANARY-OUTSIDE"));
    }

    // White box: the held directory's own pathname can be replaced by a junction
    // to another directory *inside* the same instance after it was listed.
    // Containment alone accepts that target, so the open must also prove that the
    // object it reached is a child of the handle that named it.
    #[cfg(windows)]
    #[test]
    fn an_in_root_junction_swap_after_listing_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("instance");
        write(&root, "mods/alpha.jar", b"listed");
        write(&root, "spare/alpha.jar", b"CANARY-OTHER-OBJECT");
        let dir = SourceDir::open_root(&root).unwrap();
        let held = dir.open_child(OsStr::new("mods")).unwrap();
        fs::rename(root.join("mods"), root.join("mods-held")).unwrap();
        if !link_dir(&root.join("spare"), &root.join("mods")) {
            // The platform refuses to create a junction, so the scenario cannot
            // be built here.
            return;
        }
        assert_eq!(
            held.open_file(OsStr::new("alpha.jar")).unwrap_err(),
            Reason::LinkedEntry
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_parent_and_same_compare_canonical_paths() {
        let units = |path: &str| -> Vec<u16> { path.encode_utf16().collect() };
        assert_eq!(
            windows::parent_of(&units(r"\\?\C:\game\instance\mods\a.jar")),
            Some(&units(r"\\?\C:\game\instance\mods")[..])
        );
        assert_eq!(
            windows::parent_of(&units(r"\\?\C:\a.jar")),
            Some(&units(r"\\?\C:")[..])
        );
        // Case and a trailing separator never change the answer.
        assert!(windows::same(
            &units(r"\\?\C:\game"),
            &units(r"\\?\C:\GAME\")
        ));
        assert!(!windows::same(
            &units(r"\\?\C:\game"),
            &units(r"\\?\C:\game\mods")
        ));
        assert!(!windows::same(
            &units(r"\\?\C:\game\mods"),
            &units(r"\\?\C:\game\mods-elsewhere")
        ));
    }

    // White box: the containment boundary itself rejects an ordinary directory
    // that is outside the instance even though it carries no reparse point, which
    // is the case a component swapped for a junction between the listing and the
    // open produces on Windows.
    #[cfg(windows)]
    #[test]
    fn windows_containment_requires_a_component_boundary() {
        let units = |path: &str| -> Vec<u16> { path.encode_utf16().collect() };
        let root = units(r"\\?\C:\game\instance");
        assert!(windows::within(&root, &units(r"\\?\C:\game\instance")));
        assert!(windows::within(
            &root,
            &units(r"\\?\C:\GAME\instance\mods\a.jar")
        ));
        // A shared name prefix is not containment.
        assert!(!windows::within(
            &root,
            &units(r"\\?\C:\game\instance-elsewhere\a.jar")
        ));
        assert!(!windows::within(&root, &units(r"\\?\C:\game")));
        // A trailing separator on the boundary does not widen it.
        let trailing = units(r"\\?\C:\game\instance\");
        assert!(windows::within(
            &trailing,
            &units(r"\\?\C:\game\instance\mods")
        ));
        assert!(!windows::within(
            &trailing,
            &units(r"\\?\C:\game\instance-elsewhere")
        ));
    }

    #[cfg(windows)]
    #[test]
    fn windows_containment_refuses_an_ordinary_directory_outside_the_root() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("instance");
        fs::create_dir_all(root.join("game/mods")).unwrap();
        let outside = temp.path().join("outside");
        write(&outside, "nested/other.jar", b"other");
        write(&outside, "leaked.jar", b"leaked");
        let boundary = SourceDir::open_root(&root).unwrap().boundary.clone();
        let smuggled = {
            use std::os::windows::io::AsRawHandle;
            let dir = open_dir_handle(&outside).unwrap();
            let at = windows::canonical(dir.as_raw_handle()).unwrap();
            SourceDir { dir, at, boundary }
        };
        assert!(matches!(
            smuggled.open_child(OsStr::new("nested")),
            Err(Reason::LinkedEntry)
        ));
        assert!(matches!(
            smuggled.open_file(OsStr::new("leaked.jar")),
            Err(Reason::LinkedEntry)
        ));
    }

    #[test]
    fn depth_limit_has_its_own_reason() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("instance");
        let mut rel = String::from("game/mods");
        for index in 0..MAX_DEPTH + 2 {
            rel.push_str(&format!("/d{index}"));
        }
        write(&root, &format!("{rel}/deep.jar"), b"deep");
        let plan = plan_export(&root, &profile(), PersonalData::default()).unwrap();
        assert!(plan
            .entries
            .iter()
            .any(|entry| entry.decision == Decision::Omitted && entry.reason == Reason::TooDeep));
        assert!(!plan
            .entries
            .iter()
            .any(|entry| entry.path.ends_with("deep.jar")));
    }

    #[test]
    fn case_alias_directories_are_omitted() {
        let entry = |path: &str| ExportEntry {
            path: path.into(),
            decision: Decision::Included,
            reason: Reason::PortableContent,
            size: 1,
            sha256: Some("a".into()),
        };
        let mut entries = vec![
            entry("game/mods/Lib/a.jar"),
            entry("game/mods/lib/b.jar"),
            entry("game/mods/shared/x.jar"),
            entry("game/mods/shared/y.jar"),
        ];
        resolve_collisions(&mut entries);
        // The importer folds these to one directory with two spellings.
        assert_eq!(entries[0].decision, Decision::Omitted);
        assert_eq!(entries[1].decision, Decision::Omitted);
        assert_eq!(entries[0].reason, Reason::CaseCollision);
        assert_eq!(entries[1].reason, Reason::CaseCollision);
        // Several files below one spelling still travel.
        assert_eq!(entries[2].decision, Decision::Included);
        assert_eq!(entries[3].decision, Decision::Included);
    }

    #[test]
    fn hashing_charges_exactly_the_bytes_read() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(root, "game/mods/alpha.jar", b"alpha");
        let mut entry = ExportEntry {
            path: "game/mods/alpha.jar".into(),
            decision: Decision::Included,
            reason: Reason::PortableContent,
            size: 5,
            sha256: None,
        };
        let mut remaining = 10;
        hash_source(
            &SourceDir::open_root(root).unwrap(),
            &mut entry,
            &mut remaining,
        )
        .unwrap();
        assert_eq!(remaining, 5);
        assert!(entry.sha256.is_some());
    }

    #[cfg(unix)]
    #[test]
    fn hashing_uses_the_root_the_preview_opened() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("instance");
        write(&root, "game/mods/alpha.jar", b"original");
        let opened = SourceDir::open_root(&root).unwrap();
        let mut entry = ExportEntry {
            path: "game/mods/alpha.jar".into(),
            decision: Decision::Included,
            reason: Reason::PortableContent,
            size: 8,
            sha256: None,
        };
        // The pathname is freed and a different tree with a same-size file takes
        // it. Hashing must still read the root this call opened, not the new
        // directory that now answers to the same name.
        fs::rename(&root, temp.path().join("instance-moved")).unwrap();
        write(&root, "game/mods/alpha.jar", b"swapped!");
        let mut remaining = 100;
        hash_source(&opened, &mut entry, &mut remaining).unwrap();
        assert_eq!(entry.sha256, Some(hex::encode(Sha256::digest(b"original"))));
    }

    #[test]
    fn clearing_reported_problems_invalidates_the_plan() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("instance");
        write(&root, "game/mods/alpha.jar", b"alpha");
        File::create(root.join("game/mods/big.jar"))
            .unwrap()
            .set_len(MAX_ARCHIVE + 1)
            .unwrap();
        let profile = profile();
        let mut plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
        assert!(!plan.problems.is_empty());
        plan.problems.clear();
        let destination = temp.path().join("export.zip");
        let error = write_export(&plan, &profile, &root, &destination, false).unwrap_err();
        assert!(error.contains("no longer matches"), "{error}");
        assert!(!destination.exists());
    }

    #[test]
    fn a_stale_temporary_file_is_never_removed() {
        let temp = instance();
        let root = temp.path().join("instance");
        let profile = profile();
        let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
        let stale = temp.path().join(".carbon-export-1-1.carbon-export-tmp");
        fs::write(&stale, b"not ours").unwrap();
        let destination = temp.path().join("export.zip");
        write_export(&plan, &profile, &root, &destination, false).unwrap();
        assert_eq!(fs::read(&stale).unwrap(), b"not ours");
        let leftovers: Vec<String> = fs::read_dir(temp.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| {
                name.ends_with(".carbon-export-tmp")
                    && name != ".carbon-export-1-1.carbon-export-tmp"
            })
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn staging_cleanup_does_not_delete_a_peer_file_after_replace_rename() {
        let temp = instance();
        let root = temp.path().join("instance");
        let profile = profile();
        let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
        let destination = temp.path().join("export.zip");
        // Establish an initial destination so the replace=true path is taken.
        write_export(&plan, &profile, &root, &destination, false).unwrap();
        assert!(destination.exists());

        set_staging_peer_hook(Some(Box::new(|staging| {
            // A distinct synthetic file a peer creates at the staging pathname
            // once the successful rename has freed it.
            fs::write(staging, b"peer-owned-distinct").unwrap();
            STAGING_PEER_PATH.with(|slot| *slot.borrow_mut() = Some(staging.to_path_buf()));
        })));
        let result = write_export(&plan, &profile, &root, &destination, true);
        set_staging_peer_hook(None);

        assert!(result.is_ok(), "{result:?}");
        review_export(&fs::read(&destination).unwrap()).unwrap();
        let peer = STAGING_PEER_PATH
            .with(|slot| slot.borrow().clone())
            .expect("the peer hook ran");
        // Correct behavior: the peer-created file must remain untouched.
        assert!(peer.exists(), "cleanup deleted a peer file");
        assert_eq!(fs::read(&peer).unwrap(), b"peer-owned-distinct");
    }

    // The write-failure and hard-link cleanup paths unlink a pathname, so the
    // name is checked against the identity of the staging file this call
    // created. A peer file that replaced the name must survive, even at the
    // same size.
    #[cfg(any(unix, windows))]
    #[test]
    fn staging_cleanup_removes_only_the_entry_it_reserved() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(".carbon-export-owned.carbon-export-tmp");

        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let owned = Staging {
            path: path.clone(),
            identity: handle_identity(&file).unwrap(),
        };
        drop(file);
        owned.remove();
        assert!(!path.exists(), "the owned staging entry is removed");

        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let reserved = Staging {
            path: path.clone(),
            identity: handle_identity(&file).unwrap(),
        };
        file.write_all(b"ours").unwrap();
        drop(file);
        // The substitute is written at its own name and then renamed over the
        // freed one. Writing it at `path` after unlinking would let Linux tmpfs
        // hand the freed inode straight back, so the substitution would keep the
        // reserved identity and prove nothing.
        let peer = temp.path().join("peer-source");
        fs::write(&peer, b"peer").unwrap();
        fs::remove_file(&path).unwrap();
        fs::rename(&peer, &path).unwrap();
        assert_ne!(
            path_identity(&path).unwrap(),
            reserved.identity,
            "the substituted file must have a distinct OS file identity"
        );
        reserved.remove();
        assert_eq!(
            fs::read(&path).unwrap(),
            b"peer",
            "cleanup deleted a substituted file of the same size"
        );
    }

    #[test]
    fn reserved_temporary_files_are_unique_and_exclusive() {
        let temp = tempfile::tempdir().unwrap();
        let destination = temp.path().join("export.zip");
        let (first, first_file) = reserve_temp(temp.path(), &destination).unwrap();
        let (second, second_file) = reserve_temp(temp.path(), &destination).unwrap();
        assert_ne!(first.path, second.path);
        assert!(first.path.exists());
        assert!(second.path.exists());
        // The staging name never embeds the destination, so it stays short even
        // when the chosen destination component is legal but long.
        for path in [&first.path, &second.path] {
            assert!(path.file_name().unwrap().len() <= 64, "{path:?}");
        }
        let error = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&first.path)
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        drop((first_file, second_file));
        fs::remove_file(first.path).unwrap();
        fs::remove_file(second.path).unwrap();
    }

    // Reservation takes cleanup ownership at `create_new`, before the identity
    // is recorded. A reservation whose identity lookup failed is discarded, but
    // only while the name still resolves to the file this call created, so a
    // peer-substituted pathname survives.
    #[cfg(any(unix, windows))]
    #[test]
    fn an_unidentified_reservation_is_discarded_only_while_it_is_ours() {
        let temp = tempfile::tempdir().unwrap();
        let destination = temp.path().join("export.zip");

        let (staged, file) = reserve_temp(temp.path(), &destination).unwrap();
        let path = staged.path.clone();
        discard_reserved(&path, &file);
        assert!(!path.exists(), "the unidentified reservation is removed");

        let (staged, file) = reserve_temp(temp.path(), &destination).unwrap();
        let path = staged.path.clone();
        let peer = temp.path().join("peer-source");
        fs::write(&peer, b"peer-owned").unwrap();
        fs::remove_file(&path).unwrap();
        fs::rename(&peer, &path).unwrap();
        discard_reserved(&path, &file);
        assert_eq!(
            fs::read(&path).unwrap(),
            b"peer-owned",
            "discard deleted a substituted file"
        );
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_staging_candidate_matching_the_destination_is_skipped() {
        let temp = tempfile::tempdir().unwrap();
        let process = 0x51u32;
        let destination = temp.path().join(staging_name(process, 0));
        let mut sequence = 0u64;
        let (staged, file) = reserve_temp_with(temp.path(), &destination, process, || {
            let current = sequence;
            sequence += 1;
            current
        })
        .unwrap();
        assert_ne!(staged.path, destination);
        assert!(
            !destination.exists(),
            "staging must not create the chosen destination"
        );
        drop(file);
        fs::remove_file(staged.path).unwrap();
    }

    #[test]
    fn a_staging_shaped_destination_keeps_its_archive() {
        let temp = instance();
        let root = temp.path().join("instance");
        let profile = profile();
        let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
        let destination = temp.path().join(staging_name(std::process::id(), 0));
        for replace in [false, true] {
            write_export(&plan, &profile, &root, &destination, replace).unwrap();
            assert!(destination.exists(), "replace={replace}");
            let bytes = fs::read(&destination).unwrap();
            review_export(&bytes).unwrap();
        }
    }

    // A 240-byte basename is legal on ext4, APFS and NTFS, but the former
    // staging name embedded it and grew past the 255-byte per-component limit,
    // so a valid destination could never be exported.
    #[test]
    fn a_long_but_legal_destination_component_is_exported() {
        let temp = instance();
        let root = temp.path().join("instance");
        let profile = profile();
        let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
        let name = format!("{}.zip", "e".repeat(236));
        assert_eq!(name.len(), 240);
        let destination = temp.path().join(&name);
        write_export(&plan, &profile, &root, &destination, false).unwrap();
        let bytes = fs::read(&destination).unwrap();
        review_export(&bytes).unwrap();
    }

    #[test]
    fn publication_refuses_an_unexpected_destination() {
        let temp = tempfile::tempdir().unwrap();
        let staged = temp.path().join(".staged.carbon-export-tmp");
        fs::write(&staged, b"new").unwrap();
        let destination = temp.path().join("export.zip");
        fs::write(&destination, b"old").unwrap();
        let error = publish_export(&staged, &destination, false).unwrap_err();
        assert!(error.contains("appeared"), "{error}");
        assert_eq!(fs::read(&destination).unwrap(), b"old");
        assert!(staged.exists(), "the caller removes the temp it owns");

        fs::remove_file(&destination).unwrap();
        publish_export(&staged, &destination, false).unwrap();
        assert_eq!(fs::read(&destination).unwrap(), b"new");
    }

    #[test]
    fn failed_no_replace_link_keeps_the_destination_and_never_renames() {
        let temp = tempfile::tempdir().unwrap();
        let staged = temp.path().join(".staged.carbon-export-tmp");
        fs::write(&staged, b"new").unwrap();
        let destination = temp.path().join("export.zip");
        fs::write(&destination, b"old").unwrap();

        let error = publish_export_with(&staged, &destination, false, |_, _| {
            Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
        })
        .unwrap_err();
        assert!(error.contains("Nothing was overwritten"), "{error}");
        assert_eq!(fs::read(&destination).unwrap(), b"old");
        assert_eq!(
            fs::read(&staged).unwrap(),
            b"new",
            "the caller removes the staged archive it owns"
        );
    }

    #[test]
    fn failed_no_replace_link_does_not_publish_a_partial_archive() {
        let temp = tempfile::tempdir().unwrap();
        let staged = temp.path().join(".staged.carbon-export-tmp");
        fs::write(&staged, b"new").unwrap();
        let destination = temp.path().join("export.zip");

        let error = publish_export_with(&staged, &destination, false, |_, _| {
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        })
        .unwrap_err();
        assert!(error.contains("Nothing was overwritten"), "{error}");
        assert!(
            fs::symlink_metadata(&destination).is_err(),
            "a failed link must not fall back to rename"
        );
        assert_eq!(fs::read(&staged).unwrap(), b"new");
    }

    #[test]
    fn failed_publication_keeps_the_previous_archive() {
        let temp = tempfile::tempdir().unwrap();
        let destination = temp.path().join("export.zip");
        fs::write(&destination, b"old").unwrap();
        let error =
            publish_export(&temp.path().join("missing.tmp"), &destination, true).unwrap_err();
        assert!(error.contains("publish"), "{error}");
        assert_eq!(fs::read(&destination).unwrap(), b"old");

        // End to end: a source changed after the preview aborts before publication.
        let temp = instance();
        let root = temp.path().join("instance");
        let profile = profile();
        let plan = plan_export(&root, &profile, PersonalData::default()).unwrap();
        let destination = temp.path().join("export.zip");
        write_export(&plan, &profile, &root, &destination, false).unwrap();
        let original = fs::read(&destination).unwrap();
        write(&root, "game/mods/alpha.jar", b"changed");
        let error = write_export(&plan, &profile, &root, &destination, true).unwrap_err();
        assert!(error.contains("Preview again"), "{error}");
        assert_eq!(fs::read(&destination).unwrap(), original);
    }

    #[test]
    fn review_rejects_more_declared_bytes_than_the_archive_limit() {
        let block = vec![0u8; 9 * 1024 * 1024];
        let bytes = review_bytes(
            &[
                ("game/mods/a.jar", &block[..]),
                ("game/mods/b.jar", &block[..]),
            ],
            PersonalData::default(),
        );
        // The stored archive stays small because both members compress well.
        assert!((bytes.len() as u64) < MAX_ARCHIVE);
        let error = review_export(&bytes).unwrap_err();
        assert!(error.contains("16 MiB"), "{error}");
    }

    #[test]
    fn review_rejects_conflicting_archive_paths() {
        let bytes = review_bytes(
            &[
                ("game/mods/tree", b"x".as_slice()),
                ("game/mods/tree/child.jar", b"y".as_slice()),
            ],
            PersonalData::default(),
        );
        let error = review_export(&bytes).unwrap_err();
        assert!(error.contains("conflicting"), "{error}");

        let bytes = review_bytes(
            &[
                ("game/mods/Lib/a.jar", b"a".as_slice()),
                ("game/mods/lib/b.jar", b"b".as_slice()),
            ],
            PersonalData::default(),
        );
        assert!(review_export(&bytes).is_err());
    }

    #[test]
    fn review_rejects_files_that_contradict_the_opt_in_flags() {
        let path = "game/saves/world/level.dat";
        let bytes = review_bytes(&[(path, b"world".as_slice())], PersonalData::default());
        let error = review_export(&bytes).unwrap_err();
        assert!(error.contains("inclusion policy"), "{error}");
        let selected = PersonalData {
            saves: true,
            ..PersonalData::default()
        };
        assert!(review_export(&review_bytes(&[(path, b"world".as_slice())], selected)).is_ok());
    }

    // macOS APFS rejects member names that are not valid UTF-8 with EILSEQ, so a
    // fixture built from raw 0xFF/0xFE bytes only exists on filesystems that
    // permit arbitrary bytes. Keep the assertion; gate the platform.
    #[cfg(target_os = "linux")]
    #[test]
    fn distinct_undecodable_names_are_both_reported() {
        use std::{ffi::OsString, os::unix::ffi::OsStringExt};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("instance");
        let mods = root.join("game/mods");
        fs::create_dir_all(&mods).unwrap();
        for byte in [0xffu8, 0xfe] {
            fs::write(mods.join(OsString::from_vec(vec![b'x', byte])), b"invalid").unwrap();
        }
        let plan = plan_export(&root, &profile(), PersonalData::default()).unwrap();
        // Both render as the same lossy string but remain distinct omissions.
        assert_eq!(plan.omitted().count(), 2);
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

    #[cfg(windows)]
    #[test]
    fn windows_entries_decodes_utf16_on_misaligned_subslice() {
        // Build one valid, non-overlapping directory record by hand.
        // The filename begins at byte 68, within FullDirHeader's padding.
        let mut record = vec![0u8; 72 + 2];
        // file_name_length = 2 at offset 60.
        record[60..64].copy_from_slice(&2u32.to_le_bytes());
        record[68] = 0x78;
        record[69] = 0x00;

        // Choose the offset based on the allocation's actual address.
        let mut storage = vec![0u8; record.len() + 1];
        let start = usize::from((storage.as_ptr() as usize).is_multiple_of(2));
        storage[start..start + record.len()].copy_from_slice(&record);
        let buffer = &storage[start..start + record.len()];
        assert_eq!(
            buffer.as_ptr() as usize % 2,
            1,
            "subslice must be misaligned"
        );
        assert_eq!(buffer.len(), record.len());

        let (entries, exceeded) = windows::entries(buffer, 10).unwrap();
        assert!(!exceeded);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, OsString::from("x"));
    }
}
