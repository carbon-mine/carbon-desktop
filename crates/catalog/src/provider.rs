//! Build one canonical, fixed-origin Modrinth project-search descriptor.
//!
//! This module turns already-typed search input into the exact `/v2/search`
//! URL and deterministic facet JSON. An empty query is valid for browsing a
//! kind/filter set. It accepts no origin, host or path from the caller, so a
//! descriptor can only name the reviewed Modrinth source. It opens no socket,
//! reads no cache, retries nothing and grants no download, install or
//! compatibility authority.
//!
//! The descriptor is request data only. It does not parse a search response;
//! [`crate::parse_search_page`] remains the single response parser.

use crate::search::MAX_SEARCH_HITS;
use carbon_compat::{ContentKind, GameVersion, LoaderFamily};
use std::{error::Error, fmt};

/// The reviewed Modrinth API origin. Callers cannot replace it.
const SEARCH_ORIGIN: &str = "https://api.modrinth.com";
const SEARCH_PATH: &str = "/v2/search";

/// The maximum byte length of the free-text search query.
pub const MAX_SEARCH_QUERY_BYTES: usize = 256;

/// A typed reason a search descriptor was rejected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchDescriptorError {
    /// The query exceeds [`MAX_SEARCH_QUERY_BYTES`].
    QueryTooLong,
    /// The query contains control or bidirectional text.
    InvalidQuery,
    /// The page limit is zero or above [`MAX_SEARCH_HITS`].
    InvalidLimit,
    /// The content kind is [`ContentKind::Plugin`], which this search does not
    /// serve.
    UnsupportedKind,
}

impl fmt::Display for SearchDescriptorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::QueryTooLong => "search query exceeds the 256-byte limit",
            Self::InvalidQuery => "search query contains control or bidirectional text",
            Self::InvalidLimit => "search page limit must be between 1 and 100",
            Self::UnsupportedKind => {
                "search kind must be a mod, mod pack, resource pack, shader pack or data pack"
            }
        })
    }
}

impl Error for SearchDescriptorError {}

/// One canonical Modrinth `/v2/search` request and its exact facet JSON.
///
/// Construction fixes the origin, path, parameter order and facet order. The
/// query and facets are percent-encoded as UTF-8, so a query cannot introduce
/// another parameter or change the endpoint.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchDescriptor {
    url: String,
    facets: String,
    offset: u64,
    limit: u64,
}

impl SearchDescriptor {
    /// Build a descriptor from bounded, already-typed search input.
    ///
    /// The query may be empty to browse a kind/filter set. The content kind may
    /// be [`ContentKind::Mod`], [`ContentKind::Modpack`],
    /// [`ContentKind::ResourcePack`], [`ContentKind::ShaderPack`] or
    /// [`ContentKind::DataPack`]; [`ContentKind::Plugin`] is rejected because
    /// this search serves client and world content, not server plugins. A game
    /// version and loader are optional exact filters. `limit` must be between 1
    /// and [`MAX_SEARCH_HITS`]. `offset` is the caller-owned, non-negative page
    /// offset to request; this descriptor only encodes it and does not advance
    /// or own pagination state.
    pub fn new(
        query: &str,
        kind: ContentKind,
        game_version: Option<&GameVersion>,
        loader: Option<LoaderFamily>,
        offset: u64,
        limit: u64,
    ) -> Result<Self, SearchDescriptorError> {
        if query.len() > MAX_SEARCH_QUERY_BYTES {
            return Err(SearchDescriptorError::QueryTooLong);
        }
        if query.chars().any(|character| {
            character.is_control()
                || matches!(
                    character,
                    '\u{061c}'
                        | '\u{200e}'
                        | '\u{200f}'
                        | '\u{2028}'..='\u{202e}'
                        | '\u{2066}'..='\u{2069}'
                )
        }) {
            return Err(SearchDescriptorError::InvalidQuery);
        }
        if kind == ContentKind::Plugin {
            return Err(SearchDescriptorError::UnsupportedKind);
        }
        if limit == 0 || limit > MAX_SEARCH_HITS as u64 {
            return Err(SearchDescriptorError::InvalidLimit);
        }

        let facets = facet_json(kind, game_version, loader);
        let url = format!(
            "{SEARCH_ORIGIN}{SEARCH_PATH}?query={}&facets={}&offset={offset}&limit={limit}",
            encode_component(query),
            encode_component(&facets)
        );
        Ok(Self {
            url,
            facets,
            offset,
            limit,
        })
    }

    /// The complete canonical HTTPS request URL.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The unencoded, deterministic facet JSON sent by this descriptor.
    pub fn facets(&self) -> &str {
        &self.facets
    }

    /// The non-negative page offset encoded in this descriptor.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// The page size encoded in this descriptor.
    pub fn limit(&self) -> u64 {
        self.limit
    }
}

fn facet_json(
    kind: ContentKind,
    game_version: Option<&GameVersion>,
    loader: Option<LoaderFamily>,
) -> String {
    let mut groups = vec![vec![format!("project_type:{}", kind.provider_type())]];
    if let Some(game_version) = game_version {
        groups.push(vec![format!("versions:{}", game_version.as_str())]);
    }
    if let Some(loader) = loader {
        groups.push(vec![format!("categories:{}", loader.provider_id())]);
    }
    serde_json::to_string(&groups).expect("facet strings always serialize")
}

