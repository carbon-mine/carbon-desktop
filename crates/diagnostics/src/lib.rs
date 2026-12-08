// SPDX-License-Identifier: MPL-2.0
//! Session-only, bounded, typed diagnostics storage for Carbon Desktop.
//!
//! This crate is the storage foundation for [CDESK-52]. It deliberately accepts
//! only closed enums: no API can store a caller-provided string, path, token,
//! identifier, command line or free-form message. Display text comes from the
//! fixed [`DiagnosticCode::summary`] constant, so redaction is a property of the
//! type instead of a best-effort filter over arbitrary input.
//!
//! Retention is in memory only. Dropping the last [`DiagnosticsBuffer`] handle
//! discards every event. There is no file sink, upload, telemetry, global
//! singleton or cross-session persistence.
//!
//! Bounds are explicit:
//!
//! * An entry cap limits the number of retained events.
//! * A byte cap limits the accounted size of retained events.
//! * A per-event cap rejects events that are too large before they can evict
//!   useful history. Rejections are counted; typed events are never silently
//!   truncated.
//!
//! When a bound is reached the oldest events are evicted and counted. The
//! counters travel with every [`DiagnosticsSnapshot`] so a UI or export can
//! state that history was lost instead of implying it is complete.
//!
//! [CDESK-52]: https://carbonpanel.atlassian.net/browse/CDESK-52

use serde::{ser::Serializer, Serialize};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard},
};

/// Conservative per-event accounting overhead in bytes. The exact serialized
/// size can vary with formatting; this estimate is stable and deliberately
/// larger than the enum payload so the byte cap stays a real bound.
pub const EVENT_OVERHEAD_BYTES: usize = 64;

/// Default retained-event cap.
pub const DEFAULT_MAX_ENTRIES: usize = 512;

/// Default accounted-byte cap (256 KiB).
pub const DEFAULT_MAX_BYTES: usize = 256 * 1024;

/// Default per-event accounted-byte cap (2 KiB).
pub const DEFAULT_MAX_EVENT_BYTES: usize = 2048;

/// Coarse severity for a diagnostics event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiagnosticLevel {
    Info,
    Warn,
    Error,
}

impl DiagnosticLevel {
    /// Stable machine identifier used by snapshots and future export JSONL.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

impl Serialize for DiagnosticLevel {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

/// The failing area a diagnostics event belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticPhase {
    Account,
    Download,
    Jvm,
    Loader,
    Isolation,
    Storage,
    Unknown,
}

impl DiagnosticPhase {
    /// Stable machine identifier used by snapshots and future export JSONL.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Account => "account",
            Self::Download => "download",
            Self::Jvm => "jvm",
            Self::Loader => "loader",
            Self::Isolation => "isolation",
            Self::Storage => "storage",
            Self::Unknown => "unknown",
        }
    }
}

impl Serialize for DiagnosticPhase {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

/// A closed taxonomy of diagnostics events.
///
/// Each code carries a fixed phase, severity and summary. Producers cannot
/// choose a different phase or attach arbitrary detail, and an unmapped signal
/// must use [`Self::UnmappedSignal`] or [`Self::UnknownFailure`] rather than a
/// raw string. Adding a code is an explicit reviewable change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiagnosticCode {
    AccountUnavailable,
    AccountBlocked,
    DownloadStarted,
    DownloadProgress,
    DownloadFailed,
    JvmUnavailable,
    JvmReady,
    JvmPrepareFailed,
    LoaderPending,
    LoaderReady,
    LoaderInvalid,
    IsolationAdmitted,
    IsolationRunning,
    IsolationStopping,
    IsolationStopped,
    IsolationFailed,
    IsolationRecoveryRequired,
    StorageUnavailable,
    StorageBusy,
    ExportDestinationRejected,
    UnmappedSignal,
    UnknownFailure,
}

