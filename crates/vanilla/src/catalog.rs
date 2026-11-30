//! Typed, cached, offline-readable Mojang `version_manifest_v2` catalog.
//!
//! The catalog enumerates every advertised version for display and selection. It shares the
//! approved HTTPS source, the pin validation and the atomic metadata cache with preparation, but
//! it does not change preparation: `prepare` keeps its own single-entry manifest read.
use super::{cache, provider, valid_digest, Pin, LIST_HOST, LIST_LIMIT, LIST_PATH};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

/// Synthetic manifest bundled for offline and CI use. It is never a copy of Mojang's document.
const FIXTURE: &str = include_str!("../tests/resources/version_manifest_v2.fixture.json");
const META_LIMIT: u64 = 4096;

/// The manifest's advertised category. Unrecognised categories are retained verbatim.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VersionKind {
    Release,
    Snapshot,
    OldBeta,
    OldAlpha,
    Unknown(String),
}

impl VersionKind {
    pub fn parse(raw: &str) -> Self {
        match raw {
            "release" => Self::Release,
            "snapshot" => Self::Snapshot,
            "old_beta" => Self::OldBeta,
            "old_alpha" => Self::OldAlpha,
            _ => Self::Unknown(raw.to_owned()),
        }
    }

    /// Private game-file preparation supports modern release and snapshot layouts only.
    pub fn preparation_supported(&self) -> bool {
        matches!(self, Self::Release | Self::Snapshot)
    }
}

/// Where the returned catalog came from. A fixture entry is not installable metadata.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CatalogSource {
    Network,
    Cache,
    Fixture,
}

/// One manifest entry that passed the same identity, digest and source checks as a version pin.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogVersion {
    pub id: String,
    pub kind: VersionKind,
    pub url: String,
    pub sha1: String,
    pub release_time: Option<String>,
    pub time: Option<String>,
}

/// Machine-readable reason an advertised or pinned version is not selectable.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GapReason {
    /// The entry omitted an id, type, URL or digest.
    MissingMetadata,
    /// The digest is not 40 lowercase hexadecimal characters.
    InvalidDigest,
    /// The URL is not the exact approved HTTPS source and metadata path.
    UnapprovedSource,
    /// More than one manifest entry used the same version id.
    DuplicateId,
    /// A profile pins a version this catalog does not list.
    PinnedVersionMissing,
}

/// A version that is recorded but cannot be offered as a verified selection.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownGap {
    pub id: String,
    pub kind: Option<VersionKind>,
    pub reason: GapReason,
    /// Whether the manifest advertised a metadata URL and digest for this id, valid or not.
    pub official_metadata_available: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionCatalog {
    pub latest_release: Option<String>,
    pub latest_snapshot: Option<String>,
    pub versions: Vec<CatalogVersion>,
    pub known_gaps: Vec<KnownGap>,
    /// RFC-3339 UTC instant the network document was accepted.
    pub fetched_at: Option<String>,
    pub source: CatalogSource,
}

impl VersionCatalog {
    pub fn find(&self, id: &str) -> Option<&CatalogVersion> {
        self.versions.iter().find(|version| version.id == id)
    }

    /// Record a profile pin this catalog cannot offer. Returns whether a gap was added.
    pub fn record_missing_pin(&mut self, id: &str) -> bool {
        if id.is_empty()
            || self.find(id).is_some()
            || self.known_gaps.iter().any(|gap| gap.id == id)
        {
            return false;
        }
        self.known_gaps.push(KnownGap {
            id: id.to_owned(),
            kind: None,
            reason: GapReason::PinnedVersionMissing,
            official_metadata_available: false,
        });
        true
    }
}

#[derive(Deserialize)]
struct Manifest {
    latest: Latest,
    versions: Vec<Entry>,
}

#[derive(Deserialize)]
struct Latest {
    release: Option<String>,
    snapshot: Option<String>,
}

#[derive(Deserialize)]
struct Entry {
    id: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    url: Option<String>,
    sha1: Option<String>,
    #[serde(rename = "releaseTime")]
    release_time: Option<String>,
    time: Option<String>,
}

fn present(field: &Option<String>) -> Option<String> {
    field.clone().filter(|text| !text.is_empty())
}

impl Entry {
    fn pin(&self) -> Option<Pin> {
        Some(Pin {
            id: present(&self.id)?,
            kind: present(&self.kind)?,
            url: present(&self.url)?,
            sha1: present(&self.sha1)?,
        })
    }

