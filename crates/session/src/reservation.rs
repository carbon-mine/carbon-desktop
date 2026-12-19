// SPDX-License-Identifier: MPL-2.0
#![cfg_attr(
    not(all(windows, target_arch = "x86_64")),
    allow(dead_code, unused_imports)
)]
use crate::SessionError;
use std::{
    fs::{self, File, TryLockError},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const PENDING: &str = "pending-run-v2";
const LEGACY_PENDING: &str = "pending-run-v1";
const HEADER: &str = "carbon-desktop-sample-run-v2";
const MAX_RECORD: usize = 96;

struct Pending {
    run: Uuid,
    session: u32,
}

pub(crate) struct RunReservation {
    directory: PathBuf,
    id: Uuid,
    _guard: File,
}

impl RunReservation {
    /// The lock file is opened and validated by the owning platform.
    pub(crate) fn acquire(directory: &Path, guard: File) -> Result<Self, SessionError> {
        guard.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => SessionError::Busy,
            TryLockError::Error(error) => SessionError::Data(error),
        })?;
        recover_previous(directory).map_err(|error| match error.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::InvalidData => {
                SessionError::RecoveryRequired
            }
            _ => SessionError::Data(error),
        })?;
        Ok(Self {
            directory: directory.to_owned(),
            id: Uuid::new_v4(),
            _guard: guard,
        })
    }

    pub(crate) fn id(&self) -> Uuid {
        self.id
    }

    pub(crate) fn record_admission(&self) -> io::Result<()> {
        let mut record = tempfile::NamedTempFile::new_in(&self.directory)?;
        record.write_all(&self.record_bytes()?)?;
        record.as_file().sync_all()?;
        record
            .persist_noclobber(self.directory.join(PENDING))
            .map_err(|error| error.error)?;
        Ok(())
    }

    /// The caller must have observed the current run's OS boundary empty.
    /// Dropping the reservation alone does not prove the boundary has drained.
    pub(crate) fn confirm_empty(
        &self,
        open_marker: impl FnOnce(&Path) -> io::Result<File>,
    ) -> Result<(), SessionError> {
        let path = self.directory.join(PENDING);
        let expected = self.record_bytes().map_err(SessionError::Data)?;
        let mut actual = Vec::new();
        open_marker(&path)
            .and_then(|file| {
                file.take(expected.len() as u64 + 1)
                    .read_to_end(&mut actual)
            })
            .map_err(SessionError::Data)?;
        if actual != expected {
            return Err(SessionError::RecoveryRequired);
        }
        fs::remove_file(path).map_err(SessionError::Data)
    }

    fn record_bytes(&self) -> io::Result<Vec<u8>> {
        let session = session_id()?;
        Ok(format!("{HEADER}\n{}\n{session}\n", self.id).into_bytes())
    }
}

/// A lost owner leaves its record behind. A record written by this version
/// names one OS job object and the Windows session that created it, so a
/// missing or empty job in that same session proves the process tree is gone.
/// Older records, other sessions and unrecognized content stay fenced.
fn recover_previous(directory: &Path) -> io::Result<()> {
    if exists(&directory.join(LEGACY_PENDING))? {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "A previous sample has an unresolved legacy run record",
        ));
    }
    let Some(pending) = read_record(directory)? else {
        return Ok(());
    };
    if pending.session
        != session_id().map_err(|error| {
            io::Error::new(
                io::ErrorKind::WouldBlock,
                format!("The current Windows session could not be verified: {error}"),
            )
        })?
    {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "The previous sample belongs to another Windows session",
        ));
    }
    let empty = boundary_empty(pending.run).map_err(|error| {
        io::Error::new(
            io::ErrorKind::WouldBlock,
            format!("The previous sample's job boundary could not be observed: {error}"),
        )
    })?;
    if !empty {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "The previous sample's process boundary is not confirmed empty",
        ));
    }
    fs::remove_file(directory.join(PENDING))
}

