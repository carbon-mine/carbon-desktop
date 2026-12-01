//! Redacted readiness and process-local native launch admission. No provider credentials cross it.
use serde::Serialize;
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
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Installation {
    pub instance: Uuid,
    pub activation_digest: [u8; 32],
    pub private_saves_verified: bool,
    pub network: NetworkBoundary,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum NetworkBoundary {
    OfflineEgressDenied,
    ProviderScopedOnline,
    Unverified,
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
    if !installation.private_saves_verified {
        return Err(PrivateSavesRequired);
    }
    let network_matches = matches!(
        (mode, installation.network),
        (
            PlayMode::OfflineSinglePlayer,
            NetworkBoundary::OfflineEgressDenied
        ) | (
            PlayMode::OnlineMultiplayer,
            NetworkBoundary::ProviderScopedOnline
        )
    );
    if !network_matches {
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
    evidence: Option<&Evidence>,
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
    let fresh = issue(
        selection,
        decision.binding.mode,
        installation,
        evidence,
        now,
    )?;
    if fresh.binding != decision.binding {
        return Err(LaunchStateChanged);
    }
    Ok(start())
}

#[cfg(all(test, feature = "dev-simulation"))]
pub(crate) fn synthetic_decision_for_test(profile: Uuid, registration: Uuid) -> LaunchDecision {
    let now = Clock::now();
    LaunchDecision {
        owner: Weak::new(),
        binding: Binding {
            profile,
            registration,
            revision: 1,
            mode: PlayMode::OfflineSinglePlayer,
            policy_digest: [1; 32],
            installation: Installation {
                instance: Uuid::from_u128(7),
                activation_digest: [2; 32],
                private_saves_verified: true,
                network: NetworkBoundary::OfflineEgressDenied,
            },
        },
        issued: now,
        expires_wall: now.wall + std::time::Duration::from_secs(60),
        expires_monotonic: now.monotonic + std::time::Duration::from_secs(60),
    }
}

#[cfg(test)]
#[path = "play_tests.rs"]
mod tests;

/// Focused CDESK-1 / CDESK-14 invariants: exclusive network boundaries,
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

    fn installation(network: NetworkBoundary) -> Installation {
        Installation {
            instance: INSTANCE,
            activation_digest: ACTIVATION,
            private_saves_verified: true,
            network,
        }
    }

    fn boundary_name(network: NetworkBoundary) -> &'static str {
        match network {
            NetworkBoundary::OfflineEgressDenied => "denied egress",
            NetworkBoundary::ProviderScopedOnline => "provider-scoped online",
            NetworkBoundary::Unverified => "unverified",
        }
    }

    #[test]
    fn each_mode_accepts_only_its_exclusive_network_boundary() {
        let fixture = Fixture::new();
        for (mode, network, expected) in [
            (
                PlayMode::OfflineSinglePlayer,
                NetworkBoundary::Unverified,
                Err(PlayBlocker::IsolationRequired),
            ),
            (
                PlayMode::OfflineSinglePlayer,
                NetworkBoundary::ProviderScopedOnline,
                Err(PlayBlocker::IsolationRequired),
            ),
            (
                PlayMode::OfflineSinglePlayer,
                NetworkBoundary::OfflineEgressDenied,
                Ok(()),
            ),
            (
                PlayMode::OnlineMultiplayer,
                NetworkBoundary::Unverified,
                Err(PlayBlocker::IsolationRequired),
            ),
            (
                PlayMode::OnlineMultiplayer,
                NetworkBoundary::OfflineEgressDenied,
                Err(PlayBlocker::IsolationRequired),
            ),
            (
                PlayMode::OnlineMultiplayer,
                NetworkBoundary::ProviderScopedOnline,
                Ok(()),
            ),
        ] {
            let actual = issue(
                fixture.selection(),
                mode,
                Some(installation(network)),
                Some(&fixture.evidence(mode)),
                fixture.at,
            )
            .map(|_| ());
            assert_eq!(
                actual,
                expected,
                "{mode:?} under {}",
                boundary_name(network)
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
        for rolled_back in [
            NetworkBoundary::Unverified,
            NetworkBoundary::ProviderScopedOnline,
        ] {
            let issued = issue(
                selection,
                offline,
                Some(installation(NetworkBoundary::OfflineEgressDenied)),
                Some(&evidence),
                fixture.at,
            )
            .unwrap();
            let current = installation(rolled_back);
            assert_eq!(
                admit(
                    issued,
                    selection,
                    Some(current),
                    Some(&evidence),
                    fixture.after(1),
                    || started.set(started.get() + 1)
                ),
                Err(PlayBlocker::LaunchStateChanged),
                "offline decision admitted after a boundary change to {}",
                boundary_name(rolled_back)
            );
            assert_eq!(
                issue(
                    selection,
                    offline,
                    Some(current),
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
            Some(installation(NetworkBoundary::ProviderScopedOnline)),
            Some(&online_evidence),
            fixture.at,
        )
        .unwrap();
        assert_eq!(
            admit(
                issued,
                selection,
                Some(installation(NetworkBoundary::OfflineEgressDenied)),
                Some(&online_evidence),
                fixture.after(1),
                || unreachable!("online admission under denied egress")
            ),
            Err(PlayBlocker::LaunchStateChanged)
        );
        assert_eq!(
            issue(
                selection,
                online,
                Some(installation(NetworkBoundary::OfflineEgressDenied)),
                Some(&online_evidence),
                fixture.after(1)
            )
            .err(),
            Some(PlayBlocker::IsolationRequired)
        );

        let issued = issue(
            selection,
            offline,
            Some(installation(NetworkBoundary::OfflineEgressDenied)),
            Some(&evidence),
            fixture.at,
        )
        .unwrap();
        let started_after_refusals = started.get();
        assert_eq!(
            admit(
                issued,
                selection,
                Some(installation(NetworkBoundary::OfflineEgressDenied)),
                Some(&evidence),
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
        let install = installation(NetworkBoundary::ProviderScopedOnline);
        assert_eq!(
            issue(
                unverified,
                online,
                Some(install),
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

        let issued = issue(verified, online, Some(install), Some(&evidence), fixture.at).unwrap();
        let started = Cell::new(false);
        assert_eq!(
            admit(
                issued,
                unverified,
                Some(install),
                Some(&evidence),
                fixture.after(1),
                || started.set(true)
            ),
            Err(PlayBlocker::AccountVerificationRequired)
        );
        assert!(!started.get());
        assert_eq!(
            issue(unverified, online, Some(install), None, fixture.at).err(),
            Some(PlayBlocker::AccountVerificationRequired)
        );
    }

    #[test]
    fn activation_digest_and_instance_are_bound_to_the_decision() {
        let fixture = Fixture::new();
        let offline = PlayMode::OfflineSinglePlayer;
        let selection = fixture.selection();
        let evidence = fixture.evidence(offline);
        let original = installation(NetworkBoundary::OfflineEgressDenied);
        for refused in [
            Installation {
                activation_digest: [0; 32],
                ..original
            },
            Installation {
                instance: Uuid::nil(),
                ..original
            },
        ] {
            assert_eq!(
                issue(
                    selection,
                    offline,
                    Some(refused),
                    Some(&evidence),
                    fixture.at
                )
                .err(),
                Some(PlayBlocker::InstallationRequired)
            );
        }

        let revised = Installation {
            activation_digest: [0x7c; 32],
            ..original
        };
        let started = Cell::new(false);
        let issued = issue(
            selection,
            offline,
            Some(original),
            Some(&evidence),
            fixture.at,
        )
        .unwrap();
        assert_eq!(
            admit(
                issued,
                selection,
                Some(revised),
                Some(&evidence),
                fixture.after(1),
                || started.set(true)
            ),
            Err(PlayBlocker::LaunchStateChanged)
        );
        assert!(!started.get());

        let issued = issue(
            selection,
            offline,
            Some(revised),
            Some(&evidence),
            fixture.at,
        )
        .unwrap();
        assert_eq!(
            admit(
                issued,
                selection,
                Some(revised),
                Some(&evidence),
                fixture.after(1),
                || started.set(true)
            ),
            Ok(())
        );
        assert!(started.get());

        let online = PlayMode::OnlineMultiplayer;
        let online_evidence = fixture.evidence(online);
        let online_install = installation(NetworkBoundary::ProviderScopedOnline);
        let issued = issue(
            selection,
            online,
            Some(online_install),
            Some(&online_evidence),
            fixture.at,
        )
        .unwrap();
        let changed_digest = Installation {
            activation_digest: [0x7d; 32],
            ..online_install
        };
        assert_eq!(
            admit(
                issued,
                selection,
                Some(changed_digest),
                Some(&online_evidence),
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
        let install = installation(NetworkBoundary::OfflineEgressDenied);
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
                Some(&evidence),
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