impl DiagnosticCode {
    /// Every code in the taxonomy. Tests and UI filters can iterate this list
    /// without maintaining a second hand-written copy.
    pub const ALL: &'static [Self] = &[
        Self::AccountUnavailable,
        Self::AccountBlocked,
        Self::DownloadStarted,
        Self::DownloadProgress,
        Self::DownloadFailed,
        Self::JvmUnavailable,
        Self::JvmReady,
        Self::JvmPrepareFailed,
        Self::LoaderPending,
        Self::LoaderReady,
        Self::LoaderInvalid,
        Self::IsolationAdmitted,
        Self::IsolationRunning,
        Self::IsolationStopping,
        Self::IsolationStopped,
        Self::IsolationFailed,
        Self::IsolationRecoveryRequired,
        Self::StorageUnavailable,
        Self::StorageBusy,
        Self::ExportDestinationRejected,
        Self::UnmappedSignal,
        Self::UnknownFailure,
    ];

    /// Stable machine identifier used by snapshots and future export JSONL.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AccountUnavailable => "account_unavailable",
            Self::AccountBlocked => "account_blocked",
            Self::DownloadStarted => "download_started",
            Self::DownloadProgress => "download_progress",
            Self::DownloadFailed => "download_failed",
            Self::JvmUnavailable => "jvm_unavailable",
            Self::JvmReady => "jvm_ready",
            Self::JvmPrepareFailed => "jvm_prepare_failed",
            Self::LoaderPending => "loader_pending",
            Self::LoaderReady => "loader_ready",
            Self::LoaderInvalid => "loader_invalid",
            Self::IsolationAdmitted => "isolation_admitted",
            Self::IsolationRunning => "isolation_running",
            Self::IsolationStopping => "isolation_stopping",
            Self::IsolationStopped => "isolation_stopped",
            Self::IsolationFailed => "isolation_failed",
            Self::IsolationRecoveryRequired => "isolation_recovery_required",
            Self::StorageUnavailable => "storage_unavailable",
            Self::StorageBusy => "storage_busy",
            Self::ExportDestinationRejected => "export_destination_rejected",
            Self::UnmappedSignal => "unmapped_signal",
            Self::UnknownFailure => "unknown_failure",
        }
    }

    /// The phase this code always belongs to.
    pub const fn phase(self) -> DiagnosticPhase {
        match self {
            Self::AccountUnavailable | Self::AccountBlocked => DiagnosticPhase::Account,
            Self::DownloadStarted | Self::DownloadProgress | Self::DownloadFailed => {
                DiagnosticPhase::Download
            }
            Self::JvmUnavailable | Self::JvmReady | Self::JvmPrepareFailed => DiagnosticPhase::Jvm,
            Self::LoaderPending | Self::LoaderReady | Self::LoaderInvalid => {
                DiagnosticPhase::Loader
            }
            Self::IsolationAdmitted
            | Self::IsolationRunning
            | Self::IsolationStopping
            | Self::IsolationStopped
            | Self::IsolationFailed
            | Self::IsolationRecoveryRequired => DiagnosticPhase::Isolation,
            Self::StorageUnavailable | Self::StorageBusy | Self::ExportDestinationRejected => {
                DiagnosticPhase::Storage
            }
            Self::UnmappedSignal | Self::UnknownFailure => DiagnosticPhase::Unknown,
        }
    }

    /// The severity this code always reports.
    pub const fn level(self) -> DiagnosticLevel {
        match self {
            Self::AccountUnavailable
            | Self::JvmUnavailable
            | Self::LoaderPending
            | Self::IsolationStopped
            | Self::StorageBusy
            | Self::UnmappedSignal => DiagnosticLevel::Warn,
            Self::AccountBlocked
            | Self::DownloadFailed
            | Self::JvmPrepareFailed
            | Self::LoaderInvalid
            | Self::IsolationFailed
            | Self::IsolationRecoveryRequired
            | Self::StorageUnavailable
            | Self::ExportDestinationRejected
            | Self::UnknownFailure => DiagnosticLevel::Error,
            Self::DownloadStarted
            | Self::DownloadProgress
            | Self::JvmReady
            | Self::LoaderReady
            | Self::IsolationAdmitted
            | Self::IsolationRunning
            | Self::IsolationStopping => DiagnosticLevel::Info,
        }
    }

    /// Fixed, user-facing text. It contains no producer data.
    pub const fn summary(self) -> &'static str {
        match self {
            Self::AccountUnavailable => "Account is not available for the requested action.",
            Self::AccountBlocked => "Account readiness is blocked; review the redacted status.",
            Self::DownloadStarted => "Managed download started.",
            Self::DownloadProgress => "Managed download progress updated.",
            Self::DownloadFailed => "Managed download failed.",
            Self::JvmUnavailable => "A compatible managed Java runtime is not available.",
            Self::JvmReady => "Managed Java runtime is ready.",
            Self::JvmPrepareFailed => "Managed Java preparation failed.",
            Self::LoaderPending => "Loader or pack requirements are still pending.",
            Self::LoaderReady => "Loader metadata is ready.",
            Self::LoaderInvalid => "Loader metadata is invalid.",
            Self::IsolationAdmitted => "Protected run was admitted.",
            Self::IsolationRunning => "Protected run is active.",
            Self::IsolationStopping => "Protected run is stopping.",
            Self::IsolationStopped => "Protected run stopped before completion.",
            Self::IsolationFailed => "Protected run failed.",
            Self::IsolationRecoveryRequired => {
                "Protected run requires recovery before another attempt."
            }
            Self::StorageUnavailable => "Local app storage is unavailable.",
            Self::StorageBusy => "Local app storage is busy or reserved.",
            Self::ExportDestinationRejected => "The export destination was refused.",
            Self::UnmappedSignal => "A redacted signal could not be mapped to a specific phase.",
            Self::UnknownFailure => "A redacted failure could not be classified.",
        }
    }
}

