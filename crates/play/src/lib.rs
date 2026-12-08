// SPDX-License-Identifier: MPL-2.0
//! Launch composition for one admitted, verified instance.
//!
//! This crate is the only place that knows the account, vanilla, runtime and
//! session vocabularies at once. It maps a verified instance view onto the
//! account installation grant, asks the account service for a typed decision,
//! and starts one reserved session inside account admission. It never mints
//! account evidence and it never constructs an offline egress claim: the native
//! session reports [`NetworkBoundaryReport::Unverified`] until S2 witnesses the
//! platform guard, so the production composer refuses to grant a launch.
use carbon_account::desktop::Accounts;
use carbon_account::play::{Installation, LaunchAuthority, PlayBlocker, PlayMode};
use carbon_profiles::Profile;
use carbon_session::{LaunchRequest, NetworkBoundaryReport, RunHandle, SessionError};
use carbon_vanilla::launch::{plan_launch, AccountReference, LaunchMode, LaunchPlan, PlanError};
use carbon_vanilla::{InstanceBinding, PreparedInstanceView};
use std::fmt;
use std::path::Path;
use uuid::Uuid;

/// Failure to compose one launch. Each variant preserves its origin vocabulary.
#[derive(Debug)]
pub enum PlayError {
    /// Account policy or the final admission boundary refused the launch.
    Denied(PlayBlocker),
    /// Vanilla view, activation, argument or recheck failure.
    Plan(PlanError),
    /// The verified Java lease could not be acquired.
    Runtime(carbon_runtime::RuntimeError),
    /// Reservation preparation, cancellation or spawn failure.
    Session(SessionError),
}

impl fmt::Display for PlayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Denied(blocker) => fmt::Display::fmt(blocker, f),
            Self::Plan(error) => fmt::Display::fmt(error, f),
            Self::Runtime(error) => fmt::Display::fmt(error, f),
            Self::Session(error) => fmt::Display::fmt(error, f),
        }
    }
}

impl std::error::Error for PlayError {}

/// One prepared session reservation that has not started a process.
pub trait SessionReservation {
    /// What a started session hands back. The native backend returns a
    /// [`RunHandle`]; tests substitute a mock outcome.
    type Handle;

    /// The instance this reservation claimed. This is an instance UUID, never
    /// the account profile UUID.
    fn instance(&self) -> Uuid;

    /// True only when the platform proves exclusive ownership of this instance.
    fn private_saves_verified(&self) -> bool;

    /// The egress boundary observed at preparation time.
    fn network(&self) -> NetworkBoundaryReport;

    /// Consume the reservation and run one admitted session.
    fn start(self, request: LaunchRequest) -> Result<Self::Handle, SessionError>;
}

/// The session factory used by the composer.
pub trait SessionBackend {
    type Reservation: SessionReservation;

    /// Claim the instance's protected state without spawning.
    fn prepare(&self, root: &Path, instance: Uuid) -> Result<Self::Reservation, SessionError>;
}

/// The production session backend. Until S2 this only delegates to the
/// existing sample supervisor and reports an unverified egress boundary.
pub struct NativeSession;

pub struct NativeReservation(carbon_session::Reservation);

impl SessionBackend for NativeSession {
    type Reservation = NativeReservation;

    fn prepare(&self, root: &Path, instance: Uuid) -> Result<Self::Reservation, SessionError> {
        carbon_session::Reservation::prepare(root, instance).map(NativeReservation)
    }
}

impl SessionReservation for NativeReservation {
    type Handle = RunHandle;

    fn instance(&self) -> Uuid {
        self.0.instance()
    }

    fn private_saves_verified(&self) -> bool {
        self.0.private_saves_verified()
    }

    fn network(&self) -> NetworkBoundaryReport {
        self.0.network()
    }

    fn start(self, request: LaunchRequest) -> Result<RunHandle, SessionError> {
        self.0.start(request)
    }
}

/// Public entry point over the native session backend and the real host.
pub struct PlaySession {
    composer: Composer<NativeSession, NativeEnvironment>,
}

impl PlaySession {
    pub fn new() -> Self {
        Self {
            composer: Composer::new(NativeSession, NativeEnvironment),
        }
    }

