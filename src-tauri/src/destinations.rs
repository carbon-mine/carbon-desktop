// SPDX-License-Identifier: MPL-2.0
//! Tauri commands porting GPUI's `world_library`, `world_preview`,
//! saved library mode, and per-profile `Targets` reads.
//!
//! All storage, validation, symlink refusal, and identity rules stay inside
//! `carbon-profiles`. Only an explicit mode change writes a preference. No command edits saves,
//! profiles, or confirmed-visit evidence, and none accepts a filesystem path
//! from the webview.

use crate::Library;
use carbon_profiles::{
    world_preview::{Coverage, Destination, WorldMap, WorldPreviews},
    InstanceTargets, LibraryMode, SavedDestination, TargetKey, WorldBacking, WorldId, WorldLaunch,
};
use serde::Serialize;
use std::{path::Path, sync::Mutex};
use tauri::{State, WebviewWindow};
use uuid::{Uuid, Version};

const NO_VERIFIED_VISIT: &str = "No verified world visit recorded for this instance.";
const NO_MAP_CAPTURE: &str = "No map capture is available for this destination.";
const PREPARING_MAP: &str = "Preparing map…";
const UNSUPPORTED_MAP: &str = "This map format is unsupported.";
const UNREADABLE_MAP: &str = "The map data could not be read.";
const PARTIAL_MAP_COVERAGE: &str = "Partial map coverage";
const INVALID_PROFILE_ID: &str = "Invalid profile identity. Reload the profile library.";
const MISSING_PROFILE: &str = "This personal profile is unavailable. Reload the profile library.";
const PREVIEW_UNAVAILABLE: &str = "The world preview store is unavailable. Restart Carbon Desktop.";

/// Session-only confirmed-visit store mirrored from GPUI's
/// `Launcher::world_previews`.
///
/// Only a qualified host-side observer should ever insert confirmed visits.
/// No Tauri command mutates this store, so untrusted webview code cannot
/// fabricate visit evidence or map states.
#[derive(Default)]
pub struct WorldPreviewStore(Mutex<WorldPreviews<()>>);

impl WorldPreviewStore {
    #[cfg(test)]
    fn observe_entry(
        &self,
        observation: carbon_profiles::world_preview::EntryObservation,
    ) -> carbon_profiles::world_preview::EntryUpdate {
        self.0
            .lock()
            .expect("test world preview mutex is not poisoned")
            .observe_entry(observation)
    }