fn read_record(directory: &Path) -> io::Result<Option<Pending>> {
    let path = directory.join(PENDING);
    let file = match open_marker(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(MAX_RECORD as u64).read_to_end(&mut bytes)?;
    if bytes.len() == MAX_RECORD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "The sample run record has an unexpected length",
        ));
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "The sample run record is not text",
        )
    })?;
    let mut lines = text.lines();
    let header = lines.next();
    let run = lines.next().and_then(|value| Uuid::parse_str(value).ok());
    let session = lines.next().and_then(|value| value.parse::<u32>().ok());
    let trailing = lines.next();
    match (header, run, session, trailing) {
        (Some(header), Some(run), Some(session), None)
            if header == HEADER
                && run.get_version() == Some(uuid::Version::Random)
                && text == format!("{HEADER}\n{run}\n{session}\n") =>
        {
            Ok(Some(Pending { run, session }))
        }
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "The sample run record is not owned by this build",
        )),
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn open_marker(path: &Path) -> io::Result<File> {
    crate::windows::open_regular(path, false)
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn open_marker(path: &Path) -> io::Result<File> {
    File::open(path)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn boundary_empty(run: Uuid) -> io::Result<bool> {
    crate::windows::sample_boundary_empty(run)
}

/// Only the Windows fixture owns an OS job boundary. Other targets keep the
/// previous fail-closed behavior for tests and unsupported builds.
#[cfg(not(all(windows, target_arch = "x86_64")))]
fn boundary_empty(_run: Uuid) -> io::Result<bool> {
    Ok(false)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn session_id() -> io::Result<u32> {
    crate::windows::current_session_id()
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn session_id() -> io::Result<u32> {
    Ok(0)
}

/// Every present object fences admission, including an invalid or damaged record.
pub(crate) fn has_pending_run(directory: &Path) -> io::Result<bool> {
    Ok(exists(&directory.join(PENDING))? || exists(&directory.join(LEGACY_PENDING))?)
}

fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, process::Command};

    const DIRECTORY: &str = "CARBON_TEST_RESERVATION_DIRECTORY";
    const OTHER: &str = "CARBON_TEST_RESERVATION_OTHER";
    const OWNER_EXITED: i32 = 71;
    const LEASE_PROBE_OK: i32 = 72;

    // On Linux, a concurrent fork can retain another test's locked file
    // description until exec. Keep probe spawns and same-file drop/reacquire
    // checks apart. The child probes still contend for the real lease.
    #[cfg(target_os = "linux")]
    fn isolate_probe_spawns() -> std::sync::MutexGuard<'static, ()> {
        static GUARD: std::sync::Mutex<()> = std::sync::Mutex::new(());
        GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn reserve(directory: &Path) -> Result<RunReservation, SessionError> {
        let guard = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join("sample.lock"))
            .unwrap();
        RunReservation::acquire(directory, guard)
    }

    fn confirm(run: &RunReservation) -> Result<(), SessionError> {
        run.confirm_empty(|path| {
            #[cfg(all(windows, target_arch = "x86_64"))]
            return crate::windows::open_regular(path, false);
            #[cfg(not(all(windows, target_arch = "x86_64")))]
            File::open(path)
        })
    }

    #[test]
    fn lease_probe() {
        let Some(owned) = env::var_os(DIRECTORY) else {
            return;
        };
        let other = PathBuf::from(env::var_os(OTHER).unwrap());
        assert!(matches!(
            reserve(Path::new(&owned)),
            Err(SessionError::Busy)
        ));
        let independent = reserve(&other).unwrap();
        independent.record_admission().unwrap();
        assert!(has_pending_run(&other).unwrap());
        confirm(&independent).unwrap();
        std::process::exit(LEASE_PROBE_OK);
    }

    #[test]
    fn abandon_probe() {
        let Some(owned) = env::var_os(DIRECTORY) else {
            return;
        };
        let run = reserve(Path::new(&owned)).unwrap();
        run.record_admission().unwrap();
        // Simulate host loss without running destructors or creating a boundary.
        std::process::exit(OWNER_EXITED);
    }

    #[test]
    fn two_hosts_contend_only_for_the_same_instance() {
        #[cfg(target_os = "linux")]
        let _guard = isolate_probe_spawns();
        let owned = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let first = reserve(owned.path()).unwrap();
        first.record_admission().unwrap();
        let probe = |test| {
            Command::new(env::current_exe().unwrap())
                .args(["--exact", test])
                .env(DIRECTORY, owned.path())
                .env(OTHER, other.path())
                .status()
                .unwrap()
        };
        assert!(probe("reservation::tests::misspelled_probe").success());
        assert_eq!(
            probe("reservation::tests::lease_probe").code(),
            Some(LEASE_PROBE_OK)
        );
        assert!(has_pending_run(owned.path()).unwrap());
        assert!(!has_pending_run(other.path()).unwrap());
        confirm(&first).unwrap();
        let prior_id = first.id();
        drop(first);
        assert_ne!(reserve(owned.path()).unwrap().id(), prior_id);
    }

    #[test]
    fn lost_owner_without_a_live_boundary_is_recovered() {
        #[cfg(target_os = "linux")]
        let _guard = isolate_probe_spawns();
        let owned = tempfile::tempdir().unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .args(["--exact", "reservation::tests::abandon_probe"])
            .env(DIRECTORY, owned.path())
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(OWNER_EXITED));
        assert!(has_pending_run(owned.path()).unwrap());
        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            let recovered = reserve(owned.path()).unwrap();
            assert!(!has_pending_run(owned.path()).unwrap());
            recovered.record_admission().unwrap();
            confirm(&recovered).unwrap();
        }
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        assert!(matches!(
            reserve(owned.path()),
            Err(SessionError::RecoveryRequired)
        ));
    }

    /// Fails with the actual outcome so an intermittent run says whether the
    /// fence was granted, busy, or a different error, without relaxing it.
    #[track_caller]
    fn assert_fenced(outcome: Result<RunReservation, SessionError>) {
        let observed = match &outcome {
            Ok(_) => "Ok(a reservation was granted)".to_owned(),
            Err(error) => format!("Err({error:?})"),
        };
        assert!(
            matches!(outcome, Err(SessionError::RecoveryRequired)),
            "the pending run record must stay fenced, got {observed}"
        );
    }

    /// Each case uses its own profile directory. A lease is held on an open
    /// file description, which a `fork` duplicates, so re-acquiring the same
    /// lease in one test can briefly observe a spurious `Busy` while another
    /// test in this binary spawns a child process. Both records must still be
    /// refused and the damaged record must still be left in place.
    #[test]
    fn legacy_and_damaged_records_stay_fenced() {
        let legacy = tempfile::tempdir().unwrap();
        fs::write(
            legacy.path().join(LEGACY_PENDING),
            format!("carbon-desktop-sample-run-v1\n{}\n", Uuid::new_v4()),
        )
        .unwrap();
        assert_fenced(reserve(legacy.path()));

        let damaged = tempfile::tempdir().unwrap();
        fs::write(damaged.path().join(PENDING), b"not owned").unwrap();
        assert_fenced(reserve(damaged.path()));
        assert!(damaged.path().join(PENDING).exists());
    }

    #[test]
    fn record_from_another_session_stays_fenced() {
        let owned = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        let other_session = session_id().unwrap().wrapping_add(1);
        fs::write(
            owned.path().join(PENDING),
            format!("{HEADER}\n{run}\n{other_session}\n").as_bytes(),
        )
        .unwrap();
        assert!(matches!(
            reserve(owned.path()),
            Err(SessionError::RecoveryRequired)
        ));
        assert!(owned.path().join(PENDING).exists());
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn live_os_boundary_keeps_the_record_fenced() {
        let owned = tempfile::tempdir().unwrap();
        let run = Uuid::new_v4();
        let job = crate::windows::test_boundary(run, owned.path()).unwrap();
        fs::write(
            owned.path().join(PENDING),
            format!("{HEADER}\n{run}\n{}\n", session_id().unwrap()).as_bytes(),
        )
        .unwrap();
        assert!(matches!(
            reserve(owned.path()),
            Err(SessionError::RecoveryRequired)
        ));
        assert!(owned.path().join(PENDING).exists());
        drop(job);
        let recovered = reserve(owned.path()).unwrap();
        assert!(!has_pending_run(owned.path()).unwrap());
        recovered.record_admission().unwrap();
        confirm(&recovered).unwrap();
    }

    #[test]
    fn only_matching_run_can_clear_its_record() {
        let owned = tempfile::tempdir().unwrap();
        let first = reserve(owned.path()).unwrap();
        first.record_admission().unwrap();
        assert_eq!(
            first.record_admission().unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        let path = owned.path().join(PENDING);
        fs::write(&path, Uuid::new_v4().as_bytes()).unwrap();
        assert!(matches!(
            confirm(&first),
            Err(SessionError::RecoveryRequired)
        ));
        assert!(path.exists());
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn hard_linked_record_is_rejected_by_the_windows_handle_check() {
        let owned = tempfile::tempdir().unwrap();
        let first = reserve(owned.path()).unwrap();
        first.record_admission().unwrap();
        let path = owned.path().join(PENDING);
        let alias = owned.path().join("alias");
        fs::hard_link(&path, &alias).unwrap();
        assert!(matches!(confirm(&first), Err(SessionError::Data(_))));
        assert_eq!(fs::read(&alias).unwrap(), first.record_bytes().unwrap());
        assert_eq!(fs::read(&path).unwrap(), first.record_bytes().unwrap());
    }

    /// A cancelled launch never records admission, so nothing may fence the
    /// next attempt and a fresh lease must carry a different run identity.
    #[test]
    fn a_cancelled_reservation_leaves_no_fence() {
        #[cfg(target_os = "linux")]
        let _guard = isolate_probe_spawns();
        let owned = tempfile::tempdir().unwrap();
        let cancelled = reserve(owned.path()).unwrap();
        let cancelled_id = cancelled.id();
        drop(cancelled);
        assert!(!has_pending_run(owned.path()).unwrap());
        let next = reserve(owned.path()).unwrap();
        assert_ne!(next.id(), cancelled_id);
        next.record_admission().unwrap();
        confirm(&next).unwrap();
        assert!(!has_pending_run(owned.path()).unwrap());
    }

    /// Confirming an empty boundary for a reservation that never admitted a run
    /// is a refused state transition, not a silent success.
    #[test]
    fn a_reservation_that_never_admitted_cannot_publish() {
        let owned = tempfile::tempdir().unwrap();
        let run = reserve(owned.path()).unwrap();
        assert!(matches!(confirm(&run), Err(SessionError::Data(_))));
        assert!(!has_pending_run(owned.path()).unwrap());
        assert!(!owned.path().join(PENDING).exists());
    }

    /// The admission record is a bounded canonical document. It names the run
    /// and the creating session and nothing else.
    #[test]
    fn the_admission_record_is_bounded_and_canonical() {
        let owned = tempfile::tempdir().unwrap();
        let run = reserve(owned.path()).unwrap();
        let bytes = run.record_bytes().unwrap();
        assert!(bytes.len() < MAX_RECORD, "the record exceeds its bound");
        assert_eq!(
            std::str::from_utf8(&bytes).unwrap(),
            format!("{HEADER}\n{}\n{}\n", run.id(), session_id().unwrap())
        );
        run.record_admission().unwrap();
        assert_eq!(fs::read(owned.path().join(PENDING)).unwrap(), bytes);
        confirm(&run).unwrap();
    }

    /// Every non-canonical, foreign or unbounded record keeps its fence and is
    /// left exactly as found, so a stale or cancelled owner is never adopted.
    #[test]
    fn non_canonical_records_stay_fenced() {
        let run = Uuid::new_v4();
        let cases: [Vec<u8>; 9] = [
            Vec::new(),
            format!("{HEADER}\n{run}\n").into_bytes(),
            format!("{HEADER}\n{run}\n0").into_bytes(),
            format!("{HEADER}\n{run}\n0\nextra\n").into_bytes(),
            format!("{HEADER}\n{}\n0\n", Uuid::from_bytes([0x11; 16])).into_bytes(),
            format!("{HEADER}\n{}\n00\n", Uuid::new_v4()).into_bytes(),
            b"carbon-desktop-sample-run-v3\n".to_vec(),
            vec![0xff, 0xfe],
            vec![b'x'; MAX_RECORD],
        ];
        for (index, bytes) in cases.iter().enumerate() {
            let owned = tempfile::tempdir().unwrap();
            let path = owned.path().join(PENDING);
            fs::write(&path, bytes).unwrap();
            let outcome = reserve(owned.path());
            let observed = match &outcome {
                Ok(_) => "Ok(a reservation was granted)".to_owned(),
                Err(error) => format!("Err({error:?})"),
            };
            assert!(
                matches!(outcome, Err(SessionError::RecoveryRequired)),
                "case {index} must stay fenced, got {observed}"
            );
            assert_eq!(
                fs::read(&path).unwrap().as_slice(),
                bytes.as_slice(),
                "case {index} was modified while fenced"
            );
        }
    }
}

/// How the prepared run's network boundary was observed at preparation time.
///
/// S0 never claims an enforced denial: [`Self::OfflineEgressDenied`] is reserved
/// for a run whose independent egress guard has actually proven it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkBoundaryReport {
    OfflineEgressDenied,
    Unverified,
}

/// The roots a composer asks the runner to authorize for one launch.
///
/// These are requested roots, not the authorized set: admission intersects
/// them with the installation grant and the live private-save and network
/// observations. Paths are redacted from [`fmt::Debug`]; only the category
/// counts are printable.
#[derive(Clone, PartialEq, Eq)]
pub struct RequestedGrants {
    read: Vec<PathBuf>,
    write: Vec<PathBuf>,
}

impl RequestedGrants {
    pub fn new(
        read: impl IntoIterator<Item = PathBuf>,
        write: impl IntoIterator<Item = PathBuf>,
    ) -> Self {
        Self {
            read: read.into_iter().collect(),
            write: write.into_iter().collect(),
        }
    }

    /// No roots requested; used by the fixture backend until the native runner
    /// consumes the set.
    pub fn empty() -> Self {
        Self::new([], [])
    }

    pub fn read(&self) -> &[PathBuf] {
        &self.read
    }

    pub fn write(&self) -> &[PathBuf] {
        &self.write
    }

    pub fn is_empty(&self) -> bool {
        self.read.is_empty() && self.write.is_empty()
    }
}

impl std::fmt::Debug for RequestedGrants {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RequestedGrants")
            .field("read", &self.read.len())
            .field("write", &self.write.len())
            .finish()
    }
}

