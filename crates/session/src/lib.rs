// SPDX-License-Identifier: MPL-2.0
//! A labelled window for the repository-owned isolation fixture. No Minecraft launches.
//! [`launch`] validates the typed handoff a production runner will consume.
use serde::Serialize;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
use std::path::PathBuf;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
use std::sync::{Mutex, OnceLock};
use std::{
    fmt, io,
    path::Path,
    sync::mpsc::{self, RecvTimeoutError},
    time::Duration,
};
use uuid::Uuid;

pub mod boundary;
pub mod launch;
pub mod preflight;
pub mod reservation;
#[cfg(all(windows, target_arch = "x86_64"))]
mod windows;

pub use boundary::{BoundaryId, BoundaryKind, IsolationAvailability, ProbeKind, UnsupportedReason};
pub use launch::{LaunchArg, LaunchEnvironment, LaunchGrants, LaunchSpec, LaunchSpecError};
pub use preflight::{
    BubblewrapFacts, BubblewrapVersion, CgroupFacts, HostFacts, UserNamespaces, MINIMUM_BUBBLEWRAP,
};
pub use reservation::{
    LaunchRequest, NetworkBoundaryReport, RequestedGrants, Reservation, RunHandle,
};

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod windows_state;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionReport {
    pub sample_count: u32,
    pub saved: bool,
}

#[derive(Debug)]
pub enum SessionError {
    Unsupported,
    RuntimeNotReady,
    Busy,
    RecoveryRequired,
    InvalidProfile,
    Stopped,
    Data(io::Error),
    Isolation(io::Error),
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unsupported => "This build does not include the protected Java test window.",
            Self::RuntimeNotReady => "Prepare the matching managed Java before opening the protected test window.",
            Self::Busy => "This profile already has a protected test or Java preparation in progress.",
            Self::RecoveryRequired => "A previous protected test could not confirm its processes stopped. This profile cannot start another protected test until recovery confirms it.",
            Self::InvalidProfile => "The profile cannot store a disposable test save.",
            Self::Stopped => "The protected test was stopped before it finished. Its disposable save was not published.",
            Self::Data(_) => "Could not read or write the disposable test save. Check local app storage.",
            Self::Isolation(_) => "Carbon could not complete the protected Java test. No unprotected session was opened.",
        })
    }
}

impl std::error::Error for SessionError {}

/// Whether the selected build contains the fixed fixture and a native isolation backend.
pub const fn supported() -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return windows::supported();
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    false
}

/// Acquire the shared lifecycle lock, initializing an older library first.
///
/// A library created before the lock existed has no `personal/lifecycle.lock`.
/// The shared path must not manufacture it, so a missing lock falls back to the
/// exclusive path's one-time creation and then takes the shared lock the run
/// holds. The exclusive attempt is non-blocking: a concurrent lifecycle mutation
/// still reports [`SessionError::Busy`], and a root the lifecycle crate refuses
/// stays unavailable.
fn shared_lifecycle(root: &Path) -> Result<carbon_lifecycle::LifecycleLock, SessionError> {
    match carbon_lifecycle::try_shared(root) {
        Ok(guard) => Ok(guard),
        Err(carbon_lifecycle::LifecycleError::Unavailable) => {
            match carbon_lifecycle::try_exclusive(root) {
                Ok(guard) => {
                    drop(guard);
                    carbon_lifecycle::try_shared(root).map_err(lifecycle_error)
                }
                // Another run may be initializing the same legacy library. Its
                // exclusive guard is brief, so retry the shared acquisition
                // once instead of failing a sample that could proceed.
                Err(carbon_lifecycle::LifecycleError::Busy) => {
                    match carbon_lifecycle::try_shared(root) {
                        // The competing profile initializer can still hold the
                        // writer lock before lifecycle.lock has been published.
                        Err(carbon_lifecycle::LifecycleError::Unavailable) => {
                            Err(SessionError::Busy)
                        }
                        result => result.map_err(lifecycle_error),
                    }
                }
                Err(error) => Err(lifecycle_error(error)),
            }
        }
        Err(error) => Err(lifecycle_error(error)),
    }
}

fn lifecycle_error(error: carbon_lifecycle::LifecycleError) -> SessionError {
    match error {
        carbon_lifecycle::LifecycleError::Busy => SessionError::Busy,
        _ => SessionError::Data(io::Error::other(
            "The instance lifecycle lock is unavailable.",
        )),
    }
}

