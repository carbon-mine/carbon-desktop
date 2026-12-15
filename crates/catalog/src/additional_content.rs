//! Match one already-fetched exact catalog version for additional content.
//!
//! Resource packs, shader packs and datapacks reuse [`parse_exact_version`] for
//! provider identity, the primary file, hashes, safe file name, size and
//! bounded input validation, and they reuse [`assess_content_target`] for the
//! game version, the caller-supplied shader runtime and explicit world
//! selection. Provider loader families are deliberately not consulted: mod and
//! modpack loader matching does not apply to these kinds. The caller supplies
//! the kind explicitly; provider tags never select it. The caller must bind that
//! kind to a verified project before matching; the exact-version payload does
//! not establish the kind or project binding. The result is metadata only and
//! grants no install authority.

use crate::{parse_exact_version, ExactVersionError, ExactVersionRecord, ExactVersionRequest};
use carbon_compat::content_target::{
    assess_content_target, ContentScope, ContentTargetAssessment, ContentTargetIssue,
    ShaderCapability, WorldSelection,
};
use carbon_compat::{ContentKind, RuntimeTarget};
use std::{error::Error, fmt};

/// A typed reason an additional-content exact version could not be matched.
///
/// There is no catch-all. A kind outside this flow is rejected before any
/// descriptor is parsed, and malformed or mismatched descriptors keep their
/// exact-version reason.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdditionalContentError {
    /// The caller supplied a kind outside resource packs, shader packs and
    /// datapacks.
    UnsupportedKind(ContentKind),
    /// The exact-version descriptor was malformed or did not match the request.
    Version(ExactVersionError),
}

impl fmt::Display for AdditionalContentError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedKind(kind) => {
                write!(formatter, "content kind {kind} is not additional content")
            }
            Self::Version(error) => write!(formatter, "exact content version is invalid: {error}"),
        }
    }
}

impl Error for AdditionalContentError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::UnsupportedKind(_) => None,
            Self::Version(error) => Some(error),
        }
    }
}

impl From<ExactVersionError> for AdditionalContentError {
    fn from(error: ExactVersionError) -> Self {
        Self::Version(error)
    }
}

/// One exact additional-content version with its target assessment.
///
/// The assessment is always [`ContentTargetAssessment::Compatible`] or
/// [`ContentTargetAssessment::Blocked`]; unsupported kinds are rejected before
/// this value exists. It is not a Carbon qualification and does not authorise
/// installation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExactAdditionalContentMatch {
    kind: ContentKind,
    record: ExactVersionRecord,
    assessment: ContentTargetAssessment,
}

impl ExactAdditionalContentMatch {
    /// The caller-supplied kind this match was validated for.
    pub fn kind(&self) -> ContentKind {
        self.kind
    }

    /// The validated exact-version metadata.
    pub fn record(&self) -> &ExactVersionRecord {
        &self.record
    }

    /// The primary file name, already validated as a safe path component.
    pub fn primary_file_name(&self) -> &str {
        self.record.primary_file().filename()
    }

    /// The routing and target assessment for the caller-supplied kind.
    pub fn assessment(&self) -> ContentTargetAssessment {
        self.assessment
    }

    /// The validated metadata, consuming the match.
    pub fn into_record(self) -> ExactVersionRecord {
        self.record
    }

    /// Whether the selected target can accept the version.
    pub fn is_compatible(&self) -> bool {
        self.assessment.is_compatible()
    }

    /// The required scope, or `None` if the assessment is unsupported.
    pub fn scope(&self) -> Option<ContentScope> {
        self.assessment.scope()
    }

    /// The explicit reason the target is blocked, if any.
    pub fn issue(&self) -> Option<ContentTargetIssue> {
        self.assessment.issue()
    }
}

