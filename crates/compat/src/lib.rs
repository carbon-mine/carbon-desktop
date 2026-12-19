//! Pure compatibility vocabulary shared by pack import, loader qualification,
//! catalog review and dependency resolution.
//!
//! This crate deliberately performs no I/O, network access, filesystem writes,
//! process execution or launch planning. It records exact identities so callers
//! cannot silently turn a provider's compatibility claim into a Carbon
//! qualification, or a range into an exact version.
//!
//! The central distinction is:
//!
//! * [`ProviderClaim`] is what an external provider declares.
//! * [`CarbonQualification`] is what Carbon has actually qualified.
//!
//! [`assess_compatibility`] keeps those states separate. A provider claim alone
//! never produces [`CompatibilityAssessment::Qualified`].

pub mod content_target;
pub mod fabric_predicate;
pub mod failure;
pub mod host;
pub mod paths;

use std::{collections::BTreeSet, error::Error, fmt};

pub use host::{
    assess_host_standing, HostClaim, HostError, HostFamily, HostQualification, HostSpec,
    HostStanding, HostVersion, PluginId, PluginPlatform,
};

/// Maximum byte length of an exact game or loader version value.
const MAX_IDENTITY_BYTES: usize = 128;
/// Maximum byte length of a recorded file origin. The pack-index ceiling is
/// 256 KiB, so this still admits every URL the existing importer can observe.
const MAX_ORIGIN_BYTES: usize = 256 * 1024;
/// Maximum byte length of one safe ASCII path component.
const MAX_PATH_COMPONENT_BYTES: usize = 240;
/// Modrinth project and version identifiers are opaque eight-character base62
/// values. A slug must not be accepted in their place.
const PROVIDER_ID_BYTES: usize = 8;

/// A typed reason an exact identity or compatibility value was rejected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompatibilityError {
    /// A game version was empty, overlong or contained control/bidirectional text.
    InvalidGameVersion,
    /// A loader version was empty, overlong or contained control/bidirectional text.
    InvalidLoaderVersion,
    /// A provider loader tag was empty, overlong or contained control/bidirectional text.
    InvalidLoaderTag,
    /// The pack dependency key or provider loader id is not a known family.
    UnknownLoaderFamily,
    /// A provider version id was not an exact eight-character alphanumeric value.
    InvalidProviderVersionId,
    /// A file origin was not an exact HTTPS source.
    InvalidFileOrigin,
    /// A file identity requires at least one origin.
    EmptyFileOrigins,
    /// A SHA-1, SHA-256 or SHA-512 value had the wrong shape.
    InvalidDigest,
    /// A provider claim did not contain any exact game version.
    EmptyCompatibilityClaim,
    /// A required Java major version was zero.
    InvalidJavaMajor,
    /// A loader artifact declared no bytes.
    InvalidArtifactLength,
    /// An exact loader target was bound to a different runtime target.
    LoaderTargetMismatch,
}

impl fmt::Display for CompatibilityError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidGameVersion => {
                "game version must be one exact non-empty value without surrounding whitespace of at most 128 bytes"
            }
            Self::InvalidLoaderVersion => {
                "loader version must be one exact non-empty value without surrounding whitespace of at most 128 bytes"
            }
            Self::InvalidLoaderTag => {
                "loader tag must be one exact non-empty value without surrounding whitespace of at most 128 bytes"
            }
            Self::UnknownLoaderFamily => "loader family is not recognised",
            Self::InvalidProviderVersionId => {
                "provider version id must be eight ASCII alphanumeric characters"
            }
            Self::InvalidFileOrigin => "file origin must be one exact HTTPS source",
            Self::EmptyFileOrigins => "file identity requires at least one origin",
            Self::InvalidDigest => "file digest has the wrong length or is not hexadecimal",
            Self::EmptyCompatibilityClaim => {
                "provider compatibility claim requires at least one exact game version"
            }
            Self::InvalidJavaMajor => "required Java major version must be a positive value",
            Self::InvalidArtifactLength => "loader artifact must declare at least one byte",
            Self::LoaderTargetMismatch => {
                "loader target does not match the exact runtime target"
            }
        })
    }
}

impl Error for CompatibilityError {}

