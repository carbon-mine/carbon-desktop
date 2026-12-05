use crate::transport::{Http, Request, Response, Transport, REQUEST_TIMEOUT};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    fmt,
    time::{Duration, Instant},
};
use url::Url;
use uuid::Uuid;
use zeroize::Zeroize;

const MIN_POLL: Duration = Duration::from_secs(1);
const DEFAULT_INTERVAL: u64 = 5;
const MAX_DEVICE_LIFETIME: u64 = 60 * 60;
const MAX_TOKEN_LIFETIME: u64 = 7 * 24 * 60 * 60;
const RATE_LIMIT_FLOOR: Duration = Duration::from_secs(30);
const TEMPORARY_DELAY_LIMIT: Duration = Duration::from_secs(60);

/// Errors contain only application-defined text. Provider responses and tokens stay private.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountError {
    InvalidRegistration,
    RegistrationRejected,
    Cancelled,
    Expired,
    Declined,
    Finished,
    InvalidChallenge,
    InvalidRefreshToken,
    RefreshRejected,
    TemporarilyUnavailable,
    InvalidResponse,
    SignInRejected,
    XboxProfileRequired,
    XboxRestricted,
    XboxRejected,
    MinecraftRejected,
    NotEntitled,
    MinecraftProfileRequired,
}

impl fmt::Display for AccountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidRegistration => "Minecraft sign-in is not configured for this build. Configure the Microsoft client registration and try again.",
            Self::RegistrationRejected => "Microsoft rejected sign-in for the configured client. Check the client registration and try again.",
            Self::Cancelled => "Microsoft sign-in was cancelled.",
            Self::Expired => "The sign-in authorization expired. Start sign-in again.",
            Self::Declined => "Microsoft sign-in was declined.",
            Self::Finished => "That sign-in attempt has ended. Start sign-in again.",
            Self::InvalidChallenge => "The sign-in attempt belongs to a different client configuration.",
            Self::InvalidRefreshToken => "The saved Microsoft authorization is unreadable. Sign in again.",
            Self::RefreshRejected => "Microsoft no longer accepts the saved authorization. Sign in again.",
            Self::TemporarilyUnavailable => "The sign-in service is temporarily unavailable. Check your connection and retry.",
            Self::InvalidResponse => "The sign-in service returned an unexpected response. Try again later.",
            Self::SignInRejected => "Microsoft did not authorize this sign-in. Start sign-in again.",
            Self::XboxProfileRequired => "This Microsoft account needs an Xbox profile to continue.",
            Self::XboxRestricted => "Xbox restricted this account. Check the account's age, family, region or other Xbox settings.",
            Self::XboxRejected => "Xbox did not authorize this account. Check the Xbox account and try again.",
            Self::MinecraftRejected => "Minecraft Services rejected sign-in for the configured client. Check the client registration and try again.",
            Self::NotEntitled => "Minecraft Services did not confirm a Minecraft: Java Edition entitlement for this account.",
            Self::MinecraftProfileRequired => "Set up a Minecraft: Java Edition profile for this account, then try again.",
        })
    }
}

impl std::error::Error for AccountError {}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceChallenge {
    pub verification_uri: String,
    pub user_code: String,
    pub expires_in_seconds: u64,
}

/// Holds the opaque authorization state in memory. It is bound to the requesting client ID.
pub struct DeviceLogin {
    client_id: Uuid,
    challenge: DeviceChallenge,
    device_code: Option<Secret>,
    deadline: Instant,
    next_poll: Instant,
    interval: Duration,
    retry_delay: Duration,
}

impl DeviceLogin {
    pub(crate) fn deadline(&self) -> Instant {
        self.deadline
    }

    pub fn challenge(&self) -> &DeviceChallenge {
        &self.challenge
    }

    #[cfg(all(test, feature = "dev-simulation"))]
    pub(crate) fn poll_now(&mut self) {
        self.next_poll = Instant::now();
    }
}

pub enum DevicePoll {
    Pending { retry_after: Duration },
    Authenticated(AuthenticatedAccount),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct MinecraftProfile {
    pub id: Uuid,
    pub name: String,
}

/// This result is Rust-only. Expose only its verified profile to the UI.
pub struct AuthenticatedAccount {
    profile: MinecraftProfile,
    refresh_token: Option<Secret>,
    until: Instant,
}

impl AuthenticatedAccount {
    #[cfg(test)]
    pub(crate) fn synthetic(id: Uuid, name: &str, refresh: &str) -> Self {
        Self {
            profile: MinecraftProfile {
                id,
                name: name.into(),
            },
            refresh_token: Some(Secret(refresh.into())),
            until: Instant::now() + Duration::from_secs(3600),
        }
    }
    pub fn profile(&self) -> &MinecraftProfile {
        &self.profile
    }

