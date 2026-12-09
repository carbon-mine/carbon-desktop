use super::*;
use std::{cell::Cell, path::Path, time::Duration};

/// Admission tests keep their exact synthetic evidence instead of re-issuing it.
struct StaticPolicy<'a>(&'a Evidence);

impl PolicySource for StaticPolicy<'_> {
    fn attest(&self, _: &Selection<'_>, _: PlayMode) -> Result<Evidence, PlayBlocker> {
        Ok(self.0.clone())
    }
}

const API: Uuid = Uuid::from_u128(1);
const FOREST: Uuid = Uuid::from_u128(2);
const COAST: Uuid = Uuid::from_u128(3);
const INSTANCE: Uuid = Uuid::from_u128(4);
const ACTIVATION: [u8; 32] = [7; 32];

fn offline_network() -> NetworkEvidence {
    NetworkEvidence::fixture_offline([4; 32], [5; 32])
}

fn online_network() -> NetworkEvidence {
    NetworkEvidence::fixture_online(API, [6; 32])
}

fn reviewed_installation(instance: Uuid, activation_digest: [u8; 32]) -> Installation {
    let activation = ActivationEvidence::fixture(instance, activation_digest);
    Installation::reviewed(
        &activation,
        SavesEvidence::fixture(instance, true, true),
        offline_network(),
    )
    .expect("reviewed offline installation")
}

fn installation(mode: PlayMode) -> Installation {
    let activation = ActivationEvidence::fixture(INSTANCE, ACTIVATION);
    let network = match mode {
        PlayMode::OfflineSinglePlayer => offline_network(),
        PlayMode::OnlineMultiplayer => online_network(),
    };
    Installation::reviewed(
        &activation,
        SavesEvidence::fixture(INSTANCE, true, true),
        network,
    )
    .expect("reviewed installation")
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
                wall: SystemTime::UNIX_EPOCH + Duration::from_secs(1000),
                monotonic: Instant::now(),
            },
        }
    }

    fn after(&self, seconds: u64) -> Clock {
        let delay = Duration::from_secs(seconds);
        Clock {
            wall: self.at.wall + delay,
            monotonic: self.at.monotonic + delay,
        }
    }

    fn selection(&self) -> Selection<'_> {
        Selection {
            owner: &self.owner,
            revision: 10,
            registration: Some(API),
            profile: Some(FOREST),
            online_verified: true,
            entitlement_denied: false,
            pending: false,
            removal_pending: false,
        }
    }

    fn evidence(&self, mode: PlayMode) -> Evidence {
        Evidence {
            issuer_session: Arc::downgrade(&self.owner),
            profile: FOREST,
            registration: API,
            mode,
            policy_digest: [9; 32],
            observed: self.at,
            expires_wall: self.after(100).wall,
            expires_monotonic: self.after(100).monotonic,
            subscription_ends: None,
            multiplayer_permitted: true,
        }
    }
}

#[test]
fn verified_account_without_provider_evidence_cannot_play_either_mode() {
    let fixture = Fixture::new();
    for (mode, expected) in [
        (
            PlayMode::OfflineSinglePlayer,
            PlayBlocker::OfflinePolicyUnavailable,
        ),
        (
            PlayMode::OnlineMultiplayer,
            PlayBlocker::OnlineSessionUnavailable,
        ),
    ] {
        let selected = fixture.selection();
        assert_eq!(
            issue(selected, mode, Some(installation(mode)), None, fixture.at).err(),
            Some(expected)
        );
        assert_eq!(
            missing_evidence(
                Selection {
                    registration: None,
                    ..selected
                },
                mode
            ),
            PlayBlocker::RegistrationRequired
        );
        assert_eq!(
            missing_evidence(
                Selection {
                    profile: None,
                    ..selected
                },
                mode
            ),
            PlayBlocker::AccountSelectionRequired
        );
        assert_eq!(
            missing_evidence(
                Selection {
                    online_verified: false,
                    ..selected
                },
                mode
            ),
            PlayBlocker::AccountVerificationRequired
        );
    }
}