impl Serialize for DiagnosticCode {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

/// How a protected run ended, as a typed detail value. This mirrors the
/// redacted session outcome without changing its wire meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticExitKind {
    Completed,
    StopRequested,
    StopForced,
    Failed,
    Cancelled,
}

/// A validated progress percentage in the inclusive range `0..=100`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Percent(u8);

impl Percent {
    /// Returns `None` for values above 100 so invalid progress fails closed.
    pub const fn new(value: u8) -> Option<Self> {
        if value <= 100 {
            Some(Self(value))
        } else {
            None
        }
    }

    pub const fn get(self) -> u8 {
        self.0
    }
}

/// Bounded, allowlisted event detail.
///
/// Every variant is a number or a closed enum. There is intentionally no string
/// variant: producers cannot smuggle a path, token, account identifier, server
/// address or free-form message into the ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "value")]
pub enum DiagnosticDetail {
    None,
    /// A retry or attempt counter. Zero means "unknown".
    Attempt(u8),
    /// A validated download or preparation percentage.
    Percent(Percent),
    /// A typed protected-run exit kind.
    Exit(DiagnosticExitKind),
}

impl DiagnosticDetail {
    /// Accounted payload size in bytes.
    pub const fn encoded_len(self) -> usize {
        match self {
            Self::None => 0,
            Self::Attempt(_) | Self::Percent(_) | Self::Exit(_) => 1,
        }
    }
}

/// One typed diagnostics event. Phase and level are derived from the code at
/// construction, so an inconsistent event cannot be built outside this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DiagnosticEvent {
    #[serde(rename = "ts_ms")]
    ts_ms: u64,
    phase: DiagnosticPhase,
    level: DiagnosticLevel,
    code: DiagnosticCode,
    detail: DiagnosticDetail,
}

impl DiagnosticEvent {
    pub const fn new(ts_ms: u64, code: DiagnosticCode, detail: DiagnosticDetail) -> Self {
        Self {
            ts_ms,
            phase: code.phase(),
            level: code.level(),
            code,
            detail,
        }
    }

    pub const fn ts_ms(&self) -> u64 {
        self.ts_ms
    }

    pub const fn phase(&self) -> DiagnosticPhase {
        self.phase
    }

    pub const fn level(&self) -> DiagnosticLevel {
        self.level
    }

    pub const fn code(&self) -> DiagnosticCode {
        self.code
    }

    pub const fn detail(&self) -> DiagnosticDetail {
        self.detail
    }

    /// Conservative size used for the ring's byte accounting.
    pub const fn estimated_bytes(&self) -> usize {
        EVENT_OVERHEAD_BYTES + self.code.as_str().len() + self.detail.encoded_len()
    }
}

/// Validated ring bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiagnosticsLimits {
    max_entries: usize,
    max_bytes: usize,
    max_event_bytes: usize,
}

impl DiagnosticsLimits {
    /// Returns `None` for zero bounds or a per-event cap larger than the total
    /// byte cap, so an impossible configuration fails closed.
    pub const fn new(max_entries: usize, max_bytes: usize, max_event_bytes: usize) -> Option<Self> {
        if max_entries == 0 || max_bytes == 0 || max_event_bytes == 0 || max_event_bytes > max_bytes
        {
            None
        } else {
            Some(Self {
                max_entries,
                max_bytes,
                max_event_bytes,
            })
        }
    }

