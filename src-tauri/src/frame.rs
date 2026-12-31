//! Keep OS fallback, resize handles, activation styling and window placement under Tauri/OS ownership.
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::Mutex;
#[cfg(windows)]
use tauri::Emitter;
use tauri::{AppHandle, Manager, Theme, WebviewWindow};

static CUSTOM_CHROME: AtomicBool = AtomicBool::new(false);
#[cfg(windows)]
static LAST_EMITTED_STATE: Mutex<Option<WindowFrameState>> = Mutex::new(None);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowFrameState {
    pub platform: &'static str,
    pub chrome_mode: &'static str,
    pub focused: bool,
    pub maximized: bool,
    pub can_minimize: bool,
    pub can_maximize: bool,
    pub can_close: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WindowFrameAction {
    Minimize,
    ToggleMaximize,
    Close,
    StartDrag,
    ShowSystemMenu,
}

fn platform_name() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "unknown"
    }
}

fn ensure_main(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Window frame operations are only available to the main window.".to_owned());
    }
    Ok(())
}

fn read_frame_state(window: &WebviewWindow) -> WindowFrameState {
    let custom = cfg!(windows) && CUSTOM_CHROME.load(Ordering::Acquire);
    WindowFrameState {
        platform: platform_name(),
        chrome_mode: if custom { "custom" } else { "native" },
        focused: window.is_focused().unwrap_or(true),
        maximized: window.is_maximized().unwrap_or(false),
        can_minimize: window.is_minimizable().unwrap_or(true),
        can_maximize: window.is_maximizable().unwrap_or(true),
        can_close: window.is_closable().unwrap_or(true),
    }
}

#[cfg(windows)]
fn emit_state_if_changed(window: &WebviewWindow, state: &WindowFrameState) {
    let should_emit = match LAST_EMITTED_STATE.lock() {
        Ok(mut last) => {
            if last.as_ref() == Some(state) {
                false
            } else {
                *last = Some(state.clone());
                true
            }
        }
        Err(_) => true,
    };
    if should_emit {
        let _ = window.emit("window-frame-state", state);
    }
}

#[cfg(windows)]
fn show_system_menu(window: &WebviewWindow) -> Result<(), String> {
    use windows_sys::Win32::{
        Foundation::POINT,
        UI::WindowsAndMessaging::{
            EnableMenuItem, GetCursorPos, GetSystemMenu, PostMessageW, SetMenuDefaultItem,
            TrackPopupMenu, MF_BYCOMMAND, MF_ENABLED, MF_GRAYED, SC_CLOSE, SC_MAXIMIZE,
            SC_MINIMIZE, SC_MOVE, SC_RESTORE, SC_SIZE, TPM_RETURNCMD, TPM_RIGHTBUTTON,
            WM_SYSCOMMAND,
        },
    };
    let owner = window.clone();
    window
        .run_on_main_thread(move || {
            let Ok(hwnd) = owner.hwnd() else { return };
            let hwnd = hwnd.0;
            let maximized = owner.is_maximized().unwrap_or(false);
            let can_minimize = owner.is_minimizable().unwrap_or(true);
            let can_maximize = owner.is_maximizable().unwrap_or(true);
            let can_close = owner.is_closable().unwrap_or(true);
            let mut cursor = POINT { x: 0, y: 0 };
            // SAFETY: hwnd identifies the live Tauri-owned top-level window on the UI thread.
            unsafe {
                if GetCursorPos(&mut cursor) == 0 {
                    return;
                }
                let menu = GetSystemMenu(hwnd, 0);
                if menu.is_null() {
                    return;
                }
                let flag = |enabled: bool| if enabled { MF_ENABLED } else { MF_GRAYED };
                EnableMenuItem(menu, SC_RESTORE, MF_BYCOMMAND | flag(maximized));
                EnableMenuItem(menu, SC_MOVE, MF_BYCOMMAND | flag(!maximized));
                EnableMenuItem(menu, SC_SIZE, MF_BYCOMMAND | flag(!maximized));
                EnableMenuItem(menu, SC_MINIMIZE, MF_BYCOMMAND | flag(can_minimize));
                EnableMenuItem(
                    menu,
                    SC_MAXIMIZE,
                    MF_BYCOMMAND | flag(!maximized && can_maximize),
                );
                EnableMenuItem(menu, SC_CLOSE, MF_BYCOMMAND | flag(can_close));
                SetMenuDefaultItem(menu, if maximized { SC_RESTORE } else { SC_MAXIMIZE }, 0);
                let command = TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    cursor.x,
                    cursor.y,
                    0,
                    hwnd,
                    std::ptr::null(),
                );
                if command != 0 {
                    PostMessageW(hwnd, WM_SYSCOMMAND, command as usize, 0);
                }
            }
        })
        .map_err(|_| "Could not open the window system menu.".to_owned())
}

#[tauri::command]
pub fn window_frame_state(window: WebviewWindow) -> Result<WindowFrameState, String> {
    ensure_main(&window)?;
    Ok(read_frame_state(&window))
}

