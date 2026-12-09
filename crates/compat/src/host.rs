//! Pure identity vocabulary for compatible server and proxy hosts.
//!
//! This module names the host families Carbon can recognise, the exact host
//! version a player selected, the plugin platform that host exposes and the
//! identity of one plugin. It performs no I/O, reads no directory, starts no
//! server and authorises no install.
//!
//! Two rules are structural rather than advisory:
//!
//! * A host version is one exact published identifier. Ranges, wildcards and
//!   comparison expressions are refused instead of being stored as text.
//! * What a plugin declares about a host is a [`HostClaim`], never evidence.
//!   Only [`HostQualification`] records what Carbon has actually qualified, and
//!   [`assess_host_standing`] never turns a claim into a qualification.
//!
//! The sidecar reader for slice 79-D must decode exactly the two [`HostSpec`]
//! field names `family` and `version`. [`HostSpec::from_fields`] already applies
//! that rule: unknown keys, duplicate keys, missing keys and invalid values are
//! typed refusals, so a record can never smuggle an extra field into the
//! identity. This crate carries no serialization dependency, so the strictness
//! lives in the constructor rather than in an attribute.

use std::{error::Error, fmt};

/// Maximum byte length of an exact host or plugin identity value.
const MAX_IDENTITY_BYTES: usize = 128;
/// Maximum byte length of one plugin identifier.
const MAX_PLUGIN_ID_BYTES: usize = 64;
/// Characters that only appear in a version range or comparison expression.
const RANGE_MARKERS: &[char] = &[
    '*', '<', '>', '=', ',', '|', '^', '~', '?', '[', ']', '(', ')',
];

/// A typed reason a host or plugin identity was rejected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HostError {
    /// The family name is not one Carbon recognises.
    UnknownHostFamily,
    /// The host version was empty, overlong or looked like a range.
    InvalidHostVersion,
    /// The plugin identifier was empty, overlong or outside the allowed shape.
    InvalidPluginId,
    /// The plugin platform name is not one Carbon recognises.
    UnknownPluginPlatform,
    /// A host record carried a field this vocabulary does not know.
    UnknownHostField,
    /// A host record named the same field more than once.
    DuplicateHostField,
    /// A host record did not name both `family` and `version`.
    MissingHostField,
    /// The value contained a control, separator or bidirectional character.
    ControlCharacter,
}

impl fmt::Display for HostError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::UnknownHostFamily => "host family is not recognised",
            Self::InvalidHostVersion => {
                "host version must be one exact non-empty value without surrounding whitespace, range syntax or more than 128 bytes"
            }
            Self::InvalidPluginId => {
                "plugin identifier must be a bounded ASCII name without separators"
            }
            Self::UnknownPluginPlatform => "plugin platform is not recognised",
            Self::UnknownHostField => "host record contains an unknown field",
            Self::DuplicateHostField => "host record names the same field more than once",
            Self::MissingHostField => "host record requires both family and version",
            Self::ControlCharacter => "value contains a control or bidirectional character",
        })
    }
}

impl Error for HostError {}

