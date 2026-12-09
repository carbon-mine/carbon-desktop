//! Pure, bounded merge of typed community world offer pages.
//!
//! A provider adapter fetches its own data and supplies one checked
//! [`ProviderPage`] for the current generation it was asked to provide. This
//! module only merges those typed pages. It performs no wire parsing, serde
//! decoding, address or file-origin validation, licensing, installation,
//! network, filesystem or storage work.
//!
//! Each provider contributes at most one current supplied page to a merge.
//! Orchestration owns paging, provider selection, expected-provider tracking,
//! and current-generation tracking; this pure slice only validates and merges
//! the pages it is given.
//!
//! Every value here is descriptor data. A downloadable map names a source, a
//! hosted offer names an address, and an information-only offer names neither.
//! None grants download, connection, install or launch authority.

use carbon_compat::FileOrigin;
use std::{collections::BTreeSet, error::Error, fmt};

/// The maximum number of provider pages in one merge.
pub const MAX_PROVIDER_PAGES: usize = 32;

/// The maximum number of offers one provider page may contain.
pub const MAX_OFFERS_PER_PAGE: usize = 64;

/// A typed reason one provider page was rejected as a source.
///
/// A rejected page contributes no offers. Other pages still merge, and the
/// reason is recorded against the failed provider.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageError {
    /// The page contains more than [`MAX_OFFERS_PER_PAGE`] offers.
    TooManyOffers,
    /// The page declares the same provider-scoped item id more than once.
    DuplicateItemId,
}

impl fmt::Display for PageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::TooManyOffers => "provider page contains too many offers",
            Self::DuplicateItemId => "provider page declares duplicate item ids",
        })
    }
}

impl Error for PageError {}

/// A stable provider identity.
///
/// The value is the provider's persistent key. It is never a display name, a
/// page position or anything derived from an offer title. The adapter supplies
/// it, so this model does not parse or normalize it.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct ProviderId(String);

impl ProviderId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProviderId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// A stable provider-scoped item identity.
///
/// The value is opaque to Carbon. It is never the offer title, a display slug,
/// a download name or an address. The adapter supplies it.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct ItemId(String);

impl ItemId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ItemId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// A discovery generation. Every page in one merge must report the requested
/// generation.
///
/// A generation is snapshot data only. It creates no cache or refresh authority.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Generation(u64);

impl Generation {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

/// The identity of one offer: a provider and a provider-scoped item id.
///
/// Equal item ids from different providers remain distinct offers.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct OfferId {
    provider: ProviderId,
    item: ItemId,
}

impl OfferId {
    fn new(provider: ProviderId, item: ItemId) -> Self {
        Self { provider, item }
    }

    pub fn provider(&self) -> &ProviderId {
        &self.provider
    }

    pub fn item(&self) -> &ItemId {
        &self.item
    }
}

impl fmt::Display for OfferId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}", self.provider, self.item)
    }
}

/// The typed form of one community world offer.
///
/// The variant describes what the adapter reports. It does not imply a download,
/// connection, install or launch action.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CommunityWorldOfferKind {
    /// A Java map the adapter describes as downloadable. The origin is recorded
    /// descriptor data, not an acquisition approval.
    DownloadableJavaMap { origin: FileOrigin },
    /// A hosted Java address the adapter describes, not a resolved or reachable
    /// destination.
    HostedJavaDestination { address: String },
    /// Provider metadata with neither a download nor an address.
    InformationOnly,
}

/// One offer as supplied by a provider adapter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProviderOffer {
    item: ItemId,
    title: String,
    creator: String,
    kind: CommunityWorldOfferKind,
}

impl ProviderOffer {
    pub fn new(
        item: ItemId,
        title: impl Into<String>,
        creator: impl Into<String>,
        kind: CommunityWorldOfferKind,
    ) -> Self {
        Self {
            item,
            title: title.into(),
            creator: creator.into(),
            kind,
        }
    }

    pub fn item(&self) -> &ItemId {
        &self.item
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn creator(&self) -> &str {
        &self.creator
    }

    pub fn kind(&self) -> &CommunityWorldOfferKind {
        &self.kind
    }
}

/// One current typed provider page supplied to a merge.
///
/// Each provider contributes at most one page per merge. The adapter binds the
/// provider identity and source attribution to the page; this model does not
/// read either from an offer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProviderPage {
    provider: ProviderId,
    generation: Generation,
    source: String,
    offers: Vec<ProviderOffer>,
}

