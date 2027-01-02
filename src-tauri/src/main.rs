#![cfg_attr(windows, windows_subsystem = "windows")]

mod account;
mod content;
mod destinations;
mod dialogs;
mod external_import;
mod first_run;
mod frame;
#[cfg(unix)]
mod frame_portable;
mod home_order;
mod icons;
mod menu;
mod screenshots;
mod server_binding;
mod setup;
mod support;
mod target_editor;

use carbon_store::{Action, InstanceId, Snapshot};
use std::path::PathBuf;
use tauri::{Manager, State};

struct Library(PathBuf);

#[tauri::command]
async fn fixture_library(root: State<'_, Library>) -> Result<Snapshot, String> {
    let path = root.0.clone();
    tauri::async_runtime::spawn_blocking(move || carbon_store::snapshot(&path))
        .await
        .map_err(|_| "Reading the fixture library was interrupted.".to_owned())?
}

#[tauri::command]
async fn fixture_action(root: State<'_, Library>, action: Action) -> Result<Snapshot, String> {
    let path = root.0.clone();
    tauri::async_runtime::spawn_blocking(move || carbon_store::apply(&path, action))
        .await
        .map_err(|_| {
            "The fixture operation was interrupted. Reopen the library to recover.".to_owned()
        })?
}

// Resolve the built-in artwork during the existing list read. The renderer
// maps this identifier to a bundled asset, never to a user-provided path.
#[derive(serde::Serialize)]
struct LibraryEntry {
    #[serde(flatten)]
    profile: carbon_profiles::Profile,
    #[serde(rename = "displayIcon")]
    display_icon: &'static str,
}

#[tauri::command]
async fn personal_library(root: State<'_, Library>) -> Result<Vec<LibraryEntry>, String> {
    let path = root.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        carbon_profiles::list(&path).map(|profiles| {
            profiles
                .into_iter()
                .map(|profile| LibraryEntry {
                    display_icon: carbon_profiles::icons::displayed(&profile).id,
                    profile,
                })
                .collect()
        })
    })
    .await
    .map_err(|_| "Reading personal profiles was interrupted.".to_owned())?
}

#[tauri::command]
async fn open_game_folder(root: State<'_, Library>, profile_id: uuid::Uuid) -> Result<(), String> {
    let path = root.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        carbon_profiles::open_game_folder(&path, profile_id)
    })
    .await
    .map_err(|_| "Opening the game folder was interrupted.".to_owned())?
}

#[derive(serde::Serialize)]
struct Readiness {
    available: bool,
    reason: String,
}

#[tauri::command]
fn play_readiness(instance: InstanceId) -> Readiness {
    match instance {
        InstanceId::Sample | InstanceId::Repeat | InstanceId::Overlap => Readiness {
            available: false,
            reason: format!(
                "{} This sample contains synthetic files. You can update or repair it here.",
                carbon_account::fixture_play_blocker()
            ),
        },
    }
}

#[tauri::command]
async fn import_pack(
    window: tauri::WebviewWindow,
    root: State<'_, Library>,
) -> Result<Option<carbon_profiles::Profile>, String> {
    let _reservation = crate::setup::reserve_picker(&window)?;
    let chosen = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Import a Minecraft pack")
        .add_filter("Modrinth pack", &["mrpack"])
        .pick_file()
        .await;
    let Some(file) = chosen else {
        return Ok(None);
    };
    let path = file.path().to_path_buf();
    let source = path.clone();
    let checked = tauri::async_runtime::spawn_blocking(move || carbon_pack::review_file(&source))
        .await
        .map_err(|_| "Reviewing the pack was interrupted.")?;
    let review = match checked {
        Ok(review) => review,
        Err(reason) => {
            dialogs::notice(window, "Could not import pack", reason.clone()).await?;
            return Err(reason);
        }
    };
    if !dialogs::confirm(window, "Import pack", review.description, "Import pack").await? {
        return Ok(None);
    }
    let root = root.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        carbon_pack::import_reviewed(&root, &path, &review.sha256, review.import_id)
    })
    .await
    .map_err(|_| "Importing the pack was interrupted.")?
    .map(Some)
}

