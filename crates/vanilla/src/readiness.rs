//! Pure readiness projection over the verified version catalog.
//!
//! The projection joins three caller-supplied signal groups: the verified catalog, reviewed
//! launch-corpus facts and runtime support facts. It performs no I/O and reads no host, corpus,
//! clock, path, provider, cache or environment state. It is advisory and listing-only: it is
//! not launch admission, not preparation and not a selection authority.

use crate::{CatalogSource, CatalogVersion, KnownGap, VersionCatalog};

/// One reviewed launch-corpus fact, copied out of the opaque corpus entry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReviewedVersion {
    pub id: &'static str,
    pub java_major: u16,
}

/// Caller-supplied runtime facts. No host read happens inside the projection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SupportFacts<'a> {
    /// A launch platform label such as `windows-x86_64`, or `None` when unknown.
    pub platform: Option<&'a str>,
    /// Java majors with a managed runtime on this host. The caller is the single source until
    /// `carbon-runtime` exposes one derived from its pin table.
    pub managed_java_majors: &'a [u16],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlatformQualification {
    Qualified,
    NotQualified,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JavaAccessibility {
    Managed(u16),
    Unmanaged(u16),
    Unknown,
}

/// Independent facts for one catalog version. No summary state and no blocker list are stored,
/// so the row cannot disagree with itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VersionReadiness<'a> {
    pub version: &'a CatalogVersion,
    pub source: CatalogSource,
    pub corpus: Option<ReviewedVersion>,
    pub java: JavaAccessibility,
    pub platform: PlatformQualification,
}

impl VersionReadiness<'_> {
    /// The existing kind policy, not a beta/alpha-only match.
    pub fn kind_preparation_supported(&self) -> bool {
        self.version.kind.preparation_supported()
    }

    /// Corpus membership only; never "admitted".
    pub fn corpus_listed(&self) -> bool {
        self.corpus.is_some()
    }

    pub fn platform_qualified(&self) -> bool {
        self.platform == PlatformQualification::Qualified
    }

    pub fn managed_java(&self) -> Option<u16> {
        match self.java {
            JavaAccessibility::Managed(major) => Some(major),
            JavaAccessibility::Unmanaged(_) | JavaAccessibility::Unknown => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadinessReport<'a> {
    pub versions: Vec<VersionReadiness<'a>>, // catalog order
    pub catalog_gaps: Vec<&'a KnownGap>,     // catalog order
    pub reviewed_not_listed: Vec<ReviewedVersion>, // corpus order, deduplicated
}

/// Join the catalog, reviewed corpus facts and support facts without touching the host.
pub fn readiness<'a>(
    catalog: &'a VersionCatalog,
    reviewed: &[ReviewedVersion],
    support: SupportFacts<'_>,
) -> ReadinessReport<'a> {
    let platform = platform_qualification(support.platform);
    let versions = catalog
        .versions
        .iter()
        .map(|version| {
            let corpus = reviewed
                .iter()
                .find(|entry| entry.id == version.id.as_str())
                .copied();
            let java = match corpus {
                None => JavaAccessibility::Unknown,
                Some(entry) if support.managed_java_majors.contains(&entry.java_major) => {
                    JavaAccessibility::Managed(entry.java_major)
                }
                Some(entry) => JavaAccessibility::Unmanaged(entry.java_major),
            };
            VersionReadiness {
                version,
                source: catalog.source,
                corpus,
                java,
                platform,
            }
        })
        .collect();
    let mut reviewed_not_listed: Vec<ReviewedVersion> = Vec::new();
    for entry in reviewed {
        if reviewed_not_listed
            .iter()
            .any(|listed| listed.id == entry.id)
        {
            continue;
        }
        if catalog.find(entry.id).is_none() {
            reviewed_not_listed.push(*entry);
        }
    }
    ReadinessReport {
        versions,
        catalog_gaps: catalog.known_gaps.iter().collect(),
        reviewed_not_listed,
    }
}

