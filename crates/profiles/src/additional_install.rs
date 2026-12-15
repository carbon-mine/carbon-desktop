/* SPDX-License-Identifier: MPL-2.0 */
//! Read-only install eligibility review for additional catalog content.
//!
//! The review compares one already-validated catalog file name against the
//! existing `resourcepacks`, `shaderpacks` or world `datapacks` inventory. It
//! selects no writable path, opens no archive, fetches nothing and enables
//! nothing. `Ready` is a point-in-time statement, not a capability: an eventual
//! install transaction must revalidate the destination under its own lock.
use crate::content::{
    display_name, ContentCategory, ContentEntry, ContentEntryKind, ContentFolder,
    ContentFolderState, ContentInventory, ContentRootState,
};
use crate::WorldId;
use carbon_compat::content_target::ContentTargetIssue;
use carbon_compat::{is_safe_path_component, paths, ContentKind};
use uuid::Uuid;

/// One exact local destination. The variant fixes the content kind.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InstallTarget {
    /// `instances-v1/<profile>/game/<resourcepacks|shaderpacks>`
    Instance {
        profile: Uuid,
        category: ContentCategory,
    },
    /// `instances-v1/<world.instance>/game/saves/<world.directory>/datapacks`
    World { world: WorldId },
}

impl InstallTarget {
    /// The instance destination for an additional catalog kind.
    ///
    /// `None` for datapacks, which need an exact world, and for kinds outside
    /// the additional-content flow.
    pub fn instance(profile: Uuid, kind: ContentKind) -> Option<Self> {
        match ContentCategory::for_kind(kind)? {
            ContentCategory::DataPacks => None,
            category => Some(Self::Instance { profile, category }),
        }
    }

    pub fn world(world: WorldId) -> Self {
        Self::World { world }
    }

    pub fn kind(&self) -> ContentKind {
        match self {
            Self::Instance { category, .. } => match category {
                ContentCategory::ResourcePacks => ContentKind::ResourcePack,
                ContentCategory::ShaderPacks => ContentKind::ShaderPack,
                ContentCategory::DataPacks => ContentKind::DataPack,
            },
            Self::World { .. } => ContentKind::DataPack,
        }
    }

    pub fn folder(&self) -> &'static str {
        match self {
            Self::Instance { category, .. } => category.folder_name(),
            Self::World { .. } => ContentCategory::DataPacks.folder_name(),
        }
    }
}

/// A point-in-time, read-only view of one destination.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExistingContent {
    target: InstallTarget,
    state: ExistingContentState,
    entries: Vec<ContentEntry>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExistingContentState {
    /// The listing is a complete record (possibly empty).
    Complete,
    /// Entries were omitted, truncated or skipped; absence proves nothing.
    Incomplete,
    /// The destination could not be read.
    Unavailable,
}

impl ExistingContent {
    /// Read one instance folder from an already-completed inventory.
    ///
    /// `None` when `kind` has no instance destination. A missing game root or a
    /// folder absent from the inventory maps to `Unavailable`; a missing
    /// category folder under a present game root maps to `Complete`.
    pub fn from_inventory(
        inventory: &ContentInventory,
        profile: Uuid,
        kind: ContentKind,
    ) -> Option<Self> {
        let target = InstallTarget::instance(profile, kind)?;
        let category = match &target {
            InstallTarget::Instance { category, .. } => *category,
            InstallTarget::World { .. } => return None,
        };
        if inventory.game_root == ContentRootState::Missing {
            return Some(Self::unavailable(target));
        }
        let Some(folder) = inventory.folder(category) else {
            return Some(Self::unavailable(target));
        };
        Some(Self::from_folder(target, folder))
    }

    /// Read one world's datapacks folder from `world_data_packs`.
    ///
    /// A non-datapack folder does not describe this destination and maps to
    /// `Unavailable`.
    pub fn from_world(folder: &ContentFolder, world: WorldId) -> Self {
        let target = InstallTarget::world(world);
        if folder.category != ContentCategory::DataPacks {
            return Self::unavailable(target);
        }
        Self::from_folder(target, folder)
    }