    /// This is a secret for the shell's OS credential vault.
    pub fn refresh_token(&self) -> Option<&str> {
        self.refresh_token.as_ref().map(Secret::as_str)
    }

    pub(crate) fn invalidate_verification(&mut self) {
        self.until = Instant::now();
    }

    /// Time bound of this online verification. Revocation still requires a provider check.
    pub fn is_current(&self) -> bool {
        Instant::now() < self.until
    }
}

pub struct DeviceClient {
    client_id: Uuid,
    transport: Box<dyn Transport + Send + Sync>,
}

impl DeviceClient {
    /// Use the configured public-client application registration.
    pub fn new(client_id: Uuid) -> Result<Self, AccountError> {
        if client_id.is_nil() {
            return Err(AccountError::InvalidRegistration);
        }
        Ok(Self {
            client_id,
            transport: Box::new(Http::new()?),
        })
    }

    /// Use an in-process transport. The developer simulation is the only caller
    /// in shipped code; it never creates a network client.
    #[cfg(feature = "dev-simulation")]
    pub(crate) fn with_transport(
        client_id: Uuid,
        transport: impl Transport + Send + Sync + 'static,
    ) -> Result<Self, AccountError> {
        if client_id.is_nil() {
            return Err(AccountError::InvalidRegistration);
        }
        Ok(Self {
            client_id,
            transport: Box::new(transport),
        })
    }

    pub fn begin(&self, cancelled: impl Fn() -> bool) -> Result<DeviceLogin, AccountError> {
        Flow::new(self.transport.as_ref(), &Instant::now, &cancelled).begin(self.client_id)
    }

    /// Returns promptly until the provider's polling delay has elapsed. A due poll can block
    /// for the bounded request timeout. Cancellation is checked between network operations.
    pub fn poll(
        &self,
        login: &mut DeviceLogin,
        cancelled: impl Fn() -> bool,
    ) -> Result<DevicePoll, AccountError> {
        Flow::new(self.transport.as_ref(), &Instant::now, &cancelled).poll(self.client_id, login)
    }

    /// Obtain a fresh provider response and recheck entitlement/profile before returning.
    pub fn refresh(
        &self,
        refresh_token: &str,
        cancelled: impl Fn() -> bool,
    ) -> Result<AuthenticatedAccount, AccountError> {
        Flow::new(self.transport.as_ref(), &Instant::now, &cancelled)
            .refresh(self.client_id, refresh_token)
    }
}

struct Flow<'a> {
    transport: &'a dyn Transport,
    now: &'a dyn Fn() -> Instant,
    cancelled: &'a dyn Fn() -> bool,
}

impl<'a> Flow<'a> {
    fn new(
        transport: &'a dyn Transport,
        now: &'a dyn Fn() -> Instant,
        cancelled: &'a dyn Fn() -> bool,
    ) -> Self {
        Self {
            transport,
            now,
            cancelled,
        }
    }

    fn check(&self, deadline: Option<Instant>) -> Result<Duration, AccountError> {
        if (self.cancelled)() {
            return Err(AccountError::Cancelled);
        }
        let Some(deadline) = deadline else {
            return Ok(REQUEST_TIMEOUT);
        };
        let remaining = deadline.saturating_duration_since((self.now)());
        if remaining.is_zero() {
            return Err(AccountError::Expired);
        }
        Ok(remaining.min(REQUEST_TIMEOUT))
    }

    fn send(
        &self,
        request: Request<'_>,
        deadline: Option<Instant>,
    ) -> Result<Response, AccountError> {
        let timeout = self.check(deadline)?;
        let response = self.transport.send(request, timeout);
        self.check(deadline)?;
        response
    }

