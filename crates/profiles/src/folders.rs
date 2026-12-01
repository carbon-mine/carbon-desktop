/* SPDX-License-Identifier: MPL-2.0 */
//! Logical folders for the instance and world library.
//!
//! A folder is app-owned metadata in `personal/folders.json`. Filing an item
//! never renames a profile, world directory or save, copies world data or
//! changes launch preferences. Removing a folder only returns its members to
//! the ungrouped list.
use crate::{
    storage,
    targets::{save_presence, valid_label, SavePresence},
    validate_target_label, Library,
};
use serde::{de, Deserialize, Deserializer, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::Read,
    path::Path,
};
use uuid::{Uuid, Version};

const FOLDERS: &str = "folders.json";
const FOLDERS_NEXT: &str = "folders.next";
const MAX_FOLDERS_PER_SCOPE: usize = 128;
const MAX_MEMBERS_PER_FOLDER: usize = 4096;
const MAX_FOLDERS_BYTES: u64 = 4 * 1024 * 1024;
const INVALID: &str = "Saved library folders are unreadable. Preserve the library.";
const MISSING_FOLDER: &str = "This folder is no longer available. Refresh the library.";

/// Folders are separate for the two library modes and never mix members.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FolderScope {
    Instances,
    Worlds,
}

/// A typed reference to an existing library item. A world uses the shared
/// composite identity: backing instance UUID plus the exact save directory.
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FolderMember {
    Instance { id: Uuid },
    World { instance: Uuid, directory: String },
}

/// Serde's internally tagged enums ignore unknown fields, so a member is read
/// through this strict shape before it can reach validation.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMember {
    kind: String,
    #[serde(default)]
    id: Option<Uuid>,
    #[serde(default)]
    instance: Option<Uuid>,
    #[serde(default)]
    directory: Option<String>,
}

impl<'de> Deserialize<'de> for FolderMember {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawMember::deserialize(deserializer)?;
        match (raw.kind.as_str(), raw.id, raw.instance, raw.directory) {
            ("instance", Some(id), None, None) => Ok(Self::Instance { id }),
            ("world", None, Some(instance), Some(directory)) => Ok(Self::World {
                instance,
                directory,
            }),
            ("instance" | "world", ..) => {
                Err(de::Error::custom("Folder members have unexpected fields."))
            }
            (kind, ..) => Err(de::Error::unknown_variant(kind, &["instance", "world"])),
        }
    }
}

impl FolderMember {
    fn fits(&self, scope: FolderScope) -> bool {
        matches!(
            (self, scope),
            (Self::Instance { .. }, FolderScope::Instances)
                | (Self::World { .. }, FolderScope::Worlds)
        )
    }

    fn valid(&self) -> bool {
        match self {
            Self::Instance { id } => id.get_version() == Some(Version::Random),
            Self::World {
                instance,
                directory,
            } => {
                instance.get_version() == Some(Version::Random) && valid_world_directory(directory)
            }
        }
    }
}

