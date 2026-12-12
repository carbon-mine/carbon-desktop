/* SPDX-License-Identifier: MPL-2.0 */
//! Passive launch-target inventory and per-instance preferences.
use crate::{storage, ServerAddress};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};
use uuid::{Uuid, Version};

const MAX_WORLD_LABELS: usize = 64;
pub(super) const MAX_WORLD_ENTRIES: usize = 4096;
// Destinations have no product-count cap; the whole preference document stays
// within the bounded personal-metadata ceiling so one atomic rename can publish it.
const MAX_PREFERENCE_BYTES: u64 = storage::MAX_INDEX_BYTES;
const SCAN_INCOMPLETE: &str =
    "Some local saves could not be checked safely. Refresh before choosing a local save.";
const SCAN_OVER_LIMIT: &str = "This instance has too many save directory entries to list safely.";

fn preference_too_large() -> String {
    format!(
        "Saved launch targets are larger than the {} MiB instance metadata limit. Remove destinations or labels before retrying.",
        MAX_PREFERENCE_BYTES / (1024 * 1024)
    )
}

/// A save directory under this instance's game/saves, or an independent launcher destination.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "camelCase")]
pub enum TargetKey {
    World(String),
    Server(Uuid),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalWorld {
    pub key: TargetKey,
    pub name: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedDestination {
    pub id: Uuid,
    pub name: String,
    pub address: ServerAddress,
}

#[derive(Debug)]
pub struct InstanceTargets {
    pub revision: Option<Uuid>,
    pub worlds: Vec<LocalWorld>,
    pub destinations: Vec<SavedDestination>,
    pub selected: Option<TargetKey>,
    /// Set when local save entries could not all be checked. Save targets then stay locked
    /// until a later read completes, while destinations remain usable.
    pub world_issue: Option<String>,
    /// Custom labels whose folders were confirmed absent by a complete scan.
    pub missing_labels: BTreeMap<String, String>,
}

pub enum TargetAction {
    Select(Option<TargetKey>),
    SaveDestination {
        id: Option<Uuid>,
        name: String,
        address: ServerAddress,
    },
    RemoveDestination(Uuid),
    LabelWorld {
        directory: String,
        label: Option<String>,
    },
    /// Add several local-server destinations in one transaction. The opt-in
    /// `servers.dat` import uses this so a refused import publishes nothing.
    ImportDestinations(Vec<SavedDestination>),
    /// Remove a label only if the folder is still confirmed missing. This is the
    /// stale-cleanup-safe counterpart to `LabelWorld { label: None }`.
    ForgetMissingLabel(String),
}

#[derive(Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Preferences {
    revision: Option<Uuid>,
    selected: Option<TargetKey>,
    destinations: Vec<SavedDestination>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    world_labels: BTreeMap<String, String>,
}

pub(crate) fn valid_label(label: &str, max: usize) -> bool {
    (1..=max).contains(&label.chars().count())
        && !label.chars().any(|ch| ch.is_control() || matches!(ch,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        ))
}

/// Validate and normalize a label without changing saved preferences.
pub fn validate_target_label(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if !valid_label(name, 80) {
        return Err("Enter a name from 1 to 80 characters without control characters.".into());
    }
    Ok(name)
}

fn inventory(root: &Path, id: Uuid) -> WorldScan {
    let instances = root.join("instances-v1");
    let instance = instances.join(id.to_string());
    let game = instance.join("game");
    let saves = game.join("saves");
    for directory in [&instances, &instance, &game, &saves] {
        match inspect(directory) {
            Ok(EntryKind::Directory) => {}
            Ok(EntryKind::Absent) => return WorldScan::empty(),
            Ok(_) => return WorldScan::incomplete(Vec::new(), HashSet::new(), SCAN_INCOMPLETE),
            Err(issue) => return WorldScan::incomplete(Vec::new(), HashSet::new(), &issue),
        }
    }
    let entries = match fs::read_dir(&saves) {
        Ok(entries) => entries,
        Err(_) => return WorldScan::incomplete(Vec::new(), HashSet::new(), SCAN_INCOMPLETE),
    };
    let mut worlds = Vec::new();
    let mut present = HashSet::new();
    for (position, entry) in entries.enumerate() {
        if position == MAX_WORLD_ENTRIES {
            return WorldScan::incomplete(worlds, present, SCAN_OVER_LIMIT);
        }
        let Ok(entry) = entry else {
            return WorldScan::incomplete(worlds, present, SCAN_INCOMPLETE);
        };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        // Observed names stay present even when they are later rejected, so an
        // unsafe entry is never reported as a missing folder or silently replaced.
        present.insert(name.clone());
        match inspect(&entry.path()) {
            Ok(EntryKind::Directory) => {}
            Ok(_) => continue,
            Err(issue) => return WorldScan::incomplete(worlds, present, &issue),
        }
        if !valid_label(&name, 255) {
            continue;
        }
        match inspect(&entry.path().join("level.dat")) {
            Ok(EntryKind::File) => worlds.push(LocalWorld {
                key: TargetKey::World(name.clone()),
                name,
            }),
            // An absent or ordinary non-file level.dat is an incomplete save, not a scan
            // failure. Links and special files are rejected without being followed.
            Ok(_) => {}
            Err(issue) => return WorldScan::incomplete(worlds, present, &issue),
        }
    }
    WorldScan::complete(worlds, present)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EntryKind {
    Absent,
    Directory,
    File,
    Other,
}

/// Classify one path without following links. An unreadable path is an error rather
/// than an empty entry, so callers can keep save targets locked instead of guessing.
fn inspect(path: &Path) -> Result<EntryKind, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !storage::ordinary(&meta) => Ok(EntryKind::Other),
        Ok(meta) if meta.is_dir() => Ok(EntryKind::Directory),
        Ok(meta) if meta.is_file() => Ok(EntryKind::File),
        Ok(_) => Ok(EntryKind::Other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(EntryKind::Absent),
        Err(_) => Err(SCAN_INCOMPLETE.into()),
    }
}

struct WorldScan {
    worlds: Vec<LocalWorld>,
    /// Every directory entry observed under a readable saves folder, including
    /// entries rejected as links, special files or incomplete saves.
    present: HashSet<String>,
    issue: Option<String>,
}

impl WorldScan {
    fn empty() -> Self {
        Self::complete(Vec::new(), HashSet::new())
    }

