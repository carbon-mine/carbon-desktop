//! One bounded HTTPS GET core shared by catalog provider adapters.
//!
//! [`BoundedHttpGet`] is the only type in this crate that can perform network
//! I/O. It owns an HTTPS-only client that refuses redirects instead of following
//! them, applies a five-second connect timeout and the caller's total timeout,
//! pre-checks a declared `Content-Length` on a `200`, reads at most
//! [`MAX_HTTP_RESPONSE_BYTES`] plus one byte, and refuses the response if that
//! extra byte arrives. A non-`200` status is returned without reading its body,
//! so a failure status is never replaced by a body-read error.
//!
//! The caller supplies the request URL, but it must be an absolute `https` URL
//! without embedded userinfo; anything else is refused before a socket is
//! opened. The core performs no URL construction, retry, rate-limit, cache,
//! credential, install or compatibility work. `Retry-After` advice (numeric
//! seconds or an HTTP-date resolved against the header receipt instant) is
//! parsed and preserved for the caller's policy, never acted on here.
//!
//! Failures never include the URL, request text, response body or provider
//! text. Constructing [`BoundedHttpGet`] opens no connection and is not
//! authorization to contact a provider.

use reqwest::header::{HeaderMap, ACCEPT, RETRY_AFTER};
use std::{
    error::Error,
    fmt,
    io::Read,
    time::{Duration, SystemTime},
};

/// The maximum time allowed to establish the HTTPS connection.
pub const HTTPS_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// The default total request budget for one bounded GET.
pub const HTTPS_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// The maximum response body size. One additional byte is read to prove an
/// over-limit body rather than truncating it silently.
pub const MAX_HTTP_RESPONSE_BYTES: usize = 1024 * 1024;

/// A typed bounded-GET failure that carries no provider-controlled text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoundedHttpGetError {
    /// No HTTP status was received: DNS, connect, TLS, timeout or truncated read.
    Unavailable,
    /// The declared or observed body exceeds [`MAX_HTTP_RESPONSE_BYTES`].
    ResponseTooLarge,
    /// The URL is not an absolute HTTPS URL without userinfo.
    InsecureOrigin,
}

impl fmt::Display for BoundedHttpGetError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Unavailable => "the catalog provider is temporarily unavailable",
            Self::ResponseTooLarge => "the provider response exceeds the 1 MiB page limit",
            Self::InsecureOrigin => "the request URL is not a permitted HTTPS origin",
        })
    }
}

impl Error for BoundedHttpGetError {}

/// One received response whose body this core has already bounded.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BoundedHttpGetResponse {
    status: u16,
    body: Vec<u8>,
    retry_after: Option<Duration>,
}

impl BoundedHttpGetResponse {
    /// Build a response from an HTTP status and bytes with no retry advice.
    ///
    /// A body larger than [`MAX_HTTP_RESPONSE_BYTES`] is still rejected by the
    /// provider's response parser, so the cap stays enforced at both the
    /// transport and parser boundaries.
    pub fn new(status: u16, body: Vec<u8>) -> Self {
        Self::with_retry_after(status, body, None)
    }

    /// Build a response that also carries the provider's already-parsed
    /// `Retry-After` advice.
    ///
    /// The value is advisory. The core does not sleep, retry or apply a
    /// rate-limit floor or ceiling; the caller's orchestration layer owns that
    /// policy and must bound the value before use.
    pub fn with_retry_after(status: u16, body: Vec<u8>, retry_after: Option<Duration>) -> Self {
        Self {
            status,
            body,
            retry_after,
        }
    }

    pub fn status(&self) -> u16 {
        self.status
    }

    pub fn body(&self) -> &[u8] {
        &self.body
    }

    /// Consume the response and return its bounded body.
    pub fn into_body(self) -> Vec<u8> {
        self.body
    }

    /// Provider `Retry-After` advice, already parsed from the header.
    ///
    /// `None` means the header was absent or syntactically unusable; the policy
    /// owner supplies the bounded fallback. A syntactically valid value is
    /// preserved unchanged, even when the caller's floor later raises it or its
    /// deadline bound later lowers it. A valid HTTP-date already in the past at
    /// receipt time is still valid and becomes `Duration::ZERO` rather than
    /// `None`, so it is never treated as the fallback.
    pub fn retry_after(&self) -> Option<Duration> {
        self.retry_after
    }
}

