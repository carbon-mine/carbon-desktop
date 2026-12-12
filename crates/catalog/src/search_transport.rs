//! Transport one canonical search descriptor to a bounded, typed response.
//!
//! [`SearchService`] is the single-attempt boundary between a fixed
//! [`SearchDescriptor`] and [`crate::handle_search_response`]. It takes the
//! transport as an injected [`SearchTransport`], so tests and offline callers
//! verify request and response handling without opening a socket. The concrete
//! [`HttpSearchTransport`] delegates network I/O to
//! [`crate::http::BoundedHttpGet`]; constructing or calling the transport is not
//! authorization to contact the live provider.
//!
//! The transport requests only the descriptor's already-fixed HTTPS URL and
//! accepts no origin, path, query or header from the caller. The bounded GET
//! core is [`crate::http::BoundedHttpGet`]: this module keeps the Modrinth
//! search request shape and delegates redirect refusal, the five-second
//! connect timeout, the total request budget, the declared and observed
//! `Content-Length` check, the one-mebibyte cap plus one overflow byte, and
//! `Retry-After` parsing to it. A non-`200` status is returned without reading
//! its body, so a failure status is never replaced by a body-read error.
//!
//! ## Retry and rate-limit ownership
//!
//! This module performs exactly one transport attempt. It does not sleep,
//! retry, back off or cache, and it applies no rate-limit floor or ceiling. It
//! does carry a typed, already-parsed `Retry-After` value on
//! [`SearchTransportResponse`] and through [`SearchAttempt`] so orchestration
//! can apply policy. Numeric seconds and all three RFC 9110 HTTP-date forms
//! (the preferred `IMF-fixdate` plus the obsolete RFC 850 and asctime
//! spellings) are accepted through the vetted, zero-dependency `httpdate`
//! parser. `httpdate` resolves an RFC 850 two-digit year with a fixed
//! 1970..=2069 window: `70..=99` means `1970..=1999` and `00..=69` means
//! `2000..=2069`. RFC 9110 instead uses a sliding 50-year window anchored to
//! receipt time, so the two rules can resolve the same two-digit year to
//! different dates; this parser follows the fixed window rather than
//! re-implementing the sliding rule. A date is resolved against the instant the
//! response headers were received, and that instant is a parameter of the
//! parser rather than a clock read, so tests are deterministic. A valid date
//! at or before receipt time is represented deliberately as `Duration::ZERO`,
//! keeping "expired" distinct from "unusable syntax", which stays `None`.
//! Every advisory value, numeric or dated, is input to the caller's policy and
//! must be bounded before use: the policy is owned outside this one-attempt
//! seam, including the 30-second HTTP
//! 429 floor, the 60-second HTTP 5xx minimum, the bounded fallback for missing
//! or malformed `Retry-After`, the single 5xx retry and the no-retry rule for
//! HTTP 410 (see `docs/catalog-modrinth.md`). Keeping the policy out of this
//! seam prevents one transport attempt from silently becoming a retry loop.
//!
//! It performs no cache, credential, install or compatibility work. Failures
//! never include the query, URL, response body or provider text.

use crate::{
    handle_search_response, http::BoundedHttpGet, SearchDescriptor, SearchResponse,
    SearchResponseError, SearchResponseInput,
};
use std::{error::Error, fmt, time::Duration};

/// The maximum time allowed to establish the HTTPS connection.
pub const SEARCH_CONNECT_TIMEOUT: Duration = crate::http::HTTPS_CONNECT_TIMEOUT;

/// The total request budget for one search page.
pub const SEARCH_REQUEST_TIMEOUT: Duration = crate::http::HTTPS_REQUEST_TIMEOUT;

/// A typed transport failure that carries no provider-controlled text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchTransportError {
    /// No HTTP status was received: DNS, connect, TLS, timeout or truncated read.
    Unavailable,
    /// The declared or observed body exceeds
    /// [`MAX_HTTP_RESPONSE_BYTES`](crate::http::MAX_HTTP_RESPONSE_BYTES).
    ResponseTooLarge,
}

impl fmt::Display for SearchTransportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Unavailable => "catalog search is temporarily unavailable",
            Self::ResponseTooLarge => "search response exceeds the 1 MiB page limit",
        })
    }
}

impl Error for SearchTransportError {}

impl From<crate::http::BoundedHttpGetError> for SearchTransportError {
    fn from(error: crate::http::BoundedHttpGetError) -> Self {
        match error {
            crate::http::BoundedHttpGetError::Unavailable => Self::Unavailable,
            crate::http::BoundedHttpGetError::ResponseTooLarge => Self::ResponseTooLarge,
            // The descriptor always builds an absolute `https` URL, so an
            // insecure origin is a caller bug with no caller-visible variant.
            crate::http::BoundedHttpGetError::InsecureOrigin => Self::Unavailable,
        }
    }
}

