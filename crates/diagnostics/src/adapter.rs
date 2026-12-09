// SPDX-License-Identifier: MPL-2.0
//! Pure producer adapters for the closed diagnostics taxonomy.
//!
//! This module is [CDESK-52] Slice B. It translates the redacted signals that
//! Carbon's services already expose into [`crate::DiagnosticEvent`] values.
//!
//! Every input is a closed enum or a validated number. There is deliberately no
//! `&str`, `Path`, UUID, error or message parameter anywhere in this module, so
//! a producer has no way to forward an account name, email, identifier, path,
//! token, server address, command line or free-form failure text. A signal that
//! does not have a truthful code uses [`UnknownSignal::Unmapped`], which maps to
//! [`crate::DiagnosticCode::UnmappedSignal`] without detail.
//!
//! The adapters are pure: they allocate nothing, perform no I/O and do not
//! subscribe to, poll or change any producer. A later slice can call
//! [`ProducerAdapter::record`] from an existing observer without changing the
//! mapping, and the mapping itself can be unit tested without a ring.
//!
//! [CDESK-52]: https://carbonpanel.atlassian.net/browse/CDESK-52

use crate::{
    DiagnosticCode, DiagnosticDetail, DiagnosticEvent, DiagnosticExitKind, DiagnosticsBuffer,
    Percent, PushReceipt,
};

/// A redacted account-readiness signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountSignal {
    /// No usable account for the requested action.
    Unavailable,
    /// Readiness is blocked; the reason is already redacted upstream.
    Blocked,
}

/// A managed download signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadSignal {
    /// A managed download started.
    Started,
    /// A validated progress percentage.
    Progress(Percent),
    /// The download failed. `attempt` is the retry counter, where zero means
    /// the producer did not know it.
    Failed { attempt: u8 },
}

/// Managed Java preparation or readiness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JvmSignal {
    /// No compatible runtime is available.
    Unavailable,
    /// A compatible managed runtime is ready.
    Ready,
    /// Preparing the managed runtime failed.
    PrepareFailed,
}

/// Loader or pack metadata readiness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoaderSignal {
    /// Requirements are still pending.
    Pending,
    /// Metadata is ready.
    Ready,
    /// Metadata is invalid.
    Invalid,
}

/// Protected-run lifecycle signals.
///
/// This mirrors the session phase/outcome meaning without depending on the
/// session crate, so a producer-side adapter cannot pull in session internals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsolationSignal {
    /// The run was admitted into its OS boundary.
    Admitted,
    /// The run is active.
    Running,
    /// A stop was requested and the run is stopping or draining.
    Stopping,
    /// The run ended before completion.
    Stopped(DiagnosticExitKind),
    /// The run failed.
    Failed(DiagnosticExitKind),
    /// Recovery is required before another attempt.
    RecoveryRequired,
}

/// Local storage and export-destination safety signals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageSignal {
    /// Local app storage is unavailable.
    Unavailable,
    /// Storage is busy or reserved by another owner.
    Busy,
    /// An export destination was refused before any write.
    ExportDestinationRejected,
}

/// Signals whose phase cannot be named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnknownSignal {
    /// A redacted signal with no truthful specific code.
    Unmapped,
    /// A redacted failure that could not be classified.
    UnknownFailure,
}

/// One typed producer input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProducerSignal {
    Account(AccountSignal),
    Download(DownloadSignal),
    Jvm(JvmSignal),
    Loader(LoaderSignal),
    Isolation(IsolationSignal),
    Storage(StorageSignal),
    Unknown(UnknownSignal),
}

impl From<AccountSignal> for ProducerSignal {
    fn from(signal: AccountSignal) -> Self {
        Self::Account(signal)
    }
}

impl From<DownloadSignal> for ProducerSignal {
    fn from(signal: DownloadSignal) -> Self {
        Self::Download(signal)
    }
}

impl From<JvmSignal> for ProducerSignal {
    fn from(signal: JvmSignal) -> Self {
        Self::Jvm(signal)
    }
}

impl From<LoaderSignal> for ProducerSignal {
    fn from(signal: LoaderSignal) -> Self {
        Self::Loader(signal)
    }
}