    pub const fn max_entries(self) -> usize {
        self.max_entries
    }

    pub const fn max_bytes(self) -> usize {
        self.max_bytes
    }

    pub const fn max_event_bytes(self) -> usize {
        self.max_event_bytes
    }
}

impl Default for DiagnosticsLimits {
    fn default() -> Self {
        Self {
            max_entries: DEFAULT_MAX_ENTRIES,
            max_bytes: DEFAULT_MAX_BYTES,
            max_event_bytes: DEFAULT_MAX_EVENT_BYTES,
        }
    }
}

/// Result of attempting to store one event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    /// The event was stored. Any events evicted to make room are counted in
    /// [`PushReceipt::evicted`].
    Stored,
    /// The event exceeded the per-event cap and was refused without touching
    /// retained history. The rejection is counted in the next snapshot.
    RejectedOversize,
}

/// Per-push receipt so callers can observe eviction or rejection immediately.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PushReceipt {
    pub outcome: PushOutcome,
    pub evicted: usize,
}

/// A copy of retained events plus the lifetime overflow counters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticsSnapshot {
    events: Vec<DiagnosticEvent>,
    limits: DiagnosticsLimits,
    stored_bytes: usize,
    accepted: u64,
    dropped_oldest: u64,
    rejected_oversize: u64,
}

impl DiagnosticsSnapshot {
    /// Retained events in insertion order, oldest first.
    pub fn events(&self) -> &[DiagnosticEvent] {
        &self.events
    }

    pub const fn limits(&self) -> DiagnosticsLimits {
        self.limits
    }

    pub const fn stored_bytes(&self) -> usize {
        self.stored_bytes
    }

    /// Events accepted into the ring since construction, including events that
    /// were later evicted.
    pub const fn accepted(&self) -> u64 {
        self.accepted
    }

    /// Events evicted because an entry or byte bound was reached.
    pub const fn dropped_oldest(&self) -> u64 {
        self.dropped_oldest
    }

    /// Events refused because they exceeded the per-event cap.
    pub const fn rejected_oversize(&self) -> u64 {
        self.rejected_oversize
    }

    /// True when any accepted event is no longer retained.
    pub const fn is_truncated(&self) -> bool {
        self.dropped_oldest > 0
    }

    /// True when the snapshot lost any accepted or offered event.
    pub const fn has_loss(&self) -> bool {
        self.dropped_oldest > 0 || self.rejected_oversize > 0
    }
}

#[derive(Debug, Default)]
struct RingState {
    events: VecDeque<DiagnosticEvent>,
    bytes: usize,
    accepted: u64,
    dropped_oldest: u64,
    rejected_oversize: u64,
}

impl RingState {
    fn push(&mut self, event: DiagnosticEvent, limits: DiagnosticsLimits) -> PushReceipt {
        let size = event.estimated_bytes();
        if size > limits.max_event_bytes() {
            self.rejected_oversize = self.rejected_oversize.saturating_add(1);
            return PushReceipt {
                outcome: PushOutcome::RejectedOversize,
                evicted: 0,
            };
        }

        let mut evicted = 0;
        while self.events.len() >= limits.max_entries()
            || self.bytes.saturating_add(size) > limits.max_bytes()
        {
            let Some(front) = self.events.pop_front() else {
                break;
            };
            self.bytes = self.bytes.saturating_sub(front.estimated_bytes());
            self.dropped_oldest = self.dropped_oldest.saturating_add(1);
            evicted += 1;
        }

        self.events.push_back(event);
        self.bytes = self.bytes.saturating_add(size);
        self.accepted = self.accepted.saturating_add(1);
        PushReceipt {
            outcome: PushOutcome::Stored,
            evicted,
        }
    }
}

/// A cloneable handle to one session-only diagnostics ring.
///
/// Cloning shares the same bounded state, so producers on different threads can
/// record concurrently. The mutex is held only for the push or snapshot work;
/// no caller code runs under the lock and nothing here performs I/O.
#[derive(Debug, Clone)]
pub struct DiagnosticsBuffer {
    inner: Arc<Mutex<RingState>>,
    limits: DiagnosticsLimits,
}

impl DiagnosticsBuffer {
    pub fn new(limits: DiagnosticsLimits) -> Self {
        Self {
            inner: Arc::new(Mutex::new(RingState::default())),
            limits,
        }
    }