    /// Lease the installed view and runtime, request a decision, and start one
    /// session inside admission. `account` is the Minecraft profile UUID;
    /// `profile.id` is the local instance UUID.
    pub fn begin(
        &self,
        root: &Path,
        runtime_root: &Path,
        accounts: &Accounts,
        account: Uuid,
        profile: &Profile,
        mode: PlayMode,
    ) -> Result<RunHandle, PlayError> {
        self.composer
            .begin(accounts, root, runtime_root, account, profile, mode)
    }
}

impl Default for PlaySession {
    fn default() -> Self {
        Self::new()
    }
}

/// The host inputs the composer needs: one verified installed view and runtime
/// lease, and one reviewed installation grant. The native implementation does
/// the real verification; tests substitute a fixture that keeps the composer's
/// ordering and fails closed the same way.
trait Environment {
    fn lease(
        &self,
        root: &Path,
        runtime_root: &Path,
        profile: &Profile,
    ) -> Result<LocalLease, PlayError>;

    /// Whether this host can build a reviewed installation grant at all.
    ///
    /// A host that cannot must refuse before the backend prepares a
    /// reservation, because preparation may create protected state.
    fn grant_available(&self) -> Result<(), PlayError>;

    /// Build the account installation grant from the leased identity, the
    /// reservation's private-saves proof and its observed boundary.
    fn installation(
        &self,
        lease: &LocalLease,
        private_saves_verified: bool,
        network: NetworkBoundaryReport,
    ) -> Result<Installation, PlayError>;
}

/// The host's verified view and runtime leases, or a test fixture standing in
/// for them.
enum LocalLease {
    Native {
        // Main's typed loader identity grew `PreparedInstanceView` past the
        // clippy large-enum threshold; box it so the lease stays small.
        view: Box<PreparedInstanceView>,
        runtime: carbon_runtime::RuntimeLease,
    },
    #[cfg(test)]
    Fixture(FixtureLease),
}

impl LocalLease {
    fn binding(&self) -> InstanceBinding {
        match self {
            Self::Native { view, .. } => view.binding(),
            #[cfg(test)]
            Self::Fixture(fixture) => fixture.binding,
        }
    }

    fn runtime_major(&self) -> u16 {
        match self {
            Self::Native { runtime, .. } => runtime.major(),
            #[cfg(test)]
            Self::Fixture(fixture) => fixture.runtime_major,
        }
    }

    fn plan(
        &self,
        profile: &Profile,
        mode: LaunchMode,
        account: AccountReference,
    ) -> Result<PlannedLaunch<'_>, PlayError> {
        match self {
            Self::Native { view, runtime } => {
                let plan =
                    plan_launch(profile, view, runtime, mode, account).map_err(PlayError::Plan)?;
                Ok(PlannedLaunch::Native(Box::new(plan)))
            }
            #[cfg(test)]
            Self::Fixture(fixture) => {
                let plan = FixturePlan {
                    instance: fixture.binding.instance,
                    account,
                    generation: std::sync::Arc::clone(&fixture.generation),
                    generation_at_plan: fixture
                        .generation
                        .load(std::sync::atomic::Ordering::SeqCst),
                };
                // Model a writer touching the view after the plan captured its
                // generation, the way A -> B -> A would.
                if let Some(write) = &fixture.after_plan {
                    write();
                }
                Ok(PlannedLaunch::Fixture(plan))
            }
        }
    }
}

/// One verified plan. It borrows the leases it was built from, like
/// [`LaunchPlan`], so the composer cannot recheck against released inputs.
enum PlannedLaunch<'a> {
    Native(Box<LaunchPlan<'a>>),
    #[cfg(test)]
    Fixture(FixturePlan),
}

impl PlannedLaunch<'_> {
    fn instance(&self) -> Uuid {
        match self {
            Self::Native(plan) => plan.instance(),
            #[cfg(test)]
            Self::Fixture(plan) => plan.instance,
        }
    }

    fn account(&self) -> AccountReference {
        match self {
            Self::Native(plan) => plan.account(),
            #[cfg(test)]
            Self::Fixture(plan) => plan.account,
        }
    }

    fn recheck(
        &self,
        profile: &Profile,
        activation_digest: [u8; 32],
        account: AccountReference,
    ) -> Result<(), PlanError> {
        match self {
            Self::Native(plan) => plan.recheck(profile, activation_digest, account),
            #[cfg(test)]
            Self::Fixture(plan) => plan.recheck(),
        }
    }
}

