//! Transport one canonical search descriptor to a bounded, typed response.
//!
//! [`SearchService`] is the single-attempt boundary between a fixed
//! [`SearchDescriptor`] and [`crate::handle_search_response`]. It takes the
//! transport as an injected [`SearchTransport`], so tests and offline callers
//! verify request and response handling without opening a socket. The concrete
//! [`HttpSearchTransport`] is the only type here that can perform network I/O;
//! constructing or calling it is not authorization to contact the live provider.
//!
//! The transport requests only the descriptor's already-fixed HTTPS URL and
//! accepts no origin, path, query or header from the caller. It refuses
//! redirects instead of following them, applies a five-second connect timeout
//! and the service's total request timeout, pre-checks a declared
//! `Content-Length` on a `200`, reads at most [`MAX_SEARCH_RESPONSE_BYTES`] plus
//! one byte, and refuses the response if that extra byte arrives. A non-`200`
//! status is returned without reading its body, so a failure status is never
//! replaced by a body-read error.
//!
//! ## Retry and rate-limit ownership
//!
//! This module performs exactly one transport attempt. It does not sleep,
//! retry, back off or cache, and it applies no rate-limit floor. It does carry
//! a typed, already-parsed `Retry-After` value on [`SearchTransportResponse`]
//! and through [`SearchAttempt`] so a caller can apply policy. That policy is
//! owned outside this one-attempt seam: the 30-second HTTP 429 floor, the
//! 60-second HTTP 5xx delay, the bounded fallback for missing or malformed
//! `Retry-After`, the single 5xx retry and the no-retry rule for HTTP 410 (see
//! `docs/catalog-modrinth.md`). Keeping the policy out of this seam prevents
//! one transport attempt from silently becoming a retry loop.
//!
//! It performs no cache, credential, install or compatibility work. Failures
//! never include the query, URL, response body or provider text.

use crate::{
    handle_search_response, SearchDescriptor, SearchResponse, SearchResponseError,
    SearchResponseInput, MAX_SEARCH_RESPONSE_BYTES,
};
use reqwest::header::{HeaderMap, ACCEPT, RETRY_AFTER};
use std::{error::Error, fmt, io::Read, time::Duration};

/// The maximum time allowed to establish the HTTPS connection.
pub const SEARCH_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// The total request budget for one search page.
pub const SEARCH_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// A typed transport failure that carries no provider-controlled text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchTransportError {
    /// No HTTP status was received: DNS, connect, TLS, timeout or truncated read.
    Unavailable,
    /// The declared or observed body exceeds [`MAX_SEARCH_RESPONSE_BYTES`].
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
    /// A body larger than [`MAX_SEARCH_RESPONSE_BYTES`] is still rejected by
    /// [`SearchService`] through the shared response parser, so the cap stays
    /// enforced at both the transport and parser boundaries.
    pub fn new(status: u16, body: Vec<u8>) -> Self {
        Self::with_retry_after(status, body, None)
    }

    /// Build a response that also carries the provider's already-parsed
    /// `Retry-After` advice.
    ///
    /// The value is advisory. Neither this response nor the one-attempt service
    /// sleeps or applies the rate-limit floor; that policy belongs to the
    /// caller's orchestration layer.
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

    /// Provider `Retry-After` advice in seconds, already parsed from the header.
    ///
    /// `None` means the header was absent or malformed; the policy owner
    /// supplies the bounded fallback. A syntactically valid value is preserved
    /// unchanged, even when the caller's floor will later raise it.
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
    /// The declared or observed body exceeds [`MAX_SEARCH_RESPONSE_BYTES`].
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
    /// advice. Apply the rate-limit floor, fallback and retry policy outside
    /// this type so one attempt cannot become an unbounded retry loop.
    pub fn attempt(&self, request: &SearchDescriptor) -> Result<SearchAttempt, SearchServiceError> {
        let response = self
            .transport
            .get(request, SEARCH_REQUEST_TIMEOUT)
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
    client: reqwest::blocking::Client,
}

impl HttpSearchTransport {
    fn client_builder() -> reqwest::blocking::ClientBuilder {
        reqwest::blocking::Client::builder()
            .user_agent("Carbon-Desktop-catalog-search")
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .no_proxy()
            .retry(reqwest::retry::never())
            .connect_timeout(SEARCH_CONNECT_TIMEOUT)
            .timeout(SEARCH_REQUEST_TIMEOUT)
    }

    /// Build the HTTPS client without opening a connection.
    pub fn new() -> Result<Self, SearchTransportError> {
        let client = Self::client_builder()
            .build()
            .map_err(|_| SearchTransportError::Unavailable)?;
        Ok(Self { client })
    }

    fn request(
        &self,
        request: &SearchDescriptor,
        timeout: Duration,
    ) -> reqwest::blocking::RequestBuilder {
        self.client
            .get(request.url())
            .header(ACCEPT, "application/json")
            .timeout(timeout)
    }
}