    pub const fn limits(&self) -> DiagnosticsLimits {
        self.limits
    }

    /// Record one typed event, applying the configured bounds.
    pub fn record(&self, event: DiagnosticEvent) -> PushReceipt {
        self.state().push(event, self.limits)
    }

    /// Convenience for events without detail.
    pub fn record_code(&self, ts_ms: u64, code: DiagnosticCode) -> PushReceipt {
        self.record(DiagnosticEvent::new(ts_ms, code, DiagnosticDetail::None))
    }

    /// Clone the retained window and overflow counters.
    ///
    /// The returned value is independent of later writes.
    pub fn snapshot(&self) -> DiagnosticsSnapshot {
        let state = self.state();
        DiagnosticsSnapshot {
            events: state.events.iter().copied().collect(),
            limits: self.limits,
            stored_bytes: state.bytes,
            accepted: state.accepted,
            dropped_oldest: state.dropped_oldest,
            rejected_oversize: state.rejected_oversize,
        }
    }

    pub fn len(&self) -> usize {
        self.state().events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.state().events.is_empty()
    }

    fn state(&self) -> MutexGuard<'_, RingState> {
        // Diagnostics are best-effort and every stored value is already typed
        // and bounded. Recovering the inner state keeps a panicking producer
        // from disabling the ring for the rest of the session.
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Default for DiagnosticsBuffer {
    fn default() -> Self {
        Self::new(DiagnosticsLimits::default())
    }
}

pub mod adapter;
pub mod export;

#[cfg(test)]
mod canary;

#[cfg(test)]
mod tests {
    use super::*;

    fn event(ts_ms: u64, code: DiagnosticCode) -> DiagnosticEvent {
        DiagnosticEvent::new(ts_ms, code, DiagnosticDetail::None)
    }

    fn event_size(code: DiagnosticCode) -> usize {
        event(0, code).estimated_bytes()
    }

    #[test]
    fn every_code_has_a_stable_machine_id_and_fixed_summary() {
        for &code in DiagnosticCode::ALL {
            let id = code.as_str();
            assert!(!id.is_empty(), "empty id for {code:?}");
            assert!(
                id.bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'),
                "unstable id {id:?} for {code:?}"
            );
            assert!(!code.summary().is_empty(), "empty summary for {code:?}");
        }
    }

    #[test]
    fn every_code_has_a_fixed_phase_and_level() {
        use DiagnosticLevel::{Error, Info, Warn};
        use DiagnosticPhase::{Account, Download, Isolation, Jvm, Loader, Storage, Unknown};

        let expected = [
            (DiagnosticCode::AccountUnavailable, Account, Warn),
            (DiagnosticCode::AccountBlocked, Account, Error),
            (DiagnosticCode::DownloadStarted, Download, Info),
            (DiagnosticCode::DownloadProgress, Download, Info),
            (DiagnosticCode::DownloadFailed, Download, Error),
            (DiagnosticCode::JvmUnavailable, Jvm, Warn),
            (DiagnosticCode::JvmReady, Jvm, Info),
            (DiagnosticCode::JvmPrepareFailed, Jvm, Error),
            (DiagnosticCode::LoaderPending, Loader, Warn),
            (DiagnosticCode::LoaderReady, Loader, Info),
            (DiagnosticCode::LoaderInvalid, Loader, Error),
            (DiagnosticCode::IsolationAdmitted, Isolation, Info),
            (DiagnosticCode::IsolationRunning, Isolation, Info),
            (DiagnosticCode::IsolationStopping, Isolation, Info),
            (DiagnosticCode::IsolationStopped, Isolation, Warn),
            (DiagnosticCode::IsolationFailed, Isolation, Error),
            (DiagnosticCode::IsolationRecoveryRequired, Isolation, Error),
            (DiagnosticCode::StorageUnavailable, Storage, Error),
            (DiagnosticCode::StorageBusy, Storage, Warn),
            (DiagnosticCode::ExportDestinationRejected, Storage, Error),
            (DiagnosticCode::UnmappedSignal, Unknown, Warn),
            (DiagnosticCode::UnknownFailure, Unknown, Error),
        ];

        assert_eq!(DiagnosticCode::ALL.len(), expected.len());
        for (code, phase, level) in expected {
            assert!(
                DiagnosticCode::ALL.contains(&code),
                "missing {code:?} from ALL"
            );
            assert_eq!(code.phase(), phase, "phase mismatch for {code:?}");
            assert_eq!(code.level(), level, "level mismatch for {code:?}");
        }

        for &code in DiagnosticCode::ALL {
            let found = expected.iter().any(|(expected, _, _)| *expected == code);
            assert!(found, "unmapped code {code:?}");
        }
    }