fn invalid_identity_text(value: &str) -> bool {
    value.is_empty()
        || value.trim() != value
        || value.len() > MAX_IDENTITY_BYTES
        || value.chars().any(|character| {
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

fn digest(value: &str, length: usize) -> Result<String, CompatibilityError> {
    if value.len() != length || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(CompatibilityError::InvalidDigest);
    }
    Ok(value.to_ascii_lowercase())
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

/// Whether one path component is a safe ASCII leaf.
///
/// This is the neutral rule shared by pack entry paths and catalog file names.
/// It refuses separators, control or bidirectional text, reserved DOS device
/// names, trailing dots or spaces, and any non-ASCII byte. The allowed character
/// set is deliberately conservative because the same name may later become a
/// filesystem leaf.
pub fn is_safe_path_component(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_PATH_COMPONENT_BYTES
        && value.is_ascii()
        && !value.ends_with(['.', ' '])
        && !reserved_device_name(value)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._+- ()[]".contains(&byte))
}

/// An exact Minecraft version identity, such as `26.3`, `1.21.1` or `24w14a`.
///
/// The value is not a range, wildcard or provider query. Callers must pass the
/// exact published identifier they intend to bind.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct GameVersion(String);

impl GameVersion {
    pub fn parse(value: &str) -> Result<Self, CompatibilityError> {
        if invalid_identity_text(value) {
            return Err(CompatibilityError::InvalidGameVersion);
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for GameVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// An exact loader build identity, such as `0.16.10`.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct LoaderVersion(String);

impl LoaderVersion {
    pub fn parse(value: &str) -> Result<Self, CompatibilityError> {
        if invalid_identity_text(value) {
            return Err(CompatibilityError::InvalidLoaderVersion);
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for LoaderVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The loader families Carbon recognises as distinct identities.
///
/// Forge and NeoForge are separate identities. They have different pack keys,
/// metadata, processors and artifacts; Carbon never aliases one to the other or
/// falls back between them. Forge-family processor execution remains a separate
/// qualification concern.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum LoaderFamily {
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

impl LoaderFamily {
    pub const ALL: [Self; 4] = [Self::Fabric, Self::Quilt, Self::Forge, Self::NeoForge];

    /// The dependency key used by Modrinth pack format v1.
    pub const fn pack_key(self) -> &'static str {
        match self {
            Self::Fabric => "fabric-loader",
            Self::Quilt => "quilt-loader",
            Self::Forge => "forge",
            Self::NeoForge => "neoforge",
        }
    }

    /// The loader identifier used by the Modrinth catalog.
    pub const fn provider_id(self) -> &'static str {
        match self {
            Self::Fabric => "fabric",
            Self::Quilt => "quilt",
            Self::Forge => "forge",
            Self::NeoForge => "neoforge",
        }
    }

    pub fn from_pack_key(key: &str) -> Option<Self> {
        match key {
            "fabric-loader" => Some(Self::Fabric),
            "quilt-loader" => Some(Self::Quilt),
            "forge" => Some(Self::Forge),
            "neoforge" => Some(Self::NeoForge),
            _ => None,
        }
    }

    pub fn from_provider_id(id: &str) -> Option<Self> {
        match id {
            "fabric" => Some(Self::Fabric),
            "quilt" => Some(Self::Quilt),
            "forge" => Some(Self::Forge),
            "neoforge" => Some(Self::NeoForge),
            _ => None,
        }
    }
}

/// An exact loader family and build version.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct LoaderSpec {
    family: LoaderFamily,
    version: LoaderVersion,
}

impl LoaderSpec {
    pub fn new(family: LoaderFamily, version: LoaderVersion) -> Self {
        Self { family, version }
    }

    /// Map one Modrinth pack dependency entry into an exact loader identity.
    ///
    /// Unknown keys and malformed values fail closed. The display form stays
    /// compatible with the existing pack review string, for example
    /// `fabric-loader 0.16.10`.
    pub fn from_pack_dependency(key: &str, value: &str) -> Result<Self, CompatibilityError> {
        let family =
            LoaderFamily::from_pack_key(key).ok_or(CompatibilityError::UnknownLoaderFamily)?;
        Ok(Self::new(family, LoaderVersion::parse(value)?))
    }

    /// Map a provider loader family id and exact build value into a loader identity.
    pub fn from_provider(family: &str, version: &str) -> Result<Self, CompatibilityError> {
        let family = LoaderFamily::from_provider_id(family)
            .ok_or(CompatibilityError::UnknownLoaderFamily)?;
        Ok(Self::new(family, LoaderVersion::parse(version)?))
    }

    pub fn family(&self) -> LoaderFamily {
        self.family
    }

    pub fn version(&self) -> &LoaderVersion {
        &self.version
    }
}

impl fmt::Display for LoaderSpec {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} {}", self.family.pack_key(), self.version)
    }
}

impl serde::Serialize for LoaderSpec {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("LoaderSpec", 2)?;
        state.serialize_field("family", self.family.pack_key())?;
        state.serialize_field("version", self.version.as_str())?;
        state.end()
    }
}

impl<'de> serde::Deserialize<'de> for LoaderSpec {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Typed {
            family: String,
            version: String,
        }

        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Typed(Typed),
            Legacy(String),
        }

        let (family, version) = match Repr::deserialize(deserializer)? {
            Repr::Typed(typed) => (typed.family, typed.version),
            Repr::Legacy(legacy) => {
                let (family, version) = legacy.split_once(' ').ok_or_else(|| {
                    serde::de::Error::custom(CompatibilityError::UnknownLoaderFamily)
                })?;
                (family.to_owned(), version.to_owned())
            }
        };
        let family = LoaderFamily::from_pack_key(&family)
            .or_else(|| LoaderFamily::from_provider_id(&family))
            .ok_or_else(|| serde::de::Error::custom(CompatibilityError::UnknownLoaderFamily))?;
        let version = LoaderVersion::parse(&version).map_err(serde::de::Error::custom)?;
        Ok(Self::new(family, version))
    }
}

/// Typed provider content kinds. There is no catch-all variant: unknown values
/// are rejected at the parsing boundary rather than guessed.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum ContentKind {
    Mod,
    Modpack,
    ResourcePack,
    ShaderPack,
    DataPack,
    Plugin,
}

impl ContentKind {
    pub const ALL: [Self; 6] = [
        Self::Mod,
        Self::Modpack,
        Self::ResourcePack,
        Self::ShaderPack,
        Self::DataPack,
        Self::Plugin,
    ];

    /// The identifier used by the Modrinth catalog.
    pub const fn provider_type(self) -> &'static str {
        match self {
            Self::Mod => "mod",
            Self::Modpack => "modpack",
            Self::ResourcePack => "resourcepack",
            Self::ShaderPack => "shader",
            Self::DataPack => "datapack",
            Self::Plugin => "plugin",
        }
    }

    pub fn from_provider_type(value: &str) -> Option<Self> {
        match value {
            "mod" => Some(Self::Mod),
            "modpack" => Some(Self::Modpack),
            "resourcepack" => Some(Self::ResourcePack),
            "shader" => Some(Self::ShaderPack),
            "datapack" => Some(Self::DataPack),
            "plugin" => Some(Self::Plugin),
            _ => None,
        }
    }
}

impl fmt::Display for ContentKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.provider_type())
    }
}

/// A provider's persistent opaque version identifier.
///
/// Modrinth uses eight-character base62 ids. The value is an identity, not a
/// release channel, display label or slug. Requiring exactly that shape keeps a
/// slug, project name or search result label from being mistaken for the exact
/// version that must be re-checked before installation.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct ProviderVersionId(String);

