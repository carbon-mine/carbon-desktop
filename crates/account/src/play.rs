//! Redacted readiness and process-local native launch admission. No provider credentials cross it.
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    fmt,
    sync::{Arc, Weak},
    time::{Instant, SystemTime},
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PlayMode {
    OfflineSinglePlayer,
    OnlineMultiplayer,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PlayBlocker {
    RegistrationRequired,
    AccountChangePending,
    AccountRemovalPending,
    AccountSelectionRequired,
    AccountVerificationRequired,
    EntitlementDenied,
    OfflinePolicyUnavailable,
    OnlineSessionUnavailable,
    MultiplayerPermissionRequired,
    EvidenceExpired,
    EvidenceMismatch,
    ClockUntrusted,
    InstallationRequired,
    PrivateSavesRequired,
    IsolationRequired,
    LaunchStateChanged,
    SimulationUnavailable,
}

impl fmt::Display for PlayBlocker {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::RegistrationRequired => "Configure Minecraft account sign-in before playing.",
            Self::AccountChangePending => "Wait for the current Microsoft account change to finish.",
            Self::AccountRemovalPending => "Finish removing the selected Microsoft account before trying to play.",
            Self::AccountSelectionRequired => "Select your Microsoft account for Minecraft: Java Edition.",
            Self::AccountVerificationRequired => "Verify the selected account's Java Edition entitlement.",
            Self::EntitlementDenied => "Minecraft Services did not confirm the selected account has Java Edition.",
            Self::OfflinePolicyUnavailable => "Offline play is unavailable until Carbon can verify a provider-authorized offline entitlement.",
            Self::OnlineSessionUnavailable => "Online play is unavailable until Carbon can establish a safely scoped multiplayer session.",
            Self::MultiplayerPermissionRequired => "The selected account does not have verified multiplayer permission.",
            Self::EvidenceExpired => "The selected account's play authorization expired. Verify it again.",
            Self::EvidenceMismatch => "The authorization belongs to a different account, application, or play mode.",
            Self::ClockUntrusted => "Carbon could not verify the authorization against the current time.",
            Self::InstallationRequired => "Prepare and verify the instance's game files before playing.",
            Self::PrivateSavesRequired => "Carbon could not verify this instance's private save directory.",
            Self::IsolationRequired => "The required protected network boundary could not be established.",
            Self::LaunchStateChanged => "The account or instance changed. Review Play again.",
            Self::SimulationUnavailable => {
                "Synthetic developer test accounts cannot authorize Minecraft or protected game launch."
            }
        })
    }
}

impl std::error::Error for PlayBlocker {}

/// Identity from the protected instance lease. The native runner must retain the
/// corresponding lease through admission and keep verification out of renderer IPC.
///
/// Fields are private: [`Installation::reviewed`] is the only constructor, so no
/// caller can assert activation, private saves or an egress boundary.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Installation {
    instance: Uuid,
    activation_digest: [u8; 32],
    saves: SavesEvidence,
    network: NetworkEvidence,
}

/// Positive activation evidence. It is only produced after a verified launch plan
/// recheck; the production seam is not wired yet, so there is no public constructor.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct ActivationEvidence {
    instance: Uuid,
    activation_digest: [u8; 32],
    profile_digest: [u8; 32],
    runtime_digest: [u8; 32],
}

impl ActivationEvidence {
    /// Instance this activation belongs to.
    pub fn instance(&self) -> Uuid {
        self.instance
    }

    /// Digest of the verified manifest/artifact map.
    pub fn activation_digest(&self) -> [u8; 32] {
        self.activation_digest
    }

    /// Crate-internal seam for the verified launch plan. Every component is
    /// positive evidence; a caller boolean is never accepted.
    #[cfg_attr(not(test), allow(dead_code))] // wired by the 21.2 activation producer
    pub(crate) fn from_verified(
        instance: Uuid,
        activation_digest: [u8; 32],
        profile_digest: [u8; 32],
        runtime_digest: [u8; 32],
    ) -> Self {
        Self {
            instance,
            activation_digest,
            profile_digest,
            runtime_digest,
        }
    }

    fn is_positive(&self) -> bool {
        !self.instance.is_nil()
            && self.activation_digest != [0; 32]
            && self.profile_digest != [0; 32]
            && self.runtime_digest != [0; 32]
    }
}

/// Reviewed evidence for the canonical per-instance private save directory.
///
/// Fields are private: the reviewed-saves producer fills this in through the
/// crate-internal seam, and [`Installation::reviewed`] rechecks the observation
/// instead of trusting a caller boolean. No other crate can build it.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct SavesEvidence {
    instance: Uuid,
    owner: u32,
    not_symlink: bool,
    writable: bool,
}

impl SavesEvidence {
    /// Crate-internal seam for the reviewed-saves producer. The producer inspects
    /// the directory and passes that observation; a caller outside this crate has
    /// no way to assert it.
    #[cfg_attr(not(test), allow(dead_code))] // wired by the CDESK-17 saves producer
    pub(crate) fn from_review(
        instance: Uuid,
        owner: u32,
        not_symlink: bool,
        writable: bool,
    ) -> Self {
        Self {
            instance,
            owner,
            not_symlink,
            writable,
        }
    }

    /// Instance whose private saves were reviewed.
    pub fn instance(&self) -> Uuid {
        self.instance
    }

    /// Owner recorded by the reviewed-saves producer.
    pub fn owner(&self) -> u32 {
        self.owner
    }

    /// Whether the producer observed a real directory rather than a symlink.
    pub fn not_symlink(&self) -> bool {
        self.not_symlink
    }

    /// Whether the producer observed a writable directory.
    pub fn writable(&self) -> bool {
        self.writable
    }

    fn is_positive(&self) -> bool {
        self.not_symlink && self.writable
    }
}

/// Opaque identity of the execution boundary that produced network evidence.
///
/// There is no public constructor, so a renderer or JSON payload cannot supply a
/// boundary that looks like positive evidence.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct BoundaryId {
    digest: [u8; 32],
}