#[test]
fn synthetic_offline_evidence_requires_the_native_install_saves_and_egress_boundary() {
    let fixture = Fixture::new();
    let mode = PlayMode::OfflineSinglePlayer;
    let evidence = fixture.evidence(mode);
    let selected = Selection {
        online_verified: false,
        ..fixture.selection()
    };
    let install = installation(mode);
    assert_eq!(
        issue(selected, mode, None, Some(&evidence), fixture.at).err(),
        Some(PlayBlocker::InstallationRequired)
    );
    for activation in [
        ActivationEvidence::fixture(Uuid::nil(), ACTIVATION),
        ActivationEvidence::fixture(INSTANCE, [0; 32]),
    ] {
        assert_eq!(
            Installation::reviewed(
                &activation,
                SavesEvidence::fixture(activation.instance(), true, true),
                offline_network()
            )
            .err(),
            Some(PlayBlocker::InstallationRequired)
        );
    }
    for (instance, not_symlink, writable) in [(INSTANCE, false, true), (INSTANCE, true, false)] {
        assert_eq!(
            Installation::reviewed(
                &ActivationEvidence::fixture(INSTANCE, ACTIVATION),
                SavesEvidence::fixture(instance, not_symlink, writable),
                offline_network()
            )
            .err(),
            Some(PlayBlocker::PrivateSavesRequired)
        );
    }
    assert_eq!(
        Installation::reviewed(
            &ActivationEvidence::fixture(INSTANCE, ACTIVATION),
            SavesEvidence::fixture(Uuid::from_u128(99), true, true),
            offline_network()
        )
        .err(),
        Some(PlayBlocker::EvidenceMismatch)
    );
    // Zero digests never become evidence, so `reviewed` cannot even be reached
    // with an unusable boundary observation.
    assert_eq!(
        NetworkEvidence::review(NetworkObservation::EgressDenied {
            boundary: [0; 32],
            probe_digest: [0; 32],
        })
        .err(),
        Some(PlayBlocker::IsolationRequired)
    );
    assert_eq!(
        issue(
            selected,
            mode,
            Some(installation(PlayMode::OnlineMultiplayer)),
            Some(&evidence),
            fixture.at
        )
        .err(),
        Some(PlayBlocker::IsolationRequired)
    );
    let permit = issue(selected, mode, Some(install), Some(&evidence), fixture.at).unwrap();
    assert_eq!(permit.profile_id(), FOREST);
    assert_eq!(permit.account_revision(), 10);
    assert_eq!(permit.mode(), mode);
    assert_eq!(
        admit(
            permit,
            selected,
            Some(install),
            &StaticPolicy(&evidence),
            fixture.after(1),
            || "synthetic admission"
        ),
        Ok("synthetic admission")
    );
}

#[test]
fn subscription_expiry_holds_when_the_wall_clock_stops_advancing() {
    let fixture = Fixture::new();
    let mode = PlayMode::OfflineSinglePlayer;
    let selected = fixture.selection();
    let mut evidence = fixture.evidence(mode);
    evidence.subscription_ends = Some(fixture.after(50).wall);
    let install = Some(installation(mode));
    let before = fixture.after(49);
    let decision = issue(selected, mode, install, Some(&evidence), before).unwrap();
    let at_expiry = Clock {
        wall: before.wall,
        monotonic: fixture.after(50).monotonic,
    };
    assert_eq!(
        admit(
            decision,
            selected,
            install,
            &StaticPolicy(&evidence),
            at_expiry,
            || ()
        ),
        Err(PlayBlocker::EvidenceExpired)
    );
    assert_eq!(
        issue(selected, mode, install, Some(&evidence), at_expiry).err(),
        Some(PlayBlocker::EvidenceExpired)
    );
}

#[test]
fn failed_removal_never_admits_a_previously_verified_slot() {
    let fixture = Fixture::new();
    let mode = PlayMode::OfflineSinglePlayer;
    let evidence = fixture.evidence(mode);
    let selected = fixture.selection();
    let install = Some(installation(mode));
    let started = Cell::new(false);
    for denied in [true, false] {
        let permit = issue(selected, mode, install, Some(&evidence), fixture.at).unwrap();
        let removing = Selection {
            entitlement_denied: denied,
            removal_pending: true,
            ..selected
        };
        let expected = if denied {
            PlayBlocker::EntitlementDenied
        } else {
            PlayBlocker::AccountRemovalPending
        };
        assert_eq!(
            issue(removing, mode, install, Some(&evidence), fixture.at).err(),
            Some(expected)
        );
        assert_eq!(
            admit(
                permit,
                removing,
                install,
                &StaticPolicy(&evidence),
                fixture.at,
                || started.set(true)
            ),
            Err(expected)
        );
    }
    assert!(!started.get());
}

