// SPDX-License-Identifier: MPL-2.0
//! Deterministic, redacted support-bundle export for the diagnostics ring.
//!
//! The bundle is a ZIP with exactly three entries: `manifest.json`,
//! `events.jsonl` and `redaction.md`. Redaction is a property of the event model
//! first: [`crate::DiagnosticEvent`] cannot carry caller text, so the writer
//! serializes a private allowlisted DTO instead of the internal event type. A
//! second-pass canary scanner over every generated file and the final archive is
//! a fail-closed backstop, not the primary control.
//!
//! [`preview`] builds the complete archive in memory before any UI confirmation.
//! [`write`] never re-zips, validates the destination shape, and publishes with
//! same-directory scratch plus `create_new`, `sync_all` and an atomic
//! publication that never replaces a destination unless replacement was
//! confirmed. A stale preview is refused rather than writing a bundle that no
//! longer matches the ring the UI showed.
//!
//! Nothing in this module uploads, logs or retains bundle content. Errors carry
//! fixed labels only, never a path, OS error string or matched bytes.

mod manifest;
pub(crate) mod redact;
mod write;

#[cfg(test)]
mod tests;

use crate::DiagnosticsSnapshot;
use std::fmt;
use std::path::Path;

/// Bundle schema identifier embedded in the manifest and redaction summary.
pub const BUNDLE_SCHEMA: &str = "carbon-support-bundle/1";

/// Redaction policy identifier embedded in the manifest.
pub const REDACTION_POLICY: &str = "carbon-support-redaction/1";

/// Hard cap on the final ZIP. An over-size bundle is refused, never truncated.
pub const MAX_ARCHIVE_BYTES: usize = 4 * 1024 * 1024;

/// Hard cap on the preview text and on each generated text file.
pub const MAX_PREVIEW_TEXT_BYTES: usize = 64 * 1024;

/// Defensive cap on `events.jsonl` before the ZIP is built.
const MAX_EVENTS_JSONL_BYTES: usize = 2 * 1024 * 1024;

/// Fixed marker appended when the preview text is truncated.
const PREVIEW_TRUNCATION_MARKER: &str =
    "… preview truncated at 65536 bytes; the written bundle is complete.";
const READ_ONLY_TRUNCATION_MARKER: &str = "… preview truncated at 65536 bytes.";

/// Non-sensitive application context for one export.
///
/// Every value is injected by the caller and is expected to be a fixed build or
/// platform label, never a host name, user name, install path or machine ID.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BundleContext<'a> {
    /// Package version, for example `0.0.0`.
    pub app_version: &'a str,
    /// Build profile label, for example `debug` or `release`.
    pub build_profile: &'a str,
    /// Operating-system label, for example `windows`.
    pub os: &'a str,
    /// Architecture label, for example `x86_64`.
    pub arch: &'a str,
    /// Injected wall-clock time for the manifest and redaction summary.
    pub now_ms: u64,
}

/// One generated bundle entry.
#[derive(Clone)]
pub struct BundleFile {
    /// Archive name. Always ASCII and never a path.
    pub name: &'static str,
    /// Exact bytes stored in the archive.
    pub bytes: Vec<u8>,
}

/// Counters and content digest of the window a preview was built from.
///
/// [`write`] recomputes this fingerprint from the current snapshot and refuses a
/// preview whose window has changed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WindowFingerprint {
    /// Events accepted into the ring since construction.
    pub accepted: u64,
    /// Events evicted because an entry or byte bound was reached.
    pub dropped_oldest: u64,
    /// Events refused because they exceeded the per-event cap.
    pub rejected_oversize: u64,
    /// Events retained in the captured window.
    pub event_count: usize,
    /// Timestamp of the oldest retained event.
    pub first_ts_ms: Option<u64>,
    /// Timestamp of the newest retained event.
    pub last_ts_ms: Option<u64>,
    /// SHA-256 over exactly the `events.jsonl` bytes.
    pub events_sha256: [u8; 32],
}

impl WindowFingerprint {
    /// Captures the current window, including its serialized event digest.
    pub fn of(snapshot: &DiagnosticsSnapshot) -> Self {
        let events = manifest::events_jsonl(snapshot.events());
        Self {
            accepted: snapshot.accepted(),
            dropped_oldest: snapshot.dropped_oldest(),
            rejected_oversize: snapshot.rejected_oversize(),
            event_count: snapshot.events().len(),
            first_ts_ms: snapshot.events().first().map(crate::DiagnosticEvent::ts_ms),
            last_ts_ms: snapshot.events().last().map(crate::DiagnosticEvent::ts_ms),
            events_sha256: redact::sha256(&events),
        }
    }
}