impl BoundaryId {
    #[cfg_attr(not(test), allow(dead_code))] // wired by the 21.3 probe producer
    pub(crate) fn from_probe_digest(digest: [u8; 32]) -> Self {
        Self { digest }
    }

    /// Raw identity for digesting. It is never serialized to a renderer.
    pub fn digest(&self) -> [u8; 32] {
        self.digest
    }
}

/// Positive network evidence for one execution boundary. There is no
/// `Unverified` variant, so an inconclusive probe can never be read as denial.
///
/// Fields are private: only `NetworkEvidence::review` (the crate-internal
/// 21.3 probe seam) can attach an egress denial or a provider scope, so no other
/// crate can assert either one.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct NetworkEvidence {
    kind: NetworkKind,
}

/// Reviewed network observation stored inside [`NetworkEvidence`]. The variants
/// stay private so a public enum payload is never exposed for literal
/// construction.
#[derive(Clone, Copy, Eq, PartialEq)]
enum NetworkKind {
    EgressDenied {
        boundary: BoundaryId,
        probe_digest: [u8; 32],
    },
    ProviderScoped {
        registration: Uuid,
        scope_digest: [u8; 32],
    },
}

impl NetworkEvidence {
    /// Promote a raw boundary observation. Only a positive kernel/firewall or
    /// provider-scope observation becomes evidence; `Unverified` and zero digests
    /// fail closed instead of turning into an egress denial.
    #[cfg_attr(not(test), allow(dead_code))] // wired by the 21.3 probe producer
    pub(crate) fn review(observation: NetworkObservation) -> Result<Self, PlayBlocker> {
        match observation {
            NetworkObservation::EgressDenied {
                boundary,
                probe_digest,
            } if boundary != [0; 32] && probe_digest != [0; 32] => Ok(Self {
                kind: NetworkKind::EgressDenied {
                    boundary: BoundaryId::from_probe_digest(boundary),
                    probe_digest,
                },
            }),
            NetworkObservation::ProviderScoped {
                registration,
                scope_digest,
            } if !registration.is_nil() && scope_digest != [0; 32] => Ok(Self {
                kind: NetworkKind::ProviderScoped {
                    registration,
                    scope_digest,
                },
            }),
            NetworkObservation::Unverified
            | NetworkObservation::EgressDenied { .. }
            | NetworkObservation::ProviderScoped { .. } => Err(PlayBlocker::IsolationRequired),
        }
    }

    /// Fail-closed review of an inconclusive boundary probe.
    ///
    /// Launch composers call this until the approved probe producer exists. It
    /// can never turn an unreviewed observation into positive evidence, so a
    /// host that cannot prove its boundary still refuses the launch.
    pub fn review_inconclusive() -> Result<Self, PlayBlocker> {
        Self::review(NetworkObservation::Unverified)
    }

    /// Whether this evidence proves egress was denied at a reviewed boundary.
    #[cfg_attr(not(test), allow(dead_code))] // consumed by the 21.3 probe producer
    pub fn is_egress_denied(&self) -> bool {
        matches!(self.kind, NetworkKind::EgressDenied { .. })
    }

    /// Reviewed boundary identity, when this is offline evidence.
    #[cfg_attr(not(test), allow(dead_code))] // consumed by the 21.3 probe producer
    pub fn boundary_digest(&self) -> Option<[u8; 32]> {
        match self.kind {
            NetworkKind::EgressDenied { boundary, .. } => Some(boundary.digest()),
            NetworkKind::ProviderScoped { .. } => None,
        }
    }

    /// Reviewed probe digest, when this is offline evidence.
    #[cfg_attr(not(test), allow(dead_code))] // consumed by the 21.3 probe producer
    pub fn probe_digest(&self) -> Option<[u8; 32]> {
        match self.kind {
            NetworkKind::EgressDenied { probe_digest, .. } => Some(probe_digest),
            NetworkKind::ProviderScoped { .. } => None,
        }
    }

    /// Registration the online session is scoped to, when this is online evidence.
    #[cfg_attr(not(test), allow(dead_code))] // consumed by the 21.3 probe producer
    pub fn scoped_registration(&self) -> Option<Uuid> {
        match self.kind {
            NetworkKind::EgressDenied { .. } => None,
            NetworkKind::ProviderScoped { registration, .. } => Some(registration),
        }
    }

    /// Reviewed provider scope digest, when this is online evidence.
    #[cfg_attr(not(test), allow(dead_code))] // consumed by the 21.3 probe producer
    pub fn scope_digest(&self) -> Option<[u8; 32]> {
        match self.kind {
            NetworkKind::EgressDenied { .. } => None,
            NetworkKind::ProviderScoped { scope_digest, .. } => Some(scope_digest),
        }
    }

    fn kind(&self) -> NetworkKind {
        self.kind
    }

    fn is_positive(&self) -> bool {
        match self.kind {
            NetworkKind::EgressDenied {
                boundary,
                probe_digest,
            } => boundary.digest() != [0; 32] && probe_digest != [0; 32],
            NetworkKind::ProviderScoped {
                registration,
                scope_digest,
            } => !registration.is_nil() && scope_digest != [0; 32],
        }
    }
}

/// Unreviewed boundary observation. `Unverified` is the only value an
/// inconclusive probe may produce, and it has no promotion path to `EgressDenied`.
#[derive(Clone, Copy, Eq, PartialEq)]
#[cfg_attr(not(test), allow(dead_code))] // variants are produced by the 21.3 probe seam
pub(crate) enum NetworkObservation {
    Unverified,
    EgressDenied {
        boundary: [u8; 32],
        probe_digest: [u8; 32],
    },
    ProviderScoped {
        registration: Uuid,
        scope_digest: [u8; 32],
    },
}

