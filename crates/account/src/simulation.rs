// SPDX-License-Identifier: MPL-2.0
//! Deterministic, in-process provider for the developer account workflow.
//!
//! This module is compiled only with the non-default `dev-simulation` feature.
//! It implements the same transport contract as the production HTTP client so
//! the ordinary device flow, entitlement exchange and `Accounts` lifecycle run
//! unchanged. It never opens a browser, contacts a provider or reads a real
//! credential store.

use crate::{
    transport::{Request, Response, Transport},
    AccountError,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use uuid::Uuid;
use zeroize::Zeroizing;

/// A fixed public client identifier used only by the developer simulation.
pub const CLIENT_ID: Uuid = Uuid::from_u128(0x5eed_1120_0000_4000_8000_0000_0000_0001);

/// Provenance marker for disposable account simulation fixtures.
pub const ROOT_MARKER_FILE: &str = "dev-account-simulation.json";
pub const ROOT_MARKER_KIND: &str = "carbon-desktop-dev-account-simulation";
pub const ROOT_MARKER_VERSION: u32 = 1;
const ROOT_MARKER_LIMIT: u64 = 16 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RootMarker {
    version: u32,
    kind: String,
    client_id: Uuid,
}

fn marker_is_linked(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    metadata.is_symlink()
}

fn read_root_marker(root: &Path) -> Result<RootMarker, ()> {
    let path = root.join(ROOT_MARKER_FILE);
    let metadata = fs::symlink_metadata(&path).map_err(|_| ())?;
    if marker_is_linked(&metadata) || !metadata.is_file() || metadata.len() > ROOT_MARKER_LIMIT {
        return Err(());
    }
    let bytes = fs::read(&path).map_err(|_| ())?;
    if bytes.len() as u64 > ROOT_MARKER_LIMIT {
        return Err(());
    }
    let marker: RootMarker = serde_json::from_slice(&bytes).map_err(|_| ())?;
    if marker.version != ROOT_MARKER_VERSION
        || marker.kind != ROOT_MARKER_KIND
        || marker.client_id != CLIENT_ID
    {
        return Err(());
    }
    Ok(marker)
}

/// Whether a directory already carries this simulation's provenance marker.
pub fn root_is_marked(root: &Path) -> bool {
    read_root_marker(root).is_ok()
}

/// Write or validate the marker for a guarded simulation account root.
/// Callers still own the decision to use the developer feature.
pub fn mark_root(root: &Path) -> Result<(), String> {
    match read_root_marker(root) {
        Ok(_) => Ok(()),
        Err(()) => {
            let marker = RootMarker {
                version: ROOT_MARKER_VERSION,
                kind: ROOT_MARKER_KIND.to_owned(),
                client_id: CLIENT_ID,
            };
            let bytes = serde_json::to_vec_pretty(&marker)
                .map_err(|_| "The developer account marker could not be serialized.".to_owned())?;
            let path = root.join(ROOT_MARKER_FILE);
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(|_| {
                    "The developer account marker exists but is unreadable or unsupported."
                        .to_owned()
                })?;
            file.write_all(&bytes)
                .and_then(|()| file.sync_all())
                .map_err(|_| "The developer account marker could not be written.".to_owned())
        }
    }
}

const DEVICE_LOGIN_URI: &str = "https://www.microsoft.com/devicelogin";
const TOKEN_LIFETIME: u64 = 3600;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Persona {
    Forest,
    Coast,
}

impl Persona {
    pub const ALL: [Self; 2] = [Self::Forest, Self::Coast];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Forest => "Forest",
            Self::Coast => "Coast",
        }
    }

    pub const fn profile_id(self) -> Uuid {
        match self {
            Self::Forest => Uuid::from_u128(0x1111_1111_1111_4111_8111_1111_1111_1111),
            Self::Coast => Uuid::from_u128(0x2222_2222_2222_4222_8222_2222_2222_2222),
        }
    }

    pub fn from_profile_id(id: Uuid) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|persona| persona.profile_id() == id)
    }

    const fn key(self) -> &'static str {
        match self {
            Self::Forest => "forest",
            Self::Coast => "coast",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        match key {
            "forest" => Some(Self::Forest),
            "coast" => Some(Self::Coast),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntitlementState {
    Granted,
    Denied,
    Revoked,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SimulationPhase {
    Idle,
    AwaitingApproval,
    Approved,
    Declined,
    Expired,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PendingOutcome {
    AwaitingApproval,
    Approved,
    Declined,
    Expired,
}

struct Pending {
    persona: Persona,
    sequence: u64,
    device_code: String,
    outcome: PendingOutcome,
}

struct State {
    next: Persona,
    pending: Option<Pending>,
    sequence: u64,
    entitlements: BTreeMap<Persona, EntitlementState>,
    removal_failure: bool,
}

impl State {
    fn new() -> Self {
        Self {
            next: Persona::Forest,
            pending: None,
            sequence: 0,
            entitlements: Persona::ALL
                .into_iter()
                .map(|persona| (persona, EntitlementState::Granted))
                .collect(),
            removal_failure: false,
        }
    }

    fn entitlement(&self, persona: Persona) -> EntitlementState {
        self.entitlements
            .get(&persona)
            .copied()
            .unwrap_or(EntitlementState::Granted)
    }
}

/// Shared developer controls for the in-process provider.
#[derive(Clone)]
pub struct Simulation {
    state: Arc<Mutex<State>>,
}

impl Default for Simulation {
    fn default() -> Self {
        Self::new()
    }
}

impl Simulation {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(State::new())),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    pub fn next_persona(&self) -> Persona {
        self.state().next
    }

    pub fn set_next_persona(&self, persona: Persona) {
        self.state().next = persona;
    }

    pub fn phase(&self) -> SimulationPhase {
        let state = self.state();
        let Some(pending) = state.pending.as_ref() else {
            return SimulationPhase::Idle;
        };
        match pending.outcome {
            PendingOutcome::AwaitingApproval => SimulationPhase::AwaitingApproval,
            PendingOutcome::Approved => SimulationPhase::Approved,
            PendingOutcome::Declined => SimulationPhase::Declined,
            PendingOutcome::Expired => SimulationPhase::Expired,
        }
    }

    pub fn pending_persona(&self) -> Option<Persona> {
        self.state().pending.as_ref().map(|pending| pending.persona)
    }

    pub fn approve(&self) -> bool {
        self.finish_pending(PendingOutcome::Approved)
    }

    pub fn decline(&self) -> bool {
        self.finish_pending(PendingOutcome::Declined)
    }

    pub fn expire(&self) -> bool {
        self.finish_pending(PendingOutcome::Expired)
    }

    fn finish_pending(&self, outcome: PendingOutcome) -> bool {
        let mut state = self.state();
        let Some(pending) = state.pending.as_mut() else {
            return false;
        };
        if pending.outcome != PendingOutcome::AwaitingApproval {
            return false;
        }
        pending.outcome = outcome;
        true
    }

    pub fn entitlement(&self, persona: Persona) -> EntitlementState {
        self.state().entitlement(persona)
    }

    pub fn set_entitlement(&self, persona: Persona, entitlement: EntitlementState) {
        self.state().entitlements.insert(persona, entitlement);
    }

    /// Make the next account removal report the ordinary secure-storage failure.
    /// The armed failure is consumed once, before any synthetic credential is
    /// touched, so the subsequent retry follows the successful removal path.
    pub fn fail_next_removal(&self) {
        self.state().removal_failure = true;
    }

    /// Consume a pending simulated removal failure. The account service calls
    /// this only for the simulated backend.
    pub fn take_removal_failure(&self) -> bool {
        let mut state = self.state();
        std::mem::take(&mut state.removal_failure)
    }

    pub fn reset(&self) {
        *self.state() = State::new();
    }

    /// Drop an outstanding challenge when the account service cancels it.
    pub fn cancel_pending(&self) -> bool {
        self.state().pending.take().is_some()
    }

    pub(crate) fn transport(&self) -> impl Transport + 'static {
        SimulatedTransport {
            simulation: self.clone(),
        }
    }
}

struct SimulatedTransport {
    simulation: Simulation,
}

impl SimulatedTransport {
    fn reply(status: u16, body: serde_json::Value) -> Response {
        Response {
            status,
            body: Zeroizing::new(serde_json::to_vec(&body).expect("simulation reply serializes")),
            retry_after: None,
        }
    }

    fn oauth_fault(error: &str) -> Response {
        Self::reply(400, json!({ "error": error }))
    }
}

impl Transport for SimulatedTransport {
    fn send(&self, request: Request<'_>, timeout: Duration) -> Result<Response, AccountError> {
        if timeout.is_zero() {
            return Err(AccountError::TemporarilyUnavailable);
        }
        let mut state = self.simulation.state();
        Ok(match request {
            Request::Device(client_id) => {
                if client_id != CLIENT_ID {
                    return Ok(Self::oauth_fault("invalid_client"));
                }
                state.sequence = state.sequence.saturating_add(1);
                let sequence = state.sequence;
                let persona = state.next;
                let device_code = format!("sim-device-{sequence}");
                let user_code = format!("TEST-{sequence:04}");
                state.pending = Some(Pending {
                    persona,
                    sequence,
                    device_code: device_code.clone(),
                    outcome: PendingOutcome::AwaitingApproval,
                });
                Self::reply(
                    200,
                    json!({
                        "device_code": device_code,
                        "user_code": user_code,
                        "verification_uri": DEVICE_LOGIN_URI,
                        "expires_in": 900,
                        "interval": 1,
                    }),
                )
            }
            Request::Poll(client_id, device_code) => {
                if client_id != CLIENT_ID {
                    return Ok(Self::oauth_fault("invalid_client"));
                }
                let Some(pending) = state
                    .pending
                    .as_ref()
                    .filter(|pending| pending.device_code == device_code)
                else {
                    return Ok(Self::oauth_fault("expired_token"));
                };
                match pending.outcome {
                    PendingOutcome::AwaitingApproval => Self::oauth_fault("authorization_pending"),
                    PendingOutcome::Declined => Self::oauth_fault("access_denied"),
                    PendingOutcome::Expired => Self::oauth_fault("expired_token"),
                    PendingOutcome::Approved => {
                        let persona = pending.persona;
                        let sequence = pending.sequence;
                        Self::reply(
                            200,
                            json!({
                                "access_token": access_token(persona, sequence),
                                "refresh_token": refresh_token(persona, sequence),
                                "token_type": "Bearer",
                                "expires_in": TOKEN_LIFETIME,
                            }),
                        )
                    }
                }
            }
            Request::Refresh(client_id, token) => {
                if client_id != CLIENT_ID {
                    return Ok(Self::oauth_fault("invalid_client"));
                }
                let Some(persona) = persona_from_token(token, "sim-refresh-") else {
                    return Ok(Self::oauth_fault("invalid_grant"));
                };
                if state.entitlement(persona) == EntitlementState::Revoked {
                    return Ok(Self::oauth_fault("invalid_grant"));
                }
                state.sequence = state.sequence.saturating_add(1);
                let sequence = state.sequence;
                Self::reply(
                    200,
                    json!({
                        "access_token": access_token(persona, sequence),
                        "refresh_token": refresh_token(persona, sequence),
                        "token_type": "Bearer",
                        "expires_in": TOKEN_LIFETIME,
                    }),
                )
            }
            Request::XboxUser(token) => {
                let Some(persona) = persona_from_token(token, "sim-msa-") else {
                    return Ok(Self::reply(401, json!({ "XErr": 2148916233u64 })));
                };
                Self::reply(
                    200,
                    json!({
                        "Token": xbox_token(persona),
                        "DisplayClaims": { "xui": [{ "uhs": "1001" }] },
                    }),
                )
            }
            Request::XboxTitle(token) => {
                let Some(persona) = persona_from_token(token, "sim-xbox-") else {
                    return Ok(Self::reply(401, json!({ "XErr": 2148916233u64 })));
                };
                Self::reply(
                    200,
                    json!({
                        "Token": xsts_token(persona),
                        "DisplayClaims": { "xui": [{ "uhs": "1001" }] },
                    }),
                )
            }
            Request::Minecraft(hash, token) => {
                let Some(persona) = persona_from_token(token, "sim-xsts-") else {
                    return Ok(Self::reply(401, json!({ "error": "invalid_token" })));
                };
                if hash != "1001" {
                    return Ok(Self::reply(400, json!({ "error": "invalid_token" })));
                }
                Self::reply(
                    200,
                    json!({
                        "access_token": game_token(persona),
                        "token_type": "Bearer",
                        "expires_in": TOKEN_LIFETIME,
                    }),
                )
            }
            Request::Entitlements(token) => {
                let Some(persona) = persona_from_token(token, "sim-game-") else {
                    return Ok(Self::reply(401, json!({ "error": "invalid_token" })));
                };
                let items = if state.entitlement(persona) == EntitlementState::Granted {
                    json!([{ "name": "game_minecraft" }])
                } else {
                    json!([])
                };
                Self::reply(200, json!({ "items": items }))
            }
            Request::Profile(token) => {
                let Some(persona) = persona_from_token(token, "sim-game-") else {
                    return Ok(Self::reply(401, json!({ "error": "invalid_token" })));
                };
                Self::reply(
                    200,
                    json!({
                        "id": persona.profile_id(),
                        "name": persona.name(),
                    }),
                )
            }
        })
    }
}

fn access_token(persona: Persona, sequence: u64) -> String {
    format!("sim-msa-{}-{sequence}", persona.key())
}

fn refresh_token(persona: Persona, sequence: u64) -> String {
    format!("sim-refresh-{}-{sequence}", persona.key())
}

fn xbox_token(persona: Persona) -> String {
    format!("sim-xbox-{}", persona.key())
}

fn xsts_token(persona: Persona) -> String {
    format!("sim-xsts-{}", persona.key())
}

fn game_token(persona: Persona) -> String {
    format!("sim-game-{}", persona.key())
}

fn persona_from_token(token: &str, prefix: &str) -> Option<Persona> {
    let key = token.strip_prefix(prefix)?.split('-').next()?;
    Persona::from_key(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AuthenticatedAccount, DeviceClient, DevicePoll};

    fn client_for(simulation: &Simulation) -> DeviceClient {
        DeviceClient::with_transport(CLIENT_ID, simulation.transport()).expect("simulation client")
    }

    fn begin(client: &DeviceClient) -> crate::DeviceLogin {
        client.begin(|| false).expect("simulated challenge")
    }

    fn authenticate(simulation: &Simulation) -> AuthenticatedAccount {
        let client = client_for(simulation);
        let mut login = begin(&client);
        assert!(simulation.approve());
        login.poll_now();
        match client.poll(&mut login, || false).expect("simulated poll") {
            DevicePoll::Authenticated(account) => account,
            DevicePoll::Pending { .. } => panic!("approved simulation is still pending"),
        }
    }

    fn authenticate_persona(simulation: &Simulation) -> Result<AuthenticatedAccount, AccountError> {
        let client = client_for(simulation);
        let mut login = begin(&client);
        assert!(simulation.approve());
        login.poll_now();
        client.poll(&mut login, || false).map(|poll| match poll {
            DevicePoll::Authenticated(account) => account,
            DevicePoll::Pending { .. } => panic!("approved simulation is still pending"),
        })
    }

    fn error_code(response: &Response) -> String {
        let body: serde_json::Value =
            serde_json::from_slice(&response.body).expect("simulation replies are JSON");
        body["error"]
            .as_str()
            .expect("simulation fault has a code")
            .to_owned()
    }

    #[test]
    fn personas_are_fixed_synthetic_test_identities() {
        assert_eq!(Persona::Forest.name(), "Forest");
        assert_eq!(Persona::Coast.name(), "Coast");
        assert_ne!(Persona::Forest.profile_id(), Persona::Coast.profile_id());
        assert_eq!(
            Persona::from_profile_id(Persona::Forest.profile_id()),
            Some(Persona::Forest)
        );
        assert!(Persona::ALL.iter().all(|persona| {
            persona.name().len() <= 16
                && persona
                    .name()
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        }));
    }

    #[test]
    fn the_challenge_stays_pending_until_the_developer_approves_it() {
        let simulation = Simulation::new();
        let client = client_for(&simulation);
        let mut login = begin(&client);
        let challenge = login.challenge();
        assert_eq!(challenge.verification_uri, DEVICE_LOGIN_URI);
        assert!(challenge.user_code.starts_with("TEST-"));
        assert_eq!(simulation.phase(), SimulationPhase::AwaitingApproval);
        assert_eq!(simulation.pending_persona(), Some(Persona::Forest));

        login.poll_now();
        assert!(matches!(
            client.poll(&mut login, || false).expect("pending poll"),
            DevicePoll::Pending { .. }
        ));
        assert!(simulation.approve());
        assert!(!simulation.approve(), "approval is one-shot");
        login.poll_now();
        let DevicePoll::Authenticated(account) =
            client.poll(&mut login, || false).expect("approved poll")
        else {
            panic!("approved simulation stays pending");
        };
        assert_eq!(account.profile().id, Persona::Forest.profile_id());
        assert_eq!(account.profile().name, "Forest");
        assert!(account.refresh_token().is_some());
    }

    #[test]
    fn decline_and_expiry_are_distinct_terminal_outcomes() {
        let simulation = Simulation::new();
        let client = client_for(&simulation);

        let mut login = begin(&client);
        assert!(simulation.decline());
        assert_eq!(simulation.phase(), SimulationPhase::Declined);
        login.poll_now();
        assert_eq!(
            client.poll(&mut login, || false).map(|_| ()),
            Err(AccountError::Declined)
        );

        let mut login = begin(&client);
        assert!(simulation.expire());
        assert_eq!(simulation.phase(), SimulationPhase::Expired);
        login.poll_now();
        assert_eq!(
            client.poll(&mut login, || false).map(|_| ()),
            Err(AccountError::Expired)
        );
    }

    #[test]
    fn two_personas_sign_in_independently() {
        let simulation = Simulation::new();
        let forest = authenticate(&simulation);
        assert_eq!(forest.profile().name, "Forest");

        simulation.set_next_persona(Persona::Coast);
        let coast = authenticate(&simulation);
        assert_eq!(coast.profile().id, Persona::Coast.profile_id());
        assert_eq!(coast.profile().name, "Coast");
        assert_ne!(forest.profile().id, coast.profile().id);
    }

    #[test]
    fn a_removal_failure_is_armed_once_and_cleared_by_reset() {
        let simulation = Simulation::new();
        assert!(!simulation.take_removal_failure());
        simulation.fail_next_removal();
        assert!(simulation.take_removal_failure());
        assert!(
            !simulation.take_removal_failure(),
            "the simulated failure is consumed by the first removal"
        );

        simulation.fail_next_removal();
        simulation.reset();
        assert!(
            !simulation.take_removal_failure(),
            "reset restores the default successful removal"
        );
    }

    #[test]
    fn entitlement_denial_and_revocation_keep_their_typed_errors() {
        let simulation = Simulation::new();
        simulation.set_entitlement(Persona::Forest, EntitlementState::Denied);
        let client = client_for(&simulation);
        let mut login = begin(&client);
        assert!(simulation.approve());
        login.poll_now();
        assert_eq!(
            client.poll(&mut login, || false).map(|_| ()),
            Err(AccountError::NotEntitled)
        );

        simulation.set_entitlement(Persona::Forest, EntitlementState::Granted);
        let account = authenticate(&simulation);
        let token = account.refresh_token().expect("refresh token").to_owned();
        simulation.set_entitlement(Persona::Forest, EntitlementState::Revoked);
        assert_eq!(
            client_for(&simulation)
                .refresh(&token, || false)
                .map(|_| ()),
            Err(AccountError::RefreshRejected)
        );
    }

    #[test]
    fn persona_boundaries_are_synthetic_and_disjoint() {
        assert!(!CLIENT_ID.is_nil());
        assert_eq!(CLIENT_ID.get_version_num(), 4);
        assert_eq!(CLIENT_ID.get_variant(), uuid::Variant::RFC4122);
        assert!(Persona::ALL.iter().all(|persona| {
            let profile = persona.profile_id();
            !profile.is_nil()
                && profile.get_version_num() == 4
                && profile.get_variant() == uuid::Variant::RFC4122
                && profile != CLIENT_ID
        }));

        for persona in Persona::ALL {
            assert_eq!(
                Persona::from_profile_id(persona.profile_id()),
                Some(persona)
            );
            assert_eq!(Persona::from_key(persona.key()), Some(persona));
            assert_eq!(
                persona_from_token(&refresh_token(persona, 7), "sim-refresh-"),
                Some(persona)
            );
        }
        assert_eq!(Persona::from_profile_id(Uuid::nil()), None);
        assert_eq!(Persona::from_profile_id(CLIENT_ID), None);
        assert_eq!(Persona::from_key("unknown"), None);

        assert_ne!(
            access_token(Persona::Forest, 1),
            access_token(Persona::Coast, 1)
        );
        assert_ne!(
            refresh_token(Persona::Forest, 1),
            refresh_token(Persona::Coast, 1)
        );
        assert_ne!(xbox_token(Persona::Forest), xbox_token(Persona::Coast));
        assert_ne!(xsts_token(Persona::Forest), xsts_token(Persona::Coast));
        assert_ne!(game_token(Persona::Forest), game_token(Persona::Coast));

        // A synthetic token from one credential family cannot stand in for another.
        assert_eq!(
            persona_from_token(&access_token(Persona::Forest, 1), "sim-refresh-"),
            None
        );
        assert_eq!(
            persona_from_token("opaque-real-token", "sim-refresh-"),
            None
        );
    }

    #[test]
    fn an_outstanding_challenge_keeps_the_persona_that_started_it() {
        let simulation = Simulation::new();
        let client = client_for(&simulation);
        let mut login = begin(&client);
        assert_eq!(login.challenge().user_code, "TEST-0001");
        assert_eq!(simulation.pending_persona(), Some(Persona::Forest));

        // Changing the next selection does not retarget the challenge already in flight.
        simulation.set_next_persona(Persona::Coast);
        assert_eq!(simulation.next_persona(), Persona::Coast);
        assert_eq!(simulation.pending_persona(), Some(Persona::Forest));
        assert_eq!(simulation.phase(), SimulationPhase::AwaitingApproval);

        assert!(simulation.approve());
        login.poll_now();
        let DevicePoll::Authenticated(account) = client
            .poll(&mut login, || false)
            .expect("approved simulation poll")
        else {
            panic!("approved challenge stayed pending");
        };
        assert_eq!(account.profile().id, Persona::Forest.profile_id());
        assert_eq!(account.profile().name, "Forest");
        assert!(account
            .refresh_token()
            .expect("refresh token")
            .starts_with("sim-refresh-forest-"));
        assert_eq!(
            simulation.next_persona(),
            Persona::Coast,
            "pending sign-in must not consume the next-selection change"
        );
    }

    #[test]
    fn a_new_challenge_expires_the_previous_one_without_cross_authenticating() {
        let simulation = Simulation::new();
        let client = client_for(&simulation);

        let mut first = begin(&client);
        simulation.set_next_persona(Persona::Coast);
        let mut second = begin(&client);
        assert_eq!(first.challenge().user_code, "TEST-0001");
        assert_eq!(second.challenge().user_code, "TEST-0002");
        assert_eq!(simulation.pending_persona(), Some(Persona::Coast));

        first.poll_now();
        assert_eq!(
            client.poll(&mut first, || false).map(|_| ()),
            Err(AccountError::Expired),
            "the replaced challenge must not adopt the newer persona"
        );

        assert!(simulation.approve());
        second.poll_now();
        let DevicePoll::Authenticated(account) = client
            .poll(&mut second, || false)
            .expect("approved simulation poll")
        else {
            panic!("second challenge stayed pending");
        };
        assert_eq!(account.profile().id, Persona::Coast.profile_id());

        assert_eq!(
            client.poll(&mut second, || false).map(|_| ()),
            Err(AccountError::Finished),
            "an authenticated challenge is single use"
        );
    }

    #[test]
    fn terminal_decisions_are_one_shot_and_shared_between_clones() {
        let simulation = Simulation::new();
        assert_eq!(simulation.phase(), SimulationPhase::Idle);
        assert!(!simulation.approve());
        assert!(!simulation.decline());
        assert!(!simulation.expire());
        assert!(!simulation.cancel_pending());

        let client = client_for(&simulation);
        let mut login = begin(&client);
        let shared = simulation.clone();
        assert!(shared.approve());
        assert!(!simulation.approve(), "approval is one shot");
        assert!(
            !simulation.decline(),
            "a decided challenge cannot change outcome"
        );
        assert!(!simulation.expire());
        assert_eq!(simulation.phase(), SimulationPhase::Approved);

        login.poll_now();
        assert!(client.poll(&mut login, || false).is_ok());
        assert!(simulation.cancel_pending());
        assert_eq!(simulation.phase(), SimulationPhase::Idle);
        assert_eq!(simulation.pending_persona(), None);
        assert!(!simulation.cancel_pending());

        let mut declined = begin(&client);
        assert!(simulation.decline());
        assert!(!simulation.approve());
        assert_eq!(simulation.phase(), SimulationPhase::Declined);
        declined.poll_now();
        assert_eq!(
            client.poll(&mut declined, || false).map(|_| ()),
            Err(AccountError::Declined)
        );

        let mut expired = begin(&client);
        assert!(simulation.expire());
        assert!(!simulation.approve());
        assert_eq!(simulation.phase(), SimulationPhase::Expired);
        expired.poll_now();
        assert_eq!(
            client.poll(&mut expired, || false).map(|_| ()),
            Err(AccountError::Expired)
        );
    }

    #[test]
    fn cancel_drops_the_challenge_and_a_new_one_recovers() {
        let simulation = Simulation::new();
        let client = client_for(&simulation);
        let mut cancelled = begin(&client);
        assert_eq!(simulation.phase(), SimulationPhase::AwaitingApproval);
        assert!(simulation.cancel_pending());
        assert_eq!(simulation.phase(), SimulationPhase::Idle);
        assert_eq!(simulation.pending_persona(), None);

        cancelled.poll_now();
        assert_eq!(
            client.poll(&mut cancelled, || false).map(|_| ()),
            Err(AccountError::Expired),
            "a cancelled challenge can no longer authenticate"
        );

        let mut aborted = begin(&client);
        aborted.poll_now();
        assert_eq!(
            client.poll(&mut aborted, || true).map(|_| ()),
            Err(AccountError::Cancelled)
        );
        assert_eq!(
            simulation.pending_persona(),
            Some(Persona::Forest),
            "the account service clears provider state separately from client cancellation"
        );
        assert!(simulation.cancel_pending());

        let recovered = authenticate(&simulation);
        assert_eq!(recovered.profile().name, "Forest");
    }

    #[test]
    fn entitlement_controls_are_scoped_to_one_persona() {
        let simulation = Simulation::new();
        simulation.set_entitlement(Persona::Coast, EntitlementState::Denied);
        assert_eq!(
            simulation.entitlement(Persona::Forest),
            EntitlementState::Granted
        );
        assert_eq!(
            simulation.entitlement(Persona::Coast),
            EntitlementState::Denied
        );

        let forest = authenticate(&simulation);
        simulation.set_next_persona(Persona::Coast);
        assert_eq!(
            authenticate_persona(&simulation).map(|_| ()),
            Err(AccountError::NotEntitled),
            "a denied persona must fail even while the other persona is granted"
        );

        simulation.set_entitlement(Persona::Coast, EntitlementState::Granted);
        let coast = authenticate(&simulation);
        assert_eq!(coast.profile().id, Persona::Coast.profile_id());

        simulation.set_entitlement(Persona::Coast, EntitlementState::Revoked);
        let coast_token = coast.refresh_token().expect("coast refresh").to_owned();
        let forest_token = forest.refresh_token().expect("forest refresh").to_owned();
        assert_eq!(
            client_for(&simulation)
                .refresh(&coast_token, || false)
                .map(|_| ()),
            Err(AccountError::RefreshRejected)
        );
        let rotated = client_for(&simulation)
            .refresh(&forest_token, || false)
            .expect("forest refresh");
        assert_eq!(rotated.profile().id, Persona::Forest.profile_id());
        assert_ne!(
            rotated.refresh_token().expect("rotated token"),
            forest_token
        );

        simulation.reset();
        for persona in Persona::ALL {
            assert_eq!(simulation.entitlement(persona), EntitlementState::Granted);
        }
        assert_eq!(simulation.next_persona(), Persona::Forest);
        assert_eq!(simulation.phase(), SimulationPhase::Idle);
    }

    #[test]
    fn refresh_rotation_stays_within_one_persona() {
        let simulation = Simulation::new();
        let forest = authenticate(&simulation);
        simulation.set_next_persona(Persona::Coast);
        let coast = authenticate(&simulation);

        let forest_token = forest.refresh_token().expect("forest refresh").to_owned();
        let coast_token = coast.refresh_token().expect("coast refresh").to_owned();
        assert!(forest_token.starts_with("sim-refresh-forest-"));
        assert!(coast_token.starts_with("sim-refresh-coast-"));
        assert_ne!(forest_token, coast_token);

        let rotated_forest = client_for(&simulation)
            .refresh(&forest_token, || false)
            .expect("forest refresh");
        assert_eq!(rotated_forest.profile().id, Persona::Forest.profile_id());
        let next_forest = rotated_forest
            .refresh_token()
            .expect("rotated forest token");
        assert_ne!(next_forest, forest_token);
        assert!(next_forest.starts_with("sim-refresh-forest-"));

        let rotated_coast = client_for(&simulation)
            .refresh(&coast_token, || false)
            .expect("coast refresh");
        assert_eq!(rotated_coast.profile().id, Persona::Coast.profile_id());
        assert_ne!(
            rotated_coast.refresh_token().expect("rotated coast token"),
            coast_token
        );
    }

    #[test]
    fn transport_refuses_foreign_registrations_and_token_shapes() {
        let simulation = Simulation::new();
        let transport = simulation.transport();
        let timeout = Duration::from_secs(1);
        let foreign = Uuid::from_u128(0xdead_beef);

        let device = transport
            .send(Request::Device(foreign), timeout)
            .expect("simulation reply");
        assert_eq!(device.status, 400);
        assert_eq!(error_code(&device), "invalid_client");
        assert_eq!(
            simulation.phase(),
            SimulationPhase::Idle,
            "a foreign registration cannot create a challenge"
        );

        let poll = transport
            .send(Request::Poll(foreign, "sim-device-1"), timeout)
            .expect("simulation reply");
        assert_eq!(poll.status, 400);
        assert_eq!(error_code(&poll), "invalid_client");
        let refresh = transport
            .send(Request::Refresh(foreign, "sim-refresh-forest-1"), timeout)
            .expect("simulation reply");
        assert_eq!(refresh.status, 400);
        assert_eq!(error_code(&refresh), "invalid_client");

        let foreign_token = transport
            .send(Request::Refresh(CLIENT_ID, "opaque-real-token"), timeout)
            .expect("simulation reply");
        assert_eq!(foreign_token.status, 400);
        assert_eq!(error_code(&foreign_token), "invalid_grant");
        let unknown_persona = transport
            .send(
                Request::Refresh(CLIENT_ID, "sim-refresh-unknown-1"),
                timeout,
            )
            .expect("simulation reply");
        assert_eq!(unknown_persona.status, 400);
        assert_eq!(error_code(&unknown_persona), "invalid_grant");

        for foreign in ["opaque-real-bearer", "sim-game-unknown"] {
            let entitlements = transport
                .send(Request::Entitlements(foreign), timeout)
                .expect("simulation reply");
            assert_eq!(entitlements.status, 401);
            let profile = transport
                .send(Request::Profile(foreign), timeout)
                .expect("simulation reply");
            assert_eq!(profile.status, 401);
        }
        let xbox = transport
            .send(Request::XboxUser("opaque-real-msa"), timeout)
            .expect("simulation reply");
        assert_eq!(xbox.status, 401);

        let title = transport
            .send(Request::XboxTitle("sim-xbox-forest"), timeout)
            .expect("simulation reply");
        assert_eq!(title.status, 200);
        let title_body: serde_json::Value =
            serde_json::from_slice(&title.body).expect("title reply");
        assert_eq!(title_body["Token"], "sim-xsts-forest");

        let minecraft = transport
            .send(Request::Minecraft("1001", "sim-xsts-coast"), timeout)
            .expect("simulation reply");
        assert_eq!(minecraft.status, 200);
        let wrong_hash = transport
            .send(Request::Minecraft("1002", "sim-xsts-coast"), timeout)
            .expect("simulation reply");
        assert_eq!(wrong_hash.status, 400);

        let grants = transport
            .send(Request::Entitlements("sim-game-forest"), timeout)
            .expect("simulation reply");
        assert_eq!(grants.status, 200);
        let grants_body: serde_json::Value =
            serde_json::from_slice(&grants.body).expect("entitlement reply");
        assert_eq!(grants_body["items"][0]["name"], "game_minecraft");

        let profile = transport
            .send(Request::Profile("sim-game-coast"), timeout)
            .expect("simulation reply");
        assert_eq!(profile.status, 200);
        let profile_body: serde_json::Value =
            serde_json::from_slice(&profile.body).expect("profile reply");
        let expected = Persona::Coast.profile_id().to_string();
        assert_eq!(profile_body["id"].as_str(), Some(expected.as_str()));
        assert_eq!(profile_body["name"], "Coast");
    }

    #[test]
    fn zero_timeout_fails_closed_without_creating_a_challenge() {
        let simulation = Simulation::new();
        assert_eq!(
            simulation
                .transport()
                .send(Request::Device(CLIENT_ID), Duration::ZERO)
                .map(|_| ()),
            Err(AccountError::TemporarilyUnavailable)
        );
        assert_eq!(simulation.phase(), SimulationPhase::Idle);
        assert_eq!(simulation.pending_persona(), None);
    }

    #[test]
    fn the_root_marker_accepts_only_this_simulation_provenance() {
        let root = tempfile::tempdir().expect("temporary simulation root");
        assert!(!root_is_marked(root.path()));
        mark_root(root.path()).expect("mark the simulation root");
        assert!(root_is_marked(root.path()));
        mark_root(root.path()).expect("re-marking an owned root is idempotent");

        let marker = read_root_marker(root.path()).expect("read the simulation marker");
        assert_eq!(marker.version, ROOT_MARKER_VERSION);
        assert_eq!(marker.kind, ROOT_MARKER_KIND);
        assert_eq!(marker.client_id, CLIENT_ID);

        let foreign_kind = tempfile::tempdir().expect("temporary foreign root");
        fs::write(
            foreign_kind.path().join(ROOT_MARKER_FILE),
            serde_json::to_vec(&json!({
                "version": ROOT_MARKER_VERSION,
                "kind": "carbon-desktop-something-else",
                "client_id": CLIENT_ID,
            }))
            .expect("foreign marker"),
        )
        .expect("write foreign marker");
        assert!(!root_is_marked(foreign_kind.path()));
        assert!(
            mark_root(foreign_kind.path()).is_err(),
            "an unsupported marker is never overwritten"
        );

        let foreign_client = tempfile::tempdir().expect("temporary foreign client root");
        fs::write(
            foreign_client.path().join(ROOT_MARKER_FILE),
            serde_json::to_vec(&json!({
                "version": ROOT_MARKER_VERSION,
                "kind": ROOT_MARKER_KIND,
                "client_id": Uuid::from_u128(0xfeed),
            }))
            .expect("foreign client marker"),
        )
        .expect("write foreign client marker");
        assert!(!root_is_marked(foreign_client.path()));

        let oversize = tempfile::tempdir().expect("temporary oversize root");
        fs::write(
            oversize.path().join(ROOT_MARKER_FILE),
            vec![b' '; ROOT_MARKER_LIMIT as usize + 1],
        )
        .expect("write oversized marker");
        assert!(!root_is_marked(oversize.path()));
        assert!(mark_root(oversize.path()).is_err());
    }
}