impl From<IsolationSignal> for ProducerSignal {
    fn from(signal: IsolationSignal) -> Self {
        Self::Isolation(signal)
    }
}

impl From<StorageSignal> for ProducerSignal {
    fn from(signal: StorageSignal) -> Self {
        Self::Storage(signal)
    }
}

impl From<UnknownSignal> for ProducerSignal {
    fn from(signal: UnknownSignal) -> Self {
        Self::Unknown(signal)
    }
}

/// Maps one producer signal to an event with the code's fixed phase and level.
///
/// The mapping is total and stateless: each signal has exactly one truthful
/// code, and no input can choose a phase, level, summary or detail kind outside
/// the closed taxonomy.
pub const fn signal_event(ts_ms: u64, signal: ProducerSignal) -> DiagnosticEvent {
    let (code, detail) = match signal {
        ProducerSignal::Account(signal) => match signal {
            AccountSignal::Unavailable => {
                (DiagnosticCode::AccountUnavailable, DiagnosticDetail::None)
            }
            AccountSignal::Blocked => (DiagnosticCode::AccountBlocked, DiagnosticDetail::None),
        },
        ProducerSignal::Download(signal) => match signal {
            DownloadSignal::Started => (DiagnosticCode::DownloadStarted, DiagnosticDetail::None),
            DownloadSignal::Progress(percent) => (
                DiagnosticCode::DownloadProgress,
                DiagnosticDetail::Percent(percent),
            ),
            DownloadSignal::Failed { attempt } => (
                DiagnosticCode::DownloadFailed,
                DiagnosticDetail::Attempt(attempt),
            ),
        },
        ProducerSignal::Jvm(signal) => match signal {
            JvmSignal::Unavailable => (DiagnosticCode::JvmUnavailable, DiagnosticDetail::None),
            JvmSignal::Ready => (DiagnosticCode::JvmReady, DiagnosticDetail::None),
            JvmSignal::PrepareFailed => (DiagnosticCode::JvmPrepareFailed, DiagnosticDetail::None),
        },
        ProducerSignal::Loader(signal) => match signal {
            LoaderSignal::Pending => (DiagnosticCode::LoaderPending, DiagnosticDetail::None),
            LoaderSignal::Ready => (DiagnosticCode::LoaderReady, DiagnosticDetail::None),
            LoaderSignal::Invalid => (DiagnosticCode::LoaderInvalid, DiagnosticDetail::None),
        },
        ProducerSignal::Isolation(signal) => match signal {
            IsolationSignal::Admitted => {
                (DiagnosticCode::IsolationAdmitted, DiagnosticDetail::None)
            }
            IsolationSignal::Running => (DiagnosticCode::IsolationRunning, DiagnosticDetail::None),
            IsolationSignal::Stopping => {
                (DiagnosticCode::IsolationStopping, DiagnosticDetail::None)
            }
            IsolationSignal::Stopped(kind) => (
                DiagnosticCode::IsolationStopped,
                DiagnosticDetail::Exit(kind),
            ),
            IsolationSignal::Failed(kind) => (
                DiagnosticCode::IsolationFailed,
                DiagnosticDetail::Exit(kind),
            ),
            IsolationSignal::RecoveryRequired => (
                DiagnosticCode::IsolationRecoveryRequired,
                DiagnosticDetail::None,
            ),
        },
        ProducerSignal::Storage(signal) => match signal {
            StorageSignal::Unavailable => {
                (DiagnosticCode::StorageUnavailable, DiagnosticDetail::None)
            }
            StorageSignal::Busy => (DiagnosticCode::StorageBusy, DiagnosticDetail::None),
            StorageSignal::ExportDestinationRejected => (
                DiagnosticCode::ExportDestinationRejected,
                DiagnosticDetail::None,
            ),
        },
        ProducerSignal::Unknown(signal) => match signal {
            UnknownSignal::Unmapped => (DiagnosticCode::UnmappedSignal, DiagnosticDetail::None),
            UnknownSignal::UnknownFailure => {
                (DiagnosticCode::UnknownFailure, DiagnosticDetail::None)
            }
        },
    };
    DiagnosticEvent::new(ts_ms, code, detail)
}