/// The admissable shape of a run. Deliberately carries no executable or
/// command: the activated installation decides those, not this request. The
/// requested roots let the runner intersect what the launch needs with what
/// admission authorized instead of re-deriving the set from the plan.
#[derive(Clone, PartialEq, Eq)]
pub struct LaunchRequest {
    pub java_major: u16,
    pub requested_grants: RequestedGrants,
    pub scratch: PathBuf,
}

impl LaunchRequest {
    pub fn new(java_major: u16, requested_grants: RequestedGrants, scratch: PathBuf) -> Self {
        Self {
            java_major,
            requested_grants,
            scratch,
        }
    }
}

impl std::fmt::Debug for LaunchRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LaunchRequest")
            .field("java_major", &self.java_major)
            .field("requested_grants", &self.requested_grants)
            .field(
                "scratch",
                &if self.scratch.as_os_str().is_empty() {
                    "absent"
                } else {
                    "present"
                },
            )
            .finish()
    }
}

/// The per-run directory under protected state that holds the child's temporary
/// files. It is derived from the held lease, never from the caller's path.
fn scratch_path(state_path: &Path, run: Uuid) -> PathBuf {
    state_path.join("scratch").join(run.to_string())
}

/// One run's concrete terminal result, named by the run the supervisor admitted.
#[derive(Debug)]
pub struct RunHandle {
    run: Uuid,
    report: crate::SessionReport,
}