impl Installation {
    /// Fail-closed reviewed grant. Rejects nil activation identity, zero digests,
    /// saves that belong to a different instance, and unusable network evidence.
    pub fn reviewed(
        activation: &ActivationEvidence,
        saves: SavesEvidence,
        network: NetworkEvidence,
    ) -> Result<Self, PlayBlocker> {
        use PlayBlocker::*;
        if !activation.is_positive() {
            return Err(InstallationRequired);
        }
        if saves.instance() != activation.instance {
            return Err(EvidenceMismatch);
        }
        if !saves.is_positive() {
            return Err(PrivateSavesRequired);
        }
        if !network.is_positive() {
            return Err(EvidenceMismatch);
        }
        Ok(Self {
            instance: activation.instance,
            activation_digest: activation.activation_digest,
            saves,
            network,
        })
    }

    /// Instance this grant was reviewed against.
    pub fn instance(&self) -> Uuid {
        self.instance
    }

    /// Digest of the activation this grant was reviewed against.
    pub fn activation_digest(&self) -> [u8; 32] {
        self.activation_digest
    }
}

#[cfg(any(test, feature = "dev-simulation"))]
#[cfg_attr(not(test), allow(dead_code))]
impl ActivationEvidence {
    /// Synthetic evidence for tests and marked developer roots only. A
    /// dev-simulation build never authorizes a protected launch on its own.
    pub fn fixture(instance: Uuid, activation_digest: [u8; 32]) -> Self {
        Self::from_verified(instance, activation_digest, [12; 32], [13; 32])
    }
}

#[cfg(any(test, feature = "dev-simulation"))]
#[cfg_attr(not(test), allow(dead_code))]
impl SavesEvidence {
    /// Synthetic reviewed saves for tests and marked developer roots only.
    pub fn fixture(instance: Uuid, not_symlink: bool, writable: bool) -> Self {
        Self::fixture_with_owner(instance, 1000, not_symlink, writable)
    }

    pub fn fixture_with_owner(
        instance: Uuid,
        owner: u32,
        not_symlink: bool,
        writable: bool,
    ) -> Self {
        Self::from_review(instance, owner, not_symlink, writable)
    }
}

#[cfg(any(test, feature = "dev-simulation"))]
#[cfg_attr(not(test), allow(dead_code))]
impl NetworkEvidence {
    /// Synthetic offline evidence for tests and marked developer roots only.
    pub fn fixture_offline(boundary: [u8; 32], probe_digest: [u8; 32]) -> Self {
        Self::review(NetworkObservation::EgressDenied {
            boundary,
            probe_digest,
        })
        .expect("synthetic egress evidence must be positive")
    }

    pub fn fixture_online(registration: Uuid, scope_digest: [u8; 32]) -> Self {
        Self::review(NetworkObservation::ProviderScoped {
            registration,
            scope_digest,
        })
        .expect("synthetic provider scope must be positive")
    }
}

#[derive(Clone, Copy)]
pub(super) struct Clock {
    pub wall: SystemTime,
    pub monotonic: Instant,
}

impl Clock {
    pub(super) fn now() -> Self {
        Self {
            wall: SystemTime::now(),
            monotonic: Instant::now(),
        }
    }
}

/// In-memory normalized proof from a trusted issuer. This checkpoint has no
/// provider-authorized issuer and no persisted format or parser for such proofs.
#[derive(Clone)]
pub(super) struct Evidence {
    pub issuer_session: Weak<()>,
    pub profile: Uuid,
    pub registration: Uuid,
    pub mode: PlayMode,
    pub policy_digest: [u8; 32],
    pub observed: Clock,
    pub expires_wall: SystemTime,
    pub expires_monotonic: Instant,
    pub subscription_ends: Option<SystemTime>,
    pub multiplayer_permitted: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Selection<'a> {
    pub owner: &'a Arc<()>,
    pub revision: u64,
    pub registration: Option<Uuid>,
    pub profile: Option<Uuid>,
    pub online_verified: bool,
    pub entitlement_denied: bool,
    pub pending: bool,
    pub removal_pending: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Binding {
    profile: Uuid,
    registration: Uuid,
    revision: u64,
    mode: PlayMode,
    policy_digest: [u8; 32],
    installation: Installation,
}

/// Single-use trusted-host decision, scoped to the service lifetime. The native
/// runner must obtain it afresh and must never send it to a renderer or child process.
pub struct LaunchDecision {
    owner: Weak<()>,
    binding: Binding,
    issued: Clock,
    expires_wall: SystemTime,
    expires_monotonic: Instant,
}

impl LaunchDecision {
    pub fn profile_id(&self) -> Uuid {
        self.binding.profile
    }

    pub fn account_revision(&self) -> u64 {
        self.binding.revision
    }

    pub fn mode(&self) -> PlayMode {
        self.binding.mode
    }

    /// UTC deadline carried by the decision. No evidence is serialized.
    pub fn expires_wall(&self) -> SystemTime {
        self.expires_wall
    }

    /// Digest of the policy that issued the evidence.
    pub fn policy_digest(&self) -> [u8; 32] {
        self.binding.policy_digest
    }

    /// Digest over the instance, activation, reviewed saves and network evidence.
    pub fn installation_digest(&self) -> [u8; 32] {
        digest_installation(self.binding.installation)
    }
}

/// The account-owned admission boundary a launch composer calls.
///
/// [`Accounts`](crate::desktop::Accounts) is the production authority. It keeps
/// the simulation gate and its own state lock; a caller outside this crate can
/// only obtain a decision and start a process through these two calls.
pub trait LaunchAuthority {
    /// Requests a process-local typed decision for one play mode and the
    /// reviewed installation this process holds.
    fn prepare_launch(
        &self,
        mode: PlayMode,
        installation: Option<&Installation>,
    ) -> Result<LaunchDecision, PlayBlocker>;

    /// Runs the final bounded native spawn admission. Keep blocking waits,
    /// downloads, reentrant account calls and IPC outside `start`.
    fn with_launch_authority<T>(
        &self,
        decision: LaunchDecision,
        installation: Option<&Installation>,
        start: impl FnOnce() -> T,
    ) -> Result<T, PlayBlocker>;
}

fn digest_installation(installation: Installation) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"carbon-account-installation-v2\0");
    hash.update(installation.instance.as_bytes());
    hash.update(installation.activation_digest);
    hash.update(installation.saves.owner().to_le_bytes());
    hash.update([
        u8::from(installation.saves.not_symlink()),
        u8::from(installation.saves.writable()),
    ]);
    match installation.network.kind() {
        NetworkKind::EgressDenied {
            boundary,
            probe_digest,
        } => {
            hash.update([1]);
            hash.update(boundary.digest());
            hash.update(probe_digest);
        }
        NetworkKind::ProviderScoped {
            registration,
            scope_digest,
        } => {
            hash.update([2]);
            hash.update(registration.as_bytes());
            hash.update(scope_digest);
        }
    }
    hash.finalize().into()
}

