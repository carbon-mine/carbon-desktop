//! Parse one bounded Modrinth project-search page for supported content kinds.
//!
//! The parser is discovery only. It accepts already-fetched bytes, preserves the
//! stable provider project id and bounded display/author fields, and records the
//! page offset, limit and total so the UI can request the next page. It does not
//! parse download URLs, versions, loader tags, facets or icons, and it opens no
//! socket, reads no cache and grants no acquisition or install authority.
//!
//! A search row is never exact-version evidence. Compatibility stays
//! [`SearchHitCompatibility::Unknown`] until a separate exact-version record has
//! been re-fetched by the caller.

use crate::version::ProviderProjectId;
use carbon_compat::ContentKind;
use serde::Deserialize;
use std::{error::Error, fmt};

/// The search-page response cap. This is the same one-mebibyte bound the
/// transport enforces ([`crate::http::MAX_HTTP_RESPONSE_BYTES`]); a larger body
/// is refused before parsing.
pub const MAX_SEARCH_RESPONSE_BYTES: usize = crate::http::MAX_HTTP_RESPONSE_BYTES;

/// The maximum number of hits one search page may carry. A page of 101 is a
/// named rejection, not a silent truncation.
pub const MAX_SEARCH_HITS: usize = 100;

const MAX_TITLE_BYTES: usize = 256;
const MAX_DESCRIPTION_BYTES: usize = 512;
const MAX_AUTHOR_BYTES: usize = 128;

/// A typed reason a search page or one of its rows was rejected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchError {
    /// The supplied body exceeds [`MAX_SEARCH_RESPONSE_BYTES`].
    ResponseTooLarge,
    /// The body is not one valid provider search page with the required fields.
    MalformedResponse,
    /// A hit project id is not an eight-character provider id.
    InvalidProjectId,
    /// A hit names a plugin or an unknown provider project type.
    UnsupportedProjectType,
    /// A hit title is empty, overlong or contains unsafe display text.
    InvalidTitle,
    /// A hit description is overlong or contains unsafe display text.
    InvalidDescription,
    /// A hit author is empty, overlong or contains unsafe display text.
    InvalidAuthor,
    /// The page limit is zero or above [`MAX_SEARCH_HITS`].
    InvalidLimit,
    /// The page declares more than [`MAX_SEARCH_HITS`] hits.
    TooManyHits,
    /// The page returns more hits than its declared limit.
    HitCountExceedsLimit,
}

impl fmt::Display for SearchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::ResponseTooLarge => "search response exceeds the 1 MiB page limit",
            Self::MalformedResponse => "search response is not one valid provider search page",
            Self::InvalidProjectId => {
                "search hit project id must be eight ASCII alphanumeric characters"
            }
            Self::UnsupportedProjectType => {
                "search hit project type is a plugin or unknown provider value"
            }
            Self::InvalidTitle => {
                "search hit title is empty, overlong or contains unsafe display text"
            }
            Self::InvalidDescription => {
                "search hit description is overlong or contains unsafe display text"
            }
            Self::InvalidAuthor => {
                "search hit author is empty, overlong or contains unsafe display text"
            }
            Self::InvalidLimit => "search page limit must be between 1 and 100",
            Self::TooManyHits => "search page declares more than 100 hits",
            Self::HitCountExceedsLimit => "search page returns more hits than its declared limit",
        })
    }
}

impl Error for SearchError {}

/// What one search row establishes about loader and game-version compatibility.
///
/// There is deliberately no compatible or incompatible variant. A search row is
/// discovery only; only a separately re-fetched exact-version record can supply
/// compatibility evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchHitCompatibility {
    /// The search row cannot establish compatibility.
    Unknown,
}

/// One discovery row from a project-search page.
///
/// Only the stable project id and bounded display fields are retained. Loader
/// tags, game versions, download counts, icons and the latest version id are not
/// compatibility evidence and are intentionally not parsed here.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchHit {
    project_id: ProviderProjectId,
    project_type: ContentKind,
    title: String,
    description: String,
    author: String,
}

