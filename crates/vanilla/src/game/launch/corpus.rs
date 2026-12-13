// SPDX-License-Identifier: MPL-2.0
use super::PlanError;
#[cfg(test)]
use crate::Pin;
use carbon_profiles::VanillaVersion;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CorpusEntry {
    pub version: VanillaVersion,
    sha256: String,
    /// Still-served earlier revisions of this entry's version document. Admission
    /// stays by exact SHA-256 only; the list carries no runtime preference.
    #[serde(default)]
    pub(super) legacy_revisions: Vec<LegacyRevision>,
    pub java_major: u16,
    #[cfg(test)]
    pub sha1: String,
    #[cfg(test)]
    pub url: String,
    #[cfg(test)]
    pub asset_index: String,
    #[cfg(test)]
    pub asset_index_sha1: String,
    #[cfg(test)]
    pub windows_classpath: usize,
    #[cfg(test)]
    pub linux_classpath: usize,
}

/// One earlier revision of an entry's version document. `sha1` and
/// `assetIndexSha1` are test-only testimony; release builds carry the exact
/// SHA-256 alone.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LegacyRevision {
    pub(super) sha256: String,
    #[cfg(test)]
    pub(super) sha1: String,
    #[cfg(test)]
    pub(super) asset_index_sha1: String,
}

static CORPUS: LazyLock<Result<Vec<CorpusEntry>, serde_json::Error>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../../fixtures/launch-corpus/vanilla.json"
    ))
});

pub(super) fn entries() -> Result<&'static [CorpusEntry], PlanError> {
    CORPUS.as_deref().map_err(|_| PlanError::UnreviewedManifest)
}

/// The single source of truth for manifest admission: the entry for `version`
/// plus the revision whose exact SHA-256 matches `raw`, if that is not the
/// canonical one. At most one legacy revision may match; any other digest fails
/// closed as unreviewed.
fn matched(
    version: VanillaVersion,
    raw: &[u8],
) -> Result<(&'static CorpusEntry, Option<&'static LegacyRevision>), PlanError> {
    let entry = entries()?
        .iter()
        .find(|entry| entry.version == version)
        .ok_or(PlanError::UnsupportedVersion)?;
    let digest = hex::encode(Sha256::digest(raw));
    if digest == entry.sha256 {
        return Ok((entry, None));
    }
    let mut revisions = entry
        .legacy_revisions
        .iter()
        .filter(|revision| revision.sha256 == digest);
    let matched = match (revisions.next(), revisions.next()) {
        (Some(revision), None) => revision,
        _ => return Err(PlanError::UnreviewedManifest),
    };
    Ok((entry, Some(matched)))
}

pub(super) fn reviewed(
    version: VanillaVersion,
    raw: &[u8],
) -> Result<&'static CorpusEntry, PlanError> {
    matched(version, raw).map(|(entry, _)| entry)
}

#[cfg(test)]
pub(super) fn matched_revision(
    version: VanillaVersion,
    raw: &[u8],
) -> Result<(&'static CorpusEntry, Option<&'static LegacyRevision>), PlanError> {
    matched(version, raw)
}