/// The bounded HTTPS GET client shared by provider adapters.
pub struct BoundedHttpGet {
    client: reqwest::blocking::Client,
}

impl BoundedHttpGet {
    fn client_builder(user_agent: &str) -> reqwest::blocking::ClientBuilder {
        reqwest::blocking::Client::builder()
            .user_agent(user_agent)
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .no_proxy()
            .retry(reqwest::retry::never())
            .connect_timeout(HTTPS_CONNECT_TIMEOUT)
            .timeout(HTTPS_REQUEST_TIMEOUT)
    }

    /// Build the HTTPS client without opening a connection.
    pub fn new(user_agent: &str) -> Result<Self, BoundedHttpGetError> {
        let client = Self::client_builder(user_agent)
            .build()
            .map_err(|_| BoundedHttpGetError::Unavailable)?;
        Ok(Self { client })
    }

    /// Build, but do not send, one request to an already-validated URL.
    pub(crate) fn request(
        &self,
        url: &str,
        accept: &str,
        timeout: Duration,
    ) -> reqwest::blocking::RequestBuilder {
        self.client.get(url).header(ACCEPT, accept).timeout(timeout)
    }

    /// Perform exactly one bounded GET with the caller's total timeout.
    ///
    /// The URL must be absolute `https` with no userinfo. Redirects are refused,
    /// a non-`200` status is returned with an empty body, and a `200` body is
    /// read only up to [`MAX_HTTP_RESPONSE_BYTES`] plus one overflow byte.
    pub fn get(
        &self,
        url: &str,
        accept: &str,
        timeout: Duration,
    ) -> Result<BoundedHttpGetResponse, BoundedHttpGetError> {
        checked_url(url)?;
        let response = self
            .request(url, accept, timeout)
            .send()
            .map_err(|_| BoundedHttpGetError::Unavailable)?;
        // The header instant, not the request start, anchors an HTTP-date
        // `Retry-After`; measuring after `send` excludes network latency.
        let received_at = SystemTime::now();
        let status = response.status().as_u16();
        let retry_after = parse_retry_after(response.headers(), received_at);
        let declared = response.content_length();
        finish_response(status, retry_after, declared, response)
    }
}

fn checked_url(value: &str) -> Result<reqwest::Url, BoundedHttpGetError> {
    let url = reqwest::Url::parse(value).map_err(|_| BoundedHttpGetError::InsecureOrigin)?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return Err(BoundedHttpGetError::InsecureOrigin);
    }
    Ok(url)
}

fn finish_response(
    status: u16,
    retry_after: Option<Duration>,
    declared: Option<u64>,
    reader: impl Read,
) -> Result<BoundedHttpGetResponse, BoundedHttpGetError> {
    if status != 200 {
        return Ok(BoundedHttpGetResponse::with_retry_after(
            status,
            Vec::new(),
            retry_after,
        ));
    }
    let body = read_bounded(reader, declared)?;
    Ok(BoundedHttpGetResponse::with_retry_after(
        status,
        body,
        retry_after,
    ))
}

/// Parse one `Retry-After` value against the instant its headers arrived.
///
/// Only an all-digit `delay-seconds` value is treated as numeric; signs,
/// fractions and surrounding text fall through to the date parser and then to
/// `None`. Any of the three RFC 9110 HTTP-date forms is resolved to the delay
/// from `received_at`, so an expired date is a valid zero wait rather than an
/// unusable value. `httpdate` uses a fixed RFC 850 two-digit-year window:
/// `70..=99` maps to `1970..=1999` and `00..=69` maps to `2000..=2069`. RFC
/// 9110 instead uses a sliding 50-year window anchored to receipt time, so the
/// two rules can resolve the same two-digit year to different dates; this
/// parser follows the fixed window, and a value it produces may still be
/// decades in the future. Every parsed value is advisory and must be bounded by
/// orchestration before use. The receipt instant is a parameter, never a clock
/// read, so tests stay deterministic.
fn parse_retry_after(headers: &HeaderMap, received_at: SystemTime) -> Option<Duration> {
    let value = headers.get(RETRY_AFTER)?.to_str().ok()?;
    if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        return value.parse::<u64>().ok().map(Duration::from_secs);
    }
    let retry_at = httpdate::parse_http_date(value).ok()?;
    // A date at or before receipt is valid but already expired. Represent it as
    // zero instead of discarding it, so the policy owner's floor alone decides
    // the wait and "expired" never collapses into "malformed".
    Some(
        retry_at
            .duration_since(received_at)
            .unwrap_or(Duration::ZERO),
    )
}