impl RunHandle {
    pub fn run(&self) -> Uuid {
        self.run
    }

    pub fn report(&self) -> &crate::SessionReport {
        &self.report
    }
}

/// A prepared run: it has claimed the instance's protected-state lease and
/// assigned a run ID, but has not spawned anything.
///
/// Dropping or cancelling a prepared reservation retires only the claim; it can
/// never leave a process tree or a published sample behind. The single source of
/// truth for whether protected saves may be opened still lives in
/// [`crate::windows_state`]; this seam only lets callers prepare and inspect a
/// run before the existing admission path takes over.
pub struct Reservation {
    root: PathBuf,
    instance: Uuid,
    run: Uuid,
    network: NetworkBoundaryReport,
    #[cfg(all(windows, target_arch = "x86_64"))]
    lease: Option<crate::windows_state::StateLease>,
}

impl Reservation {
    /// Claim the instance's protected-state lease without spawning. On builds
    /// without the protected backend this refuses before touching the
    /// filesystem, so no partial state is ever created off Windows.
    pub fn prepare(root: &Path, instance: Uuid) -> Result<Self, SessionError> {
        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            let lease =
                crate::windows_state::StateLease::acquire(root, instance).map_err(|error| {
                    if error.kind() == io::ErrorKind::WouldBlock {
                        SessionError::Busy
                    } else {
                        SessionError::Isolation(error)
                    }
                })?;
            Ok(Self {
                root: root.to_path_buf(),
                instance,
                run: Uuid::new_v4(),
                network: NetworkBoundaryReport::Unverified,
                lease: Some(lease),
            })
        }
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        {
            let _ = (root, instance);
            Err(SessionError::Unsupported)
        }
    }

    pub fn instance(&self) -> Uuid {
        self.instance
    }

    /// The run ID reserved at preparation. The admission path names the concrete
    /// run reported by [`RunHandle::run`]; it never reuses this placeholder.
    pub fn run(&self) -> Uuid {
        self.run
    }

    /// The scratch directory this run may own inside protected state. It is
    /// derived from the held lease and the reserved run, so a caller cannot
    /// substitute a path outside the instance's protected state.
    pub fn scratch(&self) -> Result<PathBuf, SessionError> {
        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            let lease = self.lease.as_ref().ok_or_else(|| {
                SessionError::Isolation(io::Error::other(
                    "The prepared protected-state lease is no longer held.",
                ))
            })?;
            Ok(scratch_path(lease.state_path(), self.run))
        }
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        {
            Err(SessionError::Unsupported)
        }
    }

    /// What preparation observed about egress. Preparation alone never proves a
    /// denial, so S0 always reports [`NetworkBoundaryReport::Unverified`].
    pub fn network(&self) -> NetworkBoundaryReport {
        self.network
    }

    /// Whether the protected-state lease proves clean exclusive ownership of
    /// this exact instance. Only the platform verifier may answer `true`, and
    /// a prior run's unresolved journal keeps the answer false.
    pub fn private_saves_verified(&self) -> bool {
        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            self.lease.as_ref().is_some_and(|lease| {
                lease.verify_instance(self.instance).is_ok()
                    && matches!(lease.unfinished_run(), Ok(None))
            })
        }
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        {
            false
        }
    }

    /// Release the claim without spawning or publishing anything.
    pub fn cancel(self) {}

    /// Enter the existing admission path for this prepared instance.
    ///
    /// S1 will hand the prepared lease straight to the supervisor; in S0 the
    /// prepared claim is released first and the established path re-acquires it,
    /// so every existing recovery, lock and drain rule still applies unchanged.
    #[allow(unused_mut)]
    pub fn start(mut self, request: LaunchRequest) -> Result<RunHandle, SessionError> {
        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            // The scratch may only be the path derived from the held lease and
            // the reserved run. Refuse before releasing the claim or spawning.
            let expected = self
                .lease
                .as_ref()
                .map(|lease| scratch_path(lease.state_path(), self.run));
            if expected.as_deref() != Some(request.scratch.as_path()) {
                return Err(SessionError::Isolation(io::Error::other(
                    "The launch scratch does not belong to this reservation.",
                )));
            }
            // Release the preparation claim before the admission path locks the
            // same instance again; holding it would report Busy against us.
            let _ = self.lease.take();
            let mut admitted = None;
            let report = crate::run_with_admission_scratch(
                &self.root,
                self.instance,
                request.java_major,
                Some(&request.scratch),
                |run| admitted = Some(run),
            )?;
            Ok(RunHandle {
                run: admitted.ok_or(SessionError::RecoveryRequired)?,
                report,
            })
        }
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        {
            let _ = (&self.root, self.instance, request);
            Err(SessionError::Unsupported)
        }
    }
}

