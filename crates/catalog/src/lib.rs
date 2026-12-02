//! Pure, bounded parsing of one provider exact-version response.
//!
//! This crate is a metadata seam only. It accepts already-fetched bytes, checks
//! that they describe the requested persistent opaque Modrinth project and
//! version identities, records the provider's game and loader claims (including
//! bounded unknown loader tags), and validates the file metadata that a later
//! acquisition seam would need. Parsed origins are descriptor data only: no
//! network, filesystem, credential, archive or process work is performed, and no
//! redirect, retry, credential or acquisition policy is applied.
//!
//! Release channels and moderation status are not interpreted. A successful
//! match is still only a provider claim. It never creates a
//! [`carbon_compat::CarbonQualification`], never decides installability and
//! never authorises installation.

mod version;

pub use version::{
    match_exact_version, parse_exact_version, ExactVersionError, ExactVersionMatch,
    ExactVersionRecord, ExactVersionRequest, ProviderProjectId, VersionFile,
    MAX_VERSION_RESPONSE_BYTES,
};

#[cfg(test)]
mod tests;