#[cfg(test)]
struct FixtureLease {
    binding: InstanceBinding,
    runtime_major: u16,
    generation: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// Runs once after a plan captured the generation, modelling a writer that
    /// changes the installed view between planning and admission.
    after_plan: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
}

#[cfg(test)]
struct FixturePlan {
    instance: Uuid,
    account: AccountReference,
    generation: std::sync::Arc<std::sync::atomic::AtomicU64>,
    generation_at_plan: u64,
}

#[cfg(test)]
impl FixturePlan {
    fn recheck(&self) -> Result<(), PlanError> {
        if self.generation.load(std::sync::atomic::Ordering::SeqCst) != self.generation_at_plan {
            return Err(PlanError::GenerationChanged);
        }
        Ok(())
    }
}

/// The real host: leases the verified installed view, the managed runtime and
/// the reviewed installation grant.
struct NativeEnvironment;

impl Environment for NativeEnvironment {
    fn lease(
        &self,
        root: &Path,
        runtime_root: &Path,
        profile: &Profile,
    ) -> Result<LocalLease, PlayError> {
        let view = carbon_vanilla::lease_installed_view(root, profile)
            .map_err(|_| PlayError::Denied(PlayBlocker::InstallationRequired))?;
        let major = carbon_vanilla::launch::java_major(profile, &view).map_err(PlayError::Plan)?;
        let runtime =
            carbon_runtime::lease_verified(runtime_root, major).map_err(PlayError::Runtime)?;
        Ok(LocalLease::Native {
            view: Box::new(view),
            runtime,
        })
    }

    fn grant_available(&self) -> Result<(), PlayError> {
        unreviewed_installation().map(|_| ())
    }

    fn installation(
        &self,
        _lease: &LocalLease,
        _private_saves_verified: bool,
        _network: NetworkBoundaryReport,
    ) -> Result<Installation, PlayError> {
        unreviewed_installation()
    }
}

/// No reviewed activation, private-saves or egress producer exists in this
/// slice, so the native host cannot build a positive installation grant. The
/// unreviewed boundary review fails closed instead of becoming offline evidence.
fn unreviewed_installation() -> Result<Installation, PlayError> {
    carbon_account::play::NetworkEvidence::review_inconclusive().map_err(PlayError::Denied)?;
    Err(PlayError::Denied(PlayBlocker::InstallationRequired))
}

struct Composer<B, E> {
    backend: B,
    environment: E,
}

impl<B: SessionBackend, E: Environment> Composer<B, E> {
    fn new(backend: B, environment: E) -> Self {
        Self {
            backend,
            environment,
        }
    }

    fn begin<A: LaunchAuthority>(
        &self,
        accounts: &A,
        root: &Path,
        runtime_root: &Path,
        account: Uuid,
        profile: &Profile,
        mode: PlayMode,
    ) -> Result<<B::Reservation as SessionReservation>::Handle, PlayError> {
        let lease = self.environment.lease(root, runtime_root, profile)?;
        // A host without a reviewed grant must refuse before preparation:
        // preparing claims protected state that it could never admit.
        self.environment.grant_available()?;
        let reservation = self
            .backend
            .prepare(root, profile.id)
            .map_err(PlayError::Session)?;

        let binding = lease.binding();
        check_instance(profile.id, binding.instance, reservation.instance())?;
        let installation = self.environment.installation(
            &lease,
            reservation.private_saves_verified(),
            reservation.network(),
        )?;
        // The grant is reviewed against one instance. Admitting a grant issued
        // for another instance would start content nobody reviewed, so bind it
        // to the profile being started and fail closed on any mismatch.
        if installation.instance() != profile.id {
            return Err(PlayError::Denied(PlayBlocker::EvidenceMismatch));
        }

        let decision = accounts
            .prepare_launch(mode, Some(&installation))
            .map_err(PlayError::Denied)?;
        check_account(account, decision.profile_id())?;
        let revision = decision.account_revision();
        let reference =
            AccountReference::new(decision.profile_id(), revision).map_err(PlayError::Plan)?;
        let plan = lease.plan(profile, map_mode(mode), reference)?;
        if plan.instance() != profile.id
            || plan.account().profile() != account
            || plan.account().revision() != revision
        {
            return Err(PlayError::Denied(PlayBlocker::LaunchStateChanged));
        }

        let request = LaunchRequest::new(lease.runtime_major());
        let admission = accounts.with_launch_authority(decision, Some(&installation), || {
            recheck_then_start(
                || plan.recheck(profile, binding.activation_digest, reference),
                reservation,
                request,
            )
        });
        match admission {
            Ok(result) => result,
            Err(blocker) => Err(PlayError::Denied(blocker)),
        }
    }
}