/// One shared lifecycle guard kept alive because recovery is still owed.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
struct RetainedLease {
    root: PathBuf,
    profile: Uuid,
    _guard: carbon_lifecycle::LifecycleLock,
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn retained_leases() -> &'static Mutex<Vec<RetainedLease>> {
    static LEASES: OnceLock<Mutex<Vec<RetainedLease>>> = OnceLock::new();
    LEASES.get_or_init(|| Mutex::new(Vec::new()))
}

/// Keep this process's lifecycle guard after a recovery-required run.
///
/// The pending record alone only fences this profile; the shared lock is what
/// keeps every lifecycle mutation out until a later run confirms the previous
/// process tree is gone. A guard for the same root and profile is already
/// effective, so retain it once.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn retain_recovery_lease(root: &Path, profile: Uuid, guard: carbon_lifecycle::LifecycleLock) {
    let root = root.to_path_buf();
    let mut leases = retained_leases()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if leases
        .iter()
        .any(|lease| lease.root == root && lease.profile == profile)
    {
        return;
    }
    leases.push(RetainedLease {
        root,
        profile,
        _guard: guard,
    });
}

/// Release the retained guard once a run has drained cleanly.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn release_recovery_lease(root: &Path, profile: Uuid) {
    let mut leases = retained_leases()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    leases.retain(|lease| !(lease.root == root && lease.profile == profile));
}

/// Run the fixed local window to completion for an existing app-owned profile.
/// This blocking call accepts no executable, user-controlled directory or command arguments.
pub fn run(root: &Path, profile_id: Uuid, java_major: u16) -> Result<SessionReport, SessionError> {
    run_with_admission(root, profile_id, java_major, |_| {})
}

/// Run the fixed local window and report the admitted run's redacted UUID.
///
/// `on_admitted` runs on the calling thread after admission has published the
/// run, so a later [`subscribe`] or [`stop`] call can name it. It is called at
/// most once and must not block. A failure before admission leaves it uncalled.
pub fn run_with_admission(
    root: &Path,
    profile_id: Uuid,
    java_major: u16,
    on_admitted: impl FnMut(Uuid),
) -> Result<SessionReport, SessionError> {
    run_with_admission_scratch(root, profile_id, java_major, None, on_admitted)
}

/// The same admission path with a caller-supplied per-run scratch directory.
/// The prepared reservation uses this so the child's temporary files stay
/// inside the instance's protected state; the direct sample path has none.
pub(crate) fn run_with_admission_scratch(
    root: &Path,
    profile_id: Uuid,
    java_major: u16,
    scratch: Option<&Path>,
    on_admitted: impl FnMut(Uuid),
) -> Result<SessionReport, SessionError> {
    if profile_id.get_version() != Some(uuid::Version::Random) {
        return Err(SessionError::InvalidProfile);
    }
    if !supported() {
        return Err(SessionError::Unsupported);
    }
    // A run is shared activity on the library. Hold the lifecycle lock for the
    // whole run so a lifecycle mutation cannot begin after this point, and fail
    // closed when a mutation already holds it. The guard is dropped when this
    // function returns, after the run has drained. When recovery cannot yet
    // confirm the previous tree is gone, the guard stays retained: the pending
    // record alone would not stop a mutation for another profile.
    let lifecycle = shared_lifecycle(root)?;
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        let mut on_admitted = on_admitted;
        let result = windows::run(
            root,
            profile_id,
            java_major,
            scratch,
            false,
            &mut on_admitted,
        );
        settle_run(root, profile_id, lifecycle, result)
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = (
            root,
            profile_id,
            java_major,
            scratch,
            on_admitted,
            lifecycle,
        );
        Err(SessionError::Unsupported)
    }
}

/// Retain or release the run's lifecycle guard according to its outcome.
///
/// A run that could not confirm the previous process tree is gone keeps the
/// shared lock alive in this process, so a lifecycle mutation stays `Busy`
/// instead of trusting only the profile's pending record. A clean drain
/// releases both the run's guard and any guard a previous recovery retained.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn settle_run(
    root: &Path,
    profile_id: Uuid,
    lifecycle: carbon_lifecycle::LifecycleLock,
    result: Result<SessionReport, SessionError>,
) -> Result<SessionReport, SessionError> {
    match result {
        Err(SessionError::RecoveryRequired) => {
            retain_recovery_lease(root, profile_id, lifecycle);
            Err(SessionError::RecoveryRequired)
        }
        Ok(report) => {
            drop(lifecycle);
            release_recovery_lease(root, profile_id);
            Ok(report)
        }
        Err(error) => {
            drop(lifecycle);
            Err(error)
        }
    }
}