fn encode_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";

    let mut encoded = String::with_capacity(value.len());
    for &byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push('%');
            encoded.push(HEX[(byte >> 4) as usize] as char);
            encoded.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game_version(value: &str) -> GameVersion {
        GameVersion::parse(value).unwrap()
    }

    const FACET_PREFIX: &str = "https://api.modrinth.com/v2/search?query=";

    #[test]
    fn unicode_and_special_query_is_percent_encoded() {
        let descriptor =
            SearchDescriptor::new("café & tea = 100% #1?", ContentKind::Mod, None, None, 0, 20)
                .unwrap();

        assert!(descriptor
            .url()
            .starts_with("https://api.modrinth.com/v2/search?query=caf%C3%A9%20%26%20tea%20%3D%20100%25%20%231%3F&facets="));
        assert_eq!(descriptor.facets(), r#"[["project_type:mod"]]"#);
    }

    #[test]
    fn empty_query_is_valid_for_browsing() {
        let descriptor =
            SearchDescriptor::new("", ContentKind::Modpack, None, None, 0, 20).unwrap();

        assert_eq!(
            descriptor.url(),
            "https://api.modrinth.com/v2/search?query=&facets=%5B%5B%22project_type%3Amodpack%22%5D%5D&offset=0&limit=20"
        );
        assert_eq!(descriptor.facets(), r#"[["project_type:modpack"]]"#);
    }

    #[test]
    fn facets_are_deterministic_and_keep_exact_filters() {
        let game = game_version("1.21.1");
        let modpack = SearchDescriptor::new(
            "forest",
            ContentKind::Modpack,
            Some(&game),
            Some(LoaderFamily::Fabric),
            40,
            100,
        )
        .unwrap();

        assert_eq!(
            modpack.facets(),
            r#"[["project_type:modpack"],["versions:1.21.1"],["categories:fabric"]]"#
        );
        assert_eq!(
            modpack.url(),
            "https://api.modrinth.com/v2/search?query=forest&facets=%5B%5B%22project_type%3Amodpack%22%5D%2C%5B%22versions%3A1.21.1%22%5D%2C%5B%22categories%3Afabric%22%5D%5D&offset=40&limit=100"
        );

        let bare = SearchDescriptor::new("forest", ContentKind::Mod, None, None, 0, 1).unwrap();
        assert_eq!(bare.facets(), r#"[["project_type:mod"]]"#);
        assert!(bare.url().ends_with("&offset=0&limit=1"));
    }

    #[test]
    fn query_bounds_and_controls_fail_closed() {
        let at_limit = "é".repeat(MAX_SEARCH_QUERY_BYTES / 2);
        assert_eq!(at_limit.len(), MAX_SEARCH_QUERY_BYTES);
        assert!(SearchDescriptor::new(&at_limit, ContentKind::Mod, None, None, 0, 20).is_ok());

        let over_limit = "é".repeat(MAX_SEARCH_QUERY_BYTES / 2 + 1);
        assert_eq!(
            SearchDescriptor::new(&over_limit, ContentKind::Mod, None, None, 0, 20).unwrap_err(),
            SearchDescriptorError::QueryTooLong
        );

        for query in ["forest\nsecond", "forest\u{202e}", "forest\u{0000}"] {
            assert_eq!(
                SearchDescriptor::new(query, ContentKind::Mod, None, None, 0, 20).unwrap_err(),
                SearchDescriptorError::InvalidQuery,
                "{query:?}"
            );
        }
    }

    #[test]
    fn limit_is_bounded_and_offset_is_not_wrapped() {
        for limit in [1, 100] {
            assert!(
                SearchDescriptor::new("forest", ContentKind::Mod, None, None, 0, limit).is_ok()
            );
        }
        for limit in [0, 101] {
            assert_eq!(
                SearchDescriptor::new("forest", ContentKind::Mod, None, None, 0, limit)
                    .unwrap_err(),
                SearchDescriptorError::InvalidLimit
            );
        }

        let extreme =
            SearchDescriptor::new("forest", ContentKind::Mod, None, None, u64::MAX, 100).unwrap();
        assert!(extreme
            .url()
            .ends_with("&offset=18446744073709551615&limit=100"));
    }

    #[test]
    fn every_non_plugin_content_kind_is_accepted() {
        // Pin Modrinth's literal facet strings, not `provider_type()` itself:
        // renaming that method must fail here instead of silently sending an
        // unknown `project_type` facet to the provider.
        for (kind, facet) in [
            (ContentKind::Mod, r#"[["project_type:mod"]]"#),
            (ContentKind::Modpack, r#"[["project_type:modpack"]]"#),
            (
                ContentKind::ResourcePack,
                r#"[["project_type:resourcepack"]]"#,
            ),
            (ContentKind::ShaderPack, r#"[["project_type:shader"]]"#),
            (ContentKind::DataPack, r#"[["project_type:datapack"]]"#),
        ] {
            let descriptor = SearchDescriptor::new("forest", kind, None, None, 0, 20).unwrap();
            assert_eq!(descriptor.facets(), facet, "{kind}");
        }
    }

    #[test]
    fn plugin_kind_is_rejected() {
        assert_eq!(
            SearchDescriptor::new("forest", ContentKind::Plugin, None, None, 0, 20).unwrap_err(),
            SearchDescriptorError::UnsupportedKind
        );
    }

    #[test]
    fn descriptor_has_one_fixed_origin_and_parameter_order() {
        let descriptor =
            SearchDescriptor::new("forest", ContentKind::Mod, None, None, 0, 20).unwrap();
        assert!(descriptor.url().starts_with(FACET_PREFIX));
        assert_eq!(descriptor.url().matches("https://").count(), 1);
        assert_eq!(
            descriptor.url(),
            "https://api.modrinth.com/v2/search?query=forest&facets=%5B%5B%22project_type%3Amod%22%5D%5D&offset=0&limit=20"
        );
    }
}
