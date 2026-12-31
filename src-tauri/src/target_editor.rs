// SPDX-License-Identifier: MPL-2.0
//! Tauri commands porting GPUI's saved launch-target editor (`popup/targets.rs`)
//! and opt-in `servers.dat` import preview/confirmation (`popup/home_targets.rs`).
//!
//! All target validation, compare-and-swap locking, symlink-safe save scanning,
//! gzip/NBT bounds, deduplication, and preference byte budgets stay inside
//! `carbon-profiles`. No command accepts or returns a filesystem path from the
//! webview, and every command validates the invoking main window and UUID v4
//! identities.

use crate::Library;
use carbon_profiles::{
    InstanceTargets, ProfileAction, SavedDestination, ServerAddress, ServerImport, TargetAction,
    TargetKey, VanillaVersion, WorldId,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fmt::Write as _,
    fs::{self, File},
    io::Read,
    path::Path,
    sync::{Arc, Mutex},
};
use tauri::{State, WebviewWindow};
use uuid::{Uuid, Version};

const MAX_SOURCE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_PREVIEW_ENTRIES: usize = 200;

const MAIN_WINDOW_ONLY: &str = "Launch target commands are only available to the main window.";
const INVALID_PROFILE_ID: &str = "Invalid profile identity. Reload the profile library.";
const INVALID_DESTINATION_ID: &str = "Invalid destination identity. Refresh the target list.";
const INVALID_REVISION: &str = "Invalid target revision. Refresh the target list.";
const INVALID_IMPORT_ID: &str = "Invalid import preview identity. Preview the servers file again.";
const EDITOR_UNAVAILABLE: &str =
    "The launch target editor is unavailable. Restart Carbon Desktop and try again.";
const EDITOR_BUSY: &str = "A server import operation is already in progress.";
const STALE_IMPORT_PREVIEW: &str =
    "This import preview is no longer active. Preview the servers file again.";
const STALE_IMPORT_REVISION: &str =
    "Launch targets changed in another window. Preview the import again before confirming.";
const DESTINATION_CHANGED: &str =
    "This destination changed. Review the current address before copying.";
const SOURCE_UNAVAILABLE: &str = "The selected file could not be read safely.";
const SOURCE_NOT_REGULAR: &str = "Choose a regular servers.dat file (links are refused).";
const SOURCE_TOO_LARGE: &str = "The selected file exceeds the 8 MiB servers.dat limit.";
const INTERRUPTED_READ: &str = "Reading saved launch targets was interrupted.";
const INTERRUPTED_WRITE: &str = "Saving launch targets was interrupted.";
const INTERRUPTED_COPY_CHECK: &str = "Verifying the destination address was interrupted.";
const INTERRUPTED_PREVIEW: &str = "Previewing the saved server list was interrupted.";
const INTERRUPTED_IMPORT: &str = "Importing saved servers was interrupted.";

const MSG_TARGET_SAVED: &str = "Target choice saved.";
const MSG_DESTINATION_SAVED: &str = "Destination saved.";
const MSG_DESTINATION_REMOVED: &str = "Destination removed.";
const MSG_WORLD_LABEL_SAVED: &str = "Save label updated.";
const MSG_MISSING_LABEL_REMOVED: &str = "Missing save label removed.";

#[derive(Clone, Default)]
pub struct TargetEditorState {
    inner: Arc<Mutex<EditorInner>>,
}

#[derive(Default)]
struct EditorInner {
    picker_active: bool,
    confirming: bool,
    staged: Option<StagedImport>,
}

struct StagedImport {
    import_id: Uuid,
    profile_id: Uuid,
    expected_revision: Option<Uuid>,
    summary: ServerImport,
    rows: Vec<SavedDestination>,
}

struct PickerGuard {
    inner: Arc<Mutex<EditorInner>>,
}

impl Drop for PickerGuard {
    fn drop(&mut self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.picker_active = false;
    }
}

struct ConfirmGuard {
    inner: Arc<Mutex<EditorInner>>,
}

impl Drop for ConfirmGuard {
    fn drop(&mut self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.confirming = false;
    }
}