    fn version_kind(&self) -> Option<VersionKind> {
        self.kind
            .as_deref()
            .filter(|kind| !kind.is_empty())
            .map(VersionKind::parse)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CatalogMeta {
    sha256: String,
    fetched_at: Option<String>,
    source: CatalogSource,
    bytes: u64,
}

fn parse(
    raw: &[u8],
    source: CatalogSource,
    fetched_at: Option<String>,
) -> Result<VersionCatalog, String> {
    let Manifest { latest, versions } = serde_json::from_slice(raw)
        .map_err(|_| "Could not read Mojang's version list. Retry the version catalog later.")?;

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in &versions {
        if let Some(id) = entry.id.as_deref().filter(|id| !id.is_empty()) {
            *counts.entry(id).or_default() += 1;
        }
    }
    // Every entry for a repeated id is rejected, matching preparation's duplicate refusal.
    let duplicates: BTreeSet<&str> = counts
        .iter()
        .filter(|(_, count)| **count > 1)
        .map(|(id, _)| *id)
        .collect();

    let mut known_gaps: Vec<KnownGap> = duplicates
        .iter()
        .map(|id| {
            let entry = versions
                .iter()
                .find(|entry| entry.id.as_deref() == Some(*id));
            KnownGap {
                id: (*id).to_owned(),
                kind: entry.and_then(Entry::version_kind),
                reason: GapReason::DuplicateId,
                official_metadata_available: entry.and_then(Entry::pin).is_some(),
            }
        })
        .collect();

    let mut accepted: Vec<(usize, CatalogVersion)> = Vec::with_capacity(versions.len());
    for (order, entry) in versions.iter().enumerate() {
        let kind = entry.version_kind();
        let gap = |reason: GapReason| KnownGap {
            id: entry.id.clone().unwrap_or_default(),
            kind: kind.clone(),
            reason,
            official_metadata_available: entry.pin().is_some(),
        };
        let Some(pin) = entry.pin() else {
            known_gaps.push(gap(GapReason::MissingMetadata));
            continue;
        };
        if duplicates.contains(pin.id.as_str()) {
            continue;
        }
        if !valid_digest(&pin.sha1) {
            known_gaps.push(gap(GapReason::InvalidDigest));
            continue;
        }
        if !pin.valid() {
            known_gaps.push(gap(GapReason::UnapprovedSource));
            continue;
        }
        accepted.push((
            order,
            CatalogVersion {
                id: pin.id,
                kind: VersionKind::parse(&pin.kind),
                url: pin.url,
                sha1: pin.sha1,
                release_time: entry.release_time.clone(),
                time: entry.time.clone(),
            },
        ));
    }

    // Newest first. Entries the manifest does not date keep manifest order after the dated ones.
    accepted.sort_by(
        |(a_order, a), (b_order, b)| match (&a.release_time, &b.release_time) {
            (Some(a_time), Some(b_time)) => b_time.cmp(a_time).then(a_order.cmp(b_order)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => a_order.cmp(b_order),
        },
    );

    Ok(VersionCatalog {
        latest_release: latest.release,
        latest_snapshot: latest.snapshot,
        versions: accepted.into_iter().map(|(_, version)| version).collect(),
        known_gaps,
        fetched_at,
        source,
    })
}

fn cached(store: &cache::Cache) -> Option<VersionCatalog> {
    let (body, sidecar) = store.catalog().ok()?;
    let sidecar: CatalogMeta =
        serde_json::from_slice(&cache::read(&sidecar, META_LIMIT).ok()??).ok()?;
    // Only a network-accepted record is trusted; a fixture or edited record is ignored.
    if sidecar.source != CatalogSource::Network {
        return None;
    }
    let raw = cache::read(&body, LIST_LIMIT).ok()??;
    if sidecar.bytes != raw.len() as u64 || sidecar.sha256 != hex::encode(Sha256::digest(&raw)) {
        return None;
    }
    parse(&raw, CatalogSource::Cache, sidecar.fetched_at).ok()
}

fn publish(store: &cache::Cache, raw: &[u8], fetched_at: &Option<String>) -> Result<(), String> {
    let (body, sidecar) = store.catalog()?;
    let meta = CatalogMeta {
        sha256: hex::encode(Sha256::digest(raw)),
        fetched_at: fetched_at.clone(),
        source: CatalogSource::Network,
        bytes: raw.len() as u64,
    };
    let meta =
        serde_json::to_vec(&meta).map_err(|_| "Could not encode the version catalog record.")?;
    // The body is published first: an interrupted write leaves a digest mismatch that is ignored.
    cache::publish(&body, raw)?;
    cache::publish(&sidecar, &meta)
}

fn timestamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    rfc3339(seconds)
}

fn rfc3339(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    let (year, month, day) = civil_date(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

/// Howard Hinnant's `civil_from_days`, applied to a non-negative day count.
fn civil_date(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// Read the complete version catalog from verified local data, the approved listing or the
/// bundled synthetic fixture. No other host is contacted.
pub fn version_catalog(
    root: &Path,
    offline: bool,
    mut fetch: impl FnMut(&str, &str, u64) -> Result<Vec<u8>, String>,
) -> Result<VersionCatalog, String> {
    let store = cache::Cache::open(root)?;
    if let Some(catalog) = cached(&store) {
        return Ok(catalog);
    }
    if !offline {
        let raw = fetch(
            &format!("https://{LIST_HOST}{LIST_PATH}"),
            LIST_PATH,
            LIST_LIMIT,
        )?;
        if raw.len() as u64 > LIST_LIMIT {
            return Err("Mojang's version list exceeds the supported size.".into());
        }
        let fetched_at = Some(timestamp());
        let catalog = parse(&raw, CatalogSource::Network, fetched_at.clone())?;
        // The catalog is display data: a failed write keeps the previous catalog and never
        // withholds the list that was just verified.
        let _ = publish(&store, &raw, &fetched_at);
        return Ok(catalog);
    }
    parse(FIXTURE.as_bytes(), CatalogSource::Fixture, None).map_err(|_| {
        "The Minecraft version catalog is unavailable offline. Connect once to fetch it, then retry offline."
            .into()
    })
}

/// Read the version catalog, contacting the approved listing only while online.
pub fn catalog(root: &Path, offline: bool) -> Result<VersionCatalog, String> {
    version_catalog(root, offline, provider::fetch)
}

#[cfg(test)]
mod tests;
