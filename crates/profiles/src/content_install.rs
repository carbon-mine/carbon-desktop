/* SPDX-License-Identifier: MPL-2.0 */
//! Read-only install planning for one additional-content file.
//!
//! The planner turns the #376 install review into a deterministic decision. It
//! selects no writable path, reads no file beyond the inventory snapshot the
//! caller already holds, and performs no download, install or provider-rights
//! decision. `Ready` is a point-in-time statement, not a capability: an
//! eventual executor must revalidate the destination under its own lock.
//!
//! Two #376 review outcomes need an explicit planner order:
//!
//! - A kind/target mismatch is `Blocked(TargetMismatch)`. Target shape is
//!   therefore checked before the review, which would otherwise return
//!   `Review(TargetMismatch)` first and make the refusal unreachable.
//! - A missing SHA-512 is `Blocked(DigestMissing)`. `InstallReviewReason` has no
//!   digest variant, and a missing digest describes malformed caller input
//!   rather than an inventory condition.

use crate::additional_install::{
    review_additional_content_install, ExistingContent, InstallReview, InstallReviewReason,
    InstallTarget, NameAlias,
};
use crate::content::{ContentCategory, ContentEntry};
use carbon_compat::content_target::{ContentScope, ContentTargetIssue};
use carbon_compat::{ContentKind, FileOrigin, Sha512Digest};

/// Exact-version file identity for one additional-content transfer.
///
/// The name, size, digests and origin come from the fresh exact-version
/// metadata; nothing is guessed from a URL or file name. Digests stay as text
/// because [`carbon_compat::FileIdentity`] is not serializable and a missing
/// SHA-512 must remain representable as a refusal.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContentTransfer {
    pub file_name: String,
    pub size: u64,
    /// Required SHA-512. Absent or malformed text is `DigestMissing`.
    pub sha512: String,
    pub sha1: Option<String>,
    /// Canonical HTTPS origin declared for these exact bytes.
    pub origin: FileOrigin,
}

/// Recorded catalog verdict. Evidence, not authority.
///
/// This is a caller-supplied record of an `Eligible` acquisition verdict. The
/// planner checks origin equality and HTTPS, but it cannot re-derive source
/// rights; authority stays with `carbon_catalog::acquisition_eligibility`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProviderConsent {
    /// `SourceId` as text.
    pub source: String,
    pub offer_id: String,
    pub generation: u64,
    pub file_origin: FileOrigin,
}

/// The authorization a plan was built from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InstallAuthorization {
    /// A caller-supplied record of a provider eligibility verdict.
    Provider(ProviderConsent),
    /// Deterministic fixture authorization. A release build cannot name it.
    #[cfg(test)]
    Synthetic,
}

/// An explicit reason a plan is refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContentInstallBlocker {
    /// The #376 review's own target issue, preserved unchanged.
    Target(ContentTargetIssue),
    /// No authorization value was supplied.
    ConsentMissing,
    /// The recorded consent origin does not match the transfer origin.
    OriginMismatch,
    /// The transfer origin is not an HTTPS origin.
    OriginNotHttps,
    /// The transfer carries no usable SHA-512.
    DigestMissing,
    /// The target shape does not match the content kind.
    TargetMismatch,
}

/// A deterministic, read-only install decision.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ContentInstallDecision {
    /// The plan is eligible. Nothing has been written or downloaded.
    Ready(ContentInstallPlan),
    /// The destination already holds an aliased name; replacement needs an
    /// explicit caller decision and is never implicit.
    Conflict {
        target: InstallTarget,
        file_name: String,
        existing: ContentEntry,
        alias: NameAlias,
    },
    /// The destination snapshot cannot prove absence or representability.
    Review {
        target: Option<InstallTarget>,
        file_name: String,
        reason: InstallReviewReason,
    },
    /// The request is refused before any destination work.
    Blocked {
        target: Option<InstallTarget>,
        blocker: ContentInstallBlocker,
    },
}