#[test]
fn stale_account_or_install_never_invokes_admission() {
    let fixture = Fixture::new();
    let another_service = Fixture::new();
    let mode = PlayMode::OfflineSinglePlayer;
    let evidence = fixture.evidence(mode);
    let selected = fixture.selection();
    let install = installation(mode);
    let started = Cell::new(0);
    for (current, latest) in [
        (
            Selection {
                profile: Some(COAST),
                ..selected
            },
            Some(install),
        ),
        (
            Selection {
                revision: selected.revision + 2,
                ..selected
            },
            Some(install),
        ),
        (
            Selection {
                registration: None,
                ..selected
            },
            Some(install),
        ),
        (
            Selection {
                pending: true,
                ..selected
            },
            Some(install),
        ),
        (
            Selection {
                profile: None,
                ..selected
            },
            Some(install),
        ),
        (
            Selection {
                owner: &another_service.owner,
                ..selected
            },
            Some(install),
        ),
        (selected, None),
        (selected, Some(reviewed_installation(INSTANCE, [8; 32]))),
        (
            selected,
            Some(reviewed_installation(Uuid::from_u128(99), ACTIVATION)),
        ),
    ] {
        let permit = issue(selected, mode, Some(install), Some(&evidence), fixture.at).unwrap();
        assert_eq!(
            admit(
                permit,
                current,
                latest,
                &StaticPolicy(&evidence),
                fixture.after(1),
                || started.set(started.get() + 1)
            ),
            Err(PlayBlocker::LaunchStateChanged)
        );
    }
    let permit = issue(selected, mode, Some(install), Some(&evidence), fixture.at).unwrap();
    let changed_policy = Evidence {
        policy_digest: [8; 32],
        ..evidence
    };
    assert_eq!(
        admit(
            permit,
            selected,
            Some(install),
            &StaticPolicy(&changed_policy),
            fixture.after(1),
            || started.set(1)
        ),
        Err(PlayBlocker::LaunchStateChanged)
    );
    assert_eq!(started.get(), 0);
}

#[test]
fn authority_expiry_is_exclusive_on_wall_monotonic_and_subscription_bounds() {
    let fixture = Fixture::new();
    let mode = PlayMode::OfflineSinglePlayer;
    let selected = fixture.selection();
    let install = Some(installation(mode));
    let evidence = fixture.evidence(mode);
    assert_eq!(
        issue(selected, mode, install, Some(&evidence), fixture.after(100)).err(),
        Some(PlayBlocker::EvidenceExpired)
    );
    assert_eq!(
        issue(
            selected,
            mode,
            install,
            Some(&evidence),
            Clock {
                wall: fixture.after(99).wall,
                monotonic: fixture.after(100).monotonic
            }
        )
        .err(),
        Some(PlayBlocker::EvidenceExpired)
    );
    let subscription = Evidence {
        subscription_ends: Some(fixture.after(50).wall),
        ..evidence
    };
    let prior = issue(
        selected,
        mode,
        install,
        Some(&subscription),
        fixture.after(49),
    )
    .unwrap();
    assert_eq!(
        admit(
            prior,
            selected,
            install,
            &StaticPolicy(&subscription),
            fixture.after(50),
            || panic!("expired admission")
        ),
        Err::<(), _>(PlayBlocker::EvidenceExpired)
    );
}

#[test]
fn rollback_foreign_evidence_and_definitive_denial_leave_no_offline_fallback() {
    let fixture = Fixture::new();
    let restarted = Fixture::new();
    let mode = PlayMode::OfflineSinglePlayer;
    let evidence = fixture.evidence(mode);
    let selected = fixture.selection();
    let install = Some(installation(mode));
    let early = Clock {
        wall: fixture.at.wall - Duration::from_secs(1),
        monotonic: fixture.at.monotonic,
    };
    assert_eq!(
        issue(selected, mode, install, Some(&evidence), early).err(),
        Some(PlayBlocker::ClockUntrusted)
    );
    let prior = issue(selected, mode, install, Some(&evidence), fixture.after(10)).unwrap();
    assert_eq!(
        admit(
            prior,
            selected,
            install,
            &StaticPolicy(&evidence),
            Clock {
                wall: fixture.after(9).wall,
                monotonic: fixture.after(11).monotonic
            },
            || panic!("rolled-back admission")
        ),
        Err::<(), _>(PlayBlocker::ClockUntrusted)
    );
    assert_eq!(
        issue(
            restarted.selection(),
            mode,
            install,
            Some(&evidence),
            restarted.at
        )
        .err(),
        Some(PlayBlocker::EvidenceMismatch)
    );
    let denied = Selection {
        entitlement_denied: true,
        ..selected
    };
    assert_eq!(
        issue(denied, mode, install, Some(&evidence), fixture.after(20)).err(),
        Some(PlayBlocker::EntitlementDenied)
    );
}

