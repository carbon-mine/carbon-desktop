// SPDX-License-Identifier: MPL-2.0
//! Native first-run gate. Library and account state are unavailable until activation.
#[cfg(windows)]
use crate::frame;
use crate::{account, setup, Library};
use carbon_desktop::library_migration::{
    execute_library_migration, inventory_library, resolve_gpui_source_from_roots, DataPlatform,
    MigrationError, MigrationOptions,
};
use serde::Serialize;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use tauri::{Manager, WebviewWindow};

#[derive(Default)]
pub struct FirstRun {
    active: Arc<Mutex<Operations>>,
    digest: Mutex<Option<String>>,
}

#[derive(Default)]
struct Operations {
    current: Option<Operation>,
    closing: bool,
    failure: Option<(String, String)>,
}
struct Operation {
    id: String,
    close: Option<WebviewWindow>,
    cancellable: bool,
    cancel: Arc<AtomicBool>,
}
enum Admission {
    Status(Step),
    Start(Lease, Arc<AtomicBool>),
}
struct Lease(Arc<Mutex<Operations>>);
impl Drop for Lease {
    fn drop(&mut self) {
        let close = {
            let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
            let close = slot.current.take().and_then(|op| op.close);
            slot.closing = close.is_some();
            close
        };
        if let Some(window) = close {
            if window.close().is_err() {
                self.0.lock().unwrap_or_else(|e| e.into_inner()).closing = false;
            }
        }
    }
}
impl FirstRun {
    fn begin(&self, id: String, action: &Action) -> Result<Admission, String> {
        let mut slot = self.active.lock().map_err(|_| "Restart Carbon.")?;
        if slot.closing {
            return Err("Window is closing.".into());
        }
        if let Some(op) = slot.current.as_ref() {
            if matches!(action, Action::Open) {
                return Ok(Admission::Status(Step::Working {
                    id: op.id.clone(),
                    cancellable: op.cancellable,
                }));
            }
            return Err("Library busy. Retry when the current operation finishes.".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        if matches!(action, Action::Open) {
            if let Some((previous, message)) = &slot.failure {
                if previous == &id {
                    return Ok(Admission::Status(Step::Interrupted {
                        message: message.clone(),
                    }));
                }
            }
        }
        slot.failure = None;
        slot.current = Some(Operation {
            id,
            close: None,
            cancellable: matches!(action, Action::Review | Action::Copy),
            cancel: cancel.clone(),
        });
        Ok(Admission::Start(Lease(self.active.clone()), cancel))
    }
}
pub fn guard_close(window: &WebviewWindow) {
    let active = window.state::<FirstRun>().active.clone();
    let app = window.app_handle().clone();
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            {
                let mut slot = active.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(op) = slot.current.as_mut() {
                    api.prevent_close();
                    op.close = app.get_webview_window("main");
                    op.cancel.store(true, Ordering::Release);
                }
            }
        }
    });
}

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Step {
    Ready,
    Interrupted {
        message: String,
    },
    Working {
        id: String,
        cancellable: bool,
    },
    Choice,
    Preview {
        profiles: usize,
        files: usize,
        required: u64,
        available: u64,
        excluded: usize,
        warnings: usize,
        stale: usize,
        sufficient: bool,
    },
}

fn source() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let xdg = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    resolve_gpui_source_from_roots(
        if cfg!(windows) {
            DataPlatform::Windows
        } else {
            DataPlatform::Unix
        },
        local.as_deref(),
        xdg.as_deref(),
        home.as_deref(),
    )
}

fn explain(error: MigrationError) -> String {
    match error {
        MigrationError::ConcurrentAccess { .. } | MigrationError::SourceModified { .. } =>
            "Close the old launcher and any running games, then review the copy again.",
        MigrationError::InsufficientSpace { .. } => "Free space on the destination drive and retry.",
        MigrationError::DestinationConflict { .. } => "The new library already exists. Carbon will not merge or replace it.",
        MigrationError::Cancelled => "Copy cancelled. Your original library is unchanged.",
        _ => "Carbon could not verify the copy. Keep your original library and check permissions and storage before retrying.",
    }.into()
}

pub(crate) fn safe_directory(path: &Path) -> Result<bool, String> {
    #[cfg(windows)]
    if !matches!(path.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
    {
        return Err("A local drive is required.".into());
    }
    if !path.is_absolute()
        || path
            .as_os_str()
            .as_encoded_bytes()
            .split(|b| *b == b'/' || (cfg!(windows) && *b == 92))
            .any(|v| v == b"." || v == b".." || v.contains(&0))
    {
        return Err("Expected an absolute app data directory.".into());
    }
    let mut missing = false;
    for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let meta = match fs::symlink_metadata(part) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                missing = true;
                continue;
            }
            Err(_) => return Err("Cannot check the app data directory.".into()),
        };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err("A library directory is a reparse point.".into());
            }
        }
        if missing || meta.is_symlink() || !meta.is_dir() {
            return Err("A library directory is missing, linked, or not a folder.".into());
        }
    }
    Ok(!missing)
}