#[tauri::command]
pub async fn set_window_chrome(
    window: WebviewWindow,
    custom: bool,
) -> Result<WindowFrameState, String> {
    ensure_main(&window)?;
    #[cfg(windows)]
    {
        if custom {
            if let Err(reason) = window.hide_menu() {
                let _ = window.show_menu();
                let _ = window.set_decorations(true);
                CUSTOM_CHROME.store(false, Ordering::Release);
                let state = read_frame_state(&window);
                emit_state_if_changed(&window, &state);
                return Err(format!("Could not hide the native menu bar: {reason}"));
            }
            if let Err(reason) = window.set_decorations(false) {
                let _ = window.show_menu();
                let _ = window.set_decorations(true);
                CUSTOM_CHROME.store(false, Ordering::Release);
                let state = read_frame_state(&window);
                emit_state_if_changed(&window, &state);
                return Err(format!(
                    "Could not disable native window decorations: {reason}"
                ));
            }
            let _ = window.set_shadow(true);
            CUSTOM_CHROME.store(true, Ordering::Release);
        } else {
            let _ = window.set_decorations(true);
            let _ = window.show_menu();
            CUSTOM_CHROME.store(false, Ordering::Release);
        }
        let state = read_frame_state(&window);
        emit_state_if_changed(&window, &state);
        Ok(state)
    }
    #[cfg(not(windows))]
    {
        let _ = custom;
        Ok(read_frame_state(&window))
    }
}

