//! Pure, immutable community-world source registry.
//!
//! The registry is the only authority for a provider host, its per-capability
//! permission state and its retention class. Adapters are constructed from a
//! [`SourceRecord`], so a host cannot be served without a record here.
//!
//! All values are compile-time descriptors. No capability is enabled by
//! holding a record: a capability is usable only when its grant is
//! [`SourceStatus::Qualified`], which requires the name of the live check that
//! exercised the recorded endpoint. This module performs no network,
//! filesystem, environment or clock work and imports no transport type.
//!
//! Changing a permission changes the record and its `checked` date in review.
//! A record never grants install, download or launch authority by itself.

use std::{error::Error, fmt};

/// A stable source identity: 1..=64 ASCII `[a-z0-9-]` bytes.
///
/// IDs are canonical identifiers. A display name is never an ID, and every
/// lookup is exact and case-sensitive.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct SourceId(&'static str);

impl SourceId {
    /// The maximum number of bytes in a source ID.
    pub const MAX_LEN: usize = 64;

    /// Builds a source ID, rejecting invalid input at compile time.
    ///
    /// # Panics
    ///
    /// Compile-time evaluation fails when the value is empty, longer than
    /// [`SourceId::MAX_LEN`] or outside ASCII `[a-z0-9-]`.
    pub const fn from_static(value: &'static str) -> Self {
        assert!(
            Self::is_valid(value),
            "source id must be 1..=64 ASCII [a-z0-9-]"
        );
        Self(value)
    }

    /// Builds a source ID only when the value is valid.
    pub fn try_from_static(value: &'static str) -> Result<Self, SourceIdError> {
        if Self::is_valid(value) {
            Ok(Self(value))
        } else {
            Err(SourceIdError)
        }
    }

    /// Reports whether `value` is a valid source ID.
    pub const fn is_valid(value: &str) -> bool {
        let bytes = value.as_bytes();
        let len = bytes.len();
        if len == 0 || len > Self::MAX_LEN {
            return false;
        }
        if bytes[0] == b'-' || bytes[len - 1] == b'-' {
            return false;
        }
        let mut index = 0;
        while index < len {
            let byte = bytes[index];
            let allowed =
                (byte >= b'a' && byte <= b'z') || (byte >= b'0' && byte <= b'9') || byte == b'-';
            if !allowed {
                return false;
            }
            index += 1;
        }
        true
    }

    /// Returns the canonical ID text.
    pub const fn as_str(&self) -> &'static str {
        self.0
    }
}

impl fmt::Display for SourceId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}

/// The typed reason a source ID was rejected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SourceIdError;

impl fmt::Display for SourceIdError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("source id must be 1..=64 ASCII [a-z0-9-]")
    }
}

impl Error for SourceIdError {}

/// One normalized capability a source may grant.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum Capability {
    /// Listing or searching the source.
    Search,
    /// Reading one exact detail record.
    Detail,
    /// Displaying source-hosted media under a bounded policy.
    Media,
    /// Serving a downloadable Java world archive.
    DownloadableJavaMap,
    /// Serving a hosted Java join address and client pack.
    HostedJavaJoin,
}

impl Capability {
    /// Every capability in canonical order.
    pub const ALL: [Capability; 5] = [
        Capability::Search,
        Capability::Detail,
        Capability::Media,
        Capability::DownloadableJavaMap,
        Capability::HostedJavaJoin,
    ];

    /// Returns the stable spelling used in tests and diagnostics.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Search => "search",
            Self::Detail => "detail",
            Self::Media => "media",
            Self::DownloadableJavaMap => "downloadable-java-map",
            Self::HostedJavaJoin => "hosted-java-join",
        }
    }

    /// Returns the credit roles a record must declare once this capability is
    /// qualified.
    ///
    /// Creator, pack and operator identities for an individual listing are
    /// resolved per item at runtime. These roles describe registry-level
    /// authority for the qualified capability.
    pub const fn required_credit_roles(self) -> &'static [CreditRole] {
        match self {
            Self::Search | Self::Detail | Self::Media => SOURCE_ROLE,
            Self::DownloadableJavaMap => MAP_ROLES,
            Self::HostedJavaJoin => OPERATOR_ROLE,
        }
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

const SOURCE_ROLE: &[CreditRole] = &[CreditRole::Source];
const MAP_ROLES: &[CreditRole] = &[CreditRole::Creator, CreditRole::Host];
const OPERATOR_ROLE: &[CreditRole] = &[CreditRole::Operator];

/// A typed reason a capability is not available.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum BlockReason {
    /// The provider terms restrict automated or systematic access.
    TermsProhibitAutomation,
    /// Written permission has not been recorded.
    NeedsWrittenPermission,
    /// A provider API key has not been authorized.
    NeedsApiKey,
    /// No documented interface is permitted for the capability.
    NoPermittedInterface,
    /// The content is Bedrock Edition only.
    BedrockOnly,
}

impl BlockReason {
    /// Returns the stable spelling used in tests and diagnostics.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TermsProhibitAutomation => "terms-prohibit-automation",
            Self::NeedsWrittenPermission => "needs-written-permission",
            Self::NeedsApiKey => "needs-api-key",
            Self::NoPermittedInterface => "no-permitted-interface",
            Self::BedrockOnly => "bedrock-only",
        }
    }
}