impl SearchHit {
    /// The provider's persistent opaque project id, never a slug or title.
    pub fn project_id(&self) -> &ProviderProjectId {
        &self.project_id
    }

    /// The typed content kind. [`ContentKind::Plugin`] never reaches a parsed
    /// page; the other five variants are preserved exactly as the provider
    /// reported them.
    pub fn project_type(&self) -> ContentKind {
        self.project_type
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn description(&self) -> &str {
        &self.description
    }

    pub fn author(&self) -> &str {
        &self.author
    }

    /// The compatibility evidence this hit provides. Always
    /// [`SearchHitCompatibility::Unknown`]; the UI must re-fetch an exact
    /// version record before showing a compatibility verdict.
    pub const fn compatibility(&self) -> SearchHitCompatibility {
        SearchHitCompatibility::Unknown
    }
}

/// One bounded search page and its provider pagination metadata.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchPage {
    hits: Vec<SearchHit>,
    offset: u64,
    limit: u64,
    total_hits: u64,
}

impl SearchPage {
    pub fn hits(&self) -> &[SearchHit] {
        &self.hits
    }

    /// The number of results the provider skipped for this page.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// The page size the provider reported, at most [`MAX_SEARCH_HITS`].
    pub fn limit(&self) -> u64 {
        self.limit
    }

    /// The total number of results matching the query.
    pub fn total_hits(&self) -> u64 {
        self.total_hits
    }

    /// The offset of the next page, or `None` when this page is empty or the
    /// total has been reached. Additions are checked, so an extreme offset
    /// cannot produce a wrapped page request.
    pub fn next_offset(&self) -> Option<u64> {
        if self.hits.is_empty() {
            return None;
        }
        let consumed = u64::try_from(self.hits.len()).ok()?;
        let next = self.offset.checked_add(consumed)?;
        (next < self.total_hits).then_some(next)
    }
}

#[derive(Deserialize)]
struct RawSearchPage {
    hits: Vec<RawHit>,
    offset: u64,
    limit: u64,
    total_hits: u64,
}

#[derive(Deserialize)]
struct RawHit {
    project_id: String,
    project_type: String,
    title: String,
    description: String,
    author: String,
}