impl ProviderPage {
    pub fn new(
        provider: ProviderId,
        generation: Generation,
        source: impl Into<String>,
        offers: Vec<ProviderOffer>,
    ) -> Self {
        Self {
            provider,
            generation,
            source: source.into(),
            offers,
        }
    }

    pub fn provider(&self) -> &ProviderId {
        &self.provider
    }

    pub fn generation(&self) -> Generation {
        self.generation
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn offers(&self) -> &[ProviderOffer] {
        &self.offers
    }
}

/// One merged community world offer with its page attribution.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommunityWorldOffer {
    id: OfferId,
    title: String,
    creator: String,
    source: String,
    kind: CommunityWorldOfferKind,
}

impl CommunityWorldOffer {
    pub fn id(&self) -> &OfferId {
        &self.id
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    /// The creator attribution declared by the provider page.
    pub fn creator(&self) -> &str {
        &self.creator
    }

    /// The source attribution declared by the provider page.
    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn kind(&self) -> &CommunityWorldOfferKind {
        &self.kind
    }
}

/// One failed provider source and its typed reason.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceError {
    provider: ProviderId,
    reason: PageError,
}

impl SourceError {
    pub fn provider(&self) -> &ProviderId {
        &self.provider
    }

    pub fn reason(&self) -> PageError {
        self.reason
    }
}

impl fmt::Display for SourceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "source {} failed: {}",
            self.provider, self.reason
        )
    }
}

impl Error for SourceError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&self.reason)
    }
}

/// A merge-wide rejection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MergeError {
    /// More provider pages were supplied than [`MAX_PROVIDER_PAGES`].
    TooManyPages { count: usize, max: usize },
    /// Two pages claimed the same provider identity.
    DuplicateProvider(ProviderId),
    /// A page reported a generation other than the requested one.
    StaleGeneration {
        provider: ProviderId,
        expected: Generation,
        found: Generation,
    },
}

impl fmt::Display for MergeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyPages { count, max } => {
                write!(
                    formatter,
                    "merge supplied {count} provider pages, maximum is {max}"
                )
            }
            Self::DuplicateProvider(provider) => {
                write!(
                    formatter,
                    "provider {provider} supplied more than one result page"
                )
            }
            Self::StaleGeneration {
                provider,
                expected,
                found,
            } => write!(
                formatter,
                "provider {provider} returned generation {}, expected {}",
                found.get(),
                expected.get()
            ),
        }
    }
}

impl Error for MergeError {}

/// The merged offers and per-source failures from the supplied current pages.
///
/// Offers are ordered by [`OfferId`], so the result does not depend on caller
/// page order or page offer order. A page that failed validation contributes no
/// offers and appears in [`Self::source_errors`]. This type does not track
/// expected providers or paging; it only describes the pages supplied to the
/// merge.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommunityWorldCatalog {
    generation: Generation,
    offers: Vec<CommunityWorldOffer>,
    source_errors: Vec<SourceError>,
}

impl CommunityWorldCatalog {
    pub fn generation(&self) -> Generation {
        self.generation
    }

    pub fn offers(&self) -> &[CommunityWorldOffer] {
        &self.offers
    }

    pub fn source_errors(&self) -> &[SourceError] {
        &self.source_errors
    }

    /// True when every supplied page validated. It does not mean all expected
    /// providers were supplied, and it does not imply that any offer is
    /// installable, downloadable or joinable.
    pub fn all_supplied_pages_valid(&self) -> bool {
        self.source_errors.is_empty()
    }
}