    fn begin(&self, client_id: Uuid) -> Result<DeviceLogin, AccountError> {
        let started = (self.now)();
        let response = self.send(Request::Device(client_id), None)?;
        if response.status != 200 {
            return Err(oauth_error(&response, false));
        }
        let payload: DeviceResponse = decode(&response)?;
        if !(1..=MAX_DEVICE_LIFETIME).contains(&payload.expires_in)
            || !valid_token(payload.device_code.as_str())
            || payload.user_code.is_empty()
            || payload.user_code.len() > 32
            || !payload
                .user_code
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(AccountError::InvalidResponse);
        }
        let uri = allowed_browser_url(&payload.verification_uri)?;
        let interval = Duration::from_secs(payload.interval.unwrap_or(DEFAULT_INTERVAL));
        if !(MIN_POLL..=Duration::from_secs(MAX_DEVICE_LIFETIME)).contains(&interval) {
            return Err(AccountError::InvalidResponse);
        }
        let now = (self.now)();
        let deadline = expires_at(started, payload.expires_in)?;
        self.check(Some(deadline))?;
        let remaining = deadline.duration_since(now);
        Ok(DeviceLogin {
            client_id,
            challenge: DeviceChallenge {
                verification_uri: uri,
                user_code: payload.user_code,
                expires_in_seconds: remaining.as_secs(),
            },
            device_code: Some(payload.device_code),
            deadline,
            next_poll: now + interval.min(remaining),
            interval,
            retry_delay: interval,
        })
    }

    fn poll(&self, client_id: Uuid, login: &mut DeviceLogin) -> Result<DevicePoll, AccountError> {
        if login.client_id != client_id {
            return Err(AccountError::InvalidChallenge);
        }
        let result = self.poll_once(login);
        if !matches!(&result, Ok(DevicePoll::Pending { .. })) {
            login.device_code = None;
        }
        result
    }

    fn poll_once(&self, login: &mut DeviceLogin) -> Result<DevicePoll, AccountError> {
        let device_code = login.device_code.as_ref().ok_or(AccountError::Finished)?;
        self.check(Some(login.deadline))?;
        let now = (self.now)();
        if now < login.next_poll {
            return Ok(DevicePoll::Pending {
                retry_after: login.next_poll.duration_since(now),
            });
        }
        let started = now;
        let response = match self.send(
            Request::Poll(login.client_id, device_code.as_str()),
            Some(login.deadline),
        ) {
            Ok(response) => response,
            Err(AccountError::TemporarilyUnavailable) => {
                return Ok(login.transient((self.now)(), None))
            }
            Err(reason) => return Err(reason),
        };
        let now = (self.now)();
        if response.status == 200 {
            return self
                .exchange(decode(&response)?, None, started)
                .map(DevicePoll::Authenticated);
        }
        if response.status == 429 || response.status >= 500 {
            let delay = if response.status == 429 {
                Some(response.retry_after.unwrap_or(RATE_LIMIT_FLOOR))
            } else {
                response.retry_after
            };
            return Ok(login.transient(now, delay));
        }
        if response.status == 400 {
            match oauth_code(&response) {
                Some("authorization_pending") => {
                    login.retry_delay = login.interval;
                    return Ok(login.reschedule(
                        now,
                        login.interval.max(response.retry_after.unwrap_or_default()),
                    ));
                }
                Some("slow_down") => {
                    login.interval = login.interval.saturating_add(Duration::from_secs(5));
                    login.retry_delay = login.interval;
                    return Ok(login.reschedule(
                        now,
                        login.interval.max(response.retry_after.unwrap_or_default()),
                    ));
                }
                Some("authorization_declined" | "access_denied") => {
                    return Err(AccountError::Declined)
                }
                Some("expired_token" | "bad_verification_code") => {
                    return Err(AccountError::Expired)
                }
                _ => {}
            }
        }
        Err(oauth_error(&response, false))
    }

    fn refresh(
        &self,
        client_id: Uuid,
        old_token: &str,
    ) -> Result<AuthenticatedAccount, AccountError> {
        if !valid_token(old_token) {
            return Err(AccountError::InvalidRefreshToken);
        }
        let started = (self.now)();
        let response = self.send(Request::Refresh(client_id, old_token), None)?;
        if response.status != 200 {
            return Err(oauth_error(&response, true));
        }
        self.exchange(decode(&response)?, Some(old_token), started)
    }

    fn exchange(
        &self,
        oauth: TokenReply,
        prior: Option<&str>,
        issued: Instant,
    ) -> Result<AuthenticatedAccount, AccountError> {
        oauth.validate()?;
        let oauth_until = expires_at(issued, oauth.expires_in)?;
        let xbox_user = self.send(
            Request::XboxUser(oauth.access_token.as_str()),
            Some(oauth_until),
        )?;
        let user = xbox_token(&xbox_user)?;
        let xsts = self.send(Request::XboxTitle(user.token.as_str()), Some(oauth_until))?;
        let title = xbox_token(&xsts)?;
        // The hash selects a single user inside this title token. Xbox does not
        // guarantee that another token issued for the same user has the same hash.
        let hash = title.hash()?;

        let issued = (self.now)();
        let minecraft = self.send(
            Request::Minecraft(hash, title.token.as_str()),
            Some(oauth_until),
        )?;
        let token: TokenReply = decode(&service_success(
            minecraft,
            AccountError::MinecraftRejected,
        )?)?;
        token.validate()?;
        let until = expires_at(issued, token.expires_in)?;
        let bearer = token.access_token.as_str();

        let response = self.send(Request::Entitlements(bearer), Some(until))?;
        let response = service_success(response, AccountError::MinecraftRejected)?;
        let entitlements: Entitlements = decode(&response)?;
        if entitlements.items.len() > 1024 {
            return Err(AccountError::InvalidResponse);
        }
        if !entitlements
            .items
            .iter()
            .any(|item| matches!(item.name.as_str(), "product_minecraft" | "game_minecraft"))
        {
            return Err(AccountError::NotEntitled);
        }

        let response = self.send(Request::Profile(bearer), Some(until))?;
        if response.status == 404 {
            return Err(AccountError::MinecraftProfileRequired);
        }
        let response = service_success(response, AccountError::MinecraftRejected)?;
        let profile: ProfileReply = decode(&response)?;
        let id = Uuid::parse_str(&profile.id).map_err(|_| AccountError::InvalidResponse)?;
        if id.is_nil()
            || !(1..=16).contains(&profile.name.len())
            || !profile
                .name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Err(AccountError::InvalidResponse);
        }
        self.check(Some(until))?;
        Ok(AuthenticatedAccount {
            profile: MinecraftProfile {
                id,
                name: profile.name,
            },
            refresh_token: oauth
                .refresh_token
                .or_else(|| prior.map(|token| Secret(token.to_owned()))),
            until,
        })
    }
}

