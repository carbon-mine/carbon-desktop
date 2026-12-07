// SPDX-License-Identifier: MPL-2.0
//! Serialization allowlist for the three bundle entries.
//!
//! The internal [`crate::DiagnosticEvent`] is never serialized directly. A
//! private DTO with explicit fields is used so a new internal field cannot
//! silently enter the bundle.

use crate::export::{BundleContext, ExportError, BUNDLE_SCHEMA, REDACTION_POLICY};
use crate::{DiagnosticDetail, DiagnosticEvent, DiagnosticExitKind, DiagnosticsSnapshot};
use serde::Serialize;

pub(crate) const MANIFEST_NAME: &str = "manifest.json";
pub(crate) const EVENTS_NAME: &str = "events.jsonl";
pub(crate) const REDACTION_NAME: &str = "redaction.md";

/// One event line. Keys and fixed values are allowlisted by construction.
#[derive(Serialize)]
struct BundleEvent {
    ts_ms: u64,
    phase: &'static str,
    level: &'static str,
    code: &'static str,
    summary: &'static str,
    detail: BundleDetail,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "value")]
enum BundleDetail {
    None,
    Attempt(u8),
    Percent(u8),
    Exit(DiagnosticExitKind),
}

fn bundle_detail(detail: DiagnosticDetail) -> BundleDetail {
    match detail {
        DiagnosticDetail::None => BundleDetail::None,
        DiagnosticDetail::Attempt(value) => BundleDetail::Attempt(value),
        DiagnosticDetail::Percent(percent) => BundleDetail::Percent(percent.get()),
        DiagnosticDetail::Exit(kind) => BundleDetail::Exit(kind),
    }
}

/// Compact JSONL, oldest first, one trailing newline per event.
pub(crate) fn events_jsonl(events: &[DiagnosticEvent]) -> Vec<u8> {
    let mut out = Vec::new();
    for event in events {
        let line = BundleEvent {
            ts_ms: event.ts_ms(),
            phase: event.phase().as_str(),
            level: event.level().as_str(),
            code: event.code().as_str(),
            summary: event.code().summary(),
            detail: bundle_detail(event.detail()),
        };
        serde_json::to_writer(&mut out, &line).expect("event DTO serialization cannot fail");
        out.push(b'\n');
    }
    out
}

#[derive(Serialize)]
struct Manifest<'a> {
    schema: &'static str,
    created_at_ms: u64,
    app: App<'a>,
    window: Window,
    limits: Limits,
    files: Vec<FileEntry>,
    payload_sha256: String,
    redaction: Redaction,
}

#[derive(Serialize)]
struct App<'a> {
    version: &'a str,
    profile: &'a str,
    os: &'a str,
    arch: &'a str,
}

#[derive(Serialize)]
struct Window {
    event_count: usize,
    first_ts_ms: Option<u64>,
    last_ts_ms: Option<u64>,
    accepted: u64,
    dropped_oldest: u64,
    rejected_oversize: u64,
    is_truncated: bool,
}

#[derive(Serialize)]
struct Limits {
    max_entries: usize,
    max_bytes: usize,
    max_event_bytes: usize,
}

#[derive(Serialize)]
struct FileEntry {
    name: &'static str,
    bytes: usize,
    sha256: String,
}

#[derive(Serialize)]
struct Redaction {
    policy: &'static str,
    identifiers: &'static str,
    correlation_tokens: bool,
    free_text: &'static str,
    scanner_matches: u64,
}