/// One received response whose body the transport has already bounded.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchTransportResponse {
    status: u16,
    body: Vec<u8>,
    retry_after: Option<Duration>,
}

impl SearchTransportResponse {
    /// Build a response from an HTTP status and bytes with no retry advice.
    ///
    /// A body larger than
    /// [`MAX_SEARCH_RESPONSE_BYTES`](crate::MAX_SEARCH_RESPONSE_BYTES) is still
    /// rejected by [`SearchService`] through the shared response parser, so the
    /// cap stays enforced at both the transport and parser boundaries.
    pub fn new(status: u16, body: Vec<u8>) -> Self {
        Self::with_retry_after(status, body, None)
    }

    /// Build a response that also carries the provider's already-parsed
    /// `Retry-After` advice.
    ///
    /// The value is advisory. Neither this response nor the one-attempt service
    /// sleeps or applies a rate-limit floor or ceiling; the caller's
    /// orchestration layer owns that policy and must bound the value before use.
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

/// Injected HTTP-shaped transport for one search page.
///
/// Implementations perform exactly one attempt. They may carry a typed
/// `Retry-After` value but must not sleep, retry or apply rate-limit policy.
pub trait SearchTransport {
    /// Request the descriptor's exact URL and return one already-bounded
    /// response. Implementations must not follow redirects, and must return a
    /// non-`200` status without reading its body.
    fn get(
        &self,
        request: &SearchDescriptor,
        timeout: Duration,
    ) -> Result<SearchTransportResponse, SearchTransportError>;
}

/// A typed reason one search did not produce a page or a status outcome.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchServiceError {
    /// No HTTP status was received.
    Unavailable,
    /// The declared or observed body exceeds
    /// [`MAX_HTTP_RESPONSE_BYTES`](crate::http::MAX_HTTP_RESPONSE_BYTES).
    ResponseTooLarge,
    /// A response was received but could not become a valid page.
    Response(SearchResponseError),
}

impl From<SearchTransportError> for SearchServiceError {
    fn from(error: SearchTransportError) -> Self {
        match error {
            SearchTransportError::Unavailable => Self::Unavailable,
            SearchTransportError::ResponseTooLarge => Self::ResponseTooLarge,
        }
    }
}

impl From<SearchResponseError> for SearchServiceError {
    fn from(error: SearchResponseError) -> Self {
        match error {
            SearchResponseError::ResponseTooLarge => Self::ResponseTooLarge,
            error => Self::Response(error),
        }
    }
}

impl fmt::Display for SearchServiceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => formatter.write_str("catalog search is temporarily unavailable"),
            Self::ResponseTooLarge => {
                formatter.write_str("search response exceeds the 1 MiB page limit")
            }
            Self::Response(error) => write!(formatter, "search response is invalid: {error}"),
        }
    }
}

impl Error for SearchServiceError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Response(error) => Some(error),
            Self::Unavailable | Self::ResponseTooLarge => None,
        }
    }
}

/// One completed search attempt: the parser outcome plus any `Retry-After`
/// advice. It deliberately carries no retry schedule.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchAttempt {
    response: SearchResponse,
    retry_after: Option<Duration>,
}

impl SearchAttempt {
    pub fn response(&self) -> &SearchResponse {
        &self.response
    }

    /// Provider `Retry-After` advice, preserved unchanged from the transport.
    /// Orchestration must bound it before use.
    pub fn retry_after(&self) -> Option<Duration> {
        self.retry_after
    }

    pub fn into_response(self) -> SearchResponse {
        self.response
    }
}

/// The named single-attempt boundary between one fixed search descriptor and
/// its parser. It owns no retry, rate-limit, backoff or cache policy.
#[derive(Clone, Debug)]
pub struct SearchService<T> {
    transport: T,
}

impl<T: SearchTransport> SearchService<T> {
    /// Use an injected transport. Offline tests provide a fixture here.
    pub fn new(transport: T) -> Self {
        Self { transport }
    }

    /// Perform exactly one transport request and one parse.
    ///
    /// The returned [`SearchAttempt`] preserves any provider `Retry-After`
    /// advice. Apply the rate-limit floor, deadline bound, fallback and retry
    /// policy outside this type so one attempt cannot become an unbounded retry
    /// loop.
    pub fn attempt(&self, request: &SearchDescriptor) -> Result<SearchAttempt, SearchServiceError> {
        self.attempt_with_timeout(request, SEARCH_REQUEST_TIMEOUT)
    }