impl TargetEditorState {
    fn begin_picker(&self) -> Result<PickerGuard, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| EDITOR_UNAVAILABLE.to_owned())?;
        if inner.picker_active || inner.confirming {
            return Err(EDITOR_BUSY.to_owned());
        }
        inner.picker_active = true;
        Ok(PickerGuard {
            inner: self.inner.clone(),
        })
    }

    fn begin_confirm(&self) -> Result<ConfirmGuard, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| EDITOR_UNAVAILABLE.to_owned())?;
        if inner.picker_active || inner.confirming {
            return Err(EDITOR_BUSY.to_owned());
        }
        inner.confirming = true;
        Ok(ConfirmGuard {
            inner: self.inner.clone(),
        })
    }

    fn take_matching_staged(
        &self,
        profile_id: Uuid,
        import_id: Uuid,
    ) -> Result<StagedImport, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| EDITOR_UNAVAILABLE.to_owned())?;
        let matches = inner
            .staged
            .as_ref()
            .is_some_and(|item| item.import_id == import_id && item.profile_id == profile_id);
        if !matches {
            return Err(STALE_IMPORT_PREVIEW.to_owned());
        }
        Ok(inner.staged.take().expect("matched staged import"))
    }

    fn store_staged(&self, staged: StagedImport) -> Result<(), String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| EDITOR_UNAVAILABLE.to_owned())?;
        inner.staged = Some(staged);
        Ok(())
    }

    fn cancel_staged(&self, import_id: Uuid) -> Result<bool, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| EDITOR_UNAVAILABLE.to_owned())?;
        if inner
            .staged
            .as_ref()
            .is_some_and(|item| item.import_id == import_id)
        {
            inner.staged = None;
            return Ok(true);
        }
        Ok(false)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalWorldDto {
    pub world_key: String,
    pub directory: String,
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
#[serde(rename_all = "camelCase")]
pub struct TargetMutationResultDto {
    pub targets: InstanceTargetsDto,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DestinationAddressDto {
    pub address: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerPreviewEntryDto {
    pub name: String,
    pub address: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerImportSummaryDto {
    pub imported: usize,
    pub skipped: usize,
    pub listed: usize,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerImportPreviewDto {
    pub import_id: Uuid,
    pub profile_id: Uuid,
    pub expected_revision: Option<Uuid>,
    pub sha256: String,
    pub imported: usize,
    pub skipped: usize,
    pub listed: usize,
    pub summary_message: String,
    pub preview_entries: Vec<ServerPreviewEntryDto>,
    pub omitted_preview_count: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerImportCommitDto {
    pub targets: InstanceTargetsDto,
    pub summary: ServerImportSummaryDto,
}

/// Strict webview action surface. Carries no filesystem path and no bulk-import
/// shortcut; `servers.dat` imports must go through native picker preview and
/// confirmation commands.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum TargetEditorAction {
    Select {
        key: Option<TargetKey>,
    },
    SaveDestination {
        id: Option<Uuid>,
        name: String,
        address: String,
    },
    RemoveDestination {
        id: Uuid,
    },
    LabelWorld {
        directory: String,
        label: Option<String>,
    },
    ForgetMissingLabel {
        directory: String,
    },
}

fn ensure_main_label(label: &str) -> Result<(), String> {
    if label != "main" {
        return Err(MAIN_WINDOW_ONLY.to_owned());
    }
    Ok(())
}

fn ensure_main(window: &WebviewWindow) -> Result<(), String> {
    ensure_main_label(window.label())
}

fn ensure_random_id(id: Uuid, message: &str) -> Result<(), String> {
    if id.get_version() != Some(Version::Random) {
        return Err(message.to_owned());
    }
    Ok(())
}

fn ensure_optional_random_id(id: Option<Uuid>, message: &str) -> Result<(), String> {
    if let Some(value) = id {
        ensure_random_id(value, message)?;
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

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn to_targets_dto(profile_id: Uuid, targets: InstanceTargets) -> InstanceTargetsDto {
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
    InstanceTargetsDto {
        profile_id,
        revision: targets.revision,
        worlds,
        destinations: targets.destinations,
        selected: targets.selected,
        world_issue: targets.world_issue,
        missing_labels,
    }
}

fn require_profile(root: &Path, id: Uuid) -> Result<(), String> {
    if carbon_profiles::existing_profile(root, id)?.is_none() {
        return Err(INVALID_PROFILE_ID.to_owned());
    }
    Ok(())
}

fn load_targets(root: &Path, profile_id: Uuid) -> Result<InstanceTargetsDto, String> {
    ensure_random_id(profile_id, INVALID_PROFILE_ID)?;
    require_profile(root, profile_id)?;
    let targets = carbon_profiles::instance_targets(root, profile_id)?;
    Ok(to_targets_dto(profile_id, targets))
}

fn apply_target_action(
    root: &Path,
    profile_id: Uuid,
    expected_revision: Option<Uuid>,
    action: TargetEditorAction,
) -> Result<TargetMutationResultDto, String> {
    ensure_random_id(profile_id, INVALID_PROFILE_ID)?;
    require_profile(root, profile_id)?;
    ensure_optional_random_id(expected_revision, INVALID_REVISION)?;
    let (domain_action, message) = match action {
        TargetEditorAction::Select { key } => {
            if let Some(TargetKey::Server(id)) = &key {
                ensure_random_id(*id, INVALID_DESTINATION_ID)?;
            }
            (TargetAction::Select(key), MSG_TARGET_SAVED)
        }
        TargetEditorAction::SaveDestination { id, name, address } => {
            ensure_optional_random_id(id, INVALID_DESTINATION_ID)?;
            let name = carbon_profiles::validate_target_label(&name)?.to_owned();
            let address = ServerAddress::parse(&address)?;
            (
                TargetAction::SaveDestination { id, name, address },
                MSG_DESTINATION_SAVED,
            )
        }
        TargetEditorAction::RemoveDestination { id } => {
            ensure_random_id(id, INVALID_DESTINATION_ID)?;
            (TargetAction::RemoveDestination(id), MSG_DESTINATION_REMOVED)
        }
        TargetEditorAction::LabelWorld { directory, label } => {
            let label = match label {
                None => None,
                Some(raw) if raw.trim().is_empty() => None,
                Some(raw) => Some(carbon_profiles::validate_target_label(&raw)?.to_owned()),
            };
            (
                TargetAction::LabelWorld { directory, label },
                MSG_WORLD_LABEL_SAVED,
            )
        }
        TargetEditorAction::ForgetMissingLabel { directory } => (
            TargetAction::ForgetMissingLabel(directory),
            MSG_MISSING_LABEL_REMOVED,
        ),
    };
    let updated = carbon_profiles::change_instance_targets(
        root,
        profile_id,
        expected_revision,
        domain_action,
    )?;
    Ok(TargetMutationResultDto {
        targets: to_targets_dto(profile_id, updated),
        message: message.to_owned(),
    })
}

fn verify_destination_copy(
    root: &Path,
    profile_id: Uuid,
    destination_id: Uuid,
    expected_address: &str,
) -> Result<DestinationAddressDto, String> {
    ensure_random_id(profile_id, INVALID_PROFILE_ID)?;
    require_profile(root, profile_id)?;
    ensure_random_id(destination_id, INVALID_DESTINATION_ID)?;
    let expected =
        ServerAddress::parse(expected_address).map_err(|_| DESTINATION_CHANGED.to_owned())?;
    let current = carbon_profiles::instance_targets(root, profile_id)?;
    let matches = current
        .destinations
        .iter()
        .any(|server| server.id == destination_id && server.address == expected);
    if !matches {
        return Err(DESTINATION_CHANGED.to_owned());
    }
    Ok(DestinationAddressDto {
        address: expected.to_string(),
    })
}

fn regular_source(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    meta.is_file() && !meta.is_symlink()
}

fn read_bounded_regular_file(source: &Path) -> Result<(Vec<u8>, String), String> {
    let link_meta = fs::symlink_metadata(source).map_err(|_| SOURCE_UNAVAILABLE.to_owned())?;
    if !regular_source(&link_meta) {
        return Err(SOURCE_NOT_REGULAR.to_owned());
    }
    if link_meta.len() > MAX_SOURCE_BYTES {
        return Err(SOURCE_TOO_LARGE.to_owned());
    }
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(source)
        .map_err(|_| SOURCE_UNAVAILABLE.to_owned())?;
    let opened_meta = file.metadata().map_err(|_| SOURCE_UNAVAILABLE.to_owned())?;
    if !regular_source(&opened_meta) {
        return Err(SOURCE_NOT_REGULAR.to_owned());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if link_meta.dev() != opened_meta.dev() || link_meta.ino() != opened_meta.ino() {
            return Err(SOURCE_NOT_REGULAR.to_owned());
        }
    }
    if opened_meta.len() > MAX_SOURCE_BYTES {
        return Err(SOURCE_TOO_LARGE.to_owned());
    }
    let mut bytes = Vec::new();
    file.take(MAX_SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| SOURCE_UNAVAILABLE.to_owned())?;
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err(SOURCE_TOO_LARGE.to_owned());
    }
    let digest = sha256_hex(&bytes);
    Ok((bytes, digest))
}

/// Preview an untrusted `servers.dat` using only existing `carbon_profiles` APIs:
/// copy the bounded regular file once into a disposable temp root seeded with the
/// profile's current destinations, run `import_saved_servers` there, and stage the
/// validated result rows for single-use, CAS-guarded confirmation.
fn stage_servers_dat_preview(
    root: &Path,
    state: &TargetEditorState,
    profile_id: Uuid,
    source: &Path,
) -> Result<ServerImportPreviewDto, String> {
    ensure_random_id(profile_id, INVALID_PROFILE_ID)?;
    require_profile(root, profile_id)?;
    // Validate the target profile exists and is not server-bound before reading
    // the chosen file.
    let current = carbon_profiles::instance_targets(root, profile_id)?;
    let (bytes, sha256) = read_bounded_regular_file(source)?;

    let stage_dir = tempfile::tempdir().map_err(|_| INTERRUPTED_PREVIEW.to_owned())?;
    let staged_dat = stage_dir.path().join("servers.dat");
    fs::write(&staged_dat, &bytes).map_err(|_| SOURCE_UNAVAILABLE.to_owned())?;

    let stage_root = stage_dir.path().join("preview-root");
    let staged_profiles = carbon_profiles::change(
        &stage_root,
        ProfileAction::Create {
            name: "Import preview".to_owned(),
            version: VanillaVersion::Release26_3,
            memory_mib: 2048,
            window_width: 1280,
            window_height: 720,
        },
    )?;
    let staged_profile_id = staged_profiles
        .first()
        .ok_or_else(|| INTERRUPTED_PREVIEW.to_owned())?
        .id;

    let existing_len = current.destinations.len();
    if existing_len > 0 {
        carbon_profiles::change_instance_targets(
            &stage_root,
            staged_profile_id,
            None,
            TargetAction::ImportDestinations(current.destinations),
        )?;
    }

    let summary =
        carbon_profiles::import_saved_servers(&stage_root, staged_profile_id, &staged_dat)?;
    let staged_after = carbon_profiles::instance_targets(&stage_root, staged_profile_id)?;
    let rows: Vec<SavedDestination> = staged_after
        .destinations
        .into_iter()
        .skip(existing_len)
        .collect();
    if rows.len() != summary.imported {
        return Err(INTERRUPTED_PREVIEW.to_owned());
    }

    let preview_entries: Vec<ServerPreviewEntryDto> = rows
        .iter()
        .take(MAX_PREVIEW_ENTRIES)
        .map(|row| ServerPreviewEntryDto {
            name: row.name.clone(),
            address: row.address.to_string(),
        })
        .collect();
    let omitted_preview_count = rows.len().saturating_sub(MAX_PREVIEW_ENTRIES);
    let import_id = Uuid::new_v4();
    let summary_message = summary.message();
    let dto = ServerImportPreviewDto {
        import_id,
        profile_id,
        expected_revision: current.revision,
        sha256,
        imported: summary.imported,
        skipped: summary.skipped,
        listed: summary.listed,
        summary_message,
        preview_entries,
        omitted_preview_count,
    };

    state.store_staged(StagedImport {
        import_id,
        profile_id,
        expected_revision: current.revision,
        summary,
        rows,
    })?;
    Ok(dto)
}

fn commit_servers_dat_import(
    root: &Path,
    state: &TargetEditorState,
    profile_id: Uuid,
    import_id: Uuid,
    expected_revision: Option<Uuid>,
) -> Result<ServerImportCommitDto, String> {
    ensure_random_id(profile_id, INVALID_PROFILE_ID)?;
    ensure_random_id(import_id, INVALID_IMPORT_ID)?;
    ensure_optional_random_id(expected_revision, INVALID_REVISION)?;
    let _confirm = state.begin_confirm()?;
    let staged = state.take_matching_staged(profile_id, import_id)?;
    require_profile(root, profile_id)?;
    if staged.expected_revision != expected_revision {
        return Err(STALE_IMPORT_REVISION.to_owned());
    }
    let summary_dto = ServerImportSummaryDto {
        imported: staged.summary.imported,
        skipped: staged.summary.skipped,
        listed: staged.summary.listed,
        message: staged.summary.message(),
    };
    if staged.rows.is_empty() {
        let current = carbon_profiles::instance_targets(root, profile_id)?;
        if current.revision != staged.expected_revision {
            return Err(STALE_IMPORT_REVISION.to_owned());
        }
        return Ok(ServerImportCommitDto {
            targets: to_targets_dto(profile_id, current),
            summary: summary_dto,
        });
    }
    let updated = carbon_profiles::change_instance_targets(
        root,
        profile_id,
        staged.expected_revision,
        TargetAction::ImportDestinations(staged.rows),
    )
    .map_err(|error| {
        if error.contains("changed in another window") {
            STALE_IMPORT_REVISION.to_owned()
        } else {
            error
        }
    })?;
    Ok(ServerImportCommitDto {
        targets: to_targets_dto(profile_id, updated),
        summary: summary_dto,
    })
}

fn cancel_preview(state: &TargetEditorState, import_id: Uuid) -> Result<bool, String> {
    ensure_random_id(import_id, INVALID_IMPORT_ID)?;
    state.cancel_staged(import_id)
}

#[tauri::command]
pub async fn read_target_editor(
    window: WebviewWindow,
    root: State<'_, Library>,
    profile_id: Uuid,
) -> Result<InstanceTargetsDto, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    blocking(INTERRUPTED_READ, move || load_targets(&path, profile_id)).await
}

#[tauri::command]
pub async fn change_instance_target(
    window: WebviewWindow,
    root: State<'_, Library>,
    editor: State<'_, TargetEditorState>,
    profile_id: Uuid,
    expected_revision: Option<Uuid>,
    action: TargetEditorAction,
) -> Result<TargetMutationResultDto, String> {
    ensure_main(&window)?;
    let reservation = editor.begin_confirm()?;
    let path = root.0.clone();
    blocking(INTERRUPTED_WRITE, move || {
        let _reservation = reservation;
        apply_target_action(&path, profile_id, expected_revision, action)
    })
    .await
}

#[tauri::command]
pub async fn copy_destination_address(
    window: WebviewWindow,
    root: State<'_, Library>,
    profile_id: Uuid,
    destination_id: Uuid,
    expected_address: String,
) -> Result<DestinationAddressDto, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    blocking(INTERRUPTED_COPY_CHECK, move || {
        verify_destination_copy(&path, profile_id, destination_id, &expected_address)
    })
    .await
}

#[tauri::command]
pub async fn preview_servers_dat_import(
    window: WebviewWindow,
    root: State<'_, Library>,
    editor: State<'_, TargetEditorState>,
    profile_id: Uuid,
) -> Result<Option<ServerImportPreviewDto>, String> {
    ensure_main(&window)?;
    ensure_random_id(profile_id, INVALID_PROFILE_ID)?;
    let picker = editor.begin_picker()?;
    let path = root.0.clone();
    let check_root = path.clone();
    blocking(INTERRUPTED_READ, move || {
        load_targets(&check_root, profile_id).map(|_| ())
    })
    .await?;
    let _reservation = crate::setup::reserve_picker(&window)?;
    let chosen = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Import saved servers")
        .add_filter("Minecraft servers", &["dat"])
        .pick_file()
        .await;
    let Some(file) = chosen else {
        return Ok(None);
    };
    let source = file.path().to_path_buf();
    let state = editor.inner().clone();
    blocking(INTERRUPTED_PREVIEW, move || {
        let _picker = picker;
        stage_servers_dat_preview(&path, &state, profile_id, &source).map(Some)
    })
    .await
}

#[tauri::command]
pub async fn confirm_servers_dat_import(
    window: WebviewWindow,
    root: State<'_, Library>,
    editor: State<'_, TargetEditorState>,
    profile_id: Uuid,
    import_id: Uuid,
    expected_revision: Option<Uuid>,
) -> Result<ServerImportCommitDto, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    let state = editor.inner().clone();
    blocking(INTERRUPTED_IMPORT, move || {
        commit_servers_dat_import(&path, &state, profile_id, import_id, expected_revision)
    })
    .await
}

#[tauri::command]
pub fn cancel_servers_dat_import(
    window: WebviewWindow,
    editor: State<'_, TargetEditorState>,
    import_id: Uuid,
) -> Result<bool, String> {
    ensure_main(&window)?;
    cancel_preview(editor.inner(), import_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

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

    fn write_world(root: &Path, profile_id: Uuid, directory: &str) {
        let save = root
            .join("instances-v1")
            .join(profile_id.to_string())
            .join("game/saves")
            .join(directory);
        fs::create_dir_all(&save).unwrap();
        fs::write(save.join("level.dat"), b"synthetic-level").unwrap();
    }

    fn prefs_path(root: &Path, profile_id: Uuid) -> PathBuf {
        root.join("personal")
            .join(format!("targets-{profile_id}.json"))
    }

    // --- pure-std synthetic servers.dat builder (stored deflate + IEEE CRC32) ---

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xedb8_8320 & mask);
            }
        }
        !crc
    }

    fn gzip_stored(payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
        if payload.is_empty() {
            out.extend_from_slice(&[0x01, 0x00, 0x00, 0xff, 0xff]);
        } else {
            let chunks: Vec<&[u8]> = payload.chunks(65_535).collect();
            for (index, chunk) in chunks.iter().enumerate() {
                out.push(u8::from(index + 1 == chunks.len()));
                let len = chunk.len() as u16;
                out.extend_from_slice(&len.to_le_bytes());
                out.extend_from_slice(&(!len).to_le_bytes());
                out.extend_from_slice(chunk);
            }
        }
        out.extend_from_slice(&crc32(payload).to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out
    }

    fn servers_nbt(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut out = Vec::new();
        let write_str = |buf: &mut Vec<u8>, s: &str| {
            buf.extend_from_slice(&(s.len() as u16).to_be_bytes());
            buf.extend_from_slice(s.as_bytes());
        };
        out.push(10); // TAG_Compound root
        write_str(&mut out, "");
        out.push(9); // TAG_List
        write_str(&mut out, "servers");
        out.push(10); // TAG_Compound elements
        out.extend_from_slice(&(entries.len() as i32).to_be_bytes());
        for (name, ip) in entries {
            out.push(8); // TAG_String
            write_str(&mut out, "name");
            write_str(&mut out, name);
            out.push(8); // TAG_String
            write_str(&mut out, "ip");
            write_str(&mut out, ip);
            out.push(0); // TAG_End server
        }
        out.push(0); // TAG_End root
        out
    }

    fn write_servers_dat(dir: &Path, name: &str, entries: &[(&str, &str)]) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, gzip_stored(&servers_nbt(entries))).unwrap();
        path
    }

    #[test]
    fn main_window_and_uuid_v4_guards_refuse_invalid_callers_and_ids() {
        assert!(ensure_main_label("main").is_ok());
        for label in ["", "child", "Main", "settings"] {
            assert_eq!(ensure_main_label(label).unwrap_err(), MAIN_WINDOW_ONLY);
        }

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let state = TargetEditorState::default();
        let non_v4 = Uuid::from_u128(7);

        for invalid in [Uuid::nil(), non_v4] {
            assert_eq!(load_targets(root, invalid).unwrap_err(), INVALID_PROFILE_ID);
            assert_eq!(
                apply_target_action(
                    root,
                    invalid,
                    None,
                    TargetEditorAction::Select { key: None }
                )
                .unwrap_err(),
                INVALID_PROFILE_ID
            );
            assert_eq!(
                cancel_preview(&state, invalid).unwrap_err(),
                INVALID_IMPORT_ID
            );
        }

        let profile_id = create_profile(root, "Guards");
        assert_eq!(
            apply_target_action(
                root,
                profile_id,
                Some(non_v4),
                TargetEditorAction::Select { key: None }
            )
            .unwrap_err(),
            INVALID_REVISION
        );
        assert_eq!(
            apply_target_action(
                root,
                profile_id,
                None,
                TargetEditorAction::RemoveDestination { id: non_v4 }
            )
            .unwrap_err(),
            INVALID_DESTINATION_ID
        );
        assert_eq!(
            apply_target_action(
                root,
                profile_id,
                None,
                TargetEditorAction::Select {
                    key: Some(TargetKey::Server(non_v4))
                }
            )
            .unwrap_err(),
            INVALID_DESTINATION_ID
        );
        assert_eq!(
            apply_target_action(
                root,
                profile_id,
                None,
                TargetEditorAction::SaveDestination {
                    id: Some(non_v4),
                    name: "Bad".to_owned(),
                    address: "play.example.org".to_owned(),
                }
            )
            .unwrap_err(),
            INVALID_DESTINATION_ID
        );
    }

    #[test]
    fn action_wire_format_denies_arbitrary_paths_and_bulk_import() {
        for payload in [
            serde_json::json!({"kind": "importDestinations", "rows": []}),
            serde_json::json!({"kind": "importServers", "path": "C:/servers.dat"}),
            serde_json::json!({
                "kind": "saveDestination",
                "id": null,
                "name": "SMP",
                "address": "play.example.org",
                "path": "/tmp/servers.dat"
            }),
            serde_json::json!({
                "kind": "labelWorld",
                "directory": "Meadow",
                "label": "Home",
                "source": "C:/elsewhere"
            }),
        ] {
            assert!(
                serde_json::from_value::<TargetEditorAction>(payload).is_err(),
                "path or bulk-import payload must be denied"
            );
        }

        let valid: TargetEditorAction = serde_json::from_value(serde_json::json!({
            "kind": "saveDestination",
            "id": null,
            "name": "Lantern Bay",
            "address": "play.example.org:25565"
        }))
        .unwrap();
        assert_eq!(
            valid,
            TargetEditorAction::SaveDestination {
                id: None,
                name: "Lantern Bay".to_owned(),
                address: "play.example.org:25565".to_owned(),
            }
        );
    }

    #[test]
    fn crud_labels_selection_copy_and_stale_cas_match_gpui_contract() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let profile_id = create_profile(root, "Coast");
        write_world(root, profile_id, "Meadow");
        write_world(root, profile_id, "OldSave");

        // Add destination with normalized address.
        let added = apply_target_action(
            root,
            profile_id,
            None,
            TargetEditorAction::SaveDestination {
                id: None,
                name: "  Lantern Bay  ".to_owned(),
                address: " PLAY.Example.ORG:25565 ".to_owned(),
            },
        )
        .unwrap();
        assert_eq!(added.message, MSG_DESTINATION_SAVED);
        assert_eq!(added.targets.destinations.len(), 1);
        let server_id = added.targets.destinations[0].id;
        assert_eq!(added.targets.destinations[0].name, "Lantern Bay");
        assert_eq!(
            added.targets.destinations[0].address.as_str(),
            "play.example.org:25565"
        );

        // Stale revision is rejected without mutating saved bytes.
        let before_bytes = fs::read(prefs_path(root, profile_id)).unwrap();
        let stale_err = apply_target_action(
            root,
            profile_id,
            None,
            TargetEditorAction::RemoveDestination { id: server_id },
        )
        .unwrap_err();
        assert!(
            stale_err.contains("changed in another window"),
            "{stale_err}"
        );
        assert_eq!(
            fs::read(prefs_path(root, profile_id)).unwrap(),
            before_bytes
        );

        // Copy verification accepts normalized match and rejects changed address.
        let copied =
            verify_destination_copy(root, profile_id, server_id, "PLAY.example.org:25565").unwrap();
        assert_eq!(copied.address, "play.example.org:25565");
        assert_eq!(
            verify_destination_copy(root, profile_id, server_id, "other.example.org").unwrap_err(),
            DESTINATION_CHANGED
        );

        // Edit destination and verify old address fails copy guard.
        let edited = apply_target_action(
            root,
            profile_id,
            added.targets.revision,
            TargetEditorAction::SaveDestination {
                id: Some(server_id),
                name: "Harbour".to_owned(),
                address: "harbour.example.org".to_owned(),
            },
        )
        .unwrap();
        assert_eq!(edited.message, MSG_DESTINATION_SAVED);
        assert_eq!(
            verify_destination_copy(root, profile_id, server_id, "play.example.org:25565")
                .unwrap_err(),
            DESTINATION_CHANGED
        );

        // Select destination, label worlds, clear one via blank label, forget missing label.
        let selected = apply_target_action(
            root,
            profile_id,
            edited.targets.revision,
            TargetEditorAction::Select {
                key: Some(TargetKey::Server(server_id)),
            },
        )
        .unwrap();
        assert_eq!(selected.message, MSG_TARGET_SAVED);
        assert_eq!(
            selected.targets.selected,
            Some(TargetKey::Server(server_id))
        );

        let labeled = apply_target_action(
            root,
            profile_id,
            selected.targets.revision,
            TargetEditorAction::LabelWorld {
                directory: "Meadow".to_owned(),
                label: Some("Sunny Meadow".to_owned()),
            },
        )
        .unwrap();
        assert_eq!(labeled.message, MSG_WORLD_LABEL_SAVED);
        let cleared = apply_target_action(
            root,
            profile_id,
            labeled.targets.revision,
            TargetEditorAction::LabelWorld {
                directory: "Meadow".to_owned(),
                label: Some("   ".to_owned()),
            },
        )
        .unwrap();
        assert_eq!(
            cleared
                .targets
                .worlds
                .iter()
                .find(|w| w.directory == "Meadow")
                .unwrap()
                .name,
            "Meadow"
        );

        let old_labeled = apply_target_action(
            root,
            profile_id,
            cleared.targets.revision,
            TargetEditorAction::LabelWorld {
                directory: "OldSave".to_owned(),
                label: Some("Archived".to_owned()),
            },
        )
        .unwrap();
        fs::remove_dir_all(
            root.join("instances-v1")
                .join(profile_id.to_string())
                .join("game/saves/OldSave"),
        )
        .unwrap();
        let reloaded = load_targets(root, profile_id).unwrap();
        assert_eq!(
            reloaded.missing_labels,
            vec![MissingWorldLabelDto {
                directory: "OldSave".to_owned(),
                label: "Archived".to_owned(),
            }]
        );
        let forgot = apply_target_action(
            root,
            profile_id,
            old_labeled.targets.revision,
            TargetEditorAction::ForgetMissingLabel {
                directory: "OldSave".to_owned(),
            },
        )
        .unwrap();
        assert_eq!(forgot.message, MSG_MISSING_LABEL_REMOVED);
        assert!(forgot.targets.missing_labels.is_empty());

        // Remove selected destination clears selection.
        let removed = apply_target_action(
            root,
            profile_id,
            forgot.targets.revision,
            TargetEditorAction::RemoveDestination { id: server_id },
        )
        .unwrap();
        assert_eq!(removed.message, MSG_DESTINATION_REMOVED);
        assert!(removed.targets.destinations.is_empty());
        assert!(removed.targets.selected.is_none());
    }

    #[test]
    fn servers_dat_preview_confirm_cancel_dedupe_and_toctou_safety() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("lib");
        fs::create_dir_all(&root).unwrap();
        let profile_id = create_profile(&root, "Importer");
        let state = TargetEditorState::default();

        // Seed one existing destination to test duplicate skipping.
        let seeded = apply_target_action(
            &root,
            profile_id,
            None,
            TargetEditorAction::SaveDestination {
                id: None,
                name: "Existing Alpha".to_owned(),
                address: "ALPHA.example.net".to_owned(),
            },
        )
        .unwrap();
        let prefs = prefs_path(&root, profile_id);
        let before_preview = fs::read(&prefs).unwrap();

        let dat = write_servers_dat(
            temp.path(),
            "servers.dat",
            &[
                ("Alpha dup", "alpha.example.net"),
                ("Beta", "beta.example.net:25566"),
                ("", "gamma.example.net"),
            ],
        );

        let preview = stage_servers_dat_preview(&root, &state, profile_id, &dat).unwrap();
        // Preview must not write to the real library.
        assert_eq!(fs::read(&prefs).unwrap(), before_preview);
        assert_eq!(preview.profile_id, profile_id);
        assert_eq!(preview.expected_revision, seeded.targets.revision);
        assert_eq!(preview.listed, 3);
        assert_eq!(preview.skipped, 1);
        assert_eq!(preview.imported, 2);
        assert_eq!(preview.sha256.len(), 64);
        assert_eq!(preview.omitted_preview_count, 0);
        assert_eq!(preview.preview_entries.len(), 2);
        assert_eq!(preview.preview_entries[0].name, "Beta");
        assert_eq!(preview.preview_entries[0].address, "beta.example.net:25566");
        assert_eq!(preview.preview_entries[1].name, "gamma.example.net");
        assert_eq!(
            preview.summary_message,
            "Imported 2 saved servers. Skipped 1 already saved."
        );

        // Zero filesystem path leakage in serialized DTO.
        let wire = serde_json::to_string(&preview).unwrap();
        assert!(!wire.contains("servers.dat"), "{wire}");
        assert!(
            !wire.contains(&temp.path().to_string_lossy().to_string()),
            "{wire}"
        );

        // Overwrite the original file on disk before confirming: confirm must
        // commit the exact reviewed preview bytes, not the altered file.
        write_servers_dat(temp.path(), "servers.dat", &[("Evil", "evil.example.net")]);

        // Confirm with wrong profile ID is refused without consuming the preview.
        assert_eq!(
            commit_servers_dat_import(
                &root,
                &state,
                Uuid::new_v4(),
                preview.import_id,
                preview.expected_revision
            )
            .unwrap_err(),
            STALE_IMPORT_PREVIEW
        );

        // Confirm commits atomically and preserves existing entry.
        let committed = commit_servers_dat_import(
            &root,
            &state,
            profile_id,
            preview.import_id,
            preview.expected_revision,
        )
        .unwrap();
        assert_eq!(committed.summary.imported, 2);
        assert_eq!(committed.summary.skipped, 1);
        assert_eq!(committed.targets.destinations.len(), 3);
        assert_eq!(committed.targets.destinations[0].name, "Existing Alpha");
        assert_eq!(committed.targets.destinations[1].name, "Beta");
        assert_eq!(committed.targets.destinations[2].name, "gamma.example.net");

        // Replaying the consumed import_id must fail.
        assert_eq!(
            commit_servers_dat_import(
                &root,
                &state,
                profile_id,
                preview.import_id,
                preview.expected_revision
            )
            .unwrap_err(),
            STALE_IMPORT_PREVIEW
        );

        // Cancel invalidates a staged preview cleanly.
        let cancel_dat = write_servers_dat(
            temp.path(),
            "cancel.dat",
            &[("Cancelled", "cancel.example.net")],
        );
        let staged_cancel =
            stage_servers_dat_preview(&root, &state, profile_id, &cancel_dat).unwrap();
        assert!(!cancel_preview(&state, Uuid::new_v4()).unwrap());
        assert!(cancel_preview(&state, staged_cancel.import_id).unwrap());
        assert_eq!(
            commit_servers_dat_import(
                &root,
                &state,
                profile_id,
                staged_cancel.import_id,
                staged_cancel.expected_revision
            )
            .unwrap_err(),
            STALE_IMPORT_PREVIEW
        );
        assert_eq!(
            load_targets(&root, profile_id).unwrap().destinations.len(),
            3
        );
    }

    #[test]
    fn stale_revision_and_empty_or_invalid_servers_dat_refuse_safely() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("lib");
        fs::create_dir_all(&root).unwrap();
        let profile_id = create_profile(&root, "Stale");
        let bound_id = create_profile(&root, "Bound");
        carbon_profiles::set_server_address(
            &root,
            bound_id,
            None,
            Some(ServerAddress::parse("dedicated.example.org").unwrap()),
        )
        .unwrap();
        let state = TargetEditorState::default();

        // Dedicated server-bound profile is refused before touching source.
        let missing = temp.path().join("nonexistent.dat");
        assert_eq!(
            stage_servers_dat_preview(&root, &state, bound_id, &missing).unwrap_err(),
            "This dedicated instance uses its saved server address."
        );

        // Preview staged at rev A, then another window saves -> confirm must reject.
        let dat = write_servers_dat(temp.path(), "race.dat", &[("Late", "late.example.net")]);
        let preview = stage_servers_dat_preview(&root, &state, profile_id, &dat).unwrap();
        apply_target_action(
            &root,
            profile_id,
            None,
            TargetEditorAction::SaveDestination {
                id: None,
                name: "Winner".to_owned(),
                address: "winner.example.net".to_owned(),
            },
        )
        .unwrap();
        assert_eq!(
            commit_servers_dat_import(
                &root,
                &state,
                profile_id,
                preview.import_id,
                preview.expected_revision
            )
            .unwrap_err(),
            STALE_IMPORT_REVISION
        );
        let after = load_targets(&root, profile_id).unwrap();
        assert_eq!(after.destinations.len(), 1);
        assert_eq!(after.destinations[0].name, "Winner");

        // Empty server list produces 0-row preview and no mutation.
        let empty = write_servers_dat(temp.path(), "empty.dat", &[]);
        let empty_preview = stage_servers_dat_preview(&root, &state, profile_id, &empty).unwrap();
        assert_eq!(empty_preview.imported, 0);
        assert_eq!(empty_preview.listed, 0);
        assert_eq!(
            empty_preview.summary_message,
            "The selected file does not list any saved servers."
        );
        let committed_empty = commit_servers_dat_import(
            &root,
            &state,
            profile_id,
            empty_preview.import_id,
            empty_preview.expected_revision,
        )
        .unwrap();
        assert_eq!(committed_empty.targets.destinations.len(), 1);

        // Invalid non-gzip and oversized (>8 MiB) sources are refused without staging.
        let bad = temp.path().join("bad.dat");
        fs::write(&bad, b"not-gzip").unwrap();
        assert!(stage_servers_dat_preview(&root, &state, profile_id, &bad).is_err());

        let huge = temp.path().join("huge.dat");
        let file = File::create(&huge).unwrap();
        file.set_len(MAX_SOURCE_BYTES + 1).unwrap();
        assert_eq!(
            stage_servers_dat_preview(&root, &state, profile_id, &huge).unwrap_err(),
            SOURCE_TOO_LARGE
        );
    }

    #[test]
    fn preview_bounds_returned_entries_while_committing_all_rows() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("lib");
        fs::create_dir_all(&root).unwrap();
        let profile_id = create_profile(&root, "Bulk");
        let state = TargetEditorState::default();

        let total = MAX_PREVIEW_ENTRIES + 5;
        let entries_owned: Vec<(String, String)> = (0..total)
            .map(|i| (format!("Server {i:03}"), format!("s{i:03}.example.net")))
            .collect();
        let entries: Vec<(&str, &str)> = entries_owned
            .iter()
            .map(|(n, a)| (n.as_str(), a.as_str()))
            .collect();
        let dat = write_servers_dat(temp.path(), "bulk.dat", &entries);

        let preview = stage_servers_dat_preview(&root, &state, profile_id, &dat).unwrap();
        assert_eq!(preview.imported, total);
        assert_eq!(preview.preview_entries.len(), MAX_PREVIEW_ENTRIES);
        assert_eq!(preview.omitted_preview_count, 5);

        let committed = commit_servers_dat_import(
            &root,
            &state,
            profile_id,
            preview.import_id,
            preview.expected_revision,
        )
        .unwrap();
        assert_eq!(committed.targets.destinations.len(), total);
    }

    #[cfg(unix)]
    #[test]
    fn preview_refuses_symlinked_servers_dat() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("lib");
        fs::create_dir_all(&root).unwrap();
        let profile_id = create_profile(&root, "Link");
        let state = TargetEditorState::default();
        let real = write_servers_dat(temp.path(), "real.dat", &[("Safe", "safe.example.net")]);
        let link = temp.path().join("link.dat");
        symlink(&real, &link).unwrap();
        assert_eq!(
            stage_servers_dat_preview(&root, &state, profile_id, &link).unwrap_err(),
            SOURCE_NOT_REGULAR
        );
    }
}

#[test]
fn absent_target_root_stays_absent() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("absent");
    let id = Uuid::new_v4();
    assert!(load_targets(&root, id).is_err());
    assert!(
        apply_target_action(&root, id, None, TargetEditorAction::Select { key: None }).is_err()
    );
    assert!(!root.exists());
}