fn has_control_or_bidi(value: &str) -> bool {
    value.chars().any(|character| {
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

fn invalid_host_text(value: &str) -> bool {
    value.is_empty()
        || value.trim() != value
        || value.len() > MAX_IDENTITY_BYTES
        || !value.is_ascii()
        || value.chars().any(char::is_whitespace)
        || value.starts_with('+')
        || value.ends_with('+')
        || value
            .split(['.', '-'])
            .any(|segment| segment.eq_ignore_ascii_case("x"))
        || value
            .chars()
            .any(|character| RANGE_MARKERS.contains(&character))
}

/// The exact server or proxy build Carbon was asked to manage.
///
/// Examples are `1.21.1` for Paper, `1.20.4-R0.1-SNAPSHOT` for Spigot and
/// `3.3.0-SNAPSHOT` for Velocity. A value that expresses a range or a comparison
/// is refused rather than stored, because the caller must bind one exact build.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct HostVersion(String);

impl HostVersion {
    pub fn parse(value: &str) -> Result<Self, HostError> {
        if has_control_or_bidi(value) {
            return Err(HostError::ControlCharacter);
        }
        if invalid_host_text(value) {
            return Err(HostError::InvalidHostVersion);
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for HostVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The server and proxy families Carbon recognises as distinct hosts.
///
/// The Bukkit family is not a separate implementation for Paper, Spigot and
/// Purpur: those are distinct families that expose the same plugin platform.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum HostFamily {
    VanillaServer,
    Paper,
    Spigot,
    Bukkit,
    Purpur,
    Velocity,
    BungeeCord,
    FabricServer,
    NeoForgeServer,
}

impl HostFamily {
    pub const ALL: [Self; 9] = [
        Self::VanillaServer,
        Self::Paper,
        Self::Spigot,
        Self::Bukkit,
        Self::Purpur,
        Self::Velocity,
        Self::BungeeCord,
        Self::FabricServer,
        Self::NeoForgeServer,
    ];

    /// The canonical lowercase identifier recorded by this vocabulary.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::VanillaServer => "vanilla",
            Self::Paper => "paper",
            Self::Spigot => "spigot",
            Self::Bukkit => "bukkit",
            Self::Purpur => "purpur",
            Self::Velocity => "velocity",
            Self::BungeeCord => "bungeecord",
            Self::FabricServer => "fabric",
            Self::NeoForgeServer => "neoforge",
        }
    }

    /// The player-facing family name. It is descriptor text, never an identity.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::VanillaServer => "Vanilla server",
            Self::Paper => "Paper",
            Self::Spigot => "Spigot",
            Self::Bukkit => "Bukkit",
            Self::Purpur => "Purpur",
            Self::Velocity => "Velocity",
            Self::BungeeCord => "BungeeCord",
            Self::FabricServer => "Fabric server",
            Self::NeoForgeServer => "NeoForge server",
        }
    }

    /// Map one canonical slug, or a documented alias, to a family.
    ///
    /// Aliases exist only for the four names the providers themselves publish
    /// differently (`vanilla-server`, `bungee`, `fabric-server` and
    /// `neoforge-server`). Everything else must match a canonical slug.
    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug {
            "vanilla" | "vanilla-server" => Some(Self::VanillaServer),
            "paper" => Some(Self::Paper),
            "spigot" => Some(Self::Spigot),
            "bukkit" => Some(Self::Bukkit),
            "purpur" => Some(Self::Purpur),
            "velocity" => Some(Self::Velocity),
            "bungeecord" | "bungee" => Some(Self::BungeeCord),
            "fabric" | "fabric-server" => Some(Self::FabricServer),
            "neoforge" | "neoforge-server" => Some(Self::NeoForgeServer),
            _ => None,
        }
    }

    /// Parse a family name case-insensitively. Unknown names fail closed.
    pub fn parse(value: &str) -> Result<Self, HostError> {
        if has_control_or_bidi(value) {
            return Err(HostError::ControlCharacter);
        }
        Self::from_slug(&value.to_ascii_lowercase()).ok_or(HostError::UnknownHostFamily)
    }

    /// The plugin platform this family exposes, if any.
    ///
    /// A vanilla server exposes none, so a plugin cannot be addressed to it
    /// through a platform at all.
    pub const fn plugin_platform(self) -> Option<PluginPlatform> {
        match self {
            Self::VanillaServer => None,
            Self::Paper | Self::Spigot | Self::Bukkit | Self::Purpur => {
                Some(PluginPlatform::Bukkit)
            }
            Self::Velocity => Some(PluginPlatform::Velocity),
            Self::BungeeCord => Some(PluginPlatform::BungeeCord),
            Self::FabricServer => Some(PluginPlatform::Fabric),
            Self::NeoForgeServer => Some(PluginPlatform::NeoForge),
        }
    }

    /// Whether this family is a proxy rather than a game server.
    pub const fn is_proxy(self) -> bool {
        matches!(self, Self::Velocity | Self::BungeeCord)
    }
}

impl fmt::Display for HostFamily {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.slug())
    }
}

/// An exact host family and one exact host version.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct HostSpec {
    family: HostFamily,
    version: HostVersion,
}

impl HostSpec {
    pub fn new(family: HostFamily, version: HostVersion) -> Self {
        Self { family, version }
    }

