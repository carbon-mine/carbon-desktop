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
use carbon_session::{
    LaunchArg, LaunchEnvironment, LaunchGrants, LaunchRequest, LaunchSpec, LaunchSpecError,
    NetworkBoundaryReport, RequestedGrants, RunHandle, SessionError,
};
use carbon_vanilla::launch::{
    plan_launch, AccountReference, GameArgument, IdentitySlot, JvmArgument, LaunchMode, LaunchPlan,
    PlanError,
};
use carbon_vanilla::{InstanceBinding, PreparedInstanceView};
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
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
    /// The realized handoff failed its own validation.
    Spec(LaunchSpecError),
    /// Reservation preparation, cancellation or spawn failure.
    Session(SessionError),
}

impl fmt::Display for PlayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Denied(blocker) => fmt::Display::fmt(blocker, f),
            Self::Plan(error) => fmt::Display::fmt(error, f),
            Self::Runtime(error) => fmt::Display::fmt(error, f),
            Self::Spec(error) => fmt::Display::fmt(error, f),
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

    /// The per-run scratch directory inside the instance's protected state.
    fn scratch(&self) -> Result<PathBuf, SessionError>;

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

    fn scratch(&self) -> Result<PathBuf, SessionError> {
        self.0.scratch()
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
                Ok(PlannedLaunch::Native {
                    plan: Box::new(plan),
                    view,
                })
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
    Native {
        plan: Box<LaunchPlan<'a>>,
        // The plan does not expose the game directory, but the verified view
        // does. Keep the same borrow alive instead of re-deriving paths later.
        view: &'a PreparedInstanceView,
    },
    #[cfg(test)]
    Fixture(FixturePlan),
}

impl PlannedLaunch<'_> {
    fn instance(&self) -> Uuid {
        match self {
            Self::Native { plan, .. } => plan.instance(),
            #[cfg(test)]
            Self::Fixture(plan) => plan.instance,
        }
    }

    fn account(&self) -> AccountReference {
        match self {
            Self::Native { plan, .. } => plan.account(),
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
            Self::Native { plan, .. } => plan.recheck(profile, activation_digest, account),
            #[cfg(test)]
            Self::Fixture(plan) => plan.recheck(),
        }
    }

    /// Realize exactly once, after the recheck and inside the admission
    /// closure, then hand only the requested roots across the session seam.
    fn admit(&self, java_major: u16, scratch: &Path) -> Result<LaunchRequest, PlayError> {
        match self {
            Self::Native { plan, view } => {
                let command = realize(plan, view, java_major, scratch)?;
                let request = LaunchRequest::new(
                    java_major,
                    command.requested_grants(),
                    scratch.to_path_buf(),
                );
                // Consume the handoff into the validated S22-1 spec now, in the
                // same closure, so no second argument builder can run later.
                command.into_spec().map_err(PlayError::Spec)?;
                Ok(request)
            }
            #[cfg(test)]
            Self::Fixture(_) => Ok(LaunchRequest::new(
                java_major,
                RequestedGrants::empty(),
                scratch.to_path_buf(),
            )),
        }
    }
}

/// What a realized token names. It is a redaction label, never a resolver.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TokenClass {
    Plain,
    Path,
    Secret,
}

/// One realized argv element. The value is moved to the child as one argument.
struct LaunchToken {
    value: TokenValue,
    class: TokenClass,
}

enum TokenValue {
    Text(OsString),
    Path(PathBuf),
    Secret(LaunchSecret),
}

/// An identity slot, never a credential. There is no constructor that takes a
/// resolved value.
struct LaunchSecret {
    slot: IdentitySlot,
}

impl LaunchSecret {
    fn label(&self) -> &'static str {
        match self.slot {
            IdentitySlot::PlayerName => "PlayerName",
            IdentitySlot::PlayerUuid => "PlayerUuid",
            IdentitySlot::SessionAccess => "SessionAccess",
            IdentitySlot::ClientId => "ClientId",
            IdentitySlot::XboxUserId => "XboxUserId",
        }
    }
}