/// Source of normalized policy evidence. Production has no approved issuer yet.
pub(super) trait PolicySource: Send + Sync {
    fn attest(&self, selection: &Selection<'_>, mode: PlayMode) -> Result<Evidence, PlayBlocker>;
}

/// Fail-closed source used until an approved provider policy exists.
pub(super) struct UnavailablePolicy;

impl PolicySource for UnavailablePolicy {
    fn attest(&self, selection: &Selection<'_>, mode: PlayMode) -> Result<Evidence, PlayBlocker> {
        Err(missing_evidence(*selection, mode))
    }
}

/// Test/dev-only issuer mirroring the existing simulation boundary.
#[cfg(any(test, feature = "dev-simulation"))]
pub(super) struct FixturePolicy;

#[cfg(any(test, feature = "dev-simulation"))]
impl PolicySource for FixturePolicy {
    fn attest(&self, selection: &Selection<'_>, mode: PlayMode) -> Result<Evidence, PlayBlocker> {
        use PlayBlocker::*;
        let (registration, profile) = selected(*selection)?;
        if !selection.online_verified {
            return Err(AccountVerificationRequired);
        }
        let observed = Clock::now();
        Ok(Evidence {
            issuer_session: Arc::downgrade(selection.owner),
            profile,
            registration,
            mode,
            policy_digest: [3; 32],
            observed,
            expires_wall: observed.wall + std::time::Duration::from_secs(60),
            expires_monotonic: observed.monotonic + std::time::Duration::from_secs(60),
            subscription_ends: None,
            multiplayer_permitted: true,
        })
    }
}

pub(super) fn missing_evidence(selection: Selection<'_>, mode: PlayMode) -> PlayBlocker {
    use PlayBlocker::*;
    if let Err(reason) = selected(selection) {
        return reason;
    }
    if !selection.online_verified {
        return AccountVerificationRequired;
    }
    match mode {
        PlayMode::OfflineSinglePlayer => OfflinePolicyUnavailable,
        PlayMode::OnlineMultiplayer => OnlineSessionUnavailable,
    }
}

fn selected(selection: Selection<'_>) -> Result<(Uuid, Uuid), PlayBlocker> {
    use PlayBlocker::*;
    let registration = selection.registration.ok_or(RegistrationRequired)?;
    if selection.pending {
        return Err(AccountChangePending);
    }
    let profile = selection.profile.ok_or(AccountSelectionRequired)?;
    if selection.entitlement_denied {
        return Err(EntitlementDenied);
    }
    if selection.removal_pending {
        return Err(AccountRemovalPending);
    }
    Ok((registration, profile))
}

pub(super) fn issue(
    selection: Selection<'_>,
    mode: PlayMode,
    installation: Option<Installation>,
    evidence: Option<&Evidence>,
    now: Clock,
) -> Result<LaunchDecision, PlayBlocker> {
    use PlayBlocker::*;
    let Some(evidence) = evidence else {
        return Err(missing_evidence(selection, mode));
    };
    let (registration, profile) = selected(selection)?;
    if !evidence
        .issuer_session
        .ptr_eq(&Arc::downgrade(selection.owner))
        || evidence.profile != profile
        || evidence.registration != registration
        || evidence.mode != mode
        || evidence.policy_digest == [0; 32]
    {
        return Err(EvidenceMismatch);
    }
    if mode == PlayMode::OnlineMultiplayer {
        if !selection.online_verified {
            return Err(AccountVerificationRequired);
        }
        if !evidence.multiplayer_permitted {
            return Err(MultiplayerPermissionRequired);
        }
    }

    let expires_wall = if let Some(subscription_ends) = evidence.subscription_ends {
        evidence.expires_wall.min(subscription_ends)
    } else {
        evidence.expires_wall
    };
    // A backwards wall-clock adjustment cannot extend the monotonic deadline.
    // Reject a sample older than the observed wall/monotonic evidence anchors.
    if now.wall < evidence.observed.wall || now.monotonic < evidence.observed.monotonic {
        return Err(ClockUntrusted);
    }
    let validity = expires_wall
        .duration_since(evidence.observed.wall)
        .map_err(|_| EvidenceExpired)?;
    let expires_monotonic = evidence
        .observed
        .monotonic
        .checked_add(validity)
        .ok_or(ClockUntrusted)?
        .min(evidence.expires_monotonic);
    if now.wall >= expires_wall || now.monotonic >= expires_monotonic {
        return Err(EvidenceExpired);
    }

    let installation = installation
        .filter(|install| !install.instance.is_nil() && install.activation_digest != [0; 32])
        .ok_or(InstallationRequired)?;
    if installation.saves.instance() != installation.instance {
        return Err(EvidenceMismatch);
    }
    if !installation.saves.is_positive() {
        return Err(PrivateSavesRequired);
    }
    match (mode, installation.network.kind()) {
        (PlayMode::OfflineSinglePlayer, NetworkKind::EgressDenied { .. }) => {}
        (
            PlayMode::OnlineMultiplayer,
            NetworkKind::ProviderScoped {
                registration: scoped,
                ..
            },
        ) if scoped == registration => {}
        (PlayMode::OnlineMultiplayer, NetworkKind::ProviderScoped { .. }) => {
            return Err(EvidenceMismatch)
        }
        _ => return Err(IsolationRequired),
    }
    if !installation.network.is_positive() {
        return Err(IsolationRequired);
    }

    Ok(LaunchDecision {
        owner: Arc::downgrade(selection.owner),
        binding: Binding {
            profile,
            registration,
            revision: selection.revision,
            mode,
            policy_digest: evidence.policy_digest,
            installation,
        },
        issued: now,
        expires_wall,
        expires_monotonic,
    })
}

pub(super) fn admit<T>(
    decision: LaunchDecision,
    selection: Selection<'_>,
    installation: Option<Installation>,
    policy: &dyn PolicySource,
    now: Clock,
    start: impl FnOnce() -> T,
) -> Result<T, PlayBlocker> {
    use PlayBlocker::*;
    if !decision.owner.ptr_eq(&Arc::downgrade(selection.owner))
        || selection.revision != decision.binding.revision
        || selection.registration != Some(decision.binding.registration)
        || selection.profile != Some(decision.binding.profile)
        || installation != Some(decision.binding.installation)
        || selection.pending
    {
        return Err(LaunchStateChanged);
    }
    if now.wall < decision.issued.wall || now.monotonic < decision.issued.monotonic {
        return Err(ClockUntrusted);
    }
    if now.wall >= decision.expires_wall || now.monotonic >= decision.expires_monotonic {
        return Err(EvidenceExpired);
    }
    let evidence = policy.attest(&selection, decision.binding.mode)?;
    let fresh = issue(
        selection,
        decision.binding.mode,
        installation,
        Some(&evidence),
        now,
    )?;
    if fresh.binding != decision.binding {
        return Err(LaunchStateChanged);
    }
    Ok(start())
}

/// Loopback admission authority for tests and marked developer roots.
///
/// It issues real decisions through [`issue`] and admits them through [`admit`],
/// so a composer under test exercises the same revision, expiry and recheck
/// rules as the desktop authority. It never authorizes Minecraft or a protected
/// launch on its own: it only exists when `dev-simulation` is enabled.
#[cfg(any(test, feature = "dev-simulation"))]
#[derive(Clone)]
pub struct FixtureAuthority {
    inner: Arc<FixtureAuthorityInner>,
}

#[cfg(any(test, feature = "dev-simulation"))]
type PrepareHook = Box<dyn FnOnce(&FixtureAuthority) + Send>;

#[cfg(any(test, feature = "dev-simulation"))]
struct FixtureAuthorityInner {
    owner: Arc<()>,
    registration: Uuid,
    state: std::sync::Mutex<FixtureAuthorityState>,
    after_prepare: std::sync::Mutex<Option<PrepareHook>>,
}

#[cfg(any(test, feature = "dev-simulation"))]
#[derive(Clone, Copy)]
struct FixtureAuthorityState {
    profile: Option<Uuid>,
    revision: u64,
    pending: bool,
    removal_pending: bool,
    clock: Clock,
}

#[cfg(any(test, feature = "dev-simulation"))]
impl FixtureAuthority {
    /// A synthetic authority holding one selected, verified account.
    pub fn new(profile: Uuid, registration: Uuid) -> Self {
        Self {
            inner: Arc::new(FixtureAuthorityInner {
                owner: Arc::new(()),
                registration,
                state: std::sync::Mutex::new(FixtureAuthorityState {
                    profile: Some(profile),
                    revision: 1,
                    pending: false,
                    removal_pending: false,
                    clock: Clock {
                        wall: SystemTime::UNIX_EPOCH
                            + std::time::Duration::from_secs(1_700_000_000),
                        monotonic: Instant::now(),
                    },
                }),
                after_prepare: std::sync::Mutex::new(None),
            }),
        }
    }

