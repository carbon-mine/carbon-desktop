//! Pure, bounded catalog descriptor seams with one injected search transport.
//!
//! This crate contains metadata-only models and checks. Search transport is
//! injected through [`SearchTransport`]; the concrete [`HttpSearchTransport`]
//! is its only implementation, and [`http::BoundedHttpGet`] is the only type
//! that can open a socket. Constructing either sends nothing. No seam grants
//! download, connection, install, launch or compatibility authority by itself.
//!
//! Search descriptor construction builds one canonical, fixed-origin Modrinth
//! `/v2/search` request URL and deterministic facets from bounded, typed input;
//! an empty query is valid for browsing. The descriptor only encodes the
//! caller-owned page offset and does not advance or own pagination state.
//! Search page parsing reads one bounded Modrinth search response into typed
//! hits and paging metadata. The search-response companion maps one
//! already-received status and bounded body to a typed page, rate limit,
//! provider-unavailable, client-update or rejection outcome and checks the
//! returned paging against the descriptor. The transport companion connects a
//! fixed descriptor to that parser through an injected transport; the concrete
//! HTTPS transport refuses redirects, bounds connect/read time and body size,
//! preserves a non-`200` status before reading its body, and carries a typed
//! `Retry-After` value (numeric seconds or an HTTP-date resolved against receipt
//! time) without retrying or applying rate-limit policy. The optional
//! [search recovery operation](search_recovery) bounds waits and retry against
//! a deadline and cancellation flag. These seams grant no install authority.
//!
//! The exact-version seam parses one already-fetched provider exact-version
//! response, checking requested identities and file metadata while leaving
//! acquisition policy to later seams.
//!
//! [`community_worlds`] merges typed current provider pages into descriptor
//! offers. Each provider supplies at most one current page per merge;
//! orchestration owns paging, provider selection, expected-provider tracking,
//! and current-generation tracking.
//!
//! [`sources`] is the immutable permission registry for community sources: the
//! only authority for a host, its per-capability status and its retention
//! class. A capability is usable only while its grant is
//! [`sources::SourceStatus::Qualified`].
//!
//! [`http`] is the provider-agnostic bounded HTTPS GET core. It owns the only
//! client that opens a socket and enforces the `https`-only origin, redirect
//! refusal, connect and total timeouts, the one-mebibyte body cap and typed
//! `Retry-After` parsing. Provider adapters such as the Modrinth search
//! transport delegate to it and keep their own fixed request shape.

pub mod acquisition;
pub mod community_worlds;
pub mod http;
pub mod sources;

mod additional_content;
mod provider;
mod search;
pub mod search_recovery;
mod search_response;
mod search_transport;
mod version;

pub use provider::{SearchDescriptor, SearchDescriptorError, MAX_SEARCH_QUERY_BYTES};

pub use search::{
    parse_search_page, SearchError, SearchHit, SearchHitCompatibility, SearchPage, MAX_SEARCH_HITS,
    MAX_SEARCH_RESPONSE_BYTES,
};

pub use search_response::{
    handle_search_response, SearchResponse, SearchResponseError, SearchResponseInput,
};

pub use search_transport::{
    HttpSearchTransport, SearchAttempt, SearchService, SearchServiceError, SearchTransport,
    SearchTransportError, SearchTransportResponse, SEARCH_CONNECT_TIMEOUT, SEARCH_REQUEST_TIMEOUT,
};

pub use version::{
    match_exact_version, parse_exact_version, DependencyType, ExactVersionError, ExactVersionMatch,
    ExactVersionRecord, ExactVersionRequest, ProviderProjectId, VersionDependency, VersionFile,
    MAX_VERSION_RESPONSE_BYTES,
};

pub use additional_content::{
    match_exact_additional_content, AdditionalContentError, ExactAdditionalContentMatch,
};

pub use sources::{
    BlockReason, Capability, CapabilityGrant, Credit, CreditRole, Field, MediaPolicy, Retention,
    RetentionClass, SourceId, SourceIdError, SourceRecord, SourceRegistry, SourceStatus,
};

#[cfg(test)]
mod tests;