#[test]
fn online_requires_current_entitlement_and_separate_multiplayer_scope() {
    let fixture = Fixture::new();
    let online = PlayMode::OnlineMultiplayer;
    let selected = fixture.selection();
    let install = Some(installation(online));
    let offline = fixture.evidence(PlayMode::OfflineSinglePlayer);
    assert_eq!(
        issue(selected, online, install, Some(&offline), fixture.at).err(),
        Some(PlayBlocker::EvidenceMismatch)
    );
    let foreign_scope = Installation::reviewed(
        &ActivationEvidence::fixture(INSTANCE, ACTIVATION),
        SavesEvidence::fixture(INSTANCE, true, true),
        NetworkEvidence::fixture_online(COAST, [6; 32]),
    )
    .expect("reviewed provider scope");
    assert_eq!(
        issue(
            selected,
            online,
            Some(foreign_scope),
            Some(&fixture.evidence(online)),
            fixture.at
        )
        .err(),
        Some(PlayBlocker::EvidenceMismatch)
    );
    let no_family_permission = Evidence {
        multiplayer_permitted: false,
        ..fixture.evidence(online)
    };
    assert_eq!(
        issue(
            selected,
            online,
            install,
            Some(&no_family_permission),
            fixture.at
        )
        .err(),
        Some(PlayBlocker::MultiplayerPermissionRequired)
    );
    assert_eq!(
        issue(
            Selection {
                online_verified: false,
                ..selected
            },
            online,
            install,
            Some(&fixture.evidence(online)),
            fixture.at
        )
        .err(),
        Some(PlayBlocker::AccountVerificationRequired)
    );
}

#[test]
fn synthetic_profile_and_registration_binding_mismatches_are_evidence_mismatches() {
    let fixture = Fixture::new();
    let mode = PlayMode::OfflineSinglePlayer;
    let selected = fixture.selection();
    let install = Some(installation(mode));

    let profile_mismatch_in_evidence = Evidence {
        profile: COAST,
        ..fixture.evidence(mode)
    };
    assert_eq!(
        issue(
            selected,
            mode,
            install,
            Some(&profile_mismatch_in_evidence),
            fixture.at
        )
        .err(),
        Some(PlayBlocker::EvidenceMismatch)
    );

    let profile_mismatch_in_selection = Selection {
        profile: Some(COAST),
        ..selected
    };
    assert_eq!(
        issue(
            profile_mismatch_in_selection,
            mode,
            install,
            Some(&fixture.evidence(mode)),
            fixture.at
        )
        .err(),
        Some(PlayBlocker::EvidenceMismatch)
    );

    let registration_mismatch_in_evidence = Evidence {
        registration: Uuid::from_u128(5),
        ..fixture.evidence(mode)
    };
    assert_eq!(
        issue(
            selected,
            mode,
            install,
            Some(&registration_mismatch_in_evidence),
            fixture.at
        )
        .err(),
        Some(PlayBlocker::EvidenceMismatch)
    );

    let registration_mismatch_in_selection = Selection {
        registration: Some(Uuid::from_u128(5)),
        ..selected
    };
    assert_eq!(
        issue(
            registration_mismatch_in_selection,
            mode,
            install,
            Some(&fixture.evidence(mode)),
            fixture.at
        )
        .err(),
        Some(PlayBlocker::EvidenceMismatch)
    );
}

