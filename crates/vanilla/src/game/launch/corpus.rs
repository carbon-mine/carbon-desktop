// SPDX-License-Identifier: MPL-2.0
use super::PlanError;
use carbon_profiles::VanillaVersion;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CorpusEntry {
    pub version: VanillaVersion,
    sha256: String,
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

static CORPUS: LazyLock<Result<Vec<CorpusEntry>, serde_json::Error>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../../fixtures/launch-corpus/vanilla.json"
    ))
});

pub(super) fn entries() -> Result<&'static [CorpusEntry], PlanError> {
    CORPUS.as_deref().map_err(|_| PlanError::UnreviewedManifest)
}

pub(super) fn reviewed(
    version: VanillaVersion,
    raw: &[u8],
) -> Result<&'static CorpusEntry, PlanError> {
    let entry = entries()?
        .iter()
        .find(|entry| entry.version == version)
        .ok_or(PlanError::UnsupportedVersion)?;
    if hex::encode(Sha256::digest(raw)) != entry.sha256 {
        return Err(PlanError::UnreviewedManifest);
    }
    Ok(entry)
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
        // Reviewed today (launch admission allowed after manifest hash match): 26.3, 24w14a,
        // 1.21.1, 1.20.4. Selectable but NOT yet corpus-reviewed (would fail at launch admission):
        // 1.20.1.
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
        assert_eq!(reviewed, vec!["26.3", "1.21.1", "1.20.4", "24w14a"]);
        assert_eq!(unreviewed, vec!["1.20.1"]);
    }

    #[test]
    fn unreviewed_version_fails_closed_as_unsupported() {
        assert_eq!(
            reviewed(VanillaVersion::Release1_20_1, b"{}").err(),
            Some(PlanError::UnsupportedVersion)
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
