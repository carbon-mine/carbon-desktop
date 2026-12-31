#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
use crate::account::Dialog as AccountDialog;
use crate::Library;
use carbon_profiles::Profile;
use carbon_profiles::{ProfileAction, VanillaVersion};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use tauri::{State, WebviewWindow};
use uuid::Uuid;

static THEME_PREFERENCE: AtomicUsize = AtomicUsize::new(0);

pub fn set_theme_preference(preference: usize) {
    THEME_PREFERENCE.store(preference, Ordering::Relaxed);
}

#[cfg(any(windows, target_os = "linux"))]
fn dark_theme(owner: &WebviewWindow) -> bool {
    match THEME_PREFERENCE.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => matches!(owner.theme(), Ok(tauri::Theme::Dark)),
    }
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos_accounts;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
pub fn show_accounts(owner: &WebviewWindow, dialog: AccountDialog) -> Result<(), String> {
    macos_accounts::show_accounts(owner, dialog)
}

#[cfg(any(windows, target_os = "linux"))]
pub fn show_accounts(owner: &WebviewWindow, dialog: AccountDialog) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::show_accounts(owner, dialog, dark_theme(owner))
    }
    #[cfg(target_os = "linux")]
    {
        linux::show_accounts(owner, dialog, dark_theme(owner))
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Create,
    Edit,
    Clone,
}

impl Mode {
    fn title(self) -> &'static str {
        match self {
            Self::Create => "New vanilla instance",
            Self::Edit => "Edit instance settings",
            Self::Clone => "Clone instance",
        }
    }
    fn accept(self) -> &'static str {
        match self {
            Self::Create => "Create instance",
            Self::Edit => "Save changes",
            Self::Clone => "Create copy",
        }
    }
}

struct Form {
    mode: Mode,
    initial: Profile,
}