pub(super) fn valid_text(value: &str, max_bytes: usize, allow_empty: bool) -> bool {
    (allow_empty || !value.is_empty())
        && value.len() <= max_bytes
        && value.trim() == value
        && !value.chars().any(|character| {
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

fn parse_hit(raw: RawHit) -> Result<SearchHit, SearchError> {
    let project_id =
        ProviderProjectId::parse(&raw.project_id).map_err(|_| SearchError::InvalidProjectId)?;
    let project_type = match ContentKind::from_provider_type(&raw.project_type) {
        Some(ContentKind::Plugin) | None => return Err(SearchError::UnsupportedProjectType),
        Some(kind) => kind,
    };
    if !valid_text(&raw.title, MAX_TITLE_BYTES, false) {
        return Err(SearchError::InvalidTitle);
    }
    if !valid_text(&raw.description, MAX_DESCRIPTION_BYTES, true) {
        return Err(SearchError::InvalidDescription);
    }
    if !valid_text(&raw.author, MAX_AUTHOR_BYTES, false) {
        return Err(SearchError::InvalidAuthor);
    }
    Ok(SearchHit {
        project_id,
        project_type,
        title: raw.title,
        description: raw.description,
        author: raw.author,
    })
}

/// Parse one project-search response from bounded bytes.
///
/// The response's `hits`, `offset`, `limit` and `total_hits` fields are
/// required. Unknown fields are ignored. Every content kind except
/// [`ContentKind::Plugin`] is accepted, and more than
/// [`MAX_SEARCH_HITS`] rows or a row count above the declared limit is refused.
pub fn parse_search_page(bytes: &[u8]) -> Result<SearchPage, SearchError> {
    if bytes.len() > MAX_SEARCH_RESPONSE_BYTES {
        return Err(SearchError::ResponseTooLarge);
    }
    let raw: RawSearchPage =
        serde_json::from_slice(bytes).map_err(|_| SearchError::MalformedResponse)?;
    let RawSearchPage {
        hits,
        offset,
        limit,
        total_hits,
    } = raw;

    if limit == 0 || limit > MAX_SEARCH_HITS as u64 {
        return Err(SearchError::InvalidLimit);
    }
    if hits.len() > MAX_SEARCH_HITS {
        return Err(SearchError::TooManyHits);
    }
    let hit_count = u64::try_from(hits.len()).unwrap_or(u64::MAX);
    if hit_count > limit {
        return Err(SearchError::HitCountExceedsLimit);
    }

    let hits = hits
        .into_iter()
        .map(parse_hit)
        .collect::<Result<Vec<_>, _>>()?;

    Ok(SearchPage {
        hits,
        offset,
        limit,
        total_hits,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const PROJECT_ID: &str = "P8xYz123";
    const MODPACK_ID: &str = "M8xYz123";

    fn hit_value(project_id: &str, project_type: &str, title: &str) -> Value {
        json!({
            "project_id": project_id,
            "project_type": project_type,
            "title": title,
            "description": "A synthetic project.",
            "author": "fixture_author"
        })
    }

    fn page_value(hits: Vec<Value>, offset: u64, limit: u64, total_hits: u64) -> Value {
        json!({
            "hits": hits,
            "offset": offset,
            "limit": limit,
            "total_hits": total_hits
        })
    }

    fn encoded(value: &Value) -> Vec<u8> {
        serde_json::to_vec(value).unwrap()
    }

    fn parse_error(value: &Value) -> SearchError {
        parse_search_page(&encoded(value)).unwrap_err()
    }

    #[test]
    fn mods_and_modpacks_parse_as_discovery_rows() {
        let value = page_value(
            vec![
                hit_value(PROJECT_ID, "mod", "Synthetic forest"),
                hit_value(MODPACK_ID, "modpack", "Synthetic pack"),
            ],
            0,
            20,
            5,
        );
        let parsed = parse_search_page(&encoded(&value)).unwrap();

        assert_eq!(parsed.offset(), 0);
        assert_eq!(parsed.limit(), 20);
        assert_eq!(parsed.total_hits(), 5);
        assert_eq!(parsed.hits().len(), 2);
        assert_eq!(parsed.hits()[0].project_id().as_str(), PROJECT_ID);
        assert_eq!(parsed.hits()[0].project_type(), ContentKind::Mod);
        assert_eq!(parsed.hits()[0].title(), "Synthetic forest");
        assert_eq!(parsed.hits()[0].description(), "A synthetic project.");
        assert_eq!(parsed.hits()[0].author(), "fixture_author");
        assert_eq!(
            parsed.hits()[0].compatibility(),
            SearchHitCompatibility::Unknown
        );
        assert_eq!(parsed.hits()[1].project_id().as_str(), MODPACK_ID);
        assert_eq!(parsed.hits()[1].project_type(), ContentKind::Modpack);
        assert_eq!(parsed.next_offset(), Some(2));
    }

    #[test]
    fn unrelated_provider_fields_do_not_become_evidence() {
        let mut value = page_value(
            vec![hit_value(PROJECT_ID, "mod", "Synthetic forest")],
            0,
            10,
            1,
        );
        value["hits"][0]["categories"] = json!(["fabric"]);
        value["hits"][0]["versions"] = json!(["1.20.1"]);
        value["hits"][0]["latest_version"] = json!("V8xYz123");
        value["hits"][0]["icon_url"] = json!("https://cdn.example.invalid/icon.png");

        let parsed = parse_search_page(&encoded(&value)).unwrap();
        assert_eq!(parsed.hits()[0].project_id().as_str(), PROJECT_ID);
        assert_eq!(
            parsed.hits()[0].compatibility(),
            SearchHitCompatibility::Unknown
        );
    }

    #[test]
    fn empty_and_final_pages_stop_pagination() {
        let final_page = page_value(vec![hit_value(PROJECT_ID, "mod", "Forest")], 4, 10, 5);
        assert_eq!(
            parse_search_page(&encoded(&final_page))
                .unwrap()
                .next_offset(),
            None
        );

        let empty_page = page_value(Vec::new(), 5, 10, 5);
        let parsed = parse_search_page(&encoded(&empty_page)).unwrap();
        assert!(parsed.hits().is_empty());
        assert_eq!(parsed.next_offset(), None);
    }

    #[test]
    fn a_page_of_101_hits_is_a_named_rejection() {
        let full_page = (0..MAX_SEARCH_HITS)
            .map(|index| {
                hit_value(
                    &format!("P{index:07}"),
                    "mod",
                    &format!("Synthetic {index}"),
                )
            })
            .collect::<Vec<_>>();
        let parsed = parse_search_page(&encoded(&page_value(full_page, 0, 100, 5000))).unwrap();
        assert_eq!(parsed.hits().len(), MAX_SEARCH_HITS);

        let overlong_page = (0..=MAX_SEARCH_HITS)
            .map(|index| {
                hit_value(
                    &format!("P{index:07}"),
                    "mod",
                    &format!("Synthetic {index}"),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            parse_error(&page_value(overlong_page, 0, 100, 5000)),
            SearchError::TooManyHits
        );
    }

    #[test]
    fn plugins_and_unknown_project_types_are_rejected() {
        for project_type in ["plugin", "", "texture"] {
            let value = page_value(
                vec![hit_value(PROJECT_ID, project_type, "Synthetic forest")],
                0,
                10,
                1,
            );
            assert_eq!(
                parse_error(&value),
                SearchError::UnsupportedProjectType,
                "{project_type}"
            );
        }
    }

    #[test]
    fn every_non_plugin_project_type_is_preserved() {
        for (project_type, expected) in [
            ("mod", ContentKind::Mod),
            ("modpack", ContentKind::Modpack),
            ("resourcepack", ContentKind::ResourcePack),
            ("shader", ContentKind::ShaderPack),
            ("datapack", ContentKind::DataPack),
        ] {
            let value = page_value(
                vec![hit_value(PROJECT_ID, project_type, "Synthetic content")],
                0,
                10,
                1,
            );
            let parsed = parse_search_page(&encoded(&value)).unwrap();
            assert_eq!(parsed.hits()[0].project_type(), expected, "{project_type}");
        }
    }

    #[test]
    fn project_identity_is_the_stable_provider_id_not_a_slug() {
        let parsed = parse_search_page(&encoded(&page_value(
            vec![hit_value(PROJECT_ID, "mod", "Synthetic forest")],
            0,
            10,
            1,
        )))
        .unwrap();
        assert_eq!(parsed.hits()[0].project_id().as_str(), "P8xYz123");

        for project_id in ["sodium", "P8xYz12", "P8xYz1234", "P8xYz12-"] {
            let value = page_value(
                vec![hit_value(project_id, "mod", "Synthetic forest")],
                0,
                10,
                1,
            );
            assert_eq!(
                parse_error(&value),
                SearchError::InvalidProjectId,
                "{project_id}"
            );
        }
    }

    #[test]
    fn display_and_author_fields_are_bounded() {
        let mut value = page_value(
            vec![hit_value(PROJECT_ID, "mod", "Synthetic forest")],
            0,
            10,
            1,
        );
        value["hits"][0]["description"] = json!("");
        assert!(parse_search_page(&encoded(&value)).is_ok());

        let mut value = page_value(
            vec![hit_value(PROJECT_ID, "mod", "Synthetic forest")],
            0,
            10,
            1,
        );
        value["hits"][0]["title"] = json!("");
        assert_eq!(parse_error(&value), SearchError::InvalidTitle);

        let mut value = page_value(
            vec![hit_value(PROJECT_ID, "mod", "Synthetic forest")],
            0,
            10,
            1,
        );
        value["hits"][0]["title"] = json!(" forest");
        assert_eq!(parse_error(&value), SearchError::InvalidTitle);

        let mut value = page_value(
            vec![hit_value(PROJECT_ID, "mod", "Synthetic forest")],
            0,
            10,
            1,
        );
        value["hits"][0]["title"] = json!("forest\nsecond line");
        assert_eq!(parse_error(&value), SearchError::InvalidTitle);

        let mut value = page_value(
            vec![hit_value(PROJECT_ID, "mod", "Synthetic forest")],
            0,
            10,
            1,
        );
        value["hits"][0]["title"] = json!(format!("a{}", "\u{202e}"));
        assert_eq!(parse_error(&value), SearchError::InvalidTitle);

        let mut value = page_value(
            vec![hit_value(PROJECT_ID, "mod", "Synthetic forest")],
            0,
            10,
            1,
        );
        value["hits"][0]["title"] = json!("a".repeat(MAX_TITLE_BYTES + 1));
        assert_eq!(parse_error(&value), SearchError::InvalidTitle);

        let mut value = page_value(
            vec![hit_value(PROJECT_ID, "mod", "Synthetic forest")],
            0,
            10,
            1,
        );
        value["hits"][0]["description"] = json!("a".repeat(MAX_DESCRIPTION_BYTES + 1));
        assert_eq!(parse_error(&value), SearchError::InvalidDescription);

        let mut value = page_value(
            vec![hit_value(PROJECT_ID, "mod", "Synthetic forest")],
            0,
            10,
            1,
        );
        value["hits"][0]["author"] = json!("");
        assert_eq!(parse_error(&value), SearchError::InvalidAuthor);

        let mut value = page_value(
            vec![hit_value(PROJECT_ID, "mod", "Synthetic forest")],
            0,
            10,
            1,
        );
        value["hits"][0]["author"] = json!("a".repeat(MAX_AUTHOR_BYTES + 1));
        assert_eq!(parse_error(&value), SearchError::InvalidAuthor);
    }

    #[test]
    fn malformed_and_unbounded_pages_fail_closed() {
        assert_eq!(
            parse_search_page(b"not json").unwrap_err(),
            SearchError::MalformedResponse
        );
        assert_eq!(
            parse_search_page(&vec![b' '; MAX_SEARCH_RESPONSE_BYTES + 1]).unwrap_err(),
            SearchError::ResponseTooLarge
        );

        let mut value = page_value(Vec::new(), 0, 10, 0);
        value.as_object_mut().unwrap().remove("hits");
        assert_eq!(parse_error(&value), SearchError::MalformedResponse);

        let mut value = page_value(Vec::new(), 0, 10, 0);
        value.as_object_mut().unwrap().remove("total_hits");
        assert_eq!(parse_error(&value), SearchError::MalformedResponse);

        let value = page_value(Vec::new(), 0, 0, 0);
        assert_eq!(parse_error(&value), SearchError::InvalidLimit);

        let value = page_value(Vec::new(), 0, 101, 0);
        assert_eq!(parse_error(&value), SearchError::InvalidLimit);

        let value = page_value(
            vec![
                hit_value(PROJECT_ID, "mod", "Synthetic forest"),
                hit_value(MODPACK_ID, "modpack", "Synthetic pack"),
            ],
            0,
            1,
            2,
        );
        assert_eq!(parse_error(&value), SearchError::HitCountExceedsLimit);

        let mut value = page_value(Vec::new(), 0, 10, 0);
        value["offset"] = json!(-1);
        assert_eq!(parse_error(&value), SearchError::MalformedResponse);
    }

    #[test]
    fn next_offset_checks_for_overflow() {
        let extreme = page_value(
            vec![hit_value(PROJECT_ID, "mod", "Synthetic forest")],
            u64::MAX,
            10,
            u64::MAX,
        );
        assert_eq!(
            parse_search_page(&encoded(&extreme)).unwrap().next_offset(),
            None
        );
    }
}
