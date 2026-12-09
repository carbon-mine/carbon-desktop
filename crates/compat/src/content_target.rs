//! Pure target routing for additional catalog content.
//!
//! This module decides which local scope accepts one exact additional-content
//! version and whether the selected target can accept it. It selects no
//! filesystem path, performs no I/O and authorises no install. Resource packs
//! and shader packs route to an instance; datapacks route to an explicitly
//! selected world. Mods, modpacks and plugins keep their existing handling and
//! are not routed here.
//!
//! Compatibility uses the exact target game version only. The target's loader
//! build, provider loader families and unknown provider tags are deliberately
//! not consulted, so a tag such as `iris` never becomes a shader capability or
//! a qualification. A shader pack is blocked unless the caller explicitly
//! reports a shader runtime for the selected instance. A datapack is blocked
//! unless the caller explicitly reports that a world has been selected.

use crate::{ContentKind, GameVersion, RuntimeTarget};

/// The local owner an additional catalog content version installs into.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum ContentScope {
    /// The selected instance owns the content.
    Instance,
    /// One explicitly selected world owns the content.
    World,
}

impl ContentScope {
    /// The scope required by a catalog content kind.
    ///
    /// `None` means the kind is outside this additional-content flow. Mods and
    /// modpacks keep their existing exact-version matching, and plugins remain
    /// with the server work.
    pub const fn for_kind(kind: ContentKind) -> Option<Self> {
        match kind {
            ContentKind::ResourcePack | ContentKind::ShaderPack => Some(Self::Instance),
            ContentKind::DataPack => Some(Self::World),
            ContentKind::Mod | ContentKind::Modpack | ContentKind::Plugin => None,
        }
    }
}

/// The observed shader runtime capability of the selected instance.
///
/// The caller supplies this from the instance's actual content or launch
/// configuration. It is never inferred from a loader family, provider tag,
/// game version or file name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShaderCapability {
    /// The instance has a shader runtime that can load shader packs.
    Available,
    /// The instance has no shader runtime.
    Missing,
}

/// Whether the caller has explicitly selected a world target.
///
/// This is a small presence flag. It carries no world identifier or path and
/// performs no I/O; the caller is responsible for resolving the selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorldSelection {
    /// A world has been explicitly selected by the caller.
    Selected,
    /// No world has been explicitly selected by the caller.
    Unselected,
}

impl WorldSelection {
    /// Whether the caller explicitly selected a world.
    pub const fn is_selected(self) -> bool {
        matches!(self, Self::Selected)
    }
}

/// An explicit reason a selected target cannot accept one exact content
/// version. There is no catch-all: callers cannot treat an unlisted reason as
/// compatible.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContentTargetIssue {
    /// The exact version declares only other game versions.
    WrongGameVersion,
    /// No world was explicitly selected for a datapack.
    MissingWorldSelection,
    /// The selected instance has no shader runtime for a shader pack.
    MissingShaderCapability,
}

/// The pure routing and assessment result for one catalog content version.
///
/// This is a prerequisite for a later UI and install transaction. It is not a
/// Carbon qualification and does not authorise installation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContentTargetAssessment {
    /// The kind routes to this scope and the target can accept the version.
    Compatible(ContentScope),
    /// The kind routes to this scope, but the selected target cannot accept it.
    Blocked {
        scope: ContentScope,
        issue: ContentTargetIssue,
    },
    /// The kind is outside this additional-content flow.
    Unsupported(ContentKind),
}

impl ContentTargetAssessment {
    /// The required scope, or `None` for an unsupported kind.
    pub const fn scope(&self) -> Option<ContentScope> {
        match self {
            Self::Compatible(scope) | Self::Blocked { scope, .. } => Some(*scope),
            Self::Unsupported(_) => None,
        }
    }

    /// The explicit reason the target is blocked, if any.
    pub const fn issue(&self) -> Option<ContentTargetIssue> {
        match self {
            Self::Blocked { issue, .. } => Some(*issue),
            Self::Compatible(_) | Self::Unsupported(_) => None,
        }
    }

    /// Whether the kind routes to a target that can accept the version.
    pub const fn is_compatible(&self) -> bool {
        matches!(self, Self::Compatible(_))
    }
}