/// Fail-closed fixture invariants: unique version ids, distinct SHA-256 and
/// SHA-1 values within an entry, a legacy asset index that differs from the
/// canonical one, allowlisted legacy package URLs, and the exact per-version
/// legacy counts.
#[cfg(test)]
pub(super) fn validate_revisions(entries: &[CorpusEntry]) -> Result<(), String> {
    fn require_hex(value: &str, length: usize, what: &str) -> Result<(), String> {
        let valid = value.len() == length
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        if valid {
            Ok(())
        } else {
            Err(format!("{what} must be {length} lowercase hex characters"))
        }
    }

    fn all_distinct(values: &[&str], what: &str) -> Result<(), String> {
        for (index, value) in values.iter().enumerate() {
            if values[..index].contains(value) {
                return Err(format!("{what} values are not distinct within the entry"));
            }
        }
        Ok(())
    }

    let mut seen: Vec<VanillaVersion> = Vec::new();
    for entry in entries {
        if seen.contains(&entry.version) {
            return Err(format!("duplicate corpus entry for {}", entry.version.id()));
        }
        seen.push(entry.version);
        require_hex(&entry.sha256, 64, "canonical SHA-256")?;
        let mut sha256s = vec![entry.sha256.as_str()];
        let mut sha1s = vec![entry.sha1.as_str()];
        for revision in &entry.legacy_revisions {
            require_hex(&revision.sha256, 64, "legacy SHA-256")?;
            require_hex(&revision.asset_index_sha1, 40, "legacy asset-index SHA-1")?;
            if revision.asset_index_sha1 == entry.asset_index_sha1 {
                return Err(format!(
                    "{}: a legacy revision repeats the canonical asset-index SHA-1",
                    entry.version.id()
                ));
            }
            sha256s.push(revision.sha256.as_str());
            sha1s.push(revision.sha1.as_str());
        }
        all_distinct(&sha256s, "SHA-256")?;
        all_distinct(&sha1s, "SHA-1")?;
        for revision in &entry.legacy_revisions {
            let url = format!(
                "https://piston-meta.mojang.com/v1/packages/{}/{}.json",
                revision.sha1,
                entry.version.id()
            );
            let pin = Pin {
                id: entry.version.id().into(),
                kind: revision_kind(entry.version).into(),
                sha1: revision.sha1.clone(),
                url,
            };
            if !pin.valid_for(entry.version.id(), revision_kind(entry.version)) {
                return Err(format!(
                    "{}: the legacy revision URL is not an allowlisted package path",
                    entry.version.id()
                ));
            }
        }
    }
    for (version, expected) in [
        (VanillaVersion::Release26_3, 1),
        (VanillaVersion::Snapshot24w14a, 1),
        (VanillaVersion::Release1_21_1, 0),
        (VanillaVersion::Release1_20_4, 0),
        (VanillaVersion::Release1_20_1, 0),
    ] {
        let actual = entries
            .iter()
            .find(|entry| entry.version == version)
            .map(|entry| entry.legacy_revisions.len())
            .ok_or_else(|| format!("{} is missing from the corpus", version.id()))?;
        if actual != expected {
            return Err(format!(
                "{} lists {actual} legacy revisions, expected {expected}",
                version.id()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
fn revision_kind(version: VanillaVersion) -> &'static str {
    match version {
        VanillaVersion::Snapshot24w14a => "snapshot",
        VanillaVersion::Release26_3
        | VanillaVersion::Release1_21_1
        | VanillaVersion::Release1_20_4
        | VanillaVersion::Release1_20_1 => "release",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectable_versions_launch_corpus_readiness_is_explicit() {
        // CDESK-25: picker/selectable versions come from VanillaVersion::ALL, but launch admission
        // requires corpus::reviewed(). This test makes the agreement/gap explicit so adding a
        // selectable version cannot silently create a prepare-then-UnsupportedVersion path.
        //
        // Reviewed today (launch admission allowed after manifest hash match): every selectable
        // version (26.3, 24w14a, 1.21.1, 1.20.4, 1.20.1).
        // Do not remove versions; extend the reviewed corpus with pinned evidence before moving an
        // id from the unreviewed list to the reviewed list.
        let reviewed: Vec<_> = VanillaVersion::ALL
            .into_iter()
            .filter(|version| {
                entries()
                    .unwrap()
                    .iter()
                    .any(|entry| entry.version == *version)
            })
            .map(|version| version.id())
            .collect();
        let unreviewed: Vec<_> = VanillaVersion::ALL
            .into_iter()
            .filter(|version| {
                !entries()
                    .unwrap()
                    .iter()
                    .any(|entry| entry.version == *version)
            })
            .map(|version| version.id())
            .collect();
        assert_eq!(
            reviewed,
            vec!["26.3", "1.21.1", "1.20.4", "1.20.1", "24w14a"]
        );
        assert!(unreviewed.is_empty());
    }

    #[test]
    fn unverified_manifest_bytes_fail_closed_as_unreviewed() {
        assert_eq!(
            reviewed(VanillaVersion::Release1_20_1, b"{}").err(),
            Some(PlanError::UnreviewedManifest)
        );
    }

    #[test]
    fn corpus_entries_are_known_selectable_versions() {
        // Defense in depth: corpus entries should correspond to selectable versions so review
        // coverage and picker state cannot drift silently.
        for entry in entries().unwrap() {
            assert!(
                VanillaVersion::ALL.contains(&entry.version),
                "corpus entry {} is not a selectable VanillaVersion",
                entry.version.id()
            );
        }
    }
}