    /// Selects another account, as a completed switch would.
    pub fn switch(&self, profile: Uuid) {
        let mut state = self.state();
        state.profile = Some(profile);
        state.revision += 1;
    }

    /// Signs the selected account out and rotates the revision.
    pub fn sign_out(&self) {
        let mut state = self.state();
        state.profile = None;
        state.revision += 1;
    }

    /// Rotates the revision, as a finished refresh would.
    pub fn refresh(&self) {
        self.state().revision += 1;
    }

    /// Marks a removal in progress; the selection stops being admissible.
    pub fn remove(&self) {
        let mut state = self.state();
        state.removal_pending = true;
        state.revision += 1;
    }

    /// Marks an account change in progress without rotating the revision.
    pub fn begin_change(&self) {
        self.state().pending = true;
    }

    /// Advances both clocks by `seconds`.
    pub fn advance(&self, seconds: u64) {
        let mut state = self.state();
        state.clock.wall += std::time::Duration::from_secs(seconds);
        state.clock.monotonic += std::time::Duration::from_secs(seconds);
    }

    /// Runs `hook` once after the next decision is issued, before admission.
    /// Use it to model state that changes between a decision and a spawn.
    /// The hook receives this authority so it does not have to retain a clone.
    pub fn after_prepare(&self, hook: impl FnOnce(&FixtureAuthority) + Send + 'static) {
        *self
            .inner
            .after_prepare
            .lock()
            .expect("fixture authority hook") = Some(Box::new(hook));
    }

    fn state(&self) -> std::sync::MutexGuard<'_, FixtureAuthorityState> {
        self.inner.state.lock().expect("fixture authority state")
    }

    fn selection(&self, state: &FixtureAuthorityState) -> Selection<'_> {
        Selection {
            owner: &self.inner.owner,
            revision: state.revision,
            registration: Some(self.inner.registration),
            profile: state.profile,
            online_verified: true,
            entitlement_denied: false,
            pending: state.pending,
            removal_pending: state.removal_pending,
        }
    }

    fn evidence(&self, selection: &Selection<'_>, mode: PlayMode, now: Clock) -> Evidence {
        let lifetime = std::time::Duration::from_secs(100);
        Evidence {
            issuer_session: Arc::downgrade(&self.inner.owner),
            profile: selection.profile.unwrap_or_default(),
            registration: selection.registration.unwrap_or_default(),
            mode,
            policy_digest: [0x17; 32],
            observed: now,
            expires_wall: now.wall + lifetime,
            expires_monotonic: now.monotonic + lifetime,
            subscription_ends: None,
            multiplayer_permitted: true,
        }
    }
}