/// Assess one exact additional-content version against an exact target.
///
/// `declared_game_versions` is the exact version record's game-version list.
/// An empty list is [`ContentTargetIssue::WrongGameVersion`], not compatible by
/// default. A wrong game version is reported before missing world selection or
/// a missing shader runtime so each fact stays explicit and deterministic.
///
/// The target's loader build and any provider loader families or unknown tags
/// are not consulted. A datapack additionally requires
/// [`WorldSelection::Selected`]. A shader pack additionally requires
/// [`ShaderCapability::Available`] on the selected instance.
pub fn assess_content_target(
    kind: ContentKind,
    target: &RuntimeTarget,
    declared_game_versions: &[GameVersion],
    world_selection: WorldSelection,
    shader_capability: ShaderCapability,
) -> ContentTargetAssessment {
    let Some(scope) = ContentScope::for_kind(kind) else {
        return ContentTargetAssessment::Unsupported(kind);
    };

    if !declared_game_versions.contains(target.game_version()) {
        return ContentTargetAssessment::Blocked {
            scope,
            issue: ContentTargetIssue::WrongGameVersion,
        };
    }

    if kind == ContentKind::DataPack && !world_selection.is_selected() {
        return ContentTargetAssessment::Blocked {
            scope,
            issue: ContentTargetIssue::MissingWorldSelection,
        };
    }

    if kind == ContentKind::ShaderPack && shader_capability != ShaderCapability::Available {
        return ContentTargetAssessment::Blocked {
            scope,
            issue: ContentTargetIssue::MissingShaderCapability,
        };
    }

    ContentTargetAssessment::Compatible(scope)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LoaderSpec;

    fn game(value: &str) -> GameVersion {
        GameVersion::parse(value).unwrap()
    }

    fn fabric(version: &str) -> LoaderSpec {
        LoaderSpec::from_provider("fabric", version).unwrap()
    }

    fn target(game_version: &str, loader: Option<LoaderSpec>) -> RuntimeTarget {
        RuntimeTarget::new(game(game_version), loader)
    }

    #[test]
    fn additional_content_routes_to_the_required_scope() {
        assert_eq!(
            ContentScope::for_kind(ContentKind::ResourcePack),
            Some(ContentScope::Instance)
        );
        assert_eq!(
            ContentScope::for_kind(ContentKind::ShaderPack),
            Some(ContentScope::Instance)
        );
        assert_eq!(
            ContentScope::for_kind(ContentKind::DataPack),
            Some(ContentScope::World)
        );
    }

    #[test]
    fn existing_content_kinds_are_not_rerouted() {
        for kind in [ContentKind::Mod, ContentKind::Modpack, ContentKind::Plugin] {
            assert_eq!(ContentScope::for_kind(kind), None);
            assert_eq!(
                assess_content_target(
                    kind,
                    &target("1.21.1", Some(fabric("0.16.10"))),
                    &[game("1.21.1")],
                    WorldSelection::Selected,
                    ShaderCapability::Available,
                ),
                ContentTargetAssessment::Unsupported(kind)
            );
        }
    }

    #[test]
    fn resource_pack_matches_the_game_version_on_an_instance() {
        let target = target("1.21.1", Some(fabric("0.16.10")));
        let assessment = assess_content_target(
            ContentKind::ResourcePack,
            &target,
            &[game("1.20.1"), game("1.21.1")],
            WorldSelection::Unselected,
            ShaderCapability::Missing,
        );
        assert_eq!(
            assessment,
            ContentTargetAssessment::Compatible(ContentScope::Instance)
        );
        assert_eq!(assessment.scope(), Some(ContentScope::Instance));
        assert_eq!(assessment.issue(), None);
        assert!(assessment.is_compatible());
    }

    #[test]
    fn datapack_requires_explicit_world_selection() {
        let target = target("1.21.1", None);
        let missing = assess_content_target(
            ContentKind::DataPack,
            &target,
            &[game("1.21.1")],
            WorldSelection::Unselected,
            ShaderCapability::Missing,
        );
        assert_eq!(
            missing,
            ContentTargetAssessment::Blocked {
                scope: ContentScope::World,
                issue: ContentTargetIssue::MissingWorldSelection,
            }
        );
        assert_eq!(missing.scope(), Some(ContentScope::World));
        assert_eq!(
            missing.issue(),
            Some(ContentTargetIssue::MissingWorldSelection)
        );
        assert!(!missing.is_compatible());

        let selected = assess_content_target(
            ContentKind::DataPack,
            &target,
            &[game("1.21.1")],
            WorldSelection::Selected,
            ShaderCapability::Missing,
        );
        assert_eq!(
            selected,
            ContentTargetAssessment::Compatible(ContentScope::World)
        );
        assert_ne!(selected.scope(), Some(ContentScope::Instance));
    }

    #[test]
    fn wrong_game_version_is_explicit() {
        let target = target("1.21.1", Some(fabric("0.16.10")));
        let assessment = assess_content_target(
            ContentKind::DataPack,
            &target,
            &[game("1.20.1")],
            WorldSelection::Selected,
            ShaderCapability::Available,
        );
        assert_eq!(
            assessment,
            ContentTargetAssessment::Blocked {
                scope: ContentScope::World,
                issue: ContentTargetIssue::WrongGameVersion,
            }
        );
        assert_eq!(
            assessment.issue(),
            Some(ContentTargetIssue::WrongGameVersion)
        );

        let empty = assess_content_target(
            ContentKind::ResourcePack,
            &target,
            &[],
            WorldSelection::Unselected,
            ShaderCapability::Available,
        );
        assert_eq!(empty.issue(), Some(ContentTargetIssue::WrongGameVersion));
    }

    #[test]
    fn shader_pack_requires_an_explicit_runtime_capability() {
        let with_fabric = target("1.21.1", Some(fabric("0.16.10")));
        let vanilla = target("1.21.1", None);

        for target in [&with_fabric, &vanilla] {
            let missing = assess_content_target(
                ContentKind::ShaderPack,
                target,
                &[game("1.21.1")],
                WorldSelection::Unselected,
                ShaderCapability::Missing,
            );
            assert_eq!(
                missing,
                ContentTargetAssessment::Blocked {
                    scope: ContentScope::Instance,
                    issue: ContentTargetIssue::MissingShaderCapability,
                }
            );
            assert_eq!(
                missing.issue(),
                Some(ContentTargetIssue::MissingShaderCapability)
            );

            let available = assess_content_target(
                ContentKind::ShaderPack,
                target,
                &[game("1.21.1")],
                WorldSelection::Unselected,
                ShaderCapability::Available,
            );
            assert_eq!(
                available,
                ContentTargetAssessment::Compatible(ContentScope::Instance)
            );
        }
    }

    #[test]
    fn wrong_game_version_precedes_missing_world_selection() {
        let assessment = assess_content_target(
            ContentKind::DataPack,
            &target("1.21.1", Some(fabric("0.16.10"))),
            &[game("1.20.1")],
            WorldSelection::Unselected,
            ShaderCapability::Available,
        );
        assert_eq!(
            assessment.issue(),
            Some(ContentTargetIssue::WrongGameVersion)
        );
    }

    #[test]
    fn wrong_game_version_precedes_missing_shader_capability() {
        let assessment = assess_content_target(
            ContentKind::ShaderPack,
            &target("1.21.1", Some(fabric("0.16.10"))),
            &[game("1.20.1")],
            WorldSelection::Selected,
            ShaderCapability::Missing,
        );
        assert_eq!(
            assessment.issue(),
            Some(ContentTargetIssue::WrongGameVersion)
        );
    }

    #[test]
    fn shader_capability_does_not_affect_other_kinds() {
        for kind in [ContentKind::ResourcePack, ContentKind::DataPack] {
            let world_selection = if kind == ContentKind::DataPack {
                WorldSelection::Selected
            } else {
                WorldSelection::Unselected
            };
            let assessment = assess_content_target(
                kind,
                &target("1.21.1", Some(fabric("0.16.10"))),
                &[game("1.21.1")],
                world_selection,
                ShaderCapability::Missing,
            );
            assert!(assessment.is_compatible(), "{kind:?}");
            assert_eq!(assessment.issue(), None);
        }
    }

    #[test]
    fn world_selection_does_not_affect_instance_scoped_kinds() {
        for kind in [ContentKind::ResourcePack, ContentKind::ShaderPack] {
            let shader_capability = if kind == ContentKind::ShaderPack {
                ShaderCapability::Available
            } else {
                ShaderCapability::Missing
            };
            for world_selection in [WorldSelection::Selected, WorldSelection::Unselected] {
                let assessment = assess_content_target(
                    kind,
                    &target("1.21.1", Some(fabric("0.16.10"))),
                    &[game("1.21.1")],
                    world_selection,
                    shader_capability,
                );
                assert!(assessment.is_compatible(), "{kind:?} {world_selection:?}");
            }
        }
    }
}