/// A fully built bundle that can be confirmed and written.
#[derive(Clone)]
pub struct SupportBundlePreview {
    archive: Vec<u8>,
    files: Vec<BundleFile>,
    window: WindowFingerprint,
}

impl SupportBundlePreview {
    /// Archive names in ZIP order.
    pub fn file_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.files.iter().map(|file| file.name)
    }

    /// Exact bytes of one generated file, if present.
    pub fn file_bytes(&self, name: &str) -> Option<&[u8]> {
        self.files
            .iter()
            .find(|file| file.name == name)
            .map(|file| file.bytes.as_slice())
    }

    /// Size of the final ZIP in bytes.
    pub fn total_bytes(&self) -> usize {
        self.archive.len()
    }

    /// Fingerprint of the window this preview was built from.
    pub fn window(&self) -> WindowFingerprint {
        self.window
    }

    /// Deterministic, bounded text preview in fixed file order.
    ///
    /// The order is `redaction.md`, `manifest.json`, `events.jsonl`. A bundle
    /// larger than [`MAX_PREVIEW_TEXT_BYTES`] is cut with a fixed marker inside
    /// the cap, preferring a complete line. The written archive is never truncated.
    pub fn preview_text(&self) -> String {
        self.preview_files(
            &[
                manifest::REDACTION_NAME,
                manifest::MANIFEST_NAME,
                manifest::EVENTS_NAME,
            ],
            PREVIEW_TRUNCATION_MARKER,
        )
    }

    /// Show the verified manifest and events in a read-only UI.
    /// The archive's redaction summary is reserved for the export.
    pub fn read_only_preview_text(&self) -> String {
        self.preview_files(
            &[manifest::MANIFEST_NAME, manifest::EVENTS_NAME],
            READ_ONLY_TRUNCATION_MARKER,
        )
    }

    fn preview_files(&self, names: &[&str], truncation_marker: &str) -> String {
        let mut text = String::new();
        for &name in names {
            let Some(bytes) = self.file_bytes(name) else {
                continue;
            };
            let body = String::from_utf8_lossy(bytes);
            text.push_str("----- ");
            text.push_str(name);
            text.push_str(" -----\n");
            text.push_str(body.trim_end_matches('\n'));
            text.push_str("\n\n");
        }

        bound_preview_text(text, truncation_marker)
    }
}

fn bound_preview_text(mut text: String, truncation_marker: &str) -> String {
    if text.len() <= MAX_PREVIEW_TEXT_BYTES {
        return text;
    }

    // Reserve both the optional line break and the marker's final newline.
    let mut cut = MAX_PREVIEW_TEXT_BYTES - truncation_marker.len() - 2;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    let cut = text[..cut].rfind('\n').map_or(cut, |line| line + 1);
    text.truncate(cut);
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(truncation_marker);
    text.push('\n');
    text
}

/// Overwrite posture for one write.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Overwrite {
    /// Refuse to replace an existing file. This is the default posture.
    Refuse,
    /// Replace an existing file only after the user explicitly confirmed.
    ReplaceConfirmed,
}

/// Fixed-label export failure. No variant carries a path or free-form text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExportError {
    /// The captured window has no events.
    EmptyWindow,
    /// The archive, or one of its inputs, exceeds a hard cap.
    BundleTooLarge,
    /// A source event exceeds the ring's per-event cap.
    EventTooLarge,
    /// The canary scanner matched a forbidden category.
    UnsafeContent {
        /// Stable category name. Never the matched bytes.
        category: &'static str,
    },
    /// The destination's immediate parent is missing, not a directory or a link.
    UnsafeParent,
    /// The destination path shape is not an acceptable local `.zip` name.
    UnsafeDestination,
    /// The destination already exists and overwrite was refused.
    DestinationExists,
    /// The preview no longer matches the current diagnostics window.
    PreviewStale,
    /// Writing or syncing the scratch file failed.
    WriteFailed,
    /// The parent-directory durability sync failed after a successful publish.
    SyncFailed,
    /// Renaming the scratch file onto the destination failed.
    PublishFailed,
}