/// The redacted session phase, mirrored so this crate needs no session
/// dependency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionPhase {
    Starting,
    Running,
    Stopping,
    Draining,
    Finishing,
    Finished,
}

/// The redacted terminal session outcome, mirrored for the same reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionEnd {
    Completed,
    StopRequested,
    StopForced,
    SampleFailed,
    Unsettled,
}

/// Maps one session phase to an event, or `None` when the phase has no truthful
/// code.
///
/// `Finishing` and `Finished` carry no outcome of their own. The terminal record
/// is [`SessionEnd`]; claiming a stop before that record is settled would be a
/// guess.
pub const fn session_phase_event(ts_ms: u64, phase: SessionPhase) -> Option<DiagnosticEvent> {
    let code = match phase {
        SessionPhase::Starting => DiagnosticCode::IsolationAdmitted,
        SessionPhase::Running => DiagnosticCode::IsolationRunning,
        SessionPhase::Stopping | SessionPhase::Draining => DiagnosticCode::IsolationStopping,
        SessionPhase::Finishing | SessionPhase::Finished => return None,
    };
    Some(DiagnosticEvent::new(ts_ms, code, DiagnosticDetail::None))
}

/// Maps one terminal session outcome to an event, or `None` when the outcome has
/// no truthful code.
///
/// `Completed` has no truthful code in the current taxonomy:
/// [`DiagnosticCode::IsolationStopped`] means the run stopped before completion,
/// so mapping a completed run to it would falsely report a stop. `Unsettled`
/// cannot name a specific cause and becomes the deliberately generic
/// [`DiagnosticCode::UnmappedSignal`] instead of claiming a failure the session
/// did not confirm.
pub const fn session_end_event(ts_ms: u64, end: SessionEnd) -> Option<DiagnosticEvent> {
    let (code, detail) = match end {
        SessionEnd::Completed => return None,
        SessionEnd::StopRequested => (
            DiagnosticCode::IsolationStopped,
            DiagnosticDetail::Exit(DiagnosticExitKind::StopRequested),
        ),
        SessionEnd::StopForced => (
            DiagnosticCode::IsolationStopped,
            DiagnosticDetail::Exit(DiagnosticExitKind::StopForced),
        ),
        SessionEnd::SampleFailed => (
            DiagnosticCode::IsolationFailed,
            DiagnosticDetail::Exit(DiagnosticExitKind::Failed),
        ),
        SessionEnd::Unsettled => (DiagnosticCode::UnmappedSignal, DiagnosticDetail::None),
    };
    Some(DiagnosticEvent::new(ts_ms, code, detail))
}

/// Records mapped signals into one bounded ring.
///
/// The adapter owns no state beyond the ring handle it was built with. It does
/// not spawn work, buffer independently or hold a lock across caller code.
#[derive(Debug, Clone)]
pub struct ProducerAdapter {
    buffer: DiagnosticsBuffer,
}

impl ProducerAdapter {
    pub fn new(buffer: DiagnosticsBuffer) -> Self {
        Self { buffer }
    }

    /// The ring this adapter writes to.
    pub fn buffer(&self) -> &DiagnosticsBuffer {
        &self.buffer
    }

    /// Maps and records one signal, returning the ring's own receipt.
    pub fn record(&self, ts_ms: u64, signal: ProducerSignal) -> PushReceipt {
        self.buffer.record(signal_event(ts_ms, signal))
    }
}