/// Merge one current supplied page per provider into one offer list.
///
/// Each provider may contribute at most one page. Orchestration owns paging,
/// provider selection, expected-provider tracking, and current-generation
/// tracking; this function only merges the supplied pages for the expected
/// generation.
///
/// A page with a different generation rejects the whole merge, so offers from
/// two generations are never mixed. A duplicate provider page is also refused
/// because the source identity would be ambiguous.
///
/// Page failures are isolated to their provider: valid pages still contribute
/// offers and the failure is recorded in [`CommunityWorldCatalog::source_errors`].
/// A page with one invalid entry is refused as a whole source, so a partial page
/// is never presented as complete.
///
/// This is a pure descriptor merge. It creates no download or launch authority.
pub fn merge_provider_pages(
    expected: Generation,
    pages: &[ProviderPage],
) -> Result<CommunityWorldCatalog, MergeError> {
    if pages.len() > MAX_PROVIDER_PAGES {
        return Err(MergeError::TooManyPages {
            count: pages.len(),
            max: MAX_PROVIDER_PAGES,
        });
    }

    let mut providers = BTreeSet::new();
    for page in pages {
        if !providers.insert(page.provider().clone()) {
            return Err(MergeError::DuplicateProvider(page.provider().clone()));
        }
    }

    let mut offers = Vec::new();
    let mut source_errors = Vec::new();
    for page in pages {
        if page.generation() != expected {
            return Err(MergeError::StaleGeneration {
                provider: page.provider().clone(),
                expected,
                found: page.generation(),
            });
        }
        match merge_page(page) {
            Ok(page_offers) => offers.extend(page_offers),
            Err(reason) => source_errors.push(SourceError {
                provider: page.provider().clone(),
                reason,
            }),
        }
    }

    offers.sort_by(|left, right| left.id.cmp(&right.id));
    source_errors.sort_by(|left, right| left.provider.cmp(&right.provider));

    Ok(CommunityWorldCatalog {
        generation: expected,
        offers,
        source_errors,
    })
}