impl fmt::Display for BlockReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The permission state of one capability on one source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceStatus {
    /// Authorized, with a recorded live check.
    Qualified,
    /// Plausible but not authorized yet.
    Pending(BlockReason),
    /// Permanently unavailable for this use.
    Unsupported(BlockReason),
}

impl SourceStatus {
    /// Reports whether the capability may be enabled.
    pub const fn is_qualified(self) -> bool {
        matches!(self, Self::Qualified)
    }
}

/// One capability's grant on a source record.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CapabilityGrant {
    /// The granted capability.
    pub capability: Capability,
    /// The permission state.
    pub status: SourceStatus,
    /// The name of the test that performed one real request against the
    /// recorded endpoint. Present exactly when `status` is
    /// [`SourceStatus::Qualified`].
    pub live_check: Option<&'static str>,
}

/// A bounded media policy for a source whose media capability is not
/// [`SourceStatus::Unsupported`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MediaPolicy {
    /// Permitted `https` asset origins, without a path.
    pub origins: &'static [&'static str],
    /// Maximum number of media items shown for one listing.
    pub max_items: u8,
    /// Maximum decoded bytes for one media item.
    pub max_bytes: u64,
}

/// How long a source's data may be retained.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetentionClass {
    /// Kept only while the active view needs it.
    Transient,
    /// Kept only as the minimum authorized installation receipt.
    AuthorizedReceipt,
}

/// The retention classes for a source record.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Retention {
    /// Metadata retention.
    pub metadata: RetentionClass,
    /// Media retention.
    pub media: RetentionClass,
}

impl Retention {
    /// The default for every community source: no catalog or media cache.
    pub const TRANSIENT: Self = Self {
        metadata: RetentionClass::Transient,
        media: RetentionClass::Transient,
    };
}

/// The role a credited party holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum CreditRole {
    /// The author or team that made the content.
    Creator,
    /// The catalog or directory that supplies the listing.
    Source,
    /// The party that serves the archive or media bytes.
    Host,
    /// The party that operates a hosted destination.
    Operator,
}

/// One credited party for a source record.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Credit {
    /// The credited role.
    pub role: CreditRole,
    /// The display name of the credited party.
    pub name: &'static str,
    /// An optional `https` page for the credited party.
    pub url: Option<&'static str>,
}

/// One normalized field the record is permitted to serve.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum Field {
    /// The listing title.
    Title,
    /// The plain-text description.
    Description,
    /// The credited creator or team.
    Creator,
    /// The supplying source.
    Source,
    /// The offer kind (downloadable map, hosted destination, information).
    Kind,
    /// Game and content versions.
    Version,
    /// Loader, edition and runtime compatibility.
    Compatibility,
    /// Required and optional dependencies.
    Dependencies,
    /// The content license.
    License,
    /// The bounded media list.
    Media,
    /// The join address.
    Address,
    /// The archive download descriptor.
    Download,
}

/// The immutable permission record for one source.
#[derive(Debug)]
pub struct SourceRecord {
    /// The canonical ID.
    pub id: SourceId,
    /// The human-readable provider name.
    pub display_name: &'static str,
    /// The canonical `https` origin, without a path.
    pub canonical: &'static str,
    /// The canonical API or terms URL.
    pub docs: &'static str,
    /// The date the evidence was checked, as `YYYY-MM-DD`.
    pub checked: &'static str,
    /// Exactly one grant per [`Capability`].
    pub grants: &'static [CapabilityGrant],
    /// Permitted normalized fields; empty until a capability is qualified.
    pub fields: &'static [Field],
    /// Credited parties for the record's qualified capabilities.
    pub credits: &'static [Credit],
    /// The bounded media policy, present unless the media grant is
    /// unsupported.
    pub media: Option<MediaPolicy>,
    /// Retention classes for metadata and media.
    pub retention: Retention,
    /// How withdrawal of permission is observed.
    pub revocation: &'static str,
}

impl SourceRecord {
    /// Returns the grant for one capability.
    pub fn grant(&self, capability: Capability) -> Option<&CapabilityGrant> {
        self.grants
            .iter()
            .find(|grant| grant.capability == capability)
    }
}

/// The complete source registry.
#[derive(Clone, Copy, Debug)]
pub struct SourceRegistry;

impl SourceRegistry {
    /// Every source record.
    pub const ALL: &'static [SourceRecord] = &SOURCES;

    /// Looks up a record by exact, case-sensitive ID.
    pub fn get(id: &str) -> Option<&'static SourceRecord> {
        Self::ALL.iter().find(|record| record.id.as_str() == id)
    }

    /// Returns the grant for one capability on one record.
    pub fn grant(
        record: &'static SourceRecord,
        capability: Capability,
    ) -> Option<&'static CapabilityGrant> {
        record
            .grants
            .iter()
            .find(|grant| grant.capability == capability)
    }

    /// Iterates the records qualified for one capability.
    pub fn qualified(capability: Capability) -> impl Iterator<Item = &'static SourceRecord> {
        Self::ALL.iter().filter(move |record| {
            record
                .grants
                .iter()
                .any(|grant| grant.capability == capability && grant.status.is_qualified())
        })
    }
}