    pub(crate) fn attempt_with_timeout(
        &self,
        request: &SearchDescriptor,
        timeout: Duration,
    ) -> Result<SearchAttempt, SearchServiceError> {
        let response = self
            .transport
            .get(request, timeout)
            .map_err(SearchServiceError::from)?;
        let retry_after = response.retry_after();
        let response = handle_search_response(
            request,
            SearchResponseInput::new(response.status(), response.body()),
        )
        .map_err(SearchServiceError::from)?;
        Ok(SearchAttempt {
            response,
            retry_after,
        })
    }
}

impl SearchService<HttpSearchTransport> {
    /// Build the concrete HTTPS transport without sending a request.
    pub fn http() -> Result<Self, SearchTransportError> {
        HttpSearchTransport::new().map(Self::new)
    }
}

/// The only concrete transport: HTTPS to the descriptor's fixed URL.
pub struct HttpSearchTransport {
    http: BoundedHttpGet,
}

/// The one `Accept` value this transport sends.
const SEARCH_ACCEPT: &str = "application/json";

impl HttpSearchTransport {
    /// Build the HTTPS client without opening a connection.
    pub fn new() -> Result<Self, SearchTransportError> {
        BoundedHttpGet::new("Carbon-Desktop-catalog-search")
            .map(|http| Self { http })
            .map_err(SearchTransportError::from)
    }

    /// The exact URL and `Accept` value sent for one descriptor. Kept separate
    /// from [`BoundedHttpGet::get`] so a test can build the request object
    /// without a socket while the validated `get` path stays the only sender.
    fn request_target(request: &SearchDescriptor) -> (&str, &'static str) {
        (request.url(), SEARCH_ACCEPT)
    }
}

