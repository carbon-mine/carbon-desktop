//! Pure, offline Forge-family install metadata parsing and deterministic planning.
//!
//! This module is the metadata/plan half of gate 1 of
//! `docs/discovery/forge-neoforge-loader-qualification.md`: a pinned Forge or
//! NeoForge install profile is parsed as untrusted data, every artifact is
//! digest-pinned, and one pure function turns the parsed profile plus a set of
//! already-verified artifact identities into an ordered plan.
//!
//! It performs no fetch, no filesystem write, no archive parse, no processor
//! execution and no launch. The plan is data for a later install slice. Nothing
//! here admits Forge or NeoForge to the qualified launch path; every existing
//! refusal stays in place.
//!
//! ## Reviewed metadata shape
//!
//! Only the fields gate 1 needs are accepted. Any other field is refused rather
//! than ignored, and every accepted library must already carry a pinned origin,
//! size and SHA-1. That is deliberately narrower than a real installer's
//! documents: the reviewed shape pins an exact file URL plus digest instead of
//! a Maven base prefix, and it does not yet accept descriptor `arguments`,
//! `downloads`, `logging` or legacy `install`/`versionInfo` profiles. Extending
//! that allowlist is part of closing gate 1, not part of this slice.

use carbon_compat::{FileOrigin, LoaderFamily, Sha1Digest, Sha512Digest};
use sha1::{Digest as _, Sha1};
use sha2::{Digest as _, Sha512};
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fmt,
    io::Read,
    path::{Path, PathBuf},
};

/// Longest accepted relative path, in bytes.
const MAX_PATH_BYTES: usize = 512;
/// Longest accepted data token or output template key, in bytes.
const MAX_TOKEN_BYTES: usize = 128;
/// Nesting limit for the strict JSON reader.
pub(crate) const MAX_JSON_DEPTH: usize = 32;
/// Read buffer for streaming digest verification.
const VERIFY_CHUNK: usize = 64 * 1024;

/// A typed reason Forge-family metadata, a pin, or a plan was refused.
///
/// Every variant is closed data. File verification reports length problems
/// before digest problems, and a clean early end of stream is distinct from an
/// I/O failure part-way through the stream.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ForgePlanError {
    /// The family is outside the Forge/NeoForge metadata scope.
    UnsupportedFamily(LoaderFamily),
    /// The stream ended before the pinned byte length was read.
    ShortFile { expected: u64, actual: u64 },
    /// The stream held more bytes than the pinned length.
    LengthMismatch { expected: u64, actual: u64 },
    /// The stream failed part-way through, so it was neither short nor wrong.
    PartialRead,
    /// The bytes do not match the pinned SHA-1 digest.
    Sha1Mismatch,
    /// The bytes do not match the pinned SHA-512 digest.
    Sha512Mismatch,
    /// A pin was declared with a zero byte length.
    UnpinnedFile,
    /// A pin's origin is not one exact HTTPS source.
    InsecureOrigin,
    /// The document is not well-formed JSON.
    MalformedJson { offset: usize },
    /// A JSON object declared the same key twice.
    DuplicateKey { key: String },
    /// A JSON member has the wrong kind for its field.
    FieldType {
        field: String,
        expected: &'static str,
    },
    /// A required member is absent.
    MissingField { field: &'static str },
    /// A member the plan cannot honour is present.
    UnsupportedField { field: String },
    /// The install profile does not declare a supported schema.
    MissingSchema,
    /// The declared install profile schema is outside the reviewed range.
    UnsupportedSchema { found: u64 },
    /// The document is a legacy `install`/`versionInfo` profile.
    LegacyInstallProfile,
    /// A Maven coordinate is malformed, or its derived repository path would
    /// fail this module's relative-path rules.
    InvalidCoordinate { coordinate: String },
    /// One coordinate is declared twice with different digests.
    DuplicateCoordinate { coordinate: String },
    /// A path is absolute, traversing, backslash-separated, or reserved.
    UnsafePath { field: &'static str, path: String },
    /// A declared path does not match the path implied by its coordinate.
    PathCoordinateMismatch { coordinate: String, path: String },
    /// A library does not declare its origin, digest and size.
    UnpinnedLibrary { coordinate: String },
    /// A library origin is not HTTPS.
    LibraryInsecureOrigin { coordinate: String },
    /// A library host is not on the caller's explicit allowlist.
    HostNotAllowed { host: String },
    /// A processor has no declared outputs to verify.
    ProcessorWithoutOutputs { processor: String },
    /// A processor declares a side outside `client`/`server`.
    UnsupportedSide { side: String },
    /// A processor argument references an undeclared data token.
    UnresolvedDataToken { token: String },
    /// A data entry name is empty or malformed.
    InvalidDataToken { token: String },
    /// The caller's staging root is not an existing absolute directory.
    InvalidStagingRoot,
    /// A required artifact has no verified identity.
    MissingArtifact { coordinate: String },
    /// The verified set holds two identities for one coordinate.
    ConflictingArtifact { coordinate: String },
    /// The verified set holds an artifact the profile does not declare.
    UnexpectedArtifact { coordinate: String },
    /// A verified identity's size disagrees with the declared library size.
    SizeConflict {
        coordinate: String,
        declared: u64,
        verified: u64,
    },
    /// A verified identity's SHA-1 disagrees with the declared library digest.
    DigestConflict {
        coordinate: String,
        declared: String,
        verified: String,
    },
    /// A verified identity's origin disagrees with the declared library origin.
    OriginConflict {
        coordinate: String,
        declared: String,
        verified: String,
    },
    /// Two plan entries claim one destination the plan cannot prove is one file.
    ///
    /// Destinations are compared on a portable key, so case aliases and
    /// file/directory prefixes collide as well as identical paths. `path` is the
    /// lowest literal declared path at the lowest keyed destination.
    ///
    /// A plan entry is a library step or one processor output. `coordinate` and
    /// `other` name the two entries: a canonical coordinate for a library, and
    /// `processor {jar} output {key}` for a processor output.
    DestinationCollision {
        path: String,
        coordinate: String,
        other: String,
    },
    /// A destination component is not ASCII.
    ///
    /// This planning slice compares destinations by lowercased components only,
    /// so it cannot prove that two canonically equivalent Unicode spellings name
    /// different files on every filesystem. Until real installer qualification
    /// verifies filesystem equivalence, such a destination is refused rather than
    /// planned under a key that may alias.
    NonPortableDestination { path: String },
}

impl fmt::Display for ForgePlanError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedFamily(family) => write!(
                formatter,
                "{} is outside the Forge and NeoForge metadata scope",
                family.provider_id()
            ),
            Self::ShortFile { expected, actual } => write!(
                formatter,
                "artifact ended after {actual} bytes, before its pinned {expected} bytes"
            ),
            Self::LengthMismatch { expected, actual } => write!(
                formatter,
                "artifact is {actual} bytes, not its pinned {expected} bytes"
            ),
            Self::PartialRead => {
                formatter.write_str("artifact could not be read to its pinned length")
            }
            Self::Sha1Mismatch => {
                formatter.write_str("artifact does not match its pinned SHA-1 digest")
            }
            Self::Sha512Mismatch => {
                formatter.write_str("artifact does not match its pinned SHA-512 digest")
            }
            Self::UnpinnedFile => {
                formatter.write_str("artifact pin requires a non-zero byte length")
            }
            Self::InsecureOrigin => {
                formatter.write_str("artifact pin requires one exact HTTPS origin")
            }
            Self::MalformedJson { offset } => {
                write!(
                    formatter,
                    "metadata is not well-formed JSON at byte {offset}"
                )
            }
            Self::DuplicateKey { key } => {
                write!(formatter, "metadata declares the key {key} more than once")
            }
            Self::FieldType { field, expected } => {
                write!(formatter, "metadata field {field} is not a JSON {expected}")
            }
            Self::MissingField { field } => {
                write!(formatter, "metadata is missing the required field {field}")
            }
            Self::UnsupportedField { field } => {
                write!(
                    formatter,
                    "metadata field {field} is unsupported by this plan"
                )
            }
            Self::MissingSchema => {
                formatter.write_str("install profile does not declare its spec schema")
            }
            Self::UnsupportedSchema { found } => write!(
                formatter,
                "install profile spec {found} is outside the reviewed schema range"
            ),
            Self::LegacyInstallProfile => {
                formatter.write_str("legacy install/versionInfo profiles are unsupported")
            }
            Self::InvalidCoordinate { coordinate } => {
                write!(formatter, "artifact coordinate {coordinate} is malformed")
            }
            Self::DuplicateCoordinate { coordinate } => write!(
                formatter,
                "artifact coordinate {coordinate} is declared more than once"
            ),
            Self::UnsafePath { field, path } => {
                write!(
                    formatter,
                    "metadata field {field} names an unsafe path {path}"
                )
            }
            Self::PathCoordinateMismatch { coordinate, path } => write!(
                formatter,
                "artifact coordinate {coordinate} does not match its declared path {path}"
            ),
            Self::UnpinnedLibrary { coordinate } => write!(
                formatter,
                "library {coordinate} does not declare its origin, SHA-1 and size"
            ),
            Self::LibraryInsecureOrigin { coordinate } => {
                write!(
                    formatter,
                    "library {coordinate} does not have an HTTPS origin"
                )
            }
            Self::HostNotAllowed { host } => {
                write!(
                    formatter,
                    "artifact host {host} is not on the allowed host list"
                )
            }
            Self::ProcessorWithoutOutputs { processor } => write!(
                formatter,
                "processor {processor} declares no outputs to verify"
            ),
            Self::UnsupportedSide { side } => {
                write!(formatter, "processor side {side} is not client or server")
            }
            Self::UnresolvedDataToken { token } => {
                write!(
                    formatter,
                    "processor references undeclared data token {token}"
                )
            }
            Self::InvalidDataToken { token } => {
                write!(formatter, "data token {token} is empty or malformed")
            }
            Self::InvalidStagingRoot => {
                formatter.write_str("install planning requires an existing absolute staging root")
            }
            Self::MissingArtifact { coordinate } => {
                write!(formatter, "artifact {coordinate} has no verified identity")
            }
            Self::ConflictingArtifact { coordinate } => write!(
                formatter,
                "artifact {coordinate} has conflicting verified identities"
            ),
            Self::UnexpectedArtifact { coordinate } => write!(
                formatter,
                "verified artifact {coordinate} is not declared by the install profile"
            ),
            Self::SizeConflict {
                coordinate,
                declared,
                verified,
            } => write!(
                formatter,
                "artifact {coordinate} is {verified} bytes, not its declared {declared} bytes"
            ),
            Self::DigestConflict {
                coordinate,
                declared,
                verified,
            } => write!(
                formatter,
                "artifact {coordinate} has SHA-1 {verified}, not its declared {declared}"
            ),
            Self::OriginConflict {
                coordinate,
                declared,
                verified,
            } => write!(
                formatter,
                "artifact {coordinate} came from {verified}, not its declared {declared}"
            ),
            Self::DestinationCollision {
                path,
                coordinate,
                other,
            } => write!(
                formatter,
                "plan entries {coordinate} and {other} both claim destination {path}, which the plan cannot prove is one verified file"
            ),
            Self::NonPortableDestination { path } => write!(
                formatter,
                "destination {path} has a non-ASCII component, which this plan cannot key portably"
            ),
        }
    }
}

impl Error for ForgePlanError {}

/// The exact download hosts a caller permits for this profile.
///
/// The list is caller-supplied on purpose: a parsed document never widens its
/// own acquisition policy. Matching is ASCII case-insensitive on the bare host
/// (no scheme, port or trailing dot).
#[derive(Clone, Copy, Debug)]
pub struct AllowedHosts<'a> {
    hosts: &'a [&'a str],
}

impl<'a> AllowedHosts<'a> {
    /// Record the reviewed host list. Empty entries are refused.
    pub fn new(hosts: &'a [&'a str]) -> Result<Self, ForgePlanError> {
        if hosts
            .iter()
            .any(|host| host.is_empty() || host.contains(['/', ':', '@', ' ']))
        {
            return Err(ForgePlanError::HostNotAllowed {
                host: hosts.join(","),
            });
        }
        Ok(Self { hosts })
    }

    fn permits(&self, host: &str) -> bool {
        self.hosts
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(host))
    }
}

/// One exact pinned artifact: origin, length, SHA-1 and SHA-512.
///
/// Construction validates the same constraints as the Fabric/Quilt pin in
/// `loader_metadata.rs`: a non-zero length and one exact HTTPS origin. Bytes are
/// verified length-first and then by streaming digest, so no artifact is held in
/// memory whole.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForgeFileIdentity {
    origin: FileOrigin,
    size: u64,
    sha1: Sha1Digest,
    sha512: Sha512Digest,
}

impl ForgeFileIdentity {
    pub fn pinned(
        origin: FileOrigin,
        size: u64,
        sha1: Sha1Digest,
        sha512: Sha512Digest,
    ) -> Result<Self, ForgePlanError> {
        if size == 0 {
            return Err(ForgePlanError::UnpinnedFile);
        }
        if !origin.is_https() {
            return Err(ForgePlanError::InsecureOrigin);
        }
        Ok(Self {
            origin,
            size,
            sha1,
            sha512,
        })
    }

    /// Verify a stream against the pinned length and both digests.
    ///
    /// The stream is consumed at most `size + 1` bytes: the reader is wrapped in
    /// a `take`, and the first byte beyond the pinned length is refused as
    /// [`LengthMismatch`] before any further read or hash work, so a hostile or
    /// never-ending source cannot hold this call open. A clean early end is
    /// [`ShortFile`], an I/O failure is [`PartialRead`], and only after the
    /// length matches are the digests compared.
    ///
    /// [`ShortFile`]: ForgePlanError::ShortFile
    /// [`LengthMismatch`]: ForgePlanError::LengthMismatch
    /// [`PartialRead`]: ForgePlanError::PartialRead
    pub fn verify(&self, reader: impl Read) -> Result<VerifiedForgeFile, ForgePlanError> {
        let mut sha1 = Sha1::new();
        let mut sha512 = Sha512::new();
        let mut total = 0u64;
        let mut buffer = [0u8; VERIFY_CHUNK];
        let mut bounded = reader.take(self.size.saturating_add(1));
        loop {
            let read = bounded
                .read(&mut buffer)
                .map_err(|_| ForgePlanError::PartialRead)?;
            if read == 0 {
                break;
            }
            total += read as u64;
            if total > self.size {
                return Err(ForgePlanError::LengthMismatch {
                    expected: self.size,
                    actual: total,
                });
            }
            sha1.update(&buffer[..read]);
            sha512.update(&buffer[..read]);
        }
        if total < self.size {
            return Err(ForgePlanError::ShortFile {
                expected: self.size,
                actual: total,
            });
        }
        if hex::encode(sha1.finalize()) != self.sha1.as_str() {
            return Err(ForgePlanError::Sha1Mismatch);
        }
        if hex::encode(sha512.finalize()) != self.sha512.as_str() {
            return Err(ForgePlanError::Sha512Mismatch);
        }
        Ok(VerifiedForgeFile {
            identity: self.clone(),
        })
    }

    pub fn origin(&self) -> &FileOrigin {
        &self.origin
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn sha1(&self) -> &Sha1Digest {
        &self.sha1
    }

    pub fn sha512(&self) -> &Sha512Digest {
        &self.sha512
    }
}

/// Bytes that exactly matched a pin's length and both digests.
///
/// Construction is private to this module. The proof grants no write, install
/// or launch authority.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifiedForgeFile {
    identity: ForgeFileIdentity,
}

impl VerifiedForgeFile {
    pub fn identity(&self) -> &ForgeFileIdentity {
        &self.identity
    }
}

/// One exact Maven coordinate: `group:artifact:version[:classifier][@extension]`.
///
/// The canonical string is the ordering key for every plan, so two documents
/// that spell the same coordinate differently (for example with an explicit
/// `@jar`) still sort and deduplicate identically.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct MavenCoordinate {
    group: String,
    artifact: String,
    version: String,
    classifier: Option<String>,
    extension: Option<String>,
}

impl MavenCoordinate {
    pub fn parse(value: &str) -> Result<Self, ForgePlanError> {
        let invalid = || ForgePlanError::InvalidCoordinate {
            coordinate: value.to_owned(),
        };
        if value.is_empty() || value.len() > MAX_PATH_BYTES {
            return Err(invalid());
        }
        let (body, extension) = match value.split_once('@') {
            Some((body, extension)) => {
                if extension.is_empty() || !coordinate_part(extension) {
                    return Err(invalid());
                }
                // `jar` is the implicit default extension: `g:a:1@jar` and
                // `g:a:1` denote one Maven path, so they must also share one
                // canonical key. Any other extension stays explicit.
                if extension == "jar" {
                    (body, None)
                } else {
                    (body, Some(extension.to_owned()))
                }
            }
            None => (value, None),
        };
        let parts: Vec<&str> = body.split(':').collect();
        if !(parts.len() == 3 || parts.len() == 4)
            || !parts.iter().all(|part| coordinate_part(part))
        {
            return Err(invalid());
        }
        let coordinate = Self {
            group: parts[0].to_owned(),
            artifact: parts[1].to_owned(),
            version: parts[2].to_owned(),
            classifier: parts.get(3).map(|part| (*part).to_owned()),
            extension,
        };
        // Every coordinate names a repository file — a declared library, a
        // processor jar or a processor classpath entry — so its derived path
        // must satisfy the same relative-path rules this module enforces
        // elsewhere. Reusing [`checked_relative_path`] keeps the component
        // rules in one place, and mapping any refusal onto the coordinate's
        // own error keeps a bad character a coordinate error at parse time.
        if checked_relative_path("path", &coordinate.path()).is_err() {
            return Err(invalid());
        }
        Ok(coordinate)
    }

