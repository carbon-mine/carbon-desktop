//! Bounded, non-destructive management of locally installed content.
//!
//! This crate owns the per-instance `content-index.json` sidecar and the local
//! operations that change `instances-v1/<id>/game/mods`: inspect, verify,
//! add a local file, enable/disable and remove with preservation.
//!
//! It never executes, opens as an archive or extracts a content file. Only the
//! file size and streaming SHA-1/SHA-512 digests are observed. Every mutation
//! takes the same exclusive `instances-v1/<id>/view.lock` lease that
//! `carbon-vanilla` holds during launch preparation; inspection takes it
//! shared and tolerates a missing lock file for instances that have never
//! prepared a private view.
//!
//! Bytes are never deleted in place: disable is a rename into
//! `content-disabled/`, and remove is a rename into `removed/<batch>/` with a
//! manifest. The sidecar is written last with a write-next, fsync, rename and
//! directory-fsync sequence.

mod inspect;
mod model;
mod mutate;
mod store;

#[cfg(test)]
mod tests;

use std::{error::Error, fmt, io};

pub use inspect::{
    inspect, verify, ContentCounts, ContentNote, ContentRow, ContentSnapshot, ContentState,
    FileVerification, NoteReason, UntrackedFile,
};
pub use model::{
    ContentEntry, ContentIndex, ContentSource, INDEX_FILE, MAX_ENTRIES, MAX_FILE_BYTES,
    MAX_INDEX_BYTES, MAX_TOTAL_BYTES,
};
pub use mutate::{add_local, remove, set_enabled};

/// A typed refusal from the installed-content service.
///
/// The variants are deliberately distinct so a caller can tell a stale view
/// from a missing file, a changed digest from a name collision, and an
/// interrupted rename from a supported file.
#[derive(Debug)]
pub enum ContentError {
    /// The instance directory does not exist or is not an ordinary directory.
    NoInstance,
    /// The sidecar is absent when an operation needs its records.
    IndexMissing,
    /// The sidecar is not one valid schema-v1 record.
    IndexInvalid,
    /// The sidecar exceeds [`MAX_INDEX_BYTES`].
    IndexOversized,
    /// The record names a content kind this version does not manage.
    UnsupportedKind,
    /// A filename is not one safe ASCII path component.
    InvalidFilename,
    /// A record, file or case-insensitive alias already owns this name.
    NameConflict,
    /// Another operation or a game session holds the instance lease.
    Busy,
    /// The caller's generation no longer matches the stored sidecar.
    Stale,
    /// A tracked file is absent.
    MissingFile,
    /// The bytes no longer match the recorded SHA-1 or SHA-512.
    DigestMismatch,
    /// The file size no longer matches the record.
    SizeMismatch,
    /// A previous enable/disable rename left the file in the other location.
    Interrupted,
    /// The record is pinned and may not be removed.
    Pinned,
    /// A file, count or byte ceiling was exceeded.
    LimitExceeded,
    /// The name exists on disk without a record (untracked content).
    Untracked,
    /// A filesystem operation failed.
    Io(io::Error),
}

impl fmt::Display for ContentError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NoInstance => "This instance has no prepared content storage.",
            Self::IndexMissing => "This instance has no managed content index. Add a mod to begin.",
            Self::IndexInvalid => {
                "The managed content index is unreadable. Preserve it and restore from a backup."
            }
            Self::IndexOversized => "The managed content index exceeds the 1 MiB limit.",
            Self::UnsupportedKind => "Only mod files are managed in this version.",
            Self::InvalidFilename => "The filename is not a safe single path component.",
            Self::NameConflict => {
                "Another file or record uses this name, including a case-insensitive alias."
            }
            Self::Busy => "This instance's content is in use. Close its game session and retry.",
            Self::Stale => "The content changed in another window. Reopen the list and retry.",
            Self::MissingFile => "The managed file is missing.",
            Self::DigestMismatch => "The file contents changed after installation.",
            Self::SizeMismatch => "The file size changed after installation.",
            Self::Interrupted => {
                "A previous content change was interrupted. Review the instance before retrying."
            }
            Self::Pinned => "Pinned content must be unpinned before it can be removed.",
            Self::LimitExceeded => "The content exceeds the supported size, count or byte limit.",
            Self::Untracked => {
                "This file is not managed by Carbon. Add or remove it outside the content list."
            }
            Self::Io(error) => {
                return write!(formatter, "Content storage is unavailable: {error}");
            }
        })
    }
}

impl Error for ContentError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}