    #[test]
    fn event_reports_derived_phase_and_level() {
        let event =
            DiagnosticEvent::new(42, DiagnosticCode::JvmPrepareFailed, DiagnosticDetail::None);
        assert_eq!(event.ts_ms(), 42);
        assert_eq!(event.phase(), DiagnosticPhase::Jvm);
        assert_eq!(event.level(), DiagnosticLevel::Error);
        assert_eq!(event.code(), DiagnosticCode::JvmPrepareFailed);
        assert_eq!(event.detail(), DiagnosticDetail::None);
    }

    #[test]
    fn percent_fails_closed_above_one_hundred() {
        assert!(Percent::new(0).is_some());
        assert_eq!(Percent::new(100).unwrap().get(), 100);
        assert!(Percent::new(101).is_none());
        assert!(Percent::new(u8::MAX).is_none());
    }

    #[test]
    fn invalid_limits_fail_closed() {
        assert!(DiagnosticsLimits::new(0, 1024, 64).is_none());
        assert!(DiagnosticsLimits::new(1, 0, 64).is_none());
        assert!(DiagnosticsLimits::new(1, 1024, 0).is_none());
        assert!(DiagnosticsLimits::new(1, 64, 65).is_none());
        assert!(DiagnosticsLimits::new(1, 64, 64).is_some());
        assert_eq!(
            DiagnosticsLimits::default(),
            DiagnosticsLimits {
                max_entries: DEFAULT_MAX_ENTRIES,
                max_bytes: DEFAULT_MAX_BYTES,
                max_event_bytes: DEFAULT_MAX_EVENT_BYTES,
            }
        );
    }

    #[test]
    fn entry_cap_drops_oldest_and_counts_them() {
        let size = event_size(DiagnosticCode::DownloadStarted);
        let limits = DiagnosticsLimits::new(3, size * 16, size * 2).unwrap();
        let buffer = DiagnosticsBuffer::new(limits);

        for ts in 1..=5 {
            let receipt = buffer.record_code(ts, DiagnosticCode::DownloadStarted);
            assert_eq!(receipt.outcome, PushOutcome::Stored);
        }

        let snapshot = buffer.snapshot();
        let timestamps: Vec<u64> = snapshot
            .events()
            .iter()
            .map(|event| event.ts_ms())
            .collect();
        assert_eq!(timestamps, vec![3, 4, 5]);
        assert_eq!(snapshot.accepted(), 5);
        assert_eq!(snapshot.dropped_oldest(), 2);
        assert_eq!(snapshot.rejected_oversize(), 0);
        assert!(snapshot.is_truncated());
        assert!(snapshot.has_loss());
        assert_eq!(snapshot.stored_bytes(), size * 3);
        assert_eq!(buffer.len(), 3);
        assert!(!buffer.is_empty());
    }

    #[test]
    fn byte_cap_drops_oldest_until_the_new_event_fits() {
        let size = event_size(DiagnosticCode::JvmReady);
        let limits = DiagnosticsLimits::new(100, size * 2 + size / 2, size).unwrap();
        let buffer = DiagnosticsBuffer::new(limits);

        for ts in 1..=3 {
            let receipt = buffer.record_code(ts, DiagnosticCode::JvmReady);
            assert_eq!(receipt.outcome, PushOutcome::Stored);
        }

        let snapshot = buffer.snapshot();
        let timestamps: Vec<u64> = snapshot
            .events()
            .iter()
            .map(|event| event.ts_ms())
            .collect();
        assert_eq!(timestamps, vec![2, 3]);
        assert_eq!(snapshot.stored_bytes(), size * 2);
        assert_eq!(snapshot.dropped_oldest(), 1);
        assert!(snapshot.stored_bytes() <= limits.max_bytes());
    }