    fn complete(worlds: Vec<LocalWorld>, present: HashSet<String>) -> Self {
        let mut worlds = worlds;
        worlds.sort_by(|a, b| a.name.cmp(&b.name));
        Self {
            worlds,
            present,
            issue: None,
        }
    }

    fn incomplete(worlds: Vec<LocalWorld>, present: HashSet<String>, issue: &str) -> Self {
        let mut worlds = worlds;
        worlds.sort_by(|a, b| a.name.cmp(&b.name));
        Self {
            worlds,
            present,
            issue: Some(issue.into()),
        }
    }
}

/// Observe one instance's saves directory without following links. Folder
/// resolution uses the same scan as the launch-target chooser.
#[derive(Clone, Debug)]
pub(crate) struct SavePresence {
    /// Every observed directory-entry name, including entries that are not
    /// usable worlds. Absence from a complete scan is pruning evidence.
    pub(crate) present: HashSet<String>,
    /// Ordinary save directories with an ordinary `level.dat`. Only these
    /// resolve as a world for filing; observed-only names stay ambiguous.
    pub(crate) worlds: HashSet<String>,
    /// False when at least one entry could not be inspected safely.
    pub(crate) complete: bool,
}

pub(crate) fn save_presence(root: &Path, id: Uuid) -> SavePresence {
    let scan = inventory(root, id);
    let worlds = scan
        .worlds
        .iter()
        .filter_map(|world| match &world.key {
            TargetKey::World(directory) => Some(directory.clone()),
            TargetKey::Server(_) => None,
        })
        .collect();
    SavePresence {
        present: scan.present,
        worlds,
        complete: scan.issue.is_none(),
    }
}

fn world_present(scan: &WorldScan, directory: &str) -> bool {
    scan.worlds
        .iter()
        .any(|world| matches!(&world.key, TargetKey::World(name) if name == directory))
}

fn read_preferences(path: &Path) -> Result<Preferences, String> {
    if !storage::regular_file(path)? {
        return Ok(Preferences::default());
    }
    const INVALID: &str = "Saved launch targets are unreadable. Preserve the instance data.";
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|_| INVALID)?
        .take(MAX_PREFERENCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    if bytes.len() as u64 > MAX_PREFERENCE_BYTES {
        return Err(preference_too_large());
    }
    let saved: Preferences = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    let mut ids = HashSet::new();
    if saved
        .revision
        .is_none_or(|id| id.get_version() != Some(Version::Random))
        || saved.world_labels.len() > MAX_WORLD_LABELS
        || saved.world_labels.iter().any(|(directory, label)| {
            !valid_label(directory, 255)
                || validate_target_label(label).ok() != Some(label.as_str())
        })
        || saved.destinations.iter().any(|server| {
            server.id.get_version() != Some(Version::Random)
                || !ids.insert(server.id)
                || !valid_label(&server.name, 80)
                || server.name.trim() != server.name
        })
    {
        return Err(INVALID.into());
    }
    Ok(saved)
}

fn encode_preferences(saved: &Preferences) -> Result<Vec<u8>, String> {
    let bytes = serde_json::to_vec(saved).map_err(|_| "Could not encode launch targets.")?;
    if bytes.len() as u64 > MAX_PREFERENCE_BYTES {
        return Err(preference_too_large());
    }
    Ok(bytes)
}

impl Preferences {
    fn has_destination(&self, id: Uuid) -> bool {
        self.destinations.iter().any(|server| server.id == id)
    }

