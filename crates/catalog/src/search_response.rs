//! Convert one already-received, bounded Modrinth search response.
//!
//! This is a pure status and body companion to [`SearchDescriptor`]. It maps a
//! typed fake or transport-neutral response to a typed outcome, refuses an
//! over-cap body before parsing, reuses [`crate::parse_search_page`] for a
//! `200`, and requires the returned page offset and limit to equal the
//! descriptor's request paging. It opens no socket, sets no timeout, follows no
//! redirect, sends no header or credential, retries nothing and caches nothing.
//!
//! ## Adapter requirements
//!
//! The bounded GET core that produces [`SearchResponseInput`]
//! ([`crate::http::BoundedHttpGet`]) owns everything this seam deliberately does
//! not:
//!
//! - request the exact descriptor URL over HTTPS with one Carbon-identifying
//!   `User-Agent`, refusing every redirect instead of following one;
//! - enforce connect and total request timeouts;
//! - pre-check a declared `Content-Length`, then read at most
//!   [`MAX_SEARCH_RESPONSE_BYTES`] plus one byte and refuse the response if
//!   that extra byte arrives, so the buffer never exceeds the cap in memory;
//! - map DNS, connect, TLS, timeout and truncated-read failures to provider
//!   unavailability, since those never produce an HTTP status here;
//! - carry any provider `Retry-After` header as a typed, still-unbounded
//!   advisory through the one-attempt transport boundary. The core enforces
//!   only fixed timeouts (five-second connect, 15-second total request); there
//!   is no cancellation and no remaining-request deadline. A future caller
//!   orchestration layer owns the rate-limit floor, deadline bound, fallback,
//!   retry and cache policy and must bound every advisory before use. None of
//!   that policy is implemented here; this module carries no retry schedule and
//!   no credential.

use crate::{
    parse_search_page, SearchDescriptor, SearchError, SearchPage, MAX_SEARCH_RESPONSE_BYTES,
};
use std::{error::Error, fmt};

/// One already-received response, bounded by the caller before conversion.
///
/// The body is a slice rather than a reader on purpose: this seam never reads a
/// stream. A future streaming adapter can enforce the cap while filling a
/// buffer and then pass that buffer here unchanged.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SearchResponseInput<'a> {
    status: u16,
    body: &'a [u8],
}

impl<'a> SearchResponseInput<'a> {
    /// Build a response input from an HTTP status and already-bounded bytes.
    ///
    /// The body is not copied. A caller that streams must stop at
    /// [`MAX_SEARCH_RESPONSE_BYTES`] and pass no larger buffer.
    pub const fn new(status: u16, body: &'a [u8]) -> Self {
        Self { status, body }
    }

    pub const fn status(&self) -> u16 {
        self.status
    }

    pub const fn body(&self) -> &'a [u8] {
        self.body
    }
}

/// A structured result of one search response.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SearchResponse {
    /// HTTP 200 with one page whose offset and limit match the request.
    Page(SearchPage),
    /// HTTP 429. This unit variant records only the status; it does not carry
    /// the provider's `Retry-After` value. The parsed, still-unbounded advisory
    /// is carried by [`crate::SearchAttempt`] across the one-attempt transport
    /// boundary, which enforces only fixed timeouts (five-second connect,
    /// 15-second total request) with no cancellation and no remaining-request
    /// deadline. The rate-limit floor, deadline bound and retry belong to a
    /// future caller orchestration layer that must bound every advisory before
    /// use.
    RateLimited,
    /// HTTP 5xx. The adapter may treat this as a temporary provider failure.
    ProviderUnavailable,
    /// HTTP 410. The client must be updated; the adapter must not retry.
    ClientUpdateRequired,
    /// Any other non-200 status. The body was not parsed.
    Rejected(u16),
}

/// A typed reason a search response could not become a page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchResponseError {
    /// The body exceeds [`MAX_SEARCH_RESPONSE_BYTES`] and was not parsed.
    ResponseTooLarge,
    /// The returned offset or limit differs from the request descriptor.
    PageMismatch,
    /// The 200 body is not one valid bounded search page.
    Page(SearchError),
}

impl fmt::Display for SearchResponseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ResponseTooLarge => {
                formatter.write_str("search response exceeds the 1 MiB page limit")
            }
            Self::PageMismatch => {
                formatter.write_str("search page offset or limit does not match the request")
            }
            Self::Page(error) => write!(formatter, "search response page is invalid: {error}"),
        }
    }
}

