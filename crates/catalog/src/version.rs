//! Parse and validate one exact provider version record.
//!
//! The parser records descriptor metadata only. It does not interpret release
//! channels, moderation status, download policy or install authority, and it
//! never creates a Carbon qualification.

use carbon_compat::{
    assess_compatibility, is_safe_path_component, CarbonQualification, CompatibilityAssessment,
    FileIdentity, FileOrigin, GameVersion, LoaderFamily, ProviderClaim, ProviderCompatibilityClaim,
    ProviderVersionId, RuntimeTarget, Sha1Digest, Sha512Digest,
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fmt,
};

/// The exact-version response cap. A larger body is refused before parsing.
pub const MAX_VERSION_RESPONSE_BYTES: usize = 256 * 1024;
pub(crate) const MAX_DEPENDENCIES: usize = 256;

const MAX_GAME_VERSIONS: usize = 256;
const MAX_LOADER_TAGS: usize = 32;
const MAX_LOADER_TAG_BYTES: usize = 128;
pub(crate) const MAX_VERSION_FILES: usize = 64;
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
    /// A loader tag is empty, overlong or contains unsafe text.
    ///
    /// Unknown but well-formed tags are preserved instead of being rejected.
    InvalidLoaderTag,
    /// The response declares more loader tags than the bounded field allows.
    TooManyLoaders,
    /// The response does not declare any file.
    MissingFiles,
    /// The response declares more files than the bounded field allows.
    TooManyFiles,
    /// The exact-version record exceeds the dependency declaration limit.
    TooManyDependencies,
    /// The provider supplied an unknown dependency relation.
    InvalidDependencyType,
    /// A dependency's display-only filename is unsafe or too long.
    InvalidDependencyFileName,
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
            Self::InvalidLoaderTag => "provider version contains an invalid loader tag",
            Self::TooManyLoaders => "provider version declares too many loader tags",
            Self::MissingFiles => "provider version declares no file",
            Self::TooManyFiles => "provider version declares too many files",
            Self::TooManyDependencies => "provider version declares too many dependencies",
            Self::InvalidDependencyType => "unknown provider dependency type",
            Self::InvalidDependencyFileName => "invalid dependency display filename",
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

/// A stable provider project id: a persistent opaque identity.
///
/// The value is the provider's identity string, not a slug, display name,
/// search label or any value derived from them. Those labels may change while
/// this identity stays fixed, so only the identity may be used to bind a later
/// exact-version request.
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

/// The persistent opaque project and version ids a caller expects to receive
/// back. Slugs and display names are never accepted in their place.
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
///
/// The recorded origin is descriptor data: the exact HTTPS source the provider
/// declared. The parser applies no acquisition policy, redirect, retry,
/// credential or install decision to it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VersionFile {
    filename: String,
    identity: FileIdentity,
}

impl VersionFile {
    pub fn filename(&self) -> &str {
        &self.filename
    }

    /// The descriptor's declared identity. Its origin is recorded metadata, not
    /// an acquisition or install approval.
    pub fn identity(&self) -> &FileIdentity {
        &self.identity
    }
}

/// Modrinth's declared relationship to another version, project or external file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DependencyType {
    Required,
    Optional,
    Incompatible,
    Embedded,
}

/// One dependency declaration, in provider order. A project or version ID may
/// be present on its own. A filename is only a display label; a declaration
/// with all three references missing has an unidentified target.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VersionDependency {
    relation: DependencyType,
    project_id: Option<ProviderProjectId>,
    version_id: Option<ProviderVersionId>,
    display_filename: Option<String>,
}

impl VersionDependency {
    pub fn relation(&self) -> DependencyType {
        self.relation
    }
    pub fn project_id(&self) -> Option<&ProviderProjectId> {
        self.project_id.as_ref()
    }
    pub fn version_id(&self) -> Option<&ProviderVersionId> {
        self.version_id.as_ref()
    }
    pub fn display_filename(&self) -> Option<&str> {
        self.display_filename.as_deref()
    }
}

/// The provider's metadata for one exact version, bound to the requested ids.
///
/// The recorded loader values are families, not exact loader builds. The
/// selected target's exact loader build is not compared here, and no loader is
/// qualified by this record. Release channels and moderation status are not
/// interpreted, so this record never decides whether the version is installable.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExactVersionRecord {
    project_id: ProviderProjectId,
    version_id: ProviderVersionId,
    claim: ProviderCompatibilityClaim,
    files: Vec<VersionFile>,
    primary_file: usize,
    dependencies: Option<Vec<VersionDependency>>,
}

impl ExactVersionRecord {
    /// Missing metadata is `None`. A declared empty array is `Some(&[])`.
    /// Conflicting declarations stay visible for review.
    pub fn dependencies(&self) -> Option<&[VersionDependency]> {
        self.dependencies.as_deref()
    }