    /// The destination was selected but could not be read.
    pub fn unavailable(target: InstallTarget) -> Self {
        Self {
            target,
            state: ExistingContentState::Unavailable,
            entries: Vec::new(),
        }
    }

    pub fn target(&self) -> &InstallTarget {
        &self.target
    }

    pub fn state(&self) -> ExistingContentState {
        self.state
    }

    pub fn entries(&self) -> &[ContentEntry] {
        &self.entries
    }

    fn from_folder(target: InstallTarget, folder: &ContentFolder) -> Self {
        let state = match folder.state {
            ContentFolderState::Unavailable => ExistingContentState::Unavailable,
            ContentFolderState::Missing | ContentFolderState::Empty => {
                ExistingContentState::Complete
            }
            ContentFolderState::Listed if folder.is_complete() => ExistingContentState::Complete,
            ContentFolderState::Listed => ExistingContentState::Incomplete,
        };
        Self {
            target,
            state,
            entries: folder.entries.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NameAlias {
    /// The existing name is byte-identical.
    ExactName,
    /// The names differ only by ASCII case.
    CaseOnly,
    /// The names differ, but normalize to the same pack identity
    /// (a directory `Forest` versus an archive `Forest.zip`).
    PackIdentity,
}

impl NameAlias {
    pub fn is_case_only(self) -> bool {
        self == Self::CaseOnly
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstallReviewReason {
    /// The destination listing is not complete.
    IncompleteInventory,
    /// The destination listing or world could not be read.
    UnavailableInventory,
    /// The file name cannot be represented by the destination inventory.
    UnrepresentableFileName,
    /// The inventory does not belong to the requested kind.
    TargetMismatch,
}

/// Eligibility only. This is not permission to write, download or activate.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InstallReview {
    Ready {
        target: InstallTarget,
        file_name: String,
    },
    Conflict {
        target: InstallTarget,
        file_name: String,
        existing: ContentEntry,
        alias: NameAlias,
    },
    Review {
        target: Option<InstallTarget>,
        file_name: String,
        reason: InstallReviewReason,
    },
    Blocked {
        target: Option<InstallTarget>,
        issue: ContentTargetIssue,
    },
}

/// Review one incoming catalog file name against one existing destination.
///
/// `issue` is the exact target issue from the catalog match, if any. A datapack
/// is never `Ready` without an exact [`WorldId`]-backed target. The decision is
/// metadata only: no folder is created, no file is written and no content is
/// enabled.
pub fn review_additional_content_install(
    kind: ContentKind,
    file_name: &str,
    issue: Option<ContentTargetIssue>,
    existing: Option<&ExistingContent>,
) -> InstallReview {
    if let Some(issue) = issue {
        let target = existing
            .filter(|existing| existing.target().kind() == kind)
            .map(|existing| existing.target().clone());
        return InstallReview::Blocked { target, issue };
    }

    let Some(existing) = existing else {
        if kind == ContentKind::DataPack {
            return InstallReview::Blocked {
                target: None,
                issue: ContentTargetIssue::MissingWorldSelection,
            };
        }
        return InstallReview::Review {
            target: None,
            file_name: file_name.to_owned(),
            reason: InstallReviewReason::UnavailableInventory,
        };
    };

    if existing.target().kind() != kind {
        return InstallReview::Review {
            target: None,
            file_name: file_name.to_owned(),
            reason: InstallReviewReason::TargetMismatch,
        };
    }

    let target = &existing.target;
    if !representable(target, file_name) {
        return InstallReview::Review {
            target: Some(target.clone()),
            file_name: file_name.to_owned(),
            reason: InstallReviewReason::UnrepresentableFileName,
        };
    }

    match existing.state {
        ExistingContentState::Unavailable => {
            return InstallReview::Review {
                target: Some(target.clone()),
                file_name: file_name.to_owned(),
                reason: InstallReviewReason::UnavailableInventory,
            };
        }
        ExistingContentState::Incomplete => {
            return InstallReview::Review {
                target: Some(target.clone()),
                file_name: file_name.to_owned(),
                reason: InstallReviewReason::IncompleteInventory,
            };
        }
        ExistingContentState::Complete => {}
    }

    if let Some((entry, alias)) = find_alias(file_name, &existing.entries) {
        return InstallReview::Conflict {
            target: target.clone(),
            file_name: file_name.to_owned(),
            existing: entry.clone(),
            alias,
        };
    }

    InstallReview::Ready {
        target: target.clone(),
        file_name: file_name.to_owned(),
    }
}

/// The incoming name must be a safe leaf the destination inventory can report.
fn representable(target: &InstallTarget, file_name: &str) -> bool {
    is_safe_path_component(file_name)
        && display_name(file_name).is_some()
        && paths::valid_path(&format!("{}/{}", target.folder(), file_name))
}

/// First match wins: exact name, then ASCII-case alias, then pack identity.
fn find_alias<'a>(
    file_name: &str,
    entries: &'a [ContentEntry],
) -> Option<(&'a ContentEntry, NameAlias)> {
    if let Some(entry) = entries.iter().find(|entry| entry.name == file_name) {
        return Some((entry, NameAlias::ExactName));
    }
    if let Some(entry) = entries
        .iter()
        .find(|entry| entry.name.eq_ignore_ascii_case(file_name))
    {
        return Some((entry, NameAlias::CaseOnly));
    }
    let identity = pack_identity(file_name, ContentEntryKind::File);
    entries
        .iter()
        .find(|entry| pack_identity(&entry.name, entry.kind) == identity)
        .map(|entry| (entry, NameAlias::PackIdentity))
}

/// A directory and a `.zip` archive of the same stem are one pack identity.
fn pack_identity(name: &str, kind: ContentEntryKind) -> String {
    let lower = name.to_ascii_lowercase();
    if kind == ContentEntryKind::Directory {
        lower
    } else {
        lower.strip_suffix(".zip").unwrap_or(&lower).to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path, path::PathBuf};

    fn profile(root: &Path) -> Uuid {
        crate::seed_review_library(root, false).unwrap();
        crate::list(root).unwrap()[0].id
    }

    fn game(root: &Path, id: Uuid) -> PathBuf {
        root.join("instances-v1").join(id.to_string()).join("game")
    }

    fn instance(root: &Path, id: Uuid, kind: ContentKind) -> ExistingContent {
        let inventory = crate::content_inventory(root, id).unwrap();
        ExistingContent::from_inventory(&inventory, id, kind).unwrap()
    }

    fn entry(name: &str, kind: ContentEntryKind) -> ContentEntry {
        ContentEntry {
            name: name.into(),
            kind,
        }
    }

    #[test]
    fn targets_fix_the_kind_and_folder() {
        let id = Uuid::new_v4();
        for (kind, folder) in [
            (ContentKind::ResourcePack, "resourcepacks"),
            (ContentKind::ShaderPack, "shaderpacks"),
        ] {
            let target = InstallTarget::instance(id, kind).unwrap();
            assert_eq!(target.kind(), kind);
            assert_eq!(target.folder(), folder);
        }
        assert_eq!(InstallTarget::instance(id, ContentKind::DataPack), None);
        for kind in [ContentKind::Mod, ContentKind::Modpack, ContentKind::Plugin] {
            assert_eq!(InstallTarget::instance(id, kind), None, "{kind}");
        }

        let world = InstallTarget::world(WorldId::new(id, "Valley"));
        assert_eq!(world.kind(), ContentKind::DataPack);
        assert_eq!(world.folder(), "datapacks");
    }

    #[test]
    fn a_missing_or_empty_category_folder_is_ready() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        fs::create_dir_all(game(root, id)).unwrap();

        let content = instance(root, id, ContentKind::ResourcePack);
        assert_eq!(content.state(), ExistingContentState::Complete);
        assert!(content.entries().is_empty());
        assert_eq!(
            review_additional_content_install(
                ContentKind::ResourcePack,
                "Forest.zip",
                None,
                Some(&content),
            ),
            InstallReview::Ready {
                target: InstallTarget::instance(id, ContentKind::ResourcePack).unwrap(),
                file_name: "Forest.zip".into(),
            }
        );
    }

    #[test]
    fn exact_case_and_pack_identity_conflicts_keep_the_existing_entry() {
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
        assert_eq!(
            review_additional_content_install(
                ContentKind::ResourcePack,
                "Forest.zip",
                None,
                Some(&content),
            ),
            InstallReview::Conflict {
                target: target.clone(),
                file_name: "Forest.zip".into(),
                existing: entry("Forest.zip", ContentEntryKind::Zip),
                alias: NameAlias::ExactName,
            }
        );
        assert_eq!(
            review_additional_content_install(
                ContentKind::ResourcePack,
                "birch.zip",
                None,
                Some(&content),
            ),
            InstallReview::Conflict {
                target: target.clone(),
                file_name: "birch.zip".into(),
                existing: entry("Birch.ZIP", ContentEntryKind::Zip),
                alias: NameAlias::CaseOnly,
            }
        );
        assert_eq!(
            review_additional_content_install(
                ContentKind::ResourcePack,
                "Spruce.zip",
                None,
                Some(&content),
            ),
            InstallReview::Conflict {
                target,
                file_name: "Spruce.zip".into(),
                existing: entry("Spruce", ContentEntryKind::Directory),
                alias: NameAlias::PackIdentity,
            }
        );
    }

    #[test]
    fn an_unrelated_name_is_ready() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        fs::write(packs.join("Forest.zip"), []).unwrap();

        let content = instance(root, id, ContentKind::ResourcePack);
        assert!(matches!(
            review_additional_content_install(
                ContentKind::ResourcePack,
                "Birch.zip",
                None,
                Some(&content),
            ),
            InstallReview::Ready { .. }
        ));
    }

    #[test]
    fn a_truncated_or_skipped_listing_is_review_not_ready() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        for index in 0..300 {
            fs::write(packs.join(format!("pack-{index:03}.zip")), []).unwrap();
        }
        let content = instance(root, id, ContentKind::ResourcePack);
        assert!(matches!(
            review_additional_content_install(
                ContentKind::ResourcePack,
                "Unrelated.zip",
                None,
                Some(&content),
            ),
            InstallReview::Review {
                reason: InstallReviewReason::IncompleteInventory,
                ..
            }
        ));

        let other = tempfile::tempdir().unwrap();
        let root = other.path();
        let id = profile(root);
        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        fs::write(packs.join("n".repeat(121)), []).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);
        assert_eq!(content.state(), ExistingContentState::Incomplete);
        assert!(matches!(
            review_additional_content_install(
                ContentKind::ResourcePack,
                "Unrelated.zip",
                None,
                Some(&content),
            ),
            InstallReview::Review {
                reason: InstallReviewReason::IncompleteInventory,
                ..
            }
        ));
    }

    #[test]
    fn an_unavailable_folder_is_review_not_ready() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let game = game(root, id);
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("resourcepacks"), b"not a directory").unwrap();

        let content = instance(root, id, ContentKind::ResourcePack);
        assert_eq!(content.state(), ExistingContentState::Unavailable);
        assert!(matches!(
            review_additional_content_install(
                ContentKind::ResourcePack,
                "Forest.zip",
                None,
                Some(&content),
            ),
            InstallReview::Review {
                reason: InstallReviewReason::UnavailableInventory,
                ..
            }
        ));
    }

    #[test]
    fn a_missing_game_root_is_unavailable_instead_of_empty() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);

        let inventory = crate::content_inventory(root, id).unwrap();
        assert_eq!(inventory.game_root, ContentRootState::Missing);
        let content =
            ExistingContent::from_inventory(&inventory, id, ContentKind::ShaderPack).unwrap();
        assert_eq!(content.state(), ExistingContentState::Unavailable);
        assert!(!root.join("instances-v1").exists());
        assert!(matches!(
            review_additional_content_install(
                ContentKind::ShaderPack,
                "Soft.zip",
                None,
                Some(&content),
            ),
            InstallReview::Review {
                reason: InstallReviewReason::UnavailableInventory,
                ..
            }
        ));
    }

    #[test]
    fn a_target_issue_blocks_and_keeps_only_a_matching_target() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        fs::create_dir_all(game(root, id)).unwrap();
        let resource = instance(root, id, ContentKind::ResourcePack);

        assert_eq!(
            review_additional_content_install(
                ContentKind::ResourcePack,
                "Forest.zip",
                Some(ContentTargetIssue::WrongGameVersion),
                Some(&resource),
            ),
            InstallReview::Blocked {
                target: Some(InstallTarget::instance(id, ContentKind::ResourcePack).unwrap()),
                issue: ContentTargetIssue::WrongGameVersion,
            }
        );
        assert_eq!(
            review_additional_content_install(
                ContentKind::ShaderPack,
                "Soft.zip",
                Some(ContentTargetIssue::MissingShaderCapability),
                Some(&resource),
            ),
            InstallReview::Blocked {
                target: None,
                issue: ContentTargetIssue::MissingShaderCapability,
            }
        );
    }

    #[test]
    fn a_datapack_needs_an_exact_world_target() {
        assert_eq!(
            review_additional_content_install(
                ContentKind::DataPack,
                "Forest.zip",
                Some(ContentTargetIssue::MissingWorldSelection),
                None,
            ),
            InstallReview::Blocked {
                target: None,
                issue: ContentTargetIssue::MissingWorldSelection,
            }
        );
        assert_eq!(
            review_additional_content_install(ContentKind::DataPack, "Forest.zip", None, None),
            InstallReview::Blocked {
                target: None,
                issue: ContentTargetIssue::MissingWorldSelection,
            }
        );
    }

    #[test]
    fn two_worlds_with_the_same_layout_are_distinct_targets() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        for directory in ["Valley", "Peaks"] {
            let save = game(root, id).join("saves").join(directory);
            fs::create_dir_all(&save).unwrap();
            fs::write(save.join("level.dat"), b"synthetic save marker").unwrap();
        }
        let packs = game(root, id).join("saves/Valley/datapacks");
        fs::create_dir_all(&packs).unwrap();
        fs::write(packs.join("Forest.zip"), []).unwrap();

        let valley = WorldId::new(id, "Valley");
        let peaks = WorldId::new(id, "Peaks");
        let valley_folder = crate::world_data_packs(root, &valley).unwrap();
        let peaks_folder = crate::world_data_packs(root, &peaks).unwrap();
        let valley_content = ExistingContent::from_world(&valley_folder, valley.clone());
        let peaks_content = ExistingContent::from_world(&peaks_folder, peaks.clone());

        assert!(matches!(
            review_additional_content_install(
                ContentKind::DataPack,
                "Forest.zip",
                None,
                Some(&valley_content),
            ),
            InstallReview::Conflict {
                alias: NameAlias::ExactName,
                ..
            }
        ));
        assert_eq!(
            review_additional_content_install(
                ContentKind::DataPack,
                "Forest.zip",
                None,
                Some(&peaks_content),
            ),
            InstallReview::Ready {
                target: InstallTarget::world(peaks.clone()),
                file_name: "Forest.zip".into(),
            }
        );
        assert_ne!(valley.key(), peaks.key());
        assert_eq!(
            InstallTarget::world(WorldId::new(id, "Valley")),
            InstallTarget::world(WorldId::new(id, "Valley"))
        );
        assert_ne!(
            InstallTarget::world(WorldId::new(id, "Valley")),
            InstallTarget::world(WorldId::new(Uuid::new_v4(), "Valley"))
        );
    }

    #[test]
    fn an_unreadable_world_is_review_not_ready() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let world = WorldId::new(id, "Valley");
        let save = game(root, id).join("saves/Valley");
        fs::create_dir_all(save.join("datapacks")).unwrap();
        assert!(crate::world_data_packs(root, &world).is_err());

        let content = ExistingContent::unavailable(InstallTarget::world(world));
        assert_eq!(content.state(), ExistingContentState::Unavailable);
        assert!(matches!(
            review_additional_content_install(
                ContentKind::DataPack,
                "Forest.zip",
                None,
                Some(&content),
            ),
            InstallReview::Review {
                reason: InstallReviewReason::UnavailableInventory,
                ..
            }
        ));
    }

    #[test]
    fn an_unrepresentable_name_is_reviewed_before_comparison() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        fs::create_dir_all(game(root, id)).unwrap();
        let content = instance(root, id, ContentKind::ResourcePack);

        for name in [
            "a".repeat(121),
            "CON.zip".into(),
            "nested/Forest.zip".into(),
            "Forest.\u{202e}zip".into(),
        ] {
            assert_eq!(
                review_additional_content_install(
                    ContentKind::ResourcePack,
                    &name,
                    None,
                    Some(&content),
                ),
                InstallReview::Review {
                    target: Some(InstallTarget::instance(id, ContentKind::ResourcePack).unwrap()),
                    file_name: name,
                    reason: InstallReviewReason::UnrepresentableFileName,
                }
            );
        }
    }

    #[test]
    fn a_folder_for_another_kind_is_a_target_mismatch() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        fs::create_dir_all(game(root, id)).unwrap();
        let resource = instance(root, id, ContentKind::ResourcePack);
        assert!(matches!(
            review_additional_content_install(
                ContentKind::DataPack,
                "Forest.zip",
                None,
                Some(&resource),
            ),
            InstallReview::Review {
                target: None,
                reason: InstallReviewReason::TargetMismatch,
                ..
            }
        ));
    }

    #[test]
    fn a_non_datapack_folder_does_not_describe_a_world() {
        let folder = ContentFolder {
            category: ContentCategory::ResourcePacks,
            state: ContentFolderState::Empty,
            entries: Vec::new(),
            omitted: false,
            scan_limited: false,
            skipped: 0,
        };
        let world = WorldId::new(Uuid::new_v4(), "Valley");
        let content = ExistingContent::from_world(&folder, world.clone());
        assert_eq!(content.target(), &InstallTarget::world(world));
        assert_eq!(content.state(), ExistingContentState::Unavailable);
    }

    #[test]
    fn the_review_writes_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        fs::write(packs.join("Forest.zip"), b"inert").unwrap();

        let before = tree(root);
        let content = instance(root, id, ContentKind::ResourcePack);
        for name in ["Forest.zip", "Forest", "forest.zip", "Birch.zip"] {
            let _ = review_additional_content_install(
                ContentKind::ResourcePack,
                name,
                None,
                Some(&content),
            );
        }
        assert_eq!(tree(root), before);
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

    #[test]
    fn conflict_priority_and_identity_normalization_are_exact() {
        let entries = [
            entry("Forest", ContentEntryKind::Directory),
            entry("forest.zip", ContentEntryKind::Zip),
            entry("FOREST.ZIP", ContentEntryKind::Zip),
        ];
        assert_eq!(
            find_alias("forest.zip", &entries).map(|(entry, alias)| (entry.name.as_str(), alias)),
            Some(("forest.zip", NameAlias::ExactName))
        );
        assert_eq!(
            find_alias("FOREST.zip", &entries).map(|(entry, alias)| (entry.name.as_str(), alias)),
            Some(("forest.zip", NameAlias::CaseOnly))
        );
        assert_eq!(
            find_alias(
                "Forest.zip",
                &[entry("Forest", ContentEntryKind::Directory)]
            )
            .map(|(_, alias)| alias),
            Some(NameAlias::PackIdentity)
        );
        assert!(find_alias("Birch.zip", &entries).is_none());

        assert_eq!(
            pack_identity("Forest.zip", ContentEntryKind::Zip),
            pack_identity("Forest", ContentEntryKind::Directory)
        );
        assert_ne!(
            pack_identity("Forest.jar", ContentEntryKind::File),
            pack_identity("Forest.zip", ContentEntryKind::Zip)
        );
        assert_eq!(
            pack_identity("Forest.zip", ContentEntryKind::Directory),
            "forest.zip"
        );
        assert!(NameAlias::CaseOnly.is_case_only());
        assert!(!NameAlias::ExactName.is_case_only());
        assert!(!NameAlias::PackIdentity.is_case_only());
    }
}