/// A redacted phase for one protected run. The run UUID names the reservation,
/// the pending record and the OS boundary; it carries no path or identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RunPhase {
    Starting,
    Running,
    Stopping,
    Draining,
    /// The owner observed an empty tree and is settling the run. A stop request
    /// that arrives now reports this phase and cannot replace the outcome.
    Finishing,
    /// The owner retired the run. A stale observer can still read this phase
    /// from its own handle; the terminal record is [`RunOutcome`].
    Finished,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunState {
    pub run: Uuid,
    pub instance: Uuid,
    pub phase: RunPhase,
}

/// Why a protected run ended. Every value is redacted: the record carries only
/// the opaque run and instance IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RunEnd {
    /// The owner observed an empty tree, finished every post-launch check and
    /// settled the completed sample.
    Completed,
    /// This process asked the run to stop, the tree drained inside the close
    /// bound without this process ending it, the owner completed its shutdown
    /// checks and the boundary reported empty. Whether the game itself saved is
    /// not claimed.
    StopRequested,
    /// This process asked the run to stop, the close bound expired and this
    /// process terminated the remaining tree. The owner then confirmed the empty
    /// boundary. Whether the game saved is not claimed.
    StopForced,
    /// The owner confirmed an empty tree after the root process exited on its
    /// own, but that root reported a non-zero status. The sample ended without
    /// settling its own work, so the record does not claim a completion; the
    /// caller already has the concrete error.
    SampleFailed,
    /// The owner could not settle either outcome, including a stop whose drain
    /// or post-launch checks did not complete. The caller already has the
    /// concrete error; this record does not replace it.
    Unsettled,
}

/// The resource limit a run's OS boundary enforced against its payload. Every
/// value is redacted: it names the kind of limit, never a path or an identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ResourceLimit {
    /// The boundary refused a further process because the run's qualified
    /// active-process limit was already reached. The payload that asked for it
    /// saw the OS refuse the request; the run itself keeps its existing members.
    ActiveProcess,
}

/// The terminal record for one protected run. It is retained in memory for a
/// bounded window after [`RunPhase::Finished`] so a late observer can learn the
/// outcome without reading a path, process ID or account identity.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunOutcome {
    pub run: Uuid,
    pub instance: Uuid,
    pub end: RunEnd,
    /// `Some(true)` when the run's OS boundary reported no active members as it
    /// was retired, `Some(false)` when members remained and closing the boundary
    /// destroyed them, and `None` when that observation failed.
    pub drained: Option<bool>,
    /// `Some` when the run's OS boundary refused an additional process during
    /// the run, so the record explains a payload that could not start a helper
    /// instead of leaving that refusal unobserved.
    pub resource_limit: Option<ResourceLimit>,
}

/// One observed change for a subscribed run. State updates arrive in phase
/// order and exactly one `Finished` update ends the stream.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RunUpdate {
    State(RunState),
    Finished(RunOutcome),
}

/// A framework-neutral observer of one protected run. Dropping it only removes
/// this observer; the run continues under its owner.
pub struct RunSubscription {
    receiver: mpsc::Receiver<RunUpdate>,
}

impl RunSubscription {
    /// Wait for the next update. A finished run closes the channel after its one
    /// terminal update, so a disconnected channel means the owner retired.
    pub fn recv_timeout(&self, timeout: Duration) -> Result<RunUpdate, RecvTimeoutError> {
        self.receiver.recv_timeout(timeout)
    }
}

#[derive(Debug)]
pub enum RunControlError {
    Unsupported,
    /// No live run with that ID in this process. An earlier stop may already have
    /// finished, so callers treat this the same as an already stopped run.
    UnknownRun,
}

impl fmt::Display for RunControlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("This build cannot control a protected run."),
            Self::UnknownRun => f.write_str("No live protected run has that run ID."),
        }
    }
}

impl std::error::Error for RunControlError {}

/// Runs this build can currently inspect or stop. Empty when this build has no
/// protected sample backend or nothing is live.
pub fn active_runs() -> Vec<RunState> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return windows::active_runs();
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    Vec::new()
}

