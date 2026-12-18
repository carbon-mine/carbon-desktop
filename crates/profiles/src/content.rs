/* SPDX-License-Identifier: MPL-2.0 */
//! Read-only inventory of instance resource/shader packs and one world's data packs.
//!
//! The scan is deliberately narrow. It resolves one existing personal profile's
//! own game directory, or a selected save within it, and
//! never opens an archive or writes a file. Display labels are bounded and
//! carry no directory path.
use crate::WorldId;
use cap_fs_ext::DirExt;
use cap_std::fs::{Dir, Metadata};
use carbon_compat::ContentKind;
use serde::{Deserialize, Serialize};
use std::{ffi::OsStr, io, path::Path};
use uuid::Uuid;

/// At most this many displayable entries are returned for each folder.
const MAX_CONTENT_ENTRIES: usize = 256;
/// Display labels are bounded independently of the filesystem name limit.
const MAX_CONTENT_NAME_CHARS: usize = 120;
/// Read one entry past the display cap so a folder just over it is still
/// fully observed; beyond this the scan reports itself as limited.
const MAX_CONTENT_SCAN: usize = MAX_CONTENT_ENTRIES + 1;
const PROFILE_UNAVAILABLE: &str =
    "This personal profile is unavailable. Reload the profile library.";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ContentCategory {
    ResourcePacks,
    ShaderPacks,
    DataPacks,
}

