// SPDX-License-Identifier: MPL-2.0
//! Tauri bridge porting GPUI's external launcher import preview and
//! confirmation dialog (`crates/gpui-launcher/src/popup/migration.rs`).
//!
//! All discovery, link/reparse-point refusal, planning, digest verification,
//! fresh-identity allocation, and atomic journaled publication remain in
//! `carbon-migrate` and `carbon-profiles`.
//!
//! Every command requires the `main` window and never accepts a filesystem path
//! from the webview: source selection goes exclusively through the native folder
//! picker (`rfd::AsyncFileDialog::pick_folder`). The selected `source_path` and
//! `reviewed_digest` stay exclusively inside Rust state behind an opaque v4
//! `session_id` and monotonically increasing `plan_revision`.

use crate::Library;
use carbon_migrate::{
    CategoryCounts, Decision, LauncherShape, MigrationPlan, PlanField, PlanOptions, PlanReason,
    SourceInstance,
};
use carbon_profiles::{
    migration::{publish_migration, source_digest, MigrationTree},
    NewProfile,
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tauri::{Manager, State, WebviewWindow};
use uuid::{Uuid, Version};

const MAIN_WINDOW_ONLY: &str =
    "External launcher import commands are only available to the main window.";
const INVALID_SESSION_ID: &str =
    "Invalid import preview identity. Choose the instance folder again.";
const NO_ACTIVE_SESSION: &str =
    "This import preview is no longer active. Choose the instance folder again.";
const STALE_PLAN_REVISION: &str =
    "The import preview changed. Review the updated plan before importing.";
const STATE_UNAVAILABLE: &str =
    "The instance importer is unavailable. Restart Carbon Desktop and try again.";
const IMPORT_BUSY: &str = "An instance import operation is already in progress.";
const OPTION_UNAVAILABLE: &str = "This import option is unavailable for the selected instance.";
const PLAN_NOT_PUBLISHABLE: &str =
    "Import is unavailable until the refused rows are resolved. Cancel keeps the source unchanged.";
const SOURCE_CHANGED_DURING_PREVIEW: &str =
    "The source changed while preparing the preview. Select it again to review the changes.";
const PICKER_TITLE: &str = "Import a Prism or MultiMC instance";
const SCOPE_TEXT: &str = "Preview only. The source instance is read and copied, never changed. Choose Import instance to create a separate Carbon instance.";
const BLOCKED_TEXT: &str =
    "Import is unavailable until the refused rows are resolved. Cancel keeps the source unchanged.";
const IMPORTED_MESSAGE: &str = "Instance imported. Review the instance's remaining requirements.";
const IMPORTED_RELOAD_MESSAGE: &str = "Instance imported. Reload the library to resume editing.";
const INTERRUPTED_PREVIEW: &str = "Preparing the instance preview was interrupted.";
const INTERRUPTED_IMPORT: &str = "Importing the instance was interrupted.";
const MAX_TEXT_CHARS: usize = 512;
const MAX_ERROR_CHARS: usize = 1024;
const MAX_LABEL_CHARS: usize = 256;

#[derive(Clone, Default)]
pub struct ExternalImportState {
    inner: Arc<Mutex<ImportInner>>,
}

#[derive(Default)]
struct ImportInner {
    picker_active: bool,
    importing: bool,
    session: Option<ImportSession>,
}

struct ImportSession {
    session_id: Uuid,
    plan_revision: u64,
    source_path: PathBuf,
    source: SourceInstance,
    /// `carbon_profiles::migration::source_digest` captured when the preview
    /// was reviewed. Kept strictly server-side so publication is bound to the
    /// reviewed contents and the webview cannot forge or tamper with it.
    reviewed_digest: String,
    options: PlanOptions,
    plan: MigrationPlan,
}

impl ImportSession {
    fn review(path: PathBuf) -> Result<Self, String> {
        let initial = carbon_migrate::discover(&path)
            .map_err(|error| sanitize_error(&error.to_string(), Some(&path), None))?;
        let before =
            source_digest(&path).map_err(|error| sanitize_error(&error, Some(&path), None))?;
        Self::finish_review(path, initial, before)
    }

    fn finish_review(
        path: PathBuf,
        initial: SourceInstance,
        before: String,
    ) -> Result<Self, String> {
        let source = carbon_migrate::discover(&path)
            .map_err(|error| sanitize_error(&error.to_string(), Some(&path), None))?;
        if initial != source
            || before
                != source_digest(&path)
                    .map_err(|error| sanitize_error(&error, Some(&path), None))?
        {
            return Err(SOURCE_CHANGED_DURING_PREVIEW.to_owned());
        }
        Ok(Self::new(path, source, before))
    }

    fn new(source_path: PathBuf, source: SourceInstance, reviewed_digest: String) -> Self {
        let options = PlanOptions::default();
        let plan = carbon_migrate::plan(&source, options.clone());
        Self {
            session_id: Uuid::new_v4(),
            plan_revision: 0,
            source_path,
            source,
            reviewed_digest,
            options,
            plan,
        }
    }

    fn option_selected(&self, option: ExternalImportOption) -> bool {
        match option {
            ExternalImportOption::World { index } => self
                .source
                .world_names
                .get(index)
                .is_some_and(|name| self.options.worlds.contains(name)),
            ExternalImportOption::Screenshots => self.options.include_screenshots,
            ExternalImportOption::ServerAddress => self.options.include_server_address,
        }
    }

    fn set_option(&mut self, option: ExternalImportOption, selected: bool) -> Result<(), String> {
        enum OptionTarget {
            World(String),
            Screenshots,
            ServerAddress,
        }

        let target = match option {
            ExternalImportOption::World { index } => {
                let Some(world) = self.source.world_names.get(index) else {
                    return Err(OPTION_UNAVAILABLE.to_owned());
                };
                OptionTarget::World(world.clone())
            }
            ExternalImportOption::Screenshots if self.source.categories.screenshots > 0 => {
                OptionTarget::Screenshots
            }
            ExternalImportOption::ServerAddress
                if self.source.settings.server_address.is_some() =>
            {
                OptionTarget::ServerAddress
            }
            ExternalImportOption::Screenshots | ExternalImportOption::ServerAddress => {
                return Err(OPTION_UNAVAILABLE.to_owned());
            }
        };
        if self.option_selected(option) == selected {
            return Ok(());
        }
        // Planning is pure and reads only the discovered record, so the preview
        // follows the option update without reopening the source directory.
        let next_revision = self
            .plan_revision
            .checked_add(1)
            .ok_or_else(|| STATE_UNAVAILABLE.to_owned())?;
        let mut next_options = self.options.clone();
        match target {
            OptionTarget::World(world) if selected => {
                if !next_options.worlds.contains(&world) {
                    next_options.worlds.push(world);
                }
            }
            OptionTarget::World(world) => {
                next_options.worlds.retain(|name| name != &world);
            }
            OptionTarget::Screenshots => {
                next_options.include_screenshots = selected;
            }
            OptionTarget::ServerAddress => {
                next_options.include_server_address = selected;
            }
        }
        self.plan = carbon_migrate::plan(&self.source, next_options.clone());
        self.options = next_options;
        self.plan_revision = next_revision;
        Ok(())
    }

    fn publishable(&self) -> bool {
        self.plan.publishable()
    }

    fn record(&self) -> Option<NewProfile> {
        self.plan.record.clone()
    }

    fn trees(&self) -> Vec<MigrationTree> {
        self.plan.trees.clone()
    }

    fn summary(&self) -> String {
        format!(
            "{} mapped · {} omitted · {} refused",
            self.plan.mapped, self.plan.omitted, self.plan.refused
        )
    }

    fn shape_label(&self) -> &'static str {
        match self.source.shape {
            LauncherShape::Prism => "Prism instance",
            LauncherShape::MultiMc => "MultiMC instance",
        }
    }

    fn counts(&self) -> CategoryCounts {
        self.source.categories
    }

    fn to_preview_dto(&self) -> ExternalImportPreviewDto {
        let counts = self.counts();
        let worlds = self
            .source
            .world_names
            .iter()
            .enumerate()
            .map(|(index, name)| ExternalImportWorldOptionDto {
                index,
                label: sanitize_text(name, MAX_LABEL_CHARS),
                selected: self.options.worlds.contains(name),
            })
            .collect();
        let server_address = self
            .source
            .settings
            .server_address
            .as_deref()
            .map(|address| sanitize_text(address, MAX_LABEL_CHARS));
        let publishable = self.publishable();
        ExternalImportPreviewDto {
            session_id: self.session_id,
            plan_revision: self.plan_revision,
            display_name: sanitize_text(&self.source.display_name, MAX_LABEL_CHARS),
            shape_label: self.shape_label(),
            version: sanitize_text(&self.source.version, MAX_LABEL_CHARS),
            summary: self.summary(),
            mapped: self.plan.mapped,
            omitted: self.plan.omitted,
            refused: self.plan.refused,
            publishable,
            scope_text: SCOPE_TEXT,
            blocked_text: if publishable {
                None
            } else {
                Some(BLOCKED_TEXT)
            },
            worlds,
            screenshots_count: counts.screenshots,
            include_screenshots: self.options.include_screenshots,
            server_address,
            include_server_address: self.options.include_server_address,
            rows: preview_rows(&self.plan),
        }
    }
}