/// One typed input for every taxonomy code, in [`DiagnosticCode::ALL`] order.
///
/// Tests use this table to prove the taxonomy and the adapter stay in step.
/// It is test-only so it cannot be mistaken for a production schedule.
#[cfg(test)]
pub(crate) const ALL_SIGNALS: &[ProducerSignal] = &[
    ProducerSignal::Account(AccountSignal::Unavailable),
    ProducerSignal::Account(AccountSignal::Blocked),
    ProducerSignal::Download(DownloadSignal::Started),
    ProducerSignal::Download(DownloadSignal::Progress(HALF_PERCENT)),
    ProducerSignal::Download(DownloadSignal::Failed { attempt: 2 }),
    ProducerSignal::Jvm(JvmSignal::Unavailable),
    ProducerSignal::Jvm(JvmSignal::Ready),
    ProducerSignal::Jvm(JvmSignal::PrepareFailed),
    ProducerSignal::Loader(LoaderSignal::Pending),
    ProducerSignal::Loader(LoaderSignal::Ready),
    ProducerSignal::Loader(LoaderSignal::Invalid),
    ProducerSignal::Isolation(IsolationSignal::Admitted),
    ProducerSignal::Isolation(IsolationSignal::Running),
    ProducerSignal::Isolation(IsolationSignal::Stopping),
    ProducerSignal::Isolation(IsolationSignal::Stopped(DiagnosticExitKind::StopRequested)),
    ProducerSignal::Isolation(IsolationSignal::Failed(DiagnosticExitKind::Failed)),
    ProducerSignal::Isolation(IsolationSignal::RecoveryRequired),
    ProducerSignal::Storage(StorageSignal::Unavailable),
    ProducerSignal::Storage(StorageSignal::Busy),
    ProducerSignal::Storage(StorageSignal::ExportDestinationRejected),
    ProducerSignal::Unknown(UnknownSignal::Unmapped),
    ProducerSignal::Unknown(UnknownSignal::UnknownFailure),
];

