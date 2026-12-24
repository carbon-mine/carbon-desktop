// SPDX-License-Identifier: MPL-2.0
//! Destination validation and atomic publish for the support bundle.
//!
//! Every shape and parent check runs before any filesystem mutation. The
//! archive is written to a same-directory scratch file with `create_new` and
//! `sync_all`, then published atomically: a no-clobber move that fails when
//! the destination exists for [`Overwrite::Refuse`], and a replacing rename
//! for [`Overwrite::ReplaceConfirmed`]. The immediate parent is checked, not
//! every ancestor, because ordinary Windows profile directories can
//! themselves be junctions.

use super::{BundleFile, ExportError, Overwrite, SupportBundlePreview, WindowFingerprint};
use crate::DiagnosticsSnapshot;
#[cfg(unix)]
use std::fs::File;
use std::fs::{self, OpenOptions};
use std::io::{Cursor, Write};
use std::path::{Component, Path};
use uuid::Uuid;
use zip::{write::SimpleFileOptions, CompressionMethod, DateTime, ZipWriter};

/// Builds the deterministic ZIP in memory.
///
/// Order, names, compression, fixed timestamp and permissions are fixed so the
/// same files always produce the same archive bytes.
pub(super) fn encode_zip(files: &[BundleFile]) -> Result<Vec<u8>, ExportError> {
    let modified = DateTime::from_date_and_time(1980, 1, 1, 0, 0, 0)
        .expect("the fixed DOS timestamp is valid");
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(modified)
        .unix_permissions(0o600);

    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for file in files {
        writer
            .start_file(file.name, options)
            .map_err(|_| ExportError::WriteFailed)?;
        writer
            .write_all(&file.bytes)
            .map_err(|_| ExportError::WriteFailed)?;
    }
    writer
        .finish()
        .map(|cursor| cursor.into_inner())
        .map_err(|_| ExportError::WriteFailed)
}

/// Publishes a preview after validation. No fault hook.
pub(super) fn publish(
    preview: &SupportBundlePreview,
    current: &DiagnosticsSnapshot,
    destination: &Path,
    overwrite: Overwrite,
) -> Result<(), ExportError> {
    publish_with(preview, current, destination, overwrite, no_fault, no_fault)
}

fn no_fault() -> Result<(), ExportError> {
    Ok(())
}