    pub fn canonical(&self) -> String {
        let mut text = format!("{}:{}:{}", self.group, self.artifact, self.version);
        if let Some(classifier) = &self.classifier {
            text.push(':');
            text.push_str(classifier);
        }
        if let Some(extension) = &self.extension {
            text.push('@');
            text.push_str(extension);
        }
        text
    }

    /// The repository-relative path this coordinate occupies.
    pub fn path(&self) -> String {
        let extension = self.extension.as_deref().unwrap_or("jar");
        let file = match &self.classifier {
            Some(classifier) => {
                format!(
                    "{}-{}-{}.{}",
                    self.artifact, self.version, classifier, extension
                )
            }
            None => format!("{}-{}.{}", self.artifact, self.version, extension),
        };
        format!(
            "{}/{}/{}/{}",
            self.group.replace('.', "/"),
            self.artifact,
            self.version,
            file
        )
    }
}

/// One character class shared by every coordinate component.
///
/// Components feed the derived repository path, so they refuse everything the
/// path validator refuses: a leading or trailing dot (which would produce an
/// empty or aliased path segment), an interior `..`, reserved device names and
/// control characters.
fn coordinate_part(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_PATH_BYTES
        && !value.contains(['/', '\\', ':', '@', ' '])
        && !value.starts_with('.')
        && !value.ends_with('.')
        && !value.contains("..")
        && !reserved_device_name(value)
        && !value.chars().any(char::is_control)
}

/// Validate one repository-relative path, returning it unchanged.
///
/// Absolute paths, drive prefixes and alternate data streams (`:`), backslashes,
/// empty or dot components, `..` traversal, reserved device names and Windows'
/// reserved characters are refused. Trailing dots and spaces are refused too,
/// because Windows resolves them to the same file.
fn checked_relative_path(field: &'static str, raw: &str) -> Result<String, ForgePlanError> {
    let unsafe_path = || ForgePlanError::UnsafePath {
        field,
        path: raw.to_owned(),
    };
    if raw.is_empty() || raw.len() > MAX_PATH_BYTES || raw.chars().any(char::is_control) {
        return Err(unsafe_path());
    }
    if raw.contains(['\\', ':', '<', '>', '"', '|', '?', '*']) || raw.starts_with('/') {
        return Err(unsafe_path());
    }
    for component in raw.split('/') {
        if component.is_empty()
            || component == "."
            || component == ".."
            || component.ends_with(['.', ' '])
            || component.chars().any(char::is_control)
            || reserved_device_name(component)
        {
            return Err(unsafe_path());
        }
    }
    Ok(raw.to_owned())
}

/// Windows resolves `CON`, `NUL.txt`, `COM1` and friends as devices everywhere.
fn reserved_device_name(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or(component)
        .trim_end_matches(['.', ' '])
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|index| matches!(index, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"))
}

/// A path inside the installer archive, such as `/version.json`.
///
/// Installer archives routinely spell these with one leading slash. Exactly one
/// is stripped; the remainder must pass [`checked_relative_path`].
fn archive_path(field: &'static str, raw: &str) -> Result<String, ForgePlanError> {
    let trimmed = raw.strip_prefix('/').unwrap_or(raw);
    checked_relative_path(field, trimmed)
}

/// Extract the bare host from an already-validated HTTPS origin.
fn origin_host(origin: &str) -> Option<String> {
    let scheme = origin.get(..8)?;
    if !scheme.eq_ignore_ascii_case("https://") {
        return None;
    }
    let authority = origin[8..].split(['/', '?', '#']).next()?;
    let host = authority.split(':').next()?;
    if host.is_empty() || host.contains('@') {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

/// One digest-pinned library declared by a profile or descriptor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LibraryEntry {
    coordinate: MavenCoordinate,
    origin: FileOrigin,
    size: u64,
    sha1: Sha1Digest,
    path: String,
}

impl LibraryEntry {
    /// Validate one library whose origin, SHA-1 and size are all declared.
    ///
    /// The declared origin must be HTTPS and end with the coordinate's own
    /// repository path, and an explicitly declared `path` must equal that path.
    /// A caller-supplied host allowlist decides whether the host is acceptable.
    pub fn pinned(
        coordinate: MavenCoordinate,
        origin: &str,
        size: u64,
        sha1: &str,
        path: Option<&str>,
        hosts: &AllowedHosts<'_>,
    ) -> Result<Self, ForgePlanError> {
        let canonical = coordinate.canonical();
        let origin =
            FileOrigin::https(origin).map_err(|_| ForgePlanError::LibraryInsecureOrigin {
                coordinate: canonical.clone(),
            })?;
        let host = origin_host(origin.as_str()).ok_or_else(|| ForgePlanError::HostNotAllowed {
            host: origin.as_str().to_owned(),
        })?;
        if !hosts.permits(&host) {
            return Err(ForgePlanError::HostNotAllowed { host });
        }
        if size == 0 {
            return Err(ForgePlanError::UnpinnedLibrary {
                coordinate: canonical,
            });
        }
        let sha1 = Sha1Digest::parse(sha1).map_err(|_| ForgePlanError::UnpinnedLibrary {
            coordinate: canonical.clone(),
        })?;
        // The derived path is validated like any other: it is built from the
        // coordinate, but it still has to satisfy this module's own path rules
        // before it can appear in a plan.
        let derived = checked_relative_path("path", &coordinate.path())?;
        let path = match path {
            Some(path) => {
                let path = checked_relative_path("path", path)?;
                if path != derived {
                    return Err(ForgePlanError::PathCoordinateMismatch {
                        coordinate: canonical,
                        path,
                    });
                }
                path
            }
            None => derived.clone(),
        };
        // A pin is one exact source: a query or fragment is not part of the
        // repository layout, so it is refused rather than silently ignored.
        let origin_text = origin.as_str();
        if origin_text.contains(['?', '#']) {
            return Err(ForgePlanError::LibraryInsecureOrigin {
                coordinate: canonical,
            });
        }
        let origin_path = origin_text;
        if !origin_path.ends_with(&format!("/{derived}")) {
            return Err(ForgePlanError::PathCoordinateMismatch {
                coordinate: canonical,
                path: origin.as_str().to_owned(),
            });
        }
        Ok(Self {
            coordinate,
            origin,
            size,
            sha1,
            path,
        })
    }

    pub fn coordinate(&self) -> &MavenCoordinate {
        &self.coordinate
    }

    pub fn origin(&self) -> &FileOrigin {
        &self.origin
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn sha1(&self) -> &Sha1Digest {
        &self.sha1
    }

    pub fn path(&self) -> &str {
        &self.path
    }
}

/// One `data` entry the install profile declares.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct DataEntry {
    token: String,
    client: String,
    server: String,
}

impl DataEntry {
    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn client(&self) -> &str {
        &self.client
    }

    pub fn server(&self) -> &str {
        &self.server
    }
}

/// The side a processor declares it applies to.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Side {
    Client,
    Server,
}

/// One declared processor and the outputs it must produce.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProcessorEntry {
    jar: MavenCoordinate,
    classpath: Vec<MavenCoordinate>,
    args: Vec<String>,
    outputs: Vec<(String, String)>,
    sides: Vec<Side>,
}

impl ProcessorEntry {
    pub fn jar(&self) -> &MavenCoordinate {
        &self.jar
    }

    pub fn classpath(&self) -> &[MavenCoordinate] {
        &self.classpath
    }

    pub fn args(&self) -> &[String] {
        &self.args
    }

    /// Declared output template keys and their repository-relative paths.
    pub fn outputs(&self) -> &[(String, String)] {
        &self.outputs
    }

    pub fn sides(&self) -> &[Side] {
        &self.sides
    }

    /// An empty side list means the processor applies to both sides.
    pub fn applies_to_client(&self) -> bool {
        self.sides.is_empty() || self.sides.contains(&Side::Client)
    }
}

/// A parsed Forge-family install profile.
///
/// Parsing is pure: it consumes bytes, checks hosts, paths, digests and schema,
/// and returns typed data. It downloads nothing and executes nothing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForgeInstallProfile {
    family: LoaderFamily,
    spec: u64,
    profile: String,
    version: String,
    minecraft: String,
    json_path: String,
    jar_path: Option<String>,
    libraries: Vec<LibraryEntry>,
    processors: Vec<ProcessorEntry>,
    data: Vec<DataEntry>,
}

impl ForgeInstallProfile {
    /// Parse one install profile for the selected family.
    pub fn parse(
        family: LoaderFamily,
        bytes: &[u8],
        hosts: &AllowedHosts<'_>,
    ) -> Result<Self, ForgePlanError> {
        if !matches!(family, LoaderFamily::Forge | LoaderFamily::NeoForge) {
            return Err(ForgePlanError::UnsupportedFamily(family));
        }
        let document = json::parse(bytes)?;
        let entries = as_object(&document, "install_profile")?;
        if entries
            .iter()
            .any(|(key, _)| key == "install" || key == "versionInfo")
        {
            return Err(ForgePlanError::LegacyInstallProfile);
        }
        deny_unknown_fields(
            entries,
            &[
                "spec",
                "profile",
                "version",
                "minecraft",
                "json",
                "path",
                "libraries",
                "processors",
                "data",
            ],
            "install_profile",
        )?;

        let spec = uint_member(entries, "spec")?;
        if spec > 1 {
            return Err(ForgePlanError::UnsupportedSchema { found: spec });
        }
        let profile = string_member(entries, "profile")?.to_owned();
        let version = string_member(entries, "version")?.to_owned();
        let minecraft = string_member(entries, "minecraft")?.to_owned();
        let json_path = archive_path("json", string_member(entries, "json")?)?;
        let jar_path = match entries.iter().find(|(key, _)| key == "path") {
            Some((_, value)) => Some(archive_path("path", as_string(value, "path")?)?),
            None => None,
        };

        let data = parse_data(member(entries, "data")?)?;
        let tokens: BTreeSet<&str> = data.iter().map(|entry| entry.token.as_str()).collect();
        let libraries = parse_libraries(member(entries, "libraries")?, hosts)?;
        let processors = parse_processors(member(entries, "processors")?, &tokens)?;
        check_duplicate_coordinates(&libraries)?;

        Ok(Self {
            family,
            spec,
            profile,
            version,
            minecraft,
            json_path,
            jar_path,
            libraries,
            processors,
            data,
        })
    }

    pub fn family(&self) -> LoaderFamily {
        self.family
    }

    pub fn spec(&self) -> u64 {
        self.spec
    }

    pub fn profile(&self) -> &str {
        &self.profile
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn minecraft(&self) -> &str {
        &self.minecraft
    }

    pub fn json_path(&self) -> &str {
        &self.json_path
    }

    pub fn jar_path(&self) -> Option<&str> {
        self.jar_path.as_deref()
    }

    pub fn libraries(&self) -> &[LibraryEntry] {
        &self.libraries
    }

    pub fn processors(&self) -> &[ProcessorEntry] {
        &self.processors
    }

    pub fn data(&self) -> &[DataEntry] {
        &self.data
    }
}

/// A parsed Forge-family version descriptor produced by an installer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForgeVersionDescriptor {
    family: LoaderFamily,
    id: String,
    inherits_from: String,
    main_class: String,
    libraries: Vec<LibraryEntry>,
}

impl ForgeVersionDescriptor {
    pub fn parse(
        family: LoaderFamily,
        bytes: &[u8],
        hosts: &AllowedHosts<'_>,
    ) -> Result<Self, ForgePlanError> {
        if !matches!(family, LoaderFamily::Forge | LoaderFamily::NeoForge) {
            return Err(ForgePlanError::UnsupportedFamily(family));
        }
        let document = json::parse(bytes)?;
        let entries = as_object(&document, "version_descriptor")?;
        deny_unknown_fields(
            entries,
            &["id", "inheritsFrom", "mainClass", "libraries"],
            "version_descriptor",
        )?;
        let libraries = parse_libraries(member(entries, "libraries")?, hosts)?;
        check_duplicate_coordinates(&libraries)?;
        Ok(Self {
            family,
            id: string_member(entries, "id")?.to_owned(),
            inherits_from: string_member(entries, "inheritsFrom")?.to_owned(),
            main_class: string_member(entries, "mainClass")?.to_owned(),
            libraries,
        })
    }

    pub fn family(&self) -> LoaderFamily {
        self.family
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn inherits_from(&self) -> &str {
        &self.inherits_from
    }

    pub fn main_class(&self) -> &str {
        &self.main_class
    }

    pub fn libraries(&self) -> &[LibraryEntry] {
        &self.libraries
    }
}

/// One artifact a caller has already verified against its own pin.
///
/// The only constructor consumes the [`VerifiedForgeFile`] token that
/// [`ForgeFileIdentity::verify`] returns, so an artifact cannot enter a plan
/// unless its bytes were read and matched both pinned digests. A pin alone is
/// not proof.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifiedArtifact {
    coordinate: MavenCoordinate,
    identity: ForgeFileIdentity,
}

impl VerifiedArtifact {
    pub fn new(coordinate: MavenCoordinate, proof: VerifiedForgeFile) -> Self {
        Self {
            coordinate,
            identity: proof.identity,
        }
    }

    pub fn coordinate(&self) -> &MavenCoordinate {
        &self.coordinate
    }

    pub fn identity(&self) -> &ForgeFileIdentity {
        &self.identity
    }
}

/// One library step in an ordered plan.
///
/// It carries the pin the plan was built from: the origin, length and both
/// digests, so gate 1's "both digests pinned" property holds in the plan's own
/// data rather than by caller assertion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlannedLibrary {
    coordinate: MavenCoordinate,
    origin: FileOrigin,
    path: String,
    size: u64,
    sha1: Sha1Digest,
    sha512: Sha512Digest,
}

impl PlannedLibrary {
    pub fn coordinate(&self) -> &MavenCoordinate {
        &self.coordinate
    }

    pub fn origin(&self) -> &FileOrigin {
        &self.origin
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn sha1(&self) -> &Sha1Digest {
        &self.sha1
    }

    pub fn sha512(&self) -> &Sha512Digest {
        &self.sha512
    }
}

/// One pinned classpath entry of a processor step.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlannedClasspathEntry {
    coordinate: MavenCoordinate,
    sha1: Sha1Digest,
    sha512: Sha512Digest,
}

impl PlannedClasspathEntry {
    pub fn coordinate(&self) -> &MavenCoordinate {
        &self.coordinate
    }

    pub fn sha1(&self) -> &Sha1Digest {
        &self.sha1
    }

    pub fn sha512(&self) -> &Sha512Digest {
        &self.sha512
    }
}

/// One processor step in an ordered plan.
///
/// It is data only. Nothing in this module executes a processor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlannedProcessor {
    jar: MavenCoordinate,
    jar_sha1: Sha1Digest,
    jar_sha512: Sha512Digest,
    classpath: Vec<PlannedClasspathEntry>,
    args: Vec<String>,
    outputs: Vec<(String, String)>,
}

impl PlannedProcessor {
    pub fn jar(&self) -> &MavenCoordinate {
        &self.jar
    }

    pub fn jar_sha1(&self) -> &Sha1Digest {
        &self.jar_sha1
    }

    pub fn jar_sha512(&self) -> &Sha512Digest {
        &self.jar_sha512
    }

    pub fn classpath(&self) -> &[PlannedClasspathEntry] {
        &self.classpath
    }

    pub fn args(&self) -> &[String] {
        &self.args
    }

    pub fn outputs(&self) -> &[(String, String)] {
        &self.outputs
    }
}

/// An ordered, deterministic install plan.
///
/// It is a description for a later install slice: nothing here fetches, writes,
/// executes or launches. `staging_root` is the caller's existing directory; this
/// module never creates it and never writes into it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstallPlan {
    family: LoaderFamily,
    staging_root: PathBuf,
    libraries: Vec<PlannedLibrary>,
    processors: Vec<PlannedProcessor>,
    data: Vec<DataEntry>,
}

impl InstallPlan {
    pub fn family(&self) -> LoaderFamily {
        self.family
    }

    pub fn staging_root(&self) -> &Path {
        &self.staging_root
    }

    pub fn libraries(&self) -> &[PlannedLibrary] {
        &self.libraries
    }

    pub fn processors(&self) -> &[PlannedProcessor] {
        &self.processors
    }

    pub fn data(&self) -> &[DataEntry] {
        &self.data
    }