impl SearchTransport for HttpSearchTransport {
    fn get(
        &self,
        request: &SearchDescriptor,
        timeout: Duration,
    ) -> Result<SearchTransportResponse, SearchTransportError> {
        let response = self
            .request(request, timeout)
            .send()
            .map_err(|_| SearchTransportError::Unavailable)?;
        let status = response.status().as_u16();
        let retry_after = parse_retry_after(response.headers());
        let declared = response.content_length();
        finish_response(status, retry_after, declared, response)
    }
}

fn finish_response(
    status: u16,
    retry_after: Option<Duration>,
    declared: Option<u64>,
    reader: impl Read,
) -> Result<SearchTransportResponse, SearchTransportError> {
    if status != 200 {
        return Ok(SearchTransportResponse::with_retry_after(
            status,
            Vec::new(),
            retry_after,
        ));
    }
    let body = read_bounded(reader, declared)?;
    Ok(SearchTransportResponse::with_retry_after(
        status,
        body,
        retry_after,
    ))
}

fn parse_retry_after(headers: &HeaderMap) -> Option<Duration> {
    headers
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .map(Duration::from_secs)
}

fn read_bounded(reader: impl Read, declared: Option<u64>) -> Result<Vec<u8>, SearchTransportError> {
    if declared.is_some_and(|length| length > MAX_SEARCH_RESPONSE_BYTES as u64) {
        return Err(SearchTransportError::ResponseTooLarge);
    }
    let mut body = Vec::new();
    reader
        .take(MAX_SEARCH_RESPONSE_BYTES as u64 + 1)
        .read_to_end(&mut body)
        .map_err(|_| SearchTransportError::Unavailable)?;
    if body.len() > MAX_SEARCH_RESPONSE_BYTES {
        return Err(SearchTransportError::ResponseTooLarge);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_compat::ContentKind;
    use reqwest::header::HeaderValue;
    use serde_json::json;
    use std::{
        cell::{Cell, RefCell},
        io,
    };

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
    fn bounded_read_refuses_declared_and_observed_over_cap() {
        assert_eq!(
            read_bounded(
                io::Cursor::new(vec![b' '; 4]),
                Some(MAX_SEARCH_RESPONSE_BYTES as u64 + 1),
            )
            .unwrap_err(),
            SearchTransportError::ResponseTooLarge
        );

        let at_cap = read_bounded(
            io::Cursor::new(vec![b' '; MAX_SEARCH_RESPONSE_BYTES]),
            Some(MAX_SEARCH_RESPONSE_BYTES as u64),
        )
        .unwrap();
        assert_eq!(at_cap.len(), MAX_SEARCH_RESPONSE_BYTES);

        assert_eq!(
            read_bounded(
                io::Cursor::new(vec![b' '; MAX_SEARCH_RESPONSE_BYTES + 1]),
                None,
            )
            .unwrap_err(),
            SearchTransportError::ResponseTooLarge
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
            SearchTransportError::Unavailable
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
                Some(MAX_SEARCH_RESPONSE_BYTES as u64 + 1),
                UnreadableBody,
            )
            .unwrap();

            assert_eq!(response.status(), status);
            assert!(response.body().is_empty());
            assert_eq!(response.retry_after(), Some(Duration::from_secs(7)));
        }
    }

    #[test]
    fn retry_after_is_typed_and_malformed_values_become_none() {
        let mut headers = HeaderMap::new();
        assert_eq!(parse_retry_after(&headers), None);

        headers.insert(RETRY_AFTER, HeaderValue::from_static("42"));
        assert_eq!(parse_retry_after(&headers), Some(Duration::from_secs(42)));

        headers.insert(RETRY_AFTER, HeaderValue::from_static("0"));
        assert_eq!(parse_retry_after(&headers), Some(Duration::ZERO));

        for malformed in ["later", "-1", "1.5", ""] {
            headers.insert(RETRY_AFTER, HeaderValue::from_static(malformed));
            assert_eq!(parse_retry_after(&headers), None, "{malformed:?}");
        }
    }

    #[test]
    fn concrete_transport_configures_bounded_request_without_sending() {
        // Source-review gate: reqwest exposes no getters for the client's
        // User-Agent, HTTPS-only, redirect-refusal, referer, proxy, retry,
        // connect-timeout or total-timeout options, so those are reviewed in
        // `client_builder` above. The built request's fixed URL, method,
        // headers and timeout stay asserted here through stable public API.
        let transport = HttpSearchTransport::new().unwrap();
        let request = descriptor(0, 20);
        let built = transport
            .request(&request, SEARCH_REQUEST_TIMEOUT)
            .build()
            .unwrap();

        assert_eq!(built.method(), reqwest::Method::GET);
        assert_eq!(built.url().scheme(), "https");
        assert_eq!(built.url().as_str(), request.url());
        assert_eq!(built.timeout(), Some(&SEARCH_REQUEST_TIMEOUT));
        let accept = &built.headers()[ACCEPT];
        assert_eq!(accept, "application/json");
    }
}