impl Form {
    fn new(mode: Mode, original: Option<&Profile>) -> Result<Self, String> {
        let mut initial = match (mode, original) {
            (Mode::Create, None) => Profile {
                icon_id: None,
                id: Uuid::new_v4(),
                name: String::new(),
                version: VanillaVersion::Release26_3,
                memory_mib: 2048,
                window_width: 1280,
                window_height: 720,
                imported_pack: None,
                server_address: None,
            },
            (Mode::Edit | Mode::Clone, Some(p)) => p.clone(),
            _ => return Err("Select a valid instance for this operation.".into()),
        };
        if mode == Mode::Clone {
            let prefix = initial.name.chars().take(75).collect::<String>();
            initial.name = format!("{} copy", prefix.trim_end());
        }
        Ok(Self { mode, initial })
    }
    fn submit(
        &self,
        name: String,
        version: VanillaVersion,
        values: [String; 3],
    ) -> Result<ProfileAction, String> {
        let [memory, width, height] = values;
        let integer = |s: String| {
            s.trim().parse::<u32>().map_err(|_| {
                "Enter a whole number for memory and both window dimensions.".to_owned()
            })
        };
        let mut edited = Profile {
            icon_id: self.initial.icon_id.clone(),
            id: self.initial.id,
            imported_pack: self.initial.imported_pack.clone(),
            server_address: self.initial.server_address.clone(),
            name,
            version,
            memory_mib: integer(memory)?,
            window_width: integer(width)?,
            window_height: integer(height)?,
        };
        edited.normalize_input()?;
        Ok(match self.mode {
            Mode::Clone => ProfileAction::Clone {
                id: edited.id,
                name: edited.name,
            },
            Mode::Edit => ProfileAction::Edit(edited),
            Mode::Create => ProfileAction::Create {
                name: edited.name,
                version: edited.version,
                memory_mib: edited.memory_mib,
                window_width: edited.window_width,
                window_height: edited.window_height,
            },
        })
    }
    fn numbers(&self) -> [String; 3] {
        [
            self.initial.memory_mib,
            self.initial.window_width,
            self.initial.window_height,
        ]
        .map(|n| n.to_string())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Edited {
    profiles: Vec<Profile>,
    selected_id: Uuid,
}

#[cfg(any(windows, target_os = "linux"))]
pub async fn notice(
    owner: WebviewWindow,
    title: &'static str,
    description: String,
) -> Result<(), String> {
    let dark = dark_theme(&owner);
    let window = owner.clone();
    let (send, mut receive) = tauri::async_runtime::channel(1);
    owner
        .run_on_main_thread(move || {
            #[cfg(windows)]
            let result = windows::notice(&window, title, &description, dark);
            #[cfg(target_os = "linux")]
            let result =
                linux::message_dialog(&window, title, &description, None, dark).map(|_| ());
            let _ = send.try_send(result);
        })
        .map_err(|_| "Could not show the native dialog.")?;
    receive
        .recv()
        .await
        .ok_or("The native dialog closed unexpectedly.")?
}

#[cfg(any(windows, target_os = "linux"))]
pub async fn confirm(
    owner: WebviewWindow,
    title: &'static str,
    description: String,
    accept_label: &'static str,
) -> Result<bool, String> {
    let dark = dark_theme(&owner);
    let window = owner.clone();
    let (send, mut receive) = tauri::async_runtime::channel(1);
    owner
        .run_on_main_thread(move || {
            #[cfg(windows)]
            let result = windows::confirm(&window, title, &description, accept_label, dark);
            #[cfg(target_os = "linux")]
            let result =
                linux::message_dialog(&window, title, &description, Some(accept_label), dark);
            let _ = send.try_send(result);
        })
        .map_err(|_| "Could not show the native confirmation.")?;
    receive
        .recv()
        .await
        .ok_or("The native confirmation closed unexpectedly.")?
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum EditorReply {
    Saved(Edited),
    #[cfg(target_os = "macos")]
    Invalid {
        validation: String,
    },
    #[cfg(target_os = "macos")]
    Prompt {
        prompt: Prompt,
    },
}

#[cfg(target_os = "macos")]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    title: &'static str,
    accept: &'static str,
    version: &'static str,
    versions: Vec<&'static str>,
    name: String,
    numbers: [String; 3],
    locked_version: bool,
    revision: String,
}

#[cfg(any(target_os = "macos", test))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Submission {
    revision: String,
    name: String,
    version: String,
    numbers: [String; 3],
}

#[cfg(any(target_os = "macos", test))]
fn revision(profile: Option<&Profile>) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let bytes = serde_json::to_vec(&profile).map_err(|_| "Could not read profile settings.")?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

#[cfg(any(target_os = "macos", test))]
fn require_current(original: Option<&Profile>, input: &Submission) -> Result<(), String> {
    if input.revision != revision(original)? {
        return Err("Settings changed while editing. Reload and try again.".into());
    }
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
fn submitted(form: &Form, input: Submission) -> Result<ProfileAction, String> {
    let version = VanillaVersion::ALL
        .into_iter()
        .find(|v| v.id() == input.version)
        .ok_or("Choose a supported Minecraft version.")?;
    if form.initial.imported_pack.is_some() && version != form.initial.version {
        return Err("Imported packs keep their Minecraft version.".into());
    }
    form.submit(input.name, version, input.numbers)
}

#[cfg(not(any(target_os = "macos", test)))]
pub type Submission = ();

#[tauri::command]
pub async fn edit_profile_dialog(
    window: WebviewWindow,
    root: State<'_, Library>,
    mode: Mode,
    profile_id: Option<Uuid>,
    submission: Option<Submission>,
) -> Result<Option<EditorReply>, String> {
    if window.label() != "main" {
        return Err("Main window required.".into());
    }
    let path = root.0.clone();
    let source = path.clone();
    let original = tauri::async_runtime::spawn_blocking(move || match profile_id {
        None => Ok(None),
        Some(id) => carbon_profiles::list(&source)?
            .into_iter()
            .find(|p| p.id == id)
            .map(Some)
            .ok_or_else(|| "This instance is unavailable. Reload your library.".to_owned()),
    })
    .await
    .map_err(|_| "Could not open instance settings.")??;
    let form = Form::new(mode, original.as_ref())?;
    #[cfg(target_os = "macos")]
    let action = {
        let Some(input) = submission else {
            return Ok(Some(EditorReply::Prompt {
                prompt: Prompt {
                    title: mode.title(),
                    accept: mode.accept(),
                    version: form.initial.version.id(),
                    versions: VanillaVersion::ALL.into_iter().map(|v| v.id()).collect(),
                    name: form.initial.name.clone(),
                    numbers: form.numbers(),
                    locked_version: form.initial.imported_pack.is_some(),
                    revision: revision(original.as_ref())?,
                },
            }));
        };
        require_current(original.as_ref(), &input)?;
        match submitted(&form, input) {
            Ok(action) => action,
            Err(validation) => return Ok(Some(EditorReply::Invalid { validation })),
        }
    };
    #[cfg(not(target_os = "macos"))]
    let action = {
        if submission.is_some() {
            return Err("Use the native instance editor.".into());
        }
        let dark = dark_theme(&window);
        let owner = window.clone();
        let (send, mut receive) = tauri::async_runtime::channel(1);
        window
            .run_on_main_thread(move || {
                #[cfg(windows)]
                let value = windows::show(&owner, &form, dark);
                #[cfg(target_os = "linux")]
                let value = linux::show(&owner, &form, dark);
                let _ = send.try_send(value);
            })
            .map_err(|_| "Could not display the native instance editor.")?;
        let Some(action) = receive
            .recv()
            .await
            .ok_or("The instance editor closed unexpectedly.")??
        else {
            return Ok(None);
        };
        action
    };
    tauri::async_runtime::spawn_blocking(move || {
        let profiles = carbon_profiles::change_if_current(&path, action, original.as_ref())?;
        let selected_id = match mode {
            Mode::Edit => profile_id.ok_or("The edited instance is unavailable.")?,
            _ => {
                profiles
                    .last()
                    .ok_or("Reload the saved instance library.")?
                    .id
            }
        };
        Ok(Some(EditorReply::Saved(Edited {
            profiles,
            selected_id,
        })))
    })
    .await
    .map_err(|_| "The save was interrupted. Reload the library.")?
}

// Use the existing native picker dependency for parented AppKit sheets.
#[cfg(target_os = "macos")]
pub async fn notice(
    owner: WebviewWindow,
    title: &'static str,
    description: String,
) -> Result<(), String> {
    rfd::AsyncMessageDialog::new()
        .set_parent(&owner)
        .set_title(title)
        .set_description(description)
        .show()
        .await;
    Ok(())
}

#[cfg(target_os = "macos")]
pub async fn confirm(
    owner: WebviewWindow,
    title: &'static str,
    description: String,
    accept_label: &'static str,
) -> Result<bool, String> {
    let answer = rfd::AsyncMessageDialog::new()
        .set_parent(&owner)
        .set_title(title)
        .set_description(description)
        .set_buttons(rfd::MessageButtons::OkCancelCustom(
            accept_label.into(),
            "Cancel".into(),
        ))
        .show()
        .await;
    Ok(matches!(answer, rfd::MessageDialogResult::Custom(label) if label == accept_label))
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub async fn notice(_: WebviewWindow, _: &'static str, _: String) -> Result<(), String> {
    Err("Native dialogs are unavailable on this platform.".into())
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub async fn confirm(
    _: WebviewWindow,
    _: &'static str,
    _: String,
    _: &'static str,
) -> Result<bool, String> {
    Err("Native dialogs are unavailable on this platform.".into())
}

#[cfg(test)]
mod editor_tests {
    use super::*;
    #[test]
    fn revision_changes_block_form_submission() {
        let form = Form::new(Mode::Create, None).unwrap();
        let draft = || Submission {
            revision: revision(None).unwrap(),
            name: "Offline test".into(),
            version: form.initial.version.id().into(),
            numbers: form.numbers(),
        };
        assert!(require_current(None, &draft()).is_ok());
        assert!(submitted(&form, draft()).is_ok());
        assert!(require_current(Some(&form.initial), &draft()).is_err());
        let mut bad = draft();
        bad.version = "not supported".into();
        assert!(submitted(&form, bad).is_err());
    }
}