#[test]
fn decision_exposes_policy_expiry_and_stable_installation_digest() {
    let fixture = Fixture::new();
    let mode = PlayMode::OfflineSinglePlayer;
    let evidence = fixture.evidence(mode);
    let install = installation(mode);
    let issue_with = |candidate| {
        issue(
            fixture.selection(),
            mode,
            Some(candidate),
            Some(&evidence),
            fixture.at,
        )
        .unwrap()
    };
    let decision = issue_with(install);
    assert_eq!(decision.policy_digest(), evidence.policy_digest);
    assert_eq!(decision.expires_wall(), evidence.expires_wall);
    assert_eq!(
        decision.installation_digest(),
        issue_with(install).installation_digest()
    );
    for changed in [
        reviewed_installation(INSTANCE, [8; 32]),
        reviewed_installation(Uuid::from_u128(99), ACTIVATION),
        Installation::reviewed(
            &ActivationEvidence::fixture(INSTANCE, ACTIVATION),
            SavesEvidence::fixture_with_owner(INSTANCE, 1001, true, true),
            offline_network(),
        )
        .unwrap(),
        Installation::reviewed(
            &ActivationEvidence::fixture(INSTANCE, ACTIVATION),
            SavesEvidence::fixture(INSTANCE, true, true),
            NetworkEvidence::fixture_offline([4; 32], [9; 32]),
        )
        .unwrap(),
    ] {
        assert_ne!(
            issue_with(changed).installation_digest(),
            decision.installation_digest()
        );
    }
    assert_ne!(
        digest_installation(installation(PlayMode::OnlineMultiplayer)),
        decision.installation_digest()
    );
}

#[test]
fn unavailable_policy_matches_missing_evidence_without_issuing() {
    let fixture = Fixture::new();
    for mode in [PlayMode::OfflineSinglePlayer, PlayMode::OnlineMultiplayer] {
        assert_eq!(
            UnavailablePolicy.attest(&fixture.selection(), mode).err(),
            Some(missing_evidence(fixture.selection(), mode))
        );
        let unselected = Selection {
            registration: None,
            profile: None,
            ..fixture.selection()
        };
        assert_eq!(
            UnavailablePolicy.attest(&unselected, mode).err(),
            Some(PlayBlocker::RegistrationRequired)
        );
    }
}

#[test]
fn fixture_policy_issues_evidence_bound_to_the_selection() {
    let fixture = Fixture::new();
    let evidence = FixturePolicy
        .attest(&fixture.selection(), PlayMode::OfflineSinglePlayer)
        .unwrap();
    assert_eq!(evidence.profile, FOREST);
    assert_eq!(evidence.registration, API);
    assert_eq!(evidence.mode, PlayMode::OfflineSinglePlayer);
    assert!(evidence
        .issuer_session
        .ptr_eq(&Arc::downgrade(&fixture.owner)));
    assert!(evidence.expires_wall > evidence.observed.wall);
}

#[test]
fn decision_taken_before_a_refresh_cannot_start_after_it() {
    let fixture = Fixture::new();
    let mode = PlayMode::OfflineSinglePlayer;
    let evidence = fixture.evidence(mode);
    let install = Some(installation(mode));
    let selected = fixture.selection();
    let prior = issue(selected, mode, install, Some(&evidence), fixture.at).unwrap();
    let refreshed = Selection {
        revision: selected.revision + 1,
        ..selected
    };
    let started = Cell::new(false);
    assert_eq!(
        admit(
            prior,
            refreshed,
            install,
            &StaticPolicy(&evidence),
            fixture.after(1),
            || started.set(true)
        ),
        Err(PlayBlocker::LaunchStateChanged)
    );
    assert!(!started.get());
}

#[test]
fn reviewed_saves_evidence_only_carries_positive_observations() {
    let saves = SavesEvidence::fixture_with_owner(INSTANCE, 1000, true, true);
    assert_eq!(saves.instance(), INSTANCE);
    assert_eq!(saves.owner(), 1000);
    assert!(saves.not_symlink());
    assert!(saves.writable());
    assert!(saves.is_positive());

    for (not_symlink, writable) in [(false, true), (true, false), (false, false)] {
        let unusable = SavesEvidence::fixture(INSTANCE, not_symlink, writable);
        assert!(!unusable.is_positive());
        assert_eq!(
            Installation::reviewed(
                &ActivationEvidence::fixture(INSTANCE, ACTIVATION),
                unusable,
                offline_network()
            )
            .err(),
            Some(PlayBlocker::PrivateSavesRequired)
        );
    }

    assert_eq!(
        Installation::reviewed(
            &ActivationEvidence::fixture(INSTANCE, ACTIVATION),
            SavesEvidence::fixture(Uuid::from_u128(99), true, true),
            offline_network()
        )
        .err(),
        Some(PlayBlocker::EvidenceMismatch)
    );
}