/// Compact manifest plus one trailing newline.
pub(crate) fn manifest_json(
    snapshot: &DiagnosticsSnapshot,
    context: BundleContext<'_>,
    events: &[u8],
    redaction: &[u8],
) -> Result<Vec<u8>, ExportError> {
    let window = Window {
        event_count: snapshot.events().len(),
        first_ts_ms: snapshot.events().first().map(DiagnosticEvent::ts_ms),
        last_ts_ms: snapshot.events().last().map(DiagnosticEvent::ts_ms),
        accepted: snapshot.accepted(),
        dropped_oldest: snapshot.dropped_oldest(),
        rejected_oversize: snapshot.rejected_oversize(),
        is_truncated: snapshot.is_truncated(),
    };
    let limits = snapshot.limits();

    let files = vec![
        FileEntry {
            name: EVENTS_NAME,
            bytes: events.len(),
            sha256: super::redact::sha256_hex(events),
        },
        FileEntry {
            name: REDACTION_NAME,
            bytes: redaction.len(),
            sha256: super::redact::sha256_hex(redaction),
        },
    ];

    let mut payload = Vec::with_capacity(events.len() + redaction.len());
    payload.extend_from_slice(events);
    payload.extend_from_slice(redaction);

    let manifest = Manifest {
        schema: BUNDLE_SCHEMA,
        created_at_ms: context.now_ms,
        app: App {
            version: context.app_version,
            profile: context.build_profile,
            os: context.os,
            arch: context.arch,
        },
        window,
        limits: Limits {
            max_entries: limits.max_entries(),
            max_bytes: limits.max_bytes(),
            max_event_bytes: limits.max_event_bytes(),
        },
        files,
        payload_sha256: super::redact::sha256_hex(&payload),
        redaction: Redaction {
            policy: REDACTION_POLICY,
            identifiers: "omitted",
            correlation_tokens: false,
            free_text: "none",
            scanner_matches: 0,
        },
    };

    let mut bytes = serde_json::to_vec(&manifest).map_err(|_| ExportError::WriteFailed)?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// Deterministic Markdown summary with one trailing newline.
pub(crate) fn redaction_markdown(
    snapshot: &DiagnosticsSnapshot,
    context: BundleContext<'_>,
    events: &[u8],
) -> Vec<u8> {
    let payload = super::redact::sha256_hex(events);
    let text = format!(
        "# Carbon support bundle redaction summary\n\
         \n\
         Schema: {BUNDLE_SCHEMA}\n\
         Generated at (Unix ms): {now}\n\
         Events: {retained} retained, {dropped} dropped, {rejected} rejected\n\
         Payload SHA-256: {payload}\n\
         \n\
         ## Included\n\
         \n\
         - Event time as Unix milliseconds.\n\
         - Fixed diagnostic phase, severity and code values.\n\
         - Fixed code summary text from the diagnostics crate.\n\
         - Numeric attempt or percentage values, or a fixed exit kind.\n\
         \n\
         ## Omitted\n\
         \n\
         - Account names, emails, account identifiers, run identifiers and instance identifiers.\n\
         - Authentication tokens, authentication headers, cookies, credentials and key material.\n\
         - Server addresses and network destinations.\n\
         - Absolute file-system locations, environment values and command lines.\n\
         - Saves, packs, game binaries and raw provider, vault or session internals.\n\
         - Host names, user names, installation locations and machine identifiers.\n\
         \n\
         ## Identifier policy\n\
         \n\
         No raw identifier is included. This version does not add a per-export\n\
         correlation token because the event model has no identifier field; adding one\n\
         would create linkability without diagnostic value.\n\
         \n\
         ## Verification\n\
         \n\
         The bundle is generated from one captured diagnostics window. A canary scanner\n\
         checks every generated byte; any match aborts the export and no destination file\n\
         is published. No content is masked because no free-form content is accepted.\n\
         \n\
         This summary line covers `events.jsonl` only. `manifest.json` cannot hash itself;\n\
         its `payload_sha256` covers `events.jsonl` followed by this file.\n\
         \n\
         ## Retention and upload\n\
         \n\
         The ring is session-only. This file was written only to the destination the user\n\
         chose. Carbon does not upload or attach it automatically.\n",
        now = context.now_ms,
        retained = snapshot.events().len(),
        dropped = snapshot.dropped_oldest(),
        rejected = snapshot.rejected_oversize(),
    );
    text.into_bytes()
}