#[cfg(test)]
mod seam_tests {
    use super::*;

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn prepare_claims_state_without_spawning_or_creating_sample_saves() {
        let root = tempfile::tempdir().unwrap();
        let instance = Uuid::new_v4();
        std::fs::create_dir_all(root.path().join("instances-v1").join(instance.to_string()))
            .unwrap();
        let reservation = Reservation::prepare(root.path(), instance).unwrap();
        assert_eq!(reservation.instance(), instance);
        assert_eq!(reservation.network(), NetworkBoundaryReport::Unverified);
        assert!(reservation.private_saves_verified());
        assert!(root
            .path()
            .join("instances-v1")
            .join(instance.to_string())
            .join("protected-state-v1")
            .is_dir());
        assert!(!root.path().join("sample-sessions").exists());
        drop(reservation);
        assert!(!root.path().join("sample-sessions").exists());
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn pending_recovery_is_not_reported_as_verified() {
        let root = tempfile::tempdir().unwrap();
        let instance = Uuid::new_v4();
        std::fs::create_dir_all(root.path().join("instances-v1").join(instance.to_string()))
            .unwrap();
        {
            let mut lease =
                crate::windows_state::StateLease::acquire(root.path(), instance).unwrap();
            lease.prepare(Uuid::new_v4()).unwrap();
        }

        let reservation = Reservation::prepare(root.path(), instance).unwrap();

        assert!(!reservation.private_saves_verified());
        reservation.cancel();
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn cancel_releases_the_claim_without_spawning() {
        let root = tempfile::tempdir().unwrap();
        let instance = Uuid::new_v4();
        std::fs::create_dir_all(root.path().join("instances-v1").join(instance.to_string()))
            .unwrap();
        let reservation = Reservation::prepare(root.path(), instance).unwrap();
        let run = reservation.run();
        reservation.cancel();
        assert!(!root.path().join("sample-sessions").exists());
        // Cancelling retires the lease, so the same instance prepares again and
        // the next preparation gets its own run ID.
        let next = Reservation::prepare(root.path(), instance).unwrap();
        assert_ne!(next.run(), run);
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn a_second_preparation_reports_busy_without_side_effects() {
        let root = tempfile::tempdir().unwrap();
        let instance = Uuid::new_v4();
        std::fs::create_dir_all(root.path().join("instances-v1").join(instance.to_string()))
            .unwrap();
        let _held = Reservation::prepare(root.path(), instance).unwrap();
        assert!(matches!(
            Reservation::prepare(root.path(), instance),
            Err(SessionError::Busy)
        ));
        assert!(!root.path().join("sample-sessions").exists());
    }

    #[cfg(not(all(windows, target_arch = "x86_64")))]
    #[test]
    fn prepare_refuses_before_touching_the_filesystem_off_windows() {
        let root = tempfile::tempdir().unwrap();
        assert!(matches!(
            Reservation::prepare(root.path(), Uuid::new_v4()),
            Err(SessionError::Unsupported)
        ));
        assert!(std::fs::read_dir(root.path()).unwrap().next().is_none());
    }

    #[test]
    fn launch_request_debug_never_prints_the_scratch_path() {
        let request = LaunchRequest::new(
            21,
            RequestedGrants::empty(),
            PathBuf::from("C:\\Synthetic Scratch\\secret-7f3a"),
        );

        let debug = format!("{request:?}");

        assert!(debug.contains("scratch: \"present\""));
        assert!(!debug.contains("Synthetic"));
        assert!(!debug.contains("7f3a"));
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn scratch_is_derived_from_protected_state_and_unique_per_run() {
        let root = tempfile::tempdir().unwrap();
        let instance = Uuid::new_v4();
        std::fs::create_dir_all(root.path().join("instances-v1").join(instance.to_string()))
            .unwrap();
        let state = root
            .path()
            .join("instances-v1")
            .join(instance.to_string())
            .join("protected-state-v1");
        let reservation = Reservation::prepare(root.path(), instance).unwrap();

        let scratch = reservation.scratch().unwrap();

        assert_eq!(
            scratch,
            state.join("scratch").join(reservation.run().to_string())
        );
        assert!(
            !scratch.exists(),
            "preparing reserves the path without creating it"
        );
        reservation.cancel();
        let next = Reservation::prepare(root.path(), instance).unwrap();
        assert_ne!(
            next.scratch().unwrap(),
            scratch,
            "each reserved run gets its own scratch"
        );
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn start_refuses_a_scratch_outside_the_protected_state() {
        let root = tempfile::tempdir().unwrap();
        let instance = Uuid::new_v4();
        std::fs::create_dir_all(root.path().join("instances-v1").join(instance.to_string()))
            .unwrap();
        let reservation = Reservation::prepare(root.path(), instance).unwrap();
        let outside = root.path().join("scratch");
        let request = LaunchRequest::new(21, RequestedGrants::empty(), outside);

        let error = reservation.start(request).unwrap_err();

        assert!(matches!(error, SessionError::Isolation(_)));
        assert!(!root.path().join("sample-sessions").exists());
    }
}
