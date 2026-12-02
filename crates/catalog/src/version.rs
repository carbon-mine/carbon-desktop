//! Parse and validate one exact provider version record.

use carbon_compat::{
    assess_compatibility, CarbonQualification, CompatibilityAssessment, FileIdentity, FileOrigin,
    GameVersion, LoaderFamily, ProviderClaim, ProviderCompatibilityClaim, ProviderVersionId,
    RuntimeTarget, Sha1Digest, Sha512Digest,
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fmt,
};

/// The exact-version response cap. A larger body is refused before parsing.
pub const MAX_VERSION_RESPONSE_BYTES: usize = 256 * 1024;

const MAX_GAME_VERSIONS: usize = 256;
const MAX_LOADER_FAMILIES: usize = 32;
pub(crate) const MAX_VERSION_FILES: usize = 64;
const MAX_FILE_NAME_BYTES: usize = 240;
pub(crate) const MAX_FILE_BYTES: u64 = 1 << 40;
const MAX_TOTAL_FILE_BYTES: u64 = 1 << 40;
const PROVIDER_ID_BYTES: usize = 8;

/// A typed reason an exact-version response or request was rejected.
///
/// The variants are deliberately specific so a caller cannot present a
/// mismatched identity as valid metadata, or a malformed descriptor as a
/// compatible selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExactVersionError {
    /// The supplied body exceeds [`MAX_VERSION_RESPONSE_BYTES`].
    ResponseTooLarge,
    /// The body is not one valid exact-version JSON object with the required fields.
    MalformedResponse,
    /// A requested or returned project id is not an eight-character provider id.
    InvalidProjectId,
    /// A requested or returned version id is not an eight-character provider id.
    InvalidVersionId,
    /// The response names a different project than the request.
    ProjectMismatch,
    /// The response names a different version than the request.
    VersionMismatch,
    /// The response does not declare any exact game version.
    MissingGameVersions,
    /// The response declares more game versions than the bounded field allows.
    TooManyGameVersions,
    /// An exact game version is empty, overlong or contains unsafe text.
    InvalidGameVersion,
    /// A loader id is not one of the loader families Carbon recognises.
    UnknownLoader,
    /// The response declares more loader families than the bounded field allows.
    TooManyLoaders,
    /// The response does not declare any file.
    MissingFiles,
    /// The response declares more files than the bounded field allows.
    TooManyFiles,
    /// A file source is not one exact HTTPS URL without credentials.
    InvalidFileUrl,
    /// A file name is not a safe leaf name.
    InvalidFileName,
    /// Two file names differ only by case.
    DuplicateFileName,
    /// A declared file size is zero or beyond the file ceiling.
    InvalidFileSize,
    /// A file does not carry valid SHA-1 and SHA-512 digests.
    InvalidFileDigest,
    /// The response declares no primary file.
    MissingPrimaryFile,
    /// The response declares more than one primary file.
    MultiplePrimaryFile,
    /// The declared file sizes exceed the payload ceiling.
    TotalFileSizeTooLarge,
}

impl fmt::Display for ExactVersionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::ResponseTooLarge => "exact-version response exceeds the 256 KiB limit",
            Self::MalformedResponse => {
                "exact-version response is not one valid provider version object"
            }
            Self::InvalidProjectId => {
                "provider project id must be eight ASCII alphanumeric characters"
            }
            Self::InvalidVersionId => {
                "provider version id must be eight ASCII alphanumeric characters"
            }
            Self::ProjectMismatch => "response project id does not match the requested project",
            Self::VersionMismatch => "response version id does not match the requested version",
            Self::MissingGameVersions => "provider version declares no exact game version",
            Self::TooManyGameVersions => "provider version declares too many game versions",
            Self::InvalidGameVersion => "provider version contains an invalid exact game version",
            Self::UnknownLoader => {
                "provider version names a loader family Carbon does not recognise"
            }
            Self::TooManyLoaders => "provider version declares too many loader families",
            Self::MissingFiles => "provider version declares no file",
            Self::TooManyFiles => "provider version declares too many files",
            Self::InvalidFileUrl => "file source must be one exact HTTPS URL without credentials",
            Self::InvalidFileName => "file name is not a safe leaf name",
            Self::DuplicateFileName => "provider version declares duplicate file names",
            Self::InvalidFileSize => "file size is zero or beyond the file ceiling",
            Self::InvalidFileDigest => "file requires valid SHA-1 and SHA-512 digests",
            Self::MissingPrimaryFile => "provider version declares no primary file",
            Self::MultiplePrimaryFile => "provider version declares more than one primary file",
            Self::TotalFileSizeTooLarge => "declared file sizes exceed the payload ceiling",
        })
    }
}

impl Error for ExactVersionError {}

/// A stable provider project id. Slugs and names are never accepted.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct ProviderProjectId(String);