#[tauri::command]
pub fn window_frame_action(window: WebviewWindow, action: WindowFrameAction) -> Result<(), String> {
    ensure_main(&window)?;
    match action {
        WindowFrameAction::Minimize => window
            .minimize()
            .map_err(|_| "Could not minimize the window.".to_owned()),
        WindowFrameAction::ToggleMaximize => {
            let maximized = window
                .is_maximized()
                .map_err(|_| "Could not inspect the window state.".to_owned())?;
            if maximized {
                window
                    .unmaximize()
                    .map_err(|_| "Could not restore the window.".to_owned())
            } else {
                window
                    .maximize()
                    .map_err(|_| "Could not maximize the window.".to_owned())
            }
        }
        WindowFrameAction::Close => window
            .close()
            .map_err(|_| "Could not close the window.".to_owned()),
        WindowFrameAction::StartDrag => {
            if !cfg!(windows) || !CUSTOM_CHROME.load(Ordering::Acquire) {
                return Ok(());
            }
            window
                .start_dragging()
                .map_err(|_| "Could not drag the window.".to_owned())
        }
        WindowFrameAction::ShowSystemMenu => {
            #[cfg(windows)]
            {
                if !CUSTOM_CHROME.load(Ordering::Acquire) {
                    return Ok(());
                }
                show_system_menu(&window)
            }
            #[cfg(not(windows))]
            {
                Ok(())
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Preference {
    System,
    Light,
    Dark,
}

#[tauri::command]
pub fn apply_desktop_theme(app: AppHandle, preference: Preference) {
    let selected = match preference {
        Preference::System => 0,
        Preference::Light => 1,
        Preference::Dark => 2,
    };
    crate::dialogs::set_theme_preference(selected);
    if let Some(items) = app.try_state::<crate::menu::AppearanceItems>() {
        for (index, item) in items.0.iter().enumerate() {
            let _ = item.set_checked(selected == index);
        }
    }
    app.set_theme(match preference {
        Preference::System => None,
        Preference::Light => Some(Theme::Light),
        Preference::Dark => Some(Theme::Dark),
    });
}

#[cfg(windows)]
mod placement {
    use serde::{Deserialize, Serialize};
    use std::{
        fs,
        io::{Read, Write},
        mem::size_of,
        path::{Path, PathBuf},
    };
    use tauri::{WebviewWindow, WindowEvent};
    use windows_sys::Win32::{
        Foundation::{HWND, RECT},
        UI::WindowsAndMessaging::{
            GetWindowPlacement, SetWindowPlacement, SW_SHOWMAXIMIZED, SW_SHOWMINIMIZED,
            SW_SHOWNORMAL, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
        },
    };

    #[derive(Deserialize, Serialize, PartialEq, Debug)]
    struct Placement {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        maximized: bool,
    }

    impl Placement {
        fn valid(&self) -> bool {
            let width = i64::from(self.right) - i64::from(self.left);
            let height = i64::from(self.bottom) - i64::from(self.top);
            (200..=32768).contains(&width) && (180..=32768).contains(&height)
        }
    }

    fn check_parent(path: &Path) -> std::io::Result<()> {
        let parent = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
        if crate::first_run::safe_directory(parent) != Ok(true) {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        Ok(())
    }

    fn load(path: &Path) -> Option<Placement> {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        check_parent(path).ok()?;
        // Inspect the opened entry itself, even if it changed after checking its parent.
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        let source = fs::File::options()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .ok()?;
        let metadata = source.metadata().ok()?;
        if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return None;
        }
        let mut bytes = Vec::new();
        source.take(1025).read_to_end(&mut bytes).ok()?;
        if bytes.len() > 1024 {
            return None;
        }
        let placement: Placement = serde_json::from_slice(&bytes).ok()?;
        placement.valid().then_some(placement)
    }

    fn save(path: &Path, placement: &Placement) -> std::io::Result<()> {
        let parent = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
        check_parent(path)?;
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(staged.as_file_mut(), placement)?;
        staged.flush()?;
        staged.persist(path)?;
        Ok(())
    }

    fn native_placement(hwnd: HWND) -> Option<WINDOWPLACEMENT> {
        let mut native = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // HWND identifies the Tauri-owned live top-level window. The initialized output survives the call.
        (unsafe { GetWindowPlacement(hwnd, &mut native) } != 0).then_some(native)
    }

    fn capture(hwnd: HWND) -> Option<Placement> {
        let native = native_placement(hwnd)?;
        let rect = native.rcNormalPosition;
        let placement = Placement {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
            maximized: native.showCmd == SW_SHOWMAXIMIZED as u32
                || (native.showCmd == SW_SHOWMINIMIZED as u32
                    && native.flags & WPF_RESTORETOMAXIMIZED != 0),
        };
        placement.valid().then_some(placement)
    }

    fn restore(hwnd: HWND, saved: Placement) {
        if let Some(mut native) = native_placement(hwnd) {
            native.showCmd = if saved.maximized {
                SW_SHOWMAXIMIZED
            } else {
                SW_SHOWNORMAL
            } as u32;
            native.flags = 0;
            native.rcNormalPosition = RECT {
                left: saved.left,
                top: saved.top,
                right: saved.right,
                bottom: saved.bottom,
            };
            // Keep workspace coordinates paired. Windows adjusts a placement when a display disappears.
            unsafe {
                SetWindowPlacement(hwnd, &native);
            }
        }
    }

    pub fn remember(window: &WebviewWindow, path: PathBuf) {
        if let Ok(hwnd) = window.hwnd() {
            use windows_sys::Win32::Graphics::Dwm::{
                DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
            };
            let backdrop = DWMSBT_MAINWINDOW;
            // The compositor chooses the supported desktop material and accessibility fallback.
            unsafe {
                DwmSetWindowAttribute(
                    hwnd.0,
                    DWMWA_SYSTEMBACKDROP_TYPE as u32,
                    std::ptr::from_ref(&backdrop).cast(),
                    size_of::<i32>() as u32,
                );
            }
        }
        if let (Ok(hwnd), Some(saved)) = (window.hwnd(), load(&path)) {
            restore(hwnd.0, saved);
        }
        let frame = window.clone();
        window.on_window_event(move |event| match event {
            WindowEvent::CloseRequested { .. } => {
                if let Some(value) = frame.hwnd().ok().and_then(|h| capture(h.0)) {
                    // A damaged or unwritable optional window preference never prevents closing the app.
                    let _ = save(&path, &value);
                }
            }
            WindowEvent::Focused(_) | WindowEvent::Resized(_) => {
                let state = super::read_frame_state(&frame);
                super::emit_state_if_changed(&frame, &state);
            }
            _ => {}
        });
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn preferences_do_not_recreate_missing_library_roots() {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("missing/frame.json");
            assert!(check_parent(&path).is_err());
            assert!(load(&path).is_none());
            assert!(!path.parent().unwrap().exists());
        }

        #[test]
        fn preferences_accept_negative_monitor_positions_and_ignore_broken_files() {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("frame.json");
            let saved = Placement {
                left: -1200,
                top: 30,
                right: -160,
                bottom: 790,
                maximized: true,
            };
            save(&path, &saved).unwrap();
            assert_eq!(load(&path), Some(saved));
            fs::write(&path, vec![b' '; 1100]).unwrap();
            assert!(load(&path).is_none());
            assert!(!Placement {
                left: i32::MIN,
                top: 0,
                right: i32::MAX,
                bottom: 760,
                maximized: false
            }
            .valid());
        }
    }
}

#[cfg(windows)]
pub use placement::remember;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_state_serializes_with_camel_case_contract_and_native_default() {
        assert!(!CUSTOM_CHROME.load(Ordering::Acquire));
        let state = WindowFrameState {
            platform: "windows",
            chrome_mode: "native",
            focused: true,
            maximized: false,
            can_minimize: true,
            can_maximize: true,
            can_close: true,
        };
        let value = serde_json::to_value(&state).unwrap();
        assert_eq!(value["platform"], "windows");
        assert_eq!(value["chromeMode"], "native");
        assert_eq!(value["focused"], true);
        assert_eq!(value["maximized"], false);
        assert_eq!(value["canMinimize"], true);
        assert_eq!(value["canMaximize"], true);
        assert_eq!(value["canClose"], true);
    }
}