/// Parse and match one exact catalog version for an additional content kind.
///
/// `kind` is explicit caller context, not a provider claim or permission. The
/// caller must bind it to a verified project before calling; the exact-version
/// payload does not establish that binding. Mods, modpacks and plugins are
/// rejected before the body is parsed. The target's loader build and the
/// record's loader families or unknown tags are not consulted. A datapack
/// requires [`WorldSelection::Selected`], and a shader pack requires
/// [`ShaderCapability::Available`] on the selected instance.
pub fn match_exact_additional_content(
    bytes: &[u8],
    request: &ExactVersionRequest,
    kind: ContentKind,
    target: &RuntimeTarget,
    world_selection: WorldSelection,
    shader_capability: ShaderCapability,
) -> Result<ExactAdditionalContentMatch, AdditionalContentError> {
    if ContentScope::for_kind(kind).is_none() {
        return Err(AdditionalContentError::UnsupportedKind(kind));
    }

    let record = parse_exact_version(bytes, request)?;
    let assessment = assess_content_target(
        kind,
        target,
        record.game_versions(),
        world_selection,
        shader_capability,
    );
    debug_assert!(!matches!(
        assessment,
        ContentTargetAssessment::Unsupported(_)
    ));

    Ok(ExactAdditionalContentMatch {
        kind,
        record,
        assessment,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_compat::{GameVersion, LoaderSpec};
    use serde_json::{json, Value};

    const PROJECT_ID: &str = "P8xYz123";
    const VERSION_ID: &str = "V8xYz123";
    const FILE_URL: &str = "https://cdn.example.invalid/content-1.0.0.zip";
    const SHA1: &str = "1405f71d09f4bb2ddec7ac1b1b86e4dc414a9fcb";
    const SHA512: &str = "54e9cbff620dd44b88d61ae04859d808f6d21b5127b061343eb6928604d123d14432d051dd1783f263299e4f2b25a8ea9628967c837e6e10334eb251860bd524";

    fn version_value(loaders: &[&str], game_versions: &[&str]) -> Value {
        json!({
            "id": VERSION_ID,
            "project_id": PROJECT_ID,
            "game_versions": game_versions,
            "loaders": loaders,
            "files": [{
                "hashes": {
                    "sha1": SHA1,
                    "sha512": SHA512
                },
                "url": FILE_URL,
                "filename": "content-1.0.0.zip",
                "size": 42,
                "primary": true
            }]
        })
    }

    fn encoded(value: &Value) -> Vec<u8> {
        serde_json::to_vec(value).unwrap()
    }

    fn request() -> ExactVersionRequest {
        ExactVersionRequest::parse(PROJECT_ID, VERSION_ID).unwrap()
    }

    fn target(game_version: &str, loader: Option<(&str, &str)>) -> RuntimeTarget {
        RuntimeTarget::new(
            GameVersion::parse(game_version).unwrap(),
            loader.map(|(family, version)| LoaderSpec::from_provider(family, version).unwrap()),
        )
    }

    #[test]
    fn three_additional_kinds_route_to_their_scopes() {
        let data = encoded(&version_value(&["fabric"], &["1.21.1"]));
        let vanilla = target("1.21.1", None);

        let cases = [
            (
                ContentKind::ResourcePack,
                WorldSelection::Unselected,
                ShaderCapability::Missing,
                ContentScope::Instance,
            ),
            (
                ContentKind::ShaderPack,
                WorldSelection::Unselected,
                ShaderCapability::Available,
                ContentScope::Instance,
            ),
            (
                ContentKind::DataPack,
                WorldSelection::Selected,
                ShaderCapability::Missing,
                ContentScope::World,
            ),
        ];

        for (kind, world_selection, shader_capability, expected_scope) in cases {
            let matched = match_exact_additional_content(
                &data,
                &request(),
                kind,
                &vanilla,
                world_selection,
                shader_capability,
            )
            .unwrap();
            assert!(matched.is_compatible(), "{kind}");
            assert_eq!(matched.kind(), kind, "{kind}");
            assert_eq!(
                matched.primary_file_name(),
                matched.record().primary_file().filename(),
                "{kind}"
            );
            assert_eq!(matched.scope(), Some(expected_scope), "{kind}");
            assert_eq!(matched.issue(), None, "{kind}");
            assert_eq!(
                matched.assessment(),
                ContentTargetAssessment::Compatible(expected_scope),
                "{kind}"
            );
        }

        let matched = match_exact_additional_content(
            &data,
            &request(),
            ContentKind::ResourcePack,
            &vanilla,
            WorldSelection::Unselected,
            ShaderCapability::Missing,
        )
        .unwrap();
        let file = matched.record().primary_file();
        assert_eq!(file.filename(), "content-1.0.0.zip");
        assert_eq!(file.identity().size(), 42);
        assert_eq!(file.identity().origin().as_str(), FILE_URL);
        assert_eq!(file.identity().sha1().as_str(), SHA1);
        assert_eq!(file.identity().sha512().as_str(), SHA512);
    }

    #[test]
    fn provider_loader_tags_are_ignored_for_additional_content() {
        let vanilla = target("1.21.1", None);

        let resource_pack = match_exact_additional_content(
            &encoded(&version_value(&["fabric", "optifine"], &["1.21.1"])),
            &request(),
            ContentKind::ResourcePack,
            &vanilla,
            WorldSelection::Unselected,
            ShaderCapability::Missing,
        )
        .unwrap();
        assert!(resource_pack.is_compatible());
        assert_eq!(
            resource_pack
                .record()
                .unknown_loader_tags()
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            vec!["optifine"]
        );

        let shader_pack = match_exact_additional_content(
            &encoded(&version_value(&["iris", "canvas"], &["1.21.1"])),
            &request(),
            ContentKind::ShaderPack,
            &vanilla,
            WorldSelection::Unselected,
            ShaderCapability::Available,
        )
        .unwrap();
        assert!(shader_pack.is_compatible());
        assert_eq!(
            shader_pack
                .record()
                .unknown_loader_tags()
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            vec!["canvas", "iris"]
        );

        let shader_without_runtime = match_exact_additional_content(
            &encoded(&version_value(&["iris"], &["1.21.1"])),
            &request(),
            ContentKind::ShaderPack,
            &vanilla,
            WorldSelection::Unselected,
            ShaderCapability::Missing,
        )
        .unwrap();
        assert_eq!(
            shader_without_runtime.assessment(),
            ContentTargetAssessment::Blocked {
                scope: ContentScope::Instance,
                issue: ContentTargetIssue::MissingShaderCapability,
            }
        );

        let datapack = match_exact_additional_content(
            &encoded(&version_value(&["future-loader"], &["1.21.1"])),
            &request(),
            ContentKind::DataPack,
            &vanilla,
            WorldSelection::Selected,
            ShaderCapability::Missing,
        )
        .unwrap();
        assert!(datapack.is_compatible());
        assert_eq!(
            datapack
                .record()
                .unknown_loader_tags()
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            vec!["future-loader"]
        );
    }

    #[test]
    fn blocked_targets_keep_explicit_issues() {
        let data = encoded(&version_value(&[], &["1.21.1"]));
        let vanilla = target("1.21.1", None);

        let shader_pack = match_exact_additional_content(
            &data,
            &request(),
            ContentKind::ShaderPack,
            &vanilla,
            WorldSelection::Selected,
            ShaderCapability::Missing,
        )
        .unwrap();
        assert_eq!(
            shader_pack.assessment(),
            ContentTargetAssessment::Blocked {
                scope: ContentScope::Instance,
                issue: ContentTargetIssue::MissingShaderCapability,
            }
        );
        assert_eq!(
            shader_pack.issue(),
            Some(ContentTargetIssue::MissingShaderCapability)
        );
        assert!(!shader_pack.is_compatible());

        let datapack = match_exact_additional_content(
            &data,
            &request(),
            ContentKind::DataPack,
            &vanilla,
            WorldSelection::Unselected,
            ShaderCapability::Available,
        )
        .unwrap();
        assert_eq!(
            datapack.assessment(),
            ContentTargetAssessment::Blocked {
                scope: ContentScope::World,
                issue: ContentTargetIssue::MissingWorldSelection,
            }
        );
        assert_eq!(
            datapack.issue(),
            Some(ContentTargetIssue::MissingWorldSelection)
        );
        assert!(!datapack.is_compatible());
    }

    #[test]
    fn wrong_game_version_is_blocked_for_every_kind() {
        let data = encoded(&version_value(&[], &["1.20.1"]));
        let vanilla = target("1.21.1", None);

        let cases = [
            (
                ContentKind::ResourcePack,
                WorldSelection::Unselected,
                ShaderCapability::Missing,
                ContentScope::Instance,
            ),
            (
                ContentKind::ShaderPack,
                WorldSelection::Unselected,
                ShaderCapability::Available,
                ContentScope::Instance,
            ),
            (
                ContentKind::DataPack,
                WorldSelection::Selected,
                ShaderCapability::Missing,
                ContentScope::World,
            ),
        ];

        for (kind, world_selection, shader_capability, expected_scope) in cases {
            let matched = match_exact_additional_content(
                &data,
                &request(),
                kind,
                &vanilla,
                world_selection,
                shader_capability,
            )
            .unwrap();
            assert_eq!(
                matched.assessment(),
                ContentTargetAssessment::Blocked {
                    scope: expected_scope,
                    issue: ContentTargetIssue::WrongGameVersion,
                },
                "{kind}"
            );
            assert_eq!(matched.issue(), Some(ContentTargetIssue::WrongGameVersion));
            assert!(!matched.is_compatible());
        }
    }

    #[test]
    fn unsupported_kinds_fail_closed_before_parsing() {
        let vanilla = target("1.21.1", None);

        for kind in [ContentKind::Mod, ContentKind::Modpack, ContentKind::Plugin] {
            assert_eq!(
                match_exact_additional_content(
                    b"not json",
                    &request(),
                    kind,
                    &vanilla,
                    WorldSelection::Selected,
                    ShaderCapability::Available,
                )
                .unwrap_err(),
                AdditionalContentError::UnsupportedKind(kind)
            );
        }
    }

    #[test]
    fn shared_exact_version_parse_failures_are_preserved() {
        let vanilla = target("1.21.1", None);

        assert_eq!(
            match_exact_additional_content(
                b"not json",
                &request(),
                ContentKind::ResourcePack,
                &vanilla,
                WorldSelection::Unselected,
                ShaderCapability::Missing,
            )
            .unwrap_err(),
            AdditionalContentError::Version(ExactVersionError::MalformedResponse)
        );

        let data = encoded(&version_value(&[], &["1.21.1"]));
        let wrong_version = ExactVersionRequest::parse(PROJECT_ID, "A1b2C3d4").unwrap();
        assert_eq!(
            match_exact_additional_content(
                &data,
                &wrong_version,
                ContentKind::DataPack,
                &vanilla,
                WorldSelection::Selected,
                ShaderCapability::Missing,
            )
            .unwrap_err(),
            AdditionalContentError::Version(ExactVersionError::VersionMismatch)
        );

        let mut missing_files = version_value(&[], &["1.21.1"]);
        missing_files["files"] = json!([]);
        assert_eq!(
            match_exact_additional_content(
                &encoded(&missing_files),
                &request(),
                ContentKind::ShaderPack,
                &vanilla,
                WorldSelection::Unselected,
                ShaderCapability::Available,
            )
            .unwrap_err(),
            AdditionalContentError::Version(ExactVersionError::MissingFiles)
        );
    }
}