const fn grant_qualified(capability: Capability, live_check: &'static str) -> CapabilityGrant {
    CapabilityGrant {
        capability,
        status: SourceStatus::Qualified,
        live_check: Some(live_check),
    }
}

const fn grant_blocked(capability: Capability, status: SourceStatus) -> CapabilityGrant {
    CapabilityGrant {
        capability,
        status,
        live_check: None,
    }
}

const fn all_grants(status: SourceStatus) -> [CapabilityGrant; 5] {
    [
        grant_blocked(Capability::Search, status),
        grant_blocked(Capability::Detail, status),
        grant_blocked(Capability::Media, status),
        grant_blocked(Capability::DownloadableJavaMap, status),
        grant_blocked(Capability::HostedJavaJoin, status),
    ]
}

const GRANTS_PENDING_NO_INTERFACE: &[CapabilityGrant] =
    &all_grants(SourceStatus::Pending(BlockReason::NoPermittedInterface));
const GRANTS_PENDING_WRITTEN_PERMISSION: &[CapabilityGrant] =
    &all_grants(SourceStatus::Pending(BlockReason::NeedsWrittenPermission));
const GRANTS_PENDING_TERMS: &[CapabilityGrant] =
    &all_grants(SourceStatus::Pending(BlockReason::TermsProhibitAutomation));
const GRANTS_UNSUPPORTED_NO_INTERFACE: &[CapabilityGrant] =
    &all_grants(SourceStatus::Unsupported(BlockReason::NoPermittedInterface));
const GRANTS_UNSUPPORTED_BEDROCK_ONLY: &[CapabilityGrant] =
    &all_grants(SourceStatus::Unsupported(BlockReason::BedrockOnly));

const GRANTS_MODRINTH: &[CapabilityGrant] = &[
    grant_qualified(Capability::Search, "catalog.modrinth.search.live"),
    grant_blocked(
        Capability::Detail,
        SourceStatus::Pending(BlockReason::NoPermittedInterface),
    ),
    grant_blocked(
        Capability::Media,
        SourceStatus::Pending(BlockReason::NoPermittedInterface),
    ),
    grant_blocked(
        Capability::DownloadableJavaMap,
        SourceStatus::Unsupported(BlockReason::NoPermittedInterface),
    ),
    grant_blocked(
        Capability::HostedJavaJoin,
        SourceStatus::Pending(BlockReason::NoPermittedInterface),
    ),
];

const GRANTS_CURSEFORGE_WORLDS: &[CapabilityGrant] = &[
    grant_blocked(
        Capability::Search,
        SourceStatus::Pending(BlockReason::NeedsApiKey),
    ),
    grant_blocked(
        Capability::Detail,
        SourceStatus::Pending(BlockReason::NeedsApiKey),
    ),
    grant_blocked(
        Capability::Media,
        SourceStatus::Pending(BlockReason::NeedsApiKey),
    ),
    grant_blocked(
        Capability::DownloadableJavaMap,
        SourceStatus::Pending(BlockReason::NeedsApiKey),
    ),
    grant_blocked(
        Capability::HostedJavaJoin,
        SourceStatus::Unsupported(BlockReason::NoPermittedInterface),
    ),
];

const GRANTS_MINECRAFT_MP: &[CapabilityGrant] = &[
    grant_blocked(
        Capability::Search,
        SourceStatus::Pending(BlockReason::NeedsApiKey),
    ),
    grant_blocked(
        Capability::Detail,
        SourceStatus::Pending(BlockReason::NeedsApiKey),
    ),
    grant_blocked(
        Capability::Media,
        SourceStatus::Pending(BlockReason::NeedsApiKey),
    ),
    grant_blocked(
        Capability::DownloadableJavaMap,
        SourceStatus::Unsupported(BlockReason::NoPermittedInterface),
    ),
    grant_blocked(
        Capability::HostedJavaJoin,
        SourceStatus::Pending(BlockReason::NoPermittedInterface),
    ),
];

const GRANTS_ADDRESSLESS_DIRECTORY: &[CapabilityGrant] = &[
    grant_blocked(
        Capability::Search,
        SourceStatus::Pending(BlockReason::NoPermittedInterface),
    ),
    grant_blocked(
        Capability::Detail,
        SourceStatus::Pending(BlockReason::NoPermittedInterface),
    ),
    grant_blocked(
        Capability::Media,
        SourceStatus::Pending(BlockReason::NoPermittedInterface),
    ),
    grant_blocked(
        Capability::DownloadableJavaMap,
        SourceStatus::Unsupported(BlockReason::NoPermittedInterface),
    ),
    grant_blocked(
        Capability::HostedJavaJoin,
        SourceStatus::Unsupported(BlockReason::NoPermittedInterface),
    ),
];

const MODRINTH_FIELDS: &[Field] = &[
    Field::Title,
    Field::Description,
    Field::Creator,
    Field::Source,
    Field::Kind,
    Field::Version,
    Field::Compatibility,
    Field::Dependencies,
    Field::License,
];