fn platform_qualification(label: Option<&str>) -> PlatformQualification {
    match label {
        None => PlatformQualification::Unknown,
        Some(label) if crate::game::launch_label_supported(label) => {
            PlatformQualification::Qualified
        }
        Some(_) => PlatformQualification::NotQualified,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GapReason, VersionKind};

    fn version(id: &str, kind: VersionKind) -> CatalogVersion {
        CatalogVersion {
            id: id.to_owned(),
            kind,
            url: format!(
                "https://piston-meta.mojang.com/v1/packages/{}/{id}.json",
                "a".repeat(40)
            ),
            sha1: "a".repeat(40),
            release_time: None,
            time: None,
        }
    }

    fn gap(id: &str, reason: GapReason) -> KnownGap {
        KnownGap {
            id: id.to_owned(),
            kind: None,
            reason,
            official_metadata_available: false,
        }
    }

    fn catalog_of(
        source: CatalogSource,
        versions: Vec<CatalogVersion>,
        known_gaps: Vec<KnownGap>,
    ) -> VersionCatalog {
        VersionCatalog {
            latest_release: None,
            latest_snapshot: None,
            versions,
            known_gaps,
            fetched_at: None,
            source,
        }
    }

    fn reviewed(id: &'static str, java_major: u16) -> ReviewedVersion {
        ReviewedVersion { id, java_major }
    }

    fn support<'a>(platform: Option<&'a str>, managed: &'a [u16]) -> SupportFacts<'a> {
        SupportFacts {
            platform,
            managed_java_majors: managed,
        }
    }

    fn appearances(report: &ReadinessReport<'_>, id: &str) -> usize {
        report
            .versions
            .iter()
            .filter(|row| row.corpus.is_some_and(|entry| entry.id == id))
            .count()
            + report
                .reviewed_not_listed
                .iter()
                .filter(|entry| entry.id == id)
                .count()
    }

    /// I1-I4, I6 and I8 over one input combination.
    fn check_invariants(
        catalog: &VersionCatalog,
        reviewed: &[ReviewedVersion],
        support: SupportFacts<'_>,
        report: &ReadinessReport<'_>,
    ) {
        // I1 Determinism.
        assert_eq!(report, &readiness(catalog, reviewed, support));

        // I2 Coverage.
        let row_ids: Vec<&str> = report
            .versions
            .iter()
            .map(|row| row.version.id.as_str())
            .collect();
        let catalog_ids: Vec<&str> = catalog
            .versions
            .iter()
            .map(|version| version.id.as_str())
            .collect();
        assert_eq!(row_ids, catalog_ids);
        for id in &catalog_ids {
            assert_eq!(row_ids.iter().filter(|seen| *seen == id).count(), 1);
        }

        // I3 Reviewed partition.
        let mut unique_ids: Vec<&str> = Vec::new();
        for entry in reviewed {
            if !unique_ids.contains(&entry.id) {
                unique_ids.push(entry.id);
            }
            assert!(appearances(report, entry.id) <= 1);
        }
        for id in unique_ids {
            assert_eq!(appearances(report, id), 1, "{id}");
        }
        for row in &report.versions {
            if let Some(entry) = row.corpus {
                assert!(reviewed.contains(&entry));
            }
        }
        for entry in &report.reviewed_not_listed {
            assert!(reviewed.contains(entry));
        }

        // I4 Soundness.
        let launch_labels = ["windows-x86_64", "linux-x86_64"];
        for row in &report.versions {
            if let Some(entry) = row.corpus {
                assert_eq!(entry.id, row.version.id);
                assert!(reviewed.contains(&entry));
            }
            match row.java {
                JavaAccessibility::Managed(major) => {
                    assert!(row.corpus.is_some_and(|entry| entry.java_major == major));
                    assert!(support.managed_java_majors.contains(&major));
                }
                JavaAccessibility::Unmanaged(major) => {
                    assert!(row.corpus.is_some_and(|entry| entry.java_major == major));
                    assert!(!support.managed_java_majors.contains(&major));
                }
                JavaAccessibility::Unknown => assert!(row.corpus.is_none()),
            }
            assert_eq!(row.java == JavaAccessibility::Unknown, row.corpus.is_none());
            let qualified = support
                .platform
                .is_some_and(|label| launch_labels.contains(&label));
            assert_eq!(row.platform == PlatformQualification::Qualified, qualified);
            assert_eq!(row.source, catalog.source);
        }

        // I6 Ordering.
        let reported_gaps: Vec<&str> = report
            .catalog_gaps
            .iter()
            .map(|gap| gap.id.as_str())
            .collect();
        let stored_gaps: Vec<&str> = catalog
            .known_gaps
            .iter()
            .map(|gap| gap.id.as_str())
            .collect();
        assert_eq!(reported_gaps, stored_gaps);
        let positions: Vec<usize> = report
            .reviewed_not_listed
            .iter()
            .map(|entry| {
                reviewed
                    .iter()
                    .position(|fact| fact == entry)
                    .expect("every reported fact is an input")
            })
            .collect();
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));

        // I8 No extras.
        for row in &report.versions {
            assert!(catalog
                .versions
                .iter()
                .any(|version| std::ptr::eq(version, row.version)));
        }
        for reported in &report.catalog_gaps {
            assert!(catalog
                .known_gaps
                .iter()
                .any(|stored| std::ptr::eq(stored, *reported)));
        }
    }

    #[test]
    fn matrix_invariants_hold_for_every_combination() {
        let catalogs = [
            catalog_of(CatalogSource::Fixture, vec![], vec![]),
            catalog_of(
                CatalogSource::Network,
                vec![version("release", VersionKind::Release)],
                vec![],
            ),
            catalog_of(
                CatalogSource::Fixture,
                vec![
                    version("snapshot", VersionKind::Snapshot),
                    version(
                        "experimental",
                        VersionKind::Unknown("experimental".to_owned()),
                    ),
                ],
                vec![gap("", GapReason::MissingMetadata)],
            ),
            catalog_of(
                CatalogSource::Network,
                vec![
                    version("beta", VersionKind::OldBeta),
                    version("alpha", VersionKind::OldAlpha),
                ],
                vec![gap("beta", GapReason::DuplicateId)],
            ),
        ];
        let reviewed_sets = vec![
            Vec::new(),
            vec![reviewed("release", 17)],
            vec![reviewed("snapshot", 21), reviewed("snapshot", 25)],
            vec![reviewed("absent", 17), reviewed("absent", 21)],
        ];
        let managed_sets = vec![Vec::new(), vec![17], vec![17, 21], vec![17, 25]];
        let platforms = [
            None,
            Some("windows-x86_64"),
            Some("linux-x86_64"),
            Some("macos-aarch64"),
        ];
        for catalog in &catalogs {
            for reviewed in &reviewed_sets {
                for managed in &managed_sets {
                    for platform in platforms {
                        let support = support(platform, managed);
                        let report = readiness(catalog, reviewed, support);
                        check_invariants(catalog, reviewed, support, &report);
                    }
                }
            }
        }
    }

    #[test]
    fn t1_empty_inputs_produce_an_empty_report() {
        let catalog = catalog_of(CatalogSource::Network, vec![], vec![]);
        let report = readiness(&catalog, &[], support(None, &[]));
        assert!(report.versions.is_empty());
        assert!(report.catalog_gaps.is_empty());
        assert!(report.reviewed_not_listed.is_empty());
    }

    #[test]
    fn t2_catalog_gaps_stay_a_separate_ordered_list() {
        let gaps = vec![
            gap("", GapReason::MissingMetadata),
            gap("duplicate", GapReason::DuplicateId),
            gap("pinned", GapReason::PinnedVersionMissing),
        ];
        let catalog = catalog_of(
            CatalogSource::Network,
            vec![version("listed", VersionKind::Release)],
            gaps,
        );
        let report = readiness(&catalog, &[], support(None, &[]));
        assert_eq!(report.versions.len(), 1);
        assert_eq!(report.catalog_gaps.len(), catalog.known_gaps.len());
        for (reported, stored) in report.catalog_gaps.iter().zip(&catalog.known_gaps) {
            assert!(std::ptr::eq(*reported, stored));
        }
        assert_eq!(
            report
                .catalog_gaps
                .iter()
                .filter(|gap| gap.reason == GapReason::PinnedVersionMissing)
                .count(),
            1
        );
    }

    #[test]
    fn t3_reviewed_not_listed_is_reported_without_a_gap() {
        let catalog = catalog_of(
            CatalogSource::Network,
            vec![version("listed", VersionKind::Release)],
            vec![],
        );
        let report = readiness(&catalog, &[reviewed("absent", 17)], support(None, &[]));
        assert!(report.versions.iter().all(|row| row.corpus.is_none()));
        assert_eq!(report.reviewed_not_listed, vec![reviewed("absent", 17)]);
        assert!(report.catalog_gaps.is_empty());
    }

    #[test]
    fn t4_reviewed_listed_joins_the_row_and_ignores_gaps() {
        let catalog = catalog_of(
            CatalogSource::Network,
            vec![version("shared", VersionKind::Snapshot)],
            vec![gap("shared", GapReason::PinnedVersionMissing)],
        );
        let report = readiness(&catalog, &[reviewed("shared", 21)], support(None, &[21]));
        assert_eq!(report.versions[0].corpus, Some(reviewed("shared", 21)));
        assert!(report.reviewed_not_listed.is_empty());
        assert_eq!(report.catalog_gaps.len(), 1);
        assert_eq!(
            report.catalog_gaps[0].reason,
            GapReason::PinnedVersionMissing
        );
    }

    #[test]
    fn t5_the_first_duplicate_reviewed_fact_wins() {
        let facts = [reviewed("dup", 17), reviewed("dup", 25)];
        let catalog = catalog_of(
            CatalogSource::Network,
            vec![version("dup", VersionKind::Release)],
            vec![],
        );
        let report = readiness(&catalog, &facts, support(None, &[17, 25]));
        assert_eq!(report.versions[0].corpus, Some(facts[0]));
        assert_eq!(report.versions[0].java, JavaAccessibility::Managed(17));

        let catalog = catalog_of(CatalogSource::Network, vec![], vec![]);
        let report = readiness(&catalog, &facts, support(None, &[]));
        assert_eq!(report.reviewed_not_listed, vec![facts[0]]);
    }

    #[test]
    fn t6_kind_vocabulary_follows_the_existing_policy() {
        let catalog = catalog_of(
            CatalogSource::Network,
            vec![
                version("release", VersionKind::Release),
                version("snapshot", VersionKind::Snapshot),
                version("beta", VersionKind::OldBeta),
                version("alpha", VersionKind::OldAlpha),
                version("unknown", VersionKind::Unknown("experimental".to_owned())),
            ],
            vec![],
        );
        let report = readiness(&catalog, &[], support(None, &[]));
        let supported: Vec<bool> = report
            .versions
            .iter()
            .map(VersionReadiness::kind_preparation_supported)
            .collect();
        assert_eq!(supported, vec![true, true, false, false, false]);
    }

    #[test]
    fn t7_fixture_source_is_copied_to_every_row() {
        let catalog = catalog_of(
            CatalogSource::Fixture,
            vec![
                version("one", VersionKind::Release),
                version("two", VersionKind::OldBeta),
            ],
            vec![],
        );
        let report = readiness(&catalog, &[], support(None, &[]));
        assert!(report
            .versions
            .iter()
            .all(|row| row.source == CatalogSource::Fixture));
    }

    #[test]
    fn t8_platform_states_distinguish_unknown_from_not_qualified() {
        let catalog = catalog_of(
            CatalogSource::Network,
            vec![version("one", VersionKind::Release)],
            vec![],
        );
        let states = [
            (None, PlatformQualification::Unknown),
            (Some("windows-x86_64"), PlatformQualification::Qualified),
            (Some("linux-x86_64"), PlatformQualification::Qualified),
            (Some("macos-aarch64"), PlatformQualification::NotQualified),
        ];
        for (label, expected) in states {
            let report = readiness(&catalog, &[], support(label, &[]));
            assert_eq!(report.versions[0].platform, expected, "{label:?}");
            assert_eq!(
                report.versions[0].platform_qualified(),
                expected == PlatformQualification::Qualified
            );
        }
    }

    #[test]
    fn t9_java_states_follow_the_managed_slice() {
        let catalog = catalog_of(
            CatalogSource::Network,
            vec![
                version("managed", VersionKind::Release),
                version("unmanaged", VersionKind::Release),
                version("unreviewed", VersionKind::Release),
            ],
            vec![],
        );
        let facts = [reviewed("managed", 17), reviewed("unmanaged", 21)];
        let report = readiness(&catalog, &facts, support(None, &[17]));
        assert_eq!(report.versions[0].java, JavaAccessibility::Managed(17));
        assert_eq!(report.versions[0].managed_java(), Some(17));
        assert_eq!(report.versions[1].java, JavaAccessibility::Unmanaged(21));
        assert_eq!(report.versions[1].managed_java(), None);
        assert_eq!(report.versions[2].java, JavaAccessibility::Unknown);
        assert_eq!(report.versions[2].managed_java(), None);
    }

    #[test]
    fn t10_one_input_group_changes_only_its_own_axis() {
        let catalog = catalog_of(
            CatalogSource::Network,
            vec![
                version("a", VersionKind::Release),
                version("b", VersionKind::Snapshot),
            ],
            vec![gap("b", GapReason::DuplicateId)],
        );
        let facts = [reviewed("a", 17), reviewed("b", 21)];
        let base = readiness(&catalog, &facts, support(Some("windows-x86_64"), &[17]));

        // Only managed majors change: only `java` may differ.
        let changed = readiness(&catalog, &facts, support(Some("windows-x86_64"), &[21]));
        assert_eq!(base.reviewed_not_listed, changed.reviewed_not_listed);
        assert_eq!(base.catalog_gaps, changed.catalog_gaps);
        for (before, after) in base.versions.iter().zip(&changed.versions) {
            assert!(std::ptr::eq(before.version, after.version));
            assert_eq!(before.source, after.source);
            assert_eq!(before.corpus, after.corpus);
            assert_eq!(before.platform, after.platform);
        }
        assert!(base
            .versions
            .iter()
            .zip(&changed.versions)
            .any(|(before, after)| before.java != after.java));

        // Only the platform label changes: only `platform` may differ.
        let changed = readiness(&catalog, &facts, support(Some("macos-aarch64"), &[17]));
        assert_eq!(base.reviewed_not_listed, changed.reviewed_not_listed);
        assert_eq!(base.catalog_gaps, changed.catalog_gaps);
        for (before, after) in base.versions.iter().zip(&changed.versions) {
            assert!(std::ptr::eq(before.version, after.version));
            assert_eq!(before.source, after.source);
            assert_eq!(before.corpus, after.corpus);
            assert_eq!(before.java, after.java);
        }
        assert!(base
            .versions
            .iter()
            .zip(&changed.versions)
            .any(|(before, after)| before.platform != after.platform));

        // Only the reviewed slice changes: rows and gaps keep their order.
        let changed = readiness(
            &catalog,
            &[reviewed("a", 17)],
            support(Some("windows-x86_64"), &[17]),
        );
        let before_ids: Vec<&str> = base
            .versions
            .iter()
            .map(|row| row.version.id.as_str())
            .collect();
        let after_ids: Vec<&str> = changed
            .versions
            .iter()
            .map(|row| row.version.id.as_str())
            .collect();
        assert_eq!(before_ids, after_ids);
        assert_eq!(base.catalog_gaps, changed.catalog_gaps);
    }

    #[test]
    fn t11_rows_borrow_the_catalog() {
        let catalog = catalog_of(
            CatalogSource::Network,
            vec![
                version("one", VersionKind::Release),
                version("two", VersionKind::Snapshot),
            ],
            vec![],
        );
        let report = readiness(&catalog, &[], support(None, &[]));
        assert_eq!(report.versions.len(), catalog.versions.len());
        for (row, stored) in report.versions.iter().zip(&catalog.versions) {
            assert!(std::ptr::eq(row.version, stored));
        }
    }

    #[test]
    fn t12_real_corpus_adapter() {
        let facts = crate::game::launch::reviewed_versions();
        let all: Vec<&str> = carbon_profiles::VanillaVersion::ALL
            .into_iter()
            .map(|version| version.id())
            .collect();
        assert_eq!(facts.len(), all.len());
        for id in &all {
            assert_eq!(
                facts.iter().filter(|fact| fact.id == *id).count(),
                1,
                "{id}"
            );
        }
        for fact in &facts {
            assert!([17u16, 21, 25].contains(&fact.java_major), "{}", fact.id);
        }

        let catalog = catalog_of(
            CatalogSource::Network,
            facts
                .iter()
                .map(|fact| version(fact.id, VersionKind::Release))
                .collect(),
            vec![],
        );
        let report = readiness(
            &catalog,
            &facts,
            support(Some("windows-x86_64"), &[17, 21, 25]),
        );
        assert!(report.versions.iter().all(|row| row.corpus.is_some()));
        assert!(report.reviewed_not_listed.is_empty());

        let catalog = catalog_of(
            CatalogSource::Fixture,
            vec![version("not-in-corpus", VersionKind::Release)],
            vec![],
        );
        let report = readiness(&catalog, &facts, support(None, &[]));
        assert_eq!(report.reviewed_not_listed, facts);
    }
}