/// One eligible install. It carries no transaction identity: stage and backup
/// names belong to the executor that creates them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContentInstallPlan {
    pub target: InstallTarget,
    pub transfer: ContentTransfer,
    pub authorization: InstallAuthorization,
}

/// Plan one additional-content install without touching the filesystem.
///
/// `kind` is the catalog's validated content kind, `target` the requested
/// destination and `existing` a read-only inventory snapshot of that same
/// destination. The planner reuses
/// [`review_additional_content_install`](crate::review_additional_content_install)
/// for target and name comparison and adds its own `.zip` transfer policy,
/// authorization record checks and digest presence check.
///
/// The target shape is checked first, then the snapshot must describe exactly
/// the requested target. After that the #376 review is preserved unchanged.
pub fn plan_content_install(
    kind: ContentKind,
    target: InstallTarget,
    transfer: ContentTransfer,
    authorization: Option<InstallAuthorization>,
    existing: Option<&ExistingContent>,
) -> ContentInstallDecision {
    // Target shape first: the review maps a kind mismatch to
    // Review(TargetMismatch), so running it first would shadow this refusal.
    if !target_accepts(kind, &target) {
        return ContentInstallDecision::Blocked {
            target: Some(target),
            blocker: ContentInstallBlocker::TargetMismatch,
        };
    }
    // The review derives its target from `existing`. A snapshot of another
    // destination must never yield a plan for `target`.
    if existing.is_some_and(|existing| existing.target() != &target) {
        return ContentInstallDecision::Blocked {
            target: Some(target),
            blocker: ContentInstallBlocker::TargetMismatch,
        };
    }

    match review_additional_content_install(kind, &transfer.file_name, None, existing) {
        InstallReview::Blocked { target, issue } => {
            return ContentInstallDecision::Blocked {
                target,
                blocker: ContentInstallBlocker::Target(issue),
            };
        }
        InstallReview::Review {
            target,
            file_name,
            reason,
        } => {
            return ContentInstallDecision::Review {
                target,
                file_name,
                reason,
            };
        }
        InstallReview::Conflict {
            target,
            file_name,
            existing,
            alias,
        } => {
            return ContentInstallDecision::Conflict {
                target,
                file_name,
                existing,
                alias,
            };
        }
        InstallReview::Ready { .. } => {}
    }

    // The review already proved a bounded, safe leaf for this destination.
    // The archive-only policy is the planner's own, additional rule.
    if !zip_archive(&transfer.file_name) {
        return ContentInstallDecision::Review {
            target: Some(target),
            file_name: transfer.file_name,
            reason: InstallReviewReason::UnrepresentableFileName,
        };
    }

    let Some(authorization) = authorization else {
        return ContentInstallDecision::Blocked {
            target: Some(target),
            blocker: ContentInstallBlocker::ConsentMissing,
        };
    };
    match &authorization {
        InstallAuthorization::Provider(consent) => {
            if !consent.file_origin.matches_origin(transfer.origin.as_str()) {
                return ContentInstallDecision::Blocked {
                    target: Some(target),
                    blocker: ContentInstallBlocker::OriginMismatch,
                };
            }
        }
        #[cfg(test)]
        InstallAuthorization::Synthetic => {}
    }
    if !transfer.origin.is_https() {
        return ContentInstallDecision::Blocked {
            target: Some(target),
            blocker: ContentInstallBlocker::OriginNotHttps,
        };
    }
    if Sha512Digest::parse(&transfer.sha512).is_err() {
        return ContentInstallDecision::Blocked {
            target: Some(target),
            blocker: ContentInstallBlocker::DigestMissing,
        };
    }

    ContentInstallDecision::Ready(ContentInstallPlan {
        target,
        transfer,
        authorization,
    })
}

/// The canonical target shape for a content kind.
///
/// A world accepts only datapacks, and an instance accepts only the category
/// of its kind. `Instance{DataPacks}` is constructible but never accepted.
fn target_accepts(kind: ContentKind, target: &InstallTarget) -> bool {
    match (ContentScope::for_kind(kind), target) {
        (Some(ContentScope::World), InstallTarget::World { .. }) => true,
        (Some(ContentScope::Instance), InstallTarget::Instance { category, .. }) => {
            ContentCategory::for_kind(kind) == Some(*category)
        }
        _ => false,
    }
}