    fn snapshot(self, scan: WorldScan) -> InstanceTargets {
        let WorldScan {
            mut worlds,
            present,
            issue,
        } = scan;
        // An incomplete scan cannot disprove a saved preference. All world actions
        // still require a complete inventory at the point of use.
        let selected = self.selected.as_ref().and_then(|key| match key {
            TargetKey::World(_)
                if issue.is_some() || worlds.iter().any(|world| world.key == *key) =>
            {
                Some(key.clone())
            }
            TargetKey::Server(id) if self.has_destination(*id) => Some(key.clone()),
            _ => None,
        });
        for world in &mut worlds {
            let TargetKey::World(directory) = &world.key else {
                continue;
            };
            if let Some(label) = self.world_labels.get(directory) {
                world.name.clone_from(label);
            }
        }
        // Labels are never pruned implicitly. Only a complete scan can establish that
        // a folder is missing, so partial scans report no missing labels.
        let missing_labels = if issue.is_none() {
            self.world_labels
                .iter()
                .filter(|(directory, _)| !present.contains(*directory))
                .map(|(directory, label)| (directory.clone(), label.clone()))
                .collect()
        } else {
            BTreeMap::new()
        };
        InstanceTargets {
            revision: self.revision,
            worlds,
            destinations: self.destinations,
            selected,
            world_issue: issue,
            missing_labels,
        }
    }

