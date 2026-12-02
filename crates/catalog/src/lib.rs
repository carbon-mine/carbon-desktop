//! Pure, bounded parsing of one provider exact-version response.
//!
//! This crate is a metadata seam only. It accepts already-fetched bytes, checks
//! that they describe the requested stable Modrinth project and version, records
//! the provider's game and loader claims, and validates the file metadata that a
//! later acquisition seam would need. It performs no network, filesystem,
//! credential, archive or process work.
//!
//! A successful match is still only a provider claim. It never creates a
//! [`carbon_compat::CarbonQualification`] and never authorises installation.

mod version;

pub use version::{
    match_exact_version, parse_exact_version, ExactVersionError, ExactVersionMatch,
    ExactVersionRecord, ExactVersionRequest, ProviderProjectId, VersionFile,
    MAX_VERSION_RESPONSE_BYTES,
};

#[cfg(test)]
mod tests;