/// Digests and non-secret revisions bound to this realization.
struct LaunchBinding {
    instance: Uuid,
    activation: [u8; 32],
    mode: LaunchMode,
    runtime_major: u16,
    runtime_sha256: String,
}

impl fmt::Debug for LaunchBinding {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LaunchBinding")
            .field("instance", &self.instance)
            .field("activation", &format_args!("{:02x?}", self.activation))
            .field("mode", &self.mode)
            .field("runtime_major", &self.runtime_major)
            .field("runtime_sha256", &self.runtime_sha256)
            .finish()
    }
}

/// A launch realized exactly once inside the admission closure. It is
/// move-only: [`Self::into_spec`] consumes it into the S22-1 handoff.
struct LaunchCommand {
    executable: PathBuf,
    argv: Vec<LaunchToken>,
    working_directory: PathBuf,
    environment: LaunchEnvironment,
    requested_grants: RequestedGrants,
    binding: LaunchBinding,
}

impl LaunchCommand {
    fn requested_grants(&self) -> RequestedGrants {
        self.requested_grants.clone()
    }

    /// Consume the realized command into the validated session spec. Tokens
    /// are translated once, in order, and never joined into a command string.
    fn into_spec(self) -> Result<LaunchSpec, LaunchSpecError> {
        let mut argv = Vec::with_capacity(self.argv.len());
        for token in self.argv {
            argv.push(token.into_arg()?);
        }
        let grants = LaunchGrants::new(
            self.requested_grants.read().iter().cloned(),
            self.requested_grants.write().iter().cloned(),
        )?;
        LaunchSpec::new(
            self.executable,
            argv,
            self.working_directory,
            self.environment,
            grants,
        )
    }
}

impl LaunchToken {
    fn plain(value: impl Into<OsString>) -> Self {
        Self {
            value: TokenValue::Text(value.into()),
            class: TokenClass::Plain,
        }
    }

    fn path(value: PathBuf) -> Self {
        Self {
            value: TokenValue::Path(value),
            class: TokenClass::Path,
        }
    }

    fn secret(slot: IdentitySlot) -> Self {
        Self {
            value: TokenValue::Secret(LaunchSecret { slot }),
            class: TokenClass::Secret,
        }
    }

    fn into_arg(self) -> Result<LaunchArg, LaunchSpecError> {
        match self.value {
            TokenValue::Text(value) => LaunchArg::new(value),
            TokenValue::Path(value) => LaunchArg::path(value.into_os_string()),
            TokenValue::Secret(secret) => LaunchArg::secret(secret.label()),
        }
    }
}

impl fmt::Debug for LaunchToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LaunchToken")
            .field("class", &self.class)
            .finish()
    }
}

impl fmt::Debug for LaunchCommand {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let classes: Vec<TokenClass> = self.argv.iter().map(|token| token.class).collect();
        formatter
            .debug_struct("LaunchCommand")
            .field("executable", &"<redacted>")
            .field("argv", &classes)
            .field("working_directory", &"<redacted>")
            .field("environment", &self.environment)
            .field("requested_grants", &self.requested_grants)
            .field("binding", &self.binding)
            .finish()
    }
}

/// Build the token vector from the resolved plan, never from text. Paths are
/// taken from the verified view or the leased runtime; an unresolved native
/// extraction refuses the build rather than becoming a placeholder.
fn tokenize(
    jvm: &[JvmArgument],
    game: &[GameArgument],
    game_dir: &Path,
    assets_dir: &Path,
    runtime_root: &Path,
) -> Result<Vec<LaunchToken>, PlayError> {
    let mut argv = Vec::with_capacity(jvm.len() + game.len());
    for argument in jvm {
        match argument {
            JvmArgument::Value(value) => argv.push(LaunchToken::plain(value.clone())),
            JvmArgument::ReadOnlyNativeSearch { subdirectory } => {
                let native_root = subdirectory.map_or_else(
                    || runtime_root.to_path_buf(),
                    |subdirectory| runtime_root.join(subdirectory),
                );
                let mut value = OsString::from("-Djava.library.path=");
                value.push(native_root.into_os_string());
                argv.push(LaunchToken::path(PathBuf::from(value)));
            }
            JvmArgument::UnresolvedNativeExtraction { .. } => {
                return Err(PlayError::Plan(PlanError::UnsupportedArgument));
            }
        }
    }
    for argument in game {
        match argument {
            GameArgument::Value(value) => argv.push(LaunchToken::plain(value.clone())),
            GameArgument::GameDirectory => argv.push(LaunchToken::path(game_dir.to_path_buf())),
            GameArgument::AssetsDirectory => argv.push(LaunchToken::path(assets_dir.to_path_buf())),
            GameArgument::Identity(slot) => argv.push(LaunchToken::secret(*slot)),
        }
    }
    Ok(argv)
}