    fn apply(&mut self, action: TargetAction, scan: &WorldScan) -> Result<(), String> {
        match action {
            TargetAction::Select(key) => {
                if let Some(key) = &key {
                    match key {
                        TargetKey::World(_) if scan.issue.is_some() => {
                            return Err("Local saves could not be checked completely. Refresh before choosing a local save.".into());
                        }
                        TargetKey::World(directory) if !world_present(scan, directory) => {
                            return Err(
                                "This target is no longer available. Refresh the list.".into()
                            );
                        }
                        TargetKey::Server(id) if !self.has_destination(*id) => {
                            return Err(
                                "This target is no longer available. Refresh the list.".into()
                            );
                        }
                        _ => {}
                    }
                }
                self.selected = key;
            }
            TargetAction::SaveDestination { id, name, address } => {
                let name = validate_target_label(&name)?;
                if let Some(id) = id {
                    let destination = self
                        .destinations
                        .iter_mut()
                        .find(|entry| entry.id == id)
                        .ok_or("This saved destination is no longer available.")?;
                    destination.name = name.to_owned();
                    destination.address = address;
                } else {
                    self.destinations.push(SavedDestination {
                        id: Uuid::new_v4(),
                        name: name.to_owned(),
                        address,
                    });
                }
            }
            TargetAction::ImportDestinations(rows) => {
                let mut ids = HashSet::new();
                for row in &rows {
                    if row.id.get_version() != Some(Version::Random) || !ids.insert(row.id) {
                        return Err(
                            "Imported saved servers carry an invalid identity. Nothing was imported."
                                .into(),
                        );
                    }
                    validate_target_label(&row.name)?;
                }
                self.destinations.extend(rows);
            }
            TargetAction::LabelWorld { directory, label } => match label {
                Some(label) => {
                    if scan.issue.is_some() {
                        return Err("Local saves could not be checked completely. Refresh before labeling a local save.".into());
                    }
                    if !world_present(scan, &directory) {
                        return Err(
                            "This local save is no longer available. Refresh the list.".into()
                        );
                    }
                    let label = validate_target_label(&label)?.to_owned();
                    if !self.world_labels.contains_key(&directory)
                        && self.world_labels.len() >= MAX_WORLD_LABELS
                    {
                        return Err("This instance already has 64 custom save labels.".into());
                    }
                    self.world_labels.insert(directory, label);
                }
                None => {
                    if scan.issue.is_some() {
                        return Err("Local saves could not be checked completely. Refresh before changing a local save label.".into());
                    }
                    if !world_present(scan, &directory) && scan.present.contains(&directory) {
                        return Err("This local save is still present. Refresh the list before removing its label.".into());
                    }
                    // This explicit request is the only path that reclaims a label slot
                    // for a missing folder; reads and server changes never do.
                    self.world_labels.remove(&directory);
                }
            },
            TargetAction::ForgetMissingLabel(directory) => {
                if scan.issue.is_some() {
                    return Err("Local saves could not be checked completely. Refresh before removing a local save label.".into());
                }
                if scan.present.contains(&directory) {
                    return Err("This local save is available again. Refresh the list before removing its label.".into());
                }
                self.world_labels.remove(&directory);
            }
            TargetAction::RemoveDestination(id) => {
                let index = self
                    .destinations
                    .iter()
                    .position(|entry| entry.id == id)
                    .ok_or("This saved destination is no longer available.")?;
                self.destinations.remove(index);
                if self.selected == Some(TargetKey::Server(id)) {
                    self.selected = None;
                }
            }
        }
        Ok(())
    }
}

struct LoadedTargets {
    directory: PathBuf,
    index_name: String,
    saved: Preferences,
    scan: WorldScan,
}

fn load(root: &Path, id: Uuid, library: &crate::Library) -> Result<LoadedTargets, String> {
    let profile = &library.profiles[library.position(id)?];
    if profile.server_address.is_some() {
        return Err("This dedicated instance uses its saved server address.".into());
    }
    let directory = root.join("personal");
    let index_name = format!("targets-{id}.json");
    let saved = read_preferences(&directory.join(&index_name))?;
    Ok(LoadedTargets {
        directory,
        index_name,
        saved,
        scan: inventory(root, id),
    })
}

pub(crate) struct WorldSnapshot {
    pub worlds: Vec<LocalWorld>,
    pub selected: Option<TargetKey>,
    pub issue: Option<String>,
}

/// Read local worlds and their launcher labels without applying the dedicated
/// server-bound restriction. World-first presentation may inspect those saves,
/// but their existing instance tools and launch policy remain unchanged.
pub(crate) fn world_snapshot(root: &Path, id: Uuid) -> Result<WorldSnapshot, String> {
    let directory = root.join("personal");
    let saved = read_preferences(&directory.join(format!("targets-{id}.json")))?;
    let targets = saved.snapshot(inventory(root, id));
    Ok(WorldSnapshot {
        worlds: targets.worlds,
        selected: targets.selected,
        issue: targets.world_issue,
    })
}

/// List an instance's verified directory entries and saved destinations without contacting servers.
pub fn instance_targets(root: &Path, id: Uuid) -> Result<InstanceTargets, String> {
    let (_lock, library) = storage::open(root)?;
    let LoadedTargets { saved, scan, .. } = load(root, id, &library)?;
    Ok(saved.snapshot(scan))
}

/// Save target preferences only. A revision change requires a refresh before retry.
pub fn change_instance_targets(
    root: &Path,
    id: Uuid,
    expected_revision: Option<Uuid>,
    action: TargetAction,
) -> Result<InstanceTargets, String> {
    let (_lock, library) = storage::open(root)?;
    let LoadedTargets {
        directory,
        index_name,
        mut saved,
        scan,
    } = load(root, id, &library)?;
    if saved.revision != expected_revision {
        return Err(
            "Launch targets changed in another window. Refresh the list and try again.".into(),
        );
    }
    let previous = saved.clone();
    saved.apply(action, &scan)?;
    if saved == previous {
        return Ok(saved.snapshot(scan));
    }
    saved.revision = Some(Uuid::new_v4());
    let bytes = encode_preferences(&saved)?;
    storage::publish(
        &directory,
        &index_name,
        &format!("targets-{id}.next"),
        &bytes,
    )?;
    Ok(saved.snapshot(scan))
}

#[cfg(test)]
mod tests;

/// Exact-limit coverage for the saved-destination, world-listing and preference
/// bounds above. Every case runs in a temporary root and contacts no server.
#[cfg(test)]
mod bounds_tests {
    use super::*;
    use crate::{change, ProfileAction, VanillaVersion};