impl ProviderVersionId {
    pub fn parse(value: &str) -> Result<Self, CompatibilityError> {
        if value.len() != PROVIDER_ID_BYTES
            || !value.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            return Err(CompatibilityError::InvalidProviderVersionId);
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProviderVersionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The exact declared HTTPS source of a file.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct FileOrigin(String);

impl FileOrigin {
    /// Record an exact source string that the caller has already validated
    /// against its acquisition URL policy. Use [`Self::https`] when the source
    /// has not been checked yet.
    pub fn declared(value: &str) -> Result<Self, CompatibilityError> {
        if value.is_empty() || value.len() > MAX_ORIGIN_BYTES || value.chars().any(char::is_control)
        {
            return Err(CompatibilityError::InvalidFileOrigin);
        }
        Ok(Self(value.to_owned()))
    }

    pub fn https(value: &str) -> Result<Self, CompatibilityError> {
        Self::declared(value)?;
        if !value
            .get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
        {
            return Err(CompatibilityError::InvalidFileOrigin);
        }
        let authority = value[8..].split(['/', '?', '#']).next().unwrap_or_default();
        let parsed = url::Url::parse(value).map_err(|_| CompatibilityError::InvalidFileOrigin)?;
        let Some(host) = parsed.host_str() else {
            return Err(CompatibilityError::InvalidFileOrigin);
        };
        if parsed.scheme() != "https"
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || authority.contains('@')
            || authority.is_empty()
            || authority.starts_with(':')
            || authority
                .chars()
                .any(|character| character.is_control() || character.is_whitespace())
            || host.is_empty()
            || host
                .chars()
                .any(|character| character.is_control() || character.is_whitespace())
        {
            return Err(CompatibilityError::InvalidFileOrigin);
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether this exact source passes the HTTPS acquisition policy.
    pub fn is_https(&self) -> bool {
        Self::https(&self.0).is_ok()
    }

    /// Whether this exact source matches a canonical HTTPS origin.
    ///
    /// Both values must parse as URLs and use `https`. Hosts compare ASCII
    /// case-insensitively, and both effective ports must be 443, so an absent
    /// port and an explicit `:443` are equal. Path, query and fragment are
    /// ignored. A value that does not parse never matches.
    pub fn matches_origin(&self, canonical: &str) -> bool {
        let Ok(origin) = url::Url::parse(&self.0) else {
            return false;
        };
        let Ok(canonical) = url::Url::parse(canonical) else {
            return false;
        };
        origin.scheme() == "https"
            && canonical.scheme() == "https"
            && origin
                .host_str()
                .zip(canonical.host_str())
                .is_some_and(|(origin, canonical)| origin.eq_ignore_ascii_case(canonical))
            && origin.port_or_known_default() == Some(443)
            && canonical.port_or_known_default() == Some(443)
    }
}

impl fmt::Display for FileOrigin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// An exact SHA-1 file digest, stored as lowercase hexadecimal.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Sha1Digest(String);

impl Sha1Digest {
    pub fn parse(value: &str) -> Result<Self, CompatibilityError> {
        digest(value, 40).map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Sha1Digest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// An exact SHA-256 file digest, stored as lowercase hexadecimal.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Sha256Digest(String);

impl Sha256Digest {
    pub fn parse(value: &str) -> Result<Self, CompatibilityError> {
        digest(value, 64).map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Sha256Digest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// An exact SHA-512 file digest, stored as lowercase hexadecimal.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Sha512Digest(String);

impl Sha512Digest {
    pub fn parse(value: &str) -> Result<Self, CompatibilityError> {
        digest(value, 128).map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Sha512Digest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The exact bytes expected at one or more declared origins.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileIdentity {
    origins: Vec<FileOrigin>,
    size: u64,
    sha1: Sha1Digest,
    sha512: Sha512Digest,
}

impl FileIdentity {
    pub fn new(origin: FileOrigin, size: u64, sha1: Sha1Digest, sha512: Sha512Digest) -> Self {
        Self {
            origins: vec![origin],
            size,
            sha1,
            sha512,
        }
    }

    /// Record every declared origin for the same exact bytes. Origins keep
    /// declaration order; duplicate origins are removed. An empty list is
    /// refused rather than treated as an anonymous file.
    pub fn with_origins(
        origins: impl IntoIterator<Item = FileOrigin>,
        size: u64,
        sha1: Sha1Digest,
        sha512: Sha512Digest,
    ) -> Result<Self, CompatibilityError> {
        let mut seen = BTreeSet::new();
        let origins: Vec<_> = origins
            .into_iter()
            .filter(|origin| seen.insert(origin.clone()))
            .collect();
        if origins.is_empty() {
            return Err(CompatibilityError::EmptyFileOrigins);
        }
        Ok(Self {
            origins,
            size,
            sha1,
            sha512,
        })
    }

    /// The first declared origin. [`Self::with_origins`] guarantees it exists.
    pub fn origin(&self) -> &FileOrigin {
        &self.origins[0]
    }

    pub fn origins(&self) -> &[FileOrigin] {
        &self.origins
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

/// A provider's declared compatibility for one exact version record.
///
/// This is a claim, not evidence. An empty loader list means the provider claims
/// vanilla compatibility only when it also names no unknown loader tags. Unknown
/// tags are preserved as descriptor data; they never become recognised families.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProviderCompatibilityClaim {
    game_versions: Vec<GameVersion>,
    loader_families: Vec<LoaderFamily>,
    unknown_loader_tags: Vec<String>,
}

impl ProviderCompatibilityClaim {
    pub fn new(
        game_versions: impl IntoIterator<Item = GameVersion>,
        loader_families: impl IntoIterator<Item = LoaderFamily>,
    ) -> Result<Self, CompatibilityError> {
        Self::with_unknown_loader_tags(game_versions, loader_families, std::iter::empty())
    }

    /// Record recognised families alongside valid provider tags Carbon does not
    /// recognise. Unknown tags remain bounded descriptor data and are never
    /// treated as a recognised family or a qualification.
    pub fn with_unknown_loader_tags(
        game_versions: impl IntoIterator<Item = GameVersion>,
        loader_families: impl IntoIterator<Item = LoaderFamily>,
        unknown_loader_tags: impl IntoIterator<Item = String>,
    ) -> Result<Self, CompatibilityError> {
        let mut game_versions: Vec<_> = game_versions.into_iter().collect();
        if game_versions.is_empty() {
            return Err(CompatibilityError::EmptyCompatibilityClaim);
        }
        game_versions.sort();
        game_versions.dedup();
        let mut loader_families: Vec<_> = loader_families.into_iter().collect();
        loader_families.sort();
        loader_families.dedup();
        let mut unknown_loader_tags: Vec<_> = unknown_loader_tags.into_iter().collect();
        if unknown_loader_tags
            .iter()
            .any(|tag| invalid_identity_text(tag))
        {
            return Err(CompatibilityError::InvalidLoaderTag);
        }
        unknown_loader_tags.sort();
        unknown_loader_tags.dedup();
        Ok(Self {
            game_versions,
            loader_families,
            unknown_loader_tags,
        })
    }

    pub fn game_versions(&self) -> &[GameVersion] {
        &self.game_versions
    }

    pub fn loader_families(&self) -> &[LoaderFamily] {
        &self.loader_families
    }

    /// Valid provider loader tags Carbon does not recognise. They remain
    /// descriptor data and never contribute to [`Self::covers`].
    pub fn unknown_loader_tags(&self) -> &[String] {
        &self.unknown_loader_tags
    }

    /// Whether the claim names this exact game version and loader family.
    /// `None` means vanilla, which is claimed only by an empty loader list with
    /// no unknown loader tags.
    pub fn covers(&self, game_version: &GameVersion, loader: Option<LoaderFamily>) -> bool {
        self.game_versions.contains(game_version)
            && match loader {
                Some(family) => self.loader_families.contains(&family),
                None => self.loader_families.is_empty() && self.unknown_loader_tags.is_empty(),
            }
    }
}

/// A provider claim is either absent or explicitly declared.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProviderClaim {
    Missing,
    Declared(ProviderCompatibilityClaim),
}

impl ProviderClaim {
    pub fn covers(&self, game_version: &GameVersion, loader: Option<LoaderFamily>) -> bool {
        matches!(
            self,
            Self::Declared(claim) if claim.covers(game_version, loader)
        )
    }
}

/// An exact runtime target: one game version and one optional exact loader build.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuntimeTarget {
    game_version: GameVersion,
    loader: Option<LoaderSpec>,
}

impl RuntimeTarget {
    pub fn new(game_version: GameVersion, loader: Option<LoaderSpec>) -> Self {
        Self {
            game_version,
            loader,
        }
    }

    pub fn game_version(&self) -> &GameVersion {
        &self.game_version
    }

    pub fn loader(&self) -> Option<&LoaderSpec> {
        self.loader.as_ref()
    }

    pub fn loader_family(&self) -> Option<LoaderFamily> {
        self.loader.as_ref().map(LoaderSpec::family)
    }
}

/// A platform and architecture for which loader identity was recorded.
///
/// Only combinations with a native launcher test path are represented. Adding a
/// platform is additive; no platform is inferred from the host or another one.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum LoaderPlatform {
    WindowsX86_64,
    LinuxX86_64,
}

impl LoaderPlatform {
    pub const ALL: [Self; 2] = [Self::WindowsX86_64, Self::LinuxX86_64];

    pub const fn label(self) -> &'static str {
        match self {
            Self::WindowsX86_64 => "windows-x86_64",
            Self::LinuxX86_64 => "linux-x86_64",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "windows-x86_64" => Some(Self::WindowsX86_64),
            "linux-x86_64" => Some(Self::LinuxX86_64),
            _ => None,
        }
    }
}

impl fmt::Display for LoaderPlatform {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

/// One exact loader artifact for one exact runtime target.
///
/// The game version lives here rather than in [`LoaderSpec`], so a loader build
/// cannot be detached from the game version and platform it was qualified for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoaderTarget {
    loader: LoaderSpec,
    game_version: GameVersion,
    java_major: u16,
    platform: LoaderPlatform,
    artifact_origin: FileOrigin,
    artifact_sha256: Sha256Digest,
    artifact_size: u64,
}

impl LoaderTarget {
    /// Record one exact loader target. The artifact origin must satisfy the
    /// HTTPS acquisition policy, and the artifact must declare bytes.
    pub fn new(
        loader: LoaderSpec,
        game_version: GameVersion,
        java_major: u16,
        platform: LoaderPlatform,
        artifact_origin: FileOrigin,
        artifact_sha256: Sha256Digest,
        artifact_size: u64,
    ) -> Result<Self, CompatibilityError> {
        if java_major == 0 {
            return Err(CompatibilityError::InvalidJavaMajor);
        }
        if artifact_size == 0 {
            return Err(CompatibilityError::InvalidArtifactLength);
        }
        if !artifact_origin.is_https() {
            return Err(CompatibilityError::InvalidFileOrigin);
        }
        Ok(Self {
            loader,
            game_version,
            java_major,
            platform,
            artifact_origin,
            artifact_sha256,
            artifact_size,
        })
    }

    /// Bind a loader artifact to the runtime target's exact game version and
    /// loader build. Binding never substitutes a different family or version.
    pub fn bind(
        runtime: &RuntimeTarget,
        loader: LoaderSpec,
        java_major: u16,
        platform: LoaderPlatform,
        artifact_origin: FileOrigin,
        artifact_sha256: Sha256Digest,
        artifact_size: u64,
    ) -> Result<Self, CompatibilityError> {
        if runtime.loader() != Some(&loader) {
            return Err(CompatibilityError::LoaderTargetMismatch);
        }
        Self::new(
            loader,
            runtime.game_version().clone(),
            java_major,
            platform,
            artifact_origin,
            artifact_sha256,
            artifact_size,
        )
    }

    pub fn loader(&self) -> &LoaderSpec {
        &self.loader
    }

    pub fn game_version(&self) -> &GameVersion {
        &self.game_version
    }

    pub fn java_major(&self) -> u16 {
        self.java_major
    }

    pub fn platform(&self) -> LoaderPlatform {
        self.platform
    }

    pub fn artifact_origin(&self) -> &FileOrigin {
        &self.artifact_origin
    }

    pub fn artifact_sha256(&self) -> &Sha256Digest {
        &self.artifact_sha256
    }

    pub fn artifact_size(&self) -> u64 {
        self.artifact_size
    }

    /// Whether this target is the exact runtime target, including family,
    /// build and game version.
    pub fn matches_runtime(&self, runtime: &RuntimeTarget) -> bool {
        self.game_version == *runtime.game_version() && runtime.loader() == Some(&self.loader)
    }
}

/// How far one exact [`LoaderTarget`] has been qualified.
///
/// A later state never widens the target: every variant carries the exact
/// target that reached it. Only [`Self::GameplayQualified`] permits launch, and
/// only when the requested target is identical to the recorded one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LoaderQualification {
    Unqualified,
    MetadataQualified(LoaderTarget),
    ProcessorQualified(LoaderTarget),
    LaunchQualified(LoaderTarget),
    GameplayQualified(LoaderTarget),
}

impl LoaderQualification {
    pub fn target(&self) -> Option<&LoaderTarget> {
        match self {
            Self::Unqualified => None,
            Self::MetadataQualified(target)
            | Self::ProcessorQualified(target)
            | Self::LaunchQualified(target)
            | Self::GameplayQualified(target) => Some(target),
        }
    }

    /// Whether this qualification permits launching exactly this target.
    /// Metadata, processor and launch evidence on their own never do.
    pub fn permits_launch(&self, target: &LoaderTarget) -> bool {
        matches!(self, Self::GameplayQualified(qualified) if qualified == target)
    }
}

/// Carbon's own qualification state. A qualification is scoped to one exact
/// runtime target; it is never inferred from a provider claim.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CarbonQualification {
    Unqualified,
    Qualified(RuntimeTarget),
}

impl CarbonQualification {
    pub fn covers(&self, target: &RuntimeTarget) -> bool {
        matches!(self, Self::Qualified(record) if record == target)
    }

    pub fn is_qualified(&self) -> bool {
        matches!(self, Self::Qualified(_))
    }
}

/// The result of comparing a provider claim with Carbon's actual qualification.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompatibilityAssessment {
    /// The provider made no compatibility claim for this record.
    Unclaimed,
    /// The provider explicitly claimed only other game versions or loader families.
    Incompatible,
    /// The provider claim covers the target, but Carbon has not qualified it.
    ClaimedOnly,
    /// An exact Carbon qualification exists for the target, and no declared
    /// provider claim contradicts it.
    Qualified,
}

impl CompatibilityAssessment {
    pub const fn is_qualified(self) -> bool {
        matches!(self, Self::Qualified)
    }
}

/// Compare a provider claim and Carbon qualification without collapsing them.
///
/// An explicit provider contradiction is fail-closed even if a stale
/// qualification record exists. A provider claim on its own never yields
/// [`CompatibilityAssessment::Qualified`].
pub fn assess_compatibility(
    target: &RuntimeTarget,
    claim: &ProviderClaim,
    qualification: &CarbonQualification,
) -> CompatibilityAssessment {
    let claimed = claim.covers(target.game_version(), target.loader_family());
    if matches!(claim, ProviderClaim::Declared(_)) && !claimed {
        return CompatibilityAssessment::Incompatible;
    }
    if qualification.covers(target) {
        return CompatibilityAssessment::Qualified;
    }
    if claimed {
        CompatibilityAssessment::ClaimedOnly
    } else {
        CompatibilityAssessment::Unclaimed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA1: &str = "1405f71d09f4bb2ddec7ac1b1b86e4dc414a9fcb";
    const SHA256: &str = "2a5f8f4d1c9a1f0d68c2b5e7c4d3a2b1e0f9d8c7b6a5e4d3c2b1a0987654321f";
    const SHA512: &str = "54e9cbff620dd44b88d61ae04859d808f6d21b5127b061343eb6928604d123d14432d051dd1783f263299e4f2b25a8ea9628967c837e6e10334eb251860bd524";

    fn game(value: &str) -> GameVersion {
        GameVersion::parse(value).unwrap()
    }

    fn fabric(version: &str) -> LoaderSpec {
        LoaderSpec::from_provider("fabric", version).unwrap()
    }

    fn origin(value: &str) -> FileOrigin {
        FileOrigin::https(value).unwrap()
    }

    fn sha256() -> Sha256Digest {
        Sha256Digest::parse(SHA256).unwrap()
    }

    fn loader_target(family: &str, version: &str) -> LoaderTarget {
        LoaderTarget::new(
            LoaderSpec::from_provider(family, version).unwrap(),
            game("1.21.1"),
            21,
            LoaderPlatform::WindowsX86_64,
            origin("https://example.invalid/loader.jar"),
            sha256(),
            1024,
        )
        .unwrap()
    }

    fn file(size: u64) -> FileIdentity {
        FileIdentity::new(
            origin("https://example.invalid/forest.txt"),
            size,
            Sha1Digest::parse(SHA1).unwrap(),
            Sha512Digest::parse(SHA512).unwrap(),
        )
    }

    #[test]
    fn exact_versions_reject_missing_control_and_overlong_values() {
        for value in ["", "   ", " 1.21", "1.21 ", "1.21\n1", "1.21\u{202e}1"] {
            assert_eq!(
                GameVersion::parse(value),
                Err(CompatibilityError::InvalidGameVersion)
            );
        }
        assert_eq!(
            GameVersion::parse(&"a".repeat(MAX_IDENTITY_BYTES + 1)),
            Err(CompatibilityError::InvalidGameVersion)
        );
        assert_eq!(game("26.3").as_str(), "26.3");
        assert_eq!(game("24w14a").as_str(), "24w14a");
        assert_eq!(game("1.21.1-pre1").as_str(), "1.21.1-pre1");
    }

    #[test]
    fn loader_identities_map_exact_pack_and_provider_names() {
        assert_eq!(
            LoaderFamily::from_pack_key("fabric-loader"),
            Some(LoaderFamily::Fabric)
        );
        assert_eq!(
            LoaderFamily::from_provider_id("neoforge"),
            Some(LoaderFamily::NeoForge)
        );
        assert_eq!(LoaderFamily::from_pack_key("liteloader"), None);

        let spec = LoaderSpec::from_pack_dependency("fabric-loader", "0.16.10").unwrap();
        assert_eq!(spec.family(), LoaderFamily::Fabric);
        assert_eq!(spec.version().as_str(), "0.16.10");
        assert_eq!(spec.to_string(), "fabric-loader 0.16.10");

        let quilt = LoaderSpec::from_provider("quilt", "0.27.1-beta.1").unwrap();
        assert_eq!(quilt.to_string(), "quilt-loader 0.27.1-beta.1");
        assert_eq!(
            LoaderSpec::from_pack_dependency("fabric-loader", " 0.16.10"),
            Err(CompatibilityError::InvalidLoaderVersion)
        );
        assert_eq!(
            LoaderSpec::from_provider("unknown", "1"),
            Err(CompatibilityError::UnknownLoaderFamily)
        );
    }

    #[test]
    fn content_kinds_are_typed_and_provider_facing() {
        assert_eq!(
            ContentKind::from_provider_type("modpack"),
            Some(ContentKind::Modpack)
        );
        assert_eq!(
            ContentKind::from_provider_type("shader"),
            Some(ContentKind::ShaderPack)
        );
        assert_eq!(ContentKind::from_provider_type("texture"), None);
        assert_eq!(ContentKind::ShaderPack.provider_type(), "shader");
    }

    #[test]
    fn provider_version_ids_are_stable_not_slugs() {
        assert_eq!(
            ProviderVersionId::parse("gd4s4XyZ").unwrap().as_str(),
            "gd4s4XyZ"
        );
        assert_eq!(
            ProviderVersionId::parse("12345678").unwrap().as_str(),
            "12345678"
        );
        for value in ["", "sodium", "sodium-mod", "gd4s4XyZz", "gd4s4Xy-"] {
            assert_eq!(
                ProviderVersionId::parse(value),
                Err(CompatibilityError::InvalidProviderVersionId)
            );
        }
    }

    #[test]
    fn file_identity_binds_origin_size_and_both_hashes() {
        let identity = file(14);
        assert_eq!(identity.size(), 14);
        assert_eq!(
            identity.origin().as_str(),
            "https://example.invalid/forest.txt"
        );
        assert_eq!(identity.sha1().as_str(), SHA1);
        assert_eq!(identity.sha512().as_str(), SHA512);
        assert_ne!(identity, file(15));

        let uppercase = FileIdentity::new(
            origin("https://example.invalid/forest.txt"),
            14,
            Sha1Digest::parse(&SHA1.to_ascii_uppercase()).unwrap(),
            Sha512Digest::parse(&SHA512.to_ascii_uppercase()).unwrap(),
        );
        assert_eq!(identity, uppercase);

        let duplicate = FileIdentity::with_origins(
            [
                origin("https://example.invalid/forest.txt"),
                origin("https://example.invalid/forest.txt"),
            ],
            14,
            Sha1Digest::parse(SHA1).unwrap(),
            Sha512Digest::parse(SHA512).unwrap(),
        )
        .unwrap();
        assert_eq!(duplicate.origins().len(), 1);
    }

    #[test]
    fn malformed_origins_and_digests_fail_closed() {
        assert_eq!(
            FileOrigin::declared("https://example.invalid/forest.txt")
                .unwrap()
                .as_str(),
            "https://example.invalid/forest.txt"
        );
        assert_eq!(
            FileOrigin::declared(""),
            Err(CompatibilityError::InvalidFileOrigin)
        );
        for value in [
            "",
            "http://example.invalid/forest.txt",
            "https:///forest.txt",
            "https://user@example.invalid/forest.txt",
            "https://@example.invalid/forest.txt",
            "https://example .invalid/forest.txt",
            "https://example%20.invalid/forest.txt",
            "https://example%09.invalid/forest.txt",
            "https://example%0a.invalid/forest.txt",
            "https://example.invalid:bad/forest.txt",
            "https://[::1/forest.txt",
        ] {
            assert_eq!(
                FileOrigin::https(value),
                Err(CompatibilityError::InvalidFileOrigin)
            );
        }
        assert_eq!(
            FileOrigin::https("https://example.invalid/forest%20file.txt")
                .unwrap()
                .as_str(),
            "https://example.invalid/forest%20file.txt"
        );
        assert_eq!(
            Sha1Digest::parse("abcd"),
            Err(CompatibilityError::InvalidDigest)
        );
        assert_eq!(
            Sha512Digest::parse(SHA1),
            Err(CompatibilityError::InvalidDigest)
        );
        assert_eq!(
            FileIdentity::with_origins(
                [],
                14,
                Sha1Digest::parse(SHA1).unwrap(),
                Sha512Digest::parse(SHA512).unwrap()
            ),
            Err(CompatibilityError::EmptyFileOrigins)
        );
    }

    #[test]
    fn file_origins_match_canonical_https_hosts() {
        let declared = origin("https://example.invalid/maps/forest.zip?download=1");
        assert!(declared.matches_origin("https://example.invalid"));
        assert!(declared.matches_origin("https://EXAMPLE.invalid:443"));
        assert!(!declared.matches_origin("https://example.invalid:8443"));
        assert!(!declared.matches_origin("http://example.invalid"));
        assert!(!declared.matches_origin("https://cdn.example.invalid"));
        assert!(!declared.matches_origin("https://sub.example.invalid"));
        assert!(!declared.matches_origin("not a url"));
        assert!(!FileOrigin::declared("http://example.invalid/forest.zip")
            .unwrap()
            .matches_origin("https://example.invalid"));
    }

    #[test]
    fn safe_path_components_match_the_pack_leaf_policy() {
        for value in [
            "forest.jar",
            "forest 1.2.0 (1).jar",
            "mod[client]+linux.txt",
            "a_b-c.d",
        ] {
            assert!(is_safe_path_component(value), "{value}");
        }
        for value in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "forêt.jar",
            "forest.",
            "forest ",
            "CON.jar",
            "com1",
            "x:y",
            "forest\u{202e}.jar",
        ] {
            assert!(!is_safe_path_component(value), "{value}");
        }
    }

    #[test]
    fn unknown_loader_tags_are_preserved_but_never_qualified() {
        let game_version = game("1.21.1");
        let target = RuntimeTarget::new(game_version.clone(), Some(fabric("0.16.10")));
        let vanilla = RuntimeTarget::new(game_version, None);
        let hybrid = ProviderClaim::Declared(
            ProviderCompatibilityClaim::with_unknown_loader_tags(
                [game("1.21.1")],
                [LoaderFamily::Fabric],
                ["iris".to_owned()],
            )
            .unwrap(),
        );
        assert_eq!(
            assess_compatibility(&target, &hybrid, &CarbonQualification::Unqualified),
            CompatibilityAssessment::ClaimedOnly
        );
        let ProviderClaim::Declared(hybrid_claim) = &hybrid else {
            unreachable!();
        };
        assert_eq!(
            hybrid_claim
                .unknown_loader_tags()
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            vec!["iris"]
        );

        let unknown_only = ProviderClaim::Declared(
            ProviderCompatibilityClaim::with_unknown_loader_tags(
                [game("1.21.1")],
                [],
                ["iris".to_owned()],
            )
            .unwrap(),
        );
        assert_eq!(
            assess_compatibility(&vanilla, &unknown_only, &CarbonQualification::Unqualified),
            CompatibilityAssessment::Incompatible
        );
        assert_eq!(
            assess_compatibility(&target, &unknown_only, &CarbonQualification::Unqualified),
            CompatibilityAssessment::Incompatible
        );
        assert_eq!(
            ProviderCompatibilityClaim::with_unknown_loader_tags(
                [game("1.21.1")],
                [],
                ["".to_owned()],
            ),
            Err(CompatibilityError::InvalidLoaderTag)
        );
    }

    #[test]
    fn provider_claims_never_become_carbon_qualifications() {
        let target = RuntimeTarget::new(game("1.21.1"), Some(fabric("0.16.10")));
        let claim = ProviderClaim::Declared(
            ProviderCompatibilityClaim::new([game("1.21.1")], [LoaderFamily::Fabric]).unwrap(),
        );
        assert_eq!(
            assess_compatibility(&target, &claim, &CarbonQualification::Unqualified),
            CompatibilityAssessment::ClaimedOnly
        );
        assert!(!CompatibilityAssessment::ClaimedOnly.is_qualified());

        assert_eq!(
            assess_compatibility(
                &target,
                &ProviderClaim::Missing,
                &CarbonQualification::Unqualified
            ),
            CompatibilityAssessment::Unclaimed
        );

        let mismatched = ProviderClaim::Declared(
            ProviderCompatibilityClaim::new([game("1.21.1")], [LoaderFamily::Forge]).unwrap(),
        );
        assert_eq!(
            assess_compatibility(&target, &mismatched, &CarbonQualification::Unqualified),
            CompatibilityAssessment::Incompatible
        );
    }

    #[test]
    fn qualification_requires_the_exact_game_and_loader_build() {
        let target = RuntimeTarget::new(game("1.21.1"), Some(fabric("0.16.10")));
        let exact = CarbonQualification::Qualified(target.clone());
        let claim = ProviderClaim::Declared(
            ProviderCompatibilityClaim::new([game("1.21.1")], [LoaderFamily::Fabric]).unwrap(),
        );
        assert_eq!(
            assess_compatibility(&target, &claim, &exact),
            CompatibilityAssessment::Qualified
        );
        assert_eq!(
            assess_compatibility(&target, &ProviderClaim::Missing, &exact),
            CompatibilityAssessment::Qualified
        );
        assert!(exact.covers(&target));

        let nearby = RuntimeTarget::new(game("1.21.1"), Some(fabric("0.16.9")));
        assert_eq!(
            assess_compatibility(&nearby, &claim, &exact),
            CompatibilityAssessment::ClaimedOnly
        );
        assert!(!exact.covers(&nearby));
    }

    #[test]
    fn explicit_provider_contradiction_overrides_a_stale_qualification() {
        let target = RuntimeTarget::new(game("1.21.1"), Some(fabric("0.16.10")));
        let stale = CarbonQualification::Qualified(target.clone());
        let contradictory = ProviderClaim::Declared(
            ProviderCompatibilityClaim::new([game("1.20.1")], [LoaderFamily::Fabric]).unwrap(),
        );
        assert_eq!(
            assess_compatibility(&target, &contradictory, &stale),
            CompatibilityAssessment::Incompatible
        );
    }

    #[test]
    fn loader_spec_serde_round_trips_typed_identity_and_migrates_legacy_strings() {
        let forge = LoaderSpec::from_pack_dependency("forge", "1.21.1-47.2.0").unwrap();
        let neoforge = LoaderSpec::from_pack_dependency("neoforge", "1.21.1-47.2.0").unwrap();
        assert_ne!(forge, neoforge);
        assert_eq!(
            serde_json::to_value(&forge).unwrap(),
            serde_json::json!({"family": "forge", "version": "1.21.1-47.2.0"})
        );
        assert_eq!(
            serde_json::from_value::<LoaderSpec>(serde_json::json!({
                "family": "neoforge",
                "version": "21.1.1"
            }))
            .unwrap(),
            LoaderSpec::from_provider("neoforge", "21.1.1").unwrap()
        );

        let legacy =
            serde_json::from_value::<LoaderSpec>(serde_json::json!("neoforge 21.1.1")).unwrap();
        assert_eq!(legacy.family(), LoaderFamily::NeoForge);
        assert_eq!(legacy.version().as_str(), "21.1.1");
        let legacy_forge =
            serde_json::from_value::<LoaderSpec>(serde_json::json!("forge 47.2.0")).unwrap();
        assert_eq!(legacy_forge.family(), LoaderFamily::Forge);

        for value in [
            serde_json::json!({"family": "forge-neoforge", "version": "1.0"}),
            serde_json::json!({"family": "forge", "version": "1.0", "extra": true}),
            serde_json::json!({"family": "forge", "version": ""}),
            serde_json::json!({"family": "forge", "version": " 47.2.0"}),
            serde_json::json!({"family": "NeoForge", "version": "1.0"}),
            serde_json::json!("forge-neoforge 1.0"),
            serde_json::json!("neoforge"),
            serde_json::json!("unknown 1.0"),
        ] {
            assert!(
                serde_json::from_value::<LoaderSpec>(value.clone()).is_err(),
                "{value}"
            );
        }
    }

    #[test]
    fn forge_and_neoforge_targets_are_distinct_and_bind_only_to_their_runtime() {
        let forge = LoaderSpec::from_provider("forge", "1.0").unwrap();
        let neoforge = LoaderSpec::from_provider("neoforge", "1.0").unwrap();
        let runtime = RuntimeTarget::new(game("1.21.1"), Some(forge.clone()));
        let target = LoaderTarget::bind(
            &runtime,
            forge.clone(),
            21,
            LoaderPlatform::LinuxX86_64,
            origin("https://example.invalid/forge.jar"),
            sha256(),
            2048,
        )
        .unwrap();
        assert_eq!(target.loader(), &forge);
        assert_eq!(target.game_version().as_str(), "1.21.1");
        assert_eq!(target.java_major(), 21);
        assert_eq!(target.platform(), LoaderPlatform::LinuxX86_64);
        assert_eq!(target.artifact_sha256(), &sha256());
        assert_eq!(target.artifact_size(), 2048);
        assert!(target.matches_runtime(&runtime));

        assert_eq!(
            LoaderTarget::bind(
                &runtime,
                neoforge.clone(),
                21,
                LoaderPlatform::LinuxX86_64,
                origin("https://example.invalid/neoforge.jar"),
                sha256(),
                2048,
            ),
            Err(CompatibilityError::LoaderTargetMismatch)
        );

        let neo_runtime = RuntimeTarget::new(game("1.21.1"), Some(neoforge.clone()));
        let neo_target = LoaderTarget::bind(
            &neo_runtime,
            neoforge,
            21,
            LoaderPlatform::LinuxX86_64,
            origin("https://example.invalid/neoforge.jar"),
            sha256(),
            2048,
        )
        .unwrap();
        assert_ne!(target, neo_target);
        assert!(!neo_target.matches_runtime(&runtime));
        assert_eq!(neo_target.loader().family(), LoaderFamily::NeoForge);
    }

    #[test]
    fn loader_targets_reject_missing_bytes_java_https_and_sha256() {
        let loader = LoaderSpec::from_provider("forge", "1.0").unwrap();
        assert_eq!(
            LoaderTarget::new(
                loader.clone(),
                game("1.21.1"),
                0,
                LoaderPlatform::WindowsX86_64,
                origin("https://example.invalid/loader.jar"),
                sha256(),
                1,
            ),
            Err(CompatibilityError::InvalidJavaMajor)
        );
        assert_eq!(
            LoaderTarget::new(
                loader.clone(),
                game("1.21.1"),
                21,
                LoaderPlatform::WindowsX86_64,
                origin("https://example.invalid/loader.jar"),
                sha256(),
                0,
            ),
            Err(CompatibilityError::InvalidArtifactLength)
        );
        assert_eq!(
            LoaderTarget::new(
                loader,
                game("1.21.1"),
                21,
                LoaderPlatform::WindowsX86_64,
                FileOrigin::declared("http://example.invalid/loader.jar").unwrap(),
                sha256(),
                1,
            ),
            Err(CompatibilityError::InvalidFileOrigin)
        );
        assert_eq!(
            Sha256Digest::parse(SHA1),
            Err(CompatibilityError::InvalidDigest)
        );
        assert_eq!(
            Sha256Digest::parse(&"z".repeat(64)),
            Err(CompatibilityError::InvalidDigest)
        );
        for platform in LoaderPlatform::ALL {
            assert_eq!(LoaderPlatform::parse(platform.label()), Some(platform));
        }
        assert_eq!(LoaderPlatform::parse("windows-aarch64"), None);
    }

    #[test]
    fn only_gameplay_qualification_permits_launch_for_the_exact_target() {
        let forge = loader_target("forge", "47.2.0");
        let neoforge = loader_target("neoforge", "21.1.1");
        let states = [
            LoaderQualification::Unqualified,
            LoaderQualification::MetadataQualified(forge.clone()),
            LoaderQualification::ProcessorQualified(forge.clone()),
            LoaderQualification::LaunchQualified(forge.clone()),
            LoaderQualification::GameplayQualified(forge.clone()),
        ];
        for (position, state) in states.iter().enumerate() {
            assert_eq!(
                state.permits_launch(&forge),
                position == states.len() - 1,
                "{state:?}"
            );
            assert_eq!(state.target().is_some(), position > 0);
        }
        assert!(!LoaderQualification::GameplayQualified(forge).permits_launch(&neoforge));
    }
}