    pub fn project_id(&self) -> &ProviderProjectId {
        &self.project_id
    }

    pub fn version_id(&self) -> &ProviderVersionId {
        &self.version_id
    }

    /// The recognised provider claim. Unknown loader tags are available
    /// separately and are never treated as a recognised family.
    pub fn claim(&self) -> &ProviderCompatibilityClaim {
        &self.claim
    }

    pub fn game_versions(&self) -> &[GameVersion] {
        self.claim.game_versions()
    }

    pub fn loader_families(&self) -> &[LoaderFamily] {
        self.claim.loader_families()
    }

    /// Valid loader tags the provider declared that Carbon does not recognise.
    /// They are preserved as descriptor data and never become a recognised
    /// family or qualification.
    pub fn unknown_loader_tags(&self) -> &[String] {
        self.claim.unknown_loader_tags()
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
    /// Recognised families in a mixed claim still match; unknown tags are only
    /// preserved. A claim that names only unknown loader tags is incompatible,
    /// not vanilla. The record is always unqualified, so this returns only
    /// `ClaimedOnly` or `Incompatible`. It never returns `Qualified`.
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
/// means the provider claim covers the target; it still grants no acquisition
/// or install authority, makes no release-channel or moderation decision and
/// marks no loader qualified.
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
    #[serde(default, deserialize_with = "present_dependencies")]
    dependencies: Option<Vec<RawDependency>>,
}

// Only a missing field defaults to None. A present null or any other
// non-array value is malformed provider metadata.
fn present_dependencies<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<RawDependency>>, D::Error> {
    Vec::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
struct RawDependency {
    dependency_type: String,
    project_id: Option<String>,
    version_id: Option<String>,
    file_name: Option<String>,
}

fn parse_dependencies(
    items: Vec<RawDependency>,
) -> Result<Vec<VersionDependency>, ExactVersionError> {
    if items.len() > MAX_DEPENDENCIES {
        return Err(ExactVersionError::TooManyDependencies);
    }
    items
        .into_iter()
        .map(|item| {
            let relation = match item.dependency_type.as_str() {
                "required" => DependencyType::Required,
                "optional" => DependencyType::Optional,
                "incompatible" => DependencyType::Incompatible,
                "embedded" => DependencyType::Embedded,
                _ => return Err(ExactVersionError::InvalidDependencyType),
            };
            if item.file_name.as_deref().is_some_and(|name| {
                !crate::search::valid_text(name, 255, false)
                    || matches!(name, "." | "..")
                    || name.contains(['/', '\\', ':'])
            }) {
                return Err(ExactVersionError::InvalidDependencyFileName);
            }
            Ok(VersionDependency {
                relation,
                project_id: item
                    .project_id
                    .as_deref()
                    .map(ProviderProjectId::parse)
                    .transpose()?,
                version_id: item
                    .version_id
                    .as_deref()
                    .map(ProviderVersionId::parse)
                    .transpose()
                    .map_err(|_| ExactVersionError::InvalidVersionId)?,
                display_filename: item.file_name,
            })
        })
        .collect()
}

#[derive(Deserialize)]
struct RawFile {
    hashes: BTreeMap<String, String>,
    url: String,
    filename: String,
    size: u64,
    primary: bool,
}

fn valid_loader_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= MAX_LOADER_TAG_BYTES
        && tag.trim() == tag
        && !tag.chars().any(|character| {
            character.is_control()
                || matches!(
                    character,
                    '\u{061c}'
                        | '\u{200e}'
                        | '\u{200f}'
                        | '\u{2028}'..='\u{202e}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
}

/// Parse one exact-version response from bounded bytes and require the
/// persistent opaque project and version ids to match the request.
///
/// Unknown but well-formed loader tags are preserved as descriptor data. They
/// do not become recognised loaders, and a claim with only unknown tags is not
/// treated as vanilla. Release channels, moderation status and install policy
/// are outside this parser.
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
        dependencies,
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

    if loaders.len() > MAX_LOADER_TAGS {
        return Err(ExactVersionError::TooManyLoaders);
    }
    let mut loader_families = Vec::new();
    let mut unknown_loader_tags = Vec::new();
    for value in &loaders {
        if !valid_loader_tag(value) {
            return Err(ExactVersionError::InvalidLoaderTag);
        }
        match LoaderFamily::from_provider_id(value) {
            Some(family) => loader_families.push(family),
            None => unknown_loader_tags.push(value.clone()),
        }
    }

    let claim = ProviderCompatibilityClaim::with_unknown_loader_tags(
        game_versions,
        loader_families,
        unknown_loader_tags,
    )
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
        if !is_safe_path_component(&file.filename) {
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
        dependencies: dependencies.map(parse_dependencies).transpose()?,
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