#[test]
fn reviewed_network_evidence_only_carries_positive_observations() {
    let offline = offline_network();
    assert!(offline.is_positive());
    assert!(offline.is_egress_denied());
    assert_eq!(offline.boundary_digest(), Some([4; 32]));
    assert_eq!(offline.probe_digest(), Some([5; 32]));
    assert_eq!(offline.scoped_registration(), None);
    assert_eq!(offline.scope_digest(), None);

    let online = online_network();
    assert!(online.is_positive());
    assert!(!online.is_egress_denied());
    assert_eq!(online.boundary_digest(), None);
    assert_eq!(online.probe_digest(), None);
    assert_eq!(online.scoped_registration(), Some(API));
    assert_eq!(online.scope_digest(), Some([6; 32]));

    for observation in [
        NetworkObservation::Unverified,
        NetworkObservation::EgressDenied {
            boundary: [0; 32],
            probe_digest: [5; 32],
        },
        NetworkObservation::EgressDenied {
            boundary: [4; 32],
            probe_digest: [0; 32],
        },
        NetworkObservation::ProviderScoped {
            registration: Uuid::nil(),
            scope_digest: [6; 32],
        },
        NetworkObservation::ProviderScoped {
            registration: API,
            scope_digest: [0; 32],
        },
    ] {
        assert_eq!(
            NetworkEvidence::review(observation).err(),
            Some(PlayBlocker::IsolationRequired)
        );
    }

    // Both positive kinds reach the grant, and offline evidence cannot
    // authorize online play.
    let activation = ActivationEvidence::fixture(INSTANCE, ACTIVATION);
    assert!(Installation::reviewed(
        &activation,
        SavesEvidence::fixture(INSTANCE, true, true),
        offline,
    )
    .is_ok());
    assert!(Installation::reviewed(
        &activation,
        SavesEvidence::fixture(INSTANCE, true, true),
        online,
    )
    .is_ok());
    let fixture = Fixture::new();
    assert_eq!(
        issue(
            fixture.selection(),
            PlayMode::OnlineMultiplayer,
            Some(installation(PlayMode::OfflineSinglePlayer)),
            Some(&fixture.evidence(PlayMode::OnlineMultiplayer)),
            fixture.at,
        )
        .err(),
        Some(PlayBlocker::IsolationRequired)
    );
}

/// Source-level guard: a future caller must not reintroduce a struct literal
/// that bypasses [`Installation::reviewed`] or the sealed evidence constructors.
/// Type positions and the definition module are not literals.
#[test]
fn only_the_reviewed_constructor_builds_a_grant() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let definitions = workspace
        .join("crates")
        .join("account")
        .join("src")
        .join("play.rs");
    let mut offenders = Vec::new();
    scan_for_grant_literals(&workspace.join("crates"), &definitions, &mut offenders);
    assert!(
        offenders.is_empty(),
        "sealed grant/evidence literals bypass their reviewed constructors: {offenders:?}"
    );
}

fn scan_for_grant_literals(directory: &Path, definitions: &Path, offenders: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_for_grant_literals(&path, definitions, offenders);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            let Ok(source) = std::fs::read_to_string(&path) else {
                continue;
            };
            let in_definitions = path.ends_with(definitions);
            for needle in [
                concat!("Installation", " {"),
                concat!("SavesEvidence", " {"),
                concat!("NetworkEvidence", " {"),
            ] {
                if has_sealed_literal(&source, needle, in_definitions) {
                    offenders.push(format!("{}: {needle}", path.display()));
                }
            }
        }
    }
}

fn has_sealed_literal(source: &str, needle: &str, in_definitions: bool) -> bool {
    source.match_indices(needle).any(|(at, _)| {
        let before = source[..at].trim_end();
        if in_definitions {
            // Only the `struct`/`impl` headers that define the sealed type.
            !before.ends_with("struct") && !before.ends_with("impl")
        } else {
            // A return type is an annotation, not a literal.
            !before.ends_with("->")
        }
    })
}