fn read_bounded(reader: impl Read, declared: Option<u64>) -> Result<Vec<u8>, BoundedHttpGetError> {
    if declared.is_some_and(|length| length > MAX_HTTP_RESPONSE_BYTES as u64) {
        return Err(BoundedHttpGetError::ResponseTooLarge);
    }
    let mut body = Vec::new();
    reader
        .take(MAX_HTTP_RESPONSE_BYTES as u64 + 1)
        .read_to_end(&mut body)
        .map_err(|_| BoundedHttpGetError::Unavailable)?;
    if body.len() > MAX_HTTP_RESPONSE_BYTES {
        return Err(BoundedHttpGetError::ResponseTooLarge);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;
    use std::{io, time::UNIX_EPOCH};

    #[test]
    fn bounded_read_refuses_declared_and_observed_over_cap() {
        assert_eq!(
            read_bounded(
                io::Cursor::new(vec![b' '; 4]),
                Some(MAX_HTTP_RESPONSE_BYTES as u64 + 1),
            )
            .unwrap_err(),
            BoundedHttpGetError::ResponseTooLarge
        );

        let at_cap = read_bounded(
            io::Cursor::new(vec![b' '; MAX_HTTP_RESPONSE_BYTES]),
            Some(MAX_HTTP_RESPONSE_BYTES as u64),
        )
        .unwrap();
        assert_eq!(at_cap.len(), MAX_HTTP_RESPONSE_BYTES);

        assert_eq!(
            read_bounded(
                io::Cursor::new(vec![b' '; MAX_HTTP_RESPONSE_BYTES + 1]),
                None,
            )
            .unwrap_err(),
            BoundedHttpGetError::ResponseTooLarge
        );
    }

    #[test]
    fn read_errors_are_generic_unavailability() {
        struct FailingReader;

        impl Read for FailingReader {
            fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("provider text"))
            }
        }

        assert_eq!(
            read_bounded(FailingReader, None).unwrap_err(),
            BoundedHttpGetError::Unavailable
        );
    }

    #[test]
    fn failure_status_is_preserved_without_reading_an_irrelevant_body() {
        struct UnreadableBody;

        impl Read for UnreadableBody {
            fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
                panic!("a non-200 body must not be read");
            }
        }

        for status in [301, 302, 400, 404, 410, 429, 500, 503] {
            let response = finish_response(
                status,
                Some(Duration::from_secs(7)),
                Some(MAX_HTTP_RESPONSE_BYTES as u64 + 1),
                UnreadableBody,
            )
            .unwrap();

            assert_eq!(response.status(), status);
            assert!(response.body().is_empty());
            assert_eq!(response.retry_after(), Some(Duration::from_secs(7)));
        }
    }

    /// `Sun, 06 Nov 1994 08:49:37 GMT` as whole seconds since the epoch.
    const SAMPLE_AT: u64 = 784_111_777;

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    fn retry_after_header(value: &'static str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, HeaderValue::from_static(value));
        headers
    }

    #[test]
    fn numeric_retry_after_is_typed_and_malformed_values_become_none() {
        let received_at = at(SAMPLE_AT);

        assert_eq!(parse_retry_after(&HeaderMap::new(), received_at), None);

        assert_eq!(
            parse_retry_after(&retry_after_header("42"), received_at),
            Some(Duration::from_secs(42))
        );

        assert_eq!(
            parse_retry_after(&retry_after_header("0"), received_at),
            Some(Duration::ZERO)
        );

        for malformed in [
            "later",
            "-1",
            "+1",
            "1.5",
            "",
            "18446744073709551616", // all digits, but wider than `u64`
        ] {
            assert_eq!(
                parse_retry_after(&retry_after_header(malformed), received_at),
                None,
                "{malformed:?}"
            );
        }
    }

    #[test]
    fn http_date_retry_after_accepts_every_rfc9110_form() {
        for value in [
            "Sun, 06 Nov 1994 08:49:37 GMT",  // IMF-fixdate
            "Sunday, 06-Nov-94 08:49:37 GMT", // obsolete RFC 850
            "Sun Nov  6 08:49:37 1994",       // ANSI C asctime
        ] {
            assert_eq!(
                parse_retry_after(&retry_after_header(value), at(SAMPLE_AT - 10)),
                Some(Duration::from_secs(10)),
                "{value:?}"
            );
        }
    }

    #[test]
    fn rfc850_two_digit_years_use_the_fixed_1970_to_2069_window() {
        // `httpdate` maps 70..=99 to 1970..=1999 and 00..=69 to 2000..=2069.
        // Assert the resolved delay from the epoch so a `None` parse cannot
        // stand in for a value; both sides of the 69/70 boundary are covered.
        for (obsolete, expected) in [
            ("Friday, 06-Nov-70 08:49:37 GMT", 26_729_377), // 1970
            ("Sunday, 06-Nov-77 08:49:37 GMT", 247_654_177), // 1977
            ("Sunday, 06-Nov-94 08:49:37 GMT", 784_111_777), // 1994
            ("Wednesday, 06-Nov-69 08:49:37 GMT", 3_150_953_377), // 2069
        ] {
            assert_eq!(
                parse_retry_after(&retry_after_header(obsolete), at(0)),
                Some(Duration::from_secs(expected)),
                "{obsolete:?}"
            );
        }
    }

    #[test]
    fn http_date_retry_after_is_relative_to_the_injected_receipt_time() {
        let headers = retry_after_header("Sun, 06 Nov 1994 08:49:37 GMT");

        // Ten seconds before the advertised instant: exactly ten seconds remain.
        assert_eq!(
            parse_retry_after(&headers, at(SAMPLE_AT - 10)),
            Some(Duration::from_secs(10))
        );

        // The receipt instant keeps sub-second precision.
        assert_eq!(
            parse_retry_after(
                &headers,
                UNIX_EPOCH + Duration::from_millis(SAMPLE_AT * 1000 - 10_500),
            ),
            Some(Duration::from_millis(10_500))
        );

        // At the advertised instant the date is expired: a deliberate zero wait.
        assert_eq!(
            parse_retry_after(&headers, at(SAMPLE_AT)),
            Some(Duration::ZERO)
        );

        // A date already in the past stays valid and zero, never `None`.
        assert_eq!(
            parse_retry_after(&headers, at(SAMPLE_AT + 3_600)),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn unusable_http_dates_stay_none() {
        let received_at = at(SAMPLE_AT);

        for malformed in [
            "Sun, 06 Nov 1994 08:49:37",     // no zone
            "Sun, 31 Feb 1994 08:49:37 GMT", // impossible date
            "1994-11-06T08:49:37Z",          // not an HTTP-date
            "soon",
        ] {
            assert_eq!(
                parse_retry_after(&retry_after_header(malformed), received_at),
                None,
                "{malformed:?}"
            );
        }
    }

    #[test]
    fn get_accepts_only_absolute_https_without_userinfo() {
        for accepted in [
            "https://api.modrinth.com/v2/search",
            "https://example.invalid/path?query=1",
        ] {
            assert!(checked_url(accepted).is_ok(), "{accepted:?}");
        }

        for refused in [
            "http://api.modrinth.com/v2/search",
            "https://user:secret@api.modrinth.com/v2/search",
            "https://user@api.modrinth.com/v2/search",
            "api.modrinth.com/v2/search",
            "",
        ] {
            assert_eq!(
                checked_url(refused).unwrap_err(),
                BoundedHttpGetError::InsecureOrigin,
                "{refused:?}"
            );
        }
    }

    #[test]
    fn concrete_get_configures_bounded_request_without_sending() {
        // Source-review gate: reqwest exposes no getters for the client's
        // User-Agent, HTTPS-only, redirect-refusal, referer, proxy, retry,
        // connect-timeout or total-timeout options, so those are reviewed in
        // `client_builder` above. The built request's fixed URL, method,
        // headers and timeout stay asserted here through stable public API.
        let get = BoundedHttpGet::new("Carbon-Desktop-catalog-search").unwrap();
        let built = get
            .request(
                "https://api.modrinth.com/v2/search?query=forest",
                "application/json",
                HTTPS_REQUEST_TIMEOUT,
            )
            .build()
            .unwrap();

        assert_eq!(built.method(), reqwest::Method::GET);
        assert_eq!(built.url().scheme(), "https");
        assert_eq!(
            built.url().as_str(),
            "https://api.modrinth.com/v2/search?query=forest"
        );
        assert_eq!(built.timeout(), Some(&HTTPS_REQUEST_TIMEOUT));
        let accept = &built.headers()[ACCEPT];
        assert_eq!(accept, "application/json");
    }
}