impl ProviderProjectId {
    pub fn parse(value: &str) -> Result<Self, ExactVersionError> {
        if value.len() != PROVIDER_ID_BYTES
            || !value.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            return Err(ExactVersionError::InvalidProjectId);
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProviderProjectId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The stable project and version ids a caller expects to receive back.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExactVersionRequest {
    project_id: ProviderProjectId,
    version_id: ProviderVersionId,
}

impl ExactVersionRequest {
    pub fn parse(project_id: &str, version_id: &str) -> Result<Self, ExactVersionError> {
        Ok(Self {
            project_id: ProviderProjectId::parse(project_id)?,
            version_id: ProviderVersionId::parse(version_id)
                .map_err(|_| ExactVersionError::InvalidVersionId)?,
        })
    }

    pub fn project_id(&self) -> &ProviderProjectId {
        &self.project_id
    }

    pub fn version_id(&self) -> &ProviderVersionId {
        &self.version_id
    }
}

/// A validated, metadata-only file descriptor from one exact-version record.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VersionFile {
    filename: String,
    identity: FileIdentity,
}

impl VersionFile {
    pub fn filename(&self) -> &str {
        &self.filename
    }

    pub fn identity(&self) -> &FileIdentity {
        &self.identity
    }
}

/// The provider's metadata for one exact version, bound to the requested ids.
///
/// The recorded loader values are families, not exact loader builds. The
/// selected target's exact loader build is not compared here, and no loader is
/// qualified by this record.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExactVersionRecord {
    project_id: ProviderProjectId,
    version_id: ProviderVersionId,
    claim: ProviderCompatibilityClaim,
    files: Vec<VersionFile>,
    primary_file: usize,
}

impl ExactVersionRecord {
    pub fn project_id(&self) -> &ProviderProjectId {
        &self.project_id
    }

    pub fn version_id(&self) -> &ProviderVersionId {
        &self.version_id
    }

    pub fn claim(&self) -> &ProviderCompatibilityClaim {
        &self.claim
    }

    pub fn game_versions(&self) -> &[GameVersion] {
        self.claim.game_versions()
    }

    pub fn loader_families(&self) -> &[LoaderFamily] {
        self.claim.loader_families()
    }

    pub fn files(&self) -> &[VersionFile] {
        &self.files
    }

    /// The single file the provider marked primary.
    pub fn primary_file(&self) -> &VersionFile {
        &self.files[self.primary_file]
    }

    /// Compare the provider's claim with the selected target using the shared
    /// compatibility vocabulary.
    ///
    /// The record is always unqualified, so this returns only `ClaimedOnly` or
    /// `Incompatible`. It never returns `Qualified`.
    pub fn assessment(&self, target: &RuntimeTarget) -> CompatibilityAssessment {
        assess_compatibility(
            target,
            &ProviderClaim::Declared(self.claim.clone()),
            &CarbonQualification::Unqualified,
        )
    }
}

/// The result of matching one exact-version record against a runtime target.
///
/// Both variants carry the same validated metadata. Only [`Self::Compatible`]
/// means the provider claim covers the target; it still grants no install
/// authority and marks no loader qualified.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExactVersionMatch {
    /// The provider claim covers the target. This is metadata only and grants
    /// no install authority.
    Compatible(ExactVersionRecord),
    /// The provider claim does not cover the target.
    Incompatible(ExactVersionRecord),
}

impl ExactVersionMatch {
    pub fn is_compatible(&self) -> bool {
        matches!(self, Self::Compatible(_))
    }

    pub fn record(&self) -> &ExactVersionRecord {
        match self {
            Self::Compatible(record) | Self::Incompatible(record) => record,
        }
    }

    pub fn into_record(self) -> ExactVersionRecord {
        match self {
            Self::Compatible(record) | Self::Incompatible(record) => record,
        }
    }
}

#[derive(Deserialize)]
struct RawVersion {
    id: String,
    project_id: String,
    game_versions: Vec<String>,
    loaders: Vec<String>,
    files: Vec<RawFile>,
}

#[derive(Deserialize)]
struct RawFile {
    hashes: BTreeMap<String, String>,
    url: String,
    filename: String,
    size: u64,
    primary: bool,
}

fn reserved_device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|number| number.len() == 1 && number.as_bytes()[0].is_ascii_digit())
    })
}

