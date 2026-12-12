//! Pure source-rights assessment for community world acquisition.
//!
//! This module maps one typed provider offer to the reviewed source registry
//! and reports whether its declared file origin is an approved acquisition
//! source. It models the typed reason an acquisition is blocked; it performs no
//! network, filesystem or process work and grants no download, install, launch
//! or Play authority.
//!
//! Provider-to-source bindings are reviewed data. The production table is empty
//! until a binding has provider evidence and a qualified registry record, so
//! every real offer is blocked today. Nothing here prevents an acquisition
//! until a consuming flow is wired to the assessment.

use crate::community_worlds::{
    CommunityWorldOffer, CommunityWorldOfferKind, Generation, OfferId, ProviderId,
};
use crate::sources::{Capability, SourceId, SourceRecord, SourceRegistry, SourceStatus};
use carbon_compat::FileOrigin;

/// The outcome of assessing one offer for acquisition.
///
/// [`Self::Eligible`] is a source-rights decision only. It carries no download
/// URL, digest, length, instance name or acquisition handle and grants no
/// authority by itself.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AcquisitionEligibility {
    /// The offer may not be acquired, with the typed reason.
    Blocked(AcquisitionBlock),
    /// The offer's source rights are satisfied for this snapshot.
    Eligible {
        /// The exact offer identity that was assessed.
        offer_id: OfferId,
        /// The reviewed source that supplies the offer.
        source: SourceId,
        /// The discovery generation the assessment was made for.
        generation: Generation,
        /// The exact declared file origin that was assessed.
        file_origin: FileOrigin,
    },
}

impl AcquisitionEligibility {
    /// Whether this assessment still applies to the offer and generation.
    ///
    /// True only for the same offer identity, the same generation and the
    /// offer's current exact file origin. A later snapshot, a changed origin or
    /// any other offer is stale. A blocked assessment never applies.
    pub fn applies_to(&self, offer: &CommunityWorldOffer, generation: Generation) -> bool {
        let Self::Eligible {
            offer_id,
            generation: assessed,
            file_origin,
            ..
        } = self
        else {
            return false;
        };
        if offer.id() != offer_id || generation != *assessed {
            return false;
        }
        match offer.kind() {
            CommunityWorldOfferKind::DownloadableJavaMap { origin } => origin == file_origin,
            CommunityWorldOfferKind::HostedJavaDestination { .. }
            | CommunityWorldOfferKind::InformationOnly => false,
        }
    }
}

/// The typed reason an offer may not be acquired.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AcquisitionBlock {
    /// The registry grant is pending or unsupported; the exact status is kept.
    /// Never carries [`SourceStatus::Qualified`].
    Source(SourceStatus),
    /// The registry record or its download grant is absent (registry defect).
    MissingGrant,
    /// No reviewed provider-to-source binding exists.
    UnmappedProvider,
    /// A hosted destination is not an acquisition.
    HostedDestination,
    /// Information-only metadata is not an acquisition.
    InformationOnly,
    /// The declared origin does not pass the HTTPS acquisition policy.
    FileOriginNotHttps,
    /// The declared origin is not the source's canonical origin.
    FileOriginUnmodelled,
}

/// Reviewed provider-to-source bindings.
///
/// A binding is added only when the provider has an adapter and the source
/// record grants the capability. The table is intentionally empty: no live
/// downloadable source is enabled for community worlds today.
const PROVIDER_SOURCES: &[(&str, SourceId)] = &[];

fn source_for(provider: &ProviderId) -> Option<SourceId> {
    PROVIDER_SOURCES
        .iter()
        .find_map(|(key, source)| (*key == provider.as_str()).then_some(*source))
}

/// Assess one offer against the reviewed source registry.
///
/// The offer is classified first, then bound to a source, then checked for a
/// qualified download grant and an approved exact HTTPS origin. The result is a
/// descriptor decision; it does not start or authorize an acquisition.
pub fn acquisition_eligibility(
    offer: &CommunityWorldOffer,
    generation: Generation,
) -> AcquisitionEligibility {
    evaluate(offer, generation, source_for, SourceRegistry::get)
}