/// Testable publish path. Hooks fail at deterministic points without a
/// production static or a public test-only branch.
pub(super) fn publish_with(
    preview: &SupportBundlePreview,
    current: &DiagnosticsSnapshot,
    destination: &Path,
    overwrite: Overwrite,
    before_publish: fn() -> Result<(), ExportError>,
    before_parent_sync: fn() -> Result<(), ExportError>,
) -> Result<(), ExportError> {
    if WindowFingerprint::of(current) != preview.window() {
        return Err(ExportError::PreviewStale);
    }

    validate_destination_shape(destination)?;

    let Some(parent) = destination.parent() else {
        return Err(ExportError::UnsafeParent);
    };
    if !ordinary_directory(parent) {
        return Err(ExportError::UnsafeParent);
    }

    let destination_exists = match fs::symlink_metadata(destination) {
        Ok(metadata) => {
            if !metadata.file_type().is_file() || is_link_or_reparse(&metadata) {
                return Err(ExportError::UnsafeDestination);
            }
            true
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => return Err(ExportError::UnsafeDestination),
    };

    if destination_exists && overwrite == Overwrite::Refuse {
        return Err(ExportError::DestinationExists);
    }

    let scratch = parent.join(format!(".carbon-support-{}.tmp", Uuid::new_v4().simple()));

    let result = (|| {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        {
            let mut file = options
                .open(&scratch)
                .map_err(|_| ExportError::WriteFailed)?;
            file.write_all(&preview.archive)
                .map_err(|_| ExportError::WriteFailed)?;
            file.sync_all().map_err(|_| ExportError::WriteFailed)?;
        }
        // The handle is closed before publishing: Windows cannot rename an open file.

        before_publish()?;

        // Re-check immediately before publish: the destination may have changed
        // while the scratch file was being written.
        validate_destination_shape(destination)?;
        match fs::symlink_metadata(destination) {
            Ok(metadata) => {
                if !metadata.file_type().is_file() || is_link_or_reparse(&metadata) {
                    return Err(ExportError::UnsafeDestination);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(ExportError::UnsafeDestination),
        }

        // Publication itself is the overwrite guard: under `Refuse` a
        // destination created after the checks above fails the publication
        // instead of being replaced.
        if overwrite == Overwrite::Refuse {
            publish_no_clobber(&scratch, destination)?;
        } else {
            fs::rename(&scratch, destination).map_err(|_| ExportError::PublishFailed)?;
        }

        before_parent_sync().map_err(|_| ExportError::SyncFailed)?;
        sync_parent(parent)
    })();

    if result.is_err() {
        let _ = fs::remove_file(&scratch);
    }
    result
}

/// Publishes the scratch file without ever replacing an existing destination.
///
/// The call itself is the no-clobber guard: it fails when the destination
/// exists at publication time, so a file created after the checks above is
/// refused as [`ExportError::DestinationExists`] instead of replaced. Only
/// ordinary files reach this call; the re-check above refuses directories and
/// links first.
#[cfg(windows)]
fn publish_no_clobber(scratch: &Path, destination: &Path) -> Result<(), ExportError> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};

    // Named constants only: `MOVEFILE_REPLACE_EXISTING` (the one flag that
    // would let this call replace an existing destination) stays absent, so
    // the move fails when the destination exists at publication time.
    let to_wide = |path: &Path| -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    };
    let scratch_wide = to_wide(scratch);
    let destination_wide = to_wide(destination);
    // The scratch handle is closed above; the OS only fills the BOOL here.
    let published = unsafe {
        MoveFileExW(
            scratch_wide.as_ptr(),
            destination_wide.as_ptr(),
            MOVEFILE_WRITE_THROUGH,
        )
    };
    if published == 0 {
        let error = std::io::Error::last_os_error();
        return match error.kind() {
            std::io::ErrorKind::AlreadyExists => Err(ExportError::DestinationExists),
            _ => Err(ExportError::PublishFailed),
        };
    }
    Ok(())
}