    /// A stable textual rendering of every plan step.
    ///
    /// It is the determinism surface: two plans over the same input must render
    /// byte-identical lines. A processor step renders its ordered argument list,
    /// so two invocations that differ only in their arguments cannot collide.
    pub fn audit_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        lines.push(format!(
            "plan {} staging={}",
            self.family.provider_id(),
            self.staging_root.display()
        ));
        for library in &self.libraries {
            lines.push(format!(
                "library {} sha1={} sha512={} size={} path={}",
                library.coordinate.canonical(),
                library.sha1.as_str(),
                library.sha512.as_str(),
                library.size,
                library.path
            ));
        }
        for processor in &self.processors {
            let classpath: Vec<String> = processor
                .classpath
                .iter()
                .map(|entry| format!("{}@{}", entry.coordinate.canonical(), entry.sha1.as_str()))
                .collect();
            let outputs: Vec<String> = processor
                .outputs
                .iter()
                .map(|(key, path)| format!("{key}={path}"))
                .collect();
            let args: Vec<String> = processor.args.iter().map(|arg| quote_arg(arg)).collect();
            lines.push(format!(
                "processor {} sha1={} sha512={} classpath={} args={} outputs={}",
                processor.jar.canonical(),
                processor.jar_sha1.as_str(),
                processor.jar_sha512.as_str(),
                classpath.join(","),
                args.join(","),
                outputs.join(";")
            ));
        }
        for entry in &self.data {
            lines.push(format!("data {} client={}", entry.token, entry.client));
        }
        lines
    }
}

/// Render one processor argument so that argument boundaries survive in a
/// single audit line.
///
/// Each argument is quoted, with `\` and `"` escaped and control characters
/// written as `\u{...}`. Quoting is what preserves boundaries: `["a b"]` and
/// `["a", "b"]` render differently, and the escaped separator cannot be forged
/// from argument text.
fn quote_arg(argument: &str) -> String {
    let mut text = String::with_capacity(argument.len() + 2);
    text.push('"');
    for character in argument.chars() {
        match character {
            '\\' => text.push_str("\\\\"),
            '"' => text.push_str("\\\""),
            control if control.is_control() => {
                text.push_str(&format!("\\u{{{:x}}}", control as u32));
            }
            other => text.push(other),
        }
    }
    text.push('"');
    text
}

/// Build the ordered plan for one parsed profile and its verified artifacts.
///
/// Every declared library, processor jar and processor classpath entry must have
/// exactly one verified identity. Ordering is by canonical coordinate, with the
/// declared path as the tie-break, then the processor arguments.
///
/// Refusal precedence is fixed so the reported error never depends on input
/// order. Within each class the lowest canonical coordinate wins:
///
/// 1. `ConflictingArtifact`, when one coordinate carries two different full
///    identities (origin, length, SHA-1 and SHA-512).
/// 2. `MissingArtifact`, then `UnexpectedArtifact`.
/// 3. `SizeConflict`, then `DigestConflict`, then `OriginConflict` within one
///    coordinate, and the lowest conflicting coordinate across the profile.
/// 4. `NonPortableDestination`, when a destination has a non-ASCII component
///    this slice cannot key portably.
/// 5. `DestinationCollision`, when two plan entries claim one portable
///    destination: equal keyed path components, or one keyed path being a
///    proper component-prefix of the other. Libraries and processor outputs
///    share one destination namespace. A key is only allowed when every claim
///    is a library with the same full verified identity; any processor output
///    at a shared key is refused. The lowest keyed destination is named first,
///    with its lowest literal declared path.
///
/// No network, no execution, no creation and no writes. `staging_root` must
/// already exist as an absolute directory.
pub fn plan_install(
    profile: &ForgeInstallProfile,
    artifacts: &[VerifiedArtifact],
    staging_root: &Path,
) -> Result<InstallPlan, ForgePlanError> {
    if !staging_root.is_absolute()
        || !std::fs::metadata(staging_root).is_ok_and(|metadata| metadata.is_dir())
    {
        return Err(ForgePlanError::InvalidStagingRoot);
    }

    // Required set: declared libraries plus every processor dependency. The
    // value is the declared pin, when the profile declares one.
    let mut required: BTreeMap<String, Option<&LibraryEntry>> = BTreeMap::new();
    for library in &profile.libraries {
        required.insert(library.coordinate.canonical(), Some(library));
    }
    for processor in &profile.processors {
        required.entry(processor.jar.canonical()).or_insert(None);
        for dependency in &processor.classpath {
            required.entry(dependency.canonical()).or_insert(None);
        }
    }

    // Verified set: one identity per coordinate. Coordinates that carry more
    // than one full identity are collected and reported by the lowest key, so a
    // pair of conflicting coordinates names the same one in either order.
    let mut verified: BTreeMap<String, &ForgeFileIdentity> = BTreeMap::new();
    let mut conflicting: BTreeSet<String> = BTreeSet::new();
    for artifact in artifacts {
        let coordinate = artifact.coordinate.canonical();
        match verified.get(&coordinate) {
            Some(existing) if identities_conflict(existing, &artifact.identity) => {
                conflicting.insert(coordinate);
            }
            Some(_) => {}
            None => {
                verified.insert(coordinate, &artifact.identity);
            }
        }
    }
    if let Some(coordinate) = conflicting.into_iter().next() {
        return Err(ForgePlanError::ConflictingArtifact { coordinate });
    }

    if let Some((coordinate, _)) = required
        .iter()
        .find(|(coordinate, _)| !verified.contains_key(*coordinate))
    {
        return Err(ForgePlanError::MissingArtifact {
            coordinate: coordinate.clone(),
        });
    }
    if let Some((coordinate, _)) = verified
        .iter()
        .find(|(coordinate, _)| !required.contains_key(*coordinate))
    {
        return Err(ForgePlanError::UnexpectedArtifact {
            coordinate: coordinate.clone(),
        });
    }

    let mut libraries = Vec::with_capacity(profile.libraries.len());
    // Declared-pin conflicts are keyed by canonical coordinate so the lowest
    // one is reported regardless of the order the document lists them in.
    let mut pin_conflicts: BTreeMap<String, ForgePlanError> = BTreeMap::new();
    for library in &profile.libraries {
        let coordinate = library.coordinate.canonical();
        let identity = verified[&coordinate];
        if identity.size() != library.size {
            pin_conflicts
                .entry(coordinate)
                .or_insert(ForgePlanError::SizeConflict {
                    coordinate: library.coordinate.canonical(),
                    declared: library.size,
                    verified: identity.size(),
                });
        } else if identity.sha1() != &library.sha1 {
            pin_conflicts
                .entry(coordinate)
                .or_insert(ForgePlanError::DigestConflict {
                    coordinate: library.coordinate.canonical(),
                    declared: library.sha1.as_str().to_owned(),
                    verified: identity.sha1().as_str().to_owned(),
                });
        } else if identity.origin() != &library.origin {
            pin_conflicts
                .entry(coordinate)
                .or_insert(ForgePlanError::OriginConflict {
                    coordinate: library.coordinate.canonical(),
                    declared: library.origin.as_str().to_owned(),
                    verified: identity.origin().as_str().to_owned(),
                });
        } else {
            libraries.push(PlannedLibrary {
                coordinate: library.coordinate.clone(),
                origin: identity.origin().clone(),
                path: library.path.clone(),
                size: library.size,
                sha1: library.sha1.clone(),
                sha512: identity.sha512().clone(),
            });
        }
    }
    if let Some((_, conflict)) = pin_conflicts.into_iter().next() {
        return Err(conflict);
    }

    let mut processors = Vec::new();
    for processor in profile
        .processors
        .iter()
        .filter(|entry| entry.applies_to_client())
    {
        let coordinate = processor.jar.canonical();
        let identity = verified[&coordinate];
        let mut outputs = processor.outputs.clone();
        outputs.sort();
        // Each classpath entry is pinned in the plan: it must be one of the
        // verified identities the caller supplied, so it cannot appear here
        // without a digest.
        let mut classpath = Vec::with_capacity(processor.classpath.len());
        for dependency in &processor.classpath {
            let entry = verified[&dependency.canonical()];
            classpath.push(PlannedClasspathEntry {
                coordinate: dependency.clone(),
                sha1: entry.sha1().clone(),
                sha512: entry.sha512().clone(),
            });
        }
        processors.push(PlannedProcessor {
            jar: processor.jar.clone(),
            jar_sha1: identity.sha1().clone(),
            jar_sha512: identity.sha512().clone(),
            classpath,
            args: processor.args.clone(),
            outputs,
        });
    }

    libraries.sort_by(|left, right| {
        left.coordinate
            .canonical()
            .cmp(&right.coordinate.canonical())
            .then_with(|| left.path.cmp(&right.path))
    });

    processors.sort_by(|left, right| {
        left.jar
            .canonical()
            .cmp(&right.jar.canonical())
            .then_with(|| left.args.cmp(&right.args))
            .then_with(|| left.outputs.cmp(&right.outputs))
    });

    check_destinations(&libraries, &processors)?;

    let mut data = profile.data.clone();
    data.sort();

    Ok(InstallPlan {
        family: profile.family,
        staging_root: staging_root.to_path_buf(),
        libraries,
        processors,
        data,
    })
}

/// Whether two verified identities pin different bytes: origin, byte length,
/// SHA-1 and SHA-512 must all agree for the two records to be one artifact.
fn identities_conflict(left: &ForgeFileIdentity, right: &ForgeFileIdentity) -> bool {
    left.origin() != right.origin()
        || left.size() != right.size()
        || left.sha1() != right.sha1()
        || left.sha512() != right.sha512()
}

/// Refuse any destination the plan cannot prove is one verified file.
///
/// Every path the plan would write is one namespace: library destinations and
/// processor outputs both land inside the caller's staging root. Paths are
/// compared on a portable key, not as literal strings: each path is revalidated
/// with [`checked_relative_path`], split on `/`, and every component is
/// Unicode-lowercased. Two entries collide when their keyed component sequences
/// are equal, or when one keyed sequence is a proper component-prefix of the
/// other. The prefix case is a file/directory collision: one entry writes `a/b`
/// while another needs `a/b` to be a directory for `a/b/c`. Comparing components
/// rather than raw strings keeps `ab` and `abc` distinct.
///
/// A library step is proven by origin, byte length, SHA-1 and SHA-512. Two
/// library steps at one key are one artifact only when all four agree, and then
/// both stay as steps. A processor output has no digest of its own: its bytes
/// are not independently verified, so equal jars, classpaths and arguments are
/// not proof of equal bytes. A key claimed by more than one processor output, or
/// by a processor output and a library, is therefore refused. A later qualified
/// rewrite contract can bind intermediate and final output identity and order
/// after authentic metadata verification.
///
/// Keys are scanned in sorted order. Claims at one key are ordered by their
/// coordinate or output label, then raw arguments, so their selection never
/// depends on input order. The reported path is the lowest literal declared
/// path at the lowest keyed destination.
fn check_destinations(
    libraries: &[PlannedLibrary],
    processors: &[PlannedProcessor],
) -> Result<(), ForgePlanError> {
    let mut destinations: BTreeMap<Vec<String>, Vec<DestinationClaim<'_>>> = BTreeMap::new();
    for library in libraries {
        destinations
            .entry(destination_key("path", &library.path)?)
            .or_default()
            .push(DestinationClaim {
                label: library.coordinate.canonical(),
                args: &[],
                path: library.path.clone(),
                pin: Some(DestinationPin::library(library)),
            });
    }
    for processor in processors {
        let jar = processor.jar.canonical();
        for (key, path) in &processor.outputs {
            destinations
                .entry(destination_key("outputs", path)?)
                .or_default()
                .push(DestinationClaim {
                    label: format!("processor {jar} output {key}"),
                    args: &processor.args,
                    path: path.clone(),
                    // A processor output has no independently verified bytes.
                    pin: None,
                });
        }
    }
    for claims in destinations.values_mut() {
        claims.sort_by(|left, right| {
            left.cmp_label(right)
                .then_with(|| left.path.cmp(&right.path))
        });
    }

    let mut entries = destinations.iter().peekable();
    while let Some((key, claims)) = entries.next() {
        if claims.len() > 1 && !claims_are_one_library(claims) {
            let (first, disagreement) = first_disagreement(claims);
            let (coordinate, other) = ordered_labels(first, disagreement);
            return Err(ForgePlanError::DestinationCollision {
                path: lowest_path(claims),
                coordinate,
                other,
            });
        }
        // All extensions of a component sequence sort immediately after it, so
        // the next key is the only candidate for a proper prefix of this one.
        if let Some(next) = entries.peek() {
            let (longer_key, longer_claims) = (next.0.as_slice(), next.1.as_slice());
            if longer_key.len() > key.len() && longer_key.starts_with(key.as_slice()) {
                let shallow = lowest_claim(claims);
                let deep = lowest_claim(longer_claims);
                let (coordinate, other) = ordered_labels(shallow, deep);
                return Err(ForgePlanError::DestinationCollision {
                    path: lowest_path(claims),
                    coordinate,
                    other,
                });
            }
        }
    }
    Ok(())
}

/// A portable destination key: validated `/`-separated components, lowercased.
///
/// The path is revalidated here rather than trusted. Parsing already refuses
/// unsafe paths, but the plan's destination namespace must not depend on some
/// other site having done so.
///
/// Components must be ASCII. Lowercasing alone does not make canonically
/// equivalent Unicode spellings one key, and this slice cannot verify how a
/// given filesystem normalises them, so a non-ASCII destination is refused
/// instead of planned under a key that may alias. Real filesystem equivalence
/// belongs to installer qualification, not to this planning gate.
fn destination_key(field: &'static str, path: &str) -> Result<Vec<String>, ForgePlanError> {
    checked_relative_path(field, path)?;
    if !path.is_ascii() {
        return Err(ForgePlanError::NonPortableDestination {
            path: path.to_owned(),
        });
    }
    Ok(path.split('/').map(str::to_lowercase).collect())
}

/// One entry that would write at a destination.
struct DestinationClaim<'a> {
    label: String,
    /// The arguments distinguish derivations with the same jar and output key.
    /// Borrow them so only the two reported claims need full diagnostic labels.
    args: &'a [String],
    path: String,
    /// Library bytes are proven; a processor output has no proven pin.
    pin: Option<DestinationPin>,
}

impl DestinationClaim<'_> {
    fn cmp_label(&self, other: &Self) -> std::cmp::Ordering {
        self.label
            .cmp(&other.label)
            .then_with(|| self.args.cmp(other.args))
    }

    fn diagnostic_label(&self) -> String {
        if self.args.is_empty() {
            self.label.clone()
        } else {
            format!("{} args {:?}", self.label, self.args)
        }
    }
}

/// Whether every claim is a library step, all pinning the same bytes.
fn claims_are_one_library(claims: &[DestinationClaim<'_>]) -> bool {
    let Some(first) = claims.first() else {
        return true;
    };
    let Some(first_pin) = first.pin.as_ref() else {
        return false;
    };
    claims
        .iter()
        .all(|claim| claim.pin.as_ref() == Some(first_pin))
}

/// The sorted first claim and the first claim whose proof disagrees with it.
fn first_disagreement<'a, 'args>(
    claims: &'a [DestinationClaim<'args>],
) -> (&'a DestinationClaim<'args>, &'a DestinationClaim<'args>) {
    let first = &claims[0];
    let other = claims[1..]
        .iter()
        .find(|claim| {
            !first
                .pin
                .as_ref()
                .zip(claim.pin.as_ref())
                .is_some_and(|(left, right)| left == right)
        })
        .unwrap_or(&claims[1]);
    (first, other)
}

/// The two entry labels in sorted order, so the message is order-independent.
fn ordered_labels(left: &DestinationClaim<'_>, right: &DestinationClaim<'_>) -> (String, String) {
    let left = left.diagnostic_label();
    let right = right.diagnostic_label();
    if left <= right {
        (left, right)
    } else {
        (right, left)
    }
}

/// The claim with the lowest literal path at one key, then the lowest label.
fn lowest_claim<'a, 'args>(claims: &'a [DestinationClaim<'args>]) -> &'a DestinationClaim<'args> {
    claims
        .iter()
        .min_by(|left, right| {
            left.path
                .cmp(&right.path)
                .then_with(|| left.cmp_label(right))
        })
        .expect("destination keys are only created with at least one claim")
}