fn valid_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_FILE_NAME_BYTES
        && name.trim() == name
        && name != "."
        && name != ".."
        && !name.ends_with(['.', ' '])
        && !name.chars().any(|character| {
            character.is_control()
                || matches!(
                    character,
                    '/' | '\\'
                        | ':'
                        | '*'
                        | '?'
                        | '"'
                        | '<'
                        | '>'
                        | '|'
                        | '\u{061c}'
                        | '\u{200e}'
                        | '\u{200f}'
                        | '\u{2028}'..='\u{202e}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
        && !reserved_device_name(name)
}

/// Parse one exact-version response from bounded bytes and require the stable
/// project and version ids to match the request.
pub fn parse_exact_version(
    bytes: &[u8],
    request: &ExactVersionRequest,
) -> Result<ExactVersionRecord, ExactVersionError> {
    if bytes.len() > MAX_VERSION_RESPONSE_BYTES {
        return Err(ExactVersionError::ResponseTooLarge);
    }
    let raw: RawVersion =
        serde_json::from_slice(bytes).map_err(|_| ExactVersionError::MalformedResponse)?;
    let RawVersion {
        id,
        project_id,
        game_versions,
        loaders,
        files,
    } = raw;

    let version_id =
        ProviderVersionId::parse(&id).map_err(|_| ExactVersionError::InvalidVersionId)?;
    if version_id.as_str() != request.version_id().as_str() {
        return Err(ExactVersionError::VersionMismatch);
    }
    let project_id = ProviderProjectId::parse(&project_id)?;
    if project_id.as_str() != request.project_id().as_str() {
        return Err(ExactVersionError::ProjectMismatch);
    }

    if game_versions.is_empty() {
        return Err(ExactVersionError::MissingGameVersions);
    }
    if game_versions.len() > MAX_GAME_VERSIONS {
        return Err(ExactVersionError::TooManyGameVersions);
    }
    let game_versions = game_versions
        .iter()
        .map(|value| GameVersion::parse(value).map_err(|_| ExactVersionError::InvalidGameVersion))
        .collect::<Result<Vec<_>, _>>()?;

    if loaders.len() > MAX_LOADER_FAMILIES {
        return Err(ExactVersionError::TooManyLoaders);
    }
    let loader_families = loaders
        .iter()
        .map(|value| LoaderFamily::from_provider_id(value).ok_or(ExactVersionError::UnknownLoader))
        .collect::<Result<Vec<_>, _>>()?;

    let claim = ProviderCompatibilityClaim::new(game_versions, loader_families)
        .map_err(|_| ExactVersionError::MissingGameVersions)?;

    if files.is_empty() {
        return Err(ExactVersionError::MissingFiles);
    }
    if files.len() > MAX_VERSION_FILES {
        return Err(ExactVersionError::TooManyFiles);
    }

    let mut names = BTreeSet::new();
    let mut total = 0u64;
    let mut primary_file = None;
    let mut parsed_files = Vec::with_capacity(files.len());
    for file in files {
        if !valid_file_name(&file.filename) {
            return Err(ExactVersionError::InvalidFileName);
        }
        if !names.insert(file.filename.to_ascii_lowercase()) {
            return Err(ExactVersionError::DuplicateFileName);
        }
        if file.size == 0 || file.size > MAX_FILE_BYTES {
            return Err(ExactVersionError::InvalidFileSize);
        }
        total = total
            .checked_add(file.size)
            .ok_or(ExactVersionError::TotalFileSizeTooLarge)?;
        if total > MAX_TOTAL_FILE_BYTES {
            return Err(ExactVersionError::TotalFileSizeTooLarge);
        }
        let origin = FileOrigin::https(&file.url).map_err(|_| ExactVersionError::InvalidFileUrl)?;
        let sha1 = file
            .hashes
            .get("sha1")
            .and_then(|value| Sha1Digest::parse(value).ok())
            .ok_or(ExactVersionError::InvalidFileDigest)?;
        let sha512 = file
            .hashes
            .get("sha512")
            .and_then(|value| Sha512Digest::parse(value).ok())
            .ok_or(ExactVersionError::InvalidFileDigest)?;
        if file.primary && primary_file.replace(parsed_files.len()).is_some() {
            return Err(ExactVersionError::MultiplePrimaryFile);
        }
        parsed_files.push(VersionFile {
            filename: file.filename,
            identity: FileIdentity::new(origin, file.size, sha1, sha512),
        });
    }
    let primary_file = primary_file.ok_or(ExactVersionError::MissingPrimaryFile)?;

    Ok(ExactVersionRecord {
        project_id,
        version_id,
        claim,
        files: parsed_files,
        primary_file,
    })
}

/// Parse one exact-version response and compare its provider claim with the
/// selected runtime target.
pub fn match_exact_version(
    bytes: &[u8],
    request: &ExactVersionRequest,
    target: &RuntimeTarget,
) -> Result<ExactVersionMatch, ExactVersionError> {
    let record = parse_exact_version(bytes, request)?;
    let compatible = record.assessment(target) == CompatibilityAssessment::ClaimedOnly;
    Ok(if compatible {
        ExactVersionMatch::Compatible(record)
    } else {
        ExactVersionMatch::Incompatible(record)
    })
}