fn main() {
    tauri::Builder::default()
        .menu(menu::build)
        .on_menu_event(menu::dispatch)
        .manage(target_editor::TargetEditorState::default())
        .manage(external_import::ExternalImportState::default())
        .manage(home_order::HomeOrderState::default())
        .manage(first_run::FirstRun::default())
        .manage(carbon_diagnostics::DiagnosticsBuffer::default())
        .manage(support::SupportReview::default())
        .manage(setup::SetupJobs::default())
        .manage(destinations::WorldPreviewStore::default())
        .setup(|app| {
            setup::guard_picker(
                &app.get_webview_window("main")
                    .ok_or("Missing main window")?,
            );
            external_import::guard_close(
                &app.get_webview_window("main")
                    .ok_or("Missing main window")?,
            );
            if std::env::args_os().any(|a| a == "--migration-review") {
                if std::env::args_os().any(|a| {
                    matches!(
                        a.to_str(),
                        Some(
                            "--comparison-review"
                                | "--temporary-review"
                                | "--standalone-review"
                                | "--seed-review"
                                | "--sample-vanilla"
                        )
                    )
                }) {
                    return Err("The copy review must run alone.".into());
                }
                app.manage(first_run::CopyReview::create().map_err(std::io::Error::other)?);
                first_run::guard_close(
                    &app.get_webview_window("main")
                        .ok_or("Missing main window")?,
                );
                return Ok(());
            }
            let comparison = std::env::args_os().any(|a| a == "--comparison-review");
            let temporary = comparison || std::env::args_os().any(|a| a == "--temporary-review");
            let review_workspace = std::env::args_os().any(|a| a == "--standalone-review");
            let root = if temporary {
                let session = tempfile::Builder::new()
                    .prefix("carbon-desktop-review-")
                    .tempdir()?;
                let root = session.path().join("fixture");
                app.manage(session);
                root
            } else if review_workspace {
                app.path()
                    .app_local_data_dir()?
                    .join("standalone-review-v1")
            } else {
                first_run::guard_close(&app.get_webview_window("main").ok_or("Missing window")?);
                // Open only through the first-run gate, before any library services.
                return Ok(());
            };
            if (comparison || (temporary && std::env::args_os().any(|a| a == "--seed-review")))
                && carbon_store::snapshot(&root)
                    .map_err(std::io::Error::other)?
                    .instances
                    .is_empty()
            {
                carbon_store::apply(&root, Action::CreateSample).map_err(std::io::Error::other)?;
            }
            let sample = temporary && std::env::args_os().any(|a| a == "--sample-vanilla");
            if sample || comparison || review_workspace {
                carbon_profiles::seed_review_library(&root, comparison)
                    .map_err(std::io::Error::other)?;
            }
            let window = app
                .get_webview_window("main")
                .ok_or("Missing main window")?;
            first_run::activate(&window, root, true);
            if comparison && std::env::args_os().any(|a| a == "--verify-webview") {
                // Poll the embedded renderer without exposing any new IPC operation.
                std::thread::spawn(move || {
                    for _ in 0..120 {
                        std::thread::sleep(std::time::Duration::from_millis(250));
                        let (tx, rx) = std::sync::mpsc::channel();
                        let probe = r#"Array.from(document.querySelectorAll('ul.rail-group-list')).some(list => list.innerText.includes('Vanilla survival') && document.getElementById(list.getAttribute('aria-labelledby'))?.innerText.toLowerCase().includes('all instances'))"#;
                        if window.eval_with_callback(probe, move |value| {let _ = tx.send(value);}).is_ok()
                            && rx.recv_timeout(std::time::Duration::from_secs(1)).is_ok_and(|value| value == "true") {
                            println!("Disposable webview ready");
                            window.app_handle().exit(0);
                            return;
                        }
                    }
                    eprintln!("Disposable webview did not render the comparison library");
                    window.app_handle().exit(1);
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            destinations::is_comparison_review,
            destinations::set_library_mode,
            first_run::open_library,
            first_run::start_fresh_library,
            first_run::review_library_copy,
            first_run::confirm_library_copy,
            first_run::cancel_library_copy,
            support::support_preview,
            support::save_support_bundle,
            support::discard_support_preview,
            home_order::touch_recent_instance,
            home_order::set_instance_pin,
            home_order::read_home_order,
            external_import::cancel_external_import,
            external_import::confirm_external_import,
            external_import::toggle_external_import_option,
            external_import::preview_external_import,
            server_binding::copy_server_address,
            server_binding::save_server_binding,
            server_binding::read_server_binding,
            content::read_world_data_packs,
            content::read_instance_content,
            target_editor::cancel_servers_dat_import,
            target_editor::confirm_servers_dat_import,
            target_editor::preview_servers_dat_import,
            target_editor::copy_destination_address,
            target_editor::change_instance_target,
            target_editor::read_target_editor,
            icons::read_profile_icon_picker,
            icons::save_profile_icon,
            icons::read_profile_icon,
            screenshots::read_screenshot_summary,
            setup::scan_game_store,
            setup::cancel_store_scan,
            destinations::read_library_mode,
            destinations::read_world_library,
            destinations::read_instance_targets,
            destinations::read_library_folders,
            destinations::change_library_folders,
            destinations::read_world_preview,
            fixture_library,
            frame::apply_desktop_theme,
            frame::window_frame_state,
            frame::set_window_chrome,
            frame::window_frame_action,
            fixture_action,
            play_readiness,
            account::minecraft_account_status,
            account::show_minecraft_accounts,
            dialogs::edit_profile_dialog,
            personal_library,
            open_game_folder,
            import_pack,
            setup::inspect_vanilla_profile,
            setup::review_installed_launch_inputs,
            setup::import_vanilla_client,
            setup::select_profile_java,
            setup::install_profile_java,
            setup::cancel_java_install,
            setup::plan_game_files,
            setup::prepare_game_files,
            setup::cancel_game_files,
            setup::sandbox_session_status,
            setup::stop_sandbox_session,
            setup::run_sandbox_session
        ])
        .run(tauri::generate_context!())
        .expect("Carbon Desktop could not start its window");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_local_main_window_has_bridge_permissions() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let windows = config["app"]["windows"].as_array().unwrap();
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0]["label"], "main");
        let capabilities = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
        let paths: Vec<_> = std::fs::read_dir(&capabilities)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(paths, [capabilities.join("review.json")]);
        let cap: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/review.json")).unwrap();
        assert_eq!(cap["windows"], serde_json::json!(["main"]));
        assert!(cap.get("remote").is_none() && cap.get("webviews").is_none());
        assert!(config["app"]["security"]["capabilities"].is_null());
    }

    #[test]
    fn synthetic_instances_always_refuse_execution() {
        for instance in [InstanceId::Sample, InstanceId::Repeat, InstanceId::Overlap] {
            assert!(!play_readiness(instance).available);
        }
    }
}
