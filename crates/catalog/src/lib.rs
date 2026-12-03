//! Pure, bounded catalog descriptor seams.
//!
//! This crate contains metadata-only models and checks. It performs no network,
//! filesystem, credential, archive, install or process work, and it grants no
//! download, connection, install, launch or compatibility authority.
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

mod search;
mod version;

pub use search::{
    parse_search_page, SearchError, SearchHit, SearchHitCompatibility, SearchPage, MAX_SEARCH_HITS,
    MAX_SEARCH_RESPONSE_BYTES,
};

pub use version::{
    match_exact_version, parse_exact_version, ExactVersionError, ExactVersionMatch,
    ExactVersionRecord, ExactVersionRequest, ProviderProjectId, VersionFile,
    MAX_VERSION_RESPONSE_BYTES,
};

#[cfg(test)]
mod tests;