    const UNREADABLE: &str = "Saved launch targets are unreadable. Preserve the instance data.";

    fn create(root: &Path, name: &str) -> Uuid {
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
        .into_iter()
        .find(|profile| profile.name == name)
        .unwrap()
        .id
    }

    fn add(name: &str, address: &str) -> TargetAction {
        TargetAction::SaveDestination {
            id: None,
            name: name.to_owned(),
            address: ServerAddress::parse(address).unwrap(),
        }
    }

    fn saves(root: &Path, id: Uuid) -> PathBuf {
        root.join("instances-v1")
            .join(id.to_string())
            .join("game/saves")
    }

    fn world(saves: &Path, name: &str) {
        let directory = saves.join(name);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("level.dat"), b"synthetic level").unwrap();
    }

    fn preference_path(root: &Path, id: Uuid) -> PathBuf {
        root.join("personal").join(format!("targets-{id}.json"))
    }

    fn write_preferences(root: &Path, id: Uuid, saved: &Preferences) {
        fs::write(
            preference_path(root, id),
            serde_json::to_vec(saved).unwrap(),
        )
        .unwrap();
    }

    fn assert_preferences_refused(root: &Path, id: Uuid, saved: &Preferences) {
        write_preferences(root, id, saved);
        let path = preference_path(root, id);
        let bytes = fs::read(&path).unwrap();
        assert_eq!(instance_targets(root, id).unwrap_err(), UNREADABLE);
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    fn saved_destination(name: &str) -> SavedDestination {
        SavedDestination {
            id: Uuid::new_v4(),
            name: name.to_owned(),
            address: ServerAddress::parse("play.example.org").unwrap(),
        }
    }

    #[test]
    fn saved_destinations_scale_past_the_former_cap() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let id = create(&root, "Destination scale");
        let destinations = (0..300)
            .map(|index| SavedDestination {
                id: Uuid::new_v4(),
                name: "Shared name".to_owned(),
                address: ServerAddress::parse(&format!("server-{index}.example.net")).unwrap(),
            })
            .collect::<Vec<_>>();
        let ids = destinations
            .iter()
            .map(|entry| entry.id)
            .collect::<Vec<_>>();
        let selected = TargetKey::Server(ids[150]);
        let saved = Preferences {
            revision: Some(Uuid::new_v4()),
            selected: Some(selected.clone()),
            destinations,
            ..Preferences::default()
        };
        write_preferences(&root, id, &saved);

        let loaded = instance_targets(&root, id).unwrap();
        assert_eq!(loaded.destinations.len(), 300);
        assert_eq!(loaded.selected, Some(selected.clone()));
        assert_eq!(
            loaded
                .destinations
                .iter()
                .map(|entry| entry.id)
                .collect::<Vec<_>>(),
            ids
        );
        assert!(loaded
            .destinations
            .iter()
            .all(|entry| entry.name == "Shared name"));

        let added = change_instance_targets(
            &root,
            id,
            loaded.revision,
            add("Shared name", "server-300.example.net"),
        )
        .unwrap();
        assert_eq!(added.destinations.len(), 301);
        assert_eq!(&added.destinations[..300], &loaded.destinations[..]);
        assert_eq!(added.selected, Some(selected));
        assert_ne!(added.revision, loaded.revision);
    }