/// Lay the realized argv out in the order the JVM expects: every JVM option,
/// then exactly one main-class token, then the game arguments. A main class
/// placed first would turn the options into application arguments.
fn realize_argv(
    jvm: &[JvmArgument],
    main_class: &str,
    game: &[GameArgument],
    game_dir: &Path,
    assets_dir: &Path,
    runtime_root: &Path,
    scratch: &Path,
) -> Result<Vec<LaunchToken>, PlayError> {
    let mut argv = tokenize(jvm, &[], game_dir, assets_dir, runtime_root)?;
    // The run's temporary directory is a realized path, never caller text.
    let mut tmpdir = OsString::from("-Djava.io.tmpdir=");
    tmpdir.push(scratch);
    argv.push(LaunchToken::path(PathBuf::from(tmpdir)));
    argv.push(LaunchToken::plain(main_class));
    argv.extend(tokenize(&[], game, game_dir, assets_dir, runtime_root)?);
    Ok(argv)
}

fn runtime_root(executable: &Path) -> Result<PathBuf, PlayError> {
    executable
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or(PlayError::Plan(PlanError::MissingMaterial))
}

fn requested_grants(
    view: &PreparedInstanceView,
    runtime_root: &Path,
) -> Result<RequestedGrants, PlayError> {
    let paths = view.paths();
    let version = paths
        .version_metadata()
        .parent()
        .ok_or(PlayError::Plan(PlanError::MissingMaterial))?;
    Ok(RequestedGrants::new(
        [
            runtime_root.to_path_buf(),
            version.to_path_buf(),
            paths.libraries_dir().to_path_buf(),
            paths.assets_dir().to_path_buf(),
        ],
        [paths.game_dir().to_path_buf()],
    ))
}

/// Build the closed environment from host OS facts and the leased runtime. A
/// per-run profile and scratch directory are not created in this slice, so
/// those keys are omitted rather than pointed at the real profile.
fn launch_environment(runtime_root: &Path) -> Result<LaunchEnvironment, LaunchSpecError> {
    let mut variables: Vec<(&'static str, OsString)> = Vec::new();
    for key in [
        "SystemRoot",
        "windir",
        "SystemDrive",
        "ComSpec",
        "NUMBER_OF_PROCESSORS",
        "PROCESSOR_ARCHITECTURE",
    ] {
        if let Some(value) = std::env::var_os(key) {
            variables.push((key, value));
        }
    }
    variables.push(("JAVA_HOME", runtime_root.as_os_str().to_os_string()));
    let mut path = runtime_root.join("bin").into_os_string();
    if cfg!(windows) {
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            path.push(";");
            path.push(system_root);
            path.push("\\System32");
        }
    }
    variables.push(("PATH", path));
    LaunchEnvironment::new(variables)
}