/// A stable save directory name, never a path or a display label.
fn valid_world_directory(directory: &str) -> bool {
    valid_label(directory, 255)
        && directory != "."
        && directory != ".."
        && !directory.contains(['/', '\\'])
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Folder {
    pub id: Uuid,
    pub label: String,
    pub scope: FolderScope,
    pub members: Vec<FolderMember>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MemberResolution {
    Resolved,
    /// A partial save scan cannot prove that a world reference is missing.
    Unknown,
    Missing,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FolderEntry {
    pub member: FolderMember,
    pub resolution: MemberResolution,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FolderView {
    pub id: Uuid,
    pub label: String,
    pub scope: FolderScope,
    pub members: Vec<FolderEntry>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FolderSnapshot {
    pub revision: Option<Uuid>,
    pub folders: Vec<FolderView>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FolderAction {
    Create {
        scope: FolderScope,
        label: String,
    },
    Rename {
        id: Uuid,
        label: String,
    },
    /// Move a folder within its own scope. `index` is the destination position.
    Reorder {
        id: Uuid,
        index: usize,
    },
    /// Delete only the folder record. Members become ungrouped.
    Remove {
        id: Uuid,
    },
    /// File or move items into one folder. An item leaves its previous folder.
    File {
        id: Uuid,
        members: Vec<FolderMember>,
    },
    /// Return items to the ungrouped list without deleting anything.
    Unfile {
        id: Uuid,
        members: Vec<FolderMember>,
    },
    /// Remove references that a complete scan confirmed missing.
    PruneMissing {
        id: Uuid,
        members: Vec<FolderMember>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FolderIndex {
    version: u32,
    #[serde(default)]
    revision: Option<Uuid>,
    folders: Vec<Folder>,
}

impl Default for FolderIndex {
    fn default() -> Self {
        Self {
            version: 1,
            revision: None,
            folders: Vec::new(),
        }
    }
}

fn normalized_label(label: &str) -> Result<String, String> {
    validate_target_label(label)
        .map(str::to_owned)
        .map_err(|_| {
            "Enter a folder name from 1 to 80 characters without control characters.".into()
        })
}

fn duplicate_label(label: &str) -> String {
    format!("A folder named \"{label}\" already exists in this mode. Choose a different name.")
}

impl FolderIndex {
    fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(
                "The saved folder library version is unsupported. Preserve the library.".into(),
            );
        }
        if self
            .revision
            .is_some_and(|id| id.get_version() != Some(Version::Random))
        {
            return Err(INVALID.into());
        }
        let mut ids = HashSet::new();
        let mut labels = HashSet::new();
        let mut filed = HashSet::new();
        let mut counts: HashMap<FolderScope, usize> = HashMap::new();
        for folder in &self.folders {
            if folder.id.get_version() != Some(Version::Random)
                || !ids.insert(folder.id)
                || validate_target_label(&folder.label).ok() != Some(folder.label.as_str())
                || !labels.insert((folder.scope, folder.label.to_lowercase()))
                || folder.members.len() > MAX_MEMBERS_PER_FOLDER
            {
                return Err(INVALID.into());
            }
            let count = counts.entry(folder.scope).or_insert(0);
            *count += 1;
            if *count > MAX_FOLDERS_PER_SCOPE {
                return Err(INVALID.into());
            }
            let mut local = HashSet::new();
            for member in &folder.members {
                if !member.valid()
                    || !member.fits(folder.scope)
                    || !local.insert(member.clone())
                    || !filed.insert((folder.scope, member.clone()))
                {
                    return Err(INVALID.into());
                }
            }
        }
        Ok(())
    }

    fn position(&self, id: Uuid) -> Result<usize, String> {
        self.folders
            .iter()
            .position(|folder| folder.id == id)
            .ok_or_else(|| MISSING_FOLDER.into())
    }

    fn label_taken(&self, scope: FolderScope, label: &str, except: Option<Uuid>) -> bool {
        let label = label.to_lowercase();
        self.folders.iter().any(|folder| {
            folder.scope == scope
                && Some(folder.id) != except
                && folder.label.to_lowercase() == label
        })
    }

    fn snapshot(&self, root: &Path, library: &Library) -> FolderSnapshot {
        let mut resolver = Resolver::new(root, library);
        FolderSnapshot {
            revision: self.revision,
            folders: self
                .folders
                .iter()
                .map(|folder| FolderView {
                    id: folder.id,
                    label: folder.label.clone(),
                    scope: folder.scope,
                    members: folder
                        .members
                        .iter()
                        .map(|member| FolderEntry {
                            member: member.clone(),
                            resolution: resolver.resolve(member),
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    fn apply(
        &mut self,
        root: &Path,
        library: &Library,
        action: FolderAction,
    ) -> Result<(), String> {
        match action {
            FolderAction::Create { scope, label } => {
                let label = normalized_label(&label)?;
                if self.label_taken(scope, &label, None) {
                    return Err(duplicate_label(&label));
                }
                if self
                    .folders
                    .iter()
                    .filter(|folder| folder.scope == scope)
                    .count()
                    >= MAX_FOLDERS_PER_SCOPE
                {
                    return Err("This mode already has 128 folders.".into());
                }
                self.folders.push(Folder {
                    id: Uuid::new_v4(),
                    label,
                    scope,
                    members: Vec::new(),
                });
            }
            FolderAction::Rename { id, label } => {
                let label = normalized_label(&label)?;
                let position = self.position(id)?;
                if self.label_taken(self.folders[position].scope, &label, Some(id)) {
                    return Err(duplicate_label(&label));
                }
                self.folders[position].label = label;
            }
            FolderAction::Reorder { id, index } => {
                let position = self.position(id)?;
                let scope = self.folders[position].scope;
                let mut ordered: Vec<Folder> = self
                    .folders
                    .iter()
                    .filter(|folder| folder.scope == scope)
                    .cloned()
                    .collect();
                if index >= ordered.len() {
                    return Err("Choose a position within this mode's folders.".into());
                }
                let current = ordered
                    .iter()
                    .position(|folder| folder.id == id)
                    .ok_or(MISSING_FOLDER)?;
                let moved = ordered.remove(current);
                ordered.insert(index, moved);
                let mut ordered = ordered.into_iter();
                for folder in self
                    .folders
                    .iter_mut()
                    .filter(|folder| folder.scope == scope)
                {
                    *folder = ordered.next().ok_or(INVALID)?;
                }
            }
            FolderAction::Remove { id } => {
                let position = self.position(id)?;
                self.folders.remove(position);
            }
            FolderAction::File { id, members } => {
                let members = requested_members(members)?;
                let position = self.position(id)?;
                let scope = self.folders[position].scope;
                if members.iter().any(|member| !member.fits(scope)) {
                    return Err("This item belongs to a different library mode.".into());
                }
                let mut resolver = Resolver::new(root, library);
                if members
                    .iter()
                    .any(|member| resolver.resolve(member) != MemberResolution::Resolved)
                {
                    return Err(
                        "This item is no longer available. Refresh the library before filing it."
                            .into(),
                    );
                }
                let requested: HashSet<FolderMember> = members.iter().cloned().collect();
                let retained = self.folders[position]
                    .members
                    .iter()
                    .filter(|member| !requested.contains(*member))
                    .count();
                if retained + members.len() > MAX_MEMBERS_PER_FOLDER {
                    return Err("This folder already has 4096 items.".into());
                }
                for folder in self
                    .folders
                    .iter_mut()
                    .filter(|folder| folder.scope == scope)
                {
                    folder.members.retain(|member| !requested.contains(member));
                }
                // The target folder was filtered above but never removed.
                self.folders[position].members.extend(members);
            }
            FolderAction::Unfile { id, members } => {
                let members = requested_members(members)?;
                let position = self.position(id)?;
                if members
                    .iter()
                    .any(|member| !self.folders[position].members.contains(member))
                {
                    return Err("This item is not in that folder. Refresh the library.".into());
                }
                self.folders[position]
                    .members
                    .retain(|member| !members.contains(member));
            }
            FolderAction::PruneMissing { id, members } => {
                let members = requested_members(members)?;
                let position = self.position(id)?;
                if members
                    .iter()
                    .any(|member| !self.folders[position].members.contains(member))
                {
                    return Err("This item is not in that folder. Refresh the library.".into());
                }
                let mut resolver = Resolver::new(root, library);
                let mut removable = Vec::new();
                for member in &members {
                    match resolver.resolve(member) {
                        MemberResolution::Missing => removable.push(member.clone()),
                        MemberResolution::Unknown => {
                            return Err("Local saves could not be checked completely. Refresh the library before removing a missing item.".into());
                        }
                        MemberResolution::Resolved => {
                            return Err("This item is available again. Refresh the library before removing it.".into());
                        }
                    }
                }
                self.folders[position]
                    .members
                    .retain(|member| !removable.contains(member));
            }
        }
        Ok(())
    }
}

fn requested_members(members: Vec<FolderMember>) -> Result<Vec<FolderMember>, String> {
    if members.is_empty() {
        return Err("Choose at least one item.".into());
    }
    let mut seen = HashSet::new();
    if members
        .iter()
        .any(|member| !member.valid() || !seen.insert(member.clone()))
    {
        return Err("Choose each item once per change.".into());
    }
    Ok(members)
}

struct Resolver<'a> {
    root: &'a Path,
    library: &'a Library,
    scans: HashMap<Uuid, SavePresence>,
}

impl<'a> Resolver<'a> {
    fn new(root: &'a Path, library: &'a Library) -> Self {
        Self {
            root,
            library,
            scans: HashMap::new(),
        }
    }

    fn resolve(&mut self, member: &FolderMember) -> MemberResolution {
        match member {
            FolderMember::Instance { id } => {
                if self
                    .library
                    .profiles
                    .iter()
                    .any(|profile| profile.id == *id)
                {
                    MemberResolution::Resolved
                } else {
                    MemberResolution::Missing
                }
            }
            FolderMember::World {
                instance,
                directory,
            } => {
                if !self
                    .library
                    .profiles
                    .iter()
                    .any(|profile| profile.id == *instance)
                {
                    return MemberResolution::Missing;
                }
                let scan = self
                    .scans
                    .entry(*instance)
                    .or_insert_with(|| save_presence(self.root, *instance));
                if !scan.complete {
                    MemberResolution::Unknown
                } else if scan.worlds.contains(directory) {
                    MemberResolution::Resolved
                } else if scan.present.contains(directory) {
                    // The entry exists but is not a usable world: linked,
                    // special, incomplete or over the scan limit.
                    MemberResolution::Unknown
                } else {
                    MemberResolution::Missing
                }
            }
        }
    }
}

fn read_index(path: &Path) -> Result<FolderIndex, String> {
    if !storage::regular_file(path)? {
        return Ok(FolderIndex::default());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|_| INVALID)?
        .take(MAX_FOLDERS_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    if bytes.len() as u64 > MAX_FOLDERS_BYTES {
        return Err(
            "Saved library folders exceed the supported size. Preserve the library.".into(),
        );
    }
    let index: FolderIndex = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    index.validate()?;
    Ok(index)
}

/// Read the logical folders and resolve every reference without changing anything.
pub fn folders(root: &Path) -> Result<FolderSnapshot, String> {
    let (_lock, library) = storage::open(root)?;
    let index = read_index(&root.join("personal").join(FOLDERS))?;
    Ok(index.snapshot(root, &library))
}

/// Change folder metadata at the revision the caller observed.
pub fn change_folders(
    root: &Path,
    expected_revision: Option<Uuid>,
    action: FolderAction,
) -> Result<FolderSnapshot, String> {
    let (_lock, library) = storage::open(root)?;
    let directory = root.join("personal");
    let mut index = read_index(&directory.join(FOLDERS))?;
    if index.revision != expected_revision {
        return Err("Folders changed in another window. Refresh the library and try again.".into());
    }
    let before = index.folders.clone();
    index.apply(root, &library, action)?;
    if index.folders == before {
        return Ok(index.snapshot(root, &library));
    }
    index.revision = Some(Uuid::new_v4());
    index.validate()?;
    let bytes = serde_json::to_vec(&index).map_err(|_| "Could not encode library folders.")?;
    storage::publish(&directory, FOLDERS, FOLDERS_NEXT, &bytes)?;
    Ok(index.snapshot(root, &library))
}

#[cfg(test)]
mod tests;

/// Boundary and ordering invariants for folder metadata. Every root here is a
/// synthetic tempdir; nothing reads or writes a real user profile or world.
#[cfg(test)]
mod invariant_tests {
    use super::*;
    use crate::{change, ProfileAction, VanillaVersion};
    use std::fs;
    use std::path::{Path, PathBuf};

    fn create_instance(root: &Path, name: &str) -> Uuid {
        change(
            root,
            ProfileAction::Create {
                name: name.to_owned(),
                version: VanillaVersion::Release26_3,
                memory_mib: 2048,
                window_width: 1280,
                window_height: 720,
            },
        )
        .unwrap()
        .last()
        .unwrap()
        .id
    }

    fn folder_file(root: &Path) -> PathBuf {
        root.join("personal").join(FOLDERS)
    }

    fn profiles_file(root: &Path) -> PathBuf {
        root.join("personal/profiles.json")
    }

    fn save_root(root: &Path, id: Uuid) -> PathBuf {
        root.join("instances-v1")
            .join(id.to_string())
            .join("game/saves")
    }

    fn add_world(saves: &Path, name: &str) -> PathBuf {
        let world = saves.join(name);
        fs::create_dir_all(&world).unwrap();
        fs::write(world.join("level.dat"), b"synthetic level").unwrap();
        world
    }

    fn instance(id: Uuid) -> FolderMember {
        FolderMember::Instance { id }
    }

    fn world(instance: Uuid, directory: &str) -> FolderMember {
        FolderMember::World {
            instance,
            directory: directory.to_owned(),
        }
    }

    fn create_folder(
        root: &Path,
        revision: Option<Uuid>,
        scope: FolderScope,
        label: &str,
    ) -> FolderSnapshot {
        change_folders(
            root,
            revision,
            FolderAction::Create {
                scope,
                label: label.to_owned(),
            },
        )
        .unwrap()
    }

    fn folder_id(snapshot: &FolderSnapshot, label: &str, scope: FolderScope) -> Uuid {
        snapshot
            .folders
            .iter()
            .find(|folder| folder.label == label && folder.scope == scope)
            .unwrap()
            .id
    }

    fn labels(snapshot: &FolderSnapshot, scope: FolderScope) -> Vec<&str> {
        snapshot
            .folders
            .iter()
            .filter(|folder| folder.scope == scope)
            .map(|folder| folder.label.as_str())
            .collect()
    }

    fn resolutions(snapshot: &FolderSnapshot, id: Uuid) -> Vec<MemberResolution> {
        snapshot
            .folders
            .iter()
            .find(|folder| folder.id == id)
            .unwrap()
            .members
            .iter()
            .map(|entry| entry.resolution)
            .collect()
    }

    fn write_index(root: &Path, index: &FolderIndex) {
        fs::write(folder_file(root), serde_json::to_vec(index).unwrap()).unwrap();
    }

    #[test]
    fn folder_caps_apply_per_scope_without_a_partial_write() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let mut snapshot = FolderSnapshot {
            revision: None,
            folders: Vec::new(),
        };
        for index in 0..MAX_FOLDERS_PER_SCOPE {
            snapshot = create_folder(
                &root,
                snapshot.revision,
                FolderScope::Instances,
                &format!("Instances {index:03}"),
            );
        }
        assert_eq!(labels(&snapshot, FolderScope::Instances).len(), 128);
        assert_eq!(labels(&snapshot, FolderScope::Worlds), Vec::<&str>::new());
        let before = fs::read(folder_file(&root)).unwrap();
        let refused = change_folders(
            &root,
            snapshot.revision,
            FolderAction::Create {
                scope: FolderScope::Instances,
                label: "One more".into(),
            },
        )
        .unwrap_err();
        assert_eq!(refused, "This mode already has 128 folders.");
        assert_eq!(fs::read(folder_file(&root)).unwrap(), before);
        assert_eq!(folders(&root).unwrap(), snapshot);

        // The other scope has an independent budget and the same revision.
        let with_worlds = create_folder(&root, snapshot.revision, FolderScope::Worlds, "Worlds");
        assert_eq!(with_worlds.folders.len(), 129);
        assert_eq!(labels(&with_worlds, FolderScope::Instances).len(), 128);
    }

    #[test]
    fn member_caps_accept_the_limit_and_refuse_one_more() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let id = create_instance(&root, "Saves");
        add_world(&save_root(&root, id), "Home");
        let full = Uuid::new_v4();
        let members: Vec<FolderMember> = (0..MAX_MEMBERS_PER_FOLDER)
            .map(|index| world(id, &format!("World {index:04}")))
            .collect();
        let mut index = FolderIndex {
            version: 1,
            revision: Some(Uuid::new_v4()),
            folders: vec![Folder {
                id: full,
                label: "Full".into(),
                scope: FolderScope::Worlds,
                members: members.clone(),
            }],
        };
        write_index(&root, &index);
        let at_limit = folders(&root).unwrap();
        assert_eq!(at_limit.folders[0].members.len(), MAX_MEMBERS_PER_FOLDER);

        // Filing one more item is refused and leaves the saved bytes untouched.
        let before = fs::read(folder_file(&root)).unwrap();
        let refused = change_folders(
            &root,
            index.revision,
            FolderAction::File {
                id: full,
                members: vec![world(id, "Home")],
            },
        )
        .unwrap_err();
        assert_eq!(refused, "This folder already has 4096 items.");
        assert_eq!(fs::read(folder_file(&root)).unwrap(), before);

        // One slot freed by unfiling accepts a resolved world again.
        let unfiled = change_folders(
            &root,
            index.revision,
            FolderAction::Unfile {
                id: full,
                members: vec![members[0].clone()],
            },
        )
        .unwrap();
        assert_eq!(unfiled.folders[0].members.len(), MAX_MEMBERS_PER_FOLDER - 1);
        let filled = change_folders(
            &root,
            unfiled.revision,
            FolderAction::File {
                id: full,
                members: vec![world(id, "Home")],
            },
        )
        .unwrap();
        assert_eq!(filled.folders[0].members.len(), MAX_MEMBERS_PER_FOLDER);
        assert_eq!(
            resolutions(&filled, full).last(),
            Some(&MemberResolution::Resolved)
        );

        // An over-limit saved file fails closed instead of truncating.
        index.folders[0].members.push(world(id, "Overflow"));
        write_index(&root, &index);
        assert!(folders(&root).is_err());
    }

    #[test]
    fn reorder_moves_only_within_one_scope_and_rejects_out_of_range_indexes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let first = create_folder(&root, None, FolderScope::Instances, "Alpha");
        let second = create_folder(&root, first.revision, FolderScope::Worlds, "Nether");
        let third = create_folder(&root, second.revision, FolderScope::Instances, "Beta");
        let fourth = create_folder(&root, third.revision, FolderScope::Worlds, "End");
        let snapshot = create_folder(&root, fourth.revision, FolderScope::Instances, "Gamma");
        let alpha = folder_id(&snapshot, "Alpha", FolderScope::Instances);
        let beta = folder_id(&snapshot, "Beta", FolderScope::Instances);
        let gamma = folder_id(&snapshot, "Gamma", FolderScope::Instances);

        let moved = change_folders(
            &root,
            snapshot.revision,
            FolderAction::Reorder {
                id: alpha,
                index: 2,
            },
        )
        .unwrap();
        assert_eq!(
            labels(&moved, FolderScope::Instances),
            vec!["Beta", "Gamma", "Alpha"]
        );
        // The other scope keeps its stored order and every folder keeps its ID.
        assert_eq!(labels(&moved, FolderScope::Worlds), vec!["Nether", "End"]);
        for (id, label) in [
            (alpha, "Alpha"),
            (beta, "Beta"),
            (gamma, "Gamma"),
            (folder_id(&moved, "Nether", FolderScope::Worlds), "Nether"),
            (folder_id(&moved, "End", FolderScope::Worlds), "End"),
        ] {
            assert_eq!(
                moved
                    .folders
                    .iter()
                    .find(|folder| folder.id == id)
                    .unwrap()
                    .label,
                label
            );
        }

        let before = fs::read(folder_file(&root)).unwrap();
        for index in [3usize, usize::MAX] {
            let refused = change_folders(
                &root,
                moved.revision,
                FolderAction::Reorder { id: beta, index },
            )
            .unwrap_err();
            assert_eq!(refused, "Choose a position within this mode's folders.");
            assert_eq!(fs::read(folder_file(&root)).unwrap(), before);
        }
        let unknown = change_folders(
            &root,
            moved.revision,
            FolderAction::Reorder {
                id: Uuid::new_v4(),
                index: 0,
            },
        )
        .unwrap_err();
        assert_eq!(
            unknown,
            "This folder is no longer available. Refresh the library."
        );
        // A move to the current position is a no-op and does not bump the revision.
        let unchanged = change_folders(
            &root,
            moved.revision,
            FolderAction::Reorder {
                id: gamma,
                index: 1,
            },
        )
        .unwrap();
        assert_eq!(unchanged, moved);
        assert_eq!(folders(&root).unwrap(), moved);
    }

    #[test]
    fn rename_bounds_trim_labels_and_preserve_ids_and_members() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let id = create_instance(&root, "Saves");
        add_world(&save_root(&root, id), "Home");
        let snapshot = create_folder(&root, None, FolderScope::Instances, "Keep");
        let keep = folder_id(&snapshot, "Keep", FolderScope::Instances);
        let filled = change_folders(
            &root,
            snapshot.revision,
            FolderAction::File {
                id: keep,
                members: vec![instance(id)],
            },
        )
        .unwrap();

        let trimmed = change_folders(
            &root,
            filled.revision,
            FolderAction::Rename {
                id: keep,
                label: "  Trimmed  ".into(),
            },
        )
        .unwrap();
        assert_eq!(trimmed.folders[0].id, keep);
        assert_eq!(trimmed.folders[0].label, "Trimmed");
        assert_eq!(trimmed.folders[0].members, filled.folders[0].members);

        let longest = "a".repeat(80);
        let bounded = change_folders(
            &root,
            trimmed.revision,
            FolderAction::Rename {
                id: keep,
                label: longest.clone(),
            },
        )
        .unwrap();
        assert_eq!(bounded.folders[0].label, longest);
        let before = fs::read(folder_file(&root)).unwrap();
        for invalid in [
            "a".repeat(81),
            "   ".into(),
            "line\nbreak".into(),
            "bidi\u{202e}name".into(),
        ] {
            let refused = change_folders(
                &root,
                bounded.revision,
                FolderAction::Rename {
                    id: keep,
                    label: invalid,
                },
            )
            .unwrap_err();
            assert_eq!(
                refused,
                "Enter a folder name from 1 to 80 characters without control characters."
            );
            assert_eq!(fs::read(folder_file(&root)).unwrap(), before);
        }

        let other = create_folder(&root, bounded.revision, FolderScope::Instances, "Other");
        let before_duplicate = fs::read(folder_file(&root)).unwrap();
        let refused = change_folders(
            &root,
            other.revision,
            FolderAction::Rename {
                id: keep,
                label: "other".into(),
            },
        )
        .unwrap_err();
        assert_eq!(
            refused,
            "A folder named \"other\" already exists in this mode. Choose a different name."
        );
        assert_eq!(fs::read(folder_file(&root)).unwrap(), before_duplicate);
    }

    #[test]
    fn an_item_belongs_to_at_most_one_folder_per_mode() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let ids = ["A", "B", "C", "D"].map(|name| create_instance(&root, name));
        let profiles_before = fs::read(profiles_file(&root)).unwrap();
        let snapshot = create_folder(&root, None, FolderScope::Instances, "One");
        let one_id = folder_id(&snapshot, "One", FolderScope::Instances);
        let second_snapshot =
            create_folder(&root, snapshot.revision, FolderScope::Instances, "Two");
        let two_id = folder_id(&second_snapshot, "Two", FolderScope::Instances);
        let filed_one = change_folders(
            &root,
            second_snapshot.revision,
            FolderAction::File {
                id: one_id,
                members: vec![instance(ids[0]), instance(ids[1]), instance(ids[2])],
            },
        )
        .unwrap();
        let filled = change_folders(
            &root,
            filed_one.revision,
            FolderAction::File {
                id: two_id,
                members: vec![instance(ids[1]), instance(ids[3])],
            },
        )
        .unwrap();
        let one = filled
            .folders
            .iter()
            .find(|folder| folder.id == one_id)
            .unwrap();
        assert_eq!(
            one.members
                .iter()
                .map(|entry| entry.member.clone())
                .collect::<Vec<_>>(),
            vec![instance(ids[0]), instance(ids[2])]
        );
        let two = filled
            .folders
            .iter()
            .find(|folder| folder.id == two_id)
            .unwrap();
        assert_eq!(two.members.len(), 2);

        // The moved item is no longer owned by its previous folder.
        let refused = change_folders(
            &root,
            filled.revision,
            FolderAction::Unfile {
                id: one_id,
                members: vec![instance(ids[1])],
            },
        )
        .unwrap_err();
        assert_eq!(
            refused,
            "This item is not in that folder. Refresh the library."
        );
        // Refiling inside the same folder keeps one copy of each item.
        let refiled = change_folders(
            &root,
            filled.revision,
            FolderAction::File {
                id: one_id,
                members: vec![instance(ids[1])],
            },
        )
        .unwrap();
        for folder in [one_id, two_id] {
            let members: Vec<_> = refiled
                .folders
                .iter()
                .find(|item| item.id == folder)
                .unwrap()
                .members
                .iter()
                .map(|entry| entry.member.clone())
                .collect();
            let unique: HashSet<_> = members.iter().cloned().collect();
            assert_eq!(members.len(), unique.len());
        }
        let all: Vec<_> = refiled
            .folders
            .iter()
            .flat_map(|folder| folder.members.iter())
            .map(|entry| entry.member.clone())
            .collect();
        let unique: HashSet<_> = all.iter().cloned().collect();
        assert_eq!(all.len(), unique.len());
        for id in ids {
            assert!(unique.contains(&instance(id)));
        }
        // Filing only ever changed folder metadata.
        assert_eq!(fs::read(profiles_file(&root)).unwrap(), profiles_before);
    }

    #[test]
    fn every_mutation_refuses_a_stale_revision_without_writing() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let id = create_instance(&root, "Saves");
        add_world(&save_root(&root, id), "Home");
        let snapshot = create_folder(&root, None, FolderScope::Instances, "Local");
        let local = folder_id(&snapshot, "Local", FolderScope::Instances);
        let filled = change_folders(
            &root,
            snapshot.revision,
            FolderAction::File {
                id: local,
                members: vec![instance(id)],
            },
        )
        .unwrap();
        let observed = filled.revision;
        let renamed = change_folders(
            &root,
            observed,
            FolderAction::Rename {
                id: local,
                label: "Remote".into(),
            },
        )
        .unwrap();
        assert_ne!(renamed.revision, observed);

        let before = fs::read(folder_file(&root)).unwrap();
        let attempts = vec![
            FolderAction::Create {
                scope: FolderScope::Instances,
                label: "Late".into(),
            },
            FolderAction::Rename {
                id: local,
                label: "Late".into(),
            },
            FolderAction::Reorder {
                id: local,
                index: 0,
            },
            FolderAction::Remove { id: local },
            FolderAction::File {
                id: local,
                members: vec![instance(id)],
            },
            FolderAction::Unfile {
                id: local,
                members: vec![instance(id)],
            },
            FolderAction::PruneMissing {
                id: local,
                members: vec![instance(id)],
            },
        ];
        for action in attempts {
            let refused = change_folders(&root, observed, action).unwrap_err();
            assert_eq!(
                refused,
                "Folders changed in another window. Refresh the library and try again."
            );
            assert_eq!(fs::read(folder_file(&root)).unwrap(), before);
        }
        // Reads report the current revision without changing it.
        assert_eq!(folders(&root).unwrap(), renamed);
        let retried = change_folders(
            &root,
            renamed.revision,
            FolderAction::Rename {
                id: local,
                label: "Retried".into(),
            },
        )
        .unwrap();
        assert_eq!(retried.folders[0].label, "Retried");
        assert_eq!(retried.folders[0].members, filled.folders[0].members);
    }

    #[test]
    fn prune_removes_only_filed_members_that_a_complete_scan_confirmed_missing() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let id = create_instance(&root, "Saves");
        let saves = save_root(&root, id);
        let home = add_world(&saves, "Home");
        let gone = add_world(&saves, "Gone");
        let canary = fs::read(home.join("level.dat")).unwrap();
        let profiles_before = fs::read(profiles_file(&root)).unwrap();
        let snapshot = create_folder(&root, None, FolderScope::Worlds, "Survival");
        let survival = folder_id(&snapshot, "Survival", FolderScope::Worlds);
        let home_member = world(id, "Home");
        let gone_member = world(id, "Gone");
        let filled = change_folders(
            &root,
            snapshot.revision,
            FolderAction::File {
                id: survival,
                members: vec![home_member.clone(), gone_member.clone()],
            },
        )
        .unwrap();
        assert_eq!(
            resolutions(&filled, survival),
            vec![MemberResolution::Resolved; 2]
        );
        fs::remove_dir_all(&gone).unwrap();
        let missing = folders(&root).unwrap();
        assert_eq!(
            resolutions(&missing, survival),
            vec![MemberResolution::Resolved, MemberResolution::Missing]
        );

        let before = fs::read(folder_file(&root)).unwrap();
        for (members, expected) in [
            (Vec::new(), "Choose at least one item."),
            (
                vec![gone_member.clone(), gone_member.clone()],
                "Choose each item once per change.",
            ),
            (
                vec![world(id, "Never filed")],
                "This item is not in that folder. Refresh the library.",
            ),
            (
                vec![home_member.clone()],
                "This item is available again. Refresh the library before removing it.",
            ),
        ] {
            let refused = change_folders(
                &root,
                missing.revision,
                FolderAction::PruneMissing {
                    id: survival,
                    members,
                },
            )
            .unwrap_err();
            assert_eq!(refused, expected);
            assert_eq!(fs::read(folder_file(&root)).unwrap(), before);
        }

        // An incomplete entry is unknown, so the whole prune is refused.
        fs::remove_file(home.join("level.dat")).unwrap();
        let unknown = folders(&root).unwrap();
        assert_eq!(
            resolutions(&unknown, survival),
            vec![MemberResolution::Unknown, MemberResolution::Missing]
        );
        let refused = change_folders(
            &root,
            unknown.revision,
            FolderAction::PruneMissing {
                id: survival,
                members: vec![gone_member.clone(), home_member.clone()],
            },
        )
        .unwrap_err();
        assert_eq!(
            refused,
            "Local saves could not be checked completely. Refresh the library before removing a missing item."
        );
        assert_eq!(
            resolutions(&folders(&root).unwrap(), survival),
            vec![MemberResolution::Unknown, MemberResolution::Missing]
        );

        // Restoring the usable save lets the confirmed-missing reference go.
        fs::write(home.join("level.dat"), b"synthetic level").unwrap();
        let restored = folders(&root).unwrap();
        let pruned = change_folders(
            &root,
            restored.revision,
            FolderAction::PruneMissing {
                id: survival,
                members: vec![gone_member.clone()],
            },
        )
        .unwrap();
        assert_eq!(
            resolutions(&pruned, survival),
            vec![MemberResolution::Resolved]
        );
        assert_eq!(fs::read(home.join("level.dat")).unwrap(), canary);
        assert_eq!(fs::read(profiles_file(&root)).unwrap(), profiles_before);
        assert!(!gone.exists());
    }
}