/// Whether the file name is a `.zip` archive, compared ASCII case-insensitively.
fn zip_archive(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{content_inventory, world_data_packs, ContentEntryKind, WorldId};
    use std::{fs, path::Path, path::PathBuf};
    use uuid::Uuid;

    fn profile(root: &Path) -> Uuid {
        crate::seed_review_library(root, false).unwrap();
        crate::list(root).unwrap()[0].id
    }

    fn game(root: &Path, id: Uuid) -> PathBuf {
        root.join("instances-v1").join(id.to_string()).join("game")
    }

    fn instance(root: &Path, id: Uuid, kind: ContentKind) -> ExistingContent {
        let inventory = content_inventory(root, id).unwrap();
        ExistingContent::from_inventory(&inventory, id, kind).unwrap()
    }

    fn world(root: &Path, world: &WorldId) -> ExistingContent {
        let folder = world_data_packs(root, world).unwrap();
        ExistingContent::from_world(&folder, world.clone())
    }

    fn transfer(name: &str) -> ContentTransfer {
        transfer_from(
            name,
            FileOrigin::https("https://cdn.example.test/content.zip").unwrap(),
        )
    }

    fn transfer_from(name: &str, origin: FileOrigin) -> ContentTransfer {
        ContentTransfer {
            file_name: name.into(),
            size: 123,
            sha512: "a".repeat(128),
            sha1: None,
            origin,
        }
    }

    fn synthetic() -> Option<InstallAuthorization> {
        Some(InstallAuthorization::Synthetic)
    }

    fn instance_target(id: Uuid, category: ContentCategory) -> InstallTarget {
        InstallTarget::Instance {
            profile: id,
            category,
        }
    }

    fn tree(root: &Path) -> Vec<(PathBuf, Option<u64>)> {
        fn walk(base: &Path, directory: &Path, out: &mut Vec<(PathBuf, Option<u64>)>) {
            for entry in fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                let relative = path.strip_prefix(base).unwrap().to_path_buf();
                let metadata = fs::symlink_metadata(&path).unwrap();
                if metadata.is_dir() {
                    out.push((relative, None));
                    walk(base, &path, out);
                } else {
                    out.push((relative, Some(metadata.len())));
                }
            }
        }
        let mut out = Vec::new();
        walk(root, root, &mut out);
        out.sort();
        out
    }

    /// A read-only revalidation must leave no transaction artifact behind.
    fn assert_no_install_artifacts(root: &Path) {
        for (relative, _) in tree(root) {
            let name = relative.file_name().unwrap().to_string_lossy();
            assert!(
                !name.starts_with(".carbon-")
                    && !name.ends_with(".stage")
                    && !name.ends_with(".backup")
                    && !name.contains("content-install"),
                "unexpected install artifact: {relative:?}"
            );
        }
    }

    #[test]
    fn revalidates_a_planned_instance_target_under_the_writer_lock() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();

        let target = InstallTarget::instance(id, ContentKind::ResourcePack).unwrap();
        let (_lock, _library) = crate::storage::open(root).unwrap();

        let inventory = crate::content::content_inventory_locked(root, id).unwrap();
        let content =
            ExistingContent::from_inventory(&inventory, id, ContentKind::ResourcePack).unwrap();
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer("Forest.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Ready(ContentInstallPlan {
                target: target.clone(),
                transfer: transfer("Forest.zip"),
                authorization: InstallAuthorization::Synthetic,
            })
        );

        // A file created while the writer lock is held is seen by the next
        // inventory, so the plan is re-decided from fresh state.
        fs::write(packs.join("Forest.zip"), b"inert").unwrap();
        let inventory = crate::content::content_inventory_locked(root, id).unwrap();
        let content =
            ExistingContent::from_inventory(&inventory, id, ContentKind::ResourcePack).unwrap();
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer("Forest.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Conflict {
                target,
                file_name: "Forest.zip".into(),
                existing: ContentEntry {
                    name: "Forest.zip".into(),
                    kind: ContentEntryKind::Zip,
                },
                alias: NameAlias::ExactName,
            }
        );
        assert_no_install_artifacts(root);
    }

    #[test]
    fn revalidates_a_planned_world_target_under_the_writer_lock() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let save = game(root, id).join("saves").join("Valley");
        fs::create_dir_all(&save).unwrap();
        fs::write(save.join("level.dat"), b"synthetic save marker").unwrap();
        let packs = save.join("datapacks");
        fs::create_dir(&packs).unwrap();
        let world = WorldId::new(id, "Valley");

        let target = InstallTarget::world(world.clone());
        let (_lock, _library) = crate::storage::open(root).unwrap();

        let folder = crate::content::world_data_packs_locked(root, &world).unwrap();
        let content = ExistingContent::from_world(&folder, world.clone());
        assert_eq!(
            plan_content_install(
                ContentKind::DataPack,
                target.clone(),
                transfer("Forest.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Ready(ContentInstallPlan {
                target: target.clone(),
                transfer: transfer("Forest.zip"),
                authorization: InstallAuthorization::Synthetic,
            })
        );

        fs::write(packs.join("Forest.zip"), b"inert").unwrap();
        let folder = crate::content::world_data_packs_locked(root, &world).unwrap();
        let content = ExistingContent::from_world(&folder, world);
        assert_eq!(
            plan_content_install(
                ContentKind::DataPack,
                target,
                transfer("Forest.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Conflict {
                target: InstallTarget::world(WorldId::new(id, "Valley")),
                file_name: "Forest.zip".into(),
                existing: ContentEntry {
                    name: "Forest.zip".into(),
                    kind: ContentEntryKind::Zip,
                },
                alias: NameAlias::ExactName,
            }
        );
        assert_no_install_artifacts(root);
    }

    #[test]
    fn target_shape_is_checked_before_the_review() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let shader = game(root, id).join("shaderpacks");
        fs::create_dir_all(&shader).unwrap();
        fs::write(shader.join("Forest.zip"), []).unwrap();

        let shader_content = instance(root, id, ContentKind::ShaderPack);
        // #376 alone returns Review(TargetMismatch) for this pair...
        assert!(matches!(
            crate::review_additional_content_install(
                ContentKind::ResourcePack,
                "Forest.zip",
                None,
                Some(&shader_content),
            ),
            InstallReview::Review {
                reason: InstallReviewReason::TargetMismatch,
                ..
            }
        ));
        // ...so the planner refuses the impossible target before it is shadowed.
        let shader_target = instance_target(id, ContentCategory::ShaderPacks);
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                shader_target.clone(),
                transfer("Forest.zip"),
                synthetic(),
                Some(&shader_content),
            ),
            ContentInstallDecision::Blocked {
                target: Some(shader_target),
                blocker: ContentInstallBlocker::TargetMismatch,
            }
        );

        // A datapack never installs into an instance, even the datapacks one.
        let data_target = instance_target(id, ContentCategory::DataPacks);
        assert_eq!(
            plan_content_install(
                ContentKind::DataPack,
                data_target.clone(),
                transfer("Forest.zip"),
                synthetic(),
                None,
            ),
            ContentInstallDecision::Blocked {
                target: Some(data_target),
                blocker: ContentInstallBlocker::TargetMismatch,
            }
        );

        // A world target is only for datapacks.
        let valley = WorldId::new(id, "Valley");
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                InstallTarget::world(valley.clone()),
                transfer("Forest.zip"),
                synthetic(),
                None,
            ),
            ContentInstallDecision::Blocked {
                target: Some(InstallTarget::world(valley)),
                blocker: ContentInstallBlocker::TargetMismatch,
            }
        );

        // Kinds outside the additional-content flow accept no target.
        for kind in [ContentKind::Mod, ContentKind::Modpack, ContentKind::Plugin] {
            assert!(matches!(
                plan_content_install(
                    kind,
                    instance_target(id, ContentCategory::ResourcePacks),
                    transfer("Forest.zip"),
                    synthetic(),
                    None,
                ),
                ContentInstallDecision::Blocked {
                    blocker: ContentInstallBlocker::TargetMismatch,
                    ..
                }
            ));
        }
    }

    #[test]
    fn an_inventory_snapshot_for_another_target_is_blocked() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        for directory in ["Valley", "Peaks"] {
            let save = game(root, id).join("saves").join(directory);
            fs::create_dir_all(&save).unwrap();
            fs::write(save.join("level.dat"), b"synthetic save marker").unwrap();
        }
        let valley = WorldId::new(id, "Valley");
        let peaks = WorldId::new(id, "Peaks");
        let valley_content = world(root, &valley);

        // #376 alone would plan Valley from a Valley snapshot...
        assert!(matches!(
            crate::review_additional_content_install(
                ContentKind::DataPack,
                "Forest.zip",
                None,
                Some(&valley_content),
            ),
            InstallReview::Ready { .. }
        ));
        // ...so a Peaks request must refuse a Valley snapshot.
        assert_eq!(
            plan_content_install(
                ContentKind::DataPack,
                InstallTarget::world(peaks.clone()),
                transfer("Forest.zip"),
                synthetic(),
                Some(&valley_content),
            ),
            ContentInstallDecision::Blocked {
                target: Some(InstallTarget::world(peaks)),
                blocker: ContentInstallBlocker::TargetMismatch,
            }
        );
    }

    #[test]
    fn a_complete_empty_or_unrelated_destination_is_ready() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        fs::create_dir_all(game(root, id)).unwrap();

        let target = InstallTarget::instance(id, ContentKind::ResourcePack).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer("Forest.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Ready(ContentInstallPlan {
                target: target.clone(),
                transfer: transfer("Forest.zip"),
                authorization: InstallAuthorization::Synthetic,
            })
        );

        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        fs::write(packs.join("Birch.zip"), []).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);
        for name in ["Forest.zip", "Forest.ZIP"] {
            assert!(matches!(
                plan_content_install(
                    ContentKind::ResourcePack,
                    target.clone(),
                    transfer(name),
                    synthetic(),
                    Some(&content),
                ),
                ContentInstallDecision::Ready(_)
            ));
        }
    }

    #[test]
    fn conflicts_from_the_shared_review_are_preserved() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        fs::write(packs.join("Forest.zip"), []).unwrap();
        fs::write(packs.join("Birch.ZIP"), []).unwrap();
        fs::create_dir(packs.join("Spruce")).unwrap();

        let content = instance(root, id, ContentKind::ResourcePack);
        let target = InstallTarget::instance(id, ContentKind::ResourcePack).unwrap();
        let entry = |name: &str, kind| ContentEntry {
            name: name.into(),
            kind,
        };
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer("Forest.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Conflict {
                target: target.clone(),
                file_name: "Forest.zip".into(),
                existing: entry("Forest.zip", ContentEntryKind::Zip),
                alias: NameAlias::ExactName,
            }
        );
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer("birch.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Conflict {
                target: target.clone(),
                file_name: "birch.zip".into(),
                existing: entry("Birch.ZIP", ContentEntryKind::Zip),
                alias: NameAlias::CaseOnly,
            }
        );
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target,
                transfer("Spruce.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Conflict {
                target: InstallTarget::instance(id, ContentKind::ResourcePack).unwrap(),
                file_name: "Spruce.zip".into(),
                existing: entry("Spruce", ContentEntryKind::Directory),
                alias: NameAlias::PackIdentity,
            }
        );
    }

    #[test]
    fn incomplete_and_unavailable_inventories_are_reviewed() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        for index in 0..300 {
            fs::write(packs.join(format!("pack-{index:03}.zip")), []).unwrap();
        }
        let target = InstallTarget::instance(id, ContentKind::ResourcePack).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer("Forest.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Review {
                target: Some(target.clone()),
                file_name: "Forest.zip".into(),
                reason: InstallReviewReason::IncompleteInventory,
            }
        );

        let other = tempfile::tempdir().unwrap();
        let root = other.path();
        let id = profile(root);
        let game = game(root, id);
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("resourcepacks"), b"not a directory").unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                InstallTarget::instance(id, ContentKind::ResourcePack).unwrap(),
                transfer("Forest.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Review {
                target: Some(InstallTarget::instance(id, ContentKind::ResourcePack).unwrap()),
                file_name: "Forest.zip".into(),
                reason: InstallReviewReason::UnavailableInventory,
            }
        );

        // A missing game root is unavailable, never an empty folder.
        let missing = tempfile::tempdir().unwrap();
        let root = missing.path();
        let id = profile(root);
        let content = instance(root, id, ContentKind::ShaderPack);
        assert_eq!(
            plan_content_install(
                ContentKind::ShaderPack,
                InstallTarget::instance(id, ContentKind::ShaderPack).unwrap(),
                transfer("Soft.zip"),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Review {
                target: Some(InstallTarget::instance(id, ContentKind::ShaderPack).unwrap()),
                file_name: "Soft.zip".into(),
                reason: InstallReviewReason::UnavailableInventory,
            }
        );
        assert!(!root.join("instances-v1").exists());
    }

    #[test]
    fn a_review_target_issue_is_preserved_as_a_blocker() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        // A well-shaped world target without a readable snapshot still cannot
        // prove the world exists, so #376 blocks the missing selection.
        assert_eq!(
            plan_content_install(
                ContentKind::DataPack,
                InstallTarget::world(WorldId::new(id, "Valley")),
                transfer("Forest.zip"),
                synthetic(),
                None,
            ),
            ContentInstallDecision::Blocked {
                target: None,
                blocker: ContentInstallBlocker::Target(ContentTargetIssue::MissingWorldSelection),
            }
        );
    }

    #[test]
    fn only_zip_file_names_are_planned() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        fs::create_dir_all(game(root, id)).unwrap();
        let target = InstallTarget::instance(id, ContentKind::ResourcePack).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);
        for name in ["Forest.jar", "Forest", ".zip", "Forest.tar.gz"] {
            assert_eq!(
                plan_content_install(
                    ContentKind::ResourcePack,
                    target.clone(),
                    transfer(name),
                    synthetic(),
                    Some(&content),
                ),
                ContentInstallDecision::Review {
                    target: Some(target.clone()),
                    file_name: name.into(),
                    reason: InstallReviewReason::UnrepresentableFileName,
                }
            );
        }
    }

    #[test]
    fn missing_consent_is_blocked() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        fs::create_dir_all(game(root, id)).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                InstallTarget::instance(id, ContentKind::ResourcePack).unwrap(),
                transfer("Forest.zip"),
                None,
                Some(&content),
            ),
            ContentInstallDecision::Blocked {
                target: Some(InstallTarget::instance(id, ContentKind::ResourcePack).unwrap()),
                blocker: ContentInstallBlocker::ConsentMissing,
            }
        );
    }

    #[test]
    fn provider_consent_must_match_an_https_transfer() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        fs::create_dir_all(game(root, id)).unwrap();
        let target = InstallTarget::instance(id, ContentKind::ResourcePack).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);
        let origin = FileOrigin::https("https://cdn.example.test/pack.zip").unwrap();
        let consent = ProviderConsent {
            source: "synthetic-source".into(),
            offer_id: "offer-1".into(),
            generation: 7,
            file_origin: origin.clone(),
        };

        // Path and query are not part of the origin identity.
        assert!(matches!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer_from("Forest.zip", origin),
                Some(InstallAuthorization::Provider(consent.clone())),
                Some(&content),
            ),
            ContentInstallDecision::Ready(_)
        ));

        let other = ProviderConsent {
            file_origin: FileOrigin::https("https://other.example.test/pack.zip").unwrap(),
            ..consent
        };
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer("Forest.zip"),
                Some(InstallAuthorization::Provider(other)),
                Some(&content),
            ),
            ContentInstallDecision::Blocked {
                target: Some(target.clone()),
                blocker: ContentInstallBlocker::OriginMismatch,
            }
        );

        // The transfer origin itself must still pass the HTTPS policy.
        let http = FileOrigin::declared("http://cdn.example.test/pack.zip").unwrap();
        assert_eq!(
            plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer_from("Forest.zip", http),
                synthetic(),
                Some(&content),
            ),
            ContentInstallDecision::Blocked {
                target: Some(target),
                blocker: ContentInstallBlocker::OriginNotHttps,
            }
        );
    }

    #[test]
    fn a_missing_or_malformed_sha512_is_a_hard_blocker() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        fs::create_dir_all(game(root, id)).unwrap();
        let target = InstallTarget::instance(id, ContentKind::ResourcePack).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);

        for bad in ["", "abc", &"z".repeat(128)] {
            let mut transfer = transfer("Forest.zip");
            transfer.sha512 = bad.into();
            assert_eq!(
                plan_content_install(
                    ContentKind::ResourcePack,
                    target.clone(),
                    transfer,
                    synthetic(),
                    Some(&content),
                ),
                ContentInstallDecision::Blocked {
                    target: Some(target.clone()),
                    blocker: ContentInstallBlocker::DigestMissing,
                }
            );
        }
    }

    #[test]
    fn a_world_target_reuses_the_world_inventory() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        for directory in ["Valley", "Peaks"] {
            let save = game(root, id).join("saves").join(directory);
            fs::create_dir_all(&save).unwrap();
            fs::write(save.join("level.dat"), b"synthetic save marker").unwrap();
        }
        let valley_packs = game(root, id).join("saves/Valley/datapacks");
        fs::create_dir_all(&valley_packs).unwrap();
        fs::write(valley_packs.join("Forest.zip"), []).unwrap();

        let valley = WorldId::new(id, "Valley");
        let peaks = WorldId::new(id, "Peaks");
        let valley_content = world(root, &valley);
        let peaks_content = world(root, &peaks);
        assert_eq!(
            plan_content_install(
                ContentKind::DataPack,
                InstallTarget::world(valley.clone()),
                transfer("Forest.zip"),
                synthetic(),
                Some(&valley_content),
            ),
            ContentInstallDecision::Conflict {
                target: InstallTarget::world(valley),
                file_name: "Forest.zip".into(),
                existing: ContentEntry {
                    name: "Forest.zip".into(),
                    kind: ContentEntryKind::Zip,
                },
                alias: NameAlias::ExactName,
            }
        );
        assert_eq!(
            plan_content_install(
                ContentKind::DataPack,
                InstallTarget::world(peaks.clone()),
                transfer("Forest.zip"),
                synthetic(),
                Some(&peaks_content),
            ),
            ContentInstallDecision::Ready(ContentInstallPlan {
                target: InstallTarget::world(peaks),
                transfer: transfer("Forest.zip"),
                authorization: InstallAuthorization::Synthetic,
            })
        );

        // An unreadable world stays a review, not an empty destination.
        let unavailable =
            ExistingContent::unavailable(InstallTarget::world(WorldId::new(id, "Missing")));
        assert!(matches!(
            plan_content_install(
                ContentKind::DataPack,
                InstallTarget::world(WorldId::new(id, "Missing")),
                transfer("Forest.zip"),
                synthetic(),
                Some(&unavailable),
            ),
            ContentInstallDecision::Review {
                reason: InstallReviewReason::UnavailableInventory,
                ..
            }
        ));
    }

    #[test]
    fn planning_writes_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        fs::write(packs.join("Forest.zip"), b"inert").unwrap();

        let before = tree(root);
        let target = InstallTarget::instance(id, ContentKind::ResourcePack).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);
        for name in [
            "Forest.zip",
            "Forest",
            "forest.zip",
            "Birch.zip",
            "Birch.jar",
        ] {
            let _ = plan_content_install(
                ContentKind::ResourcePack,
                target.clone(),
                transfer(name),
                synthetic(),
                Some(&content),
            );
        }
        assert_eq!(tree(root), before);
    }
}