    #[test]
    fn saved_destination_preferences_support_lists_past_the_former_size_limit() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let id = create(&root, "Destination size");
        let destinations = (0..3000)
            .map(|index| SavedDestination {
                id: Uuid::new_v4(),
                name: "Bulk destination".to_owned(),
                address: ServerAddress::parse(&format!("bulk-{index}.example.net")).unwrap(),
            })
            .collect::<Vec<_>>();
        let selected = TargetKey::Server(destinations[2500].id);
        let saved = Preferences {
            revision: Some(Uuid::new_v4()),
            selected: Some(selected.clone()),
            destinations,
            ..Preferences::default()
        };
        write_preferences(&root, id, &saved);

        let path = preference_path(&root, id);
        let former_limit = 256 * 1024;
        assert!(fs::read(&path).unwrap().len() > former_limit);
        let loaded = instance_targets(&root, id).unwrap();
        assert_eq!(loaded.destinations.len(), 3000);
        assert_eq!(loaded.selected, Some(selected.clone()));
        assert_eq!(
            loaded.destinations[0].address,
            ServerAddress::parse("bulk-0.example.net").unwrap()
        );
        assert_eq!(
            loaded.destinations[2999].address,
            ServerAddress::parse("bulk-2999.example.net").unwrap()
        );