    #[test]
    fn push_receipt_reports_evictions() {
        let size = event_size(DiagnosticCode::IsolationRunning);
        let limits = DiagnosticsLimits::new(2, size * 8, size).unwrap();
        let buffer = DiagnosticsBuffer::new(limits);

        assert_eq!(
            buffer
                .record_code(1, DiagnosticCode::IsolationRunning)
                .evicted,
            0
        );
        assert_eq!(
            buffer
                .record_code(2, DiagnosticCode::IsolationRunning)
                .evicted,
            0
        );
        assert_eq!(
            buffer
                .record_code(3, DiagnosticCode::IsolationRunning)
                .evicted,
            1
        );
    }

    #[test]
    fn oversize_event_is_rejected_without_evicting_history() {
        let size = event_size(DiagnosticCode::StorageBusy);
        let limits = DiagnosticsLimits::new(8, size * 8, size).unwrap();
        let buffer = DiagnosticsBuffer::new(limits);
        buffer.record_code(1, DiagnosticCode::StorageBusy);

        let oversized = DiagnosticEvent::new(
            2,
            DiagnosticCode::IsolationRecoveryRequired,
            DiagnosticDetail::Exit(DiagnosticExitKind::StopForced),
        );
        assert!(oversized.estimated_bytes() > size);
        let receipt = buffer.record(oversized);

        assert_eq!(receipt.outcome, PushOutcome::RejectedOversize);
        assert_eq!(receipt.evicted, 0);
        let snapshot = buffer.snapshot();
        assert_eq!(snapshot.events().len(), 1);
        assert_eq!(snapshot.events()[0].ts_ms(), 1);
        assert_eq!(snapshot.accepted(), 1);
        assert_eq!(snapshot.dropped_oldest(), 0);
        assert_eq!(snapshot.rejected_oversize(), 1);
        assert!(!snapshot.is_truncated());
        assert!(snapshot.has_loss());
    }

    #[test]
    fn snapshot_is_an_independent_copy() {
        let buffer = DiagnosticsBuffer::default();
        buffer.record_code(1, DiagnosticCode::LoaderPending);
        let snapshot = buffer.snapshot();

        buffer.record_code(2, DiagnosticCode::LoaderReady);

        assert_eq!(snapshot.events().len(), 1);
        assert_eq!(snapshot.accepted(), 1);
        assert_eq!(buffer.snapshot().events().len(), 2);
        assert_eq!(buffer.snapshot().accepted(), 2);
    }

    #[test]
    fn detail_is_typed_and_bounded() {
        let percent = Percent::new(75).unwrap();
        let event = DiagnosticEvent::new(
            7,
            DiagnosticCode::DownloadProgress,
            DiagnosticDetail::Percent(percent),
        );
        assert_eq!(event.detail(), DiagnosticDetail::Percent(percent));
        assert_eq!(DiagnosticDetail::None.encoded_len(), 0);
        assert_eq!(DiagnosticDetail::Attempt(3).encoded_len(), 1);
        assert_eq!(
            DiagnosticDetail::Exit(DiagnosticExitKind::Completed).encoded_len(),
            1
        );
    }

    #[test]
    fn concurrent_producers_are_accounted_for() {
        let size = event_size(DiagnosticCode::DownloadProgress);
        let limits = DiagnosticsLimits::new(8, size * 512, size).unwrap();
        let buffer = DiagnosticsBuffer::new(limits);

        let handles: Vec<_> = (0..4)
            .map(|worker| {
                let buffer = buffer.clone();
                std::thread::spawn(move || {
                    for offset in 0..50u64 {
                        buffer.record_code(worker * 50 + offset, DiagnosticCode::DownloadProgress);
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().expect("producer thread panicked");
        }

        let snapshot = buffer.snapshot();
        assert_eq!(snapshot.accepted(), 200);
        assert_eq!(snapshot.events().len(), 8);
        assert_eq!(snapshot.dropped_oldest(), 192);
        assert_eq!(snapshot.rejected_oversize(), 0);
        assert!(snapshot.stored_bytes() <= limits.max_bytes());
    }

    #[test]
    fn separate_buffers_do_not_share_session_state() {
        let first = DiagnosticsBuffer::default();
        let second = DiagnosticsBuffer::default();

        first.record_code(1, DiagnosticCode::AccountUnavailable);

        assert_eq!(first.len(), 1);
        assert!(second.is_empty());
        assert_eq!(second.snapshot().accepted(), 0);
        assert_eq!(second.snapshot().dropped_oldest(), 0);
    }

    #[test]
    fn buffer_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<DiagnosticsBuffer>();
        assert_send_sync::<DiagnosticsSnapshot>();
    }
}