/// The lowest literal declared path at one keyed destination.
fn lowest_path(claims: &[DestinationClaim<'_>]) -> String {
    lowest_claim(claims).path.clone()
}

/// The bytes one library step would put at a destination, as far as the plan
/// can prove them.
///
/// Only library steps have a proven pin. Processor outputs are deliberately
/// absent: their bytes are not independently verified, so equality between
/// producing steps is not evidence of equal content.
#[derive(Clone, Debug, Eq, PartialEq)]
enum DestinationPin {
    /// A library's bytes are pinned by its origin, length and both digests.
    Library {
        origin: String,
        size: u64,
        sha1: String,
        sha512: String,
    },
}

impl DestinationPin {
    fn library(library: &PlannedLibrary) -> Self {
        Self::Library {
            origin: library.origin.as_str().to_owned(),
            size: library.size,
            sha1: library.sha1.as_str().to_owned(),
            sha512: library.sha512.as_str().to_owned(),
        }
    }
}

fn parse_libraries(
    value: &json::Value,
    hosts: &AllowedHosts<'_>,
) -> Result<Vec<LibraryEntry>, ForgePlanError> {
    let mut libraries = Vec::new();
    for (index, entry) in as_array(value, "libraries")?.iter().enumerate() {
        let field = format!("libraries[{index}]");
        let members = as_object(entry, &field)?;
        deny_unknown_fields(members, &["name", "url", "sha1", "size", "path"], &field)?;
        let coordinate = MavenCoordinate::parse(string_member(members, "name")?)?;
        // A wrong-typed or absent origin, digest and length are field errors, not
        // "unpinned" ones: `UnpinnedLibrary` is reserved for a well-formed entry
        // whose pin is refused (zero length or an unparsable SHA-1).
        let url = string_member(members, "url")?;
        let sha1 = string_member(members, "sha1")?;
        let size = uint_member(members, "size")?;
        let path = optional_string_member(members, "path")?;
        libraries.push(LibraryEntry::pinned(
            coordinate, url, size, sha1, path, hosts,
        )?);
    }
    Ok(libraries)
}

fn parse_data(value: &json::Value) -> Result<Vec<DataEntry>, ForgePlanError> {
    let members = as_object(value, "data")?;
    let mut data = Vec::new();
    for (token, sides) in members {
        if !data_token(token) {
            return Err(ForgePlanError::InvalidDataToken {
                token: token.clone(),
            });
        }
        let sides = as_object(sides, "data entry")?;
        deny_unknown_fields(sides, &["client", "server"], &format!("data.{token}"))?;
        data.push(DataEntry {
            token: token.clone(),
            client: string_member(sides, "client")?.to_owned(),
            server: string_member(sides, "server")?.to_owned(),
        });
    }
    data.sort();
    Ok(data)
}

fn parse_processors(
    value: &json::Value,
    tokens: &BTreeSet<&str>,
) -> Result<Vec<ProcessorEntry>, ForgePlanError> {
    let mut processors = Vec::new();
    for (index, entry) in as_array(value, "processors")?.iter().enumerate() {
        let field = format!("processors[{index}]");
        let members = as_object(entry, &field)?;
        deny_unknown_fields(
            members,
            &["jar", "classpath", "args", "outputs", "sides"],
            &field,
        )?;
        let jar = MavenCoordinate::parse(string_member(members, "jar")?)?;
        let mut classpath = Vec::new();
        for (position, coordinate) in as_array(member(members, "classpath")?, "classpath")?
            .iter()
            .enumerate()
        {
            let coordinate = as_string(coordinate, "classpath entry")?;
            let parsed = MavenCoordinate::parse(coordinate).map_err(|_| {
                ForgePlanError::InvalidCoordinate {
                    coordinate: format!("{field}.classpath[{position}] {coordinate}"),
                }
            })?;
            classpath.push(parsed);
        }
        let mut args = Vec::new();
        for argument in as_array(member(members, "args")?, "args")? {
            let argument = as_string(argument, "processor argument")?.to_owned();
            for token in referenced_tokens(&argument) {
                if !tokens.contains(token.as_str()) {
                    return Err(ForgePlanError::UnresolvedDataToken { token });
                }
            }
            args.push(argument);
        }
        let outputs = as_object(member(members, "outputs")?, "outputs")?;
        if outputs.is_empty() {
            return Err(ForgePlanError::ProcessorWithoutOutputs {
                processor: jar.canonical(),
            });
        }
        let mut declared = Vec::with_capacity(outputs.len());
        for (key, path) in outputs {
            if key.is_empty() || key.len() > MAX_TOKEN_BYTES || key.chars().any(char::is_control) {
                return Err(ForgePlanError::InvalidDataToken { token: key.clone() });
            }
            declared.push((
                key.clone(),
                checked_relative_path("outputs", as_string(path, "output path")?)?,
            ));
        }
        declared.sort();
        let mut sides = Vec::new();
        if let Some((_, value)) = members.iter().find(|(key, _)| key == "sides") {
            for side in as_array(value, "sides")? {
                sides.push(match as_string(side, "side")? {
                    "client" => Side::Client,
                    "server" => Side::Server,
                    other => {
                        return Err(ForgePlanError::UnsupportedSide {
                            side: other.to_owned(),
                        });
                    }
                });
            }
            if sides.is_empty() {
                return Err(ForgePlanError::UnsupportedSide {
                    side: String::new(),
                });
            }
            sides.sort();
            sides.dedup();
        }
        processors.push(ProcessorEntry {
            jar,
            classpath,
            args,
            outputs: declared,
            sides,
        });
    }
    Ok(processors)
}

/// Every `${TOKEN}` reference in one processor argument, in order.
fn referenced_tokens(argument: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut rest = argument;
    while let Some(start) = rest.find("${") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            break;
        };
        tokens.push(after[..end].to_owned());
        rest = &after[end + 1..];
    }
    tokens
}

fn data_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= MAX_TOKEN_BYTES
        && token.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')
        })
}

fn check_duplicate_coordinates(libraries: &[LibraryEntry]) -> Result<(), ForgePlanError> {
    // A coordinate declared twice is refused even when both declarations agree:
    // two steps for one artifact would make the plan ambiguous about which
    // declared path and pin apply. A processor jar or classpath entry may repeat
    // a library, but it cannot contradict it: the entry is that same library's
    // own pin, so there is nothing further to compare once the library list is
    // unambiguous.
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for library in libraries {
        let coordinate = library.coordinate.canonical();
        if !seen.insert(coordinate.clone()) {
            return Err(ForgePlanError::DuplicateCoordinate { coordinate });
        }
    }
    Ok(())
}

fn deny_unknown_fields(
    entries: &[(String, json::Value)],
    allowed: &[&str],
    context: &str,
) -> Result<(), ForgePlanError> {
    for (key, _) in entries {
        if !allowed.contains(&key.as_str()) {
            return Err(ForgePlanError::UnsupportedField {
                field: format!("{context}.{key}"),
            });
        }
    }
    Ok(())
}

fn member<'a>(
    entries: &'a [(String, json::Value)],
    key: &'static str,
) -> Result<&'a json::Value, ForgePlanError> {
    entries
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
        .ok_or(ForgePlanError::MissingField { field: key })
}

fn string_member<'a>(
    entries: &'a [(String, json::Value)],
    key: &'static str,
) -> Result<&'a str, ForgePlanError> {
    as_string(member(entries, key)?, key)
}

/// Read an optional string member: absent means `None`, but a present member of
/// any other JSON kind is a field error rather than an absent member.
fn optional_string_member<'a>(
    entries: &'a [(String, json::Value)],
    key: &'static str,
) -> Result<Option<&'a str>, ForgePlanError> {
    match entries.iter().find(|(name, _)| name == key) {
        Some((_, value)) => as_string(value, key).map(Some),
        None => Ok(None),
    }
}

fn uint_member(
    entries: &[(String, json::Value)],
    key: &'static str,
) -> Result<u64, ForgePlanError> {
    as_uint(member(entries, key)?, key)
}

fn as_object<'a>(
    value: &'a json::Value,
    field: &str,
) -> Result<&'a [(String, json::Value)], ForgePlanError> {
    match value {
        json::Value::Object(entries) => Ok(entries),
        _ => Err(ForgePlanError::FieldType {
            field: field.to_owned(),
            expected: "object",
        }),
    }
}

fn as_array<'a>(value: &'a json::Value, field: &str) -> Result<&'a [json::Value], ForgePlanError> {
    match value {
        json::Value::Array(entries) => Ok(entries),
        _ => Err(ForgePlanError::FieldType {
            field: field.to_owned(),
            expected: "array",
        }),
    }
}

fn as_string<'a>(value: &'a json::Value, field: &str) -> Result<&'a str, ForgePlanError> {
    match value {
        json::Value::String(text) => Ok(text),
        _ => Err(ForgePlanError::FieldType {
            field: field.to_owned(),
            expected: "string",
        }),
    }
}

fn as_uint(value: &json::Value, field: &str) -> Result<u64, ForgePlanError> {
    match value {
        json::Value::Number(text) => text.parse::<u64>().map_err(|_| ForgePlanError::FieldType {
            field: field.to_owned(),
            expected: "unsigned integer",
        }),
        _ => Err(ForgePlanError::FieldType {
            field: field.to_owned(),
            expected: "unsigned integer",
        }),
    }
}

/// A strict, dependency-free JSON reader.
///
/// `carbon-setup` does not depend on `serde_json`, and this slice must not add
/// dependencies, so the module carries the smallest reader that meets the
/// hostile-input contract: UTF-8 strings with full escape handling, strict number
/// grammar, a nesting limit, no trailing bytes, and duplicate object keys
/// refused rather than resolved last-wins.
pub(crate) mod json {
    use super::{ForgePlanError, MAX_JSON_DEPTH};

    #[derive(Clone, Debug, PartialEq)]
    pub(crate) enum Value {
        Null,
        Bool(bool),
        Number(String),
        String(String),
        Array(Vec<Value>),
        Object(Vec<(String, Value)>),
    }

    pub(crate) fn parse(bytes: &[u8]) -> Result<Value, ForgePlanError> {
        let mut parser = Parser { bytes, at: 0 };
        parser.skip_whitespace();
        let value = parser.value(0)?;
        parser.skip_whitespace();
        if parser.at != bytes.len() {
            return Err(ForgePlanError::MalformedJson { offset: parser.at });
        }
        Ok(value)
    }