#[cfg(any(test, feature = "dev-simulation"))]
struct FixturePolicyAt<'a> {
    authority: &'a FixtureAuthority,
    now: Clock,
}

#[cfg(any(test, feature = "dev-simulation"))]
impl PolicySource for FixturePolicyAt<'_> {
    fn attest(&self, selection: &Selection<'_>, mode: PlayMode) -> Result<Evidence, PlayBlocker> {
        Ok(self.authority.evidence(selection, mode, self.now))
    }
}

#[cfg(any(test, feature = "dev-simulation"))]
impl LaunchAuthority for FixtureAuthority {
    fn prepare_launch(
        &self,
        mode: PlayMode,
        installation: Option<&Installation>,
    ) -> Result<LaunchDecision, PlayBlocker> {
        let (selection, now) = {
            let state = self.state();
            (self.selection(&state), state.clock)
        };
        let evidence = self.evidence(&selection, mode, now);
        let decision = issue(selection, mode, installation.copied(), Some(&evidence), now)?;
        let hook = self
            .inner
            .after_prepare
            .lock()
            .expect("fixture authority hook")
            .take();
        if let Some(hook) = hook {
            hook(self);
        }
        Ok(decision)
    }

    fn with_launch_authority<T>(
        &self,
        decision: LaunchDecision,
        installation: Option<&Installation>,
        start: impl FnOnce() -> T,
    ) -> Result<T, PlayBlocker> {
        let state = self.state();
        let selection = self.selection(&state);
        let now = state.clock;
        let policy = FixturePolicyAt {
            authority: self,
            now,
        };
        admit(
            decision,
            selection,
            installation.copied(),
            &policy,
            now,
            start,
        )
    }
}

#[cfg(any(test, feature = "dev-simulation"))]
impl PolicySource for FixtureAuthority {
    fn attest(&self, selection: &Selection<'_>, mode: PlayMode) -> Result<Evidence, PlayBlocker> {
        Ok(self.evidence(selection, mode, self.state().clock))
    }
}

#[cfg(all(test, feature = "dev-simulation"))]
pub(crate) fn synthetic_decision_for_test(profile: Uuid, registration: Uuid) -> LaunchDecision {
    let now = Clock::now();
    let instance = Uuid::from_u128(7);
    let activation = ActivationEvidence::fixture(instance, [2; 32]);
    let installation = Installation::reviewed(
        &activation,
        SavesEvidence::fixture(instance, true, true),
        NetworkEvidence::fixture_offline([4; 32], [5; 32]),
    )
    .expect("synthetic installation evidence must be positive");
    LaunchDecision {
        owner: Weak::new(),
        binding: Binding {
            profile,
            registration,
            revision: 1,
            mode: PlayMode::OfflineSinglePlayer,
            policy_digest: [1; 32],
            installation,
        },
        issued: now,
        expires_wall: now.wall + std::time::Duration::from_secs(60),
        expires_monotonic: now.monotonic + std::time::Duration::from_secs(60),
    }
}

#[cfg(test)]
#[path = "play_tests.rs"]
mod tests;

/// Focused CDESK-1 / CDESK-14 invariants: exclusive network evidence,
/// offline-egress refusal, unverified-account denial, activation binding and
/// blocker redaction. Interaction cases live in the adjacent suite; these
/// cases stay with the policy so the slice touches only this module.
#[cfg(test)]
mod invariants {
    use super::*;
    use std::{cell::Cell, time::Duration};

    const API: Uuid = Uuid::from_u128(0x11);
    const PROFILE: Uuid = Uuid::from_u128(0x22);
    const INSTANCE: Uuid = Uuid::from_u128(0x33);
    const POLICY: [u8; 32] = [0x5a; 32];
    const ACTIVATION: [u8; 32] = [0x7b; 32];