/// Realize one launch from the verified plan and view. Called only inside the
/// account admission closure, after the plan's recheck has passed.
fn realize(
    plan: &LaunchPlan<'_>,
    view: &PreparedInstanceView,
    runtime_major: u16,
    scratch: &Path,
) -> Result<LaunchCommand, PlayError> {
    let executable = plan.executable().to_path_buf();
    let runtime_root = runtime_root(&executable)?;
    let argv = realize_argv(
        plan.jvm_arguments(),
        plan.main_class(),
        plan.game_arguments(),
        view.paths().game_dir(),
        view.paths().assets_dir(),
        &runtime_root,
        scratch,
    )?;
    let binding = plan.binding();
    Ok(LaunchCommand {
        executable,
        argv,
        working_directory: view.paths().game_dir().to_path_buf(),
        environment: launch_environment(&runtime_root).map_err(PlayError::Spec)?,
        requested_grants: requested_grants(view, &runtime_root)?,
        binding: LaunchBinding {
            instance: binding.instance,
            activation: binding.activation_digest,
            mode: plan.mode(),
            runtime_major,
            runtime_sha256: plan.runtime_archive_sha256().to_owned(),
        },
    })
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
        // Capture the scratch once, before admission. The reservation owns the
        // lease that derived it, so the admitted request cannot point elsewhere.
        let scratch = reservation.scratch().map_err(PlayError::Session)?;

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

        let admission = accounts.with_launch_authority(decision, Some(&installation), || {
            recheck_then_start(
                || plan.recheck(profile, binding.activation_digest, reference),
                || plan.admit(lease.runtime_major(), &scratch),
                reservation,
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

/// Recheck inside admission, then realize the handoff once and start. A failed
/// recheck drops the reservation without spawning or realizing anything.
fn recheck_then_start<R: SessionReservation>(
    recheck: impl FnOnce() -> Result<(), PlanError>,
    realize: impl FnOnce() -> Result<LaunchRequest, PlayError>,
    reservation: R,
) -> Result<R::Handle, PlayError> {
    recheck().map_err(PlayError::Plan)?;
    let request = realize()?;
    reservation.start(request).map_err(PlayError::Session)
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_account::play::{
        ActivationEvidence, FixtureAuthority, NetworkEvidence, SavesEvidence,
    };
    use carbon_profiles::VanillaVersion;
    use std::ffi::OsStr;
    use std::sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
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
        observed_scratch: Arc<Mutex<Option<PathBuf>>>,
    }

    struct FixtureReservation {
        starts: Arc<AtomicUsize>,
        instance: Uuid,
        private_saves_verified: bool,
        network: NetworkBoundaryReport,
        scratch: PathBuf,
        observed_scratch: Arc<Mutex<Option<PathBuf>>>,
    }

    fn fixture_scratch(instance: Uuid) -> PathBuf {
        Path::new(ROOT)
            .join("instances-v1")
            .join(instance.to_string())
            .join("protected-state-v1")
            .join("scratch")
            .join("fixture-run")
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

        fn scratch(&self) -> Result<PathBuf, SessionError> {
            Ok(self.scratch.clone())
        }

        fn start(self, request: LaunchRequest) -> Result<Self::Handle, SessionError> {
            *self.observed_scratch.lock().unwrap() = Some(request.scratch);
            self.starts.fetch_add(1, Ordering::SeqCst);
            Ok(MockRun {
                instance: self.instance,
            })
        }
    }

    impl SessionBackend for FixtureBackend {
        type Reservation = FixtureReservation;

        fn prepare(&self, _root: &Path, instance: Uuid) -> Result<Self::Reservation, SessionError> {
            let instance = self.reservation_instance.unwrap_or(instance);
            Ok(FixtureReservation {
                starts: Arc::clone(&self.starts),
                instance,
                private_saves_verified: self.private_saves_verified,
                network: self.network,
                scratch: fixture_scratch(instance),
                observed_scratch: Arc::clone(&self.observed_scratch),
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

    type ObservedScratch = Arc<Mutex<Option<PathBuf>>>;

    fn composer(
        network: NetworkBoundaryReport,
        private_saves_verified: bool,
        knobs: Knobs,
    ) -> (
        Composer<FixtureBackend, FixtureEnvironment>,
        Arc<AtomicUsize>,
    ) {
        let (composer, starts, _) = composer_observed(network, private_saves_verified, knobs);
        (composer, starts)
    }

    fn composer_observed(
        network: NetworkBoundaryReport,
        private_saves_verified: bool,
        knobs: Knobs,
    ) -> (
        Composer<FixtureBackend, FixtureEnvironment>,
        Arc<AtomicUsize>,
        ObservedScratch,
    ) {
        let starts = Arc::new(AtomicUsize::new(0));
        let observed_scratch = Arc::new(Mutex::new(None));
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
                    observed_scratch: Arc::clone(&observed_scratch),
                },
                environment,
            ),
            starts,
            observed_scratch,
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
    fn fixture_admission_carries_the_scratch_through_the_seam() {
        let account = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let profile = profile(instance);
        let (composer, starts, observed) = composer_observed(offline(), true, Knobs::none());
        let accounts = FixtureAuthority::new(account, Uuid::new_v4());

        let result = begin(&composer, &accounts, account, &profile);

        assert_eq!(result.unwrap(), MockRun { instance });
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        assert_eq!(
            *observed.lock().unwrap(),
            Some(fixture_scratch(instance)),
            "the admitted request carries the reservation's scratch"
        );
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

    #[test]
    fn an_argument_with_metacharacters_stays_one_token() {
        let runtime = Path::new("Synthetic Runtime");
        let tokens = tokenize(
            &[
                JvmArgument::Value(OsString::from("-Xmx1G")),
                JvmArgument::ReadOnlyNativeSearch {
                    subdirectory: Some("natives"),
                },
            ],
            &[
                GameArgument::Value(OsString::from("a & calc.exe")),
                GameArgument::GameDirectory,
                GameArgument::Identity(IdentitySlot::SessionAccess),
            ],
            Path::new("Synthetic Game"),
            Path::new("Synthetic Assets"),
            runtime,
        )
        .unwrap();
        assert_eq!(tokens.len(), 5, "each realized argument stays a token");
        assert_eq!(tokens[0].class, TokenClass::Plain);
        assert_eq!(tokens[1].class, TokenClass::Path);
        match &tokens[2].value {
            TokenValue::Text(value) => assert_eq!(value, OsStr::new("a & calc.exe")),
            _ => panic!("a game value must remain one text token"),
        }
        assert_eq!(tokens[3].class, TokenClass::Path);
        assert_eq!(tokens[4].class, TokenClass::Secret);
    }

    #[test]
    fn realize_embeds_the_run_scratch_as_a_typed_path_token() {
        let scratch = Path::new("Synthetic Scratch & Cavern");
        let tokens = realize_argv(
            &[JvmArgument::Value(OsString::from("-Xmx1G"))],
            "net.minecraft.client.main.Main",
            &[GameArgument::Value(OsString::from("--demo"))],
            Path::new("Synthetic Game"),
            Path::new("Synthetic Assets"),
            Path::new("Synthetic Runtime"),
            scratch,
        )
        .unwrap();

        assert_eq!(tokens[1].class, TokenClass::Path);
        match &tokens[1].value {
            TokenValue::Path(value) => assert_eq!(
                value,
                Path::new("-Djava.io.tmpdir=Synthetic Scratch & Cavern"),
                "the realized value carries the scratch as one path token"
            ),
            _ => panic!("the scratch must be a typed path token"),
        }
        assert_eq!(tokens[2].class, TokenClass::Plain);
    }

    #[test]
    fn the_main_class_follows_the_jvm_options() {
        let jvm = [
            JvmArgument::Value(OsString::from("-Xmx1G")),
            JvmArgument::Value(OsString::from("-cp")),
            JvmArgument::Value(OsString::from("Synthetic Classpath")),
        ];
        let game = [
            GameArgument::Value(OsString::from("--gameDir")),
            GameArgument::GameDirectory,
        ];
        let tokens = realize_argv(
            &jvm,
            "net.minecraft.client.main.Main",
            &game,
            Path::new("Synthetic Game"),
            Path::new("Synthetic Assets"),
            Path::new("Synthetic Runtime"),
            Path::new("Synthetic Scratch"),
        )
        .unwrap();

        let text: Vec<Option<&OsStr>> = tokens
            .iter()
            .map(|token| match &token.value {
                TokenValue::Text(value) => Some(value.as_os_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text[0], Some(OsStr::new("-Xmx1G")), "argv starts with -Xmx");
        assert_eq!(
            text[1],
            Some(OsStr::new("-cp")),
            "then the classpath option"
        );

        let main = OsStr::new("net.minecraft.client.main.Main");
        let positions: Vec<usize> = text
            .iter()
            .enumerate()
            .filter(|(_, value)| **value == Some(main))
            .map(|(index, _)| index)
            .collect();
        let tmpdir = 1;
        assert_eq!(
            positions,
            vec![jvm.len() + tmpdir],
            "the main class occurs once"
        );
        let main_position = positions[0];
        assert!(
            main_position > jvm.len() - 1,
            "the main class follows the last JVM option"
        );
        let first_game = jvm.len() + 2;
        assert_eq!(
            text[first_game],
            Some(OsStr::new("--gameDir")),
            "the game arguments follow the main class"
        );
        assert!(
            main_position < first_game,
            "the main class precedes the first game argument"
        );
    }

    #[test]
    fn an_unresolved_native_extraction_refuses_the_realization() {
        let refused = tokenize(
            &[JvmArgument::UnresolvedNativeExtraction {
                property: "java.library.path",
                subdirectory: None,
            }],
            &[],
            Path::new("Synthetic Game"),
            Path::new("Synthetic Assets"),
            Path::new("Synthetic Runtime"),
        )
        .unwrap_err();
        assert!(matches!(
            refused,
            PlayError::Plan(PlanError::UnsupportedArgument)
        ));
    }

    #[test]
    fn the_launch_environment_is_closed_to_the_runtime() {
        let runtime = std::env::current_dir().unwrap().join("Synthetic Runtime");
        let environment = launch_environment(&runtime).unwrap();
        let mut expected: Vec<&str> = [
            "SystemRoot",
            "windir",
            "SystemDrive",
            "ComSpec",
            "NUMBER_OF_PROCESSORS",
            "PROCESSOR_ARCHITECTURE",
        ]
        .into_iter()
        .filter(|key| std::env::var_os(key).is_some())
        .collect();
        expected.extend(["JAVA_HOME", "PATH"]);
        expected.sort_unstable();
        expected.dedup();
        assert_eq!(environment.keys().collect::<Vec<_>>(), expected);
        assert_eq!(environment.get("JAVA_HOME"), Some(runtime.as_os_str()));
        assert!(environment.get("JAVA_TOOL_OPTIONS").is_none());
        assert!(
            environment.get("TEMP").is_none(),
            "no per-run scratch exists, so the host TEMP is not inherited"
        );
        let path = environment.get("PATH").unwrap().to_string_lossy();
        assert!(path.starts_with(&*runtime.join("bin").to_string_lossy()));
    }

    #[test]
    fn redacted_output_never_shows_tokens_paths_or_secrets() {
        let secret = "synthetic-session-secret";
        let token = LaunchToken::plain(secret);
        assert!(!format!("{token:?}").contains(secret));

        let command = LaunchCommand {
            executable: PathBuf::from("Synthetic Secret Runtime/bin/java.exe"),
            argv: vec![
                LaunchToken::secret(IdentitySlot::SessionAccess),
                LaunchToken::path(PathBuf::from("Synthetic Secret Runtime/natives")),
                LaunchToken::plain(secret),
            ],
            working_directory: PathBuf::from("Synthetic Secret Runtime/game"),
            environment: LaunchEnvironment::new(std::iter::empty::<(&str, &str)>()).unwrap(),
            requested_grants: RequestedGrants::empty(),
            binding: LaunchBinding {
                instance: Uuid::from_u128(1),
                activation: [0xAB; 32],
                mode: LaunchMode::OfflineSinglePlayer,
                runtime_major: 21,
                runtime_sha256: "synthetic-sha".to_owned(),
            },
        };
        let debug = format!("{command:?}");
        assert!(debug.contains("Secret"), "the secret class is visible");
        assert!(debug.contains("Path"), "path classes are visible");
        assert!(debug.contains("Plain"), "plain classes are visible");
        assert!(!debug.contains("Synthetic Secret Runtime"));
        assert!(!debug.contains(secret));
        assert!(!debug.contains("SessionAccess"));
    }
}
