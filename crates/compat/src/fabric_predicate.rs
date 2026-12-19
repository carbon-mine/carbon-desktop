//! Version predicate evidence for Fabric Loader 0.20.1.
//!
//! This subset follows the pinned [predicate parser], [version comparison],
//! [comparison operators] and [dependency matcher]. A verdict concerns one
//! declared predicate and one known version. Candidate discovery, dependency
//! kinds, solver constraints and Carbon qualification are separate decisions.
//!
//! [predicate parser]: https://github.com/FabricMC/fabric-loader/blob/cb9523bc29ef775c50b6aef5e43bc56927cd8e67/src/main/java/net/fabricmc/loader/impl/util/version/VersionPredicateParser.java#L38-L116
//! [version comparison]: https://github.com/FabricMC/fabric-loader/blob/cb9523bc29ef775c50b6aef5e43bc56927cd8e67/src/main/java/net/fabricmc/loader/impl/util/version/SemanticVersionImpl.java#L237-L253
//! [comparison operators]: https://github.com/FabricMC/fabric-loader/blob/cb9523bc29ef775c50b6aef5e43bc56927cd8e67/src/main/java/net/fabricmc/loader/api/metadata/version/VersionComparisonOperator.java#L21-L79
//! [dependency matcher]: https://github.com/FabricMC/fabric-loader/blob/cb9523bc29ef775c50b6aef5e43bc56927cd8e67/src/main/java/net/fabricmc/loader/impl/metadata/ModDependencyImpl.java#L32-L59

use crate::{LoaderFamily, LoaderSpec};

/// The result of comparing one predicate with one version.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PredicateMatch {
    Match,
    NoMatch,
    /// The comparison fact or some part of the predicate is outside this subset.
    Unknown,
}

/// Compare borrowed Fabric v1 predicate alternatives for Fabric Loader 0.20.1.
///
/// The caller supplies the version Fabric would compare, including any upstream
/// Minecraft version normalization already needed to obtain it. `None` means
/// this fact is missing. The supported operand has one to three dot-separated
/// ASCII decimal components, each at most `i32::MAX`, with no leading zeros
/// except for zero itself. Missing trailing components compare as zero.
///
/// Terms joined by ASCII spaces are AND. Alternative strings are OR. A scalar
/// declaration supplies one alternative, and an empty array matches no known
/// supported version.
/// Supported terms are `*` and numeric releases with `=`, `<`, `<=`, `>`, `>=`
/// or implicit equality. Blank alternatives, `~`, `^`, wildcard components,
/// prerelease and build suffixes, and other version formats produce `Unknown`.
/// Every term and alternative must be supported for a definitive verdict, even
/// if another part would decide the Boolean result on its own.
pub fn match_version<'a>(
    loader: &LoaderSpec,
    comparison_version: Option<&str>,
    alternatives: impl IntoIterator<Item = &'a str>,
) -> PredicateMatch {
    if loader.family() != LoaderFamily::Fabric || loader.version().as_str() != "0.20.1" {
        return PredicateMatch::Unknown;
    }
    let Some(version) = comparison_version.and_then(numeric_release) else {
        return PredicateMatch::Unknown;
    };

    // Fabric parses every term and alternative before matching. A decisive
    // Boolean value cannot hide an unsupported part of the raw predicate.
    let mut any_match = false;
    for alternative in alternatives {
        if alternative.trim_matches(' ').is_empty() {
            return PredicateMatch::Unknown;
        }
        let mut all_match = true;
        for term in alternative.split(' ').filter(|term| !term.is_empty()) {
            let Some(matches) = term_matches(term, version) else {
                return PredicateMatch::Unknown;
            };
            all_match &= matches;
        }
        any_match |= all_match;
    }
    if any_match {
        PredicateMatch::Match
    } else {
        PredicateMatch::NoMatch
    }
}