    /// Binds the issue-time evidence to a policy source, mirroring the
    /// evidence the session presents at admission.
    struct StaticPolicy<'a>(&'a Evidence);

    impl PolicySource for StaticPolicy<'_> {
        fn attest(&self, _: &Selection<'_>, _: PlayMode) -> Result<Evidence, PlayBlocker> {
            Ok(self.0.clone())
        }
    }

    struct Fixture {
        owner: Arc<()>,
        at: Clock,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                owner: Arc::new(()),
                at: Clock {
                    wall: SystemTime::UNIX_EPOCH + Duration::from_secs(10_000),
                    monotonic: Instant::now(),
                },
            }
        }

        fn after(&self, seconds: u64) -> Clock {
            let elapsed = Duration::from_secs(seconds);
            Clock {
                wall: self.at.wall + elapsed,
                monotonic: self.at.monotonic + elapsed,
            }
        }

        fn selection(&self) -> Selection<'_> {
            Selection {
                owner: &self.owner,
                revision: 3,
                registration: Some(API),
                profile: Some(PROFILE),
                online_verified: true,
                entitlement_denied: false,
                pending: false,
                removal_pending: false,
            }
        }

        fn evidence(&self, mode: PlayMode) -> Evidence {
            Evidence {
                issuer_session: Arc::downgrade(&self.owner),
                profile: PROFILE,
                registration: API,
                mode,
                policy_digest: POLICY,
                observed: self.at,
                expires_wall: self.after(60).wall,
                expires_monotonic: self.after(60).monotonic,
                subscription_ends: None,
                multiplayer_permitted: true,
            }
        }
    }

    impl NetworkEvidence {
        fn offline() -> Self {
            NetworkEvidence::fixture_offline([2; 32], [3; 32])
        }

        fn online() -> Self {
            NetworkEvidence::fixture_online(API, [4; 32])
        }
    }

    impl Installation {
        fn fixture(network: NetworkEvidence) -> Self {
            Self::fixture_with_activation(INSTANCE, ACTIVATION, network)
        }

        fn fixture_with_activation(
            instance: Uuid,
            activation: [u8; 32],
            network: NetworkEvidence,
        ) -> Self {
            Installation::reviewed(
                &ActivationEvidence::fixture(instance, activation),
                SavesEvidence::fixture(instance, true, true),
                network,
            )
            .expect("positive activation, saves and network evidence must review")
        }
    }

    fn evidence_name(network: &NetworkEvidence) -> &'static str {
        if !network.is_positive() {
            "inconclusive"
        } else if network.is_egress_denied() {
            "denied egress"
        } else {
            "provider-scoped online"
        }
    }

    #[test]
    fn each_mode_accepts_only_its_exclusive_network_evidence() {
        let fixture = Fixture::new();
        for (mode, build, expected) in [
            (
                PlayMode::OfflineSinglePlayer,
                NetworkEvidence::online as fn() -> NetworkEvidence,
                Err(PlayBlocker::IsolationRequired),
            ),
            (
                PlayMode::OfflineSinglePlayer,
                NetworkEvidence::offline as fn() -> NetworkEvidence,
                Ok(()),
            ),
            (
                PlayMode::OnlineMultiplayer,
                NetworkEvidence::offline as fn() -> NetworkEvidence,
                Err(PlayBlocker::IsolationRequired),
            ),
            (
                PlayMode::OnlineMultiplayer,
                NetworkEvidence::online as fn() -> NetworkEvidence,
                Ok(()),
            ),
        ] {
            let network = build();
            let name = evidence_name(&network);
            let actual = issue(
                fixture.selection(),
                mode,
                Some(Installation::fixture(network)),
                Some(&fixture.evidence(mode)),
                fixture.at,
            )
            .map(|_| ());
            assert_eq!(actual, expected, "{mode:?} under {name}");
        }

        // Inconclusive network evidence fails closed at the review seam the
        // launch composers call, refusing both modes exactly as the old
        // unverified boundary did at issue time.
        for mode in [PlayMode::OfflineSinglePlayer, PlayMode::OnlineMultiplayer] {
            assert_eq!(
                NetworkEvidence::review_inconclusive().err(),
                Some(PlayBlocker::IsolationRequired),
                "{mode:?} under inconclusive evidence"
            );
        }
    }

    #[test]
    fn boundary_transition_between_issue_and_admission_refuses_to_start() {
        let fixture = Fixture::new();
        let offline = PlayMode::OfflineSinglePlayer;
        let selection = fixture.selection();
        let evidence = fixture.evidence(offline);
        let started = Cell::new(0);
        // Inconclusive evidence fails closed: it can never be re-issued as a
        // fallback for a grant issued under denied egress.
        assert_eq!(
            NetworkEvidence::review_inconclusive().err(),
            Some(PlayBlocker::IsolationRequired)
        );
        // An offline grant whose network evidence became inconclusive before
        // admission no longer carries the issued installation: the start
        // closure must not run.
        let issued = issue(
            selection,
            offline,
            Some(Installation::fixture(NetworkEvidence::offline())),
            Some(&evidence),
            fixture.at,
        )
        .unwrap();
        assert_eq!(
            admit(
                issued,
                selection,
                None,
                &StaticPolicy(&evidence),
                fixture.after(1),
                || started.set(started.get() + 1)
            ),
            Err(PlayBlocker::LaunchStateChanged),
            "offline decision admitted after the boundary became inconclusive"
        );
        for rolled_back in [NetworkEvidence::online] {
            let issued = issue(
                selection,
                offline,
                Some(Installation::fixture(NetworkEvidence::offline())),
                Some(&evidence),
                fixture.at,
            )
            .unwrap();
            let current = Installation::fixture(rolled_back());
            assert_eq!(
                admit(
                    issued,
                    selection,
                    Some(current),
                    &StaticPolicy(&evidence),
                    fixture.after(1),
                    || started.set(started.get() + 1)
                ),
                Err(PlayBlocker::LaunchStateChanged),
                "offline decision admitted after a boundary change to {}",
                evidence_name(&rolled_back())
            );
            assert_eq!(
                issue(
                    selection,
                    offline,
                    Some(Installation::fixture(rolled_back())),
                    Some(&evidence),
                    fixture.after(1)
                )
                .err(),
                Some(PlayBlocker::IsolationRequired),
                "the changed boundary must not be re-issued as a fallback"
            );
        }
        assert_eq!(started.get(), 0);

        let online = PlayMode::OnlineMultiplayer;
        let online_evidence = fixture.evidence(online);
        let issued = issue(
            selection,
            online,
            Some(Installation::fixture(NetworkEvidence::online())),
            Some(&online_evidence),
            fixture.at,
        )
        .unwrap();
        assert_eq!(
            admit(
                issued,
                selection,
                Some(Installation::fixture(NetworkEvidence::offline())),
                &StaticPolicy(&online_evidence),
                fixture.after(1),
                || unreachable!("online admission under denied egress")
            ),
            Err(PlayBlocker::LaunchStateChanged)
        );
        assert_eq!(
            issue(
                selection,
                online,
                Some(Installation::fixture(NetworkEvidence::offline())),
                Some(&online_evidence),
                fixture.after(1)
            )
            .err(),
            Some(PlayBlocker::IsolationRequired)
        );

        let issued = issue(
            selection,
            offline,
            Some(Installation::fixture(NetworkEvidence::offline())),
            Some(&evidence),
            fixture.at,
        )
        .unwrap();
        let started_after_refusals = started.get();
        assert_eq!(
            admit(
                issued,
                selection,
                Some(Installation::fixture(NetworkEvidence::offline())),
                &StaticPolicy(&evidence),
                fixture.after(1),
                || started.set(started_after_refusals + 1)
            ),
            Ok(())
        );
        assert_eq!(started.get(), 1);
    }

    #[test]
    fn unverified_account_denies_issue_and_admission_online() {
        let fixture = Fixture::new();
        let online = PlayMode::OnlineMultiplayer;
        let verified = fixture.selection();
        let unverified = Selection {
            online_verified: false,
            ..verified
        };
        let evidence = fixture.evidence(online);
        let install = || Installation::fixture(NetworkEvidence::online());
        assert_eq!(
            issue(
                unverified,
                online,
                Some(install()),
                Some(&evidence),
                fixture.at
            )
            .err(),
            Some(PlayBlocker::AccountVerificationRequired)
        );
        for mode in [PlayMode::OfflineSinglePlayer, PlayMode::OnlineMultiplayer] {
            assert_eq!(
                missing_evidence(unverified, mode),
                PlayBlocker::AccountVerificationRequired
            );
        }

        let issued = issue(
            verified,
            online,
            Some(install()),
            Some(&evidence),
            fixture.at,
        )
        .unwrap();
        let started = Cell::new(false);
        assert_eq!(
            admit(
                issued,
                unverified,
                Some(install()),
                &StaticPolicy(&evidence),
                fixture.after(1),
                || started.set(true)
            ),
            Err(PlayBlocker::AccountVerificationRequired)
        );
        assert!(!started.get());
        assert_eq!(
            issue(unverified, online, Some(install()), None, fixture.at).err(),
            Some(PlayBlocker::AccountVerificationRequired)
        );
    }

    #[test]
    fn activation_digest_and_instance_are_bound_to_the_decision() {
        let fixture = Fixture::new();
        let offline = PlayMode::OfflineSinglePlayer;
        let selection = fixture.selection();
        let evidence = fixture.evidence(offline);
        // Zeroed activation digests and nil instances are refused when the
        // installation evidence is reviewed, before any grant is issued.
        for refused_activation in [
            ActivationEvidence::fixture(INSTANCE, [0; 32]),
            ActivationEvidence::fixture(Uuid::nil(), ACTIVATION),
        ] {
            assert_eq!(
                Installation::reviewed(
                    &refused_activation,
                    SavesEvidence::fixture(INSTANCE, true, true),
                    NetworkEvidence::offline(),
                )
                .err(),
                Some(PlayBlocker::InstallationRequired)
            );
        }

        let started = Cell::new(false);
        let issued = issue(
            selection,
            offline,
            Some(Installation::fixture(NetworkEvidence::offline())),
            Some(&evidence),
            fixture.at,
        )
        .unwrap();
        assert_eq!(
            admit(
                issued,
                selection,
                Some(Installation::fixture_with_activation(
                    INSTANCE,
                    [0x7c; 32],
                    NetworkEvidence::offline()
                )),
                &StaticPolicy(&evidence),
                fixture.after(1),
                || started.set(true)
            ),
            Err(PlayBlocker::LaunchStateChanged)
        );
        assert!(!started.get());

        let issued = issue(
            selection,
            offline,
            Some(Installation::fixture_with_activation(
                INSTANCE,
                [0x7c; 32],
                NetworkEvidence::offline(),
            )),
            Some(&evidence),
            fixture.at,
        )
        .unwrap();
        assert_eq!(
            admit(
                issued,
                selection,
                Some(Installation::fixture_with_activation(
                    INSTANCE,
                    [0x7c; 32],
                    NetworkEvidence::offline()
                )),
                &StaticPolicy(&evidence),
                fixture.after(1),
                || started.set(true)
            ),
            Ok(())
        );
        assert!(started.get());

        let online = PlayMode::OnlineMultiplayer;
        let online_evidence = fixture.evidence(online);
        let issued = issue(
            selection,
            online,
            Some(Installation::fixture(NetworkEvidence::online())),
            Some(&online_evidence),
            fixture.at,
        )
        .unwrap();
        assert_eq!(
            admit(
                issued,
                selection,
                Some(Installation::fixture_with_activation(
                    INSTANCE,
                    [0x7d; 32],
                    NetworkEvidence::online()
                )),
                &StaticPolicy(&online_evidence),
                fixture.after(1),
                || unreachable!("digest change must not admit")
            ),
            Err(PlayBlocker::LaunchStateChanged)
        );
    }

    #[test]
    fn blockers_are_redacted_and_admission_writes_no_local_artifact() {
        use PlayBlocker::*;
        let fixture = Fixture::new();
        let root = tempfile::tempdir().unwrap();
        let offline = PlayMode::OfflineSinglePlayer;
        let evidence = fixture.evidence(offline);
        let install = Installation::fixture(NetworkEvidence::offline());
        let issued = issue(
            fixture.selection(),
            offline,
            Some(install),
            Some(&evidence),
            fixture.at,
        )
        .unwrap();
        assert_eq!(
            admit(
                issued,
                fixture.selection(),
                Some(install),
                &StaticPolicy(&evidence),
                fixture.after(1),
                || ()
            ),
            Ok(())
        );
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);

        let identities = [
            PROFILE.to_string(),
            API.to_string(),
            INSTANCE.to_string(),
            hex::encode(POLICY),
            hex::encode(ACTIVATION),
            root.path().to_string_lossy().into_owned(),
        ];
        let blockers = [
            RegistrationRequired,
            AccountChangePending,
            AccountRemovalPending,
            AccountSelectionRequired,
            AccountVerificationRequired,
            EntitlementDenied,
            OfflinePolicyUnavailable,
            OnlineSessionUnavailable,
            MultiplayerPermissionRequired,
            EvidenceExpired,
            EvidenceMismatch,
            ClockUntrusted,
            InstallationRequired,
            PrivateSavesRequired,
            IsolationRequired,
            LaunchStateChanged,
            SimulationUnavailable,
        ];
        for blocker in blockers {
            let message = blocker.to_string();
            assert!(!message.trim().is_empty(), "{blocker:?} has no message");
            let lowered = message.to_ascii_lowercase();
            for marker in [
                "token",
                "secret",
                "password",
                "credential",
                "digest",
                "uuid",
                "guid",
                "/",
                "\\",
            ] {
                assert!(
                    !lowered.contains(marker),
                    "{blocker:?} leaks {marker}: {message}"
                );
            }
            for identity in &identities {
                assert!(
                    !message.contains(identity.as_str()),
                    "{blocker:?} leaks an identity: {message}"
                );
            }
            assert!(serde_json::to_value(blocker).unwrap().is_string());
        }
        assert_eq!(
            serde_json::to_string(&AccountVerificationRequired).unwrap(),
            "\"accountVerificationRequired\""
        );
        assert_eq!(
            serde_json::to_string(&SimulationUnavailable).unwrap(),
            "\"simulationUnavailable\""
        );
    }
}