fn prepare_parent(path: &Path) -> Result<(), String> {
    if safe_directory(path)? {
        return Ok(());
    }
    let parent = path.parent().ok_or("Missing parent directory.")?;
    prepare_parent(parent)?;
    create_private(path)
}
fn create_private(path: &Path) -> Result<(), String> {
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut private = builder;
        private.mode(0o700);
        private
    };
    builder
        .create(path)
        .map_err(|_| "Could not create the app data directory.")?;
    #[cfg(unix)]
    fs::File::open(path.parent().ok_or("Missing parent.")?)
        .and_then(|dir| dir.sync_all())
        .map_err(|_| "Cannot sync app data.")?;
    if !safe_directory(path)? {
        return Err("Cannot verify the new directory.".into());
    }
    Ok(())
}

pub fn activate(window: &WebviewWindow, root: PathBuf, disposable: bool) {
    #[cfg(windows)]
    frame::remember(window, root.join("window-placement.json"));
    #[cfg(unix)]
    crate::frame_portable::remember(window, root.join("window-placement.json"));
    setup::guard_test_window(window, window.state::<setup::SetupJobs>().inner().clone());
    let accounts = if disposable {
        account::DesktopAccounts::session_only()
    } else {
        account::DesktopAccounts::new(&root)
    };
    window.manage(accounts);
    window.manage(Library(root));
}

// Native UI Automation fixture. Both sides are app-owned and disposable.
// No command-line path can select a real library or credential namespace.
pub struct CopyReview(tempfile::TempDir);

impl CopyReview {
    pub fn create() -> Result<Self, String> {
        // macOS uses a symlinked /var prefix for its temporary directory.
        // Resolve only the system temp parent, never a user library.
        let temp = std::env::temp_dir()
            .canonicalize()
            .map_err(|_| "Cannot resolve temporary storage.")?;
        let session = tempfile::Builder::new()
            .prefix("carbon-copy-review-")
            .tempdir_in(temp)
            .map_err(|_| "Could not create the disposable copy fixture.")?;
        carbon_profiles::change(
            &session.path().join("previous"),
            carbon_profiles::ProfileAction::Create {
                name: "Recovery fixture".into(),
                version: carbon_profiles::VanillaVersion::Release26_3,
                memory_mib: 2048,
                window_width: 1280,
                window_height: 720,
            },
        )?;
        Ok(Self(session))
    }
}

fn roots(window: &WebviewWindow) -> Result<(PathBuf, Option<PathBuf>, bool), String> {
    if let Some(review) = window.try_state::<CopyReview>() {
        let temp = review.inner().0.path();
        return Ok((temp.join("current"), Some(temp.join("previous")), true));
    }
    if std::env::args_os().any(|a| a == "--migration-review") {
        return Err("Missing disposable library.".into());
    }
    let parent = window
        .path()
        .app_local_data_dir()
        .map_err(|_| "Cannot locate app data.")?;
    Ok((parent, source(), false))
}

enum Action {
    Open,
    Review,
    Fresh,
    Copy,
}

fn perform(
    window: &WebviewWindow,
    state: &FirstRun,
    cancel: Arc<AtomicBool>,
    action: Action,
) -> Result<Step, String> {
    if window.try_state::<Library>().is_some() {
        return Ok(Step::Ready);
    }
    let (parent, previous, _) = roots(window)?;
    let root = parent.join("library-v1");
    let exists = safe_directory(&root)?;
    if matches!(action, Action::Open) {
        if !exists
            && previous.as_ref().is_some_and(
                |p| !matches!(fs::symlink_metadata(p), Err(e) if e.kind()==io::ErrorKind::NotFound),
            )
        {
            return Ok(Step::Choice);
        }

        return Ok(Step::Ready);
    }
    if exists {
        return Err(
            "A destination appeared. Restart Carbon to check it. No files were replaced.".into(),
        );
    }
    if matches!(action, Action::Fresh) {
        prepare_parent(&parent)?;
        create_private(&root)?;
    } else {
        let previous = previous.ok_or("The previous library could not be located.")?;
        if !safe_directory(&previous)? {
            return Err("The previous library is unavailable.".into());
        }
        let mut options = MigrationOptions {
            cancel: Some(cancel),
            ..MigrationOptions::default()
        };
        let digest = state
            .digest
            .lock()
            .map_err(|_| "Restart Carbon before retrying.")?
            .take();
        if matches!(action, Action::Review) {
            let inventory = inventory_library(&previous, &root, &options).map_err(explain)?;
            let sufficient = inventory.has_sufficient_space();
            if sufficient {
                *state
                    .digest
                    .lock()
                    .map_err(|_| "Restart Carbon before retrying.")? =
                    Some(inventory.inventory_digest);
            }
            return Ok(Step::Preview {
                profiles: inventory.profile_count,
                files: inventory.files_to_copy.len(),
                required: inventory.required_destination_bytes,
                available: inventory.available_destination_bytes,
                excluded: inventory.excluded_entries.len(),
                warnings: inventory.warnings.len(),
                stale: inventory.stale_stages_in_destination_parent.len(),
                sufficient,
            });
        }
        options.expected_inventory_digest =
            Some(digest.ok_or("Review the library before copying.")?);
        options.user_confirmed = true;
        if options
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            return Err(explain(MigrationError::Cancelled));
        }
        prepare_parent(&parent)?;
        execute_library_migration(&previous, &root, &options).map_err(explain)?;
    }
    if !safe_directory(&root)? {
        return Err("Could not verify the new library.".into());
    }

    Ok(Step::Ready)
}