impl Error for SearchResponseError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Page(error) => Some(error),
            Self::ResponseTooLarge | Self::PageMismatch => None,
        }
    }
}

/// Convert one bounded response against the descriptor that requested it.
///
/// The body cap is checked before any status mapping or JSON parsing. A `200`
/// is parsed by [`crate::parse_search_page`] and then checked against the
/// descriptor's offset and limit. Other statuses are mapped without parsing
/// the body.
pub fn handle_search_response(
    request: &SearchDescriptor,
    response: SearchResponseInput<'_>,
) -> Result<SearchResponse, SearchResponseError> {
    if response.body().len() > MAX_SEARCH_RESPONSE_BYTES {
        return Err(SearchResponseError::ResponseTooLarge);
    }
    match response.status() {
        200 => {
            let page = parse_search_page(response.body()).map_err(SearchResponseError::Page)?;
            if page.offset() != request.offset() || page.limit() != request.limit() {
                return Err(SearchResponseError::PageMismatch);
            }
            Ok(SearchResponse::Page(page))
        }
        429 => Ok(SearchResponse::RateLimited),
        410 => Ok(SearchResponse::ClientUpdateRequired),
        500..=599 => Ok(SearchResponse::ProviderUnavailable),
        status => Ok(SearchResponse::Rejected(status)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_compat::ContentKind;
    use serde_json::json;

    fn request(offset: u64, limit: u64) -> SearchDescriptor {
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

    #[test]
    fn matching_page_is_returned_with_request_paging() {
        let response = handle_search_response(
            &request(40, 100),
            SearchResponseInput::new(200, &page(40, 100, 142)),
        )
        .unwrap();
        let SearchResponse::Page(page) = response else {
            panic!("expected a parsed page");
        };

        assert_eq!(page.offset(), 40);
        assert_eq!(page.limit(), 100);
        assert_eq!(page.hits().len(), 1);
        assert_eq!(page.next_offset(), Some(41));
    }

    #[test]
    fn returned_paging_must_correlate_with_the_request() {
        for (offset, limit) in [(1, 20), (0, 10)] {
            assert_eq!(
                handle_search_response(
                    &request(0, 20),
                    SearchResponseInput::new(200, &page(offset, limit, 2)),
                )
                .unwrap_err(),
                SearchResponseError::PageMismatch,
                "{offset}/{limit}"
            );
        }
    }

    #[test]
    fn non_page_statuses_are_structured_and_ignore_the_body() {
        for status in [500, 503, 599] {
            assert_eq!(
                handle_search_response(
                    &request(0, 20),
                    SearchResponseInput::new(status, b"not json"),
                )
                .unwrap(),
                SearchResponse::ProviderUnavailable,
                "{status}"
            );
        }
        assert_eq!(
            handle_search_response(&request(0, 20), SearchResponseInput::new(429, b"not json"))
                .unwrap(),
            SearchResponse::RateLimited
        );
        assert_eq!(
            handle_search_response(&request(0, 20), SearchResponseInput::new(410, b"not json"))
                .unwrap(),
            SearchResponse::ClientUpdateRequired
        );
        for status in [204, 301, 400, 404] {
            assert_eq!(
                handle_search_response(
                    &request(0, 20),
                    SearchResponseInput::new(status, b"not json"),
                )
                .unwrap(),
                SearchResponse::Rejected(status),
                "{status}"
            );
        }
    }

    #[test]
    fn oversized_body_is_refused_before_parsing() {
        let body = vec![b' '; MAX_SEARCH_RESPONSE_BYTES + 1];
        for status in [200, 429] {
            assert_eq!(
                handle_search_response(&request(0, 20), SearchResponseInput::new(status, &body))
                    .unwrap_err(),
                SearchResponseError::ResponseTooLarge,
                "{status}"
            );
        }
    }

    #[test]
    fn body_at_the_cap_is_still_accepted() {
        let mut body = page(0, 20, 2);
        body.resize(MAX_SEARCH_RESPONSE_BYTES, b' ');

        assert!(matches!(
            handle_search_response(&request(0, 20), SearchResponseInput::new(200, &body)).unwrap(),
            SearchResponse::Page(_)
        ));
    }

    #[test]
    fn malformed_page_is_a_typed_page_error() {
        assert_eq!(
            handle_search_response(&request(0, 20), SearchResponseInput::new(200, b"not json"))
                .unwrap_err(),
            SearchResponseError::Page(SearchError::MalformedResponse)
        );
    }
}