impl DeviceLogin {
    fn reschedule(&mut self, now: Instant, delay: Duration) -> DevicePoll {
        let retry_after = delay.min(self.deadline.saturating_duration_since(now));
        self.next_poll = now + retry_after;
        DevicePoll::Pending { retry_after }
    }

    fn transient(&mut self, now: Instant, advertised: Option<Duration>) -> DevicePoll {
        self.retry_delay = self
            .retry_delay
            .saturating_mul(2)
            .min(TEMPORARY_DELAY_LIMIT)
            .max(self.interval);
        self.reschedule(now, self.retry_delay.max(advertised.unwrap_or_default()))
    }
}

#[derive(Deserialize)]
#[serde(transparent)]
struct Secret(String);

impl Secret {
    fn as_str(&self) -> &str {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[derive(Deserialize)]
struct DeviceResponse {
    device_code: Secret,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    interval: Option<u64>,
}

#[derive(Deserialize)]
struct TokenReply {
    access_token: Secret,
    refresh_token: Option<Secret>,
    token_type: String,
    expires_in: u64,
}

impl TokenReply {
    fn validate(&self) -> Result<(), AccountError> {
        if self.token_type.eq_ignore_ascii_case("bearer")
            && (1..=MAX_TOKEN_LIFETIME).contains(&self.expires_in)
            && valid_token(self.access_token.as_str())
            && self
                .refresh_token
                .as_ref()
                .is_none_or(|token| valid_token(token.as_str()))
        {
            Ok(())
        } else {
            Err(AccountError::InvalidResponse)
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct XboxReply {
    token: Secret,
    display_claims: Option<XboxClaims>,
}

impl XboxReply {
    fn hash(&self) -> Result<&str, AccountError> {
        let claims = self
            .display_claims
            .as_ref()
            .ok_or(AccountError::InvalidResponse)?;
        let [item] = claims.xui.as_slice() else {
            return Err(AccountError::InvalidResponse);
        };
        if (1..=32).contains(&item.uhs.len()) && item.uhs.bytes().all(|byte| byte.is_ascii_digit())
        {
            Ok(&item.uhs)
        } else {
            Err(AccountError::InvalidResponse)
        }
    }
}

#[derive(Deserialize)]
struct XboxClaims {
    xui: Vec<XboxIdentity>,
}

#[derive(Deserialize)]
struct XboxIdentity {
    uhs: String,
}

#[derive(Deserialize)]
struct Entitlements {
    items: Vec<Entitlement>,
}

#[derive(Deserialize)]
struct Entitlement {
    name: String,
}

#[derive(Deserialize)]
struct ProfileReply {
    id: String,
    name: String,
}

fn decode<T: DeserializeOwned>(response: &Response) -> Result<T, AccountError> {
    serde_json::from_slice(&response.body).map_err(|_| AccountError::InvalidResponse)
}

fn valid_token(token: &str) -> bool {
    (1..=64 * 1024).contains(&token.len()) && token.bytes().all(|byte| byte.is_ascii_graphic())
}

fn expires_at(started: Instant, seconds: u64) -> Result<Instant, AccountError> {
    started
        .checked_add(Duration::from_secs(seconds))
        .ok_or(AccountError::InvalidResponse)
}

fn allowed_browser_url(value: &str) -> Result<String, AccountError> {
    let url = Url::parse(value).map_err(|_| AccountError::InvalidResponse)?;
    if url.scheme() == "https"
        && matches!(
            (url.host_str(), url.path()),
            (Some("microsoft.com" | "www.microsoft.com"), "/devicelogin")
                | (Some("www.microsoft.com"), "/link")
        )
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
    {
        Ok(url.into())
    } else {
        Err(AccountError::InvalidResponse)
    }
}

fn oauth_code(response: &Response) -> Option<&str> {
    #[derive(Deserialize)]
    struct Fault<'a> {
        error: &'a str,
    }
    serde_json::from_slice::<Fault<'_>>(&response.body)
        .ok()
        .map(|fault| fault.error)
}

fn oauth_error(response: &Response, refresh: bool) -> AccountError {
    match response.status {
        429 | 500..=599 => AccountError::TemporarilyUnavailable,
        400 | 401 | 403 => match oauth_code(response) {
            Some("invalid_client" | "unauthorized_client" | "invalid_scope") => {
                AccountError::RegistrationRejected
            }
            Some("invalid_grant") if refresh && response.status == 400 => {
                AccountError::RefreshRejected
            }
            _ => AccountError::SignInRejected,
        },
        _ => AccountError::InvalidResponse,
    }
}

fn service_error(status: u16, rejection: AccountError) -> AccountError {
    match status {
        429 | 500..=599 => AccountError::TemporarilyUnavailable,
        400 | 401 | 403 => rejection,
        _ => AccountError::InvalidResponse,
    }
}

fn service_success(response: Response, rejection: AccountError) -> Result<Response, AccountError> {
    if response.status == 200 {
        Ok(response)
    } else {
        Err(service_error(response.status, rejection))
    }
}

fn xbox_token(response: &Response) -> Result<XboxReply, AccountError> {
    match response.status {
        200 => {
            let token: XboxReply = decode(response)?;
            if valid_token(token.token.as_str()) && !token.token.as_str().contains(';') {
                Ok(token)
            } else {
                Err(AccountError::InvalidResponse)
            }
        }
        401 | 403 => {
            #[derive(Deserialize)]
            struct XboxFault {
                #[serde(rename = "XErr")]
                code: u64,
            }
            let code = decode::<XboxFault>(response).ok().map(|fault| fault.code);
            Err(match code {
                Some(2148916233) => AccountError::XboxProfileRequired,
                Some(2148916222 | 2148916227 | 2148916229 | 2148916234..=2148916238) => {
                    AccountError::XboxRestricted
                }
                _ => AccountError::XboxRejected,
            })
        }
        status => Err(service_error(status, AccountError::XboxRejected)),
    }
}

#[cfg(test)]
#[path = "device_tests.rs"]
mod tests;

/// Invariants of the device-code state machine that do not depend on the network layer.
///
/// Each case drives the flow with a scripted in-process transport and a synthetic clock.
/// Nothing here contacts Microsoft, opens a browser or touches an OS credential store.
#[cfg(test)]
mod invariants {
    use super::*;
    use serde_json::{json, Value};
    use std::{
        cell::{Cell, RefCell},
        collections::VecDeque,
    };
    use zeroize::Zeroizing;

    const CLIENT: Uuid = Uuid::from_u128(1);
    const OTHER_CLIENT: Uuid = Uuid::from_u128(9);
    const DEVICE_CODE: &str = "synthetic-device-code";
    const MARKER: &str = "synthetic-provider-secret-marker";

    #[derive(Clone, Debug, PartialEq)]
    enum Call {
        Device(Uuid),
        Poll(Uuid, String),
    }

    struct Script {
        now: Cell<Instant>,
        latency: Cell<Duration>,
        calls: RefCell<Vec<Call>>,
        replies: RefCell<VecDeque<Result<Response, AccountError>>>,
    }

    impl Script {
        fn new(replies: impl IntoIterator<Item = Result<Response, AccountError>>) -> Self {
            Self {
                now: Cell::new(Instant::now()),
                latency: Cell::new(Duration::ZERO),
                calls: RefCell::new(Vec::new()),
                replies: RefCell::new(replies.into_iter().collect()),
            }
        }

        fn advance(&self, seconds: u64) {
            self.now.set(self.now.get() + Duration::from_secs(seconds));
        }

        fn attempts(&self) -> usize {
            self.calls.borrow().len()
        }

        fn begin(&self) -> Result<DeviceLogin, AccountError> {
            self.begin_with(&|| false)
        }

        fn begin_with(&self, cancelled: &dyn Fn() -> bool) -> Result<DeviceLogin, AccountError> {
            Flow::new(self, &|| self.now.get(), cancelled).begin(CLIENT)
        }

        fn poll(&self, login: &mut DeviceLogin) -> Result<DevicePoll, AccountError> {
            self.poll_with(login, &|| false)
        }

        fn poll_with(
            &self,
            login: &mut DeviceLogin,
            cancelled: &dyn Fn() -> bool,
        ) -> Result<DevicePoll, AccountError> {
            Flow::new(self, &|| self.now.get(), cancelled).poll(CLIENT, login)
        }

        fn complete(&self) {
            assert!(self.replies.borrow().is_empty(), "scripted replies remain");
        }
    }

    impl Transport for Script {
        fn send(&self, request: Request<'_>, timeout: Duration) -> Result<Response, AccountError> {
            assert!(timeout > Duration::ZERO && timeout <= REQUEST_TIMEOUT);
            let call = match request {
                Request::Device(id) => Call::Device(id),
                Request::Poll(id, code) => Call::Poll(id, code.to_owned()),
                _ => panic!("unexpected provider operation"),
            };
            self.calls.borrow_mut().push(call);
            self.now.set(self.now.get() + self.latency.get());
            self.replies
                .borrow_mut()
                .pop_front()
                .expect("unexpected provider request")
        }
    }

    fn reply(status: u16, payload: Value) -> Result<Response, AccountError> {
        Ok(Response {
            status,
            body: Zeroizing::new(serde_json::to_vec(&payload).expect("synthetic reply")),
            retry_after: None,
        })
    }

    fn raw_reply(status: u16, body: &[u8]) -> Result<Response, AccountError> {
        Ok(Response {
            status,
            body: Zeroizing::new(body.to_vec()),
            retry_after: None,
        })
    }

    fn challenge_payload(expires_in: u64, interval: Option<u64>) -> Value {
        let mut payload = json!({
            "device_code": DEVICE_CODE,
            "user_code": "ABCD-EFGH",
            "verification_uri": "https://www.microsoft.com/devicelogin",
            "expires_in": expires_in,
        });
        if let Some(seconds) = interval {
            payload["interval"] = json!(seconds);
        }
        payload
    }

    fn challenge(expires_in: u64, interval: Option<u64>) -> Result<Response, AccountError> {
        reply(200, challenge_payload(expires_in, interval))
    }

    fn challenge_with(mutate: impl FnOnce(&mut Value)) -> Result<Response, AccountError> {
        let mut payload = challenge_payload(180, None);
        mutate(&mut payload);
        reply(200, payload)
    }

    fn pending(result: Result<DevicePoll, AccountError>, seconds: u64) {
        match result {
            Ok(DevicePoll::Pending { retry_after }) => {
                assert_eq!(retry_after, Duration::from_secs(seconds))
            }
            _ => panic!("expected a pending challenge"),
        }
    }

    #[test]
    fn challenge_lifetime_and_poll_interval_bounds_are_enforced() {
        for (expires_in, interval) in [(0, None), (3601, None), (180, Some(0)), (180, Some(3601))] {
            let script = Script::new([challenge(expires_in, interval)]);
            assert_eq!(
                script.begin().err(),
                Some(AccountError::InvalidResponse),
                "expires_in {expires_in} interval {interval:?}"
            );
        }

        for (expires_in, interval, wait) in [
            (1, None, 1),
            (3600, None, 5),
            (180, Some(1), 1),
            (180, Some(3600), 180),
        ] {
            let script = Script::new([challenge(expires_in, interval)]);
            let mut login = script.begin().expect("accepted challenge");
            assert_eq!(login.challenge().expires_in_seconds, expires_in);
            pending(script.poll(&mut login), wait);
            assert_eq!(script.attempts(), 1, "a gated poll must not send");
        }
    }

    #[test]
    fn challenge_fields_are_validated_before_the_first_poll() {
        let rejected = vec![
            challenge_with(|payload| payload["user_code"] = json!("")),
            challenge_with(|payload| payload["user_code"] = json!("ABCD_EFGH")),
            challenge_with(|payload| payload["user_code"] = json!("ABCD EFGH")),
            challenge_with(|payload| payload["user_code"] = json!("A".repeat(33))),
            challenge_with(|payload| payload["device_code"] = json!("")),
            challenge_with(|payload| payload["device_code"] = json!("has space")),
            challenge_with(|payload| payload["device_code"] = json!("a".repeat(64 * 1024 + 1))),
            challenge_with(|payload| {
                payload["verification_uri"] = json!("https://evil.test/devicelogin")
            }),
            challenge_with(|payload| {
                payload["verification_uri"] = json!("https://www.microsoft.com/devicelogin?code=1")
            }),
            challenge_with(|payload| payload["expires_in"] = json!("180")),
            challenge_with(|payload| {
                payload
                    .as_object_mut()
                    .expect("object")
                    .remove("device_code");
            }),
            raw_reply(200, b"not json"),
        ];
        for rejected in rejected {
            let script = Script::new([rejected]);
            assert_eq!(script.begin().err(), Some(AccountError::InvalidResponse));
            assert_eq!(script.attempts(), 1);
            script.complete();
        }

        let script = Script::new([reply(
            200,
            json!({
                "device_code": "opaque+device/code~1",
                "user_code": "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345",
                "verification_uri": "https://microsoft.com/devicelogin",
                "expires_in": 900,
                "interval": 5,
            }),
        )]);
        let login = script.begin().expect("accepted challenge");
        assert_eq!(login.challenge().user_code.len(), 32);
        assert_eq!(
            login.challenge().verification_uri,
            "https://microsoft.com/devicelogin"
        );
        script.complete();
    }

    #[test]
    fn begin_reports_provider_faults_without_echoing_them() {
        for (status, code, expected) in [
            (400, "invalid_client", AccountError::RegistrationRejected),
            (
                400,
                "unauthorized_client",
                AccountError::RegistrationRejected,
            ),
            (400, "invalid_scope", AccountError::RegistrationRejected),
            (401, "invalid_grant", AccountError::SignInRejected),
            (403, "consent_required", AccountError::SignInRejected),
            (429, "rate_limited", AccountError::TemporarilyUnavailable),
            (500, "server_error", AccountError::TemporarilyUnavailable),
            (503, "server_error", AccountError::TemporarilyUnavailable),
            (418, "teapot", AccountError::InvalidResponse),
        ] {
            let script = Script::new([reply(
                status,
                json!({ "error": code, "error_description": MARKER }),
            )]);
            let error = script.begin().err().expect("rejected challenge");
            assert_eq!(error, expected, "status {status} code {code}");
            let text = error.to_string();
            assert!(!text.contains(MARKER), "provider text leaked: {text}");
            assert!(!format!("{error:?}").contains(MARKER));
            script.complete();
        }
    }

    #[test]
    fn slow_down_widens_the_interval_and_never_polls_early() {
        let script = Script::new([
            challenge(600, Some(5)),
            reply(400, json!({ "error": "authorization_pending" })),
            reply(400, json!({ "error": "slow_down" })),
            reply(400, json!({ "error": "slow_down" })),
            reply(400, json!({ "error": "authorization_pending" })),
        ]);
        let mut login = script.begin().expect("challenge");
        pending(script.poll(&mut login), 5);
        assert_eq!(script.attempts(), 1);

        script.advance(5);
        pending(script.poll(&mut login), 5);
        assert_eq!(script.attempts(), 2);

        pending(script.poll(&mut login), 5);
        assert_eq!(script.attempts(), 2, "a gated poll must not send");

        script.advance(5);
        pending(script.poll(&mut login), 10);
        script.advance(10);
        pending(script.poll(&mut login), 15);
        script.advance(15);
        pending(script.poll(&mut login), 15);
        assert_eq!(script.attempts(), 5);
        script.complete();
    }

    #[test]
    fn provider_delays_are_capped_and_never_outlive_the_challenge() {
        let script = Script::new([challenge(600, Some(5)), reply(429, json!({}))]);
        let mut login = script.begin().expect("challenge");
        script.advance(5);
        pending(script.poll(&mut login), 30);
        script.complete();

        let mut advertised = reply(429, json!({}));
        advertised.as_mut().expect("reply").retry_after = Some(Duration::from_secs(120));
        let script = Script::new([challenge(600, Some(5)), advertised]);
        let mut login = script.begin().expect("challenge");
        script.advance(5);
        pending(script.poll(&mut login), 120);
        script.complete();

        let script = Script::new([
            challenge(600, Some(5)),
            reply(503, json!({})),
            reply(503, json!({})),
            reply(503, json!({})),
            reply(503, json!({})),
            reply(503, json!({})),
        ]);
        let mut login = script.begin().expect("challenge");
        for (wait, next) in [(5, 10), (10, 20), (20, 40), (40, 60), (60, 60)] {
            script.advance(wait);
            pending(script.poll(&mut login), next);
        }
        script.complete();

        let mut endless = reply(503, json!({}));
        endless.as_mut().expect("reply").retry_after = Some(Duration::MAX);
        let script = Script::new([challenge(20, Some(5)), endless]);
        let mut login = script.begin().expect("challenge");
        script.advance(5);
        pending(script.poll(&mut login), 15);
        script.advance(15);
        assert_eq!(script.poll(&mut login).err(), Some(AccountError::Expired));
        assert_eq!(script.attempts(), 2);
        script.complete();
    }

    #[test]
    fn expiry_and_denial_end_the_attempt() {
        let script = Script::new([challenge(20, Some(5))]);
        let mut login = script.begin().expect("challenge");
        script.advance(20);
        assert_eq!(script.poll(&mut login).err(), Some(AccountError::Expired));
        assert_eq!(script.attempts(), 1);
        assert_eq!(script.poll(&mut login).err(), Some(AccountError::Finished));
        script.complete();

        let script = Script::new([challenge(1, None)]);
        script.latency.set(Duration::from_secs(2));
        assert_eq!(script.begin().err(), Some(AccountError::Expired));
        script.complete();

        for (code, expected) in [
            ("expired_token", AccountError::Expired),
            ("bad_verification_code", AccountError::Expired),
            ("authorization_declined", AccountError::Declined),
            ("access_denied", AccountError::Declined),
        ] {
            let script = Script::new([
                challenge(600, Some(5)),
                reply(400, json!({ "error": code })),
            ]);
            let mut login = script.begin().expect("challenge");
            script.advance(5);
            assert_eq!(script.poll(&mut login).err(), Some(expected), "code {code}");
            assert_eq!(script.poll(&mut login).err(), Some(AccountError::Finished));
            script.complete();
        }
    }

    #[test]
    fn cancellation_is_checked_before_any_provider_operation() {
        let script = Script::new([challenge(600, Some(5))]);
        assert_eq!(
            script.begin_with(&|| true).err(),
            Some(AccountError::Cancelled)
        );
        assert_eq!(script.attempts(), 0);

        let mut login = script.begin().expect("challenge");
        script.advance(5);
        assert_eq!(
            script.poll_with(&mut login, &|| true).err(),
            Some(AccountError::Cancelled)
        );
        assert_eq!(script.attempts(), 1);
        assert_eq!(script.poll(&mut login).err(), Some(AccountError::Finished));
        script.complete();
    }

    #[test]
    fn poll_is_bound_to_the_requesting_client_and_its_challenge() {
        let script = Script::new([
            challenge(600, Some(5)),
            reply(400, json!({ "error": "authorization_pending" })),
        ]);
        let mut login = script.begin().expect("challenge");
        assert_eq!(*script.calls.borrow(), vec![Call::Device(CLIENT)]);

        let now = || script.now.get();
        let flow = Flow::new(&script, &now, &|| false);
        assert_eq!(
            flow.poll(OTHER_CLIENT, &mut login).err(),
            Some(AccountError::InvalidChallenge)
        );
        assert_eq!(script.attempts(), 1);

        script.advance(5);
        pending(script.poll(&mut login), 5);
        assert_eq!(
            *script.calls.borrow(),
            vec![
                Call::Device(CLIENT),
                Call::Poll(CLIENT, DEVICE_CODE.to_owned()),
            ]
        );
        script.complete();
    }

    #[test]
    fn errors_and_public_surfaces_never_expose_tokens() {
        const ERRORS: [AccountError; 18] = [
            AccountError::InvalidRegistration,
            AccountError::RegistrationRejected,
            AccountError::Cancelled,
            AccountError::Expired,
            AccountError::Declined,
            AccountError::Finished,
            AccountError::InvalidChallenge,
            AccountError::InvalidRefreshToken,
            AccountError::RefreshRejected,
            AccountError::TemporarilyUnavailable,
            AccountError::InvalidResponse,
            AccountError::SignInRejected,
            AccountError::XboxProfileRequired,
            AccountError::XboxRestricted,
            AccountError::XboxRejected,
            AccountError::MinecraftRejected,
            AccountError::NotEntitled,
            AccountError::MinecraftProfileRequired,
        ];
        let mut messages = std::collections::BTreeSet::new();
        for error in ERRORS {
            let text = error.to_string();
            assert!(!text.contains(MARKER), "token marker leaked: {text}");
            assert!(!text.contains(DEVICE_CODE), "device code leaked: {text}");
            assert!(messages.insert(text), "error copy must stay distinct");
            let debug = format!("{error:?}");
            assert!(
                !debug.contains(MARKER)
                    && debug
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'),
                "Debug must stay a bare variant name: {debug}"
            );
        }

        let script = Script::new([challenge(180, Some(5))]);
        let login = script.begin().expect("challenge");
        let projection = serde_json::to_value(login.challenge()).expect("challenge projection");
        assert_eq!(projection.as_object().expect("object").len(), 3);
        assert!(!projection.to_string().contains(DEVICE_CODE));
        script.complete();

        let account = AuthenticatedAccount::synthetic(Uuid::from_u128(2), "Sample_42", MARKER);
        assert!(!format!("{:?}", account.profile()).contains(MARKER));
        assert_eq!(account.refresh_token(), Some(MARKER));
    }
}