impl ContentCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::ResourcePacks => "Resource packs",
            Self::ShaderPacks => "Shader packs",
            Self::DataPacks => "Data packs",
        }
    }

    /// The destination category for an additional catalog kind, if any.
    ///
    /// Mods, modpacks and plugins have no folder in this inventory.
    pub fn for_kind(kind: ContentKind) -> Option<Self> {
        match kind {
            ContentKind::ResourcePack => Some(Self::ResourcePacks),
            ContentKind::ShaderPack => Some(Self::ShaderPacks),
            ContentKind::DataPack => Some(Self::DataPacks),
            ContentKind::Mod | ContentKind::Modpack | ContentKind::Plugin => None,
        }
    }

    pub(crate) fn folder_name(self) -> &'static str {
        match self {
            Self::ResourcePacks => "resourcepacks",
            Self::ShaderPacks => "shaderpacks",
            Self::DataPacks => "datapacks",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ContentEntryKind {
    Directory,
    Zip,
    File,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContentEntry {
    /// A bounded display label. Never a path, archive member or file body.
    pub name: String,
    pub kind: ContentEntryKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ContentFolderState {
    /// The folder exists and produced at least one observed directory entry.
    Listed,
    /// The folder exists and contains no directory entries.
    Empty,
    /// The folder does not exist.
    Missing,
    /// The folder could not be listed safely, so no entries are reported.
    Unavailable,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContentFolder {
    pub category: ContentCategory,
    pub state: ContentFolderState,
    pub entries: Vec<ContentEntry>,
    /// More displayable entries were observed than `entries` reports.
    pub omitted: bool,
    /// The scan stopped at its observation limit, so the folder may hold more.
    pub scan_limited: bool,
    /// Entries observed but not reported because their name or kind is unsupported.
    ///
    /// A non-zero count means absence from `entries` proves nothing.
    #[serde(default)]
    pub skipped: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ContentRootState {
    Present,
    Missing,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContentInventory {
    pub game_root: ContentRootState,
    pub folders: Vec<ContentFolder>,
}

impl ContentInventory {
    fn missing() -> Self {
        Self {
            game_root: ContentRootState::Missing,
            folders: [ContentCategory::ResourcePacks, ContentCategory::ShaderPacks]
                .into_iter()
                .map(|category| ContentFolder::absent(category, ContentFolderState::Missing))
                .collect(),
        }
    }

    /// The one folder for a category, if this inventory contains it.
    pub fn folder(&self, category: ContentCategory) -> Option<&ContentFolder> {
        self.folders
            .iter()
            .find(|folder| folder.category == category)
    }
}

impl ContentFolder {
    fn absent(category: ContentCategory, state: ContentFolderState) -> Self {
        Self {
            category,
            state,
            entries: Vec::new(),
            omitted: false,
            scan_limited: false,
            skipped: 0,
        }
    }

    /// Whether this listing is a complete record of the folder's entries.
    ///
    /// `Missing` and `Empty` are complete. `Listed` is complete only when nothing
    /// was omitted, truncated or skipped. `Unavailable` is never complete.
    pub fn is_complete(&self) -> bool {
        matches!(
            self.state,
            ContentFolderState::Listed | ContentFolderState::Empty | ContentFolderState::Missing
        ) && !self.omitted
            && !self.scan_limited
            && self.skipped == 0
    }
}

/// Inventory only the top-level `resourcepacks` and `shaderpacks` folders below
/// one known personal profile's existing `game` directory.
///
/// A missing game root is reported as `Missing`, not created. A linked or
/// reparse-point path in the profile chain is refused. A linked category folder
/// is reported as `Unavailable`. Regular `.zip` files are classified as `Zip`
/// without opening them; all other ordinary files are `File`.
pub fn content_inventory(root: &Path, id: Uuid) -> Result<ContentInventory, String> {
    // Read only an initialized library. This operation never creates the root,
    // personal directory, game directory or a lock file.
    if crate::existing_profile(root, id)?.is_none() {
        return Err(PROFILE_UNAVAILABLE.into());
    }
    content_inventory_locked(root, id)
}

/// Inventory one instance while the caller already holds the personal-library
/// writer lock and has validated `id` against that locked index.
///
/// This never opens `profiles.lock`, so it is safe inside a writer-locked
/// scope. It performs no index validation of its own: every caller without the
/// lock must use [`content_inventory`], which keeps the authoritative guard.
pub(crate) fn content_inventory_locked(root: &Path, id: Uuid) -> Result<ContentInventory, String> {
    let Some(game) = game_root(root, id)? else {
        return Ok(ContentInventory::missing());
    };
    Ok(ContentInventory {
        game_root: ContentRootState::Present,
        folders: [ContentCategory::ResourcePacks, ContentCategory::ShaderPacks]
            .into_iter()
            .map(|category| read_folder(&game, category))
            .collect(),
    })
}

/// Resolve the established instance game path through ordinary directories.
/// Every component is checked without following a link or reparse point.
fn game_root(root: &Path, id: Uuid) -> Result<Option<Dir>, String> {
    let mut directory = Dir::open_ambient_dir(root, cap_std::ambient_authority())
        .map_err(|_| PROFILE_UNAVAILABLE)?;
    for name in ["instances-v1", &id.to_string(), "game"] {
        match ordinary_child(&directory, name) {
            Ok(child) => directory = child,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(PROFILE_UNAVAILABLE.into()),
        }
    }
    Ok(Some(directory))
}

/// Whether metadata describes an ordinary entry: no link and, on Windows, no
/// reparse point of any kind.
pub(crate) fn ordinary(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use cap_std::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !metadata.is_symlink()
}

fn ordinary_child(parent: &Dir, name: &str) -> io::Result<Dir> {
    // Check reparse points of all kinds on Windows. The subsequent no-follow
    // open pins the child so enumeration does not resolve its ancestors again.
    let metadata = parent.symlink_metadata(name)?;
    if !metadata.is_dir() || !ordinary(&metadata) {
        return Err(io::Error::other("Expected an ordinary directory"));
    }
    let child = parent.open_dir_nofollow(name)?;
    if !ordinary(&child.dir_metadata()?) {
        return Err(io::Error::other("Expected an ordinary directory"));
    }
    Ok(child)
}

/// List local entries directly under one existing save's `datapacks` directory.
/// A label, saved server, or absent world never authorizes a filesystem path.
pub fn world_data_packs(root: &Path, world: &WorldId) -> Result<ContentFolder, String> {
    if crate::existing_profile(root, world.instance)?.is_none() {
        return Err(PROFILE_UNAVAILABLE.into());
    }
    world_data_packs_locked(root, world)
}

/// List one world's data packs while the caller already holds the
/// personal-library writer lock and has validated `world.instance` against
/// that locked index.
///
/// This never opens `profiles.lock`, so it is safe inside a writer-locked
/// scope. It performs no index validation of its own: every caller without the
/// lock must use [`world_data_packs`], which keeps the authoritative guard.
pub(crate) fn world_data_packs_locked(
    root: &Path,
    world: &WorldId,
) -> Result<ContentFolder, String> {
    const UNAVAILABLE: &str = "This world is unavailable. Refresh the world library.";
    let saves = game_root(root, world.instance)?
        .and_then(|game| ordinary_child(&game, "saves").ok())
        .ok_or(UNAVAILABLE)?;
    if !crate::targets::valid_label(&world.directory, 255) {
        return Err(UNAVAILABLE.into());
    }
    // Admit and open the exact name through the same pinned directory. The
    // exact comparison matters even when the filesystem accepts case aliases.
    for entry in saves
        .entries()
        .map_err(|_| UNAVAILABLE)?
        .take(crate::targets::MAX_WORLD_ENTRIES)
    {
        if entry.map_err(|_| UNAVAILABLE)?.file_name() == OsStr::new(&world.directory) {
            let save = ordinary_child(&saves, &world.directory).map_err(|_| UNAVAILABLE)?;
            let level = save
                .symlink_metadata("level.dat")
                .map_err(|_| UNAVAILABLE)?;
            if level.is_file() && ordinary(&level) {
                return Ok(read_folder(&save, ContentCategory::DataPacks));
            }
            break;
        }
    }
    Err(UNAVAILABLE.into())
}

fn read_folder(parent: &Dir, category: ContentCategory) -> ContentFolder {
    match ordinary_child(parent, category.folder_name()) {
        Ok(dir) => scan_folder(&dir, category),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            ContentFolder::absent(category, ContentFolderState::Missing)
        }
        Err(_) => ContentFolder::absent(category, ContentFolderState::Unavailable),
    }
}

fn scan_folder(dir: &Dir, category: ContentCategory) -> ContentFolder {
    let entries = match dir.entries() {
        Ok(entries) => entries,
        Err(_) => return ContentFolder::absent(category, ContentFolderState::Unavailable),
    };
    let mut items = Vec::new();
    let mut observed = 0usize;
    let mut skipped = 0usize;
    let mut scan_limited = false;
    for entry in entries {
        if observed == MAX_CONTENT_SCAN {
            scan_limited = true;
            break;
        }
        let Ok(entry) = entry else {
            return ContentFolder::absent(category, ContentFolderState::Unavailable);
        };
        observed += 1;
        let Ok(name) = entry.file_name().into_string() else {
            skipped += 1;
            continue;
        };
        let Ok(metadata) = entry.metadata() else {
            return ContentFolder::absent(category, ContentFolderState::Unavailable);
        };
        if !ordinary(&metadata) {
            // Links, reparse points and special files are skipped without being
            // followed. They never become display entries.
            skipped += 1;
            continue;
        }
        let kind = if metadata.is_dir() {
            ContentEntryKind::Directory
        } else if metadata.is_file() {
            if Path::new(&name)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
            {
                ContentEntryKind::Zip
            } else {
                ContentEntryKind::File
            }
        } else {
            skipped += 1;
            continue;
        };
        let Some(name) = display_name(&name) else {
            skipped += 1;
            continue;
        };
        items.push(ContentEntry {
            name: name.to_owned(),
            kind,
        });
    }
    items.sort_by(|left, right| left.name.cmp(&right.name));
    let omitted = items.len() > MAX_CONTENT_ENTRIES;
    if omitted {
        items.truncate(MAX_CONTENT_ENTRIES);
    }
    ContentFolder {
        category,
        state: if observed == 0 {
            ContentFolderState::Empty
        } else {
            ContentFolderState::Listed
        },
        entries: items,
        omitted,
        scan_limited,
        skipped,
    }
}

/// A display label is the direct entry name, bounded and free of path
/// separators, control characters and directional formatting marks.
pub(crate) fn display_name(name: &str) -> Option<&str> {
    if name == "." || name == ".." || name.contains(['/', '\\']) {
        return None;
    }
    crate::targets::valid_label(name, MAX_CONTENT_NAME_CHARS).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    fn profile(root: &Path) -> Uuid {
        crate::seed_review_library(root, false).unwrap();
        crate::list(root).unwrap()[0].id
    }

    fn game(root: &Path, id: Uuid) -> PathBuf {
        root.join("instances-v1").join(id.to_string()).join("game")
    }

    fn names(folder: &ContentFolder) -> Vec<&str> {
        folder
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect()
    }

    fn save(root: &Path, instance: Uuid, directory: &str) -> PathBuf {
        let save = game(root, instance).join("saves").join(directory);
        fs::create_dir_all(&save).unwrap();
        fs::write(save.join("level.dat"), b"synthetic save marker").unwrap();
        save
    }

    #[test]
    fn locked_instance_inventory_skips_the_lock_but_stays_fresh() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        fs::write(packs.join("Forest.zip"), b"inert").unwrap();

        let recorded = content_inventory(root, id).unwrap();
        let (_lock, _library) = crate::storage::open(root).unwrap();

        // The locked entry point never re-enters profiles.lock.
        let locked = content_inventory_locked(root, id).unwrap();
        assert_eq!(locked, recorded);

        // It reads the destination as it is now, not a cached snapshot.
        fs::write(packs.join("Birch.zip"), b"inert").unwrap();
        let fresh = content_inventory_locked(root, id).unwrap();
        assert_ne!(fresh, recorded);
        assert_eq!(
            names(fresh.folder(ContentCategory::ResourcePacks).unwrap()),
            ["Birch.zip", "Forest.zip"]
        );

        // Callers without the writer lock still meet the authoritative guard.
        assert_eq!(
            content_inventory(root, id).unwrap_err(),
            "The personal library is in use. Try again shortly."
        );
    }

    #[test]
    fn locked_world_inventory_skips_the_lock_but_stays_fresh() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let instance = profile(root);
        let world = WorldId::new(instance, "Valley");
        let packs = save(root, instance, &world.directory).join("datapacks");
        fs::create_dir(&packs).unwrap();
        fs::write(packs.join("Forest.zip"), b"inert").unwrap();

        let recorded = world_data_packs(root, &world).unwrap();
        let (_lock, _library) = crate::storage::open(root).unwrap();

        let locked = world_data_packs_locked(root, &world).unwrap();
        assert_eq!(locked, recorded);

        fs::write(packs.join("Birch.zip"), b"inert").unwrap();
        let fresh = world_data_packs_locked(root, &world).unwrap();
        assert_ne!(fresh, recorded);
        assert_eq!(names(&fresh), ["Birch.zip", "Forest.zip"]);

        assert_eq!(
            world_data_packs(root, &world).unwrap_err(),
            "The personal library is in use. Try again shortly."
        );
    }

    #[test]
    fn data_packs_follow_the_exact_world_and_instance_without_reading_pack_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        crate::seed_review_library(root, true).unwrap();
        let profiles = crate::list(root).unwrap();
        let (first, second) = (profiles[0].id, profiles[1].id);
        for (instance, directory, pack) in [
            (first, "Valley", "rivers.zip"),
            (first, "Peaks", "snow.ZIP"),
            (second, "Valley", "sand.zip"),
        ] {
            let packs = save(root, instance, directory).join("datapacks");
            fs::create_dir(&packs).unwrap();
            fs::write(packs.join(pack), b"inert non-archive").unwrap();
            fs::create_dir(packs.join("local pack")).unwrap();
        }
        crate::change_instance_targets(
            root,
            first,
            None,
            crate::TargetAction::LabelWorld {
                directory: "Valley".into(),
                label: Some("Friendly valley".into()),
            },
        )
        .unwrap();
        for (instance, directory, pack) in [
            (first, "Valley", "rivers.zip"),
            (first, "Peaks", "snow.ZIP"),
            (second, "Valley", "sand.zip"),
        ] {
            let inventory = world_data_packs(root, &WorldId::new(instance, directory)).unwrap();
            assert_eq!(inventory.category, ContentCategory::DataPacks);
            assert_eq!(inventory.state, ContentFolderState::Listed);
            assert_eq!(inventory.entries.len(), 2);
            assert!(inventory.entries.contains(&ContentEntry {
                name: pack.into(),
                kind: ContentEntryKind::Zip
            }));
        }
        for directory in [
            "Friendly valley",
            "valley",
            "../Valley",
            "Peaks/datapacks",
            "",
        ] {
            assert!(world_data_packs(root, &WorldId::new(first, directory)).is_err());
        }
        assert!(world_data_packs(root, &WorldId::new(Uuid::new_v4(), "Valley")).is_err());
    }

    #[test]
    fn a_world_needs_an_ordinary_save_marker_and_absent_data_packs_stay_absent() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let instance = profile(root);
        let id = WorldId::new(instance, "Valley");
        let dir = save(root, instance, &id.directory);
        let packs = dir.join("datapacks");
        assert_eq!(
            world_data_packs(root, &id).unwrap().state,
            ContentFolderState::Missing
        );
        assert!(!packs.exists());
        fs::create_dir(&packs).unwrap();
        assert_eq!(
            world_data_packs(root, &id).unwrap().state,
            ContentFolderState::Empty
        );
        for n in 0..MAX_CONTENT_SCAN + 2 {
            fs::write(packs.join(format!("pack{n}.zip")), []).unwrap();
        }
        let limited = world_data_packs(root, &id).unwrap();
        assert!(limited.omitted && limited.scan_limited);
        assert_eq!(limited.entries.len(), MAX_CONTENT_ENTRIES);
        fs::remove_file(dir.join("level.dat")).unwrap();
        assert!(world_data_packs(root, &id).is_err());
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn a_linked_world_data_pack_folder_never_supplies_entries() {
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let instance = profile(temp.path());
        let id = WorldId::new(instance, "Valley");
        let packs = save(temp.path(), instance, &id.directory).join("datapacks");
        fs::write(outside.path().join("outside.zip"), b"inert").unwrap();
        #[cfg(windows)]
        assert!(link_directory(outside.path(), &packs));
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path(), &packs).unwrap();
        let folder = world_data_packs(temp.path(), &id).unwrap();
        assert_eq!(folder.state, ContentFolderState::Unavailable);
        assert!(folder.entries.is_empty());
    }

    /// Create a directory link without requiring elevation. A junction is a
    /// reparse point and is refused exactly like a symbolic link.
    #[cfg(windows)]
    fn link_directory(target: &Path, link: &Path) -> bool {
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return true;
        }
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    #[test]
    fn refuses_unknown_linked_or_non_directory_instance_paths() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        assert!(content_inventory(root, Uuid::new_v4()).is_err());
        // The read must not initialize any profile or instance directory.
        assert!(!root.join("personal").exists());
        assert!(!root.join("instances-v1").exists());

        let id = profile(root);
        assert!(content_inventory(root, Uuid::new_v4()).is_err());
        let unequipped = content_inventory(root, id).unwrap();
        assert_eq!(unequipped.game_root, ContentRootState::Missing);
        assert!(!root.join("instances-v1").exists());

        let instance = root.join("instances-v1").join(id.to_string());
        fs::create_dir_all(instance.parent().unwrap()).unwrap();
        fs::write(&instance, b"not a directory").unwrap();
        assert!(content_inventory(root, id).is_err());
        assert_eq!(fs::read(&instance).unwrap(), b"not a directory");
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_instance_root_is_refused_without_reading_outside_content() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        fs::create_dir_all(outside.path().join("game/resourcepacks")).unwrap();
        fs::write(
            outside.path().join("game/resourcepacks/Outside.zip"),
            b"outside",
        )
        .unwrap();
        fs::create_dir_all(root.join("instances-v1")).unwrap();
        symlink(
            outside.path().join("game"),
            root.join("instances-v1").join(id.to_string()),
        )
        .unwrap();
        assert!(content_inventory(root, id).is_err());
        assert!(
            fs::symlink_metadata(root.join("instances-v1").join(id.to_string()))
                .unwrap()
                .is_symlink()
        );
        assert_eq!(
            fs::read(outside.path().join("game/resourcepacks/Outside.zip")).unwrap(),
            b"outside"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_junction_instance_root_is_refused_without_following_it() {
        use std::os::windows::fs::MetadataExt;
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        fs::create_dir_all(outside.path().join("game/resourcepacks")).unwrap();
        fs::write(
            outside.path().join("game/resourcepacks/Outside.zip"),
            b"outside",
        )
        .unwrap();
        fs::create_dir_all(root.join("instances-v1")).unwrap();
        let instance = root.join("instances-v1").join(id.to_string());
        if !link_directory(&outside.path().join("game"), &instance) {
            eprintln!("skipping Windows junction check: this host cannot create a junction");
            return;
        }
        assert_ne!(
            fs::symlink_metadata(&instance).unwrap().file_attributes() & 0x400,
            0
        );
        assert!(content_inventory(root, id).is_err());
        assert_eq!(
            fs::read(outside.path().join("game/resourcepacks/Outside.zip")).unwrap(),
            b"outside"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_junction_category_folder_is_unavailable_without_following_it() {
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let game = game(root, id);
        fs::create_dir_all(&game).unwrap();
        fs::create_dir_all(outside.path().join("packs")).unwrap();
        fs::write(outside.path().join("packs/Outside.zip"), b"outside").unwrap();
        let packs = game.join("resourcepacks");
        if !link_directory(&outside.path().join("packs"), &packs) {
            eprintln!("skipping Windows junction check: this host cannot create a junction");
            return;
        }
        let inventory = content_inventory(root, id).unwrap();
        let folder = &inventory.folders[0];
        assert_eq!(folder.state, ContentFolderState::Unavailable);
        assert!(folder.entries.is_empty());
        assert!(!folder.omitted);
        assert!(!folder.scan_limited);
        assert_eq!(
            fs::read(outside.path().join("packs/Outside.zip")).unwrap(),
            b"outside"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_category_folder_is_unavailable_without_following_it() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let game = game(root, id);
        fs::create_dir_all(&game).unwrap();
        fs::create_dir_all(outside.path().join("packs")).unwrap();
        fs::write(outside.path().join("packs/Outside.zip"), b"outside").unwrap();
        symlink(outside.path().join("packs"), game.join("resourcepacks")).unwrap();

        let inventory = content_inventory(root, id).unwrap();
        let folder = &inventory.folders[0];
        assert_eq!(folder.state, ContentFolderState::Unavailable);
        assert!(folder.entries.is_empty());
        assert_eq!(
            fs::read(outside.path().join("packs/Outside.zip")).unwrap(),
            b"outside"
        );
    }

    #[test]
    fn lists_only_each_profiles_own_top_level_categories() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let first = profile(root);
        let second = crate::change(
            root,
            crate::ProfileAction::Create {
                name: "Second instance".into(),
                version: crate::VanillaVersion::Release1_21_1,
                memory_mib: 2048,
                window_width: 1280,
                window_height: 720,
            },
        )
        .unwrap()
        .last()
        .unwrap()
        .id;
        assert_ne!(first, second);

        let first_game = game(root, first);
        fs::create_dir_all(first_game.join("resourcepacks/nested")).unwrap();
        fs::create_dir_all(first_game.join("shaderpacks")).unwrap();
        fs::write(first_game.join("resourcepacks/One.zip"), b"contents").unwrap();
        fs::write(first_game.join("resourcepacks/Notes.txt"), b"contents").unwrap();
        fs::write(
            first_game.join("resourcepacks/nested/Inner.zip"),
            b"contents",
        )
        .unwrap();
        fs::write(first_game.join("shaderpacks/Soft.ZIP"), b"contents").unwrap();

        let second_game = game(root, second);
        fs::create_dir_all(second_game.join("resourcepacks")).unwrap();
        fs::write(second_game.join("resourcepacks/Two.zip"), b"contents").unwrap();

        let first_inventory = content_inventory(root, first).unwrap();
        assert_eq!(first_inventory.game_root, ContentRootState::Present);
        assert_eq!(first_inventory.folders.len(), 2);
        let packs = &first_inventory.folders[0];
        assert_eq!(packs.category, ContentCategory::ResourcePacks);
        assert_eq!(packs.state, ContentFolderState::Listed);
        assert_eq!(names(packs), ["Notes.txt", "One.zip", "nested"]);
        assert_eq!(
            packs
                .entries
                .iter()
                .map(|entry| entry.kind)
                .collect::<Vec<_>>(),
            [
                ContentEntryKind::File,
                ContentEntryKind::Zip,
                ContentEntryKind::Directory
            ]
        );
        assert!(!packs.omitted);
        assert!(!packs.scan_limited);
        let shaders = &first_inventory.folders[1];
        assert_eq!(shaders.category, ContentCategory::ShaderPacks);
        assert_eq!(names(shaders), ["Soft.ZIP"]);
        assert_eq!(shaders.entries[0].kind, ContentEntryKind::Zip);

        let second_inventory = content_inventory(root, second).unwrap();
        let second_packs = &second_inventory.folders[0];
        assert_eq!(names(second_packs), ["Two.zip"]);
        assert_eq!(second_packs.entries[0].kind, ContentEntryKind::Zip);
        assert_eq!(
            second_inventory.folders[1].state,
            ContentFolderState::Missing
        );
        assert!(!names(second_packs).contains(&"One.zip"));
    }

    #[test]
    fn distinguishes_missing_and_empty_folders_without_writing() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);

        let absent_root = content_inventory(root, id).unwrap();
        assert_eq!(absent_root.game_root, ContentRootState::Missing);
        assert_eq!(absent_root.folders[0].state, ContentFolderState::Missing);
        assert_eq!(absent_root.folders[1].state, ContentFolderState::Missing);
        assert!(!root.join("instances-v1").exists());

        fs::create_dir_all(game(root, id)).unwrap();
        let missing = content_inventory(root, id).unwrap();
        assert_eq!(missing.game_root, ContentRootState::Present);
        assert_eq!(missing.folders[0].state, ContentFolderState::Missing);
        assert_eq!(missing.folders[1].state, ContentFolderState::Missing);

        fs::create_dir_all(game(root, id).join("resourcepacks")).unwrap();
        let empty = content_inventory(root, id).unwrap();
        assert_eq!(empty.folders[0].state, ContentFolderState::Empty);
        assert!(empty.folders[0].entries.is_empty());
        assert_eq!(empty.folders[1].state, ContentFolderState::Missing);
        assert_eq!(
            fs::read_dir(game(root, id).join("resourcepacks"))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn bounds_entries_and_reports_that_the_list_omits_the_rest() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        for index in 0..=MAX_CONTENT_ENTRIES {
            fs::write(packs.join(format!("{index:04}.zip")), b"contents").unwrap();
        }
        let inventory = content_inventory(root, id).unwrap();
        let folder = &inventory.folders[0];
        assert_eq!(folder.state, ContentFolderState::Listed);
        assert!(folder.omitted);
        // One entry beyond the display cap is still a complete observation.
        assert!(!folder.scan_limited);
        assert_eq!(folder.entries.len(), MAX_CONTENT_ENTRIES);
        assert_eq!(folder.entries[0].name, "0000.zip");
        assert_eq!(
            folder.entries[MAX_CONTENT_ENTRIES - 1].name,
            format!("{:04}.zip", MAX_CONTENT_ENTRIES - 1)
        );
        assert!(folder
            .entries
            .iter()
            .all(|entry| entry.kind == ContentEntryKind::Zip));
    }

    #[test]
    fn a_stopped_scan_is_distinct_from_omitted_display_entries() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        // Every name exceeds the display bound, so the scan reaches its
        // observation limit while nothing is omitted from the reported list.
        let long = "n".repeat(MAX_CONTENT_NAME_CHARS);
        for index in 0..=MAX_CONTENT_SCAN {
            fs::write(packs.join(format!("{long}{index}")), b"contents").unwrap();
        }
        let inventory = content_inventory(root, id).unwrap();
        let folder = &inventory.folders[0];
        assert_eq!(folder.state, ContentFolderState::Listed);
        assert!(!folder.omitted);
        assert!(folder.scan_limited);
        assert!(folder.entries.is_empty());
    }

    #[test]
    fn display_labels_are_bounded_and_reject_path_or_directional_text() {
        assert!(display_name(&"a".repeat(MAX_CONTENT_NAME_CHARS)).is_some());
        assert!(display_name(&"a".repeat(MAX_CONTENT_NAME_CHARS + 1)).is_none());
        assert!(display_name("bad\u{202e}name.zip").is_none());
        assert!(display_name("bad\nname.zip").is_none());
        assert!(display_name("nested/name.zip").is_none());
        assert!(display_name("nested\\name.zip").is_none());
        assert!(display_name(".").is_none());
        assert!(display_name("..").is_none());
    }

    #[test]
    fn serialized_inventory_never_discloses_the_root_path_or_pack_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        fs::write(packs.join("Readable.zip"), b"SECRET PACK BYTES").unwrap();
        fs::write(packs.join("Plain.mcpack"), b"SECRET PACK BYTES").unwrap();

        let inventory = content_inventory(root, id).unwrap();
        let json = serde_json::to_string(&inventory).unwrap();
        assert!(json.contains("Readable.zip"));
        assert!(json.contains("\"zip\""));
        assert!(json.contains("\"file\""));
        assert!(!json.contains("SECRET PACK BYTES"));
        assert!(!json.contains("instances-v1"));
        let escaped_root = root.to_string_lossy().replace('\\', "\\\\");
        assert!(!json.contains(escaped_root.as_str()));
        assert!(inventory.folders[0]
            .entries
            .iter()
            .all(|entry| !entry.name.contains(['/', '\\'])));
        let kinds: Vec<_> = inventory.folders[0]
            .entries
            .iter()
            .map(|entry| entry.kind)
            .collect();
        assert!(kinds.contains(&ContentEntryKind::Zip));
        assert!(kinds.contains(&ContentEntryKind::File));
    }

    #[test]
    fn additional_kinds_map_to_their_existing_folder_vocabulary() {
        assert_eq!(
            ContentCategory::for_kind(ContentKind::ResourcePack),
            Some(ContentCategory::ResourcePacks)
        );
        assert_eq!(
            ContentCategory::for_kind(ContentKind::ShaderPack),
            Some(ContentCategory::ShaderPacks)
        );
        assert_eq!(
            ContentCategory::for_kind(ContentKind::DataPack),
            Some(ContentCategory::DataPacks)
        );
        for kind in [ContentKind::Mod, ContentKind::Modpack, ContentKind::Plugin] {
            assert_eq!(ContentCategory::for_kind(kind), None, "{kind}");
        }
    }

    #[test]
    fn skipped_entries_are_counted_and_make_the_listing_incomplete() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let packs = game(root, id).join("resourcepacks");
        fs::create_dir_all(&packs).unwrap();
        let long = format!("{}.zip", "n".repeat(MAX_CONTENT_NAME_CHARS));
        fs::write(packs.join(&long), []).unwrap();

        let inventory = content_inventory(root, id).unwrap();
        let folder = inventory.folder(ContentCategory::ResourcePacks).unwrap();
        assert_eq!(folder.state, ContentFolderState::Listed);
        assert_eq!(folder.skipped, 1);
        assert!(folder.entries.is_empty());
        assert!(!folder.omitted);
        assert!(!folder.scan_limited);
        assert!(!folder.is_complete());
        assert_eq!(
            inventory
                .folder(ContentCategory::ShaderPacks)
                .unwrap()
                .state,
            ContentFolderState::Missing
        );
        assert!(inventory
            .folder(ContentCategory::ShaderPacks)
            .unwrap()
            .is_complete());
    }

    #[test]
    fn a_listing_without_skipped_deserializes_and_each_incomplete_flag_is_distinct() {
        let folder: ContentFolder = serde_json::from_str(
            r#"{"category":"resourcePacks","state":"listed","entries":[],"omitted":false,"scanLimited":false}"#,
        )
        .unwrap();
        assert_eq!(folder.skipped, 0);
        assert!(folder.is_complete());

        assert!(ContentFolder {
            state: ContentFolderState::Empty,
            ..folder.clone()
        }
        .is_complete());
        assert!(ContentFolder {
            state: ContentFolderState::Missing,
            ..folder.clone()
        }
        .is_complete());
        for incomplete in [
            ContentFolder {
                state: ContentFolderState::Unavailable,
                ..folder.clone()
            },
            ContentFolder {
                omitted: true,
                ..folder.clone()
            },
            ContentFolder {
                scan_limited: true,
                ..folder.clone()
            },
            ContentFolder {
                skipped: 1,
                ..folder.clone()
            },
        ] {
            assert!(!incomplete.is_complete(), "{incomplete:?}");
        }
    }
}