/// POSIX has no no-clobber rename in `std`, so publication links the scratch
/// onto the destination: a link cannot be created over an existing name and is
/// atomic, and the now-redundant scratch name is dropped once the link exists.
#[cfg(unix)]
fn publish_no_clobber(scratch: &Path, destination: &Path) -> Result<(), ExportError> {
    if let Err(error) = fs::hard_link(scratch, destination) {
        return match error.kind() {
            std::io::ErrorKind::AlreadyExists => Err(ExportError::DestinationExists),
            _ => Err(ExportError::PublishFailed),
        };
    }
    let _ = fs::remove_file(scratch);
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn publish_no_clobber(_scratch: &Path, _destination: &Path) -> Result<(), ExportError> {
    Err(ExportError::PublishFailed)
}

/// Validates a destination path shape (S1-S7). Never touches the filesystem.
pub(super) fn validate_destination_shape(destination: &Path) -> Result<(), ExportError> {
    // S1: absolute, rooted, and no unsupported prefix.
    if !destination.is_absolute() || !destination.has_root() {
        return Err(ExportError::UnsafeDestination);
    }
    #[cfg(windows)]
    validate_windows_prefix(destination)?;
    #[cfg(unix)]
    match destination.components().next() {
        Some(std::path::Component::RootDir) => {}
        _ => return Err(ExportError::UnsafeDestination),
    }

    // S3: no parent or current-dir component, and no empty component.
    // `Path` normalizes repeated separators, so the raw string is checked too.
    if destination
        .components()
        .any(|component| matches!(component, Component::CurDir | Component::ParentDir))
    {
        return Err(ExportError::UnsafeDestination);
    }
    if has_forbidden_component(&destination.to_string_lossy()) {
        return Err(ExportError::UnsafeDestination);
    }

    // A trailing separator is not a file name even though `Path::file_name`
    // silently ignores it.
    let raw = destination.to_string_lossy();
    if raw.ends_with('/') || raw.ends_with('\\') {
        return Err(ExportError::UnsafeDestination);
    }

    // S2: a real, Unicode, non-dot file name.
    let Some(name) = destination.file_name().and_then(|name| name.to_str()) else {
        return Err(ExportError::UnsafeDestination);
    };
    if name.is_empty() || name == "." || name == ".." {
        return Err(ExportError::UnsafeDestination);
    }

    // S3: no control characters.
    if name
        .chars()
        .any(|character| character <= '\u{1f}' || character == '\u{7f}')
    {
        return Err(ExportError::UnsafeDestination);
    }

    // S4: the Windows-invalid set, applied on every platform.
    if name.chars().any(|character| {
        matches!(
            character,
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
        )
    }) {
        return Err(ExportError::UnsafeDestination);
    }

    // S5: no trailing dot or space.
    if name.ends_with('.') || name.ends_with(' ') {
        return Err(ExportError::UnsafeDestination);
    }

    // S6: a `.zip` extension with a non-empty stem.
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return Err(ExportError::UnsafeDestination);
    };
    if stem.is_empty() || !extension.eq_ignore_ascii_case("zip") {
        return Err(ExportError::UnsafeDestination);
    }

    // S7: Windows reserved DOS device names.
    #[cfg(windows)]
    if is_windows_reserved(name) {
        return Err(ExportError::UnsafeDestination);
    }

    Ok(())
}

#[cfg(windows)]
fn validate_windows_prefix(destination: &Path) -> Result<(), ExportError> {
    use std::path::Prefix;

    match destination.components().next() {
        Some(std::path::Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(_) | Prefix::VerbatimDisk(_) => Ok(()),
            Prefix::UNC(_, _)
            | Prefix::VerbatimUNC(_, _)
            | Prefix::DeviceNS(_)
            | Prefix::Verbatim(_) => Err(ExportError::UnsafeDestination),
        },
        _ => Err(ExportError::UnsafeDestination),
    }
}

#[cfg(windows)]
fn is_windows_reserved(name: &str) -> bool {
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9", "COM¹",
        "COM²", "COM³", "LPT¹", "LPT²", "LPT³",
    ];

    let stem = name.split('.').next().unwrap_or(name);
    let stem = stem.trim_end_matches(['.', ' ']).to_ascii_uppercase();
    RESERVED.contains(&stem.as_str())
}

/// True when the raw path has an empty, `.` or `..` component, for example
/// `a//b.zip` or `a/./b.zip`. `Path::components` collapses these on some
/// platforms, so the raw text is checked too.
fn has_forbidden_component(raw: &str) -> bool {
    // Verbatim and UNC prefixes start with two separators on purpose.
    #[cfg(windows)]
    let body = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix(r"\\"))
        .unwrap_or(raw);
    #[cfg(not(windows))]
    let body = raw;
    let body = body.trim_start_matches(['\\', '/']);
    body.split(['\\', '/'])
        .any(|component| component.is_empty() || component == "." || component == "..")
}

fn ordinary_directory(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(metadata) => metadata.is_dir() && !is_link_or_reparse(&metadata),
        Err(_) => false,
    }
}

fn is_link_or_reparse(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

#[cfg(unix)]
fn sync_parent(parent: &Path) -> Result<(), ExportError> {
    let directory = File::open(parent).map_err(|_| ExportError::SyncFailed)?;
    directory.sync_all().map_err(|_| ExportError::SyncFailed)
}

#[cfg(not(unix))]
fn sync_parent(_parent: &Path) -> Result<(), ExportError> {
    Ok(())
}