fn evaluate(
    offer: &CommunityWorldOffer,
    generation: Generation,
    source_for: impl Fn(&ProviderId) -> Option<SourceId>,
    lookup: impl Fn(&str) -> Option<&'static SourceRecord>,
) -> AcquisitionEligibility {
    let origin = match offer.kind() {
        CommunityWorldOfferKind::DownloadableJavaMap { origin } => origin,
        CommunityWorldOfferKind::HostedJavaDestination { .. } => {
            return AcquisitionEligibility::Blocked(AcquisitionBlock::HostedDestination)
        }
        CommunityWorldOfferKind::InformationOnly => {
            return AcquisitionEligibility::Blocked(AcquisitionBlock::InformationOnly)
        }
    };

    let Some(source) = source_for(offer.id().provider()) else {
        return AcquisitionEligibility::Blocked(AcquisitionBlock::UnmappedProvider);
    };
    let Some(record) = lookup(source.as_str()) else {
        return AcquisitionEligibility::Blocked(AcquisitionBlock::MissingGrant);
    };
    let Some(grant) = record.grant(Capability::DownloadableJavaMap) else {
        return AcquisitionEligibility::Blocked(AcquisitionBlock::MissingGrant);
    };
    if !grant.status.is_qualified() {
        return AcquisitionEligibility::Blocked(AcquisitionBlock::Source(grant.status));
    }
    if !origin.is_https() {
        return AcquisitionEligibility::Blocked(AcquisitionBlock::FileOriginNotHttps);
    }
    if !origin.matches_origin(record.canonical) {
        return AcquisitionEligibility::Blocked(AcquisitionBlock::FileOriginUnmodelled);
    }

    AcquisitionEligibility::Eligible {
        offer_id: offer.id().clone(),
        source,
        generation,
        file_origin: origin.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::community_worlds::{merge_provider_pages, ItemId, ProviderOffer, ProviderPage};
    use crate::sources::{BlockReason, CapabilityGrant, Retention};
    use std::collections::BTreeSet;

    const CANONICAL: &str = "https://synthetic.example.invalid";
    const ORIGIN: &str = "https://synthetic.example.invalid/maps/forest.zip";
    const GENERATION: Generation = Generation::new(7);

    const fn grant(status: SourceStatus) -> CapabilityGrant {
        CapabilityGrant {
            capability: Capability::DownloadableJavaMap,
            status,
            live_check: None,
        }
    }

    const QUALIFIED_GRANTS: &[CapabilityGrant] = &[grant(SourceStatus::Qualified)];
    const PENDING_GRANTS: &[CapabilityGrant] = &[grant(SourceStatus::Pending(
        BlockReason::NeedsWrittenPermission,
    ))];
    const UNSUPPORTED_GRANTS: &[CapabilityGrant] =
        &[grant(SourceStatus::Unsupported(BlockReason::BedrockOnly))];
    const NO_DOWNLOAD_GRANTS: &[CapabilityGrant] = &[CapabilityGrant {
        capability: Capability::Search,
        status: SourceStatus::Pending(BlockReason::NoPermittedInterface),
        live_check: None,
    }];

    const fn record(canonical: &'static str, grants: &'static [CapabilityGrant]) -> SourceRecord {
        SourceRecord {
            id: SourceId::from_static("synthetic"),
            display_name: "Synthetic Worlds",
            canonical,
            docs: "https://synthetic.example.invalid/docs",
            checked: "2026-12-13",
            grants,
            fields: &[],
            credits: &[],
            media: None,
            retention: Retention::TRANSIENT,
            revocation: "test record",
        }
    }

    // Synthetic registry evidence for the assessment tests. These records are
    // not in the source registry and authorize nothing.
    static QUALIFIED_RECORD: SourceRecord = record(CANONICAL, QUALIFIED_GRANTS);
    static PENDING_RECORD: SourceRecord = record(CANONICAL, PENDING_GRANTS);
    static UNSUPPORTED_RECORD: SourceRecord = record(CANONICAL, UNSUPPORTED_GRANTS);
    static NO_DOWNLOAD_RECORD: SourceRecord = record(CANONICAL, NO_DOWNLOAD_GRANTS);
    static DEFAULT_PORT_RECORD: SourceRecord =
        record("https://synthetic.example.invalid:443", QUALIFIED_GRANTS);
    static NON_DEFAULT_PORT_RECORD: SourceRecord =
        record("https://synthetic.example.invalid:8443", QUALIFIED_GRANTS);

    fn bound(provider: &'static str) -> impl Fn(&ProviderId) -> Option<SourceId> {
        move |candidate: &ProviderId| {
            (candidate.as_str() == provider).then_some(SourceId::from_static("synthetic"))
        }
    }

    fn offer(kind: CommunityWorldOfferKind, provider: &str, item: &str) -> CommunityWorldOffer {
        let page = ProviderPage::new(
            ProviderId::new(provider),
            GENERATION,
            "Synthetic Worlds",
            vec![ProviderOffer::new(
                ItemId::new(item),
                "Forest Walk",
                "Alder Studio",
                kind,
            )],
        );
        merge_provider_pages(GENERATION, &[page])
            .expect("test page merges")
            .offers()
            .first()
            .expect("test page has one offer")
            .clone()
    }

    fn with_origin(provider: &str, item: &str, origin: FileOrigin) -> CommunityWorldOffer {
        offer(
            CommunityWorldOfferKind::DownloadableJavaMap { origin },
            provider,
            item,
        )
    }

    fn download(provider: &str, item: &str, origin: &str) -> CommunityWorldOffer {
        with_origin(provider, item, FileOrigin::https(origin).unwrap())
    }

    #[test]
    fn hosted_and_information_offers_block_before_binding() {
        let hosted = offer(
            CommunityWorldOfferKind::HostedJavaDestination {
                address: "play.example.invalid:25566".to_owned(),
            },
            "unmapped",
            "harbour",
        );
        assert_eq!(
            acquisition_eligibility(&hosted, GENERATION),
            AcquisitionEligibility::Blocked(AcquisitionBlock::HostedDestination)
        );

        let information = offer(
            CommunityWorldOfferKind::InformationOnly,
            "unmapped",
            "notes",
        );
        assert_eq!(
            acquisition_eligibility(&information, GENERATION),
            AcquisitionEligibility::Blocked(AcquisitionBlock::InformationOnly)
        );
    }

    #[test]
    fn unbound_provider_blocks() {
        assert_eq!(
            acquisition_eligibility(&download("unmapped", "map", ORIGIN), GENERATION),
            AcquisitionEligibility::Blocked(AcquisitionBlock::UnmappedProvider)
        );
    }

    #[test]
    fn pending_and_unsupported_grants_preserve_their_status() {
        let pending = evaluate(
            &download("alpha", "map", ORIGIN),
            GENERATION,
            bound("alpha"),
            |_| Some(&PENDING_RECORD),
        );
        match &pending {
            AcquisitionEligibility::Blocked(AcquisitionBlock::Source(status)) => {
                assert_eq!(
                    *status,
                    SourceStatus::Pending(BlockReason::NeedsWrittenPermission)
                );
                assert!(!status.is_qualified());
            }
            other => panic!("expected a pending source block, got {other:?}"),
        }

        let unsupported = evaluate(
            &download("alpha", "map", ORIGIN),
            GENERATION,
            bound("alpha"),
            |_| Some(&UNSUPPORTED_RECORD),
        );
        match &unsupported {
            AcquisitionEligibility::Blocked(AcquisitionBlock::Source(status)) => {
                assert_eq!(*status, SourceStatus::Unsupported(BlockReason::BedrockOnly));
                assert!(!status.is_qualified());
            }
            other => panic!("expected an unsupported source block, got {other:?}"),
        }

        // A qualified grant is never reported as a source block; it proceeds to
        // the origin checks.
        let qualified = evaluate(
            &download("alpha", "map", ORIGIN),
            GENERATION,
            bound("alpha"),
            |_| Some(&QUALIFIED_RECORD),
        );
        assert!(!matches!(
            qualified,
            AcquisitionEligibility::Blocked(AcquisitionBlock::Source(_))
        ));
    }

    #[test]
    fn missing_download_grant_blocks() {
        assert_eq!(
            evaluate(
                &download("alpha", "map", ORIGIN),
                GENERATION,
                bound("alpha"),
                |_| Some(&NO_DOWNLOAD_RECORD),
            ),
            AcquisitionEligibility::Blocked(AcquisitionBlock::MissingGrant)
        );
        assert_eq!(
            evaluate(
                &download("alpha", "map", ORIGIN),
                GENERATION,
                bound("alpha"),
                |_| None,
            ),
            AcquisitionEligibility::Blocked(AcquisitionBlock::MissingGrant)
        );
    }

    #[test]
    fn non_https_origin_blocks() {
        let http = with_origin(
            "alpha",
            "map",
            FileOrigin::declared("http://synthetic.example.invalid/maps/forest.zip").unwrap(),
        );
        assert_eq!(
            evaluate(&http, GENERATION, bound("alpha"), |_| Some(
                &QUALIFIED_RECORD
            )),
            AcquisitionEligibility::Blocked(AcquisitionBlock::FileOriginNotHttps)
        );
    }

    #[test]
    fn origin_outside_the_canonical_host_blocks() {
        assert_eq!(
            evaluate(
                &download(
                    "alpha",
                    "map",
                    "https://cdn.example.invalid/maps/forest.zip"
                ),
                GENERATION,
                bound("alpha"),
                |_| Some(&QUALIFIED_RECORD),
            ),
            AcquisitionEligibility::Blocked(AcquisitionBlock::FileOriginUnmodelled)
        );
    }

    #[test]
    fn explicit_default_port_matches_and_other_ports_block() {
        let assessed = evaluate(
            &download("alpha", "map", ORIGIN),
            GENERATION,
            bound("alpha"),
            |_| Some(&DEFAULT_PORT_RECORD),
        );
        assert!(matches!(assessed, AcquisitionEligibility::Eligible { .. }));

        assert_eq!(
            evaluate(
                &download("alpha", "map", ORIGIN),
                GENERATION,
                bound("alpha"),
                |_| Some(&NON_DEFAULT_PORT_RECORD),
            ),
            AcquisitionEligibility::Blocked(AcquisitionBlock::FileOriginUnmodelled)
        );
    }

    #[test]
    fn qualified_synthetic_evidence_is_eligible() {
        let assessed = evaluate(
            &download("alpha", "map", ORIGIN),
            GENERATION,
            bound("alpha"),
            |_| Some(&QUALIFIED_RECORD),
        );
        match assessed {
            AcquisitionEligibility::Eligible {
                offer_id,
                source,
                generation,
                file_origin,
            } => {
                assert_eq!(offer_id.provider().as_str(), "alpha");
                assert_eq!(offer_id.item().as_str(), "map");
                assert_eq!(source.as_str(), "synthetic");
                assert_eq!(generation, GENERATION);
                assert_eq!(file_origin.as_str(), ORIGIN);
            }
            other => panic!("expected an eligible assessment, got {other:?}"),
        }
    }

    #[test]
    fn applies_to_requires_the_same_offer_generation_and_origin() {
        let assessed = evaluate(
            &download("alpha", "map", ORIGIN),
            GENERATION,
            bound("alpha"),
            |_| Some(&QUALIFIED_RECORD),
        );
        let current = download("alpha", "map", ORIGIN);
        assert!(assessed.applies_to(&current, GENERATION));

        let other_offer = download("alpha", "other", ORIGIN);
        assert!(!assessed.applies_to(&other_offer, GENERATION));

        let changed_origin = download(
            "alpha",
            "map",
            "https://synthetic.example.invalid/other.zip",
        );
        assert!(!assessed.applies_to(&changed_origin, GENERATION));

        assert!(!assessed.applies_to(&current, Generation::new(8)));

        let blocked = acquisition_eligibility(&download("unmapped", "map", ORIGIN), GENERATION);
        assert!(!blocked.applies_to(&download("unmapped", "map", ORIGIN), GENERATION));
    }

    #[test]
    fn reviewed_bindings_resolve_and_are_unique() {
        let mut providers = BTreeSet::new();
        for (provider, source) in PROVIDER_SOURCES {
            assert!(
                providers.insert(*provider),
                "duplicate binding for {provider}"
            );
            assert!(
                SourceRegistry::get(source.as_str()).is_some(),
                "binding {provider} -> {source} has no registry record"
            );
        }
    }

    #[test]
    fn production_mapping_enables_no_provider() {
        assert!(
            PROVIDER_SOURCES.is_empty(),
            "a provider binding needs reviewed evidence and a qualified grant"
        );
        assert_eq!(
            acquisition_eligibility(
                &download("modrinth", "map", "https://example.invalid/map.zip"),
                GENERATION
            ),
            AcquisitionEligibility::Blocked(AcquisitionBlock::UnmappedProvider)
        );
    }
}