struct PickerGuard {
    inner: Arc<Mutex<ImportInner>>,
}

impl Drop for PickerGuard {
    fn drop(&mut self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.picker_active = false;
    }
}

struct ImportGuard {
    inner: Arc<Mutex<ImportInner>>,
}

impl Drop for ImportGuard {
    fn drop(&mut self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.importing = false;
    }
}

struct PreparedPublish {
    record: NewProfile,
    source_path: PathBuf,
    trees: Vec<MigrationTree>,
    reviewed_digest: String,
}

impl ExternalImportState {
    fn begin_picker(&self) -> Result<PickerGuard, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| STATE_UNAVAILABLE.to_owned())?;
        if inner.picker_active || inner.importing {
            return Err(IMPORT_BUSY.to_owned());
        }
        inner.picker_active = true;
        Ok(PickerGuard {
            inner: self.inner.clone(),
        })
    }

    fn store_session(&self, session: ImportSession) -> Result<ExternalImportPreviewDto, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| STATE_UNAVAILABLE.to_owned())?;
        if inner.importing {
            return Err(IMPORT_BUSY.to_owned());
        }
        let dto = session.to_preview_dto();
        inner.session = Some(session);
        Ok(dto)
    }

    fn toggle_option(
        &self,
        session_id: Uuid,
        expected_revision: u64,
        option: ExternalImportOption,
        selected: bool,
    ) -> Result<ExternalImportPreviewDto, String> {
        ensure_random_session_id(session_id)?;
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| STATE_UNAVAILABLE.to_owned())?;
        // A queued toggle can arrive after confirmation has frozen the request,
        // even if the UI already shows disabled controls.
        if inner.picker_active || inner.importing {
            return Err(IMPORT_BUSY.to_owned());
        }
        let Some(session) = inner.session.as_mut() else {
            return Err(NO_ACTIVE_SESSION.to_owned());
        };
        if session.session_id != session_id {
            return Err(NO_ACTIVE_SESSION.to_owned());
        }
        if session.plan_revision != expected_revision {
            return Err(STALE_PLAN_REVISION.to_owned());
        }
        session.set_option(option, selected)?;
        Ok(session.to_preview_dto())
    }

    fn begin_publish(
        &self,
        session_id: Uuid,
        expected_revision: u64,
    ) -> Result<(ImportGuard, PreparedPublish), String> {
        ensure_random_session_id(session_id)?;
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| STATE_UNAVAILABLE.to_owned())?;
        if inner.picker_active || inner.importing {
            return Err(IMPORT_BUSY.to_owned());
        }
        let Some(session) = inner.session.as_ref() else {
            return Err(NO_ACTIVE_SESSION.to_owned());
        };
        if session.session_id != session_id {
            return Err(NO_ACTIVE_SESSION.to_owned());
        }
        if session.plan_revision != expected_revision {
            return Err(STALE_PLAN_REVISION.to_owned());
        }
        if !session.publishable() {
            return Err(PLAN_NOT_PUBLISHABLE.to_owned());
        }
        let Some(record) = session.record() else {
            return Err(PLAN_NOT_PUBLISHABLE.to_owned());
        };
        let prepared = PreparedPublish {
            record,
            source_path: session.source_path.clone(),
            trees: session.trees(),
            reviewed_digest: session.reviewed_digest.clone(),
        };
        inner.importing = true;
        Ok((
            ImportGuard {
                inner: self.inner.clone(),
            },
            prepared,
        ))
    }

    fn finish_publish_success(&self, session_id: Uuid) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner
            .session
            .as_ref()
            .is_some_and(|session| session.session_id == session_id)
        {
            inner.session = None;
        }
    }

    fn blocks_close(&self) -> bool {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.importing || state.picker_active
    }

    fn cancel_session(&self, session_id: Uuid) -> Result<bool, String> {
        ensure_random_session_id(session_id)?;
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| STATE_UNAVAILABLE.to_owned())?;
        if inner.importing {
            return Err(IMPORT_BUSY.to_owned());
        }
        if inner
            .session
            .as_ref()
            .is_some_and(|session| session.session_id == session_id)
        {
            inner.session = None;
            return Ok(true);
        }
        Ok(false)
    }
}