    /// Decode a host record from its field pairs.
    ///
    /// Exactly the two field names `family` and `version` are accepted, in any
    /// order. An unknown key, a repeated key or a missing key is a typed
    /// refusal, which is the `deny_unknown_fields` rule for a crate that has no
    /// serialization dependency.
    pub fn from_fields<'a>(
        fields: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<Self, HostError> {
        let mut family = None;
        let mut version = None;
        for (key, value) in fields {
            match key {
                "family" => {
                    if family.is_some() {
                        return Err(HostError::DuplicateHostField);
                    }
                    family = Some(HostFamily::parse(value)?);
                }
                "version" => {
                    if version.is_some() {
                        return Err(HostError::DuplicateHostField);
                    }
                    version = Some(HostVersion::parse(value)?);
                }
                _ => return Err(HostError::UnknownHostField),
            }
        }
        Ok(Self::new(
            family.ok_or(HostError::MissingHostField)?,
            version.ok_or(HostError::MissingHostField)?,
        ))
    }

    pub fn family(&self) -> HostFamily {
        self.family
    }

    pub fn version(&self) -> &HostVersion {
        &self.version
    }

    /// The plugin platform this exact host exposes, if any.
    pub const fn plugin_platform(&self) -> Option<PluginPlatform> {
        self.family.plugin_platform()
    }
}

impl fmt::Display for HostSpec {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} {}", self.family, self.version)
    }
}

/// The plugin API surface one host exposes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum PluginPlatform {
    /// The Bukkit API, exposed by Bukkit, Spigot, Paper and Purpur.
    Bukkit,
    Velocity,
    BungeeCord,
    Fabric,
    NeoForge,
}

impl PluginPlatform {
    pub const ALL: [Self; 5] = [
        Self::Bukkit,
        Self::Velocity,
        Self::BungeeCord,
        Self::Fabric,
        Self::NeoForge,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Bukkit => "bukkit",
            Self::Velocity => "velocity",
            Self::BungeeCord => "bungeecord",
            Self::Fabric => "fabric",
            Self::NeoForge => "neoforge",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug {
            "bukkit" => Some(Self::Bukkit),
            "velocity" => Some(Self::Velocity),
            "bungeecord" | "bungee" => Some(Self::BungeeCord),
            "fabric" => Some(Self::Fabric),
            "neoforge" => Some(Self::NeoForge),
            _ => None,
        }
    }

    /// Parse a platform name case-insensitively. Unknown names fail closed.
    pub fn parse(value: &str) -> Result<Self, HostError> {
        if has_control_or_bidi(value) {
            return Err(HostError::ControlCharacter);
        }
        Self::from_slug(&value.to_ascii_lowercase()).ok_or(HostError::UnknownPluginPlatform)
    }

    /// Whether this platform is the one the given host family exposes.
    pub const fn accepts(self, family: HostFamily) -> bool {
        matches!(
            (self, family),
            (
                Self::Bukkit,
                HostFamily::Bukkit | HostFamily::Spigot | HostFamily::Paper | HostFamily::Purpur
            ) | (Self::Velocity, HostFamily::Velocity)
                | (Self::BungeeCord, HostFamily::BungeeCord)
                | (Self::Fabric, HostFamily::FabricServer)
                | (Self::NeoForge, HostFamily::NeoForgeServer)
        )
    }
}

impl fmt::Display for PluginPlatform {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.slug())
    }
}

/// The exact identity of one plugin within its platform.
///
/// The value is a descriptor identity only. It is not a file name, a path or a
/// download URL, and it says nothing about compatibility.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct PluginId(String);

impl PluginId {
    /// Parse one plugin identity with the neutral, conservative shape.
    ///
    /// The value is 1–64 ASCII bytes, contains at least one alphanumeric byte,
    /// and otherwise only `.`, `_` or `-`. Separators, whitespace, control text,
    /// bidirectional text and non-ASCII bytes are refused.
    pub fn parse(value: &str) -> Result<Self, HostError> {
        if has_control_or_bidi(value) {
            return Err(HostError::ControlCharacter);
        }
        if value.is_empty()
            || value.len() > MAX_PLUGIN_ID_BYTES
            || !value.bytes().any(|byte| byte.is_ascii_alphanumeric())
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        {
            return Err(HostError::InvalidPluginId);
        }
        Ok(Self(value.to_owned()))
    }

