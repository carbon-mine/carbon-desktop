//! Pure, bounded catalog descriptor seams.
//!
//! This crate contains metadata-only models and checks. It performs no network,
//! filesystem, credential, archive, install or process work, and it grants no
//! download, connection, install, launch or compatibility authority.
//!
//! Search descriptor construction builds one canonical, fixed-origin Modrinth
//! `/v2/search` request URL and deterministic facets from bounded, typed input;
//! an empty query is valid for browsing. The descriptor only encodes the
//! caller-owned page offset and does not advance or own pagination state.
//! Search page parsing reads one bounded Modrinth search response into typed
//! hits and paging metadata. The search-response companion maps one
//! already-received status and bounded body to a typed page, rate limit,
//! provider-unavailable, client-update or rejection outcome and checks the
//! returned paging against the descriptor. All three seams are metadata-only
//! and grant no network or install authority.
//!
//! The exact-version seam parses one already-fetched provider exact-version
//! response, checking requested identities and file metadata while leaving
//! acquisition policy to later seams.
//!
//! [`community_worlds`] merges typed current provider pages into descriptor
//! offers. Each provider supplies at most one current page per merge;
//! orchestration owns paging, provider selection, expected-provider tracking,
//! and current-generation tracking.

pub mod community_worlds;

mod additional_content;
mod provider;
mod search;
mod search_response;
mod version;

pub use provider::{SearchDescriptor, SearchDescriptorError, MAX_SEARCH_QUERY_BYTES};

pub use search::{
    parse_search_page, SearchError, SearchHit, SearchHitCompatibility, SearchPage, MAX_SEARCH_HITS,
    MAX_SEARCH_RESPONSE_BYTES,
};

pub use search_response::{
    handle_search_response, SearchResponse, SearchResponseError, SearchResponseInput,
};

pub use version::{
    match_exact_version, parse_exact_version, ExactVersionError, ExactVersionMatch,
    ExactVersionRecord, ExactVersionRequest, ProviderProjectId, VersionFile,
    MAX_VERSION_RESPONSE_BYTES,
};

pub use additional_content::{
    match_exact_additional_content, AdditionalContentError, ExactAdditionalContentMatch,
};

#[cfg(test)]
mod tests;