fn term_matches(term: &str, version: [i32; 3]) -> Option<bool> {
    if term == "*" {
        return Some(true);
    }
    let bound_text = term.trim_start_matches(['<', '>', '=']);
    let bound = numeric_release(bound_text)?;
    match &term[..term.len() - bound_text.len()] {
        "" | "=" => Some(version == bound),
        "<" => Some(version < bound),
        "<=" => Some(version <= bound),
        ">" => Some(version > bound),
        ">=" => Some(version >= bound),
        _ => None,
    }
}

fn numeric_release(text: &str) -> Option<[i32; 3]> {
    let mut components = [0; 3];
    for (index, component) in text.split('.').enumerate() {
        if component.is_empty()
            || (component.len() > 1 && component.starts_with('0'))
            || !component.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        *components.get_mut(index)? = component.parse().ok()?;
    }
    Some(components)
}

#[cfg(test)]
mod tests {
    use super::{match_version, LoaderSpec, PredicateMatch};
    use PredicateMatch::{Match, NoMatch, Unknown};

    #[test]
    fn compares_numeric_releases_and_compound_predicates() {
        let loader = LoaderSpec::from_provider("fabric", "0.20.1").unwrap();
        let cases: &[(&[&str], &str, PredicateMatch)] = &[
            (&["1.20.1"], "1.20.1", Match),
            (&["1.20.1"], "1.20.2", NoMatch),
            (&["=1.20"], "1.20.0", Match),
            (&["=2147483647"], "2147483647.0", Match),
            (&[">1.20.2"], "1.20.10", Match),
            (&[">1.20.2"], "1.20.2", NoMatch),
            (&["<=1.20.2"], "1.20.2", Match),
            (&["<=1.20.2"], "1.20.10", NoMatch),
            (&[" >=1.20  * <1.21 "], "1.20.0", Match),
            (&[">=1.20 <1.21"], "1.21.0", NoMatch),
            (&["1.20.1", ">=1.21 <1.22"], "1.21.4", Match),
            (&["1.20.1", ">=1.21 <1.22"], "1.22.0", NoMatch),
            (&["*"], "1.20.1", Match),
            (&[], "1.20.1", NoMatch),
        ];
        for &(alternatives, version, expected) in cases {
            assert_eq!(
                match_version(&loader, Some(version), alternatives.iter().copied()),
                expected,
                "{alternatives:?} against {version}"
            );
        }
    }

    #[test]
    fn unsupported_terms_cannot_be_hidden_by_a_decisive_alternative_or_term() {
        let loader = LoaderSpec::from_provider("fabric", "0.20.1").unwrap();
        assert_eq!(
            match_version(&loader, Some("1.20.1"), ["1.20.1", ">=1.20.x"]),
            Unknown
        );
        assert_eq!(
            match_version(&loader, Some("1.20.1"), ["1.20.2 >"]),
            Unknown
        );
        for alternative in [
            "",
            "   ",
            "\t*",
            "~1.20",
            "^1",
            "1.20.x",
            "1.20.1-beta",
            "1.20.1+dev",
            "release",
            "01.20.1",
            "1.2.3.4",
            "2147483648",
            "==1.20.1",
        ] {
            assert_eq!(
                match_version(&loader, Some("1.20.1"), [alternative]),
                Unknown,
                "{alternative:?}"
            );
        }
    }

    #[test]
    fn requires_a_supported_loader_and_comparison_version() {
        let loader = LoaderSpec::from_provider("fabric", "0.20.1").unwrap();
        for version in [
            None,
            Some("26w14a"),
            Some("1.20.1-pre1"),
            Some("2147483648"),
        ] {
            assert_eq!(match_version(&loader, version, ["*"]), Unknown);
        }

        let other_fabric = LoaderSpec::from_provider("fabric", "0.20.0").unwrap();
        let quilt = LoaderSpec::from_provider("quilt", "0.20.1").unwrap();
        for loader in [&other_fabric, &quilt] {
            assert_eq!(match_version(loader, Some("1.20.1"), ["*"]), Unknown);
        }
    }
}