    #[cfg(test)]
    fn update_map(
        &self,
        key: &carbon_profiles::world_preview::EntryKey,
        revision: u64,
        map: WorldMap<()>,
    ) -> bool {
        self.0
            .lock()
            .expect("test world preview mutex is not poisoned")
            .update_map(key, revision, map)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryModeRead {
    pub mode: LibraryMode,
    /// Present when the saved preference file could not be read or has an
    /// unsupported version. Matches GPUI by falling back to `Worlds` for the
    /// session while leaving the file untouched.
    pub issue: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryWorldDto {
    /// Stable non-filesystem identity key matching GPUI `WorldId::key()`.
    pub key: String,
    pub id: WorldId,
    pub display_name: String,
    pub backing: WorldBacking,
    pub instance_name: String,
    pub version: String,
    pub loader: Option<String>,
    /// The backing instance's passive launch-target preference, when present.
    /// Never treated as confirmed visit evidence.
    pub selected: bool,
    /// A local scan issue that does not prove the save is missing.
    pub issue: Option<String>,
    pub launch: WorldLaunch,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldIssueDto {
    pub instance_id: Uuid,
    pub instance_name: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldLibraryDto {
    pub worlds: Vec<LibraryWorldDto>,
    pub issues: Vec<WorldIssueDto>,
    /// Identity key matching `carbon_profiles::WorldLibrary::recommended()`.
    pub recommended_key: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalWorldDto {
    /// Stable key matching `WorldId::new(profile_id, directory).key()`.
    pub world_key: String,
    /// Exact save directory name under `game/saves`, not a filesystem path.
    pub directory: String,
    /// Custom launcher label when set, otherwise the directory name.
    pub name: String,
    pub key: TargetKey,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingWorldLabelDto {
    pub directory: String,
    pub label: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceTargetsDto {
    pub profile_id: Uuid,
    pub revision: Option<Uuid>,
    pub worlds: Vec<LocalWorldDto>,
    pub destinations: Vec<SavedDestination>,
    pub selected: Option<TargetKey>,
    pub world_issue: Option<String>,
    pub missing_labels: Vec<MissingWorldLabelDto>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WorldDestinationDto {
    LocalWorld { directory: String },
    Multiplayer { address: String },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryKeyDto {
    pub instance: Uuid,
    pub sequence: u64,
    pub destination: WorldDestinationDto,
    pub dimension: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CoverageDto {
    Complete,
    Partial,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum WorldMapDto {
    NoCapture,
    Preparing,
    Unsupported,
    Unreadable,
    Drawable {
        coverage: CoverageDto,
        /// False when no decoded image payload is attached at this bridge layer.
        #[serde(rename = "imageAvailable")]
        image_available: bool,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldVisitDto {
    pub key: EntryKeyDto,
    pub display_name: String,
    pub map: WorldMapDto,
    pub status_message: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldPreviewDto {
    pub profile_id: Uuid,
    pub visit: Option<WorldVisitDto>,
    pub status_message: String,
}

fn ensure_main(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Library commands are only available to the main window.".to_owned());
    }
    Ok(())
}

fn ensure_random_profile_id(profile_id: Uuid) -> Result<(), String> {
    if profile_id.get_version() != Some(Version::Random) {
        return Err(INVALID_PROFILE_ID.to_owned());
    }
    Ok(())
}

async fn blocking<T: Send + 'static>(
    interrupted: &'static str,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| interrupted.to_owned())?
}

fn map_to_dto(map: &WorldMap<()>) -> (WorldMapDto, &'static str) {
    match map {
        WorldMap::NoCapture => (WorldMapDto::NoCapture, NO_MAP_CAPTURE),
        WorldMap::Preparing => (WorldMapDto::Preparing, PREPARING_MAP),
        WorldMap::Unsupported => (WorldMapDto::Unsupported, UNSUPPORTED_MAP),
        WorldMap::Unreadable => (WorldMapDto::Unreadable, UNREADABLE_MAP),
        WorldMap::Drawable { coverage, image: _ } => {
            let (coverage, status) = match coverage {
                Coverage::Complete => (CoverageDto::Complete, ""),
                Coverage::Partial => (CoverageDto::Partial, PARTIAL_MAP_COVERAGE),
            };
            (
                WorldMapDto::Drawable {
                    coverage,
                    image_available: false,
                },
                status,
            )
        }
    }
}

fn load_library_mode(root: &Path) -> LibraryModeRead {
    match carbon_profiles::library_mode(root) {
        Ok(mode) => LibraryModeRead { mode, issue: None },
        Err(issue) => LibraryModeRead {
            mode: LibraryMode::default(),
            issue: Some(issue),
        },
    }
}

fn load_world_library(root: &Path) -> Result<WorldLibraryDto, String> {
    let library = carbon_profiles::world_library(root)?;
    let recommended_key = library.recommended().map(|world| world.id.key());
    let worlds = library
        .worlds
        .into_iter()
        .map(|world| LibraryWorldDto {
            key: world.id.key(),
            id: world.id,
            display_name: world.display_name,
            backing: world.backing,
            instance_name: world.instance_name,
            version: world.version,
            loader: world.loader,
            selected: world.selected,
            issue: world.issue,
            launch: world.launch,
        })
        .collect();
    let issues = library
        .issues
        .into_iter()
        .map(|issue| WorldIssueDto {
            instance_id: issue.instance_id,
            instance_name: issue.instance_name,
            message: issue.message,
        })
        .collect();
    Ok(WorldLibraryDto {
        worlds,
        issues,
        recommended_key,
    })
}

fn load_instance_targets(root: &Path, profile_id: Uuid) -> Result<InstanceTargetsDto, String> {
    ensure_random_profile_id(profile_id)?;
    if carbon_profiles::existing_profile(root, profile_id)?.is_none() {
        return Err(INVALID_PROFILE_ID.to_owned());
    }
    let targets: InstanceTargets = carbon_profiles::instance_targets(root, profile_id)?;
    let worlds = targets
        .worlds
        .into_iter()
        .filter_map(|world| {
            let directory = match &world.key {
                TargetKey::World(directory) => directory.clone(),
                TargetKey::Server(_) => return None,
            };
            Some(LocalWorldDto {
                world_key: WorldId::new(profile_id, directory.clone()).key(),
                directory,
                name: world.name,
                key: world.key,
            })
        })
        .collect();
    let missing_labels = targets
        .missing_labels
        .into_iter()
        .map(|(directory, label)| MissingWorldLabelDto { directory, label })
        .collect();
    Ok(InstanceTargetsDto {
        profile_id,
        revision: targets.revision,
        worlds,
        destinations: targets.destinations,
        selected: targets.selected,
        world_issue: targets.world_issue,
        missing_labels,
    })
}

fn preview_dto(previews: &WorldPreviewStore, profile_id: Uuid) -> Result<WorldPreviewDto, String> {
    let store = previews
        .0
        .lock()
        .map_err(|_| PREVIEW_UNAVAILABLE.to_owned())?;
    let Some(visit) = store.latest(profile_id) else {
        return Ok(WorldPreviewDto {
            profile_id,
            visit: None,
            status_message: NO_VERIFIED_VISIT.to_owned(),
        });
    };
    let destination = match &visit.key.destination {
        Destination::LocalWorld(directory) => WorldDestinationDto::LocalWorld {
            directory: directory.clone(),
        },
        Destination::Multiplayer(address) => WorldDestinationDto::Multiplayer {
            address: address.as_str().to_owned(),
        },
    };
    let (map, status) = map_to_dto(&visit.map);
    Ok(WorldPreviewDto {
        profile_id,
        visit: Some(WorldVisitDto {
            key: EntryKeyDto {
                instance: visit.key.instance,
                sequence: visit.key.sequence,
                destination,
                dimension: visit.key.dimension.clone(),
            },
            display_name: visit.display_name.clone(),
            map,
            status_message: status.to_owned(),
        }),
        status_message: status.to_owned(),
    })
}

#[cfg(test)]
fn load_world_preview(
    root: &Path,
    previews: &WorldPreviewStore,
    profile_id: Uuid,
) -> Result<WorldPreviewDto, String> {
    ensure_random_profile_id(profile_id)?;
    if carbon_profiles::existing_profile(root, profile_id)?.is_none() {
        return Err(MISSING_PROFILE.to_owned());
    }
    preview_dto(previews, profile_id)
}

#[tauri::command]
pub async fn read_library_folders(
    window: WebviewWindow,
    root: State<'_, Library>,
) -> Result<carbon_profiles::FolderSnapshot, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    blocking("Reading folders was interrupted.", move || {
        carbon_profiles::folders(&path)
    })
    .await
}

#[tauri::command]
pub async fn change_library_folders(
    window: WebviewWindow,
    root: State<'_, Library>,
    revision: Option<Uuid>,
    action: carbon_profiles::FolderAction,
) -> Result<carbon_profiles::FolderSnapshot, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    blocking("Updating folders was interrupted.", move || {
        carbon_profiles::change_folders(&path, revision, action)
    })
    .await
}

#[tauri::command]
pub async fn read_library_mode(
    window: WebviewWindow,
    root: State<'_, Library>,
) -> Result<LibraryModeRead, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    blocking(
        "Reading the library mode preference was interrupted.",
        move || Ok(load_library_mode(&path)),
    )
    .await
}

#[tauri::command]
pub async fn read_world_library(
    window: WebviewWindow,
    root: State<'_, Library>,
) -> Result<WorldLibraryDto, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    blocking("Reading local worlds was interrupted.", move || {
        load_world_library(&path)
    })
    .await
}

#[tauri::command]
pub async fn read_instance_targets(
    window: WebviewWindow,
    root: State<'_, Library>,
    profile_id: Uuid,
) -> Result<InstanceTargetsDto, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    blocking("Reading saved launch targets was interrupted.", move || {
        load_instance_targets(&path, profile_id)
    })
    .await
}

#[tauri::command]
pub async fn read_world_preview(
    window: WebviewWindow,
    root: State<'_, Library>,
    previews: State<'_, WorldPreviewStore>,
    profile_id: Uuid,
) -> Result<WorldPreviewDto, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    let existing = blocking(
        "Checking the selected profile was interrupted.",
        move || {
            ensure_random_profile_id(profile_id)?;
            carbon_profiles::existing_profile(&path, profile_id)
        },
    )
    .await?;
    if existing.is_none() {
        return Err(MISSING_PROFILE.to_owned());
    }
    preview_dto(previews.inner(), profile_id)
}

#[tauri::command]
pub fn is_comparison_review(window: WebviewWindow) -> Result<bool, String> {
    ensure_main(&window)?;
    Ok(std::env::args_os().any(|arg| arg == "--comparison-review"))
}

#[tauri::command]
pub async fn set_library_mode(
    window: WebviewWindow,
    root: State<'_, Library>,
    mode: LibraryMode,
) -> Result<LibraryMode, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    blocking(
        "Saving the preferred library view was interrupted.",
        move || carbon_profiles::set_library_mode(&path, mode),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_profiles::world_preview::{EntryKey, EntryObservation, EntryUpdate};
    use carbon_profiles::{ProfileAction, ServerAddress, TargetAction, VanillaVersion};
    use std::fs;

    #[test]
    fn folder_bridge_preserves_snapshot_and_rejects_stale_webview_actions() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        carbon_profiles::seed_review_library(root, false).unwrap();
        let initial = carbon_profiles::folders(root).unwrap();
        let action = || {
            serde_json::from_str::<carbon_profiles::FolderAction>(
                r#"{"kind":"create","scope":"worlds","label":"Survival"}"#,
            )
            .unwrap()
        };
        let updated = carbon_profiles::change_folders(root, initial.revision, action()).unwrap();
        let wire = serde_json::to_value(&updated).unwrap();
        assert_eq!(wire["folders"][0]["scope"], "worlds");
        assert_eq!(wire["folders"][0]["label"], "Survival");
        assert!(wire["revision"].is_string());
        assert!(carbon_profiles::change_folders(root, initial.revision, action()).is_err());
        assert_eq!(carbon_profiles::folders(root).unwrap(), updated);
    }

    fn write_world(root: &Path, profile_id: Uuid, directory: &str) {
        let save = root
            .join("instances-v1")
            .join(profile_id.to_string())
            .join("game/saves")
            .join(directory);
        fs::create_dir_all(&save).unwrap();
        fs::write(save.join("level.dat"), b"synthetic-review-fixture").unwrap();
    }

    fn create_profile(root: &Path, name: &str) -> Uuid {
        carbon_profiles::change(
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

    #[test]
    fn library_mode_defaults_to_worlds_and_preserves_unreadable_preference() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        carbon_profiles::seed_review_library(root, false).unwrap();
        let profiles_before = fs::read(root.join("personal/profiles.json")).unwrap();

        let default_read = load_library_mode(root);
        assert_eq!(default_read.mode, LibraryMode::Worlds);
        assert!(default_read.issue.is_none());
        assert_eq!(
            serde_json::to_value(&default_read).unwrap(),
            serde_json::json!({ "mode": "worlds", "issue": null })
        );

        carbon_profiles::set_library_mode(root, LibraryMode::Instances).unwrap();
        let saved_read = load_library_mode(root);
        assert_eq!(saved_read.mode, LibraryMode::Instances);
        assert!(saved_read.issue.is_none());
        assert_eq!(
            serde_json::to_value(&saved_read).unwrap(),
            serde_json::json!({ "mode": "instances", "issue": null })
        );

        let mode_path = root.join("personal/library-mode.json");
        fs::write(&mode_path, b"{\"version\":99,\"mode\":\"instances\"}").unwrap();
        let preserved = fs::read(&mode_path).unwrap();
        let invalid_read = load_library_mode(root);
        assert_eq!(invalid_read.mode, LibraryMode::Worlds);
        assert!(invalid_read.issue.is_some());
        assert_eq!(fs::read(&mode_path).unwrap(), preserved);
        assert_eq!(
            fs::read(root.join("personal/profiles.json")).unwrap(),
            profiles_before
        );
    }

    #[test]
    fn world_library_preserves_actual_identity_labels_backing_and_unavailable_launch() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        carbon_profiles::seed_review_library(root, true).unwrap();
        let profiles = carbon_profiles::list(root).unwrap();
        let first = profiles[0].id;
        let second = profiles[1].id;
        let bound = profiles[2].id;

        write_world(root, first, "Shared");
        write_world(root, second, "Shared");
        write_world(root, bound, "Bound");
        carbon_profiles::change_instance_targets(
            root,
            first,
            None,
            TargetAction::LabelWorld {
                directory: "Shared".to_owned(),
                label: Some("Harbour".to_owned()),
            },
        )
        .unwrap();
        carbon_profiles::change_instance_targets(
            root,
            first,
            carbon_profiles::instance_targets(root, first)
                .unwrap()
                .revision,
            TargetAction::Select(Some(TargetKey::World("Shared".to_owned()))),
        )
        .unwrap();
        carbon_profiles::set_server_address(
            root,
            bound,
            None,
            Some(ServerAddress::parse("play.example.org").unwrap()),
        )
        .unwrap();

        let level_before = fs::read(
            root.join("instances-v1")
                .join(first.to_string())
                .join("game/saves/Shared/level.dat"),
        )
        .unwrap();
        let dto = load_world_library(root).unwrap();
        assert_eq!(dto.worlds.len(), 3);
        assert!(dto.issues.is_empty());
        assert_eq!(
            dto.recommended_key.as_deref(),
            dto.worlds.first().map(|w| w.key.as_str())
        );
        assert!(dto
            .worlds
            .iter()
            .all(|w| w.launch == WorldLaunch::Unavailable));

        let labelled = dto
            .worlds
            .iter()
            .find(|w| w.id.instance == first && w.id.directory == "Shared")
            .unwrap();
        assert_eq!(labelled.key, format!("{first}:Shared"));
        assert_eq!(labelled.display_name, "Harbour");
        assert_eq!(labelled.backing, WorldBacking::Local);
        assert!(labelled.selected);
        assert!(labelled.issue.is_none());

        let duplicate = dto
            .worlds
            .iter()
            .find(|w| w.id.instance == second && w.id.directory == "Shared")
            .unwrap();
        assert_eq!(duplicate.key, format!("{second}:Shared"));
        assert_ne!(duplicate.key, labelled.key);
        assert_eq!(duplicate.display_name, "Shared");
        assert!(!duplicate.selected);

        let server_bound = dto
            .worlds
            .iter()
            .find(|w| w.id.instance == bound && w.id.directory == "Bound")
            .unwrap();
        assert_eq!(server_bound.backing, WorldBacking::ServerBound);

        let encoded = serde_json::to_value(labelled).unwrap();
        assert_eq!(encoded["id"]["instance"], first.to_string());
        assert_eq!(encoded["id"]["directory"], "Shared");
        assert_eq!(encoded["displayName"], "Harbour");
        assert_eq!(encoded["backing"], "local");
        assert_eq!(encoded["launch"], "unavailable");
        assert_eq!(
            fs::read(
                root.join("instances-v1")
                    .join(first.to_string())
                    .join("game/saves/Shared/level.dat"),
            )
            .unwrap(),
            level_before
        );
    }

    #[test]
    fn instance_targets_reads_worlds_servers_selection_and_missing_labels_without_writes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = create_profile(root, "Coast");
        let bound_id = create_profile(root, "Dedicated");
        write_world(root, id, "Meadow");
        write_world(root, id, "OldSave");

        let targets = carbon_profiles::change_instance_targets(
            root,
            id,
            None,
            TargetAction::LabelWorld {
                directory: "Meadow".to_owned(),
                label: Some("Sunny Meadow".to_owned()),
            },
        )
        .unwrap();
        let targets = carbon_profiles::change_instance_targets(
            root,
            id,
            targets.revision,
            TargetAction::LabelWorld {
                directory: "OldSave".to_owned(),
                label: Some("Archived".to_owned()),
            },
        )
        .unwrap();
        let targets = carbon_profiles::change_instance_targets(
            root,
            id,
            targets.revision,
            TargetAction::SaveDestination {
                id: None,
                name: "Lantern Bay".to_owned(),
                address: ServerAddress::parse(" PLAY.Example.ORG:25565 ").unwrap(),
            },
        )
        .unwrap();
        let server_id = targets.destinations[0].id;
        let targets = carbon_profiles::change_instance_targets(
            root,
            id,
            targets.revision,
            TargetAction::Select(Some(TargetKey::Server(server_id))),
        )
        .unwrap();
        fs::remove_dir_all(
            root.join("instances-v1")
                .join(id.to_string())
                .join("game/saves/OldSave"),
        )
        .unwrap();
        carbon_profiles::set_server_address(
            root,
            bound_id,
            None,
            Some(ServerAddress::parse("dedicated.example.org").unwrap()),
        )
        .unwrap();

        let prefs_path = root.join("personal").join(format!("targets-{id}.json"));
        let prefs_before = fs::read(&prefs_path).unwrap();

        let read = load_instance_targets(root, id).unwrap();
        assert_eq!(read.profile_id, id);
        assert_eq!(read.revision, targets.revision);
        assert_eq!(read.worlds.len(), 1);
        assert_eq!(read.worlds[0].directory, "Meadow");
        assert_eq!(read.worlds[0].name, "Sunny Meadow");
        assert_eq!(read.worlds[0].world_key, format!("{id}:Meadow"));
        assert_eq!(read.worlds[0].key, TargetKey::World("Meadow".to_owned()));
        assert_eq!(read.destinations.len(), 1);
        assert_eq!(read.destinations[0].id, server_id);
        assert_eq!(read.destinations[0].name, "Lantern Bay");
        assert_eq!(
            read.destinations[0].address.as_str(),
            "play.example.org:25565"
        );
        assert_eq!(read.selected, Some(TargetKey::Server(server_id)));
        assert!(read.world_issue.is_none());
        assert_eq!(
            read.missing_labels,
            vec![MissingWorldLabelDto {
                directory: "OldSave".to_owned(),
                label: "Archived".to_owned(),
            }]
        );
        assert_eq!(fs::read(&prefs_path).unwrap(), prefs_before);

        let encoded = serde_json::to_value(&read).unwrap();
        assert_eq!(encoded["profileId"], id.to_string());
        assert_eq!(encoded["selected"]["kind"], "server");
        assert_eq!(encoded["selected"]["id"], server_id.to_string());
        assert_eq!(encoded["worlds"][0]["worldKey"], format!("{id}:Meadow"));
        assert_eq!(encoded["missingLabels"][0]["directory"], "OldSave");

        // Reject invalid, unknown, and dedicated server-bound profiles.
        assert_eq!(
            load_instance_targets(root, Uuid::nil()).unwrap_err(),
            INVALID_PROFILE_ID
        );
        assert!(load_instance_targets(root, Uuid::from_u128(7)).is_err());
        assert!(load_instance_targets(root, Uuid::new_v4()).is_err());
        assert_eq!(
            load_instance_targets(root, bound_id).unwrap_err(),
            "This dedicated instance uses its saved server address."
        );
    }

    #[cfg(unix)]
    #[test]
    fn instance_targets_refuses_linked_save_entries_without_exposing_external_paths() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = create_profile(root, "Linked");
        let external = root.join("external-secret-dir");
        fs::create_dir(&external).unwrap();
        fs::write(external.join("level.dat"), b"external").unwrap();
        let saves = root
            .join("instances-v1")
            .join(id.to_string())
            .join("game/saves");
        write_world(root, id, "Safe");
        symlink(&external, saves.join("Link")).unwrap();

        let read = load_instance_targets(root, id).unwrap();
        assert_eq!(read.worlds.len(), 1);
        assert_eq!(read.worlds[0].directory, "Safe");
        let serialized = serde_json::to_string(&read).unwrap();
        assert!(!serialized.contains("external-secret-dir"));
        assert!(!serialized.contains("Link"));
    }

    #[test]
    fn world_preview_reports_only_confirmed_visits_and_never_fabricates_images() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let first = create_profile(root, "Alpha");
        let second = create_profile(root, "Beta");
        write_world(root, first, "Forest");
        // Passive target selection is never visit evidence.
        carbon_profiles::change_instance_targets(
            root,
            first,
            None,
            TargetAction::Select(Some(TargetKey::World("Forest".to_owned()))),
        )
        .unwrap();

        let previews = WorldPreviewStore::default();
        let empty = load_world_preview(root, &previews, first).unwrap();
        assert!(empty.visit.is_none());
        assert_eq!(empty.status_message, NO_VERIFIED_VISIT);

        // Unknown and malformed profile IDs are refused before reading previews.
        assert_eq!(
            load_world_preview(root, &previews, Uuid::nil()).unwrap_err(),
            INVALID_PROFILE_ID
        );
        assert_eq!(
            load_world_preview(root, &previews, Uuid::new_v4()).unwrap_err(),
            MISSING_PROFILE
        );

        // Unconfirmed lifecycle events must leave preview empty.
        for observation in [
            EntryObservation::ProcessStarted,
            EntryObservation::ConnectionAttempted,
            EntryObservation::Failed,
        ] {
            assert_eq!(previews.observe_entry(observation), EntryUpdate::Unchanged);
        }
        assert!(load_world_preview(root, &previews, first)
            .unwrap()
            .visit
            .is_none());

        let local_key = EntryKey {
            instance: first,
            sequence: 1,
            destination: Destination::LocalWorld("Forest".to_owned()),
            dimension: "minecraft:overworld".to_owned(),
        };
        assert_eq!(
            previews.observe_entry(EntryObservation::Confirmed {
                key: local_key.clone(),
                display_name: "Forest".to_owned(),
            }),
            EntryUpdate::Recorded
        );
        assert!(previews.update_map(
            &local_key,
            1,
            WorldMap::Drawable {
                coverage: Coverage::Partial,
                image: (),
            }
        ));
        let recorded = load_world_preview(root, &previews, first).unwrap();
        let visit = recorded.visit.as_ref().unwrap();
        assert_eq!(visit.key.instance, first);
        assert_eq!(visit.key.sequence, 1);
        assert_eq!(
            visit.key.destination,
            WorldDestinationDto::LocalWorld {
                directory: "Forest".to_owned(),
            }
        );
        assert_eq!(
            visit.map,
            WorldMapDto::Drawable {
                coverage: CoverageDto::Partial,
                image_available: false,
            }
        );
        assert_eq!(visit.status_message, PARTIAL_MAP_COVERAGE);
        let encoded = serde_json::to_value(&recorded).unwrap();
        assert_eq!(encoded["visit"]["map"]["state"], "drawable");
        assert_eq!(encoded["visit"]["map"]["coverage"], "partial");
        assert_eq!(encoded["visit"]["map"]["imageAvailable"], false);

        // Confirmed visit on first never leaks to second.
        assert!(load_world_preview(root, &previews, second)
            .unwrap()
            .visit
            .is_none());

        // Stale sequence is ignored; newer confirmed multiplayer visit replaces it.
        assert_eq!(
            previews.observe_entry(EntryObservation::Confirmed {
                key: local_key.clone(),
                display_name: "Stale".to_owned(),
            }),
            EntryUpdate::Stale
        );
        let mp_key = EntryKey {
            instance: first,
            sequence: 2,
            destination: Destination::Multiplayer(
                ServerAddress::parse("play.example.org").unwrap(),
            ),
            dimension: "minecraft:the_nether".to_owned(),
        };
        assert_eq!(
            previews.observe_entry(EntryObservation::Confirmed {
                key: mp_key.clone(),
                display_name: "Lantern Bay".to_owned(),
            }),
            EntryUpdate::Recorded
        );
        assert!(!previews.update_map(&local_key, 2, WorldMap::Unreadable));
        let mp_read = load_world_preview(root, &previews, first).unwrap();
        let mp_visit = mp_read.visit.as_ref().unwrap();
        assert_eq!(
            mp_visit.key.destination,
            WorldDestinationDto::Multiplayer {
                address: "play.example.org".to_owned(),
            }
        );
        assert_eq!(mp_visit.map, WorldMapDto::NoCapture);
        assert_eq!(mp_visit.status_message, NO_MAP_CAPTURE);
        assert_eq!(mp_read.status_message, NO_MAP_CAPTURE);

        assert!(previews.update_map(&mp_key, 1, WorldMap::Preparing));
        assert_eq!(
            load_world_preview(root, &previews, first)
                .unwrap()
                .status_message,
            PREPARING_MAP
        );
        assert!(previews.update_map(&mp_key, 1, WorldMap::Unsupported));
        assert_eq!(
            load_world_preview(root, &previews, first)
                .unwrap()
                .status_message,
            UNSUPPORTED_MAP
        );
        assert!(previews.update_map(&mp_key, 2, WorldMap::Unreadable));
        assert_eq!(
            load_world_preview(root, &previews, first)
                .unwrap()
                .status_message,
            UNREADABLE_MAP
        );
        assert!(previews.update_map(
            &mp_key,
            3,
            WorldMap::Drawable {
                coverage: Coverage::Complete,
                image: (),
            }
        ));
        assert_eq!(
            load_world_preview(root, &previews, first)
                .unwrap()
                .status_message,
            ""
        );
    }

    #[test]
    fn uninitialized_root_refuses_unknown_preview_without_creating_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let previews = WorldPreviewStore::default();
        assert_eq!(
            load_world_preview(root, &previews, Uuid::new_v4()).unwrap_err(),
            MISSING_PROFILE
        );
        assert!(!root.join("personal").exists());
    }
}