impl fmt::Display for ExportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::EmptyWindow => "the diagnostics window is empty",
            Self::BundleTooLarge => "the support bundle exceeds its size cap",
            Self::EventTooLarge => "a diagnostics event exceeds its size cap",
            Self::UnsafeContent { .. } => "the support bundle could not be prepared safely",
            Self::UnsafeParent => "the chosen folder is not a normal directory",
            Self::UnsafeDestination => "the chosen file name is not a local zip path",
            Self::DestinationExists => "the chosen file already exists",
            Self::PreviewStale => "the diagnostics window changed since the preview",
            Self::WriteFailed => "the support bundle could not be written",
            Self::SyncFailed => "the support bundle was saved but durability sync failed",
            Self::PublishFailed => "the support bundle could not be published",
        })
    }
}

impl std::error::Error for ExportError {}

/// Builds the complete bundle in memory.
///
/// Order: refuse an empty window, refuse an over-size event, serialize and cap
/// `events.jsonl`, build `redaction.md`, build `manifest.json`, check every file
/// is UTF-8, scan every file, then zip and scan the archive. A scanner match
/// aborts with [`ExportError::UnsafeContent`] and exposes no bytes.
pub fn preview(
    snapshot: &DiagnosticsSnapshot,
    context: BundleContext<'_>,
) -> Result<SupportBundlePreview, ExportError> {
    if snapshot.events().is_empty() {
        return Err(ExportError::EmptyWindow);
    }

    let max_event_bytes = snapshot.limits().max_event_bytes();
    if snapshot
        .events()
        .iter()
        .any(|event| event.estimated_bytes() > max_event_bytes)
    {
        return Err(ExportError::EventTooLarge);
    }

    let events = manifest::events_jsonl(snapshot.events());
    if events.len() > MAX_EVENTS_JSONL_BYTES {
        return Err(ExportError::BundleTooLarge);
    }

    let window = WindowFingerprint::of(snapshot);
    let redaction = manifest::redaction_markdown(snapshot, context, &events);
    let manifest = manifest::manifest_json(snapshot, context, &events, &redaction)?;

    let files = vec![
        BundleFile {
            name: manifest::MANIFEST_NAME,
            bytes: manifest,
        },
        BundleFile {
            name: manifest::EVENTS_NAME,
            bytes: events,
        },
        BundleFile {
            name: manifest::REDACTION_NAME,
            bytes: redaction,
        },
    ];

    check_files(&files)?;

    let archive = write::encode_zip(&files)?;
    if archive.len() > MAX_ARCHIVE_BYTES {
        return Err(ExportError::BundleTooLarge);
    }
    if let Some(category) = redact::scan(&archive) {
        return Err(ExportError::UnsafeContent { category });
    }

    Ok(SupportBundlePreview {
        archive,
        files,
        window,
    })
}

/// Fails closed when a generated file is huge, not UTF-8 or matches a canary.
///
/// Every entry goes through this check, so `manifest.json` and `redaction.md`
/// are scanned with the same rules as `events.jsonl`.
fn check_files(files: &[BundleFile]) -> Result<(), ExportError> {
    for file in files {
        if file.bytes.len() > MAX_PREVIEW_TEXT_BYTES && file.name != manifest::EVENTS_NAME {
            return Err(ExportError::BundleTooLarge);
        }
        if std::str::from_utf8(&file.bytes).is_err() {
            return Err(ExportError::UnsafeContent {
                category: "encoding",
            });
        }
        if let Some(category) = redact::scan(&file.bytes) {
            return Err(ExportError::UnsafeContent { category });
        }
    }
    Ok(())
}

/// Publishes a previously built preview to `destination`.
///
/// Order: stale fingerprint, destination shape, immediate parent is an ordinary
/// directory, an existing destination is an ordinary file, overwrite posture,
/// then a scratch write plus an atomic publication that refuses an existing
/// destination unless replacement was confirmed. The publication itself is the
/// overwrite guard, so a destination created during the write is never
/// replaced.
pub fn write(
    preview: &SupportBundlePreview,
    current: &DiagnosticsSnapshot,
    destination: &Path,
    overwrite: Overwrite,
) -> Result<(), ExportError> {
    write::publish(preview, current, destination, overwrite)
}