#[cfg(test)]
const HALF_PERCENT: Percent = match Percent::new(50) {
    Some(percent) => percent,
    None => panic!("50 is a valid percent"),
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DiagnosticLevel, DiagnosticPhase, DiagnosticsLimits};

    const TS: u64 = 1_796_600_000_000;

    #[test]
    fn every_signal_maps_to_its_taxonomy_code() {
        assert_eq!(ALL_SIGNALS.len(), DiagnosticCode::ALL.len());

        let mut seen = Vec::new();
        for (signal, code) in ALL_SIGNALS.iter().zip(DiagnosticCode::ALL) {
            let event = signal_event(TS, *signal);
            assert_eq!(event.ts_ms(), TS);
            assert_eq!(event.code(), *code, "wrong code for {signal:?}");
            assert_eq!(event.phase(), code.phase(), "derived phase for {signal:?}");
            assert_eq!(event.level(), code.level(), "derived level for {signal:?}");
            assert!(
                !seen.contains(&event.code()),
                "duplicate mapping for {code:?}"
            );
            seen.push(event.code());
        }

        for code in DiagnosticCode::ALL {
            assert!(seen.contains(code), "{code:?} has no producer input");
        }
    }

    #[test]
    fn detail_is_typed_and_never_free_text() {
        let progress = signal_event(
            TS,
            ProducerSignal::Download(DownloadSignal::Progress(HALF_PERCENT)),
        );
        assert_eq!(progress.detail(), DiagnosticDetail::Percent(HALF_PERCENT));

        let failed = signal_event(
            TS,
            ProducerSignal::Download(DownloadSignal::Failed { attempt: 4 }),
        );
        assert_eq!(failed.detail(), DiagnosticDetail::Attempt(4));

        for kind in [
            DiagnosticExitKind::Completed,
            DiagnosticExitKind::StopRequested,
            DiagnosticExitKind::StopForced,
            DiagnosticExitKind::Failed,
            DiagnosticExitKind::Cancelled,
        ] {
            let stopped = signal_event(
                TS,
                ProducerSignal::Isolation(IsolationSignal::Stopped(kind)),
            );
            assert_eq!(stopped.detail(), DiagnosticDetail::Exit(kind));
            assert_eq!(stopped.code(), DiagnosticCode::IsolationStopped);

            let failed = signal_event(TS, ProducerSignal::Isolation(IsolationSignal::Failed(kind)));
            assert_eq!(failed.detail(), DiagnosticDetail::Exit(kind));
            assert_eq!(failed.code(), DiagnosticCode::IsolationFailed);
        }
    }

    #[test]
    fn session_phase_table_is_explicit() {
        let table: [(SessionPhase, Option<DiagnosticCode>); 6] = [
            (
                SessionPhase::Starting,
                Some(DiagnosticCode::IsolationAdmitted),
            ),
            (
                SessionPhase::Running,
                Some(DiagnosticCode::IsolationRunning),
            ),
            (
                SessionPhase::Stopping,
                Some(DiagnosticCode::IsolationStopping),
            ),
            (
                SessionPhase::Draining,
                Some(DiagnosticCode::IsolationStopping),
            ),
            (SessionPhase::Finishing, None),
            (SessionPhase::Finished, None),
        ];

        for (phase, expected) in table {
            let event = session_phase_event(TS, phase);
            assert_eq!(event.map(|event| event.code()), expected, "{phase:?}");
            if let Some(event) = event {
                assert_eq!(event.phase(), DiagnosticPhase::Isolation);
                assert_eq!(event.detail(), DiagnosticDetail::None);
            }
        }
    }

    #[test]
    fn every_session_end_maps_to_its_documented_signal() {
        let table: [(SessionEnd, Option<(DiagnosticCode, DiagnosticDetail)>); 5] = [
            (SessionEnd::Completed, None),
            (
                SessionEnd::StopRequested,
                Some((
                    DiagnosticCode::IsolationStopped,
                    DiagnosticDetail::Exit(DiagnosticExitKind::StopRequested),
                )),
            ),
            (
                SessionEnd::StopForced,
                Some((
                    DiagnosticCode::IsolationStopped,
                    DiagnosticDetail::Exit(DiagnosticExitKind::StopForced),
                )),
            ),
            (
                SessionEnd::SampleFailed,
                Some((
                    DiagnosticCode::IsolationFailed,
                    DiagnosticDetail::Exit(DiagnosticExitKind::Failed),
                )),
            ),
            (
                SessionEnd::Unsettled,
                Some((DiagnosticCode::UnmappedSignal, DiagnosticDetail::None)),
            ),
        ];

        for (end, expected) in table {
            let event = session_end_event(TS, end);
            match expected {
                None => assert!(event.is_none(), "{end:?} must not be reported"),
                Some((code, detail)) => {
                    let event = event.unwrap_or_else(|| panic!("{end:?} must be reported"));
                    assert_eq!(event.code(), code, "wrong code for {end:?}");
                    assert_eq!(event.detail(), detail, "wrong detail for {end:?}");
                    assert_eq!(event.phase(), code.phase());
                    assert_eq!(event.level(), code.level());
                }
            }
        }
    }

    #[test]
    fn completed_is_not_reported_as_a_stop_or_failure() {
        assert!(session_end_event(TS, SessionEnd::Completed).is_none());
    }

    #[test]
    fn unsettled_uses_the_generic_unknown_signal() {
        let event = session_end_event(TS, SessionEnd::Unsettled).expect("unsettled still signals");
        assert_eq!(event.code(), DiagnosticCode::UnmappedSignal);
        assert_eq!(event.phase(), DiagnosticPhase::Unknown);
        assert_eq!(event.level(), DiagnosticLevel::Warn);
        assert_eq!(event.detail(), DiagnosticDetail::None);
    }

    #[test]
    fn finishing_and_finished_do_not_claim_a_stop() {
        assert!(session_phase_event(TS, SessionPhase::Finishing).is_none());
        assert!(session_phase_event(TS, SessionPhase::Finished).is_none());
    }

    #[test]
    fn adapter_records_every_code_in_the_bounded_ring() {
        let buffer = DiagnosticsBuffer::new(DiagnosticsLimits::default());
        let adapter = ProducerAdapter::new(buffer.clone());

        for (index, signal) in ALL_SIGNALS.iter().enumerate() {
            let receipt = adapter.record(TS + index as u64, *signal);
            assert_eq!(receipt.outcome, crate::PushOutcome::Stored);
            assert_eq!(receipt.evicted, 0);
        }

        let snapshot = adapter.buffer().snapshot();
        assert_eq!(snapshot.accepted(), DiagnosticCode::ALL.len() as u64);
        assert_eq!(snapshot.events().len(), DiagnosticCode::ALL.len());
        assert_eq!(snapshot.rejected_oversize(), 0);
        assert!(!snapshot.has_loss());
        assert_eq!(buffer.snapshot(), snapshot);
    }

    #[test]
    fn adapter_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<ProducerAdapter>();
        assert_send_sync::<ProducerSignal>();
    }
}