fn merge_page(page: &ProviderPage) -> Result<Vec<CommunityWorldOffer>, PageError> {
    if page.offers().len() > MAX_OFFERS_PER_PAGE {
        return Err(PageError::TooManyOffers);
    }

    let mut items = BTreeSet::new();
    let mut offers = Vec::with_capacity(page.offers().len());
    for offer in page.offers() {
        if !items.insert(offer.item().clone()) {
            return Err(PageError::DuplicateItemId);
        }
        offers.push(CommunityWorldOffer {
            id: OfferId::new(page.provider().clone(), offer.item().clone()),
            title: offer.title().to_owned(),
            creator: offer.creator().to_owned(),
            source: page.source().to_owned(),
            kind: offer.kind().clone(),
        });
    }
    Ok(offers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(value: &str) -> ItemId {
        ItemId::new(value)
    }

    fn download(item_id: &str, title: &str, creator: &str, origin: &str) -> ProviderOffer {
        ProviderOffer::new(
            item(item_id),
            title,
            creator,
            CommunityWorldOfferKind::DownloadableJavaMap {
                origin: FileOrigin::https(origin).unwrap(),
            },
        )
    }

    fn hosted(item_id: &str, title: &str, creator: &str, address: &str) -> ProviderOffer {
        ProviderOffer::new(
            item(item_id),
            title,
            creator,
            CommunityWorldOfferKind::HostedJavaDestination {
                address: address.to_owned(),
            },
        )
    }

    fn info(item_id: &str, title: &str, creator: &str) -> ProviderOffer {
        ProviderOffer::new(
            item(item_id),
            title,
            creator,
            CommunityWorldOfferKind::InformationOnly,
        )
    }

    fn page(
        provider_id: &str,
        generation: u64,
        source: &str,
        offers: Vec<ProviderOffer>,
    ) -> ProviderPage {
        ProviderPage::new(
            ProviderId::new(provider_id),
            Generation::new(generation),
            source,
            offers,
        )
    }

    fn alpha_page() -> ProviderPage {
        page(
            "alpha",
            7,
            "Alpha Worlds",
            vec![
                download(
                    "shared-map",
                    "Forest Walk",
                    "Alder Studio",
                    "https://alpha.example.invalid/forest.zip",
                ),
                hosted(
                    "alpha-harbour",
                    "Alpha Harbour",
                    "Alpha Builders",
                    "play.alpha.example.invalid:25566",
                ),
                info("alpha-notes", "Build notes", "Alder Studio"),
            ],
        )
    }

    fn beta_page() -> ProviderPage {
        page(
            "beta",
            7,
            "Beta Worlds",
            vec![
                hosted(
                    "shared-map",
                    "Beta Ridge",
                    "Birch Collective",
                    "play.beta.example.invalid",
                ),
                info("beta-notes", "Beta notes", "Birch Collective"),
            ],
        )
    }

    #[test]
    fn mixed_provider_pages_merge_by_stable_identity() {
        let catalog =
            merge_provider_pages(Generation::new(7), &[beta_page(), alpha_page()]).unwrap();

        assert_eq!(catalog.generation(), Generation::new(7));
        assert!(catalog.all_supplied_pages_valid());
        assert!(catalog.source_errors().is_empty());
        assert_eq!(catalog.offers().len(), 5);
        assert!(catalog
            .offers()
            .windows(2)
            .all(|pair| pair[0].id() < pair[1].id()));

        let alpha_shared = catalog
            .offers()
            .iter()
            .find(|offer| {
                offer.id().provider().as_str() == "alpha"
                    && offer.id().item().as_str() == "shared-map"
            })
            .unwrap();
        let beta_shared = catalog
            .offers()
            .iter()
            .find(|offer| {
                offer.id().provider().as_str() == "beta"
                    && offer.id().item().as_str() == "shared-map"
            })
            .unwrap();

        assert_ne!(alpha_shared.id(), beta_shared.id());
        assert_eq!(alpha_shared.title(), "Forest Walk");
        assert_eq!(alpha_shared.creator(), "Alder Studio");
        assert_eq!(alpha_shared.source(), "Alpha Worlds");
        assert!(matches!(
            alpha_shared.kind(),
            CommunityWorldOfferKind::DownloadableJavaMap { .. }
        ));
        assert_eq!(beta_shared.creator(), "Birch Collective");
        assert_eq!(beta_shared.source(), "Beta Worlds");
        assert!(matches!(
            beta_shared.kind(),
            CommunityWorldOfferKind::HostedJavaDestination { .. }
        ));

        let info = catalog
            .offers()
            .iter()
            .find(|offer| offer.id().item().as_str() == "alpha-notes")
            .unwrap();
        assert_eq!(info.kind(), &CommunityWorldOfferKind::InformationOnly);
    }

    #[test]
    fn stale_generation_rejects_the_whole_merge() {
        let stale = page("beta", 6, "Beta Worlds", vec![]);
        match merge_provider_pages(Generation::new(7), &[alpha_page(), stale]) {
            Err(MergeError::StaleGeneration {
                provider,
                expected,
                found,
            }) => {
                assert_eq!(provider.as_str(), "beta");
                assert_eq!(expected, Generation::new(7));
                assert_eq!(found, Generation::new(6));
            }
            other => panic!("expected stale generation rejection, got {other:?}"),
        }
    }

    #[test]
    fn source_errors_are_isolated_to_their_provider() {
        let duplicate = page(
            "alpha",
            7,
            "Alpha Worlds",
            vec![info("same", "One", "Maker"), info("same", "Two", "Maker")],
        );
        let oversized = page(
            "beta",
            7,
            "Beta Worlds",
            (0..=MAX_OFFERS_PER_PAGE)
                .map(|index| info(&format!("item-{index}"), "Notes", "Maker"))
                .collect(),
        );
        let valid = page(
            "gamma",
            7,
            "Gamma Worlds",
            vec![info("gamma-notes", "Gamma notes", "Cedar Studio")],
        );
        let catalog =
            merge_provider_pages(Generation::new(7), &[duplicate, oversized, valid]).unwrap();

        assert_eq!(catalog.offers().len(), 1);
        assert_eq!(catalog.offers()[0].source(), "Gamma Worlds");
        assert!(!catalog.all_supplied_pages_valid());
        assert_eq!(catalog.source_errors().len(), 2);
        assert_eq!(catalog.source_errors()[0].provider().as_str(), "alpha");
        assert_eq!(
            catalog.source_errors()[0].reason(),
            PageError::DuplicateItemId
        );
        assert_eq!(catalog.source_errors()[1].provider().as_str(), "beta");
        assert_eq!(
            catalog.source_errors()[1].reason(),
            PageError::TooManyOffers
        );
    }

    #[test]
    fn duplicate_provider_pages_are_rejected() {
        match merge_provider_pages(Generation::new(7), &[alpha_page(), alpha_page()]) {
            Err(MergeError::DuplicateProvider(provider)) => {
                assert_eq!(provider.as_str(), "alpha");
            }
            other => panic!("expected duplicate provider rejection, got {other:?}"),
        }
    }

    #[test]
    fn merge_page_bound_is_refused() {
        let pages = (0..=MAX_PROVIDER_PAGES)
            .map(|index| page(&format!("provider-{index}"), 7, "Synthetic", vec![]))
            .collect::<Vec<_>>();

        assert!(matches!(
            merge_provider_pages(Generation::new(7), &pages),
            Err(MergeError::TooManyPages { count, max })
                if count == MAX_PROVIDER_PAGES + 1 && max == MAX_PROVIDER_PAGES
        ));
    }
}