    /// Parse one plugin identity under one platform's own naming rule.
    ///
    /// Bukkit keeps case and admits `_` and `-`. Velocity, Fabric and NeoForge
    /// require lowercase alphanumerics with `_` and `-`; a Fabric identifier is
    /// at least two bytes. BungeeCord uses the neutral shape. These rules are
    /// deliberately narrower than each provider's full grammar, so a name that
    /// is accepted here is accepted everywhere the same identity is displayed.
    pub fn parse_for(platform: PluginPlatform, value: &str) -> Result<Self, HostError> {
        let id = Self::parse(value)?;
        let lowercase_shape = |value: &str| {
            value.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
            })
        };
        let accepted = match platform {
            PluginPlatform::Bukkit => value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')),
            PluginPlatform::Velocity | PluginPlatform::NeoForge => lowercase_shape(value),
            PluginPlatform::Fabric => lowercase_shape(value) && value.len() >= 2,
            PluginPlatform::BungeeCord => true,
        };
        if !accepted {
            return Err(HostError::InvalidPluginId);
        }
        Ok(id)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PluginId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// What a plugin declares about the host it supports.
///
/// This is provider text reduced to one exact host identity. It is a claim, not
/// evidence, and it never contributes to [`HostQualification`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HostClaim {
    Missing,
    Declared(HostSpec),
}

impl HostClaim {
    pub fn covers(&self, host: &HostSpec) -> bool {
        matches!(self, Self::Declared(spec) if spec == host)
    }
}

/// Carbon's own record that one exact host run was qualified.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HostQualification {
    Unqualified,
    Qualified(HostSpec),
}

impl HostQualification {
    pub fn covers(&self, host: &HostSpec) -> bool {
        matches!(self, Self::Qualified(spec) if spec == host)
    }

    pub fn is_qualified(&self) -> bool {
        matches!(self, Self::Qualified(_))
    }
}

/// The result of comparing a plugin's host claim with Carbon's qualification.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HostStanding {
    /// The plugin made no host claim.
    Unclaimed,
    /// The plugin explicitly claimed only some other exact host.
    Incompatible,
    /// The claim covers this host, but Carbon has not qualified it.
    ClaimedOnly,
    /// Carbon qualified this exact host and no claim contradicts it.
    Qualified,
}

impl HostStanding {
    pub const fn is_qualified(self) -> bool {
        matches!(self, Self::Qualified)
    }
}