/// Personal-data opt-ins accepted from the webview. Worlds are referenced only
/// by their index in the server-held discovered list, never by raw path/name.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum ExternalImportOption {
    World { index: usize },
    Screenshots,
    ServerAddress,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ExternalImportDecision {
    Mapped,
    Omitted,
    Refused,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalImportWorldOptionDto {
    pub index: usize,
    pub label: String,
    pub selected: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalImportRowDto {
    pub id: String,
    pub label: &'static str,
    pub decision: ExternalImportDecision,
    pub decision_label: &'static str,
    pub value: String,
    pub reason: String,
    pub accessibility: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalImportPreviewDto {
    pub session_id: Uuid,
    pub plan_revision: u64,
    pub display_name: String,
    pub shape_label: &'static str,
    pub version: String,
    pub summary: String,
    pub mapped: usize,
    pub omitted: usize,
    pub refused: usize,
    pub publishable: bool,
    pub scope_text: &'static str,
    pub blocked_text: Option<&'static str>,
    pub worlds: Vec<ExternalImportWorldOptionDto>,
    pub screenshots_count: usize,
    pub include_screenshots: bool,
    pub server_address: Option<String>,
    pub include_server_address: bool,
    pub rows: Vec<ExternalImportRowDto>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalImportResultDto {
    pub profile_id: Uuid,
    pub display_name: String,
    pub version: &'static str,
    pub library_refresh_ok: bool,
    pub library_refresh_error: Option<String>,
    pub message: &'static str,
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

fn ensure_random_session_id(session_id: Uuid) -> Result<(), String> {
    if session_id.get_version() != Some(Version::Random) {
        return Err(INVALID_SESSION_ID.to_owned());
    }
    Ok(())
}

fn is_disallowed_format_char(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}

fn sanitize_text(value: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (count, ch) in value.chars().enumerate() {
        if count >= max_chars {
            out.push('…');
            break;
        }
        out.push(if is_disallowed_format_char(ch) {
            '\u{fffd}'
        } else {
            ch
        });
    }
    out
}

fn scrub_path_token(text: &str, path: &Path, replacement: &str) -> String {
    let raw = path.to_string_lossy();
    if raw.is_empty() {
        return text.to_owned();
    }
    let scrubbed = text.replace(raw.as_ref(), replacement);
    if raw.contains('\\') {
        scrubbed.replace(&raw.replace('\\', "/"), replacement)
    } else {
        scrubbed
    }
}

fn sanitize_error(raw: &str, source_path: Option<&Path>, root_path: Option<&Path>) -> String {
    let mut text = raw.to_owned();
    if let Some(source) = source_path {
        text = scrub_path_token(&text, source, "[source]");
    }
    if let Some(root) = root_path {
        text = scrub_path_token(&text, root, "[library]");
    }
    let clean = sanitize_text(text.trim(), MAX_ERROR_CHARS);
    if clean.is_empty() {
        "The selected instance could not be imported.".to_owned()
    } else {
        clean
    }
}

fn preview_rows(plan: &MigrationPlan) -> Vec<ExternalImportRowDto> {
    plan.rows
        .iter()
        .enumerate()
        .map(|(position, row)| {
            let label = field_label(row.field);
            let decision = match row.decision {
                Decision::Mapped => ExternalImportDecision::Mapped,
                Decision::Omitted => ExternalImportDecision::Omitted,
                Decision::Refused => ExternalImportDecision::Refused,
            };
            let raw_value = if row.selected == row.effective {
                row.selected.clone()
            } else {
                format!("{} → {}", row.selected, row.effective)
            };
            let value = sanitize_text(&raw_value, MAX_TEXT_CHARS);
            let reason = sanitize_text(&reason_text(&row.reason), MAX_TEXT_CHARS);
            let accessibility = format!("{label}: {value}. {reason}");
            ExternalImportRowDto {
                id: format!("migration-row-{position}"),
                label,
                decision,
                decision_label: decision_word(row.decision),
                value,
                reason,
                accessibility,
            }
        })
        .collect()
}

fn field_label(field: PlanField) -> &'static str {
    match field {
        PlanField::Name => "Instance name",
        PlanField::Version => "Minecraft version",
        PlanField::Memory => "Maximum memory",
        PlanField::Window => "Window size",
        PlanField::Maximize => "Launch maximized",
        PlanField::ServerAddress => "Server address",
        PlanField::Loader => "Loader requirement",
        PlanField::Mods => "Mods",
        PlanField::Config => "Config",
        PlanField::DefaultConfigs => "Default configs",
        PlanField::Kubejs => "KubeJS",
        PlanField::ResourcePacks => "Resource packs",
        PlanField::ShaderPacks => "Shader packs",
        PlanField::Worlds => "Worlds",
        PlanField::Screenshots => "Screenshots",
        PlanField::Options => "options.txt",
        PlanField::Source => "Source files",
    }
}

fn reason_text(reason: &PlanReason) -> String {
    match reason {
        PlanReason::Mapped => "Mapped exactly.".to_owned(),
        PlanReason::SourceDidNotOverride => "The instance did not override this.".to_owned(),
        PlanReason::Empty => "Nothing to copy.".to_owned(),
        PlanReason::VersionUnsupported { declared } => {
            format!("{declared} is not a supported version.")
        }
        PlanReason::OptInNotSelected => "Not imported; opt in to include it.".to_owned(),
        PlanReason::AdditionalLoaderRequirement => {
            "Only one loader requirement fits the record.".to_owned()
        }
        PlanReason::NotCarried => "Not carried in this slice.".to_owned(),
        PlanReason::MemoryOutsideRange { selected } => {
            format!("{selected} MiB is outside 512 to 16384 MiB.")
        }
        PlanReason::WindowOutsideRange { width, height } => {
            format!("{width}x{height} is outside width 320 to 7680, height 240 to 4320.")
        }
        PlanReason::NameRejected { detail } => detail.clone(),
        PlanReason::AddressRejected { detail } => detail.clone(),
        PlanReason::CaseCollision { paths } => {
            format!("Case-only aliases: {}.", paths.join(", "))
        }
        PlanReason::WorldMissing { names } => {
            format!("Not in the source: {}.", names.join(", "))
        }
    }
}

fn decision_word(decision: Decision) -> &'static str {
    match decision {
        Decision::Mapped => "Mapped",
        Decision::Omitted => "Omitted",
        Decision::Refused => "Refused",
    }
}

fn confirm_impl(
    root: &Path,
    state: &ExternalImportState,
    session_id: Uuid,
    expected_revision: u64,
) -> Result<ExternalImportResultDto, String> {
    confirm_impl_with_refresh(root, state, session_id, expected_revision, |root| {
        carbon_profiles::list(root).map(|_| ())
    })
}

fn confirm_impl_with_refresh(
    root: &Path,
    state: &ExternalImportState,
    session_id: Uuid,
    expected_revision: u64,
    refresh: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<ExternalImportResultDto, String> {
    let (_guard, prepared) = state.begin_publish(session_id, expected_revision)?;
    let profile = publish_migration(
        root,
        prepared.record,
        &prepared.source_path,
        &prepared.trees,
        &prepared.reviewed_digest,
    )
    .map_err(|error| sanitize_error(&error, Some(&prepared.source_path), Some(root)))?;
    let library_refresh_error = refresh(root)
        .err()
        .map(|error| sanitize_error(&error, Some(&prepared.source_path), Some(root)));
    let library_refresh_ok = library_refresh_error.is_none();
    state.finish_publish_success(session_id);
    Ok(ExternalImportResultDto {
        profile_id: profile.id,
        display_name: sanitize_text(&profile.name, MAX_LABEL_CHARS),
        version: profile.version.id(),
        library_refresh_ok,
        library_refresh_error,
        message: if library_refresh_ok {
            IMPORTED_MESSAGE
        } else {
            IMPORTED_RELOAD_MESSAGE
        },
    })
}

/// Prevent closing the window while an external instance publication is active
/// so an in-flight copy is not torn down mid-publish.
pub fn guard_close(window: &WebviewWindow) {
    let state = window.state::<ExternalImportState>().inner().clone();
    window.on_window_event(move |event| {
        let tauri::WindowEvent::CloseRequested { api, .. } = event else {
            return;
        };
        if state.blocks_close() {
            api.prevent_close();
        }
    });
}

async fn blocking<T: Send + 'static>(
    interrupted: &'static str,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| interrupted.to_owned())?
}

#[tauri::command]
pub async fn preview_external_import(
    window: WebviewWindow,
    _root: State<'_, Library>,
    state: State<'_, ExternalImportState>,
) -> Result<Option<ExternalImportPreviewDto>, String> {
    ensure_main(&window)?;
    let picker = state.begin_picker()?;
    let _reservation = crate::setup::reserve_picker(&window)?;
    let chosen = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title(PICKER_TITLE)
        .pick_folder()
        .await;
    let Some(folder) = chosen else {
        return Ok(None);
    };
    let source = folder.path().to_path_buf();
    let importer = state.inner().clone();
    blocking(INTERRUPTED_PREVIEW, move || {
        let _picker = picker;
        let session = ImportSession::review(source)?;
        importer.store_session(session).map(Some)
    })
    .await
}

#[tauri::command]
pub fn toggle_external_import_option(
    window: WebviewWindow,
    _root: State<'_, Library>,
    state: State<'_, ExternalImportState>,
    session_id: Uuid,
    plan_revision: u64,
    option: ExternalImportOption,
    selected: bool,
) -> Result<ExternalImportPreviewDto, String> {
    ensure_main(&window)?;
    state.toggle_option(session_id, plan_revision, option, selected)
}

#[tauri::command]
pub async fn confirm_external_import(
    window: WebviewWindow,
    root: State<'_, Library>,
    state: State<'_, ExternalImportState>,
    session_id: Uuid,
    plan_revision: u64,
) -> Result<ExternalImportResultDto, String> {
    ensure_main(&window)?;
    let library_root = root.0.clone();
    let importer = state.inner().clone();
    blocking(INTERRUPTED_IMPORT, move || {
        confirm_impl(&library_root, &importer, session_id, plan_revision)
    })
    .await
}

#[tauri::command]
pub fn cancel_external_import(
    window: WebviewWindow,
    _root: State<'_, Library>,
    state: State<'_, ExternalImportState>,
    session_id: Uuid,
) -> Result<bool, String> {
    ensure_main(&window)?;
    state.cancel_session(session_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_migrate::{GameDirectory, SourceComponent, SourceSettings, WindowSize};
    use carbon_profiles::ServerAddress;
    use std::fs;

    fn forest_source() -> SourceInstance {
        SourceInstance {
            shape: LauncherShape::Prism,
            display_name: "Forest Migration".to_owned(),
            version: "1.20.1".to_owned(),
            components: vec![
                SourceComponent {
                    uid: "net.minecraft".to_owned(),
                    version: Some("1.20.1".to_owned()),
                    cached_version: None,
                },
                SourceComponent {
                    uid: "net.fabricmc.fabric-loader".to_owned(),
                    version: Some("0.15.11".to_owned()),
                    cached_version: None,
                },
            ],
            game_directory: GameDirectory::Minecraft,
            categories: CategoryCounts {
                mods: 2,
                config: 1,
                default_configs: 1,
                kubejs: 1,
                resource_packs: 1,
                shader_packs: 1,
                worlds: 2,
                screenshots: 1,
            },
            mod_files: vec!["mods/alpha.jar".to_owned(), "mods/beta.jar".to_owned()],
            world_names: vec!["Alpha".to_owned(), "Beta".to_owned()],
            case_collisions: Vec::new(),
            settings: SourceSettings {
                memory_mib: Some(4096),
                window: Some(WindowSize {
                    width: 1280,
                    height: 720,
                }),
                launch_maximized: false,
                server_address: Some("play.example.invalid".to_owned()),
                options_file: true,
            },
        }
    }

    fn write_synthetic_instance(source: &Path, game_dir: &str) {
        fs::create_dir_all(source).unwrap();
        fs::write(
            source.join("instance.cfg"),
            "[General]\n\
ConfigVersion=1.2\n\
InstanceType=OneSix\n\
name=Forest Migration\n\
iconKey=default\n\
OverrideMemory=true\n\
MaxMemAlloc=4096\n\
OverrideWindow=true\n\
MinecraftWinWidth=1280\n\
MinecraftWinHeight=720\n\
JoinServerOnLaunchAddress=play.example.invalid\n",
        )
        .unwrap();
        fs::write(
            source.join("mmc-pack.json"),
            r#"{
  "formatVersion": 1,
  "components": [
    { "uid": "net.minecraft", "version": "1.20.1" },
    { "uid": "net.fabricmc.fabric-loader", "version": "0.15.11" }
  ]
}"#,
        )
        .unwrap();
        let game = source.join(game_dir);
        for (relative, contents) in [
            ("mods/alpha.jar", "synthetic-alpha"),
            ("mods/beta.jar", "synthetic-beta"),
            ("config/example.toml", "setting = true\n"),
            ("defaultconfigs/default.toml", "default = true\n"),
            ("kubejs/example.js", "// synthetic\n"),
            ("resourcepacks/sample.zip", "synthetic-pack"),
            ("shaderpacks/sample.zip", "synthetic-shader"),
            ("saves/Alpha/level.dat", "synthetic-alpha-world"),
            ("saves/Beta/level.dat", "synthetic-beta-world"),
            ("screenshots/shot.png", "synthetic-shot"),
            ("options.txt", "lang:en_us\n"),
        ] {
            let target = game.join(relative);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(target, contents).unwrap();
        }
    }

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap().join("migration");
        write_synthetic_instance(&root.join("source/forest-prism"), "minecraft");
        write_synthetic_instance(&root.join("source/forest-multimc"), ".minecraft");
        (temp, root)
    }

    #[test]
    fn main_window_and_session_id_guards_reject_untrusted_callers() {
        assert!(ensure_main_label("main").is_ok());
        for label in ["", "account", "popup", "MAIN", "main-2"] {
            assert_eq!(ensure_main_label(label).unwrap_err(), MAIN_WINDOW_ONLY);
        }

        let state = ExternalImportState::default();
        for invalid in [Uuid::nil(), Uuid::from_u128(42)] {
            assert_eq!(
                state
                    .toggle_option(invalid, 0, ExternalImportOption::Screenshots, true)
                    .unwrap_err(),
                INVALID_SESSION_ID
            );
            assert_eq!(
                state.begin_publish(invalid, 0).err().as_deref(),
                Some(INVALID_SESSION_ID)
            );
            assert_eq!(
                state.cancel_session(invalid).unwrap_err(),
                INVALID_SESSION_ID
            );
        }
        assert_eq!(
            state
                .toggle_option(Uuid::new_v4(), 0, ExternalImportOption::Screenshots, true)
                .unwrap_err(),
            NO_ACTIVE_SESSION
        );
    }

    #[test]
    fn default_preview_keeps_personal_data_with_the_source() {
        let session = ImportSession::new(
            PathBuf::from("secret-source-path"),
            forest_source(),
            "deadbeefrevieweddigest".to_owned(),
        );
        assert!(session.publishable());
        assert_eq!(session.summary(), "12 mapped · 5 omitted · 0 refused");
        assert_eq!(session.trees().len(), 6);
        assert!(session.trees().iter().all(
            |tree| !tree.destination.starts_with("saves") && tree.destination != "screenshots"
        ));
        let record = session.record().expect("publishable record");
        assert_eq!(record.memory_mib, 4096);
        assert_eq!((record.window_width, record.window_height), (1280, 720));
        assert_eq!(record.server_address, None);
        assert!(record.imported_pack.is_some());

        let dto = session.to_preview_dto();
        assert_eq!(dto.worlds.len(), 2);
        assert!(dto.worlds.iter().all(|world| !world.selected));
        assert!(!dto.include_screenshots);
        assert!(!dto.include_server_address);
        assert_eq!(dto.blocked_text, None);
        let wire = serde_json::to_string(&dto).unwrap();
        assert!(!wire.contains("secret-source-path"));
        assert!(!wire.contains("deadbeefrevieweddigest"));
        assert!(!wire.contains("reviewedDigest"));
        assert!(!wire.contains("sourcePath"));
    }

    #[test]
    fn opt_ins_reach_the_record_and_the_trees_and_reject_invalid_options() {
        let mut session = ImportSession::new(
            PathBuf::from("source"),
            forest_source(),
            "reviewed".to_owned(),
        );
        assert_eq!(
            session
                .set_option(ExternalImportOption::World { index: 9 }, true)
                .unwrap_err(),
            OPTION_UNAVAILABLE
        );
        assert_eq!(session.plan_revision, 0);

        for option in [
            ExternalImportOption::World { index: 0 },
            ExternalImportOption::World { index: 1 },
            ExternalImportOption::Screenshots,
            ExternalImportOption::ServerAddress,
        ] {
            session.set_option(option, true).unwrap();
        }
        assert_eq!(session.plan_revision, 4);
        assert_eq!(session.options.worlds, ["Alpha", "Beta"]);
        // Re-applying the already-selected state is a no-op and does not duplicate worlds.
        session
            .set_option(ExternalImportOption::World { index: 0 }, true)
            .unwrap();
        assert_eq!(session.plan_revision, 4);
        assert_eq!(session.options.worlds, ["Alpha", "Beta"]);
        assert_eq!(session.trees().len(), 9);
        for world in ["saves/Alpha", "saves/Beta"] {
            assert!(
                session.trees().iter().any(|tree| tree.destination == world),
                "{world}"
            );
        }
        assert!(!session
            .trees()
            .iter()
            .any(|tree| tree.destination == "saves"));
        assert!(session
            .trees()
            .iter()
            .any(|tree| tree.destination == "screenshots"));
        let record = session.record().expect("publishable record");
        assert_eq!(
            record.server_address.as_ref().map(ServerAddress::as_str),
            Some("play.example.invalid")
        );
        assert_eq!(
            session.plan.row(PlanField::Worlds).map(|row| row.decision),
            Some(Decision::Mapped)
        );
        assert_eq!(
            session
                .plan
                .row(PlanField::ServerAddress)
                .map(|row| row.decision),
            Some(Decision::Mapped)
        );

        let mut empty_personal = forest_source();
        empty_personal.categories.screenshots = 0;
        empty_personal.settings.server_address = None;
        let mut empty_session = ImportSession::new(
            PathBuf::from("source"),
            empty_personal,
            "reviewed".to_owned(),
        );
        assert_eq!(
            empty_session
                .set_option(ExternalImportOption::Screenshots, true)
                .unwrap_err(),
            OPTION_UNAVAILABLE
        );
        assert_eq!(
            empty_session
                .set_option(ExternalImportOption::ServerAddress, true)
                .unwrap_err(),
            OPTION_UNAVAILABLE
        );
    }

    #[test]
    fn refusal_blocks_publication_and_names_the_reason() {
        let mut source = forest_source();
        source.settings.memory_mib = Some(128);
        source.settings.window = Some(WindowSize {
            width: 8000,
            height: 300,
        });
        let session = ImportSession::new(PathBuf::from("source"), source, "reviewed".to_owned());
        let id = session.session_id;
        assert!(!session.publishable());
        assert_eq!(session.record(), None);
        assert!(session.trees().is_empty());
        let dto = session.to_preview_dto();
        assert!(!dto.publishable);
        assert_eq!(dto.blocked_text, Some(BLOCKED_TEXT));

        let memory = session.plan.row(PlanField::Memory).expect("memory row");
        assert_eq!(memory.decision, Decision::Refused);
        assert_eq!(
            memory.reason,
            PlanReason::MemoryOutsideRange { selected: 128 }
        );
        assert!(reason_text(&memory.reason).contains("512 to 16384"));
        let window = session.plan.row(PlanField::Window).expect("window row");
        assert_eq!(window.decision, Decision::Refused);
        assert!(reason_text(&window.reason).contains("320 to 7680"));

        let state = ExternalImportState::default();
        state.store_session(session).unwrap();
        assert_eq!(
            state.begin_publish(id, 0).err().as_deref(),
            Some(PLAN_NOT_PUBLISHABLE)
        );
    }

    #[test]
    fn preview_lists_every_plan_row_once() {
        let session = ImportSession::new(
            PathBuf::from("source"),
            forest_source(),
            "reviewed".to_owned(),
        );
        let rows = preview_rows(&session.plan);
        assert_eq!(rows.len(), session.plan.rows.len());
        assert!(rows.iter().all(|row| !row.accessibility.is_empty()));
        for field in session.plan.rows.iter().map(|row| row.field) {
            assert!(!field_label(field).is_empty());
        }
    }

    #[test]
    fn preview_does_not_write_the_destination_or_the_source() {
        let (_temp, root) = fixture();
        let source = root.join("source/forest-prism");
        let before = source_digest(&source).unwrap();
        let mut session = ImportSession::review(source.clone()).unwrap();
        session
            .set_option(ExternalImportOption::World { index: 0 }, true)
            .unwrap();
        session
            .set_option(ExternalImportOption::ServerAddress, true)
            .unwrap();
        assert!(carbon_profiles::list(&root).unwrap().is_empty());
        assert!(!root.join("instances-v1").exists());
        assert_eq!(source_digest(&source).unwrap(), before);
    }

    #[test]
    fn queued_changes_and_cancel_are_ignored_until_import_finishes() {
        let state = ExternalImportState::default();
        let session = ImportSession::new(
            PathBuf::from("source"),
            forest_source(),
            "reviewed".to_owned(),
        );
        let session_id = session.session_id;
        state.store_session(session).unwrap();

        let toggled = state
            .toggle_option(
                session_id,
                0,
                ExternalImportOption::World { index: 0 },
                true,
            )
            .unwrap();
        assert_eq!(toggled.plan_revision, 1);

        // Stale plan revision is rejected for both toggles and publication.
        assert_eq!(
            state
                .toggle_option(
                    session_id,
                    0,
                    ExternalImportOption::World { index: 0 },
                    false,
                )
                .unwrap_err(),
            STALE_PLAN_REVISION
        );
        assert_eq!(
            state.begin_publish(session_id, 0).err().as_deref(),
            Some(STALE_PLAN_REVISION)
        );
        assert!(!state.blocks_close());

        let picker_guard = state.begin_picker().unwrap();
        assert!(state.blocks_close());
        drop(picker_guard);
        assert!(!state.blocks_close());

        let (guard, _prepared) = state.begin_publish(session_id, 1).unwrap();
        assert!(state.blocks_close());
        for option in [
            ExternalImportOption::World { index: 0 },
            ExternalImportOption::World { index: 1 },
            ExternalImportOption::Screenshots,
            ExternalImportOption::ServerAddress,
        ] {
            assert_eq!(
                state
                    .toggle_option(session_id, 1, option, true)
                    .unwrap_err(),
                IMPORT_BUSY
            );
        }
        assert_eq!(state.cancel_session(session_id).unwrap_err(), IMPORT_BUSY);
        assert_eq!(
            state.begin_publish(session_id, 1).err().as_deref(),
            Some(IMPORT_BUSY)
        );

        // On a failed import, the guard drops and the same session is editable again.
        drop(guard);
        assert!(!state.blocks_close());
        let with_beta = state
            .toggle_option(
                session_id,
                1,
                ExternalImportOption::World { index: 1 },
                true,
            )
            .unwrap();
        let updated = state
            .toggle_option(
                session_id,
                with_beta.plan_revision,
                ExternalImportOption::World { index: 0 },
                false,
            )
            .unwrap();
        assert_eq!(updated.plan_revision, 3);
        assert!(!updated.worlds[0].selected);
        assert!(updated.worlds[1].selected);

        // Replaying the earlier opt-in at rev 0 is rejected and leaves world 0 deselected.
        assert_eq!(
            state
                .toggle_option(
                    session_id,
                    0,
                    ExternalImportOption::World { index: 0 },
                    true
                )
                .unwrap_err(),
            STALE_PLAN_REVISION
        );
        let unchanged = state
            .toggle_option(
                session_id,
                updated.plan_revision,
                ExternalImportOption::World { index: 0 },
                false,
            )
            .unwrap();
        assert_eq!(unchanged.plan_revision, 3);
        assert!(!unchanged.worlds[0].selected);
        assert!(unchanged.worlds[1].selected);
    }

    #[test]
    fn confirm_publishes_only_alpha_and_the_address_for_both_layouts() {
        for instance in ["forest-prism", "forest-multimc"] {
            let (_temp, root) = fixture();
            let source = root.join("source").join(instance);
            let before = source_digest(&source).unwrap();
            let state = ExternalImportState::default();
            let session = ImportSession::review(source.clone()).unwrap();
            let session_id = session.session_id;
            assert_eq!(session.source.world_names, ["Alpha", "Beta"]);
            state.store_session(session).unwrap();

            let with_alpha = state
                .toggle_option(
                    session_id,
                    0,
                    ExternalImportOption::World { index: 0 },
                    true,
                )
                .unwrap();
            let ready = state
                .toggle_option(
                    session_id,
                    with_alpha.plan_revision,
                    ExternalImportOption::ServerAddress,
                    true,
                )
                .unwrap();
            assert!(ready.worlds[0].selected);
            assert!(!ready.worlds[1].selected);
            assert_eq!(
                ready
                    .rows
                    .iter()
                    .find(|row| row.label == "Worlds")
                    .map(|row| row.value.as_str()),
                Some("Alpha → 1 of 2 folders")
            );

            let result = confirm_impl(&root, &state, session_id, ready.plan_revision).unwrap();
            assert_eq!(result.profile_id.get_version_num(), 4);
            assert_eq!(result.display_name, "Forest Migration");
            assert_eq!(result.version, "1.20.1");
            assert!(result.library_refresh_ok);
            assert_eq!(result.library_refresh_error, None);
            assert_eq!(result.message, IMPORTED_MESSAGE);
            let wire = serde_json::to_string(&result).unwrap();
            assert!(!wire.contains(&root.to_string_lossy().into_owned()));
            assert!(!wire.contains(&source.to_string_lossy().into_owned()));
            assert!(!wire.contains("instances-v1"));

            let game = root
                .join("instances-v1")
                .join(result.profile_id.to_string())
                .join("game");
            assert!(game.join("saves/Alpha/level.dat").is_file());
            assert!(!game.join("saves/Beta").exists());
            assert!(game.join("mods/alpha.jar").is_file());
            assert!(!game.join("screenshots").exists());
            assert!(!game.join("options.txt").exists());
            let listed = carbon_profiles::list(&root).unwrap();
            assert_eq!(listed.len(), 1);
            assert_eq!(
                listed[0].server_address.as_ref().map(ServerAddress::as_str),
                Some("play.example.invalid")
            );
            assert_eq!(
                (listed[0].window_width, listed[0].window_height),
                (1280, 720)
            );
            assert_eq!(listed[0].memory_mib, 4096);
            assert!(listed[0].imported_pack.is_some());
            assert_eq!(source_digest(&source).unwrap(), before);
            // Successful publish clears the single-use session.
            assert!(!state.cancel_session(session_id).unwrap());
        }
    }

    #[test]
    fn review_refuses_drift_before_or_during_the_preview_scan() {
        let (_temp, root) = fixture();
        let source = root.join("source/forest-prism");
        let initial = carbon_migrate::discover(&source).unwrap();
        // An inventory change between discovery and the first digest.
        fs::write(source.join("minecraft/mods/new.jar"), "synthetic").unwrap();
        let digest = source_digest(&source).unwrap();
        assert_eq!(
            ImportSession::finish_review(source.clone(), initial, digest.clone())
                .err()
                .as_deref(),
            Some(SOURCE_CHANGED_DURING_PREVIEW)
        );

        // Same inventory and lengths, different content between the hashes.
        let current = carbon_migrate::discover(&source).unwrap();
        fs::write(source.join("minecraft/mods/new.jar"), "different").unwrap();
        assert_eq!(carbon_migrate::discover(&source).unwrap(), current);
        assert_eq!(
            ImportSession::finish_review(source, current, digest)
                .err()
                .as_deref(),
            Some(SOURCE_CHANGED_DURING_PREVIEW)
        );
        assert!(!root.join("instances-v1").exists());
    }

    #[test]
    fn publication_refuses_a_source_changed_after_review_and_keeps_session() {
        let (_temp, root) = fixture();
        let source = root.join("source/forest-prism");
        let state = ExternalImportState::default();
        let session = ImportSession::review(source.clone()).unwrap();
        let session_id = session.session_id;
        state.store_session(session).unwrap();

        fs::write(source.join("minecraft/added.txt"), "new").unwrap();
        let error = confirm_impl(&root, &state, session_id, 0).unwrap_err();
        assert!(error.contains("changed since it was reviewed"), "{error}");
        assert!(!error.contains(&source.to_string_lossy().into_owned()));
        assert!(!error.contains(&root.to_string_lossy().into_owned()));
        assert!(carbon_profiles::list(&root).unwrap().is_empty());
        assert!(!root.join("instances-v1").exists());

        // Session stays open and editable/cancellable after a failed publish.
        assert!(state.cancel_session(session_id).unwrap());
    }

    #[test]
    fn cancel_clears_matching_session_only() {
        let state = ExternalImportState::default();
        let session = ImportSession::new(
            PathBuf::from("source"),
            forest_source(),
            "reviewed".to_owned(),
        );
        let session_id = session.session_id;
        state.store_session(session).unwrap();

        assert!(!state.cancel_session(Uuid::new_v4()).unwrap());
        assert!(state.cancel_session(session_id).unwrap());
        assert!(!state.cancel_session(session_id).unwrap());
    }

    #[test]
    fn post_publish_refresh_failure_surfaces_sanitized_reload_required_error() {
        let (_temp, root) = fixture();
        let source = root.join("source/forest-prism");
        let state = ExternalImportState::default();
        let session = ImportSession::review(source.clone()).unwrap();
        let session_id = session.session_id;
        state.store_session(session).unwrap();

        let result = confirm_impl_with_refresh(&root, &state, session_id, 0, |library_root| {
            Err(format!(
                "Could not read {} after importing {}\n\u{202e}detail",
                library_root.display(),
                source.display()
            ))
        })
        .unwrap();

        assert_eq!(result.profile_id.get_version_num(), 4);
        assert!(!result.library_refresh_ok);
        assert_eq!(result.message, IMPORTED_RELOAD_MESSAGE);
        let detail = result
            .library_refresh_error
            .as_deref()
            .expect("sanitized refresh error");
        assert!(detail.contains("[library]"), "{detail}");
        assert!(detail.contains("[source]"), "{detail}");
        assert!(!detail.contains(&root.to_string_lossy().into_owned()));
        assert!(!detail.contains(&source.to_string_lossy().into_owned()));
        assert!(!detail.contains('\n'));
        assert!(!detail.contains('\u{202e}'));

        let wire = serde_json::to_string(&result).unwrap();
        assert!(wire.contains("\"libraryRefreshOk\":false"), "{wire}");
        assert!(wire.contains("\"libraryRefreshError\":"), "{wire}");
        assert!(!wire.contains(&root.to_string_lossy().into_owned()));
        assert!(!wire.contains(&source.to_string_lossy().into_owned()));
        assert!(!state.blocks_close());
        assert!(!state.cancel_session(session_id).unwrap());
    }

    #[test]
    fn sanitize_helpers_strip_controls_bidi_and_raw_paths() {
        let source = PathBuf::from(r"C:\Users\player\Prism\Forest");
        let root = PathBuf::from(r"C:\Users\player\Carbon\library");
        let raw = format!(
            "Failed reading {}\nwith {} and C:/Users/player/Prism/Forest \u{202e}bad",
            source.display(),
            root.display()
        );
        let clean = sanitize_error(&raw, Some(&source), Some(&root));
        assert!(!clean.contains("player"));
        assert!(!clean.contains('\u{202e}'));
        assert!(!clean.contains('\n'));
        assert!(clean.contains("[source]"));
        assert!(clean.contains("[library]"));
    }
}