        let added = change_instance_targets(
            &root,
            id,
            loaded.revision,
            add("Bulk destination", "bulk-3000.example.net"),
        )
        .unwrap();
        assert_eq!(added.destinations.len(), 3001);
        assert_eq!(&added.destinations[..3000], &loaded.destinations[..]);
        assert_eq!(added.selected, Some(selected));
        assert!(fs::read(&path).unwrap().len() > former_limit);
    }

    #[test]
    fn saved_destination_preferences_reject_invalid_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let id = create(&root, "Preference bounds");
        let destinations = |count: usize| {
            (0..count)
                .map(|index| saved_destination(&format!("Server {index}")))
                .collect::<Vec<_>>()
        };

        // A former product-cap boundary is now an ordinary accepted list.
        let accepted = Preferences {
            revision: Some(Uuid::new_v4()),
            destinations: destinations(65),
            ..Preferences::default()
        };
        write_preferences(&root, id, &accepted);
        assert_eq!(instance_targets(&root, id).unwrap().destinations.len(), 65);

        // Every negative fixture carries a valid random revision and valid
        // unrelated fields, so only the named guard can reject it.
        let valid = || Preferences {
            revision: Some(Uuid::new_v4()),
            ..Preferences::default()
        };

        let mut duplicate = Preferences {
            destinations: destinations(2),
            ..valid()
        };
        duplicate.destinations[1].id = duplicate.destinations[0].id;
        assert_preferences_refused(&root, id, &duplicate);

        for invalid_id in [Uuid::nil(), Uuid::from_u128(7)] {
            let mut saved = Preferences {
                destinations: destinations(1),
                ..valid()
            };
            saved.destinations[0].id = invalid_id;
            assert_preferences_refused(&root, id, &saved);
        }

        let bad_revision = Preferences {
            revision: Some(Uuid::from_u128(7)),
            destinations: destinations(1),
            ..Preferences::default()
        };
        assert_preferences_refused(&root, id, &bad_revision);

        for name in [
            String::new(),
            " padded".to_owned(),
            "padded ".to_owned(),
            "n".repeat(81),
            "bad\nname".to_owned(),
        ] {
            let mut saved = Preferences {
                destinations: destinations(1),
                ..valid()
            };
            saved.destinations[0].name = name;
            assert_preferences_refused(&root, id, &saved);
        }

        // The stored address is normalized through the same parser, and unknown
        // fields fail closed so an older build never silently rewrites the file.
        for (field, value) in [
            ("address", serde_json::json!("https://server.example")),
            ("favorites", serde_json::json!([])),
        ] {
            let mut raw = serde_json::to_value(Preferences {
                destinations: destinations(1),
                ..valid()
            })
            .unwrap();
            // The unmodified document is accepted, so the rejection below is
            // caused only by the injected field and not by another guard.
            fs::write(
                preference_path(&root, id),
                serde_json::to_vec(&raw).unwrap(),
            )
            .unwrap();
            assert_eq!(instance_targets(&root, id).unwrap().destinations.len(), 1);

            if field == "address" {
                raw["destinations"][0][field] = value;
            } else {
                raw[field] = value;
            }
            let decoded = serde_json::from_value::<Preferences>(raw.clone());
            if field == "favorites" {
                match decoded {
                    Ok(_) => panic!("favorites must be rejected as an unknown field"),
                    Err(error) => assert!(
                        error.to_string().contains("unknown field"),
                        "favorites must be rejected as an unknown field"
                    ),
                }
            } else {
                assert!(
                    decoded.is_err(),
                    "a non-normalizable address must fail parsing"
                );
            }
            fs::write(
                preference_path(&root, id),
                serde_json::to_vec(&raw).unwrap(),
            )
            .unwrap();
            assert_eq!(instance_targets(&root, id).unwrap_err(), UNREADABLE);
        }
    }

    #[test]
    fn preference_file_size_limit_is_inclusive_and_preserved() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let id = create(&root, "Preference size");
        let path = preference_path(&root, id);

        // An existing preference file must carry a UUID revision, so the padded
        // document still validates once a random revision is present.
        let mut at_limit = serde_json::to_vec(&Preferences {
            revision: Some(Uuid::new_v4()),
            ..Preferences::default()
        })
        .unwrap();
        at_limit.resize(MAX_PREFERENCE_BYTES as usize, b' ');
        assert_eq!(at_limit.len() as u64, MAX_PREFERENCE_BYTES);
        fs::write(&path, &at_limit).unwrap();
        assert!(instance_targets(&root, id).unwrap().destinations.is_empty());

        let mut over_limit = at_limit;
        over_limit.push(b' ');
        fs::write(&path, &over_limit).unwrap();
        assert_eq!(
            instance_targets(&root, id).unwrap_err(),
            preference_too_large()
        );
        assert_eq!(fs::read(&path).unwrap(), over_limit);
    }

    #[test]
    fn preference_write_capacity_error_is_descriptive() {
        let too_large = Preferences {
            revision: Some(Uuid::new_v4()),
            destinations: (0..50_000)
                .map(|index| saved_destination(&format!("Server {index}")))
                .collect(),
            ..Preferences::default()
        };
        assert!(serde_json::to_vec(&too_large).unwrap().len() as u64 > MAX_PREFERENCE_BYTES);
        assert_eq!(
            encode_preferences(&too_large).unwrap_err(),
            "Saved launch targets are larger than the 4 MiB instance metadata limit. Remove destinations or labels before retrying."
        );
    }

    #[test]
    fn over_budget_bulk_import_preserves_the_previous_preferences() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let id = create(&root, "Import budget");
        let mut saved = Preferences {
            revision: Some(Uuid::new_v4()),
            ..Preferences::default()
        };
        // Each fixture row has the same encoded size and a fresh UUID.
        let row_bytes = serde_json::to_vec(&saved_destination("Existing"))
            .unwrap()
            .len()
            + 1;
        let empty_bytes = encode_preferences(&saved).unwrap().len();
        let count = (MAX_PREFERENCE_BYTES as usize - empty_bytes) / row_bytes;
        saved.destinations = (0..count).map(|_| saved_destination("Existing")).collect();
        write_preferences(&root, id, &saved);
        let path = preference_path(&root, id);
        let before = fs::read(&path).unwrap();
        assert!(before.len() as u64 <= MAX_PREFERENCE_BYTES);

        let error = change_instance_targets(
            &root,
            id,
            saved.revision,
            TargetAction::ImportDestinations(vec![
                saved_destination("Incoming one"),
                saved_destination("Incoming two"),
            ]),
        )
        .unwrap_err();
        assert_eq!(error, preference_too_large());
        assert_eq!(fs::read(path).unwrap(), before);
    }

    #[test]
    fn world_listing_is_sorted_and_ignores_non_world_entries() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let id = create(&root, "World listing");
        let saves = saves(&root, id);
        fs::create_dir_all(&saves).unwrap();
        // Names are chosen so a case-insensitive filesystem cannot merge entries.
        world(&saves, "beta");
        world(&saves, "Zulu");
        world(&saves, "alpha");
        // 255 characters is the largest accepted directory label.
        let longest = "w".repeat(255);
        world(&saves, &longest);
        fs::write(saves.join("notes.txt"), b"synthetic note").unwrap();
        fs::create_dir_all(saves.join("no-level-data")).unwrap();
        fs::create_dir_all(saves.join("level-is-directory").join("level.dat")).unwrap();

        let targets = instance_targets(&root, id).unwrap();
        let names: Vec<&str> = targets
            .worlds
            .iter()
            .map(|world| world.name.as_str())
            .collect();
        assert_eq!(names, vec!["Zulu", "alpha", "beta", longest.as_str()]);
        assert!(targets.world_issue.is_none());
        assert!(targets.missing_labels.is_empty());

        let presence = save_presence(&root, id);
        assert!(presence.complete);
        assert_eq!(presence.worlds.len(), 4);
        assert!(presence.worlds.contains(&longest));
        for observed in ["notes.txt", "no-level-data", "level-is-directory"] {
            assert!(presence.present.contains(observed), "{observed}");
        }
    }

    #[test]
    fn world_entry_limit_is_inclusive_and_reports_the_exact_issue() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let id = create(&root, "World entry limit");
        let saves = saves(&root, id);
        fs::create_dir_all(&saves).unwrap();
        for index in 0..MAX_WORLD_ENTRIES {
            fs::File::create(saves.join(format!("entry-{index:04}"))).unwrap();
        }

        let at_limit = instance_targets(&root, id).unwrap();
        assert!(at_limit.world_issue.is_none());
        assert!(at_limit.worlds.is_empty());

        fs::File::create(saves.join("entry-over")).unwrap();
        let over_limit = instance_targets(&root, id).unwrap();
        assert_eq!(
            over_limit.world_issue.as_deref(),
            Some("This instance has too many save directory entries to list safely.")
        );
        assert!(over_limit.worlds.is_empty());
        assert!(over_limit.missing_labels.is_empty());

        // Saved destinations stay usable while local save listing is locked.
        let saved = change_instance_targets(
            &root,
            id,
            over_limit.revision,
            add("Fallback", "fallback.example.net"),
        )
        .unwrap();
        assert_eq!(saved.destinations.len(), 1);
    }
}