async fn run(window: WebviewWindow, request_id: String, action: Action) -> Result<Step, String> {
    if window.label() != "main" {
        return Err("Main window required.".into());
    }
    let state = window.state::<FirstRun>();
    let (lease, cancel) = match state.begin(request_id.clone(), &action)? {
        Admission::Status(step) => return Ok(step),
        Admission::Start(lease, cancel) => (lease, cancel),
    };
    let owner = window.clone();
    let (step, lease) = tauri::async_runtime::spawn_blocking(move || {
        (
            perform(&owner, &owner.state::<FirstRun>(), cancel, action),
            lease,
        )
    })
    .await
    .map_err(|_| "Library operation interrupted.")?;
    if let Err(message) = &step {
        state.active.lock().map_err(|_| "Restart Carbon.")?.failure =
            Some((request_id, message.clone()));
    }
    let step = step?;
    if matches!(step, Step::Ready) && window.try_state::<Library>().is_none() {
        let (parent, _, disposable) = roots(&window)?;
        let root = parent.join("library-v1");
        let (tx, mut rx) = tauri::async_runtime::channel(1);
        let owner = window.clone();
        window
            .run_on_main_thread(move || {
                let _lease = lease;
                let closing = _lease.0.lock().map_or(true, |slot| {
                    slot.current.as_ref().is_some_and(|op| op.close.is_some())
                });
                if closing {
                    return;
                }
                activate(&owner, root, disposable);
                let _ = tx.try_send(());
            })
            .map_err(|_| "Cannot initialise the window.")?;
        rx.recv().await.ok_or("Window closed.")?;
    }
    Ok(step)
}

#[tauri::command]
pub async fn open_library(window: WebviewWindow, request_id: String) -> Result<Step, String> {
    run(window, request_id, Action::Open).await
}
#[tauri::command]
pub async fn review_library_copy(
    window: WebviewWindow,
    request_id: String,
) -> Result<Step, String> {
    run(window, request_id, Action::Review).await
}
#[tauri::command]
pub async fn start_fresh_library(
    window: WebviewWindow,
    request_id: String,
) -> Result<Step, String> {
    run(window, request_id, Action::Fresh).await
}
#[tauri::command]
pub async fn confirm_library_copy(
    window: WebviewWindow,
    request_id: String,
) -> Result<Step, String> {
    run(window, request_id, Action::Copy).await
}
#[tauri::command]
pub fn cancel_library_copy(window: WebviewWindow, request_id: String) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Main window required.".into());
    }
    let state = window.state::<FirstRun>();
    let active = state.active.lock().map_err(|_| "Restart Carbon.")?;
    let op = active
        .current
        .as_ref()
        .filter(|op| op.id == request_id)
        .ok_or("Operation already finished.")?;
    op.cancel.store(true, Ordering::Release);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exclusive_lease_is_released_and_cancel_is_isolated() {
        let state = FirstRun::default();
        let Admission::Start(lease, old) = state.begin("first".into(), &Action::Review).unwrap()
        else {
            panic!()
        };
        assert!(
            matches!(state.begin("poll".into(),&Action::Open), Ok(Admission::Status(Step::Working{id,..})) if id=="first")
        );
        assert!(state.begin("duplicate".into(), &Action::Copy).is_err());
        drop(lease);
        let Admission::Start(_lease, new) = state.begin("second".into(), &Action::Copy).unwrap()
        else {
            panic!()
        };
        old.store(true, Ordering::Release);
        assert!(!new.load(Ordering::Acquire));
    }
    #[test]
    fn inspection_never_creates_paths_or_accepts_files() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().canonicalize().unwrap().join("new");
        assert_eq!(safe_directory(&path), Ok(false));
        assert!(!path.exists());
        fs::write(&path, b"untouched").unwrap();
        assert!(safe_directory(&path).is_err());
        assert_eq!(fs::read(path).unwrap(), b"untouched");
    }
}