const NO_FIELDS: &[Field] = &[];

const REVOCATION_LIVE: &str = "Re-run the recorded live check; remove the grant if the endpoint, \
     fields or terms change.";
const REVOCATION_TERMS: &str =
    "Re-check the provider's terms and API notice before each capability \
     release; remove the record on withdrawal.";
const REVOCATION_UNSUPPORTED: &str = "No interface is authorized; re-check only if the provider \
     publishes one.";

const CHECKED: &str = "2026-12-03";

/// The reviewed source records.
///
/// The list intentionally equals the rows of the provider table in
/// `docs/discovery/community-worlds.md`; a unit test compares the ID sets.
static SOURCES: [SourceRecord; 19] = [
    // Search is live; exact detail, address and pack fields are unverified.
    SourceRecord {
        id: SourceId::from_static("modrinth"),
        display_name: "Modrinth Server Projects",
        canonical: "https://modrinth.com",
        docs: "https://docs.modrinth.com/",
        checked: CHECKED,
        grants: GRANTS_MODRINTH,
        fields: MODRINTH_FIELDS,
        credits: &[Credit {
            role: CreditRole::Source,
            name: "Modrinth",
            url: Some("https://modrinth.com"),
        }],
        media: Some(MediaPolicy {
            origins: &["https://cdn.modrinth.com"],
            max_items: 8,
            max_bytes: 8_388_608,
        }),
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_LIVE,
    },
    // Terms restrict systematic extraction and embedding site data.
    SourceRecord {
        id: SourceId::from_static("planet-minecraft"),
        display_name: "Planet Minecraft",
        canonical: "https://www.planetminecraft.com",
        docs: "https://www.planetminecraft.com/terms_of_use/",
        checked: CHECKED,
        grants: GRANTS_PENDING_WRITTEN_PERMISSION,
        fields: NO_FIELDS,
        credits: &[Credit {
            role: CreditRole::Source,
            name: "Planet Minecraft",
            url: Some("https://www.planetminecraft.com"),
        }],
        media: Some(MediaPolicy {
            origins: &["https://www.planetminecraft.com"],
            max_items: 8,
            max_bytes: 8_388_608,
        }),
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_TERMS,
    },
    // Terms prohibit automated access and preserve creator-specific terms.
    SourceRecord {
        id: SourceId::from_static("minecraftmaps"),
        display_name: "MinecraftMaps.com",
        canonical: "https://www.minecraftmaps.com",
        docs: "https://www.minecraftmaps.com/terms",
        checked: CHECKED,
        grants: GRANTS_PENDING_TERMS,
        fields: NO_FIELDS,
        credits: &[Credit {
            role: CreditRole::Source,
            name: "MinecraftMaps.com",
            url: Some("https://www.minecraftmaps.com"),
        }],
        media: Some(MediaPolicy {
            origins: &["https://www.minecraftmaps.com"],
            max_items: 8,
            max_bytes: 8_388_608,
        }),
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_TERMS,
    },
    // Authorization, receipt fields and CDN rules are unresolved (CDESK-39).
    SourceRecord {
        id: SourceId::from_static("curseforge-worlds"),
        display_name: "CurseForge Worlds",
        canonical: "https://www.curseforge.com",
        docs: "https://docs.curseforge.com/rest-api/",
        checked: CHECKED,
        grants: GRANTS_CURSEFORGE_WORLDS,
        fields: NO_FIELDS,
        credits: &[Credit {
            role: CreditRole::Source,
            name: "CurseForge",
            url: Some("https://www.curseforge.com"),
        }],
        media: Some(MediaPolicy {
            origins: &["https://media.forgecdn.net"],
            max_items: 8,
            max_bytes: 8_388_608,
        }),
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_TERMS,
    },
    // Public directory with no documented read interface.
    SourceRecord {
        id: SourceId::from_static("findmcserver"),
        display_name: "FindMCServer",
        canonical: "https://findmcserver.com",
        docs: "https://findmcserver.com/faq",
        checked: CHECKED,
        grants: GRANTS_PENDING_NO_INTERFACE,
        fields: NO_FIELDS,
        credits: &[Credit {
            role: CreditRole::Source,
            name: "FindMCServer",
            url: Some("https://findmcserver.com"),
        }],
        media: Some(MediaPolicy {
            origins: &["https://findmcserver.com"],
            max_items: 4,
            max_bytes: 4_194_304,
        }),
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_TERMS,
    },
    // Owner-key API methods are not authorized.
    SourceRecord {
        id: SourceId::from_static("minecraft-mp"),
        display_name: "Minecraft-MP",
        canonical: "https://minecraft-mp.com",
        docs: "https://minecraft-mp.com/help/api/",
        checked: CHECKED,
        grants: GRANTS_MINECRAFT_MP,
        fields: NO_FIELDS,
        credits: &[Credit {
            role: CreditRole::Source,
            name: "Minecraft-MP",
            url: Some("https://minecraft-mp.com"),
        }],
        media: Some(MediaPolicy {
            origins: &["https://minecraft-mp.com"],
            max_items: 4,
            max_bytes: 4_194_304,
        }),
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_TERMS,
    },
    // Listings omit the join address.
    SourceRecord {
        id: SourceId::from_static("minecraftservers-org"),
        display_name: "MinecraftServers.org",
        canonical: "https://minecraftservers.org",
        docs: "https://minecraftservers.org/help",
        checked: CHECKED,
        grants: GRANTS_ADDRESSLESS_DIRECTORY,
        fields: NO_FIELDS,
        credits: &[Credit {
            role: CreditRole::Source,
            name: "MinecraftServers.org",
            url: Some("https://minecraftservers.org"),
        }],
        media: Some(MediaPolicy {
            origins: &["https://minecraftservers.org"],
            max_items: 4,
            max_bytes: 4_194_304,
        }),
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_TERMS,
    },
    // The documented server information excludes IP addresses.
    SourceRecord {
        id: SourceId::from_static("minecraft-servers-eu"),
        display_name: "minecraft-servers.eu",
        canonical: "https://minecraft-servers.eu",
        docs: "https://minecraft-servers.eu/api-docs",
        checked: CHECKED,
        grants: GRANTS_ADDRESSLESS_DIRECTORY,
        fields: NO_FIELDS,
        credits: &[Credit {
            role: CreditRole::Source,
            name: "minecraft-servers.eu",
            url: Some("https://minecraft-servers.eu"),
        }],
        media: Some(MediaPolicy {
            origins: &["https://minecraft-servers.eu"],
            max_items: 4,
            max_bytes: 4_194_304,
        }),
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_TERMS,
    },
    // A paginated directory API candidate without an approved grant.
    SourceRecord {
        id: SourceId::from_static("mc-monitor"),
        display_name: "MC Monitor",
        canonical: "https://www.mc-monitor.app",
        docs: "https://www.mc-monitor.app/developers",
        checked: CHECKED,
        grants: GRANTS_PENDING_NO_INTERFACE,
        fields: NO_FIELDS,
        credits: &[Credit {
            role: CreditRole::Source,
            name: "MC Monitor",
            url: Some("https://www.mc-monitor.app"),
        }],
        media: Some(MediaPolicy {
            origins: &["https://www.mc-monitor.app"],
            max_items: 4,
            max_bytes: 4_194_304,
        }),
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_TERMS,
    },
    // Specialist map archive; needs an approved API or opt-in feed.
    SourceRecord {
        id: SourceId::from_static("ctm-map-repository"),
        display_name: "CTM Map Repository",
        canonical: "https://www.ctmrepository.com",
        docs: "https://www.ctmrepository.com/",
        checked: CHECKED,
        grants: GRANTS_PENDING_WRITTEN_PERMISSION,
        fields: NO_FIELDS,
        credits: &[Credit {
            role: CreditRole::Source,
            name: "CTM Map Repository",
            url: Some("https://www.ctmrepository.com"),
        }],
        media: Some(MediaPolicy {
            origins: &["https://www.ctmrepository.com"],
            max_items: 8,
            max_bytes: 8_388_608,
        }),
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_TERMS,
    },
    // Forum listings; needs creator and host authority.
    SourceRecord {
        id: SourceId::from_static("minecraft-forum-maps"),
        display_name: "Minecraft Forum Maps",
        canonical: "https://www.minecraftforum.net",
        docs: "https://www.minecraftforum.net/forums/mapping-and-modding-java-edition/maps",
        checked: CHECKED,
        grants: GRANTS_PENDING_WRITTEN_PERMISSION,
        fields: NO_FIELDS,
        credits: &[Credit {
            role: CreditRole::Source,
            name: "Minecraft Forum",
            url: Some("https://www.minecraftforum.net"),
        }],
        media: Some(MediaPolicy {
            origins: &["https://www.minecraftforum.net"],
            max_items: 8,
            max_bytes: 8_388_608,
        }),
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_TERMS,
    },
    // Mixed-content catalog; needs an approved interface and item rights.
    SourceRecord {
        id: SourceId::from_static("moddb"),
        display_name: "ModDB",
        canonical: "https://www.moddb.com",
        docs: "https://www.moddb.com/games/minecraft/addons",
        checked: CHECKED,
        grants: GRANTS_PENDING_WRITTEN_PERMISSION,
        fields: NO_FIELDS,
        credits: &[Credit {
            role: CreditRole::Source,
            name: "ModDB",
            url: Some("https://www.moddb.com"),
        }],
        media: Some(MediaPolicy {
            origins: &["https://www.moddb.com"],
            max_items: 8,
            max_bytes: 8_388_608,
        }),
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_TERMS,
    },
    // Creator feed; media and file ownership are unresolved.
    SourceRecord {
        id: SourceId::from_static("hielke-maps"),
        display_name: "Hielke Maps",
        canonical: "https://hielkemaps.com",
        docs: "https://hielkemaps.com/",
        checked: CHECKED,
        grants: GRANTS_PENDING_WRITTEN_PERMISSION,
        fields: NO_FIELDS,
        credits: &[
            Credit {
                role: CreditRole::Creator,
                name: "Hielke",
                url: Some("https://hielkemaps.com"),
            },
            Credit {
                role: CreditRole::Source,
                name: "Hielke Maps",
                url: Some("https://hielkemaps.com"),
            },
        ],
        media: Some(MediaPolicy {
            origins: &["https://hielkemaps.com"],
            max_items: 8,
            max_bytes: 8_388_608,
        }),
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_TERMS,
    },
    // Creator-published maps; media and file ownership are unresolved.
    SourceRecord {
        id: SourceId::from_static("noxcrew"),
        display_name: "Noxcrew",
        canonical: "https://noxcrew.com",
        docs: "https://noxcrew.com/installing-terra-swoop-force",
        checked: CHECKED,
        grants: GRANTS_PENDING_WRITTEN_PERMISSION,
        fields: NO_FIELDS,
        credits: &[
            Credit {
                role: CreditRole::Creator,
                name: "Noxcrew",
                url: Some("https://noxcrew.com"),
            },
            Credit {
                role: CreditRole::Source,
                name: "Noxcrew",
                url: Some("https://noxcrew.com"),
            },
        ],
        media: Some(MediaPolicy {
            origins: &["https://noxcrew.com"],
            max_items: 8,
            max_bytes: 8_388_608,
        }),
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_TERMS,
    },
    // Creator-published Java classics; media and file ownership are unresolved.
    SourceRecord {
        id: SourceId::from_static("jigarbov-java-classics"),
        display_name: "Jigarbov Java Classics",
        canonical: "https://www.jigarbov.net",
        docs: "https://www.jigarbov.net/classic/",
        checked: CHECKED,
        grants: GRANTS_PENDING_WRITTEN_PERMISSION,
        fields: NO_FIELDS,
        credits: &[
            Credit {
                role: CreditRole::Creator,
                name: "Jigarbov",
                url: Some("https://www.jigarbov.net"),
            },
            Credit {
                role: CreditRole::Source,
                name: "Jigarbov Java Classics",
                url: Some("https://www.jigarbov.net"),
            },
        ],
        media: Some(MediaPolicy {
            origins: &["https://www.jigarbov.net"],
            max_items: 8,
            max_bytes: 8_388_608,
        }),
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_TERMS,
    },
    // Trials that direct players to the original download sites.
    SourceRecord {
        id: SourceId::from_static("stickypiston-trials"),
        display_name: "StickyPiston Trials",
        canonical: "https://trial.stickypiston.co",
        docs: "https://trial.stickypiston.co/mapmakers.html",
        checked: CHECKED,
        grants: GRANTS_PENDING_WRITTEN_PERMISSION,
        fields: NO_FIELDS,
        credits: &[Credit {
            role: CreditRole::Source,
            name: "StickyPiston",
            url: Some("https://trial.stickypiston.co"),
        }],
        media: Some(MediaPolicy {
            origins: &["https://trial.stickypiston.co"],
            max_items: 8,
            max_bytes: 8_388_608,
        }),
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_TERMS,
    },
    // Structure fragments, not complete Java saves.
    SourceRecord {
        id: SourceId::from_static("minecraft-schematics"),
        display_name: "Minecraft Schematics",
        canonical: "https://www.minecraft-schematics.com",
        docs: "https://www.minecraft-schematics.com/help/",
        checked: CHECKED,
        grants: GRANTS_UNSUPPORTED_NO_INTERFACE,
        fields: NO_FIELDS,
        credits: &[Credit {
            role: CreditRole::Source,
            name: "Minecraft Schematics",
            url: Some("https://www.minecraft-schematics.com"),
        }],
        media: None,
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_UNSUPPORTED,
    },
    // A Realms submission and subscription channel, not a Java world source.
    SourceRecord {
        id: SourceId::from_static("java-realms-atlas"),
        display_name: "Java Realms Atlas",
        canonical: "https://atlas.minecraft.net",
        docs: "https://atlas.minecraft.net/guidelines",
        checked: CHECKED,
        grants: GRANTS_UNSUPPORTED_NO_INTERFACE,
        fields: NO_FIELDS,
        credits: &[Credit {
            role: CreditRole::Source,
            name: "Java Realms Atlas",
            url: Some("https://atlas.minecraft.net"),
        }],
        media: None,
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_UNSUPPORTED,
    },
    // Bedrock Edition only; never mapped to Java Play, downloads or join.
    SourceRecord {
        id: SourceId::from_static("mcpedl"),
        display_name: "MCPEDL",
        canonical: "https://mcpedl.com",
        docs: "https://mcpedl.com/terms-of-use/",
        checked: CHECKED,
        grants: GRANTS_UNSUPPORTED_BEDROCK_ONLY,
        fields: NO_FIELDS,
        credits: &[Credit {
            role: CreditRole::Source,
            name: "MCPEDL",
            url: Some("https://mcpedl.com"),
        }],
        media: None,
        retention: Retention::TRANSIENT,
        revocation: REVOCATION_UNSUPPORTED,
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    const DOCS: &str = include_str!("../../../docs/discovery/community-worlds.md");

    fn is_https_origin(value: &str) -> bool {
        let Some(remainder) = value.strip_prefix("https://") else {
            return false;
        };
        !remainder.is_empty()
            && !remainder.contains(['/', '@', ':', '?', '#', ' '])
            && remainder == remainder.to_ascii_lowercase()
    }

    fn is_https_url(value: &str) -> bool {
        value.starts_with("https://")
            && value.len() > "https://".len()
            && !value.contains([' ', '\t', '\n', '\r'])
    }

    fn is_iso_date(value: &str) -> bool {
        let bytes = value.as_bytes();
        if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
            return false;
        }
        if !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
        {
            return false;
        }
        let month = value[5..7].parse::<u32>().expect("two ASCII digits");
        let day = value[8..10].parse::<u32>().expect("two ASCII digits");
        (1..=12).contains(&month) && (1..=31).contains(&day)
    }

    #[test]
    fn registry_has_nineteen_canonical_records() {
        assert_eq!(SourceRegistry::ALL.len(), 19);

        let mut ids = BTreeSet::new();
        for record in SourceRegistry::ALL {
            assert!(
                SourceId::is_valid(record.id.as_str()),
                "invalid id {}",
                record.id
            );
            assert!(ids.insert(record.id.as_str()), "duplicate id {}", record.id);
            assert!(!record.display_name.trim().is_empty());
        }
        assert_eq!(ids.len(), 19);
    }

    #[test]
    fn records_carry_valid_origin_docs_and_date() {
        for record in SourceRegistry::ALL {
            assert!(
                is_https_origin(record.canonical),
                "{} canonical must be one https origin",
                record.id
            );
            assert!(
                is_https_url(record.docs),
                "{} docs must be an https URL",
                record.id
            );
            assert!(
                is_iso_date(record.checked),
                "{} checked must be YYYY-MM-DD",
                record.id
            );
            assert!(!record.revocation.trim().is_empty());
        }
    }

    #[test]
    fn every_capability_has_exactly_one_grant() {
        for record in SourceRegistry::ALL {
            assert_eq!(record.grants.len(), Capability::ALL.len(), "{}", record.id);
            for capability in Capability::ALL {
                let matching = record
                    .grants
                    .iter()
                    .filter(|grant| grant.capability == capability)
                    .count();
                assert_eq!(matching, 1, "{} {} grant count", record.id, capability);
            }
        }
    }

    #[test]
    fn live_check_is_present_exactly_when_qualified() {
        for record in SourceRegistry::ALL {
            for grant in record.grants {
                match grant.status {
                    SourceStatus::Qualified => {
                        let live_check = grant
                            .live_check
                            .expect("qualified grant requires a live check");
                        assert!(!live_check.is_empty());
                        assert!(live_check.bytes().all(|byte| {
                            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
                        }));
                    }
                    SourceStatus::Pending(_) | SourceStatus::Unsupported(_) => assert!(
                        grant.live_check.is_none(),
                        "{} {} must not name a live check",
                        record.id,
                        grant.capability
                    ),
                }
            }
        }
    }

    #[test]
    fn credits_cover_qualified_capabilities() {
        for record in SourceRegistry::ALL {
            assert!(!record.credits.is_empty(), "{} has no credit", record.id);
            assert!(
                record
                    .credits
                    .iter()
                    .any(|credit| credit.role == CreditRole::Source),
                "{} must credit its source",
                record.id
            );
            for credit in record.credits {
                assert!(!credit.name.trim().is_empty());
                if let Some(url) = credit.url {
                    assert!(is_https_url(url), "{} credit url", record.id);
                }
            }
            for grant in record.grants {
                if !grant.status.is_qualified() {
                    continue;
                }
                for role in grant.capability.required_credit_roles() {
                    assert!(
                        record.credits.iter().any(|credit| credit.role == *role),
                        "{} lacks a {:?} credit for {}",
                        record.id,
                        role,
                        grant.capability
                    );
                }
            }
        }
    }

    #[test]
    fn media_policy_exists_unless_media_is_unsupported() {
        for record in SourceRegistry::ALL {
            let media = record
                .grant(Capability::Media)
                .expect("media grant is required");
            let unsupported = matches!(media.status, SourceStatus::Unsupported(_));
            assert_eq!(
                record.media.is_some(),
                !unsupported,
                "{} media policy",
                record.id
            );

            if let Some(policy) = record.media {
                assert!(!policy.origins.is_empty(), "{} origins", record.id);
                for origin in policy.origins {
                    assert!(
                        is_https_origin(origin),
                        "{} media origin {}",
                        record.id,
                        origin
                    );
                }
                assert!(policy.max_items > 0, "{} max_items", record.id);
                assert!(policy.max_bytes > 0, "{} max_bytes", record.id);
            }
        }
    }

    #[test]
    fn fields_are_unique_and_only_present_when_qualified() {
        for record in SourceRegistry::ALL {
            let mut seen = BTreeSet::new();
            for field in record.fields {
                assert!(seen.insert(*field), "{} duplicate field", record.id);
            }
            let any_qualified = record
                .grants
                .iter()
                .any(|grant| grant.status.is_qualified());
            assert_eq!(
                !record.fields.is_empty(),
                any_qualified,
                "{} permitted fields follow qualification",
                record.id
            );
        }
    }

    #[test]
    fn blocked_grants_are_absent_from_qualified() {
        for capability in Capability::ALL {
            for record in SourceRegistry::qualified(capability) {
                assert!(
                    SourceRegistry::grant(record, capability)
                        .expect("grant exists")
                        .status
                        .is_qualified(),
                    "{} unexpectedly qualified for {}",
                    record.id,
                    capability
                );
            }
            for record in SourceRegistry::ALL {
                let grant = record.grant(capability).expect("grant exists");
                if !grant.status.is_qualified() {
                    assert!(
                        !SourceRegistry::qualified(capability).any(|item| item.id == record.id),
                        "{} blocked for {} but listed as qualified",
                        record.id,
                        capability
                    );
                }
            }
        }

        let search: Vec<&str> = SourceRegistry::qualified(Capability::Search)
            .map(|record| record.id.as_str())
            .collect();
        assert_eq!(search, ["modrinth"]);
        assert_eq!(
            SourceRegistry::qualified(Capability::HostedJavaJoin).count(),
            0
        );
    }

    #[test]
    fn source_ids_are_bounded_and_lowercase() {
        for valid in ["a", "modrinth", "minecraft-servers-eu", "a-b9"] {
            assert!(SourceId::is_valid(valid), "{valid} must be valid");
        }
        let max = "a".repeat(SourceId::MAX_LEN);
        assert!(SourceId::is_valid(&max));

        let overlong = "a".repeat(SourceId::MAX_LEN + 1);
        for invalid in [
            "",
            "Modrinth",
            "modrinth_",
            "-modrinth",
            "modrinth-",
            "modrinth/",
            "caf\u{e9}",
            overlong.as_str(),
        ] {
            assert!(!SourceId::is_valid(invalid), "{invalid:?} must be rejected");
        }

        assert!(SourceId::try_from_static("modrinth").is_ok());
        assert!(SourceId::try_from_static("Modrinth").is_err());
        assert_eq!(
            SourceId::try_from_static("modrinth").unwrap().as_str(),
            "modrinth"
        );
    }

    #[test]
    fn registry_lookup_is_exact_and_case_sensitive() {
        assert!(SourceRegistry::get("modrinth").is_some());
        assert!(SourceRegistry::get("Modrinth").is_none());
        assert!(SourceRegistry::get("").is_none());
        assert!(SourceRegistry::get("unknown").is_none());
        assert!(SourceRegistry::get(&"a".repeat(SourceId::MAX_LEN + 1)).is_none());
    }

    #[test]
    fn no_registered_source_qualifies_for_downloadable_java_maps() {
        for record in SourceRegistry::ALL {
            let grant = record
                .grant(Capability::DownloadableJavaMap)
                .expect("every record declares the capability");
            assert!(
                !grant.status.is_qualified(),
                "{} would enable a live downloadable source",
                record.id
            );
        }
        assert_eq!(
            SourceRegistry::qualified(Capability::DownloadableJavaMap).count(),
            0
        );
    }

    #[test]
    fn blocking_facts_are_never_softened() {
        for id in ["planet-minecraft", "minecraftmaps"] {
            let record = SourceRegistry::get(id).expect("record exists");
            for capability in Capability::ALL {
                assert!(
                    !record.grant(capability).unwrap().status.is_qualified(),
                    "{id} must never qualify for {capability}"
                );
            }
        }

        let mcpedl = SourceRegistry::get("mcpedl").expect("record exists");
        for capability in [Capability::DownloadableJavaMap, Capability::HostedJavaJoin] {
            assert_eq!(
                mcpedl.grant(capability).unwrap().status,
                SourceStatus::Unsupported(BlockReason::BedrockOnly)
            );
        }

        for id in ["minecraftservers-org", "minecraft-servers-eu"] {
            let record = SourceRegistry::get(id).expect("record exists");
            assert_eq!(
                record.grant(Capability::HostedJavaJoin).unwrap().status,
                SourceStatus::Unsupported(BlockReason::NoPermittedInterface),
                "{id} listings omit the address"
            );
        }
    }

    #[test]
    fn documentation_table_lists_exactly_the_registry_ids() {
        let mut rows = None::<Vec<&str>>;
        for line in DOCS.lines() {
            let line = line.trim();
            if line.starts_with("| ID |") {
                rows = Some(Vec::new());
                continue;
            }
            let Some(rows) = rows.as_mut() else {
                continue;
            };
            if !line.starts_with('|') {
                break;
            }
            let first = line
                .trim_start_matches('|')
                .split('|')
                .next()
                .expect("first cell")
                .trim()
                .trim_matches('`');
            if first.chars().all(|character| character == '-') {
                continue;
            }
            rows.push(first);
        }

        let rows = rows.expect("provider table with an ID column");
        let documented: BTreeSet<&str> = rows.iter().copied().collect();
        assert_eq!(
            rows.len(),
            documented.len(),
            "duplicate ID in the docs table"
        );

        let registered: BTreeSet<&str> = SourceRegistry::ALL
            .iter()
            .map(|record| record.id.as_str())
            .collect();
        assert_eq!(documented, registered);
        assert_eq!(documented.len(), 19);
    }
}