impl SearchTransport for HttpSearchTransport {
    fn get(
        &self,
        request: &SearchDescriptor,
        timeout: Duration,
    ) -> Result<SearchTransportResponse, SearchTransportError> {
        let (url, accept) = Self::request_target(request);
        let response = self
            .http
            .get(url, accept, timeout)
            .map_err(SearchTransportError::from)?;
        let status = response.status();
        let retry_after = response.retry_after();
        Ok(SearchTransportResponse::with_retry_after(
            status,
            response.into_body(),
            retry_after,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MAX_SEARCH_RESPONSE_BYTES;
    use carbon_compat::ContentKind;
    use serde_json::json;
    use std::cell::{Cell, RefCell};

    fn descriptor(offset: u64, limit: u64) -> SearchDescriptor {
        SearchDescriptor::new("forest", ContentKind::Mod, None, None, offset, limit).unwrap()
    }

    fn page(offset: u64, limit: u64, total_hits: u64) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "hits": [{
                "project_id": "P8xYz123",
                "project_type": "mod",
                "title": "Synthetic forest",
                "description": "A synthetic project.",
                "author": "fixture_author"
            }],
            "offset": offset,
            "limit": limit,
            "total_hits": total_hits
        }))
        .unwrap()
    }

    struct Fixture {
        response: Result<SearchTransportResponse, SearchTransportError>,
        seen: RefCell<Option<(String, Duration)>>,
        calls: Cell<usize>,
    }

    impl Fixture {
        fn response(response: SearchTransportResponse) -> Self {
            Self {
                response: Ok(response),
                seen: RefCell::new(None),
                calls: Cell::new(0),
            }
        }

        fn failure(error: SearchTransportError) -> Self {
            Self {
                response: Err(error),
                seen: RefCell::new(None),
                calls: Cell::new(0),
            }
        }
    }

    impl SearchTransport for Fixture {
        fn get(
            &self,
            request: &SearchDescriptor,
            timeout: Duration,
        ) -> Result<SearchTransportResponse, SearchTransportError> {
            self.calls.set(self.calls.get() + 1);
            *self.seen.borrow_mut() = Some((request.url().to_owned(), timeout));
            self.response.clone()
        }
    }

    #[test]
    fn service_connects_the_descriptor_to_the_bounded_parser_once() {
        let service = SearchService::new(Fixture::response(SearchTransportResponse::new(
            200,
            page(40, 100, 142),
        )));
        let request = descriptor(40, 100);
        let SearchResponse::Page(parsed) = service.attempt(&request).unwrap().into_response()
        else {
            panic!("expected a parsed page");
        };

        assert_eq!(parsed.offset(), 40);
        assert_eq!(parsed.limit(), 100);
        assert_eq!(parsed.next_offset(), Some(41));
        assert_eq!(service.transport.calls.get(), 1);
        assert_eq!(
            service.transport.seen.borrow().as_ref().unwrap().0.as_str(),
            request.url()
        );
        assert_eq!(
            service.transport.seen.borrow().as_ref().unwrap().1,
            SEARCH_REQUEST_TIMEOUT
        );
    }

    #[test]
    fn service_reuses_status_classification_and_does_not_follow_redirects() {
        for (status, expected) in [
            (429, SearchResponse::RateLimited),
            (500, SearchResponse::ProviderUnavailable),
            (503, SearchResponse::ProviderUnavailable),
            (410, SearchResponse::ClientUpdateRequired),
            (301, SearchResponse::Rejected(301)),
            (302, SearchResponse::Rejected(302)),
            (400, SearchResponse::Rejected(400)),
            (404, SearchResponse::Rejected(404)),
        ] {
            let service = SearchService::new(Fixture::response(SearchTransportResponse::new(
                status,
                Vec::new(),
            )));
            assert_eq!(
                service.attempt(&descriptor(0, 20)).unwrap().into_response(),
                expected
            );
        }
    }

    #[test]
    fn attempt_preserves_retry_after_without_applying_policy() {
        for (status, expected) in [
            (429, SearchResponse::RateLimited),
            (500, SearchResponse::ProviderUnavailable),
        ] {
            let service = SearchService::new(Fixture::response(
                SearchTransportResponse::with_retry_after(
                    status,
                    Vec::new(),
                    Some(Duration::from_secs(7)),
                ),
            ));
            let attempt = service.attempt(&descriptor(0, 20)).unwrap();

            assert_eq!(attempt.response(), &expected);
            assert_eq!(attempt.retry_after(), Some(Duration::from_secs(7)));
        }
    }

    #[test]
    fn service_requires_returned_paging_to_match_the_descriptor() {
        let service = SearchService::new(Fixture::response(SearchTransportResponse::new(
            200,
            page(0, 20, 2),
        )));

        assert_eq!(
            service.attempt(&descriptor(40, 100)).unwrap_err(),
            SearchServiceError::Response(SearchResponseError::PageMismatch)
        );
    }

    #[test]
    fn service_reuses_typed_page_errors() {
        let service = SearchService::new(Fixture::response(SearchTransportResponse::new(
            200,
            b"not json".to_vec(),
        )));

        assert_eq!(
            service.attempt(&descriptor(0, 20)).unwrap_err(),
            SearchServiceError::Response(SearchResponseError::Page(
                crate::SearchError::MalformedResponse
            ))
        );
    }

    #[test]
    fn service_refuses_an_oversized_body_before_parsing() {
        let service = SearchService::new(Fixture::response(SearchTransportResponse::new(
            200,
            vec![b' '; MAX_SEARCH_RESPONSE_BYTES + 1],
        )));

        assert_eq!(
            service.attempt(&descriptor(0, 20)).unwrap_err(),
            SearchServiceError::ResponseTooLarge
        );
    }

    #[test]
    fn transport_failures_do_not_reveal_the_query_or_provider() {
        let service = SearchService::new(Fixture::failure(SearchTransportError::Unavailable));
        let error = service.attempt(&descriptor(0, 20)).unwrap_err();

        assert_eq!(error, SearchServiceError::Unavailable);
        let message = error.to_string();
        assert!(!message.contains("forest"));
        assert!(!message.contains("modrinth"));
        assert!(!message.contains("https://"));
    }

    #[test]
    fn concrete_transport_forwards_the_descriptor_url_and_accept_header() {
        // Source-review gate: the client's User-Agent, HTTPS-only,
        // redirect-refusal, referer, proxy, retry and timeout options have no
        // public getters, so they stay reviewed in `client_builder`. This test
        // pins what the concrete transport forwards into its one request
        // without opening a socket.
        let transport = HttpSearchTransport::new().unwrap();
        let request = descriptor(40, 100);
        let (url, accept) = HttpSearchTransport::request_target(&request);

        assert_eq!(url, request.url());
        assert_eq!(accept, "application/json");

        let built = transport
            .http
            .request(url, accept, SEARCH_REQUEST_TIMEOUT)
            .build()
            .unwrap();

        assert_eq!(built.method(), reqwest::Method::GET);
        assert_eq!(built.url().as_str(), request.url());
        assert_eq!(built.timeout(), Some(&SEARCH_REQUEST_TIMEOUT));
        assert_eq!(
            &built.headers()[reqwest::header::ACCEPT],
            "application/json"
        );
    }
}