/// Compare a plugin's host claim with Carbon's qualification of the target host.
///
/// An explicit contradiction wins even if a stale qualification exists. A claim
/// on its own never yields [`HostStanding::Qualified`].
pub fn assess_host_standing(
    target: &HostSpec,
    claim: &HostClaim,
    qualification: &HostQualification,
) -> HostStanding {
    if matches!(claim, HostClaim::Declared(_)) && !claim.covers(target) {
        return HostStanding::Incompatible;
    }
    if qualification.covers(target) {
        return HostStanding::Qualified;
    }
    if claim.covers(target) {
        HostStanding::ClaimedOnly
    } else {
        HostStanding::Unclaimed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(family: &str, version: &str) -> HostSpec {
        HostSpec::new(
            HostFamily::parse(family).unwrap(),
            HostVersion::parse(version).unwrap(),
        )
    }

    #[test]
    fn families_round_trip_through_their_canonical_slug() {
        assert_eq!(HostFamily::ALL.len(), 9);
        for family in HostFamily::ALL {
            assert_eq!(HostFamily::from_slug(family.slug()), Some(family));
            assert_eq!(
                HostFamily::parse(&family.slug().to_ascii_uppercase()),
                Ok(family)
            );
            assert!(!family.display_name().is_empty());
        }
        assert_eq!(
            HostFamily::parse("vanilla-server"),
            Ok(HostFamily::VanillaServer)
        );
        assert_eq!(HostFamily::parse("bungee"), Ok(HostFamily::BungeeCord));
        assert_eq!(HostFamily::parse("fabric"), Ok(HostFamily::FabricServer));
    }

    #[test]
    fn unknown_or_control_bearing_families_are_typed_refusals() {
        assert_eq!(
            HostFamily::parse("forge"),
            Err(HostError::UnknownHostFamily)
        );
        assert_eq!(HostFamily::parse(""), Err(HostError::UnknownHostFamily));
        assert_eq!(
            HostFamily::parse("pa\u{0007}per"),
            Err(HostError::ControlCharacter)
        );
        assert_eq!(
            HostFamily::parse("paper\u{202e}"),
            Err(HostError::ControlCharacter)
        );
    }

    #[test]
    fn plugin_platforms_map_to_exactly_one_family_group() {
        assert_eq!(HostFamily::VanillaServer.plugin_platform(), None);
        for family in [
            HostFamily::Bukkit,
            HostFamily::Spigot,
            HostFamily::Paper,
            HostFamily::Purpur,
        ] {
            assert_eq!(family.plugin_platform(), Some(PluginPlatform::Bukkit));
        }
        assert_eq!(
            HostFamily::Velocity.plugin_platform(),
            Some(PluginPlatform::Velocity)
        );
        assert_eq!(
            HostFamily::BungeeCord.plugin_platform(),
            Some(PluginPlatform::BungeeCord)
        );
        assert_eq!(
            HostFamily::FabricServer.plugin_platform(),
            Some(PluginPlatform::Fabric)
        );
        assert_eq!(
            HostFamily::NeoForgeServer.plugin_platform(),
            Some(PluginPlatform::NeoForge)
        );
        for platform in PluginPlatform::ALL {
            for family in HostFamily::ALL {
                assert_eq!(
                    platform.accepts(family),
                    family.plugin_platform() == Some(platform)
                );
            }
        }
        assert!(HostFamily::Velocity.is_proxy());
        assert!(HostFamily::BungeeCord.is_proxy());
        assert!(!HostFamily::Paper.is_proxy());
    }

    #[test]
    fn exact_host_versions_are_accepted_and_ranges_are_refused() {
        for value in [
            "1.21.1",
            "1.20.4-R0.1-SNAPSHOT",
            "1.20.4-2062",
            "3.3.0-SNAPSHOT",
        ] {
            assert_eq!(HostVersion::parse(value).unwrap().as_str(), value);
        }
        for value in [
            "",
            " ",
            " 1.21",
            "1.21 ",
            "1.20 - 1.21",
            ">=1.20",
            "<1.21",
            "1.20.*",
            "^1.20",
            "~1.20",
            "1.20 || 1.21",
            "1.20,1.21",
            "[1.20,1.21)",
            "1.21+",
            "+1.21",
            "1.20.x",
            "1.20.X",
            "1.x",
            "1.20\u{2013}1.21",
            "1.20\u{2014}1.21",
            "1.21\u{200b}",
        ] {
            assert!(HostVersion::parse(value).is_err(), "{value}");
        }
        assert_eq!(
            HostVersion::parse(&"1".repeat(MAX_IDENTITY_BYTES + 1)),
            Err(HostError::InvalidHostVersion)
        );
        assert_eq!(
            HostVersion::parse("1.21\n1"),
            Err(HostError::ControlCharacter)
        );
        assert_eq!(
            HostVersion::parse("1.21\u{202e}"),
            Err(HostError::ControlCharacter)
        );
    }

    #[test]
    fn host_spec_composes_family_and_exact_version() {
        let spec = host("paper", "1.21.1");
        assert_eq!(spec.family(), HostFamily::Paper);
        assert_eq!(spec.version().as_str(), "1.21.1");
        assert_eq!(spec.to_string(), "paper 1.21.1");
        assert_ne!(spec, host("paper", "1.21.0"));
        assert_ne!(spec, host("purpur", "1.21.1"));
        assert_eq!(spec.plugin_platform(), Some(PluginPlatform::Bukkit));
    }

    #[test]
    fn host_records_deny_unknown_duplicate_and_missing_fields() {
        let spec = HostSpec::from_fields([("version", "1.21.1"), ("family", "paper")]).unwrap();
        assert_eq!(spec, host("paper", "1.21.1"));
        assert_eq!(
            HostSpec::from_fields([("family", "paper"), ("version", "1.21.1"), ("extra", "x")]),
            Err(HostError::UnknownHostField)
        );
        assert_eq!(
            HostSpec::from_fields([
                ("family", "paper"),
                ("family", "purpur"),
                ("version", "1.21.1")
            ]),
            Err(HostError::DuplicateHostField)
        );
        assert_eq!(
            HostSpec::from_fields([("version", "1.21.1")]),
            Err(HostError::MissingHostField)
        );
        assert_eq!(
            HostSpec::from_fields([("family", "paper")]),
            Err(HostError::MissingHostField)
        );
        assert_eq!(
            HostSpec::from_fields([("family", "forge"), ("version", "1.21.1")]),
            Err(HostError::UnknownHostFamily)
        );
        assert_eq!(
            HostSpec::from_fields([("family", "paper"), ("version", ">=1.21")]),
            Err(HostError::InvalidHostVersion)
        );
    }

    #[test]
    fn plugin_ids_are_bounded_ascii_identities() {
        for value in ["worldedit", "EssentialsX", "luckperms", "fabric-api", "a"] {
            assert_eq!(PluginId::parse(value).unwrap().as_str(), value);
        }
        for value in [
            "",
            ".",
            "-",
            "_",
            "world edit",
            "world/edit",
            "world\\edit",
            "wörld",
            &"a".repeat(MAX_PLUGIN_ID_BYTES + 1),
        ] {
            assert!(PluginId::parse(value).is_err(), "{value}");
        }
        assert_eq!(
            PluginId::parse("world\u{202e}"),
            Err(HostError::ControlCharacter)
        );
    }

    #[test]
    fn plugin_ids_follow_the_platform_naming_rule() {
        assert_eq!(
            PluginId::parse_for(PluginPlatform::Bukkit, "EssentialsX")
                .unwrap()
                .as_str(),
            "EssentialsX"
        );
        assert!(PluginId::parse_for(PluginPlatform::Bukkit, "essentials.x").is_err());
        assert!(PluginId::parse_for(PluginPlatform::Velocity, "LuckPerms").is_err());
        assert_eq!(
            PluginId::parse_for(PluginPlatform::Velocity, "luckperms")
                .unwrap()
                .as_str(),
            "luckperms"
        );
        assert!(PluginId::parse_for(PluginPlatform::Fabric, "a").is_err());
        assert_eq!(
            PluginId::parse_for(PluginPlatform::Fabric, "fabric-api")
                .unwrap()
                .as_str(),
            "fabric-api"
        );
        assert!(PluginId::parse_for(PluginPlatform::NeoForge, "NeoForge").is_err());
        assert_eq!(
            PluginId::parse_for(PluginPlatform::BungeeCord, "BungeePlugin")
                .unwrap()
                .as_str(),
            "BungeePlugin"
        );
    }

    #[test]
    fn plugin_platforms_parse_case_insensitively_and_refuse_unknown_names() {
        assert_eq!(PluginPlatform::parse("Bukkit"), Ok(PluginPlatform::Bukkit));
        assert_eq!(
            PluginPlatform::parse("bungee"),
            Ok(PluginPlatform::BungeeCord)
        );
        assert_eq!(
            PluginPlatform::parse("paper"),
            Err(HostError::UnknownPluginPlatform)
        );
        assert_eq!(
            PluginPlatform::parse("velocity\n"),
            Err(HostError::ControlCharacter)
        );
    }

    #[test]
    fn a_claim_alone_never_becomes_a_qualification() {
        let target = host("paper", "1.21.1");
        let claim = HostClaim::Declared(target.clone());
        assert_eq!(
            assess_host_standing(&target, &claim, &HostQualification::Unqualified),
            HostStanding::ClaimedOnly
        );
        assert!(!HostStanding::ClaimedOnly.is_qualified());
        assert_eq!(
            assess_host_standing(
                &target,
                &HostClaim::Missing,
                &HostQualification::Unqualified
            ),
            HostStanding::Unclaimed
        );
        assert_eq!(
            assess_host_standing(
                &target,
                &HostClaim::Declared(host("velocity", "3.3.0")),
                &HostQualification::Unqualified
            ),
            HostStanding::Incompatible
        );
    }

    #[test]
    fn qualification_requires_the_exact_host_and_conflicts_override_stale_evidence() {
        let target = host("paper", "1.21.1");
        let exact = HostQualification::Qualified(target.clone());
        assert_eq!(
            assess_host_standing(&target, &HostClaim::Missing, &exact),
            HostStanding::Qualified
        );
        assert!(exact.is_qualified());
        assert!(exact.covers(&target));

        let nearby = host("paper", "1.21.0");
        assert!(!exact.covers(&nearby));
        assert_eq!(
            assess_host_standing(&nearby, &HostClaim::Missing, &exact),
            HostStanding::Unclaimed
        );
        assert_eq!(
            assess_host_standing(&nearby, &HostClaim::Declared(target.clone()), &exact),
            HostStanding::Incompatible
        );

        let contradictory = HostClaim::Declared(host("velocity", "3.3.0"));
        assert_eq!(
            assess_host_standing(&target, &contradictory, &exact),
            HostStanding::Incompatible
        );
    }
}