    struct Parser<'a> {
        bytes: &'a [u8],
        at: usize,
    }

    impl Parser<'_> {
        fn peek(&self) -> Option<u8> {
            self.bytes.get(self.at).copied()
        }

        fn bump(&mut self) -> Result<u8, ForgePlanError> {
            let byte = self
                .peek()
                .ok_or(ForgePlanError::MalformedJson { offset: self.at })?;
            self.at += 1;
            Ok(byte)
        }

        fn expect(&mut self, byte: u8) -> Result<(), ForgePlanError> {
            if self.bump()? == byte {
                Ok(())
            } else {
                Err(ForgePlanError::MalformedJson {
                    offset: self.at - 1,
                })
            }
        }

        fn skip_whitespace(&mut self) {
            while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
                self.at += 1;
            }
        }

        fn value(&mut self, depth: usize) -> Result<Value, ForgePlanError> {
            if depth > MAX_JSON_DEPTH {
                return Err(ForgePlanError::MalformedJson { offset: self.at });
            }
            match self.peek() {
                Some(b'{') => self.object(depth),
                Some(b'[') => self.array(depth),
                Some(b'"') => self.string().map(Value::String),
                Some(b't') => {
                    self.literal(b"true")?;
                    Ok(Value::Bool(true))
                }
                Some(b'f') => {
                    self.literal(b"false")?;
                    Ok(Value::Bool(false))
                }
                Some(b'n') => {
                    self.literal(b"null")?;
                    Ok(Value::Null)
                }
                Some(b'-' | b'0'..=b'9') => self.number(),
                _ => Err(ForgePlanError::MalformedJson { offset: self.at }),
            }
        }

        fn literal(&mut self, literal: &[u8]) -> Result<(), ForgePlanError> {
            for expected in literal {
                self.expect(*expected)?;
            }
            Ok(())
        }

        fn object(&mut self, depth: usize) -> Result<Value, ForgePlanError> {
            self.expect(b'{')?;
            self.skip_whitespace();
            let mut entries: Vec<(String, Value)> = Vec::new();
            // Duplicate detection through a set: a per-key scan of `entries`
            // would make parsing quadratic in an object with many members, and
            // the parser is deliberately callable on unverified bytes.
            let mut keys: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
            if self.peek() == Some(b'}') {
                self.at += 1;
                return Ok(Value::Object(entries));
            }
            loop {
                self.skip_whitespace();
                let key = self.string()?;
                if !keys.insert(key.clone()) {
                    return Err(ForgePlanError::DuplicateKey { key });
                }
                self.skip_whitespace();
                self.expect(b':')?;
                self.skip_whitespace();
                let value = self.value(depth + 1)?;
                entries.push((key, value));
                self.skip_whitespace();
                match self.bump()? {
                    b',' => {}
                    b'}' => return Ok(Value::Object(entries)),
                    _ => {
                        return Err(ForgePlanError::MalformedJson {
                            offset: self.at - 1,
                        })
                    }
                }
            }
        }

        fn array(&mut self, depth: usize) -> Result<Value, ForgePlanError> {
            self.expect(b'[')?;
            self.skip_whitespace();
            let mut entries = Vec::new();
            if self.peek() == Some(b']') {
                self.at += 1;
                return Ok(Value::Array(entries));
            }
            loop {
                self.skip_whitespace();
                entries.push(self.value(depth + 1)?);
                self.skip_whitespace();
                match self.bump()? {
                    b',' => {}
                    b']' => return Ok(Value::Array(entries)),
                    _ => {
                        return Err(ForgePlanError::MalformedJson {
                            offset: self.at - 1,
                        })
                    }
                }
            }
        }

        fn number(&mut self) -> Result<Value, ForgePlanError> {
            let start = self.at;
            while matches!(
                self.peek(),
                Some(b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
            ) {
                self.at += 1;
            }
            let text = std::str::from_utf8(&self.bytes[start..self.at])
                .map_err(|_| ForgePlanError::MalformedJson { offset: start })?;
            if !valid_number(text) {
                return Err(ForgePlanError::MalformedJson { offset: start });
            }
            Ok(Value::Number(text.to_owned()))
        }

        fn string(&mut self) -> Result<String, ForgePlanError> {
            self.expect(b'"')?;
            let mut out = Vec::new();
            loop {
                let byte = self.bump()?;
                match byte {
                    b'"' => break,
                    b'\\' => {
                        let escape = self.bump()?;
                        match escape {
                            b'"' => out.push(b'"'),
                            b'\\' => out.push(b'\\'),
                            b'/' => out.push(b'/'),
                            b'b' => out.push(0x08),
                            b'f' => out.push(0x0c),
                            b'n' => out.push(b'\n'),
                            b'r' => out.push(b'\r'),
                            b't' => out.push(b'\t'),
                            b'u' => {
                                let mut code = self.hex4()?;
                                if (0xD800..0xDC00).contains(&code) {
                                    self.expect(b'\\')?;
                                    self.expect(b'u')?;
                                    let low = self.hex4()?;
                                    if !(0xDC00..0xE000).contains(&low) {
                                        return Err(ForgePlanError::MalformedJson {
                                            offset: self.at,
                                        });
                                    }
                                    code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                                } else if (0xDC00..0xE000).contains(&code) {
                                    return Err(ForgePlanError::MalformedJson { offset: self.at });
                                }
                                let character = char::from_u32(code)
                                    .ok_or(ForgePlanError::MalformedJson { offset: self.at })?;
                                let mut buffer = [0u8; 4];
                                out.extend_from_slice(
                                    character.encode_utf8(&mut buffer).as_bytes(),
                                );
                            }
                            _ => {
                                return Err(ForgePlanError::MalformedJson {
                                    offset: self.at - 1,
                                })
                            }
                        }
                    }
                    0x00..=0x1f => {
                        return Err(ForgePlanError::MalformedJson {
                            offset: self.at - 1,
                        })
                    }
                    other => out.push(other),
                }
            }
            String::from_utf8(out).map_err(|_| ForgePlanError::MalformedJson { offset: self.at })
        }

        fn hex4(&mut self) -> Result<u32, ForgePlanError> {
            let mut value = 0u32;
            for _ in 0..4 {
                let digit = self.bump()?;
                let digit = (digit as char)
                    .to_digit(16)
                    .ok_or(ForgePlanError::MalformedJson {
                        offset: self.at - 1,
                    })?;
                value = value * 16 + digit;
            }
            Ok(value)
        }
    }

    fn valid_number(text: &str) -> bool {
        let bytes = text.as_bytes();
        let mut at = 0;
        if bytes.get(at) == Some(&b'-') {
            at += 1;
        }
        match bytes.get(at) {
            Some(b'0') => at += 1,
            Some(b'1'..=b'9') => {
                at += 1;
                while matches!(bytes.get(at), Some(b'0'..=b'9')) {
                    at += 1;
                }
            }
            _ => return false,
        }
        if bytes.get(at) == Some(&b'.') {
            at += 1;
            if !matches!(bytes.get(at), Some(b'0'..=b'9')) {
                return false;
            }
            while matches!(bytes.get(at), Some(b'0'..=b'9')) {
                at += 1;
            }
        }
        if matches!(bytes.get(at), Some(b'e' | b'E')) {
            at += 1;
            if matches!(bytes.get(at), Some(b'+' | b'-')) {
                at += 1;
            }
            if !matches!(bytes.get(at), Some(b'0'..=b'9')) {
                return false;
            }
            while matches!(bytes.get(at), Some(b'0'..=b'9')) {
                at += 1;
            }
        }
        at == bytes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io, io::Cursor};

    const FORGE_HOSTS: &[&str] = &["maven.minecraftforge.net"];
    const NEOFORGE_HOSTS: &[&str] = &["maven.neoforged.net"];
    const MINIMAL: &str = include_str!("../fixtures/forge_family/install_profile_minimal.json");
    const NEOFORGE: &str = include_str!("../fixtures/forge_family/install_profile_neoforge.json");
    const DESCRIPTOR: &str =
        include_str!("../fixtures/forge_family/version_descriptor_minimal.json");
    const UNKNOWN_SCHEMA: &str =
        include_str!("../fixtures/forge_family/install_profile_unknown_schema.json");
    const UNSUPPORTED_FIELD: &str =
        include_str!("../fixtures/forge_family/install_profile_unsupported_field.json");
    const PATH_ESCAPE: &str =
        include_str!("../fixtures/forge_family/install_profile_path_escape.json");
    const DUPLICATE_DIGEST: &str =
        include_str!("../fixtures/forge_family/install_profile_duplicate_digest.json");
    const HOST_NOT_ALLOWED: &str =
        include_str!("../fixtures/forge_family/install_profile_host_not_allowed.json");

    const FORGE_UNIVERSAL: &str = "net.minecraftforge:forge:1.21.1-47.2.0:universal";
    const COREMODS: &str = "net.minecraftforge:coremods:5.2.3";
    const INSTALLERTOOLS: &str = "net.minecraftforge:installertools:1.4.2";
    const FORGE_UNIVERSAL_URL: &str = "https://maven.minecraftforge.net/net/minecraftforge/forge/1.21.1-47.2.0/forge-1.21.1-47.2.0-universal.jar";
    const COREMODS_URL: &str =
        "https://maven.minecraftforge.net/net/minecraftforge/coremods/5.2.3/coremods-5.2.3.jar";
    const INSTALLERTOOLS_URL: &str = "https://maven.minecraftforge.net/installertools-1.4.2.jar";
    const NEOFORGE_UNIVERSAL: &str = "net.neoforged:neoforge:21.1.1:universal";
    const NEOFORGE_UNIVERSAL_URL: &str = "https://maven.neoforged.net/releases/net/neoforged/neoforge/21.1.1/neoforge-21.1.1-universal.jar";
    const NEOFORGE_INSTALLERTOOLS: &str = "net.neoforged:installertools:1.4.2";

    // Digests of the synthetic fixture bytes below. The fixture JSON files pin
    // these exact values, and every plan-level test verifies the same bytes on
    // disk, so a plan never runs against an unverified pin.
    const SHA1_A: &str = "db2be71fdd006a6e9cbab1493ca1e935f9ce6588";
    const SHA1_B: &str = "c65aa3079cf0214571984a7a3ace4e142c701529";
    const SHA1_C: &str = "1a90f66d9b299cd93dac6eca7b97e533eec6760a";
    const SHA1_D: &str = "4d54c169f8242f8398efbdb74d264b37420ed368";
    const NEO_SHA1: &str = "11233cfabb6c5cd204f365fb72f75a014a25561c";
    const NEO_TOOLS_SHA1: &str = "f6fe6542033f7cbf65be4a24aece8cbdcc620950";
    // A syntactically valid SHA-512 used only where a pin is checked against a
    // reader but never against fixture bytes.
    const SHA512_STUB: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    const FORGE_PHRASE: &str = "net.minecraftforge:forge:1.21.1-47.2.0:universal\n";
    const COREMODS_PHRASE: &str = "net.minecraftforge:coremods:5.2.3\n";
    const COREMODS_OTHER_PHRASE: &str = "net.minecraftforge:coremods:5.2.3:other\n";
    const TOOLS_PHRASE: &str = "net.minecraftforge:installertools:1.4.2\n";
    const NEO_PHRASE: &str = "net.neoforged:neoforge:21.1.1:universal\n";
    const NEO_TOOLS_PHRASE: &str = "net.neoforged:installertools:1.4.2\n";

    fn hosts(hosts: &'static [&'static str]) -> AllowedHosts<'static> {
        AllowedHosts::new(hosts).unwrap()
    }

    /// Deterministic bytes of a given length: the phrase repeated cyclically.
    fn bytes_of(phrase: &str, size: usize) -> Vec<u8> {
        let seed = phrase.as_bytes();
        let mut bytes = Vec::with_capacity(size);
        while bytes.len() < size {
            let take = (size - bytes.len()).min(seed.len());
            bytes.extend_from_slice(&seed[..take]);
        }
        bytes
    }

    fn identity(origin: &str, sha1: &str, size: u64) -> ForgeFileIdentity {
        ForgeFileIdentity::pinned(
            FileOrigin::https(origin).unwrap(),
            size,
            Sha1Digest::parse(sha1).unwrap(),
            Sha512Digest::parse(SHA512_STUB).unwrap(),
        )
        .unwrap()
    }

    /// Pin bytes, write them to disk and verify them, so the returned artifact
    /// carries a real proof token rather than a fabricated identity.
    fn artifact(coordinate: &str, origin: &str, bytes: &[u8]) -> VerifiedArtifact {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("artifact.bin");
        std::fs::write(&path, bytes).unwrap();
        let identity = ForgeFileIdentity::pinned(
            FileOrigin::https(origin).unwrap(),
            bytes.len() as u64,
            Sha1Digest::parse(&hex::encode(Sha1::digest(bytes))).unwrap(),
            Sha512Digest::parse(&hex::encode(Sha512::digest(bytes))).unwrap(),
        )
        .unwrap();
        let proof = identity
            .verify(std::fs::File::open(&path).unwrap())
            .unwrap();
        VerifiedArtifact::new(MavenCoordinate::parse(coordinate).unwrap(), proof)
    }

    /// A planned library with a real digest pin, for destination-key tests that
    /// exercise the checker directly where parsing cannot build the shape.
    fn planned_library(coordinate: &str, path: &str, origin: &str, bytes: &[u8]) -> PlannedLibrary {
        PlannedLibrary {
            coordinate: MavenCoordinate::parse(coordinate).unwrap(),
            origin: FileOrigin::https(origin).unwrap(),
            path: path.to_owned(),
            size: bytes.len() as u64,
            sha1: Sha1Digest::parse(&hex::encode(Sha1::digest(bytes))).unwrap(),
            sha512: Sha512Digest::parse(&hex::encode(Sha512::digest(bytes))).unwrap(),
        }
    }

    fn staging_names(path: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(path)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn forge_artifacts() -> Vec<VerifiedArtifact> {
        vec![
            artifact(
                FORGE_UNIVERSAL,
                FORGE_UNIVERSAL_URL,
                &bytes_of(FORGE_PHRASE, 1024),
            ),
            artifact(COREMODS, COREMODS_URL, &bytes_of(COREMODS_PHRASE, 2048)),
            artifact(
                INSTALLERTOOLS,
                INSTALLERTOOLS_URL,
                &bytes_of(TOOLS_PHRASE, 512),
            ),
        ]
    }

    fn minimal_profile() -> ForgeInstallProfile {
        ForgeInstallProfile::parse(LoaderFamily::Forge, MINIMAL.as_bytes(), &hosts(FORGE_HOSTS))
            .unwrap()
    }

    #[test]
    fn minimal_profile_plans_in_deterministic_coordinate_order() {
        let profile = minimal_profile();
        assert_eq!(profile.family(), LoaderFamily::Forge);
        assert_eq!(profile.spec(), 1);
        assert_eq!(profile.minecraft(), "1.21.1");
        assert_eq!(profile.json_path(), "version.json");
        assert_eq!(
            profile.jar_path(),
            Some("forge-1.21.1-47.2.0-universal.jar")
        );
        assert_eq!(profile.libraries().len(), 2);
        assert_eq!(profile.processors().len(), 1);
        assert_eq!(profile.processors()[0].classpath().len(), 1);
        assert!(profile.processors()[0].applies_to_client());

        let tmp = tempfile::tempdir().unwrap();
        let plan = plan_install(&profile, &forge_artifacts(), tmp.path()).unwrap();

        let libraries: Vec<String> = plan
            .libraries()
            .iter()
            .map(|library| library.coordinate().canonical())
            .collect();
        assert_eq!(
            libraries,
            vec![COREMODS.to_owned(), FORGE_UNIVERSAL.to_owned()]
        );
        assert_eq!(
            plan.libraries()[0].path(),
            "net/minecraftforge/coremods/5.2.3/coremods-5.2.3.jar"
        );

        assert_eq!(plan.processors().len(), 1);
        assert_eq!(plan.processors()[0].jar().canonical(), INSTALLERTOOLS);
        assert_eq!(plan.processors()[0].jar_sha1().as_str(), SHA1_C);
        assert_eq!(
            plan.processors()[0].outputs(),
            &[("{output}".to_owned(), "data/mappings.tsrg".to_owned())]
        );

        let tokens: Vec<&str> = plan.data().iter().map(DataEntry::token).collect();
        assert_eq!(tokens, vec!["MCP_DATA", "MC_JAR"]);
        assert_eq!(plan.staging_root(), tmp.path());
    }

    #[test]
    fn missing_artifact_is_named_by_its_canonical_coordinate() {
        let profile = minimal_profile();
        let mut artifacts = forge_artifacts();
        artifacts.retain(|artifact| artifact.coordinate().canonical() != COREMODS);
        let tmp = tempfile::tempdir().unwrap();

        let error = plan_install(&profile, &artifacts, tmp.path()).unwrap_err();
        assert_eq!(
            error,
            ForgePlanError::MissingArtifact {
                coordinate: COREMODS.to_owned()
            }
        );
        assert!(error.to_string().contains(COREMODS), "{error}");
    }

    #[test]
    fn verified_identity_refuses_short_long_and_corrupt_bytes_distinctly() {
        let bytes = b"synthetic forge family artifact";
        let length = bytes.len() as u64;
        let good = ForgeFileIdentity::pinned(
            FileOrigin::https("https://example.invalid/a.jar").unwrap(),
            length,
            Sha1Digest::parse(&hex::encode(Sha1::digest(bytes))).unwrap(),
            Sha512Digest::parse(&hex::encode(Sha512::digest(bytes))).unwrap(),
        )
        .unwrap();
        assert_eq!(good.verify(Cursor::new(bytes)).unwrap().identity(), &good);

        assert_eq!(
            good.verify(Cursor::new(&bytes[..bytes.len() - 1]))
                .unwrap_err(),
            ForgePlanError::ShortFile {
                expected: length,
                actual: length - 1,
            }
        );

        let mut longer = bytes.to_vec();
        longer.push(b'!');
        let error = good.verify(Cursor::new(longer)).unwrap_err();
        assert_eq!(
            error,
            ForgePlanError::LengthMismatch {
                expected: length,
                actual: length + 1,
            }
        );

        let wrong_sha1 = ForgeFileIdentity::pinned(
            FileOrigin::https("https://example.invalid/a.jar").unwrap(),
            length,
            Sha1Digest::parse(SHA1_A).unwrap(),
            Sha512Digest::parse(&hex::encode(Sha512::digest(bytes))).unwrap(),
        )
        .unwrap();
        assert_eq!(
            wrong_sha1.verify(Cursor::new(bytes)).unwrap_err(),
            ForgePlanError::Sha1Mismatch
        );

        let wrong_sha512 = ForgeFileIdentity::pinned(
            FileOrigin::https("https://example.invalid/a.jar").unwrap(),
            length,
            Sha1Digest::parse(&hex::encode(Sha1::digest(bytes))).unwrap(),
            Sha512Digest::parse(SHA512_STUB).unwrap(),
        )
        .unwrap();
        assert_eq!(
            wrong_sha512.verify(Cursor::new(bytes)).unwrap_err(),
            ForgePlanError::Sha512Mismatch
        );

        struct Broken;
        impl io::Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("synthetic read failure"))
            }
        }
        assert_eq!(
            good.verify(Broken).unwrap_err(),
            ForgePlanError::PartialRead
        );

        assert_eq!(
            ForgeFileIdentity::pinned(
                FileOrigin::https("https://example.invalid/a.jar").unwrap(),
                0,
                Sha1Digest::parse(SHA1_A).unwrap(),
                Sha512Digest::parse(SHA512_STUB).unwrap(),
            )
            .unwrap_err(),
            ForgePlanError::UnpinnedFile
        );
    }

    #[test]
    fn duplicate_coordinate_with_conflicting_digest_is_refused() {
        let error = ForgeInstallProfile::parse(
            LoaderFamily::Forge,
            DUPLICATE_DIGEST.as_bytes(),
            &hosts(FORGE_HOSTS),
        )
        .unwrap_err();
        assert_eq!(
            error,
            ForgePlanError::DuplicateCoordinate {
                coordinate: COREMODS.to_owned()
            }
        );
    }

    #[test]
    fn conflicting_verified_identities_are_refused() {
        let profile = minimal_profile();
        let mut artifacts = forge_artifacts();
        artifacts.push(artifact(
            COREMODS,
            COREMODS_URL,
            &bytes_of(COREMODS_OTHER_PHRASE, 2048),
        ));
        let tmp = tempfile::tempdir().unwrap();

        assert_eq!(
            plan_install(&profile, &artifacts, tmp.path()).unwrap_err(),
            ForgePlanError::ConflictingArtifact {
                coordinate: COREMODS.to_owned()
            }
        );
    }

    #[test]
    fn declared_size_digest_and_origin_conflicts_are_distinct() {
        let profile = minimal_profile();
        let tmp = tempfile::tempdir().unwrap();

        let mut wrong_size = forge_artifacts();
        wrong_size[1] = artifact(COREMODS, COREMODS_URL, &bytes_of(COREMODS_PHRASE, 2049));
        assert_eq!(
            plan_install(&profile, &wrong_size, tmp.path()).unwrap_err(),
            ForgePlanError::SizeConflict {
                coordinate: COREMODS.to_owned(),
                declared: 2048,
                verified: 2049,
            }
        );

        let mut wrong_digest = forge_artifacts();
        wrong_digest[1] = artifact(
            COREMODS,
            COREMODS_URL,
            &bytes_of(COREMODS_OTHER_PHRASE, 2048),
        );
        assert_eq!(
            plan_install(&profile, &wrong_digest, tmp.path()).unwrap_err(),
            ForgePlanError::DigestConflict {
                coordinate: COREMODS.to_owned(),
                declared: SHA1_B.to_owned(),
                verified: SHA1_D.to_owned(),
            }
        );

        let mut wrong_origin = forge_artifacts();
        wrong_origin[1] = artifact(
            COREMODS,
            "https://maven.minecraftforge.net/other/coremods-5.2.3.jar",
            &bytes_of(COREMODS_PHRASE, 2048),
        );
        assert_eq!(
            plan_install(&profile, &wrong_origin, tmp.path()).unwrap_err(),
            ForgePlanError::OriginConflict {
                coordinate: COREMODS.to_owned(),
                declared: COREMODS_URL.to_owned(),
                verified: "https://maven.minecraftforge.net/other/coremods-5.2.3.jar".to_owned(),
            }
        );

        let mut extra = forge_artifacts();
        extra.push(artifact(
            "net.minecraftforge:unlisted:1.0",
            "https://maven.minecraftforge.net/net/minecraftforge/unlisted/1.0/unlisted-1.0.jar",
            &bytes_of("net.minecraftforge:unlisted:1.0\n", 16),
        ));
        assert_eq!(
            plan_install(&profile, &extra, tmp.path()).unwrap_err(),
            ForgePlanError::UnexpectedArtifact {
                coordinate: "net.minecraftforge:unlisted:1.0".to_owned()
            }
        );
    }

    #[test]
    fn path_escapes_absolute_paths_and_device_names_are_refused() {
        let error = ForgeInstallProfile::parse(
            LoaderFamily::Forge,
            PATH_ESCAPE.as_bytes(),
            &hosts(FORGE_HOSTS),
        )
        .unwrap_err();
        assert_eq!(
            error,
            ForgePlanError::UnsafePath {
                field: "path",
                path: "../../etc/evil.jar".to_owned(),
            }
        );

        for path in [
            "/absolute.jar",
            "C:/windows.jar",
            "net\\minecraft\\x.jar",
            "a/../b.jar",
            "../escape.jar",
            "CON",
            "nul.txt",
            "aux.jar",
            "com1",
            "lpt9.jar",
            "trailing.",
            "trailing ",
            "double//slash.jar",
            "./relative.jar",
            "stream.jar:ads",
            "wild?card.jar",
        ] {
            let error = checked_relative_path("path", path).unwrap_err();
            assert!(
                matches!(error, ForgePlanError::UnsafePath { field: "path", .. }),
                "{path}: {error:?}"
            );
        }
        assert_eq!(
            checked_relative_path("path", "net/minecraftforge/x.jar").unwrap(),
            "net/minecraftforge/x.jar"
        );
        assert_eq!(
            archive_path("json", "/version.json").unwrap(),
            "version.json"
        );
        assert_eq!(
            archive_path("path", "version.json").unwrap(),
            "version.json"
        );
    }

    #[test]
    fn unknown_or_missing_schema_is_refused() {
        assert_eq!(
            ForgeInstallProfile::parse(
                LoaderFamily::Forge,
                UNKNOWN_SCHEMA.as_bytes(),
                &hosts(FORGE_HOSTS)
            )
            .unwrap_err(),
            ForgePlanError::UnsupportedSchema { found: 2 }
        );

        let missing = br#"{"profile":"forge","version":"x","minecraft":"1.21.1","json":"/version.json","libraries":[],"processors":[],"data":{}}"#;
        assert_eq!(
            ForgeInstallProfile::parse(LoaderFamily::Forge, missing, &hosts(FORGE_HOSTS))
                .unwrap_err(),
            ForgePlanError::MissingField { field: "spec" }
        );

        let legacy = br#"{"install":{},"versionInfo":{}}"#;
        assert_eq!(
            ForgeInstallProfile::parse(LoaderFamily::Forge, legacy, &hosts(FORGE_HOSTS))
                .unwrap_err(),
            ForgePlanError::LegacyInstallProfile
        );

        let fractional = br#"{"spec":1.5,"profile":"forge","version":"x","minecraft":"1.21.1","json":"/version.json","libraries":[],"processors":[],"data":{}}"#;
        assert_eq!(
            ForgeInstallProfile::parse(LoaderFamily::Forge, fractional, &hosts(FORGE_HOSTS))
                .unwrap_err(),
            ForgePlanError::FieldType {
                field: "spec".to_owned(),
                expected: "unsigned integer",
            }
        );
    }

    #[test]
    fn hosts_outside_the_explicit_allowlist_are_refused() {
        let error = ForgeInstallProfile::parse(
            LoaderFamily::Forge,
            HOST_NOT_ALLOWED.as_bytes(),
            &hosts(FORGE_HOSTS),
        )
        .unwrap_err();
        assert_eq!(
            error,
            ForgePlanError::HostNotAllowed {
                host: "mirror.invalid".to_owned()
            }
        );

        let insecure = br#"{"spec":1,"profile":"forge","version":"x","minecraft":"1.21.1","json":"/version.json","libraries":[{"name":"g:a:1","url":"http://maven.minecraftforge.net/g/a/1/a-1.jar","sha1":"1111111111111111111111111111111111111111","size":1}],"processors":[],"data":{}}"#;
        assert_eq!(
            ForgeInstallProfile::parse(LoaderFamily::Forge, insecure, &hosts(FORGE_HOSTS))
                .unwrap_err(),
            ForgePlanError::LibraryInsecureOrigin {
                coordinate: "g:a:1".to_owned()
            }
        );

        // An absent pin is a field error naming the missing member, distinct from
        // `UnpinnedLibrary`, which is reserved for a present pin that is refused.
        let unpinned = br#"{"spec":1,"profile":"forge","version":"x","minecraft":"1.21.1","json":"/version.json","libraries":[{"name":"g:a:1","url":"https://maven.minecraftforge.net/g/a/1/a-1.jar"}],"processors":[],"data":{}}"#;
        assert_eq!(
            ForgeInstallProfile::parse(LoaderFamily::Forge, unpinned, &hosts(FORGE_HOSTS))
                .unwrap_err(),
            ForgePlanError::MissingField { field: "sha1" }
        );
        let mistyped = br#"{"spec":1,"profile":"forge","version":"x","minecraft":"1.21.1","json":"/version.json","libraries":[{"name":"g:a:1","url":"https://maven.minecraftforge.net/g/a/1/a-1.jar","sha1":17,"size":1}],"processors":[],"data":{}}"#;
        assert_eq!(
            ForgeInstallProfile::parse(LoaderFamily::Forge, mistyped, &hosts(FORGE_HOSTS))
                .unwrap_err(),
            ForgePlanError::FieldType {
                field: "sha1".to_owned(),
                expected: "string"
            }
        );
    }

    #[test]
    fn unsupported_fields_are_refused_instead_of_ignored() {
        assert_eq!(
            ForgeInstallProfile::parse(
                LoaderFamily::Forge,
                UNSUPPORTED_FIELD.as_bytes(),
                &hosts(FORGE_HOSTS)
            )
            .unwrap_err(),
            ForgePlanError::UnsupportedField {
                field: "install_profile.hideServer".to_owned()
            }
        );

        let descriptor =
            br#"{"id":"x","inheritsFrom":"1.21.1","mainClass":"m","libraries":[],"arguments":{}}"#;
        assert_eq!(
            ForgeVersionDescriptor::parse(LoaderFamily::Forge, descriptor, &hosts(FORGE_HOSTS))
                .unwrap_err(),
            ForgePlanError::UnsupportedField {
                field: "version_descriptor.arguments".to_owned()
            }
        );

        let unknown_library_key = br#"{"spec":1,"profile":"forge","version":"x","minecraft":"1.21.1","json":"/version.json","libraries":[{"name":"g:a:1","url":"https://maven.minecraftforge.net/g/a/1/a-1.jar","sha1":"1111111111111111111111111111111111111111","size":1,"serverreq":true}],"processors":[],"data":{}}"#;
        assert_eq!(
            ForgeInstallProfile::parse(
                LoaderFamily::Forge,
                unknown_library_key,
                &hosts(FORGE_HOSTS)
            )
            .unwrap_err(),
            ForgePlanError::UnsupportedField {
                field: "libraries[0].serverreq".to_owned()
            }
        );
    }

    #[test]
    fn processors_must_declare_outputs_and_resolve_their_data_tokens() {
        let no_outputs = br#"{"spec":1,"profile":"forge","version":"x","minecraft":"1.21.1","json":"/version.json","libraries":[],"processors":[{"jar":"g:tools:1","classpath":[],"args":[],"outputs":{}}],"data":{}}"#;
        assert_eq!(
            ForgeInstallProfile::parse(LoaderFamily::Forge, no_outputs, &hosts(FORGE_HOSTS))
                .unwrap_err(),
            ForgePlanError::ProcessorWithoutOutputs {
                processor: "g:tools:1".to_owned()
            }
        );

        let unresolved = MINIMAL.replacen("\"MCP_DATA\",", "\"${NOPE}\",", 1);
        assert_eq!(
            ForgeInstallProfile::parse(
                LoaderFamily::Forge,
                unresolved.as_bytes(),
                &hosts(FORGE_HOSTS)
            )
            .unwrap_err(),
            ForgePlanError::UnresolvedDataToken {
                token: "NOPE".to_owned()
            }
        );

        let bad_side = br#"{"spec":1,"profile":"forge","version":"x","minecraft":"1.21.1","json":"/version.json","libraries":[],"processors":[{"jar":"g:tools:1","classpath":[],"args":[],"outputs":{"k":"out.jar"},"sides":["both"]}],"data":{}}"#;
        assert_eq!(
            ForgeInstallProfile::parse(LoaderFamily::Forge, bad_side, &hosts(FORGE_HOSTS))
                .unwrap_err(),
            ForgePlanError::UnsupportedSide {
                side: "both".to_owned()
            }
        );
    }

    #[test]
    fn json_reader_is_strict_about_keys_trailing_bytes_and_escapes() {
        let duplicate = br#"{"spec":1,"spec":1,"profile":"x"}"#;
        assert_eq!(
            json::parse(duplicate).unwrap_err(),
            ForgePlanError::DuplicateKey {
                key: "spec".to_owned()
            }
        );
        assert!(matches!(
            json::parse(br#"{"a":1} trailing"#).unwrap_err(),
            ForgePlanError::MalformedJson { .. }
        ));
        assert!(matches!(
            json::parse(br#"{"a":"\uD800"}"#).unwrap_err(),
            ForgePlanError::MalformedJson { .. }
        ));
        assert!(matches!(
            json::parse(b"{\"a\":\"\\q\"}").unwrap_err(),
            ForgePlanError::MalformedJson { .. }
        ));
        assert_eq!(
            json::parse(br#"{"a":"\u00e9\ud83d\ude00","b":[true,null,-1.5e3]}"#).unwrap(),
            json::Value::Object(vec![
                (
                    "a".to_owned(),
                    json::Value::String("\u{e9}\u{1f600}".to_owned())
                ),
                (
                    "b".to_owned(),
                    json::Value::Array(vec![
                        json::Value::Bool(true),
                        json::Value::Null,
                        json::Value::Number("-1.5e3".to_owned()),
                    ])
                ),
            ])
        );
    }

    #[test]
    fn neoforge_profile_plans_with_the_same_shape() {
        let profile = ForgeInstallProfile::parse(
            LoaderFamily::NeoForge,
            NEOFORGE.as_bytes(),
            &hosts(NEOFORGE_HOSTS),
        )
        .unwrap();
        assert_eq!(profile.family(), LoaderFamily::NeoForge);
        assert_eq!(profile.version(), "neoforge-21.1.1");

        let tmp = tempfile::tempdir().unwrap();
        let artifacts = vec![
            artifact(
                NEOFORGE_UNIVERSAL,
                NEOFORGE_UNIVERSAL_URL,
                &bytes_of(NEO_PHRASE, 4096),
            ),
            artifact(
                NEOFORGE_INSTALLERTOOLS,
                "https://maven.neoforged.net/releases/net/neoforged/installertools/1.4.2/installertools-1.4.2.jar",
                &bytes_of(NEO_TOOLS_PHRASE, 512),
            ),
        ];
        let plan = plan_install(&profile, &artifacts, tmp.path()).unwrap();
        assert_eq!(plan.family(), LoaderFamily::NeoForge);
        assert_eq!(plan.libraries().len(), 1);
        assert_eq!(plan.libraries()[0].sha1().as_str(), NEO_SHA1);
        assert_eq!(plan.processors().len(), 1);
        assert_eq!(plan.processors()[0].jar_sha1().as_str(), NEO_TOOLS_SHA1);
        assert_eq!(plan.data().len(), 1);

        // A Forge host list does not admit NeoForge artifacts and vice versa.
        assert_eq!(
            ForgeInstallProfile::parse(
                LoaderFamily::NeoForge,
                NEOFORGE.as_bytes(),
                &hosts(FORGE_HOSTS)
            )
            .unwrap_err(),
            ForgePlanError::HostNotAllowed {
                host: "maven.neoforged.net".to_owned()
            }
        );

        // The parsed plan is metadata only: the family check still refuses
        // anything outside Forge/NeoForge.
        assert_eq!(
            ForgeInstallProfile::parse(
                LoaderFamily::Fabric,
                MINIMAL.as_bytes(),
                &hosts(FORGE_HOSTS)
            )
            .unwrap_err(),
            ForgePlanError::UnsupportedFamily(LoaderFamily::Fabric)
        );
    }

    #[test]
    fn version_descriptor_parses_its_schema_and_pinned_libraries() {
        let descriptor = ForgeVersionDescriptor::parse(
            LoaderFamily::Forge,
            DESCRIPTOR.as_bytes(),
            &hosts(FORGE_HOSTS),
        )
        .unwrap();
        assert_eq!(descriptor.id(), "1.21.1-forge-47.2.0");
        assert_eq!(descriptor.inherits_from(), "1.21.1");
        assert_eq!(
            descriptor.main_class(),
            "cpw.mods.bootstraplauncher.BootstrapLauncher"
        );
        assert_eq!(descriptor.libraries().len(), 1);
        assert_eq!(
            descriptor.libraries()[0].coordinate().canonical(),
            "net.minecraftforge:fmlloader:1.21.1-47.2.0"
        );
    }

    #[test]
    fn jar_extension_is_normalized_to_the_implicit_default() {
        let implicit = MavenCoordinate::parse("g:a:1").unwrap();
        let explicit = MavenCoordinate::parse("g:a:1@jar").unwrap();
        assert_eq!(implicit, explicit);
        assert_eq!(explicit.canonical(), "g:a:1");
        assert_eq!(explicit.path(), "g/a/1/a-1.jar");

        let pom = MavenCoordinate::parse("g:a:1@pom").unwrap();
        assert_eq!(pom.canonical(), "g:a:1@pom");
        assert_eq!(pom.path(), "g/a/1/a-1.pom");
        assert_ne!(pom, implicit);
    }

    #[test]
    fn coordinate_parse_refuses_paths_that_fail_the_relative_path_rules() {
        // A coordinate names one repository file, so its derived path must
        // satisfy the same rules `checked_relative_path` enforces. `?` used to
        // slip through into `g/a?/1/a?-1.jar`, a path this module refuses.
        for coordinate in [
            "g:a?:1",
            "g|a:1:1",
            "a.con:x:1",
            "g:a:1@ja?r",
            "g:a:1:cla?s",
        ] {
            assert_eq!(
                MavenCoordinate::parse(coordinate).unwrap_err(),
                ForgePlanError::InvalidCoordinate {
                    coordinate: coordinate.to_owned()
                },
                "{coordinate}"
            );
        }

        let accepted = MavenCoordinate::parse("g:a:1").unwrap();
        assert_eq!(accepted.path(), "g/a/1/a-1.jar");
    }

    #[test]
    fn processor_coordinates_must_also_derive_safe_paths() {
        // The library path check never runs for processor jars or classpath
        // entries, so a forbidden character has to be refused where every
        // coordinate is born: at parse time.
        let bad_jar = br#"{"spec":1,"profile":"forge","version":"x","minecraft":"1.21.1","json":"/version.json","libraries":[],"processors":[{"jar":"g:a?:1","classpath":[],"args":[],"outputs":{"k":"out.jar"}}],"data":{}}"#;
        assert_eq!(
            ForgeInstallProfile::parse(LoaderFamily::Forge, bad_jar, &hosts(FORGE_HOSTS))
                .unwrap_err(),
            ForgePlanError::InvalidCoordinate {
                coordinate: "g:a?:1".to_owned()
            }
        );

        let bad_classpath = br#"{"spec":1,"profile":"forge","version":"x","minecraft":"1.21.1","json":"/version.json","libraries":[],"processors":[{"jar":"g:tools:1","classpath":["g|b:1"],"args":[],"outputs":{"k":"out.jar"}}],"data":{}}"#;
        assert_eq!(
            ForgeInstallProfile::parse(LoaderFamily::Forge, bad_classpath, &hosts(FORGE_HOSTS))
                .unwrap_err(),
            ForgePlanError::InvalidCoordinate {
                coordinate: "processors[0].classpath[0] g|b:1".to_owned()
            }
        );
    }

    #[test]
    fn explicit_jar_extension_matches_the_implicit_library_key() {
        let profile = minimal_profile();
        let mut artifacts = forge_artifacts();
        artifacts[1] = artifact(
            &format!("{COREMODS}@jar"),
            COREMODS_URL,
            &bytes_of(COREMODS_PHRASE, 2048),
        );
        let tmp = tempfile::tempdir().unwrap();
        let plan = plan_install(&profile, &artifacts, tmp.path()).unwrap();
        assert_eq!(plan.libraries().len(), 2);
    }

    #[test]
    fn version_descriptor_refuses_a_duplicate_coordinate() {
        // Two entries for one canonical coordinate with incompatible pins: the
        // descriptor parser refuses it, exactly like the install profile parser.
        let document = r#"{
  "id": "1.21.1-forge-47.2.0",
  "inheritsFrom": "1.21.1",
  "mainClass": "cpw.mods.bootstraplauncher.BootstrapLauncher",
  "libraries": [
    {"name": "net.minecraftforge:fmlloader:1.21.1-47.2.0", "url": "https://maven.minecraftforge.net/net/minecraftforge/fmlloader/1.21.1-47.2.0/fmlloader-1.21.1-47.2.0.jar", "sha1": "4444444444444444444444444444444444444444", "size": 8192},
    {"name": "net.minecraftforge:fmlloader:1.21.1-47.2.0@jar", "url": "https://maven.minecraftforge.net/net/minecraftforge/fmlloader/1.21.1-47.2.0/fmlloader-1.21.1-47.2.0.jar", "sha1": "5555555555555555555555555555555555555555", "size": 8192}
  ]
}"#;
        assert_eq!(
            ForgeVersionDescriptor::parse(
                LoaderFamily::Forge,
                document.as_bytes(),
                &hosts(FORGE_HOSTS)
            )
            .unwrap_err(),
            ForgePlanError::DuplicateCoordinate {
                coordinate: "net.minecraftforge:fmlloader:1.21.1-47.2.0".to_owned()
            }
        );
    }

    #[test]
    fn a_verified_artifact_requires_pin_matching_bytes() {
        // The only way to obtain a proof token is verifying bytes that match the
        // pin, so a fixture artifact cannot be manufactured from a pin alone.
        let pin = ForgeFileIdentity::pinned(
            FileOrigin::https("https://maven.minecraftforge.net/g/a/1/a-1.jar").unwrap(),
            16,
            Sha1Digest::parse(SHA1_A).unwrap(),
            Sha512Digest::parse(SHA512_STUB).unwrap(),
        )
        .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("a-1.jar");
        std::fs::write(&path, bytes_of(COREMODS_PHRASE, 16)).unwrap();
        assert_eq!(
            pin.verify(std::fs::File::open(&path).unwrap()).unwrap_err(),
            ForgePlanError::Sha1Mismatch
        );
    }

    #[test]
    fn processor_arguments_are_rendered_in_the_audit_lines() {
        fn processor_line(args: &str) -> String {
            let document = MINIMAL.replace(
                "\"--task\", \"MCP_DATA\", \"--input\", \"[jar]\", \"--output\", \"{output}\"",
                args,
            );
            assert_ne!(document, MINIMAL, "fixture argument list changed");
            let profile = ForgeInstallProfile::parse(
                LoaderFamily::Forge,
                document.as_bytes(),
                &hosts(FORGE_HOSTS),
            )
            .unwrap();
            let tmp = tempfile::tempdir().unwrap();
            plan_install(&profile, &forge_artifacts(), tmp.path())
                .unwrap()
                .audit_lines()
                .into_iter()
                .find(|line| line.starts_with("processor "))
                .unwrap()
        }

        // One argument containing a space and two arguments around it must not
        // render identically.
        let single = processor_line("\"a b\"");
        let split = processor_line("\"a\", \"b\"");
        assert_ne!(single, split);
        assert!(single.contains("args=\"a b\""), "{single}");
        assert!(split.contains("args=\"a\",\"b\""), "{split}");
    }

    #[test]
    fn identity_conflict_compares_the_full_pin() {
        let base = identity("https://example.invalid/a.jar", SHA1_A, 8);
        assert!(!identities_conflict(&base, &base.clone()));
        assert!(identities_conflict(
            &base,
            &identity("https://example.invalid/b.jar", SHA1_A, 8)
        ));
        assert!(identities_conflict(
            &base,
            &identity("https://example.invalid/a.jar", SHA1_B, 8)
        ));
        assert!(identities_conflict(
            &base,
            &identity("https://example.invalid/a.jar", SHA1_A, 9)
        ));

        let other_sha512 = ForgeFileIdentity::pinned(
            FileOrigin::https("https://example.invalid/a.jar").unwrap(),
            8,
            Sha1Digest::parse(SHA1_A).unwrap(),
            Sha512Digest::parse(&"b".repeat(128)).unwrap(),
        )
        .unwrap();
        assert!(identities_conflict(&base, &other_sha512));
    }

    #[test]
    fn duplicate_artifact_conflict_is_reported_in_either_input_order() {
        let profile = minimal_profile();
        let tmp = tempfile::tempdir().unwrap();
        let bytes = bytes_of(COREMODS_PHRASE, 2048);
        let same = artifact(COREMODS, COREMODS_URL, &bytes);
        let moved = artifact(
            COREMODS,
            "https://maven.minecraftforge.net/other/coremods-5.2.3.jar",
            &bytes,
        );
        let expected = || ForgePlanError::ConflictingArtifact {
            coordinate: COREMODS.to_owned(),
        };

        let mut forward = forge_artifacts();
        forward.push(same.clone());
        forward.push(moved.clone());
        assert_eq!(
            plan_install(&profile, &forward, tmp.path()).unwrap_err(),
            expected()
        );

        let mut reverse = forge_artifacts();
        reverse.push(moved);
        reverse.push(same);
        assert_eq!(
            plan_install(&profile, &reverse, tmp.path()).unwrap_err(),
            expected()
        );
    }

    #[test]
    fn declared_pin_conflicts_report_the_lowest_coordinate() {
        let profile = minimal_profile();
        let tmp = tempfile::tempdir().unwrap();

        // The document lists forge:universal first, but coremods sorts lower, so
        // its conflict is the one reported in either artifact order.
        let mut artifacts = forge_artifacts();
        artifacts[0] = artifact(
            FORGE_UNIVERSAL,
            FORGE_UNIVERSAL_URL,
            &bytes_of(FORGE_PHRASE, 1025),
        );
        artifacts[1] = artifact(COREMODS, COREMODS_URL, &bytes_of(COREMODS_PHRASE, 2049));
        assert_eq!(
            plan_install(&profile, &artifacts, tmp.path()).unwrap_err(),
            ForgePlanError::SizeConflict {
                coordinate: COREMODS.to_owned(),
                declared: 2048,
                verified: 2049,
            }
        );

        artifacts.reverse();
        assert_eq!(
            plan_install(&profile, &artifacts, tmp.path()).unwrap_err(),
            ForgePlanError::SizeConflict {
                coordinate: COREMODS.to_owned(),
                declared: 2048,
                verified: 2049,
            }
        );

        // Within one coordinate the precedence is size, then digest, then origin.
        let mut digest_first = forge_artifacts();
        digest_first[1] = artifact(
            COREMODS,
            "https://maven.minecraftforge.net/other/coremods-5.2.3.jar",
            &bytes_of(COREMODS_OTHER_PHRASE, 2048),
        );
        assert_eq!(
            plan_install(&profile, &digest_first, tmp.path()).unwrap_err(),
            ForgePlanError::DigestConflict {
                coordinate: COREMODS.to_owned(),
                declared: SHA1_B.to_owned(),
                verified: SHA1_D.to_owned(),
            }
        );
    }

    #[test]
    fn conflicting_artifact_reports_the_lowest_coordinate_in_either_order() {
        let profile = minimal_profile();
        let tmp = tempfile::tempdir().unwrap();
        let forge_bytes = bytes_of(FORGE_PHRASE, 1024);
        let coremods_bytes = bytes_of(COREMODS_PHRASE, 2048);
        let forge_a = artifact(FORGE_UNIVERSAL, FORGE_UNIVERSAL_URL, &forge_bytes);
        let forge_b = artifact(
            FORGE_UNIVERSAL,
            "https://maven.minecraftforge.net/other/forge-universal.jar",
            &forge_bytes,
        );
        let core_a = artifact(COREMODS, COREMODS_URL, &coremods_bytes);
        let core_b = artifact(
            COREMODS,
            "https://maven.minecraftforge.net/other/coremods.jar",
            &coremods_bytes,
        );
        let expected = || ForgePlanError::ConflictingArtifact {
            coordinate: COREMODS.to_owned(),
        };

        let forward = forge_artifacts()
            .into_iter()
            .chain([
                forge_a.clone(),
                forge_b.clone(),
                core_a.clone(),
                core_b.clone(),
            ])
            .collect::<Vec<_>>();
        assert_eq!(
            plan_install(&profile, &forward, tmp.path()).unwrap_err(),
            expected()
        );

        let reverse = forge_artifacts()
            .into_iter()
            .chain([core_b, core_a, forge_b, forge_a])
            .collect::<Vec<_>>();
        assert_eq!(
            plan_install(&profile, &reverse, tmp.path()).unwrap_err(),
            expected()
        );
    }

    #[test]
    fn distinct_keys_with_one_destination_are_refused_unless_pins_agree() {
        fn collision_document(first_sha1: &str, second_sha1: &str) -> String {
            format!(
                r#"{{
  "spec": 1,
  "profile": "forge",
  "version": "1-forge",
  "minecraft": "1.0",
  "json": "/version.json",
  "path": "/installer.jar",
  "libraries": [
    {{"name": "com.example:mods:1.0:x.y", "url": "https://maven.example.invalid/com/example/mods/1.0/mods-1.0-x.y.jar", "sha1": "{first_sha1}", "size": 64}},
    {{"name": "com.example:mods:1.0:x@y.jar", "url": "https://maven.example.invalid/com/example/mods/1.0/mods-1.0-x.y.jar", "sha1": "{second_sha1}", "size": 64}}
  ],
  "processors": [],
  "data": {{}}
}}"#
            )
        }

        let bytes_a = bytes_of("collision-a\n", 64);
        let bytes_b = bytes_of("collision-b\n", 64);
        let sha1 = |bytes: &[u8]| hex::encode(Sha1::digest(bytes));
        let origin = "https://maven.example.invalid/com/example/mods/1.0/mods-1.0-x.y.jar";
        let hosts = hosts(&["maven.example.invalid"]);
        let staging = tempfile::tempdir().unwrap();

        let conflicting = ForgeInstallProfile::parse(
            LoaderFamily::Forge,
            collision_document(&sha1(&bytes_a), &sha1(&bytes_b)).as_bytes(),
            &hosts,
        )
        .unwrap();
        let artifacts = vec![
            artifact("com.example:mods:1.0:x.y", origin, &bytes_a),
            artifact("com.example:mods:1.0:x@y.jar", origin, &bytes_b),
        ];
        assert_eq!(
            plan_install(&conflicting, &artifacts, staging.path()).unwrap_err(),
            ForgePlanError::DestinationCollision {
                path: "com/example/mods/1.0/mods-1.0-x.y.jar".to_owned(),
                coordinate: "com.example:mods:1.0:x.y".to_owned(),
                other: "com.example:mods:1.0:x@y.jar".to_owned(),
            }
        );

        // Agreeing pins are one artifact under two keys, so both steps stay.
        let agreeing = ForgeInstallProfile::parse(
            LoaderFamily::Forge,
            collision_document(&sha1(&bytes_a), &sha1(&bytes_a)).as_bytes(),
            &hosts,
        )
        .unwrap();
        let artifacts = vec![
            artifact("com.example:mods:1.0:x.y", origin, &bytes_a),
            artifact("com.example:mods:1.0:x@y.jar", origin, &bytes_a),
        ];
        let plan = plan_install(&agreeing, &artifacts, staging.path()).unwrap();
        assert_eq!(plan.libraries().len(), 2);
        assert_eq!(plan.libraries()[0].path(), plan.libraries()[1].path());
    }

    #[test]
    fn case_alias_destinations_are_refused_in_either_declaration_order() {
        fn alias_document(uppercase_first: bool, upper_sha1: &str, lower_sha1: &str) -> String {
            let upper = format!(
                r#"{{"name": "LiB:mod:1.0", "url": "https://maven.example.invalid/LiB/mod/1.0/mod-1.0.jar", "sha1": "{upper_sha1}", "size": 64}}"#
            );
            let lower = format!(
                r#"{{"name": "lib:mod:1.0", "url": "https://maven.example.invalid/lib/mod/1.0/mod-1.0.jar", "sha1": "{lower_sha1}", "size": 64}}"#
            );
            let libraries = if uppercase_first {
                format!("{upper},{lower}")
            } else {
                format!("{lower},{upper}")
            };
            format!(
                r#"{{"spec":1,"profile":"forge","version":"1-forge","minecraft":"1.0","json":"/version.json","libraries":[{libraries}],"processors":[],"data":{{}}}}"#
            )
        }

        let upper_bytes = bytes_of("upper\n", 64);
        let lower_bytes = bytes_of("lower\n", 64);
        let sha1 = |bytes: &[u8]| hex::encode(Sha1::digest(bytes));
        let hosts = hosts(&["maven.example.invalid"]);
        let staging = tempfile::tempdir().unwrap();
        let expected = || ForgePlanError::DestinationCollision {
            path: "LiB/mod/1.0/mod-1.0.jar".to_owned(),
            coordinate: "LiB:mod:1.0".to_owned(),
            other: "lib:mod:1.0".to_owned(),
        };

        for uppercase_first in [true, false] {
            let profile = ForgeInstallProfile::parse(
                LoaderFamily::Forge,
                alias_document(uppercase_first, &sha1(&upper_bytes), &sha1(&lower_bytes))
                    .as_bytes(),
                &hosts,
            )
            .unwrap();
            let artifacts = vec![
                artifact(
                    "LiB:mod:1.0",
                    "https://maven.example.invalid/LiB/mod/1.0/mod-1.0.jar",
                    &upper_bytes,
                ),
                artifact(
                    "lib:mod:1.0",
                    "https://maven.example.invalid/lib/mod/1.0/mod-1.0.jar",
                    &lower_bytes,
                ),
            ];
            assert_eq!(
                plan_install(&profile, &artifacts, staging.path()).unwrap_err(),
                expected(),
                "uppercase first = {uppercase_first}"
            );
        }
    }

    #[test]
    fn component_prefixes_are_refused_in_either_order_and_siblings_are_allowed() {
        fn prefix_document(first_output: &str, second_output: &str) -> String {
            format!(
                r#"{{"spec":1,"profile":"forge","version":"1-forge","minecraft":"1.0","json":"/version.json","libraries":[],"processors":[{{"jar":"com.example:alpha:1.0","classpath":[],"args":[],"outputs":{{"k":"{first_output}"}}}},{{"jar":"com.example:beta:1.0","classpath":[],"args":[],"outputs":{{"k":"{second_output}"}}}}],"data":{{}}}}"#
            )
        }

        let artifacts = vec![
            artifact(
                "com.example:alpha:1.0",
                "https://maven.example.invalid/alpha-1.0.jar",
                &bytes_of("alpha\n", 48),
            ),
            artifact(
                "com.example:beta:1.0",
                "https://maven.example.invalid/beta-1.0.jar",
                &bytes_of("beta\n", 48),
            ),
        ];
        let staging = tempfile::tempdir().unwrap();
        let expected = || ForgePlanError::DestinationCollision {
            path: "lib/x".to_owned(),
            coordinate: "processor com.example:alpha:1.0 output k".to_owned(),
            other: "processor com.example:beta:1.0 output k".to_owned(),
        };

        for (first, second) in [("lib/x", "lib/x/y.jar"), ("lib/x/y.jar", "lib/x")] {
            let profile = ForgeInstallProfile::parse(
                LoaderFamily::Forge,
                prefix_document(first, second).as_bytes(),
                &hosts(&[]),
            )
            .unwrap();
            assert_eq!(
                plan_install(&profile, &artifacts, staging.path()).unwrap_err(),
                expected(),
                "{first} declared before {second}"
            );
        }

        // Components, not raw strings: `ab` is not a prefix of `abc`.
        let profile = ForgeInstallProfile::parse(
            LoaderFamily::Forge,
            prefix_document("ab", "abc").as_bytes(),
            &hosts(&[]),
        )
        .unwrap();
        let plan = plan_install(&profile, &artifacts, staging.path()).unwrap();
        assert_eq!(plan.processors().len(), 2);
    }

    #[test]
    fn a_processor_output_above_a_library_destination_is_refused() {
        let library_bytes = bytes_of("library\n", 64);
        let library_sha1 = hex::encode(Sha1::digest(&library_bytes));
        let document = format!(
            r#"{{"spec":1,"profile":"forge","version":"1-forge","minecraft":"1.0","json":"/version.json","libraries":[{{"name":"com.example:mods:1.0","url":"https://maven.example.invalid/com/example/mods/1.0/mods-1.0.jar","sha1":"{library_sha1}","size":64}}],"processors":[{{"jar":"com.example:tools:1.0","classpath":[],"args":[],"outputs":{{"k":"com/example/mods/1.0"}}}}],"data":{{}}}}"#
        );
        let profile = ForgeInstallProfile::parse(
            LoaderFamily::Forge,
            document.as_bytes(),
            &hosts(&["maven.example.invalid"]),
        )
        .unwrap();
        let artifacts = vec![
            artifact(
                "com.example:mods:1.0",
                "https://maven.example.invalid/com/example/mods/1.0/mods-1.0.jar",
                &library_bytes,
            ),
            artifact(
                "com.example:tools:1.0",
                "https://maven.example.invalid/tools-1.0.jar",
                &bytes_of("tools\n", 32),
            ),
        ];
        let staging = tempfile::tempdir().unwrap();

        assert_eq!(
            plan_install(&profile, &artifacts, staging.path()).unwrap_err(),
            ForgePlanError::DestinationCollision {
                path: "com/example/mods/1.0".to_owned(),
                coordinate: "com.example:mods:1.0".to_owned(),
                other: "processor com.example:tools:1.0 output k".to_owned(),
            }
        );
    }

    #[test]
    fn agreeing_library_aliases_at_one_destination_stay_allowed() {
        // The parser cannot build this shape today: a declared origin must end
        // with its own spelling. The checker's contract is still pin equality,
        // so a later verified writer that yields one identity for two
        // alias-spelled paths must keep both steps.
        let bytes = bytes_of("alias\n", 64);
        let origin = "https://maven.example.invalid/repo/mod-1.0.jar";
        let upper = planned_library("LiB:mod:1.0", "LiB/mod/1.0/mod-1.0.jar", origin, &bytes);
        let lower = planned_library("lib:mod:1.0", "lib/mod/1.0/mod-1.0.jar", origin, &bytes);
        assert_eq!(
            check_destinations(&[upper.clone(), lower.clone()], &[]),
            Ok(())
        );
        assert_eq!(check_destinations(&[lower, upper], &[]), Ok(()));
    }

    #[test]
    fn a_processor_output_at_a_library_destination_is_refused() {
        // A processor output carries no digest of its own, so no pin can ever
        // agree with a library's pin: both entries would write one path with
        // bytes the plan cannot show to be equal.
        let library_bytes = bytes_of("shared-library\n", 64);
        let tools_bytes = bytes_of("tools\n", 32);
        let library_sha1 = hex::encode(Sha1::digest(&library_bytes));
        let document = format!(
            r#"{{
  "spec": 1,
  "profile": "forge",
  "version": "1-forge",
  "minecraft": "1.0",
  "json": "/version.json",
  "libraries": [
    {{"name": "com.example:mods:1.0", "url": "https://maven.example.invalid/com/example/mods/1.0/mods-1.0.jar", "sha1": "{library_sha1}", "size": 64}}
  ],
  "processors": [
    {{"jar": "com.example:tools:1.0", "classpath": [], "args": ["--task", "pack"], "outputs": {{"packed": "com/example/mods/1.0/mods-1.0.jar"}}}}
  ],
  "data": {{}}
}}"#
        );
        let profile = ForgeInstallProfile::parse(
            LoaderFamily::Forge,
            document.as_bytes(),
            &hosts(&["maven.example.invalid"]),
        )
        .unwrap();
        let artifacts = vec![
            artifact(
                "com.example:mods:1.0",
                "https://maven.example.invalid/com/example/mods/1.0/mods-1.0.jar",
                &library_bytes,
            ),
            artifact(
                "com.example:tools:1.0",
                "https://maven.example.invalid/tools-1.0.jar",
                &tools_bytes,
            ),
        ];
        let staging = tempfile::tempdir().unwrap();

        let error = plan_install(&profile, &artifacts, staging.path()).unwrap_err();
        let text = error.to_string();
        assert!(
            text.contains("com/example/mods/1.0/mods-1.0.jar")
                && text.contains("com.example:mods:1.0")
                && text.contains(
                    "processor com.example:tools:1.0 output packed args [\"--task\", \"pack\"]"
                ),
            "{text}"
        );
        assert_eq!(
            error,
            ForgePlanError::DestinationCollision {
                path: "com/example/mods/1.0/mods-1.0.jar".to_owned(),
                coordinate: "com.example:mods:1.0".to_owned(),
                other: "processor com.example:tools:1.0 output packed args [\"--task\", \"pack\"]"
                    .to_owned(),
            }
        );
    }

    #[test]
    fn two_processor_outputs_at_one_destination_are_refused() {
        let document = br#"{"spec":1,"profile":"forge","version":"1-forge","minecraft":"1.0","json":"/version.json","libraries":[],"processors":[{"jar":"com.example:alpha:1.0","classpath":[],"args":["--task","a"],"outputs":{"k":"data/shared.bin"}},{"jar":"com.example:beta:1.0","classpath":[],"args":["--task","b"],"outputs":{"k":"data/shared.bin"}}],"data":{}}"#;
        let profile =
            ForgeInstallProfile::parse(LoaderFamily::Forge, document, &hosts(&[])).unwrap();
        let artifacts = vec![
            artifact(
                "com.example:alpha:1.0",
                "https://maven.example.invalid/alpha-1.0.jar",
                &bytes_of("alpha\n", 48),
            ),
            artifact(
                "com.example:beta:1.0",
                "https://maven.example.invalid/beta-1.0.jar",
                &bytes_of("beta\n", 48),
            ),
        ];
        let staging = tempfile::tempdir().unwrap();

        assert_eq!(
            plan_install(&profile, &artifacts, staging.path()).unwrap_err(),
            ForgePlanError::DestinationCollision {
                path: "data/shared.bin".to_owned(),
                coordinate: "processor com.example:alpha:1.0 output k args [\"--task\", \"a\"]"
                    .to_owned(),
                other: "processor com.example:beta:1.0 output k args [\"--task\", \"b\"]"
                    .to_owned(),
            }
        );
    }

    #[test]
    fn two_output_keys_of_one_processor_at_one_destination_are_refused() {
        // Two keys are two derivations: the arguments that produce one need not
        // produce the other, so sharing a path is refused even within one step.
        let document = br#"{"spec":1,"profile":"forge","version":"1-forge","minecraft":"1.0","json":"/version.json","libraries":[],"processors":[{"jar":"com.example:tools:1.0","classpath":[],"args":["--task","a"],"outputs":{"first":"data/shared.bin","second":"data/shared.bin"}}],"data":{}}"#;
        let profile =
            ForgeInstallProfile::parse(LoaderFamily::Forge, document, &hosts(&[])).unwrap();
        let artifacts = vec![artifact(
            "com.example:tools:1.0",
            "https://maven.example.invalid/tools-1.0.jar",
            &bytes_of("tools\n", 32),
        )];
        let staging = tempfile::tempdir().unwrap();

        assert_eq!(
            plan_install(&profile, &artifacts, staging.path()).unwrap_err(),
            ForgePlanError::DestinationCollision {
                path: "data/shared.bin".to_owned(),
                coordinate: "processor com.example:tools:1.0 output first args [\"--task\", \"a\"]"
                    .to_owned(),
                other: "processor com.example:tools:1.0 output second args [\"--task\", \"a\"]"
                    .to_owned(),
            }
        );
    }

    #[test]
    fn one_jar_and_key_with_different_args_are_refused_and_named_apart() {
        // Sharing the jar and the output key is not enough: the arguments decide
        // what the step writes, so the pair is refused and both entries are
        // named distinctly enough to be found.
        let document = br#"{"spec":1,"profile":"forge","version":"1-forge","minecraft":"1.0","json":"/version.json","libraries":[],"processors":[{"jar":"com.example:tools:1.0","classpath":[],"args":["--task","a"],"outputs":{"k":"data/shared.bin"}},{"jar":"com.example:tools:1.0","classpath":[],"args":["--task","b"],"outputs":{"k":"data/shared.bin"}}],"data":{}}"#;
        let mut profile =
            ForgeInstallProfile::parse(LoaderFamily::Forge, document, &hosts(&[])).unwrap();
        let artifacts = vec![artifact(
            "com.example:tools:1.0",
            "https://maven.example.invalid/tools-1.0.jar",
            &bytes_of("tools\n", 32),
        )];
        let staging = tempfile::tempdir().unwrap();

        let err = plan_install(&profile, &artifacts, staging.path()).unwrap_err();
        profile.processors.reverse();
        assert_eq!(
            plan_install(&profile, &artifacts, staging.path()).unwrap_err(),
            err
        );
        let ForgePlanError::DestinationCollision {
            path,
            coordinate,
            other,
        } = &err
        else {
            panic!("expected a collision, got {err:?}");
        };
        assert_eq!(path, "data/shared.bin");
        assert!(
            coordinate.contains("args [\"--task\", \"a\"]"),
            "first entry = {coordinate}"
        );
        assert!(
            other.contains("args [\"--task\", \"b\"]"),
            "second entry = {other}"
        );
        assert_ne!(coordinate, other);
    }

    #[test]
    fn identical_processor_writers_at_one_destination_are_refused() {
        // Equal jars, classpaths and arguments are not proof of equal bytes: a
        // processor output is not independently verified, so two writers are
        // refused even when every declared input agrees.
        let document = br#"{"spec":1,"profile":"forge","version":"1-forge","minecraft":"1.0","json":"/version.json","libraries":[],"processors":[{"jar":"com.example:tools:1.0","classpath":[],"args":["--task","a"],"outputs":{"k":"data/shared.bin"}},{"jar":"com.example:tools:1.0","classpath":[],"args":["--task","a"],"outputs":{"k":"data/shared.bin"}}],"data":{}}"#;
        let profile =
            ForgeInstallProfile::parse(LoaderFamily::Forge, document, &hosts(&[])).unwrap();
        let artifacts = vec![artifact(
            "com.example:tools:1.0",
            "https://maven.example.invalid/tools-1.0.jar",
            &bytes_of("tools\n", 32),
        )];
        let staging = tempfile::tempdir().unwrap();

        assert_eq!(
            plan_install(&profile, &artifacts, staging.path()).unwrap_err(),
            ForgePlanError::DestinationCollision {
                path: "data/shared.bin".to_owned(),
                coordinate: "processor com.example:tools:1.0 output k args [\"--task\", \"a\"]"
                    .to_owned(),
                other: "processor com.example:tools:1.0 output k args [\"--task\", \"a\"]"
                    .to_owned(),
            }
        );
    }

    #[test]
    fn non_ascii_destination_components_are_refused() {
        // Keying by lowercased components cannot prove that canonically
        // equivalent Unicode spellings are one file on every filesystem, so a
        // non-ASCII destination is refused before anything else can alias it.
        let staging = tempfile::tempdir().unwrap();

        let processor_document = r#"{"spec":1,"profile":"forge","version":"1-forge","minecraft":"1.0","json":"/version.json","libraries":[],"processors":[{"jar":"com.example:tools:1.0","classpath":[],"args":[],"outputs":{"k":"data/café.bin"}}],"data":{}}"#;
        let processor_profile = ForgeInstallProfile::parse(
            LoaderFamily::Forge,
            processor_document.as_bytes(),
            &hosts(&[]),
        )
        .unwrap();
        let processor_artifacts = vec![artifact(
            "com.example:tools:1.0",
            "https://maven.example.invalid/tools-1.0.jar",
            &bytes_of("tools\n", 32),
        )];
        assert_eq!(
            plan_install(&processor_profile, &processor_artifacts, staging.path()).unwrap_err(),
            ForgePlanError::NonPortableDestination {
                path: "data/café.bin".to_owned(),
            }
        );

        // A library's derived repository path is keyed the same way.
        let library_bytes = bytes_of("cafe\n", 64);
        let library_document = format!(
            r#"{{"spec":1,"profile":"forge","version":"1-forge","minecraft":"1.0","json":"/version.json","libraries":[{{"name":"com.example:café:1.0","url":"https://maven.example.invalid/com/example/café/1.0/café-1.0.jar","sha1":"{}","size":64}}],"processors":[],"data":{{}}}}"#,
            hex::encode(Sha1::digest(&library_bytes))
        );
        let library_profile = ForgeInstallProfile::parse(
            LoaderFamily::Forge,
            library_document.as_bytes(),
            &hosts(&["maven.example.invalid"]),
        )
        .unwrap();
        let library_artifacts = vec![artifact(
            "com.example:café:1.0",
            "https://maven.example.invalid/com/example/café/1.0/café-1.0.jar",
            &library_bytes,
        )];
        assert_eq!(
            plan_install(&library_profile, &library_artifacts, staging.path()).unwrap_err(),
            ForgePlanError::NonPortableDestination {
                path: "com/example/café/1.0/café-1.0.jar".to_owned(),
            }
        );
    }

    #[test]
    fn a_present_but_non_string_path_is_a_field_error() {
        let document = MINIMAL.replace("\"size\": 1024", "\"size\": 1024,\n      \"path\": false");
        assert_ne!(document, MINIMAL, "fixture library shape changed");
        assert_eq!(
            ForgeInstallProfile::parse(
                LoaderFamily::Forge,
                document.as_bytes(),
                &hosts(FORGE_HOSTS)
            )
            .unwrap_err(),
            ForgePlanError::FieldType {
                field: "path".to_owned(),
                expected: "string",
            }
        );
    }

    #[test]
    fn repeated_parses_produce_byte_identical_plan_ordering() {
        let tmp = tempfile::tempdir().unwrap();
        let artifacts = forge_artifacts();
        let forge_sha512 = artifacts[0].identity().sha512().as_str().to_owned();
        let coremods_sha512 = artifacts[1].identity().sha512().as_str().to_owned();
        let tools_sha512 = artifacts[2].identity().sha512().as_str().to_owned();
        let first = plan_install(&minimal_profile(), &artifacts, tmp.path()).unwrap();

        let mut reordered = forge_artifacts();
        reordered.reverse();
        let second = plan_install(&minimal_profile(), &reordered, tmp.path()).unwrap();

        assert_eq!(
            first.audit_lines().join("\n"),
            second.audit_lines().join("\n")
        );
        assert_eq!(
            first.audit_lines(),
            vec![
                format!("plan forge staging={}", tmp.path().display()),
                format!(
                    "library {COREMODS} sha1={SHA1_B} sha512={coremods_sha512} size=2048 path=net/minecraftforge/coremods/5.2.3/coremods-5.2.3.jar"
                ),
                format!(
                    "library {FORGE_UNIVERSAL} sha1={SHA1_A} sha512={forge_sha512} size=1024 path=net/minecraftforge/forge/1.21.1-47.2.0/forge-1.21.1-47.2.0-universal.jar"
                ),
                format!(
                    "processor {INSTALLERTOOLS} sha1={SHA1_C} sha512={tools_sha512} classpath=net.minecraftforge:installertools:1.4.2@{SHA1_C} args=\"--task\",\"MCP_DATA\",\"--input\",\"[jar]\",\"--output\",\"{{output}}\" outputs={{output}}=data/mappings.tsrg"
                ),
                "data MCP_DATA client=data/client.lzma".to_owned(),
                "data MC_JAR client=[net.minecraft:client:1.21.1]".to_owned(),
            ]
        );
    }

    #[test]
    fn staging_root_must_be_an_existing_absolute_directory() {
        let profile = minimal_profile();
        assert_eq!(
            plan_install(&profile, &forge_artifacts(), Path::new("relative/staging")).unwrap_err(),
            ForgePlanError::InvalidStagingRoot
        );
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("uncreated-staging-root");
        assert_eq!(
            plan_install(&profile, &forge_artifacts(), &missing).unwrap_err(),
            ForgePlanError::InvalidStagingRoot
        );
        assert!(
            !missing.exists(),
            "planning must not create the staging root"
        );
    }

    /// A reader that serves `limit` bytes and then fails loudly, so any read
    /// past the bound fails the test instead of hanging.
    struct BoundedReader {
        served: usize,
        limit: usize,
    }

    impl std::io::Read for BoundedReader {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            let remaining = self.limit - self.served;
            assert!(
                remaining > 0,
                "verification read past the pinned length + 1 byte"
            );
            let count = remaining.min(buffer.len()).min(16);
            buffer[..count].fill(0x5a);
            self.served += count;
            Ok(count)
        }
    }

    #[test]
    fn verification_never_reads_past_one_byte_over_the_pin() {
        let pin = identity("https://maven.minecraftforge.net/g/a/1/a-1.jar", SHA1_A, 64);
        let mut reader = BoundedReader {
            served: 0,
            limit: 65,
        };
        assert_eq!(
            pin.verify(&mut reader).unwrap_err(),
            ForgePlanError::LengthMismatch {
                expected: 64,
                actual: 65
            }
        );
        assert_eq!(reader.served, 65, "the extra byte is consumed exactly once");
    }

    #[test]
    fn staging_root_that_is_a_regular_file_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("staging");
        std::fs::write(&file, b"not a directory").unwrap();
        assert_eq!(
            plan_install(&minimal_profile(), &forge_artifacts(), &file).unwrap_err(),
            ForgePlanError::InvalidStagingRoot
        );
    }

    #[test]
    fn planning_leaves_the_staging_root_untouched() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("keep.txt"), b"keep").unwrap();
        std::fs::create_dir(tmp.path().join("keep-dir")).unwrap();
        let before = staging_names(tmp.path());
        plan_install(&minimal_profile(), &forge_artifacts(), tmp.path()).unwrap();
        assert_eq!(
            before,
            staging_names(tmp.path()),
            "planning must not write into staging"
        );
    }

    #[test]
    fn a_refused_plan_leaves_the_staging_root_untouched() {
        // The canary must survive a document rejected *after* the staging root
        // check: refusing must neither clean nor populate staging.
        let document = br#"{"spec":1,"profile":"forge","version":"1-forge","minecraft":"1.0","json":"/version.json","libraries":[],"processors":[{"jar":"com.example:tools:1.0","classpath":[],"args":[],"outputs":{"k":"data/shared.bin"}},{"jar":"com.example:tools:1.0","classpath":[],"args":[],"outputs":{"k":"data/shared.bin"}}],"data":{}}"#;
        let profile =
            ForgeInstallProfile::parse(LoaderFamily::Forge, document, &hosts(&[])).unwrap();
        let artifacts = vec![artifact(
            "com.example:tools:1.0",
            "https://maven.example.invalid/tools-1.0.jar",
            &bytes_of("tools\n", 32),
        )];
        let staging = tempfile::tempdir().unwrap();
        std::fs::write(staging.path().join("keep.txt"), b"keep").unwrap();
        std::fs::create_dir(staging.path().join("keep-dir")).unwrap();
        let before = staging_names(staging.path());
        assert!(plan_install(&profile, &artifacts, staging.path()).is_err());
        assert_eq!(
            before,
            staging_names(staging.path()),
            "a refused plan must not write into staging"
        );
    }

    #[test]
    fn duplicate_identical_library_declarations_are_refused() {
        let duplicated = MINIMAL.replace(
            "\"libraries\": [",
            &format!(
                "\"libraries\": [\n    {{\n      \"name\": \"{COREMODS}\",\n      \"url\": \"{COREMODS_URL}\",\n      \"sha1\": \"{SHA1_B}\",\n      \"size\": 2048\n    }},"
            ),
        );
        assert_eq!(
            ForgeInstallProfile::parse(
                LoaderFamily::Forge,
                duplicated.as_bytes(),
                &hosts(FORGE_HOSTS)
            )
            .unwrap_err(),
            ForgePlanError::DuplicateCoordinate {
                coordinate: COREMODS.to_owned()
            }
        );
    }

    #[test]
    fn deeply_nested_unknown_json_is_refused_at_the_depth_limit() {
        let deep = format!(
            r#"{{"spec":1,"extra":{}{}}}"#,
            "[".repeat(64),
            "]".repeat(64)
        );
        assert!(matches!(
            ForgeInstallProfile::parse(LoaderFamily::Forge, deep.as_bytes(), &hosts(FORGE_HOSTS)),
            Err(ForgePlanError::MalformedJson { .. })
        ));
    }

    #[test]
    fn a_library_url_with_a_query_cannot_be_pinned() {
        let queried = MINIMAL.replace(COREMODS_URL, &format!("{COREMODS_URL}?download=1"));
        assert!(matches!(
            ForgeInstallProfile::parse(
                LoaderFamily::Forge,
                queried.as_bytes(),
                &hosts(FORGE_HOSTS)
            ),
            Err(ForgePlanError::LibraryInsecureOrigin { .. })
        ));
    }
}