/// Account identity is checked only against account-owned values.
fn check_account(account: Uuid, decision_profile: Uuid) -> Result<(), PlayError> {
    if account == decision_profile {
        Ok(())
    } else {
        Err(PlayError::Denied(PlayBlocker::LaunchStateChanged))
    }
}

/// Instance identity is checked only against instance-owned values. It is
/// deliberately independent of the account identity check above.
fn check_instance(profile: Uuid, view: Uuid, installation: Uuid) -> Result<(), PlayError> {
    if profile == view && view == installation {
        Ok(())
    } else {
        Err(PlayError::Denied(PlayBlocker::EvidenceMismatch))
    }
}

fn map_mode(mode: PlayMode) -> LaunchMode {
    match mode {
        PlayMode::OfflineSinglePlayer => LaunchMode::OfflineSinglePlayer,
        PlayMode::OnlineMultiplayer => LaunchMode::OnlineMultiplayer,
    }
}

/// Recheck inside admission, then start. A failed recheck drops the reservation
/// without spawning anything.
fn recheck_then_start<R: SessionReservation>(
    recheck: impl FnOnce() -> Result<(), PlanError>,
    reservation: R,
    request: LaunchRequest,
) -> Result<R::Handle, PlayError> {
    recheck().map_err(PlayError::Plan)?;
    reservation.start(request).map_err(PlayError::Session)
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_account::play::{
        ActivationEvidence, FixtureAuthority, NetworkEvidence, SavesEvidence,
    };
    use carbon_profiles::VanillaVersion;
    use std::sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc,
    };

    const ROOT: &str = "Synthetic Review";
    const RUNTIME_ROOT: &str = "Synthetic Runtime";

    /// The mock outcome a fixture session reports after it starts.
    #[derive(Debug, PartialEq)]
    struct MockRun {
        instance: Uuid,
    }

    /// Fixture knobs that model state another writer could change.
    struct Knobs {
        reservation_instance: Option<Uuid>,
        view_instance: Option<Uuid>,
        installation_instance: Option<Uuid>,
        generation: Option<Arc<AtomicU64>>,
        after_plan: Option<Arc<dyn Fn() + Send + Sync>>,
    }

    impl Knobs {
        fn none() -> Self {
            Self {
                reservation_instance: None,
                view_instance: None,
                installation_instance: None,
                generation: None,
                after_plan: None,
            }
        }
    }

    struct FixtureBackend {
        starts: Arc<AtomicUsize>,
        reservation_instance: Option<Uuid>,
        private_saves_verified: bool,
        network: NetworkBoundaryReport,
    }

    struct FixtureReservation {
        starts: Arc<AtomicUsize>,
        instance: Uuid,
        private_saves_verified: bool,
        network: NetworkBoundaryReport,
    }

    impl SessionReservation for FixtureReservation {
        type Handle = MockRun;

        fn instance(&self) -> Uuid {
            self.instance
        }

        fn private_saves_verified(&self) -> bool {
            self.private_saves_verified
        }

        fn network(&self) -> NetworkBoundaryReport {
            self.network
        }

        fn start(self, _request: LaunchRequest) -> Result<Self::Handle, SessionError> {
            self.starts.fetch_add(1, Ordering::SeqCst);
            Ok(MockRun {
                instance: self.instance,
            })
        }
    }

    impl SessionBackend for FixtureBackend {
        type Reservation = FixtureReservation;

        fn prepare(&self, _root: &Path, instance: Uuid) -> Result<Self::Reservation, SessionError> {
            Ok(FixtureReservation {
                starts: Arc::clone(&self.starts),
                instance: self.reservation_instance.unwrap_or(instance),
                private_saves_verified: self.private_saves_verified,
                network: self.network,
            })
        }
    }

    struct FixtureEnvironment {
        /// Monotonic write generation per instance. It changes on every write,
        /// so A -> B -> A still differs from the generation a plan captured.
        generation: Arc<AtomicU64>,
        view_instance: Option<Uuid>,
        installation_instance: Option<Uuid>,
        after_plan: Option<Arc<dyn Fn() + Send + Sync>>,
    }

    impl Environment for FixtureEnvironment {
        fn lease(
            &self,
            _root: &Path,
            _runtime_root: &Path,
            profile: &Profile,
        ) -> Result<LocalLease, PlayError> {
            Ok(LocalLease::Fixture(FixtureLease {
                binding: InstanceBinding {
                    instance: self.view_instance.unwrap_or(profile.id),
                    activation_digest: [7; 32],
                },
                runtime_major: 21,
                generation: Arc::clone(&self.generation),
                after_plan: self.after_plan.clone(),
            }))
        }

        fn grant_available(&self) -> Result<(), PlayError> {
            Ok(())
        }

        fn installation(
            &self,
            lease: &LocalLease,
            private_saves_verified: bool,
            network: NetworkBoundaryReport,
        ) -> Result<Installation, PlayError> {
            if network == NetworkBoundaryReport::Unverified {
                return unreviewed_installation();
            }
            let binding = lease.binding();
            let instance = self.installation_instance.unwrap_or(binding.instance);
            let activation = ActivationEvidence::fixture(instance, binding.activation_digest);
            let saves = SavesEvidence::fixture(instance, true, private_saves_verified);
            let evidence = NetworkEvidence::fixture_offline([11; 32], [12; 32]);
            Installation::reviewed(&activation, saves, evidence).map_err(PlayError::Denied)
        }
    }

    struct UnavailableEnvironment {
        generation: Arc<AtomicU64>,
    }

    impl Environment for UnavailableEnvironment {
        fn lease(
            &self,
            _root: &Path,
            _runtime_root: &Path,
            profile: &Profile,
        ) -> Result<LocalLease, PlayError> {
            Ok(LocalLease::Fixture(FixtureLease {
                binding: InstanceBinding {
                    instance: profile.id,
                    activation_digest: [7; 32],
                },
                runtime_major: 21,
                generation: Arc::clone(&self.generation),
                after_plan: None,
            }))
        }

        fn grant_available(&self) -> Result<(), PlayError> {
            Err(PlayError::Denied(PlayBlocker::IsolationRequired))
        }

        fn installation(
            &self,
            _lease: &LocalLease,
            _private_saves_verified: bool,
            _network: NetworkBoundaryReport,
        ) -> Result<Installation, PlayError> {
            unreachable!("unavailable host must refuse before building a grant")
        }
    }

    fn profile(id: Uuid) -> Profile {
        Profile {
            icon_id: None,
            imported_pack: None,
            server_address: None,
            id,
            name: "Synthetic Review".to_owned(),
            version: VanillaVersion::Release1_20_4,
            memory_mib: 4096,
            window_width: 1280,
            window_height: 720,
        }
    }

    fn composer(
        network: NetworkBoundaryReport,
        private_saves_verified: bool,
        knobs: Knobs,
    ) -> (
        Composer<FixtureBackend, FixtureEnvironment>,
        Arc<AtomicUsize>,
    ) {
        let starts = Arc::new(AtomicUsize::new(0));
        let environment = FixtureEnvironment {
            generation: knobs
                .generation
                .unwrap_or_else(|| Arc::new(AtomicU64::new(0))),
            view_instance: knobs.view_instance,
            installation_instance: knobs.installation_instance,
            after_plan: knobs.after_plan,
        };
        (
            Composer::new(
                FixtureBackend {
                    starts: Arc::clone(&starts),
                    reservation_instance: knobs.reservation_instance,
                    private_saves_verified,
                    network,
                },
                environment,
            ),
            starts,
        )
    }

    fn offline() -> NetworkBoundaryReport {
        NetworkBoundaryReport::OfflineEgressDenied
    }

    fn begin(
        composer: &Composer<FixtureBackend, FixtureEnvironment>,
        accounts: &FixtureAuthority,
        account: Uuid,
        profile: &Profile,
    ) -> Result<MockRun, PlayError> {
        composer.begin(
            accounts,
            Path::new(ROOT),
            Path::new(RUNTIME_ROOT),
            account,
            profile,
            PlayMode::OfflineSinglePlayer,
        )
    }

    #[test]
    fn reviewed_composition_starts_exactly_once() {
        let account = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let profile = profile(instance);
        let (composer, starts) = composer(offline(), true, Knobs::none());
        let accounts = FixtureAuthority::new(account, Uuid::new_v4());

        let result = begin(&composer, &accounts, account, &profile);

        assert_eq!(result.unwrap(), MockRun { instance });
        assert_eq!(starts.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn unavailable_native_grant_refuses_before_preparing_protected_state() {
        let account = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let profile = profile(instance);
        let root = std::env::temp_dir().join(format!("carbon-play-{}", Uuid::new_v4()));
        let instance_root = root.join("instances-v1").join(instance.to_string());
        std::fs::create_dir_all(&instance_root).unwrap();
        let composer = Composer::new(
            NativeSession,
            UnavailableEnvironment {
                generation: Arc::new(AtomicU64::new(0)),
            },
        );
        let accounts = FixtureAuthority::new(account, Uuid::new_v4());

        let result = composer.begin(
            &accounts,
            &root,
            &root,
            account,
            &profile,
            PlayMode::OfflineSinglePlayer,
        );

        assert!(matches!(
            result,
            Err(PlayError::Denied(PlayBlocker::IsolationRequired))
        ));
        assert!(!instance_root.join("protected-state-v1").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn view_drift_between_decision_and_admission_never_starts() {
        let account = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let profile = profile(instance);
        let generation = Arc::new(AtomicU64::new(0));
        let writes = Arc::clone(&generation);
        let knobs = Knobs {
            // Two writes after planning so the content could look identical
            // again (A -> B -> A) while the generation still advanced. The
            // counter is the one the composer leases, so `recheck` sees it.
            generation: Some(Arc::clone(&generation)),
            after_plan: Some(Arc::new(move || {
                writes.fetch_add(1, Ordering::SeqCst);
                writes.fetch_add(1, Ordering::SeqCst);
            })),
            ..Knobs::none()
        };
        let (composer, starts) = composer(offline(), true, knobs);
        let accounts = FixtureAuthority::new(account, Uuid::new_v4());

        let result = begin(&composer, &accounts, account, &profile);

        assert!(matches!(
            result,
            Err(PlayError::Plan(PlanError::GenerationChanged))
        ));
        assert_eq!(starts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn expired_decision_never_starts() {
        let account = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let profile = profile(instance);
        let (composer, starts) = composer(offline(), true, Knobs::none());
        let accounts = FixtureAuthority::new(account, Uuid::new_v4());
        accounts.after_prepare(|fixture| fixture.advance(120));

        let result = begin(&composer, &accounts, account, &profile);

        assert!(matches!(
            result,
            Err(PlayError::Denied(PlayBlocker::EvidenceExpired))
        ));
        assert_eq!(starts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn signed_out_account_never_starts() {
        let account = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let profile = profile(instance);
        let (composer, starts) = composer(offline(), true, Knobs::none());
        let accounts = FixtureAuthority::new(account, Uuid::new_v4());
        accounts.after_prepare(|fixture| fixture.sign_out());

        let result = begin(&composer, &accounts, account, &profile);

        assert!(matches!(
            result,
            Err(PlayError::Denied(PlayBlocker::LaunchStateChanged))
        ));
        assert_eq!(starts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn refreshed_revision_never_starts() {
        let account = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let profile = profile(instance);
        let (composer, starts) = composer(offline(), true, Knobs::none());
        let accounts = FixtureAuthority::new(account, Uuid::new_v4());
        accounts.after_prepare(|fixture| fixture.refresh());

        let result = begin(&composer, &accounts, account, &profile);

        assert!(matches!(
            result,
            Err(PlayError::Denied(PlayBlocker::LaunchStateChanged))
        ));
        assert_eq!(starts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn pending_removal_never_starts() {
        let account = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let profile = profile(instance);
        let (composer, starts) = composer(offline(), true, Knobs::none());
        let accounts = FixtureAuthority::new(account, Uuid::new_v4());
        accounts.after_prepare(|fixture| fixture.remove());

        let result = begin(&composer, &accounts, account, &profile);

        assert!(matches!(
            result,
            Err(PlayError::Denied(PlayBlocker::LaunchStateChanged))
        ));
        assert_eq!(starts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn account_change_between_decision_and_admission_never_starts() {
        let account = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let profile = profile(instance);
        let (composer, starts) = composer(offline(), true, Knobs::none());
        let accounts = FixtureAuthority::new(account, Uuid::new_v4());
        accounts.after_prepare(|fixture| fixture.begin_change());

        let result = begin(&composer, &accounts, account, &profile);

        assert!(matches!(
            result,
            Err(PlayError::Denied(PlayBlocker::LaunchStateChanged))
        ));
        assert_eq!(starts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn account_identity_swap_is_rejected_before_admission() {
        let account = Uuid::new_v4();
        let other = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let profile = profile(instance);
        let (composer, starts) = composer(offline(), true, Knobs::none());
        let accounts = FixtureAuthority::new(other, Uuid::new_v4());

        let result = begin(&composer, &accounts, account, &profile);

        assert!(matches!(
            result,
            Err(PlayError::Denied(PlayBlocker::LaunchStateChanged))
        ));
        assert_eq!(starts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn reservation_claiming_another_instance_never_starts() {
        let account = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let profile = profile(instance);
        let knobs = Knobs {
            reservation_instance: Some(Uuid::new_v4()),
            ..Knobs::none()
        };
        let (composer, starts) = composer(offline(), true, knobs);
        let accounts = FixtureAuthority::new(account, Uuid::new_v4());

        let result = begin(&composer, &accounts, account, &profile);

        assert!(matches!(
            result,
            Err(PlayError::Denied(PlayBlocker::EvidenceMismatch))
        ));
        assert_eq!(starts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn mismatched_view_binding_never_starts() {
        let account = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let profile = profile(instance);
        let knobs = Knobs {
            view_instance: Some(Uuid::new_v4()),
            ..Knobs::none()
        };
        let (composer, starts) = composer(offline(), true, knobs);
        let accounts = FixtureAuthority::new(account, Uuid::new_v4());

        let result = begin(&composer, &accounts, account, &profile);

        assert!(matches!(
            result,
            Err(PlayError::Denied(PlayBlocker::EvidenceMismatch))
        ));
        assert_eq!(starts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn copied_installation_evidence_never_starts() {
        let account = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let profile = profile(instance);
        let knobs = Knobs {
            installation_instance: Some(Uuid::new_v4()),
            ..Knobs::none()
        };
        let (composer, starts) = composer(offline(), true, knobs);
        let accounts = FixtureAuthority::new(account, Uuid::new_v4());

        let result = begin(&composer, &accounts, account, &profile);

        assert!(matches!(
            result,
            Err(PlayError::Denied(PlayBlocker::EvidenceMismatch))
        ));
        assert_eq!(starts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn unreviewed_boundary_never_becomes_an_offline_claim() {
        let account = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let profile = profile(instance);
        let (composer, starts) = composer(NetworkBoundaryReport::Unverified, true, Knobs::none());
        let accounts = FixtureAuthority::new(account, Uuid::new_v4());

        let result = begin(&composer, &accounts, account, &profile);

        assert!(matches!(
            result,
            Err(PlayError::Denied(PlayBlocker::IsolationRequired))
        ));
        assert_eq!(starts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn unverified_private_saves_never_start() {
        let account = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let profile = profile(instance);
        let (composer, starts) = composer(offline(), false, Knobs::none());
        let accounts = FixtureAuthority::new(account, Uuid::new_v4());

        let result = begin(&composer, &accounts, account, &profile);

        assert!(matches!(
            result,
            Err(PlayError::Denied(PlayBlocker::PrivateSavesRequired))
        ));
        assert_eq!(starts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn account_identity_is_checked_within_its_own_family() {
        let account = Uuid::from_u128(1);
        let other = Uuid::from_u128(2);
        assert!(
            check_account(account, account).is_ok(),
            "an account may equal an instance"
        );
        assert!(matches!(
            check_account(account, other),
            Err(PlayError::Denied(PlayBlocker::LaunchStateChanged))
        ));
    }

    #[test]
    fn instance_identity_is_checked_independently() {
        let instance = Uuid::from_u128(7);
        let other = Uuid::from_u128(8);
        assert!(check_instance(instance, instance, instance).is_ok());
        assert!(matches!(
            check_instance(instance, other, instance),
            Err(PlayError::Denied(PlayBlocker::EvidenceMismatch))
        ));
        assert!(matches!(
            check_instance(instance, instance, other),
            Err(PlayError::Denied(PlayBlocker::EvidenceMismatch))
        ));
    }

    #[test]
    fn play_modes_map_one_to_one() {
        assert!(matches!(
            map_mode(PlayMode::OfflineSinglePlayer),
            LaunchMode::OfflineSinglePlayer
        ));
        assert!(matches!(
            map_mode(PlayMode::OnlineMultiplayer),
            LaunchMode::OnlineMultiplayer
        ));
    }
}