/// Redacted state for one live run, or `None` once its owner has finished.
pub fn inspect(run: Uuid) -> Option<RunState> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return windows::inspect(run);
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = run;
        None
    }
}

/// Observe one protected run's phase changes and terminal outcome.
///
/// A live run starts with its current state. A run that has already finished
/// yields its retained outcome once, and an ID this process never admitted is
/// rejected. The subscription is one-way: it cannot start, stop or reconfigure
/// a run.
pub fn subscribe(run: Uuid) -> Result<RunSubscription, RunControlError> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return windows::subscribe(run);
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = run;
        Err(RunControlError::Unsupported)
    }
}

/// The redacted terminal record for a run that finished in this process and is
/// still inside the bounded retention window, or `None` otherwise.
pub fn outcome(run: Uuid) -> Option<RunOutcome> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return windows::outcome(run);
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = run;
        None
    }
}

/// Request one run's own process tree to stop. The run UUID must already be
/// visible through [`active_runs`], so a rejected or unknown ID changes nothing.
///
/// Every visible window the tree owns is asked to close first, which lets a game
/// save and exit normally. A tree that has not drained after the documented
/// close bound is terminated. Repeating the request while the run drains reports
/// the same state and starts no new bound.
pub fn stop(run: Uuid) -> Result<RunState, RunControlError> {
    if !supported() {
        return Err(RunControlError::Unsupported);
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    return windows::stop(run);
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = run;
        Err(RunControlError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io};

    /// A refused admission must not touch the app-owned root: no profile save
    /// directory, no lease file and no reservation record may appear.
    #[track_caller]
    fn assert_root_untouched(root: &Path) {
        assert_eq!(
            fs::read_dir(root).unwrap().count(),
            0,
            "a refused admission created state under the library root"
        );
    }

    /// Once the run path has taken the shared lifecycle lock, a refused
    /// admission may leave only that lock behind: no profile save directory,
    /// no sample sessions and no reservation record may appear.
    #[track_caller]
    fn assert_only_the_lifecycle_lock(root: &Path) {
        for entry in fs::read_dir(root).unwrap() {
            let entry = entry.unwrap();
            assert_eq!(
                entry.file_name(),
                std::ffi::OsString::from("personal"),
                "a refused admission created state under the library root beyond the lifecycle lock"
            );
            assert!(
                entry.file_type().unwrap().is_dir(),
                "a refused admission left something other than the lifecycle lock directory"
            );
        }
    }

    /// The native launch interface only accepts a random (v4) profile. Nil and
    /// versioned-but-not-random identities are refused before the build, runtime
    /// or reservation are consulted, so no admission callback may run.
    #[test]
    fn non_random_profiles_are_refused_before_admission() {
        let root = tempfile::tempdir().unwrap();
        let mut admitted = 0;
        for profile in [
            Uuid::nil(),
            Uuid::from_bytes([0x11; 16]),
            Uuid::from_bytes([0x31; 16]),
            Uuid::from_bytes([0x51; 16]),
        ] {
            let result = run_with_admission(root.path(), profile, 25, |_| admitted += 1);
            assert!(
                matches!(result, Err(SessionError::InvalidProfile)),
                "profile {profile} must be refused as an invalid profile, got {result:?}"
            );
        }
        assert_eq!(admitted, 0, "a refused profile reported an admission");
        assert_root_untouched(root.path());
    }

    /// The play path names one qualified runtime major. Any other value is
    /// refused before the runtime lease or fixture state is created; only the
    /// library's lifecycle lock may be left behind.
    #[test]
    fn an_unqualified_runtime_major_is_refused_before_sample_state() {
        let root = tempfile::tempdir().unwrap();
        let mut admitted = 0;
        for major in [0, 8, 16, 19, 26] {
            let result = run_with_admission(root.path(), Uuid::new_v4(), major, |_| admitted += 1);
            assert_eq!(admitted, 0, "major {major} admitted a run");
            if supported() {
                assert!(
                    matches!(result, Err(SessionError::RuntimeNotReady)),
                    "major {major} must report an unprepared runtime, got {result:?}"
                );
            } else {
                assert!(
                    matches!(result, Err(SessionError::Unsupported)),
                    "major {major} must report an unsupported build, got {result:?}"
                );
            }
        }
        assert_only_the_lifecycle_lock(root.path());
    }

    /// A supported build still needs the managed runtime. Without it the launch
    /// is refused before the profile's disposable save or private lease exists,
    /// which is the session-side authorization gate for a cancelled play. Only
    /// the lifecycle lock may be left behind.
    #[test]
    fn a_missing_managed_runtime_is_refused_before_the_profile_save_exists() {
        let root = tempfile::tempdir().unwrap();
        let mut admitted = false;
        let result = run_with_admission(root.path(), Uuid::new_v4(), 25, |_| admitted = true);
        assert!(!admitted);
        if supported() {
            assert!(
                matches!(result, Err(SessionError::RuntimeNotReady)),
                "an unprepared runtime must be refused, got {result:?}"
            );
        } else {
            assert!(matches!(result, Err(SessionError::Unsupported)));
        }
        assert!(!root.path().join("sample-sessions").exists());
        assert_only_the_lifecycle_lock(root.path());
    }

    /// An unadmitted or already retired run ID is not a stale handle to a live
    /// session: it cannot be observed, subscribed to or stopped.
    #[test]
    fn an_unadmitted_run_id_cannot_be_observed_or_stopped() {
        let unknown = Uuid::new_v4();
        assert!(inspect(unknown).is_none());
        assert!(outcome(unknown).is_none());
        assert!(active_runs().iter().all(|state| state.run != unknown));
        assert!(matches!(
            subscribe(unknown),
            Err(RunControlError::UnknownRun | RunControlError::Unsupported)
        ));
        assert!(matches!(
            stop(unknown),
            Err(RunControlError::UnknownRun | RunControlError::Unsupported)
        ));
    }

    /// Refusal messages are shown to the shell and the player. They name the
    /// boundary, never the local path, profile or run identity that produced it.
    #[test]
    fn refusals_do_not_repeat_local_paths_or_identities() {
        let detail = "C:\\synthetic\\profiles\\7f3a1c2e\\sample-sessions";
        let run = Uuid::new_v4();
        for error in [
            SessionError::Data(io::Error::new(io::ErrorKind::PermissionDenied, detail)),
            SessionError::Isolation(io::Error::other(detail)),
        ] {
            let text = error.to_string();
            assert!(!text.contains("synthetic"), "leaked the root: {text}");
            assert!(!text.contains("7f3a1c2e"), "leaked the profile: {text}");
        }
        let control = RunControlError::UnknownRun.to_string();
        assert!(!control.contains(&run.to_string()));
        assert!(!control.contains(detail));
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    use carbon_lifecycle::LifecycleError;

    /// A host temp path can enter through an alias, such as `/var` on macOS.
    fn fixture() -> tempfile::TempDir {
        let parent = std::env::temp_dir().canonicalize().unwrap();
        tempfile::tempdir_in(parent).unwrap()
    }

    fn initialized_root() -> tempfile::TempDir {
        let root = fixture();
        drop(carbon_lifecycle::try_exclusive(root.path()).unwrap());
        root
    }

    #[test]
    fn shared_acquisition_initializes_a_library_created_before_the_lock() {
        let root = fixture();
        std::fs::create_dir(root.path().join("personal")).unwrap();
        let lock = root.path().join("personal").join("lifecycle.lock");
        assert!(!lock.exists());

        let guard = shared_lifecycle(root.path()).unwrap();
        assert!(lock.is_file());
        drop(guard);
        assert!(carbon_lifecycle::try_shared(root.path()).is_ok());
    }

    #[test]
    fn shared_acquisition_still_reports_a_writer_as_busy() {
        let root = fixture();
        let writer = carbon_lifecycle::try_exclusive(root.path()).unwrap();
        assert!(matches!(
            shared_lifecycle(root.path()),
            Err(SessionError::Busy)
        ));
        drop(writer);
    }

    #[test]
    fn session_admission_reports_an_in_progress_profile_bootstrap_as_busy() {
        let root = fixture();
        let dir = root.path().join("personal");
        std::fs::create_dir(&dir).unwrap();
        let writer = std::fs::File::create_new(dir.join("profiles.lock")).unwrap();
        writer.lock().unwrap();
        assert!(matches!(
            shared_lifecycle(root.path()),
            Err(SessionError::Busy)
        ));
        assert!(!dir.join("lifecycle.lock").exists());
        drop(writer);
        assert!(shared_lifecycle(root.path()).is_ok());
    }

    #[test]
    fn shared_acquisition_refuses_an_unavailable_root() {
        let base = fixture();
        let file = base.path().join("root-file");
        std::fs::write(&file, b"not a directory").unwrap();
        assert!(matches!(
            shared_lifecycle(&file),
            Err(SessionError::Data(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn shared_acquisition_never_follows_a_linked_root() {
        use std::os::unix::fs::symlink;

        let base = fixture();
        let physical = base.path().join("physical");
        std::fs::create_dir(&physical).unwrap();
        let alias = base.path().join("alias");
        symlink(&physical, &alias).unwrap();

        assert!(matches!(
            shared_lifecycle(&alias),
            Err(SessionError::Data(_))
        ));
        assert!(!physical.join("personal").exists());
    }

    #[test]
    fn a_recovery_required_run_keeps_the_lifecycle_guard() {
        let root = initialized_root();
        let profile = Uuid::new_v4();
        let guard = carbon_lifecycle::try_shared(root.path()).unwrap();

        let result = settle_run(
            root.path(),
            profile,
            guard,
            Err(SessionError::RecoveryRequired),
        );
        assert!(matches!(result, Err(SessionError::RecoveryRequired)));
        assert!(matches!(
            carbon_lifecycle::try_exclusive(root.path()),
            Err(LifecycleError::Busy)
        ));

        release_recovery_lease(root.path(), profile);
        assert!(carbon_lifecycle::try_exclusive(root.path()).is_ok());
    }

    #[test]
    fn a_drained_run_releases_the_lifecycle_guard() {
        let root = initialized_root();
        let profile = Uuid::new_v4();
        let guard = carbon_lifecycle::try_shared(root.path()).unwrap();
        let report = SessionReport {
            sample_count: 1,
            saved: true,
        };

        let result = settle_run(root.path(), profile, guard, Ok(report));
        assert!(matches!(result, Ok(report) if report.saved));
        assert!(carbon_lifecycle::try_exclusive(root.path()).is_ok());
    }

    #[test]
    fn another_run_error_releases_only_its_own_guard() {
        let root = initialized_root();
        let profile = Uuid::new_v4();
        let guard = carbon_lifecycle::try_shared(root.path()).unwrap();

        let result = settle_run(
            root.path(),
            profile,
            guard,
            Err(SessionError::RuntimeNotReady),
        );
        assert!(matches!(result, Err(SessionError::RuntimeNotReady)));
        assert!(carbon_lifecycle::try_exclusive(root.path()).is_ok());
    }

    #[test]
    fn a_retained_guard_blocks_lifecycle_mutations_until_released() {
        let root = initialized_root();
        let profile = Uuid::new_v4();
        let shared = carbon_lifecycle::try_shared(root.path()).unwrap();
        retain_recovery_lease(root.path(), profile, shared);

        assert!(matches!(
            carbon_lifecycle::try_exclusive(root.path()),
            Err(LifecycleError::Busy)
        ));

        release_recovery_lease(root.path(), profile);
        assert!(carbon_lifecycle::try_exclusive(root.path()).is_ok());
    }

    #[test]
    fn a_retained_guard_is_scoped_to_its_library_and_profile() {
        let first = initialized_root();
        let second = initialized_root();
        let profile = Uuid::new_v4();
        let shared = carbon_lifecycle::try_shared(first.path()).unwrap();
        retain_recovery_lease(first.path(), profile, shared);

        // Another library is not fenced by this recovery.
        assert!(carbon_lifecycle::try_exclusive(second.path()).is_ok());
        // Another profile's release does not drop this guard.
        release_recovery_lease(first.path(), Uuid::new_v4());
        assert!(matches!(
            carbon_lifecycle::try_exclusive(first.path()),
            Err(LifecycleError::Busy)
        ));

        release_recovery_lease(first.path(), profile);
        assert!(carbon_lifecycle::try_exclusive(first.path()).is_ok());
    }

    #[test]
    fn retaining_the_same_lease_twice_is_released_once() {
        let root = initialized_root();
        let profile = Uuid::new_v4();
        let first = carbon_lifecycle::try_shared(root.path()).unwrap();
        retain_recovery_lease(root.path(), profile, first);
        let second = carbon_lifecycle::try_shared(root.path()).unwrap();
        retain_recovery_lease(root.path(), profile, second);

        release_recovery_lease(root.path(), profile);
        assert!(carbon_lifecycle::try_exclusive(root.path()).is_ok());
    }
}
