/* SPDX-License-Identifier: MPL-2.0 */
mod account;
mod folders;
mod home_targets;
mod migration;
mod scenery;
mod support_preview;
#[cfg(feature = "dev-catalog-review")]
mod version_review;
pub(crate) use folders::FoldersSnapshot;
pub(crate) use migration::MigrationDialog;
pub(crate) use scenery::ScenePicker;
mod icon;

use super::theme::{Partition, compact_action, label};
use super::{Launcher, account_panel::AccountPanel};
use crate::library_folders::FolderRequest;
use crate::view::DetailAction;
use accesskit::Role;
use account::AccountDialog;
use carbon_pack::PackReview;
use carbon_profiles::{LibraryMode, Profile, ProfileAction, ServerAddress, VanillaVersion};
use folders::{FolderDialog, StageCancel};
use gpui::{
    AnyWindowHandle, Bounds, Context, Entity, FocusHandle, TitlebarOptions, WeakEntity, Window,
    WindowBounds, WindowDecorations, WindowOptions, actions, div, prelude::*, px, size,
};
use gpui_component::{
    Root, Sizable, StyledExt,
    input::{Input, InputEvent, InputState},
};
use home_targets::HomeTargets;
use std::{cell::Cell, path::PathBuf, rc::Rc};
use targets::TargetDialog;
use uuid::Uuid;

mod targets;

actions!(popup, [Close, Save]);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Create,
    Edit,
    Clone,
}

pub(super) fn home_picker(launcher: &Launcher) -> Kind {
    Kind::HomeTargets(home_targets::HomeSnapshot::read(launcher))
}

/// The ranked commands that did not fit inline. The same list is shown in the
/// parent's inline row; opening this window reveals the overflow.
pub(crate) struct ActionsDialog {
    /// The inline command that opened this popup; it regains focus on close.
    pub(super) opener: &'static str,
    pub(super) actions: Vec<DetailAction>,
}

impl ActionsDialog {
    pub(super) fn new(opener: &'static str, actions: Vec<DetailAction>) -> Self {
        Self { opener, actions }
    }
}

pub(crate) enum Kind {
    Profile(Mode, Option<Profile>),
    Icon(Profile),
    Server(Profile),
    Targets(Uuid, carbon_profiles::InstanceTargets),
    HomeTargets(home_targets::HomeSnapshot),
    Scenery(ScenePicker),
    ImportPack(PathBuf, PackReview),
    Migration(Box<MigrationDialog>),
    Account(Entity<AccountPanel>),
    Settings(LibraryMode),
    Folders(FoldersSnapshot, FolderRequest),
    Actions(ActionsDialog),
    SupportPreview(carbon_diagnostics::DiagnosticsSnapshot),
    #[cfg(feature = "dev-catalog-review")]
    CatalogVersion(Box<version_review::Request>),
    CloseGuard,
}

struct Form {
    scroll: gpui::ScrollHandle,
    mode: Mode,
    original: Option<Profile>,
    name: Entity<InputState>,
    memory: Entity<InputState>,
    width: Entity<InputState>,
    height: Entity<InputState>,
    version: VanillaVersion,
}

struct ServerForm {
    original: Profile,
    input: Entity<InputState>,
}

struct Popup {
    accessibility: super::accessibility::Accessibility,
    parent: AnyWindowHandle,
    owner: WeakEntity<Launcher>,
    root_path: PathBuf,
    palette: super::theme::Palette,
    focus: FocusHandle,
    validation_focus: FocusHandle,
    validation_scroll: gpui::ScrollHandle,
    validation_return_focus: Option<FocusHandle>,
    icon: Option<icon::Picker>,
    form: Option<Form>,
    server: Option<ServerForm>,
    targets: Option<TargetDialog>,
    home: Option<HomeTargets>,
    scene: Option<ScenePicker>,
    pack: Option<(PathBuf, PackReview)>,
    migration: Option<MigrationDialog>,
    migration_scroll: gpui::ScrollHandle,
    settings: Option<LibraryMode>,
    folders: Option<FolderDialog>,
    actions: Option<ActionsDialog>,
    support_preview: Option<support_preview::Dialog>,
    #[cfg(feature = "dev-catalog-review")]
    version_review: Option<version_review::Dialog>,
    notice: Option<&'static str>,
    close_guard: bool,
    stop_requested: bool,
    account: Option<AccountDialog>,
    importing: bool,
    error: Option<String>,
    native_owner: Option<isize>,
}

fn title(kind: &Kind) -> &'static str {
    match kind {
        Kind::Profile(Mode::Create, _) => "New vanilla instance",
        Kind::Profile(Mode::Edit, _) => "Edit instance",
        Kind::Profile(Mode::Clone, _) => "Clone instance",
        Kind::Server(_) => "Edit server address",
        Kind::Targets(..) => "Launch targets",
        Kind::HomeTargets(_) => "Quick switcher",
        Kind::Scenery(_) => "Home scenery",
        Kind::ImportPack(..) => "Import modpack",
        Kind::Migration(_) => "Import instance",
        Kind::Icon(_) => "Choose instance icon",
        Kind::Account(_) => "Minecraft account",
        Kind::Settings(_) => "App settings",
        Kind::Folders(..) => "Library folders",
        Kind::Actions(_) => "More actions",
        Kind::SupportPreview(_) => "Support bundle preview",
        #[cfg(feature = "dev-catalog-review")]
        Kind::CatalogVersion(_) => "Sample version details",
        Kind::CloseGuard => "Protected sample is running",
    }
}

/// A clone draft starts one profile-name limit away from the source name.
fn clone_draft_name(name: &str) -> String {
    format!(
        "{} copy",
        name.chars().take(75).collect::<String>().trim_end()
    )
}

fn parse_whole_number(input: &str, field: &str) -> Result<u32, String> {
    input
        .trim()
        .parse::<u32>()
        .map_err(|_| format!("{field} needs a whole number."))
}

/// Build the library action for a profile draft. Clone uses only the name and
/// source identity; the hidden numeric fields stay out of that action.
fn draft_action(
    mode: Mode,
    original: Option<&Profile>,
    name: String,
    memory: &str,
    width: &str,
    height: &str,
    version: VanillaVersion,
) -> Result<ProfileAction, String> {
    if mode == Mode::Clone {
        return Ok(ProfileAction::Clone {
            id: original.expect("clone source").id,
            name,
        });
    }
    let memory_mib = parse_whole_number(memory, "Maximum memory")?;
    let window_width = parse_whole_number(width, "Window width")?;
    let window_height = parse_whole_number(height, "Window height")?;
    Ok(match mode {
        Mode::Edit => ProfileAction::Edit(Profile {
            id: original.expect("edit source").id,
            icon_id: original.and_then(|profile| profile.icon_id.clone()),
            imported_pack: original.and_then(|profile| profile.imported_pack.clone()),
            server_address: original.and_then(|profile| profile.server_address.clone()),
            name,
            version,
            memory_mib,
            window_width,
            window_height,
        }),
        _ => ProfileAction::Create {
            name,
            version,
            memory_mib,
            window_width,
            window_height,
        },
    })
}

/// Name the operation that failed while keeping the underlying reason intact.
fn validation_reason(error: &str, pack: bool, settings: bool, server_or_targets: bool) -> String {
    if pack {
        format!("Could not import this pack. {error}")
    } else if settings {
        format!("Could not save the library mode. {error}")
    } else if server_or_targets {
        error.to_owned()
    } else {
        format!("Could not save this instance. {error}")
    }
}

/// The shared band owns popup errors and dialog-level folder validation.
fn combined_validation(primary: Option<String>, folder: Option<String>) -> Option<String> {
    match (primary, folder) {
        (Some(primary), Some(folder)) => Some(format!("{primary} {folder}")),
        (primary, folder) => primary.or(folder),
    }
}

/// Keyboard scrolling for the validation band. Scroll offsets are negative downwards.
fn validation_scroll_target(key: &str, offset: f32, max: f32, page: f32) -> Option<f32> {
    const LINE: f32 = 24.;
    let max = max.max(0.);
    if max == 0. {
        return None;
    }
    let offset = offset.clamp(-max, 0.);
    let page = page.max(LINE);
    match key {
        "up" => Some((offset + LINE).min(0.)),
        "down" => Some((offset - LINE).max(-max)),
        "pageup" => Some((offset + page).min(0.)),
        "pagedown" => Some((offset - page).max(-max)),
        "home" => Some(0.),
        "end" => Some(-max),
        _ => None,
    }
}

/// What keyboard focus should do when the validation band's visibility changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ValidationFocus {
    /// Leave focus where it is.
    Keep,
    /// Remember the current focus as the place to return to.
    Remember,
    /// The band disappeared while focused: return focus to the remembered control.
    Restore,
}

fn validation_focus_transition(band_visible: bool, band_focused: bool) -> ValidationFocus {
    match (band_visible, band_focused) {
        (true, true) => ValidationFocus::Keep,
        (false, true) => ValidationFocus::Restore,
        _ => ValidationFocus::Remember,
    }
}

pub(crate) fn open(
    launcher: &mut Launcher,
    kind: Kind,
    window: &mut Window,
    cx: &mut Context<Launcher>,
) {
    let label = title(&kind);
    let parent = window.window_handle();
    let owner = cx.weak_entity();
    let restore_focus = window.focused(cx);
    let root_path = launcher.root.path.clone();
    let palette = super::theme::Palette::read(launcher.preference, window.appearance());
    let parent_hwnd = native_handle(window);
    let attached = Rc::new(Cell::new(false));
    let result = attached.clone();
    let width = px(480.);
    let (height, minimum_height) = match &kind {
        Kind::Icon(_) => (466., 330.),
        Kind::Profile(..) => (417., 340.),
        Kind::Server(..) => (262., 220.),
        Kind::Targets(..) => (460., 300.),
        Kind::HomeTargets(_) => (432., 320.),
        Kind::Scenery(_) => (432., 296.),
        Kind::ImportPack(..) => (425., 340.),
        Kind::Migration(_) => (680., 420.),
        Kind::Account(_) => (470., 360.),
        Kind::Settings(_) => (470., 330.),
        Kind::Folders(..) => (520., 430.),
        Kind::Actions(_) => (420., 260.),
        Kind::SupportPreview(_) => (520., 330.),
        #[cfg(feature = "dev-catalog-review")]
        Kind::CatalogVersion(_) => (520., 330.),
        Kind::CloseGuard => (360., 186.),
    };
    let bounds = Bounds::centered_at(window.bounds().center(), size(width, px(height)));
    let outcome = cx.open_window(
        WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(label.into()),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(330.), px(minimum_height))),
            #[cfg(target_os = "linux")]
            kind: gpui::WindowKind::Floating,
            window_decorations: Some(WindowDecorations::Server),
            app_id: Some("dev.carbonmine.gpui".into()),
            is_minimizable: false,
            show: !cfg!(windows),
            focus: !cfg!(windows),
            ..Default::default()
        },
        move |window, cx| {
            set_app_icon(window);
            super::shell::apply_frame(window, palette.dark);
            let native_owner = attach(parent_hwnd, window);
            attached.set(native_owner.is_ok());
            if native_owner.is_err() {
                window.remove_window();
            }
            let popup = cx.new(|cx| {
                Popup::new(
                    kind,
                    parent,
                    owner,
                    root_path,
                    palette,
                    native_owner.ok().flatten(),
                    restore_focus,
                    window,
                    cx,
                )
            });
            let weak = popup.downgrade();
            window.on_window_should_close(cx, move |_, cx| {
                weak.upgrade().is_none_or(|popup| !popup.read(cx).importing)
            });
            let root = cx.new(|cx| Root::new(popup, window, cx));
            #[cfg(windows)]
            if attached.get() {
                window.activate_window();
            }
            root
        },
    );
    match outcome {
        Ok(popup) if result.get() => {
            launcher.popup = Some(popup.into());
        }
        _ => {
            launcher.message =
                "Could not open an owned native window. Retry from the library.".into();
        }
    }
    cx.notify();
}

impl Popup {
    #[allow(clippy::too_many_arguments)]
    fn new(
        kind: Kind,
        parent: AnyWindowHandle,
        owner: WeakEntity<Launcher>,
        root_path: PathBuf,
        palette: super::theme::Palette,
        native_owner: Option<isize>,
        restore_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let accessibility =
            super::accessibility::Accessibility::new(window, cx, title(&kind).into());
        let focus = cx.focus_handle();
        let validation_focus = cx.focus_handle().tab_stop(true);
        let mut icon = None;
        let mut server = None;
        let mut targets = None;
        let mut home = None;
        let mut scene = None;
        let mut settings = None;
        let mut folders = None;
        let mut actions = None;
        let mut support_preview = None;
        #[cfg(feature = "dev-catalog-review")]
        let mut version_review = None;
        let mut migration = None;
        let mut close_guard = false;
        let (form, pack, notice, account) = match kind {
            Kind::Icon(profile) => {
                icon = Some(icon::Picker::new(&profile, window, cx));
                (None, None, None, None)
            }
            Kind::Profile(mode, original) => {
                let name = original
                    .as_ref()
                    .map(|profile| {
                        if mode == Mode::Clone {
                            clone_draft_name(&profile.name)
                        } else {
                            profile.name.clone()
                        }
                    })
                    .unwrap_or_default();
                let memory = original.as_ref().map_or(2048, |p| p.memory_mib);
                let width = original.as_ref().map_or(1280, |p| p.window_width);
                let height = original.as_ref().map_or(720, |p| p.window_height);
                let version = original
                    .as_ref()
                    .map_or(VanillaVersion::Release26_3, |p| p.version);
                let name = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("Instance name")
                        .default_value(name)
                });
                let memory =
                    cx.new(|cx| InputState::new(window, cx).default_value(memory.to_string()));
                let width =
                    cx.new(|cx| InputState::new(window, cx).default_value(width.to_string()));
                let height =
                    cx.new(|cx| InputState::new(window, cx).default_value(height.to_string()));
                for input in [&name, &memory, &width, &height] {
                    cx.subscribe_in(input, window, |this, _, event: &InputEvent, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            this.commit(window, cx);
                        }
                    })
                    .detach();
                }
                name.update(cx, |input, cx| input.focus(window, cx));
                (
                    Some(Form {
                        scroll: gpui::ScrollHandle::new(),
                        mode,
                        original,
                        name,
                        memory,
                        width,
                        height,
                        version,
                    }),
                    None,
                    None,
                    None,
                )
            }
            Kind::Server(original) => {
                let address = original
                    .server_address
                    .as_ref()
                    .map_or("", ServerAddress::as_str);
                let input = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("Hostname or IP address")
                        .default_value(address.to_owned())
                });
                cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.commit(window, cx);
                    }
                })
                .detach();
                input.update(cx, |input, cx| input.focus(window, cx));
                server = Some(ServerForm { original, input });
                (None, None, None, None)
            }
            Kind::Scenery(current) => {
                focus.focus(window);
                scene = Some(current);
                (None, None, None, None)
            }
            Kind::Targets(id, snapshot) => {
                focus.focus(window);
                targets = Some(TargetDialog::new(id, snapshot, window, cx));
                (None, None, None, None)
            }
            Kind::HomeTargets(snapshot) => {
                home = Some(HomeTargets::new(snapshot, owner.upgrade(), window, cx));
                (None, None, None, None)
            }
            Kind::ImportPack(path, review) => {
                focus.focus(window);
                (None, Some((path, review)), None, None)
            }
            Kind::Migration(dialog) => {
                focus.focus(window);
                migration = Some(*dialog);
                (None, None, None, None)
            }
            Kind::Account(panel) => {
                focus.focus(window);
                (None, None, None, Some(AccountDialog::new(panel, cx)))
            }
            Kind::Settings(mode) => {
                focus.focus(window);
                settings = Some(mode);
                (None, None, None, None)
            }
            Kind::Folders(snapshot, request) => {
                let browse = matches!(request, FolderRequest::Manage(_));
                folders = Some(FolderDialog::new(
                    snapshot,
                    request,
                    owner.upgrade(),
                    window,
                    cx,
                ));
                if browse {
                    focus.focus(window);
                }
                (None, None, None, None)
            }
            Kind::Actions(dialog) => {
                focus.focus(window);
                actions = Some(dialog);
                (None, None, None, None)
            }
            Kind::SupportPreview(snapshot) => {
                focus.focus(window);
                support_preview = Some(support_preview::Dialog::new(snapshot, window, cx));
                (None, None, None, None)
            }
            #[cfg(feature = "dev-catalog-review")]
            Kind::CatalogVersion(request) => {
                version_review = Some(version_review::Dialog::new(
                    *request,
                    owner.upgrade(),
                    window,
                    cx,
                ));
                (None, None, None, None)
            }
            Kind::CloseGuard => {
                focus.focus(window);
                close_guard = true;
                (
                    None,
                    None,
                    Some(
                        "Carbon Desktop stays open while the protected sample runs. Stopping the sample closes it after its processes have drained.",
                    ),
                    None,
                )
            }
        };
        cx.on_release(move |this, cx| {
            let had_targets = this.targets.is_some();
            if let Some(account) = &this.account {
                account.panel.update(cx, AccountPanel::dialog_closed);
            }
            let _ = this.owner.update(cx, |launcher, cx| {
                if this.close_guard && !this.stop_requested {
                    launcher.keep_sample_open();
                }
                launcher.popup = None;
                #[cfg(feature = "dev-catalog-review")]
                if let Some(dialog) = &this.version_review {
                    dialog.restore_opener(launcher);
                }
                if had_targets {
                    launcher.refresh_targets(cx);
                    // The cached world projection copies target labels and the
                    // selected flag at scan time; refresh it with the saved state.
                    launcher.load_worlds(cx);
                }
                cx.notify();
            });
            let _ = this.parent.update(cx, |_, window, _| {
                if native_handle(window) == this.native_owner {
                    enable(this.native_owner);
                }
                window.activate_window();
                if let Some(focus) = &restore_focus {
                    focus.focus(window);
                }
            });
        })
        .detach();
        Self {
            accessibility,
            parent,
            owner,
            root_path,
            palette,
            focus,
            validation_focus,
            validation_scroll: gpui::ScrollHandle::new(),
            validation_return_focus: None,
            icon,
            form,
            server,
            targets,
            home,
            scene,
            pack,
            migration,
            migration_scroll: gpui::ScrollHandle::new(),
            settings,
            folders,
            actions,
            support_preview,
            #[cfg(feature = "dev-catalog-review")]
            version_review,
            notice,
            close_guard,
            stop_requested: false,
            account,
            importing: false,
            error: None,
            native_owner,
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Keep the dialog button and its accessibility binding in sync."
    )]
    fn control(
        &self,
        element: gpui_component::button::Button,
        id: impl Into<gpui::ElementId>,
        name: &str,
        role: Role,
        disabled: bool,
        selected: Option<bool>,
        cx: &Context<Self>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> super::accessibility::Semantic {
        let f = Rc::new(f);
        let click = f.clone();
        let button =
            element.on_click(cx.listener(move |this, _, window, cx| click(this, window, cx)));
        let weak = cx.weak_entity();
        self.accessibility.button(
            button,
            id.into(),
            name,
            role,
            disabled,
            selected,
            move |window, cx| {
                let _ = weak.update(cx, |this, cx| f(this, window, cx));
            },
        )
    }

    /// Commands that did not fit inline. Rows stay full width so a label is
    /// never truncated, and a disabled row keeps its reason.
    fn actions_content(
        &self,
        dialog: &ActionsDialog,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let p = self.palette;
        let mut content = div().id(dialog.opener).flex().flex_col().gap_3().w_full();
        for action in &dialog.actions {
            let treatment = if action.primary {
                Partition::Primary
            } else {
                Partition::Neutral
            };
            let disabled = action.is_disabled();
            let id = action.id;
            let owner = self.owner.clone();
            let parent = self.parent;
            let mut entry = div().flex().flex_col().gap_1().w_full().child(self.control(
                label(
                    compact_action(id, p, treatment, disabled, cx).w_full(),
                    action.label.clone(),
                    p,
                    treatment,
                    disabled,
                ),
                id,
                action.label.as_ref(),
                Role::Button,
                disabled,
                None,
                cx,
                move |_, window, cx| {
                    // Close the overflow first: its release clears the parent's
                    // popup and restores focus to the opener before the command
                    // runs, so a command that opens another popup is not erased.
                    window.remove_window();
                    let owner = owner.clone();
                    let _ = parent.update(cx, |_, window, _cx| {
                        window.on_next_frame(move |window, cx| {
                            let _ = owner.update(cx, |launcher, cx| {
                                launcher.perform_detail_action(id, window, cx);
                            });
                        });
                    });
                },
            ));
            if let Some(reason) = &action.disabled_reason {
                entry = entry.child(self.accessibility.text(
                    div().text_sm().text_color(p.muted).child(reason.clone()),
                    format!("{id}-reason"),
                    reason.clone(),
                    Role::Label,
                ));
            }
            content = content.child(entry);
        }
        content
    }

    fn save_settings_mode(&mut self, mode: LibraryMode, cx: &mut Context<Self>) {
        // Calling this for the already-selected mode is deliberate: a read
        // error may have fallen back to Worlds, and an explicit click is the
        // repair action. A valid unchanged preference is a no-op in the store.
        match carbon_profiles::set_library_mode(&self.root_path, mode) {
            Ok(mode) => {
                self.settings = Some(mode);
                self.error = None;
                let _ = self
                    .owner
                    .update(cx, |launcher, cx| launcher.apply_library_mode(mode, cx));
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A Cancel activation queued before confirmation can arrive before
        // the disabled button is painted. Keep the import and its result visible.
        if self.importing {
            return;
        }
        #[cfg(feature = "dev-catalog-review")]
        if let Some(dialog) = &mut self.version_review {
            dialog.cancel();
        }
        // A cancelled folder stage returns to the folder list even when its
        // opener cannot take focus; only the list itself closes the dialog.
        match self.folders.as_mut().map(FolderDialog::cancel_stage) {
            Some(StageCancel::ReturnToBrowse { focus }) => {
                if let Some(target) = focus {
                    self.accessibility.focus_button_after_paint(target);
                }
                self.focus.focus(window);
                cx.notify();
                return;
            }
            Some(StageCancel::CloseDialog) | None => {}
        }
        // A cancelled target edit returns to the list even when its opener
        // cannot take focus; only the list itself closes the dialog.
        let opener = self.targets.as_ref().and_then(TargetDialog::opener);
        if self.targets.as_mut().is_some_and(TargetDialog::cancel_edit) {
            if let Some(opener) = opener {
                self.accessibility.focus_button_after_paint(opener);
            }
            self.refresh_targets(cx);
            self.focus.focus(window);
            cx.notify();
            return;
        }
        self.account_dismiss(window, cx);
    }

    fn has_preview(&self) -> bool {
        #[cfg(feature = "dev-catalog-review")]
        if self.version_review.is_some() {
            return true;
        }
        self.support_preview.is_some()
    }

    fn scroll_preview(&self, key: &str, window: &Window) -> bool {
        #[cfg(feature = "dev-catalog-review")]
        if let Some(review) = &self.version_review {
            return review.scroll_by_key(key, &self.focus, window);
        }
        self.support_preview
            .as_ref()
            .is_some_and(|preview| preview.scroll_by_key(key, &self.focus, window))
    }

    fn preview_content(&self, body: gpui::Stateful<gpui::Div>) -> gpui::AnyElement {
        #[cfg(feature = "dev-catalog-review")]
        if let Some(review) = &self.version_review {
            return review.content(body, &self.accessibility, self.palette);
        }
        if let Some(preview) = &self.support_preview {
            preview.content(body, &self.accessibility, self.palette)
        } else {
            body.into_any_element()
        }
    }

    fn scroll_validation(&mut self, key: &str, cx: &mut Context<Self>) {
        let max = f32::from(self.validation_scroll.max_offset().height);
        let page = f32::from(self.validation_scroll.bounds().size.height);
        let offset = f32::from(self.validation_scroll.offset().y);
        let Some(target) = validation_scroll_target(key, offset, max, page) else {
            return;
        };
        self.validation_scroll
            .set_offset(gpui::point(px(0.), px(target)));
        cx.stop_propagation();
        cx.notify();
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(form) = &self.server {
            let result = ServerAddress::parse_optional(form.input.read(cx).value().as_str())
                .and_then(|address| {
                    carbon_profiles::set_server_address(
                        &self.root_path,
                        form.original.id,
                        form.original.server_address.as_ref(),
                        address,
                    )
                });
            match result {
                Ok(profile) => {
                    self.server = None;
                    let _ = self.owner.update(cx, |launcher, cx| {
                        launcher.server_saved(profile, cx);
                    });
                    window.remove_window();
                }
                Err(error) => {
                    self.error = Some(error);
                    cx.notify();
                }
            }
            return;
        }
        let Some(form) = &self.form else {
            return;
        };
        let name = form.name.read(cx).value().to_string();
        let memory = form.memory.read(cx).value().to_string();
        let width = form.width.read(cx).value().to_string();
        let height = form.height.read(cx).value().to_string();
        let action = draft_action(
            form.mode,
            form.original.as_ref(),
            name,
            &memory,
            &width,
            &height,
            form.version,
        );
        let result = action.and_then(|action| {
            carbon_profiles::change_if_current(&self.root_path, action, form.original.as_ref())
        });
        match result {
            Ok(profiles) => {
                let selected = match form.mode {
                    Mode::Edit => form.original.as_ref(),
                    _ => profiles.last(),
                }
                .map(|profile| profile.id);
                if let Some(id) = selected {
                    let _ = self.owner.update(cx, move |launcher, cx| {
                        launcher.set_profiles(profiles, id, cx)
                    });
                    window.remove_window();
                }
            }
            Err(error) => {
                self.error = Some(error);
                self.accessibility.reveal_focused_control();
                cx.notify();
            }
        }
    }
    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.importing {
            return;
        }
        let Some((source, review)) = &self.pack else {
            return;
        };
        self.importing = true;
        self.error = None;
        let root = self.root_path.clone();
        let source = source.clone();
        let digest = review.sha256.clone();
        let import_id = review.import_id;
        let _ = self.owner.update(cx, |launcher, cx| {
            launcher.picker_open = true;
            cx.notify();
        });
        let work = cx.background_executor().spawn(async move {
            carbon_pack::import_reviewed(&root, &source, &digest, import_id)
                .map(|profile| (profile, carbon_profiles::list(&root)))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.importing = false;
                let _ = this.owner.update(cx, |launcher, cx| {
                    launcher.picker_open = false;
                    cx.notify();
                });
                match result {
                    Ok((profile, profiles)) => {
                        let _ = this.owner.update(cx, |launcher, cx| {
                            launcher.pack_imported(profile, profiles, cx);
                            cx.notify();
                        });
                        let _ = this.parent.update(cx, |_, parent, cx| {
                            let _ = this.owner.update(cx, |launcher, cx| {
                                launcher
                                    .search
                                    .update(cx, |input, cx| input.set_value("", parent, cx));
                                launcher.focus_detail(parent);
                            });
                        });
                        window.remove_window();
                    }
                    Err(error) => {
                        this.error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for Popup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(feature = "dev-catalog-review")]
        if let Some(dialog) = &mut self.version_review {
            dialog.check_ready(&self.owner, cx);
        }
        let p = self.palette;
        let body = div()
            .flex()
            .flex_col()
            .size_full()
            .bg(self.palette.surface)
            .text_color(self.palette.ink())
            .track_focus(&self.focus)
            .key_context("CarbonPopup")
            .when(self.has_preview(), |body| {
                // The popup keeps its initial focus while the read-only document loads.
                body.on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                    if this.scroll_preview(&event.keystroke.key, window) {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
            })
            .on_action(cx.listener(|this, _: &Close, window, cx| {
                if !this.importing {
                    this.dismiss(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Save, window, cx| {
                if this.icon.is_some() {
                    this.save_icon(window, cx);
                } else if this.form.is_some() || this.server.is_some() {
                    this.commit(window, cx);
                } else if this.targets.as_ref().is_some_and(TargetDialog::editing) {
                    this.save_target(window, cx);
                } else if this.folders.is_some() {
                    this.submit_folder_name(window, cx);
                } else if this.notice.is_some() {
                    window.remove_window();
                } else {
                    cx.propagate();
                }
            }));
        let row = |label: &'static str, input: &Entity<InputState>| {
            let field = self.accessibility.input(
                Input::new(input).small().bordered(true),
                label,
                Role::TextInput,
                input,
                false,
                cx,
            );
            let field = match &self.form {
                Some(form) => field.within_scroller(&form.scroll),
                None => field,
            };
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_sm().child(label))
                .child(field)
        };
        let mut content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .id("popup-content")
            .when_some(self.icon.as_ref(), |content, picker| {
                content.track_scroll(&picker.scroll)
            })
            .when_some(self.home.as_ref(), |content, home| {
                content.track_scroll(&home.scroll)
            })
            .when(self.migration.is_some(), |content| {
                content.track_scroll(&self.migration_scroll)
            })
            .overflow_y_scroll()
            .p_5()
            .gap_3();
        if let Some(form) = &self.form {
            content = content
                .track_scroll(&form.scroll)
                .child(row("Instance name", &form.name));
            if form.mode == Mode::Clone {
                let scope = "The copy starts with these instance preferences. Saved worlds and other game files stay in the original instance.";
                content = content.child(self.accessibility.text(
                    div().text_sm().child(scope),
                    "clone-data-scope",
                    scope,
                    Role::Label,
                ));
                if form
                    .original
                    .as_ref()
                    .is_some_and(|profile| profile.server_address.is_some())
                {
                    let copy = "The copy starts without a server address.";
                    content = content.child(self.accessibility.text(
                        copy,
                        "clone-server",
                        copy,
                        Role::Label,
                    ));
                }
            } else {
                content = content
                    .child(self.accessibility.text(
                        "Minecraft version",
                        "version-heading",
                        "Minecraft version",
                        Role::Heading,
                    ))
                    .when(
                        form.original
                            .as_ref()
                            .is_some_and(|profile| profile.imported_pack.is_some()),
                        |content| {
                            let version = format!("{} · Fixed by the pack", form.version.id());
                            content.child(self.accessibility.text(
                                div().text_color(p.muted).child(version.clone()),
                                "pack-fixed-version",
                                version,
                                Role::Label,
                            ))
                        },
                    )
                    .when(
                        form.original
                            .as_ref()
                            .is_none_or(|profile| profile.imported_pack.is_none()),
                        |content| {
                            content.child(div().flex().flex_wrap().gap_2().children(
                                VanillaVersion::ALL.map(|version| {
                                    let treatment = if version == form.version {
                                        Partition::Selected
                                    } else {
                                        Partition::Neutral
                                    };
                                    let option = label(
                                        compact_action(version.id(), p, treatment, false, cx),
                                        version.id(),
                                        p,
                                        treatment,
                                        false,
                                    );
                                    self.control(
                                        option,
                                        version.id(),
                                        version.id(),
                                        Role::RadioButton,
                                        false,
                                        Some(version == form.version),
                                        cx,
                                        move |this, _, cx| {
                                            if let Some(form) = &mut this.form {
                                                form.version = version;
                                            }
                                            cx.notify();
                                        },
                                    )
                                    .within_scroller(&form.scroll)
                                }),
                            ))
                        },
                    )
                    .child(row("Maximum memory (MiB)", &form.memory))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_3()
                            .child(row("Window width", &form.width).flex_1().min_w(px(124.)))
                            .child(row("Window height", &form.height).flex_1().min_w(px(124.))),
                    );
            }
        } else if let Some(server) = &self.server {
            content =
                content
                    .child(row("Server address", &server.input))
                    .child(self.accessibility.text(
                    div().text_sm().text_color(p.muted).child(
                        "Example: play.example.org:25565. Clear the field to remove the binding.",
                    ),
                    "server-help",
                    "Example: play.example.org:25565. Clear the field to remove the binding.",
                    Role::Label,
                ));
        } else if let Some((_, review)) = &self.pack {
            let consequence = "Import copies these overrides into a separate local instance.";
            content =
                content
                    .child(self.accessibility.text(
                        div().text_lg().font_semibold().child(review.name.clone()),
                        "pack-title",
                        review.name.clone(),
                        Role::Heading,
                    ))
                    .children(review.description.lines().skip(1).enumerate().map(
                        |(position, line)| {
                            self.accessibility.text(
                                div().child(line.to_owned()),
                                format!("pack-detail-{position}"),
                                line,
                                Role::Label,
                            )
                        },
                    ))
                    .child(self.accessibility.text(
                        div().text_color(p.muted).child(consequence),
                        "pack-import-consequence",
                        consequence,
                        Role::Label,
                    ));
        }
        if let Some(dialog) = &self.migration {
            content = content.child(migration::content(self, dialog, cx));
        }
        if let Some(targets) = &self.targets {
            content = content.child(self.target_content(targets, cx));
        }
        if let Some(home) = &self.home {
            content = content.child(self.home_target_content(home, cx));
        }
        if let Some(account) = &self.account {
            content = content.child(self.account_content(account, cx));
        }
        if let Some(draft) = &self.icon {
            content = content.child(self.icon_content(draft, cx));
        }
        if let Some(message) = self.notice {
            content = content.child(self.accessibility.text(
                div().child(message),
                "notice-message",
                message,
                Role::Alert,
            ));
        }
        if let Some(scene) = &self.scene {
            content = content.child(self.scene_choices(scene, cx));
        }
        if let Some(mode) = self.settings {
            let scope = "Choose how the library starts. This changes presentation only; profiles, worlds, settings, IDs and saves stay exactly as they are.";
            content = content
                .child(self.accessibility.text(
                    div().font_semibold().child("Library mode"),
                    "library-mode-heading",
                    "Library mode",
                    Role::Heading,
                ))
                .child(self.accessibility.text(
                    div().text_sm().text_color(p.muted).child(scope),
                    "library-mode-scope",
                    scope,
                    Role::Label,
                ));
            for candidate in LibraryMode::ALL {
                let selected = candidate == mode;
                let (id, name, description) = match candidate {
                    LibraryMode::Worlds => (
                        "library-mode-worlds",
                        "Worlds",
                        "Foreground named local worlds and recommend one on Home. Create, copy, delete and direct launch remain unavailable until those operations are qualified.",
                    ),
                    LibraryMode::Instances => (
                        "library-mode-instances",
                        "Instances",
                        "List and create instances, keep imported and server-bound instances, and manage worlds inside the selected instance.",
                    ),
                };
                let treatment = if selected {
                    Partition::Selected
                } else {
                    Partition::Neutral
                };
                let button = label(
                    compact_action(id, p, treatment, false, cx),
                    name,
                    p,
                    treatment,
                    false,
                );
                content = content.child(
                    self.control(
                        button,
                        id,
                        name,
                        Role::RadioButton,
                        false,
                        Some(selected),
                        cx,
                        move |this, _, cx| this.save_settings_mode(candidate, cx),
                    )
                    .with_description(description),
                );
                content = content.child(self.accessibility.text(
                    div().text_sm().text_color(p.muted).child(description),
                    format!("{id}-description"),
                    description,
                    Role::Label,
                ));
            }
        }
        if let Some(dialog) = &self.folders {
            content = content.child(self.folder_content(dialog, cx));
        }
        if let Some(dialog) = &self.actions {
            content = content.child(self.actions_content(dialog, cx));
        }
        // Folders reports through its own dialog channel. Surface it in the
        // shared band too, so a long folder error cannot be clipped below the
        // content scroller at the minimum dialog height.
        let folder_error = self
            .folders
            .as_ref()
            .and_then(FolderDialog::error)
            .map(str::to_owned);
        let mut validation = combined_validation(
            self.error.as_ref().map(|error| {
                if self.migration.is_some() {
                    format!("Could not import this instance. {error}")
                } else {
                    validation_reason(
                        error,
                        self.pack.is_some(),
                        self.settings.is_some(),
                        self.server.is_some() || self.targets.is_some(),
                    )
                }
            }),
            folder_error,
        );
        let band_visible = self.form.is_none() && validation.is_some();
        match validation_focus_transition(band_visible, self.validation_focus.is_focused(window)) {
            ValidationFocus::Keep => {}
            ValidationFocus::Remember => self.validation_return_focus = window.focused(cx),
            ValidationFocus::Restore => {
                // The band unmounted while focused; without this the window
                // would be left with no focused control.
                let target = self
                    .validation_return_focus
                    .take()
                    .unwrap_or_else(|| self.focus.clone());
                target.focus(window);
            }
        }
        // Keep form validation visible above the footer while the player
        // corrects a scrolled field. The non-focusable band carries the live
        // alert role; other dialogs use the focusable pinned band below.
        let form_validation = if self.form.is_some() {
            validation.take().map(|reason| {
                let band = div()
                    .id("form-validation")
                    .flex_none()
                    .max_h(gpui::relative(0.35))
                    .overflow_y_scroll()
                    .px_5()
                    .child(
                        div()
                            .bg(self.palette.layer)
                            .p_2()
                            .text_color(self.palette.warning)
                            .child(reason.clone()),
                    );
                self.accessibility
                    .text(band, "validation", reason, Role::Alert)
            })
        } else {
            None
        };
        // Non-form dialogs pin validation above the footer so it stays visible
        // at the minimum height.
        let validation_band = if self.form.is_none() {
            validation.take().map(|reason| {
                let band = div()
                    .id("validation-band")
                    .track_focus(&self.validation_focus)
                    .flex_none()
                    .max_h(gpui::relative(0.35))
                    .overflow_y_scroll()
                    .track_scroll(&self.validation_scroll)
                    .px_5()
                    .py_2()
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                        this.scroll_validation(&event.keystroke.key, cx);
                    }))
                    .child(
                        div()
                            .bg(self.palette.layer)
                            .p_2()
                            .text_color(self.palette.warning)
                            .child(reason.clone()),
                    );
                self.accessibility
                    .alert(band, "validation", reason, &self.validation_focus)
                    .with_focus_outline(self.palette.ink())
            })
        } else {
            None
        };
        if let Some(reason) = validation {
            content = content.child(
                self.accessibility.text(
                    div()
                        .bg(self.palette.layer)
                        .p_2()
                        .text_color(self.palette.warning)
                        .child(reason.clone()),
                    "validation",
                    reason,
                    Role::Alert,
                ),
            );
        }
        let (dismiss, treatment) = if self.notice.is_some() {
            ("OK", Partition::Primary)
        } else if let Some(account) = &self.account {
            let dismiss = if account.confirmation(cx).is_some() {
                "Keep account"
            } else if account.panel.read(cx).snapshot.cancellable {
                "Cancel"
            } else {
                "Close"
            };
            (dismiss, Partition::Neutral)
        } else if self.scene.is_some()
            || self.home.is_some()
            || self.settings.is_some()
            || self.folders.is_some()
            || self.actions.is_some()
            || self.has_preview()
            || self
                .targets
                .as_ref()
                .is_some_and(|targets| !targets.editing())
        {
            ("Close", Partition::Neutral)
        } else {
            ("Cancel", Partition::Neutral)
        };
        let migration_ready = self
            .migration
            .as_ref()
            .is_some_and(MigrationDialog::publishable);
        let mut bar = div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .px_5()
            .py_3()
            .bg(p.layer)
            .border_t_1()
            .border_color(self.palette.stroke);
        bar = if self.close_guard {
            bar.child(self.control(
                label(
                    compact_action("keep-open", p, Partition::Neutral, false, cx),
                    "Keep Carbon open",
                    p,
                    Partition::Neutral,
                    false,
                ),
                "keep-open",
                "Keep Carbon open",
                Role::Button,
                false,
                None,
                cx,
                Self::dismiss,
            ))
            .child(self.control(
                label(
                    compact_action("stop-sample-exit", p, Partition::Primary, false, cx),
                    "Stop sample and exit",
                    p,
                    Partition::Primary,
                    false,
                ),
                "stop-sample-exit",
                "Stop sample and exit",
                Role::Button,
                false,
                None,
                cx,
                |this, window, cx| {
                    this.stop_requested = true;
                    window.remove_window();
                    let _ = this
                        .owner
                        .update(cx, |launcher, cx| launcher.stop_sample_and_exit(cx));
                },
            ))
        } else if let Some(home) = &self.home {
            bar.child(self.home_close_control(home, cx))
        } else {
            bar.child(self.control(
                label(
                    compact_action("close", p, treatment, self.importing, cx),
                    dismiss,
                    p,
                    treatment,
                    self.importing,
                ),
                "close",
                dismiss,
                Role::Button,
                self.importing,
                None,
                cx,
                Self::dismiss,
            ))
        };
        let bar = bar
            .when(self.form.is_some() || self.server.is_some(), |bar| {
                let name = match self.form.as_ref().map(|form| form.mode) {
                    Some(Mode::Create) => "Create instance",
                    Some(Mode::Clone) => "Create copy",
                    _ => "Save changes",
                };
                bar.child(self.control(
                    label(
                        compact_action("save", p, Partition::Primary, false, cx),
                        name,
                        p,
                        Partition::Primary,
                        false,
                    ),
                    "save",
                    name,
                    Role::Button,
                    false,
                    None,
                    cx,
                    |this, window, cx| this.commit(window, cx),
                ))
            })
            .when(self.pack.is_some(), |bar| {
                let name = if self.importing {
                    "Importing…"
                } else {
                    "Import pack"
                };
                bar.child(self.control(
                    label(
                        compact_action("import", p, Partition::Primary, self.importing, cx),
                        name,
                        p,
                        Partition::Primary,
                        self.importing,
                    ),
                    "import",
                    name,
                    Role::Button,
                    self.importing,
                    None,
                    cx,
                    |this, window, cx| this.import(window, cx),
                ))
            })
            .when(self.migration.is_some(), |bar| {
                let disabled = self.importing || !migration_ready;
                let name = if self.importing {
                    "Importing…"
                } else {
                    "Import instance"
                };
                bar.child(self.control(
                    label(
                        compact_action("import-instance", p, Partition::Primary, disabled, cx),
                        name,
                        p,
                        Partition::Primary,
                        disabled,
                    ),
                    "import-instance",
                    name,
                    Role::Button,
                    disabled,
                    None,
                    cx,
                    migration::confirm,
                ))
            })
            .when(
                self.support_preview
                    .as_ref()
                    .is_some_and(|dialog| dialog.awaiting_replace()),
                |bar| {
                    bar.child(self.control(
                        label(
                            compact_action("cancel-replace", p, Partition::Neutral, false, cx),
                            "Cancel",
                            p,
                            Partition::Neutral,
                            false,
                        ),
                        "cancel-replace",
                        "Cancel",
                        Role::Button,
                        false,
                        None,
                        cx,
                        |this, _, cx| {
                            if let Some(dialog) = &mut this.support_preview {
                                dialog.cancel_replace(cx);
                            }
                        },
                    ))
                    .child(self.control(
                        label(
                            compact_action("replace-bundle", p, Partition::Primary, false, cx),
                            "Replace",
                            p,
                            Partition::Primary,
                            false,
                        ),
                        "replace-bundle",
                        "Replace",
                        Role::Button,
                        false,
                        None,
                        cx,
                        |this, window, cx| {
                            if let Some(dialog) = &mut this.support_preview {
                                dialog.confirm_replace(window, cx);
                            }
                        },
                    ))
                },
            )
            .when(
                self.support_preview
                    .as_ref()
                    .is_some_and(|dialog| dialog.offers_export()),
                |bar| {
                    bar.child(self.control(
                        label(
                            compact_action("export-bundle", p, Partition::Primary, false, cx),
                            "Export support bundle…",
                            p,
                            Partition::Primary,
                            false,
                        ),
                        "export-bundle",
                        "Export support bundle…",
                        Role::Button,
                        false,
                        None,
                        cx,
                        |this, window, cx| {
                            if let Some(dialog) = &mut this.support_preview {
                                dialog.start_export(window, cx);
                            }
                        },
                    ))
                },
            );
        let bar = if let Some(draft) = &self.icon {
            let disabled = !draft.draft.changed();
            bar.child(self.control(
                label(
                    compact_action("save-icon", p, Partition::Primary, disabled, cx),
                    "Save icon",
                    p,
                    Partition::Primary,
                    disabled,
                ),
                "save-icon",
                "Save icon",
                Role::Button,
                disabled,
                None,
                cx,
                |this, window, cx| this.save_icon(window, cx),
            ))
        } else if let Some(account) = &self.account {
            self.account_actions(account, bar, cx)
        } else if let Some(targets) = &self.targets {
            self.target_actions(targets, bar, cx)
        } else {
            bar
        };
        let content = self.preview_content(content);
        self.accessibility.frame(
            body.child(content)
                .children(validation_band)
                .children(form_validation)
                .child(bar),
            false,
        )
    }
}

#[cfg(target_os = "windows")]
fn native_handle(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(hwnd) => Some(hwnd.hwnd.get()),
        _ => None,
    }
}

#[cfg(not(target_os = "windows"))]
fn native_handle(_: &Window) -> Option<isize> {
    None
}

#[cfg(target_os = "windows")]
fn attach(parent: Option<isize>, child: &Window) -> Result<Option<isize>, ()> {
    let parent = parent.ok_or(())?;
    let child = native_handle(child).ok_or(())? as *mut core::ffi::c_void;
    // SAFETY: both handles came from live GPUI windows on the UI thread.
    unsafe {
        SetWindowLongPtrW(child, GWLP_HWNDPARENT, parent);
        if GetWindow(child, GW_OWNER) as isize != parent {
            return Err(());
        }
        EnableWindow(parent as _, 0);
    }
    Ok(Some(parent))
}

#[cfg(not(target_os = "windows"))]
fn attach(_: Option<isize>, _: &Window) -> Result<Option<isize>, ()> {
    Ok(None)
}

fn enable(parent: Option<isize>) {
    #[cfg(target_os = "windows")]
    if let Some(parent) = parent {
        // SAFETY: the popup releases its stored owner handle on the GPUI UI thread.
        unsafe {
            EnableWindow(parent as _, 1);
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = parent;
}

#[cfg(target_os = "windows")]
const GWLP_HWNDPARENT: i32 = -8;
#[cfg(target_os = "windows")]
const GW_OWNER: u32 = 4;
#[cfg(target_os = "windows")]
#[link(name = "user32")]
unsafe extern "system" {
    fn SetWindowLongPtrW(window: *mut core::ffi::c_void, index: i32, new: isize) -> isize;
    fn GetWindow(window: *mut core::ffi::c_void, command: u32) -> *mut core::ffi::c_void;
    fn EnableWindow(window: *mut core::ffi::c_void, enable: i32) -> i32;
    fn LoadImageW(
        module: *mut core::ffi::c_void,
        name: *const u16,
        typ: u32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> *mut core::ffi::c_void;
    fn SendMessageW(
        window: *mut core::ffi::c_void,
        message: u32,
        word: usize,
        long: isize,
    ) -> isize;
}

#[cfg(target_os = "windows")]
pub fn set_app_icon(window: &Window) {
    let Some(hwnd) = native_handle(window) else {
        return;
    };
    // SAFETY: the icon resource is embedded by build.rs and the handle is borrowed from the live window.
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        let name = 101usize as *const u16;
        for (kind, pixels) in [(0, 16), (1, 32)] {
            let icon = LoadImageW(module, name, 1, pixels, pixels, 0x8000);
            if !icon.is_null() {
                SendMessageW(hwnd as _, 0x80, kind, icon as isize);
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn set_app_icon(_: &Window) {}

#[cfg(target_os = "windows")]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut core::ffi::c_void;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const VERSION: VanillaVersion = VanillaVersion::Release26_3;

    fn profile(name: &str) -> Profile {
        Profile {
            icon_id: None,
            imported_pack: None,
            server_address: None,
            id: Uuid::new_v4(),
            name: name.to_owned(),
            version: VERSION,
            memory_mib: 2048,
            window_width: 1280,
            window_height: 720,
        }
    }

    fn create(root: &Path, name: &str) -> Profile {
        carbon_profiles::change_if_current(
            root,
            ProfileAction::Create {
                name: name.to_owned(),
                version: VERSION,
                memory_mib: 2048,
                window_width: 1280,
                window_height: 720,
            },
            None,
        )
        .expect("create a synthetic profile")
        .pop()
        .expect("created profile")
    }

    fn create_draft(
        memory: &str,
        width: &str,
        height: &str,
        name: &str,
    ) -> Result<ProfileAction, String> {
        draft_action(
            Mode::Create,
            None,
            name.to_owned(),
            memory,
            width,
            height,
            VERSION,
        )
    }

    #[test]
    fn malformed_setting_drafts_name_the_field_that_needs_a_whole_number() {
        assert_eq!(
            create_draft("", "1280", "720", "Draft").unwrap_err(),
            "Maximum memory needs a whole number."
        );
        assert_eq!(
            create_draft("2048.0", "1280", "720", "Draft").unwrap_err(),
            "Maximum memory needs a whole number."
        );
        assert_eq!(
            create_draft("4294967296", "1280", "720", "Draft").unwrap_err(),
            "Maximum memory needs a whole number."
        );
        assert_eq!(
            create_draft("2048", "12 80", "720", "Draft").unwrap_err(),
            "Window width needs a whole number."
        );
        assert_eq!(
            create_draft("2048", "1280", "-720", "Draft").unwrap_err(),
            "Window height needs a whole number."
        );
        // All three invalid fields report the first field in form order.
        assert_eq!(
            create_draft("", "nope", "nope", "Draft").unwrap_err(),
            "Maximum memory needs a whole number."
        );
        match create_draft(" 2048 ", " 1280 ", " 720 ", "Draft").expect("valid draft") {
            ProfileAction::Create {
                name,
                memory_mib,
                window_width,
                window_height,
                ..
            } => {
                assert_eq!(name, "Draft");
                assert_eq!(memory_mib, 2048);
                assert_eq!(window_width, 1280);
                assert_eq!(window_height, 720);
            }
            other => panic!("unexpected create action: {other:?}"),
        }
    }

    #[test]
    fn create_draft_bounds_match_the_library_contract() {
        let dir = tempfile::tempdir().expect("temp root");
        let long_name = "n".repeat(81);
        let longest_name = "n".repeat(80);
        let cases: [(&str, &str, &str, &str, bool, &str); 16] = [
            (
                "511",
                "1280",
                "720",
                "Too little memory",
                false,
                "512 to 16384 MiB",
            ),
            ("512", "1280", "720", "Minimum memory", true, ""),
            ("16384", "1280", "720", "Maximum memory", true, ""),
            (
                "16385",
                "1280",
                "720",
                "Too much memory",
                false,
                "512 to 16384 MiB",
            ),
            ("2048", "319", "720", "Narrow window", false, "320 to 7680"),
            ("2048", "320", "240", "Minimum window", true, ""),
            ("2048", "7681", "720", "Wide window", false, "320 to 7680"),
            ("2048", "7680", "720", "Maximum width", true, ""),
            (
                "2048",
                "1280",
                "239",
                "Short window",
                false,
                "height of 240 to 4320",
            ),
            ("2048", "1280", "4320", "Maximum height", true, ""),
            (
                "2048",
                "1280",
                "4321",
                "Tall window",
                false,
                "height of 240 to 4320",
            ),
            ("2048", "1280", "720", "", false, "1 to 80 characters"),
            ("2048", "1280", "720", "   ", false, "1 to 80 characters"),
            (
                "2048",
                "1280",
                "720",
                &long_name,
                false,
                "1 to 80 characters",
            ),
            ("2048", "1280", "720", &longest_name, true, ""),
            (
                "2048",
                "1280",
                "720",
                "bad\u{202e}name",
                false,
                "control or directional",
            ),
        ];
        let mut accepted = 0;
        for (memory, width, height, name, saved, reason) in cases {
            let draft = create_draft(memory, width, height, name);
            let result = draft
                .and_then(|action| carbon_profiles::change_if_current(dir.path(), action, None));
            if saved {
                assert!(
                    result.is_ok(),
                    "expected {memory}/{width}/{height}/{name:?} to save, got {result:?}"
                );
                accepted += 1;
            } else {
                let error = result.expect_err("an out-of-range draft must not save");
                assert!(error.contains(reason), "expected {reason:?} in {error:?}");
                assert_eq!(
                    carbon_profiles::list(dir.path()).expect("list").len(),
                    accepted,
                    "a rejected draft must not publish a profile"
                );
            }
        }
        assert_eq!(accepted, 6);
        let saved = carbon_profiles::list(dir.path()).expect("list");
        let tallest = saved
            .iter()
            .find(|profile| profile.name == "Maximum height")
            .expect("maximum height profile");
        assert_eq!(tallest.memory_mib, 2048);
        assert_eq!(tallest.window_width, 1280);
        assert_eq!(tallest.window_height, 4320);
    }

    #[test]
    fn clone_draft_name_stays_inside_the_profile_name_limit() {
        assert_eq!(
            clone_draft_name("Vanilla survival"),
            "Vanilla survival copy"
        );
        let name = clone_draft_name(&"n".repeat(200));
        assert_eq!(name.chars().count(), 80);
        assert!(name.ends_with("n copy"));
        assert_eq!(name.trim(), name);
        let padded = format!("{}   extra", "x".repeat(74));
        assert_eq!(
            clone_draft_name(&padded),
            format!("{} copy", "x".repeat(74))
        );
    }

    #[test]
    fn clone_draft_copies_preferences_but_not_the_destination() {
        let dir = tempfile::tempdir().expect("temp root");
        let source = create(dir.path(), "Vanilla survival");
        let address = ServerAddress::parse("play.example.org:25565").expect("server address");
        let source =
            carbon_profiles::set_server_address(dir.path(), source.id, None, Some(address.clone()))
                .expect("bind server")
                .profile;
        // Clone mode hides the numeric fields; their contents must not block it.
        let draft = draft_action(
            Mode::Clone,
            Some(&source),
            clone_draft_name(&source.name),
            "",
            "not a number",
            "",
            source.version,
        )
        .expect("clone draft ignores hidden settings");
        let profiles =
            carbon_profiles::change_if_current(dir.path(), draft, Some(&source)).expect("clone");
        assert_eq!(profiles.len(), 2);
        let copy = profiles.last().expect("clone");
        assert_eq!(copy.name, "Vanilla survival copy");
        assert_ne!(copy.id, source.id);
        assert_eq!(copy.version, source.version);
        assert_eq!(copy.memory_mib, 2048);
        assert_eq!(copy.window_width, 1280);
        assert_eq!(copy.window_height, 720);
        assert!(
            copy.server_address.is_none(),
            "a clone starts without the source destination"
        );
        let unchanged = carbon_profiles::list(dir.path()).expect("list");
        assert_eq!(unchanged[0].server_address, Some(address));
    }

    #[test]
    fn clone_draft_name_from_a_maximum_source_is_accepted_by_the_library() {
        let dir = tempfile::tempdir().expect("temp root");
        let source = create(dir.path(), &"n".repeat(80));
        let draft = draft_action(
            Mode::Clone,
            Some(&source),
            clone_draft_name(&source.name),
            "",
            "",
            "",
            source.version,
        )
        .expect("clone draft");
        let profiles =
            carbon_profiles::change_if_current(dir.path(), draft, Some(&source)).expect("clone");
        let copy = profiles.last().expect("clone");
        assert_eq!(copy.name.chars().count(), 80);
        assert!(copy.name.ends_with(" copy"));
    }

    #[test]
    fn stale_edit_and_destination_drafts_are_rejected_without_mutation() {
        let dir = tempfile::tempdir().expect("temp root");
        let opened = create(dir.path(), "Vanilla survival");
        let stale = opened.clone();
        let competing = draft_action(
            Mode::Edit,
            Some(&stale),
            "Renamed elsewhere".into(),
            "4096",
            "1600",
            "900",
            stale.version,
        )
        .expect("competing draft");
        carbon_profiles::change_if_current(dir.path(), competing, Some(&stale))
            .expect("first edit wins");

        let draft = draft_action(
            Mode::Edit,
            Some(&stale),
            "Stale rename".into(),
            "8192",
            "1920",
            "1080",
            stale.version,
        )
        .expect("stale draft");
        let error = carbon_profiles::change_if_current(dir.path(), draft, Some(&stale))
            .expect_err("a stale editor must not overwrite the newer profile");
        assert!(
            error.contains("changed in another window"),
            "unexpected error: {error}"
        );
        let reason = validation_reason(&error, false, false, false);
        assert!(reason.starts_with("Could not save this instance."));
        assert!(reason.ends_with(&error));
        let profiles = carbon_profiles::list(dir.path()).expect("list");
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].name, "Renamed elsewhere");
        assert_eq!(profiles[0].memory_mib, 4096);

        let address = ServerAddress::parse("play.example.org").expect("server address");
        carbon_profiles::set_server_address(dir.path(), opened.id, None, Some(address.clone()))
            .expect("bind server");
        let newer = ServerAddress::parse("other.example.org").expect("server address");
        let error =
            match carbon_profiles::set_server_address(dir.path(), opened.id, None, Some(newer)) {
                Ok(_) => panic!("a stale destination draft must be rejected"),
                Err(error) => error,
            };
        assert!(
            error.contains("changed in another window"),
            "unexpected error: {error}"
        );
        assert_eq!(validation_reason(&error, false, false, true), error);
        let saved = carbon_profiles::list(dir.path()).expect("list");
        assert_eq!(saved[0].server_address, Some(address));
    }

    #[test]
    fn destination_draft_accepts_one_host_with_an_optional_port() {
        assert_eq!(ServerAddress::parse_optional("   ").expect("clear"), None);
        assert_eq!(ServerAddress::parse_optional("").expect("clear"), None);
        let normalized = ServerAddress::parse_optional("  PLAY.Example.ORG  ")
            .expect("host")
            .expect("address");
        assert_eq!(normalized.as_str(), "play.example.org");
        let bracketed = ServerAddress::parse_optional("[::1]:25565")
            .expect("ipv6")
            .expect("address");
        assert_eq!(bracketed.as_str(), "[::1]:25565");
        assert_eq!(
            ServerAddress::parse_optional("play.example.org:1")
                .expect("port")
                .expect("address")
                .as_str(),
            "play.example.org:1"
        );
        assert_eq!(
            ServerAddress::parse_optional("play.example.org:65535")
                .expect("port")
                .expect("address")
                .as_str(),
            "play.example.org:65535"
        );
        let long_host = "a".repeat(261);
        for invalid in [
            "play.example.org:0",
            "play.example.org:65536",
            "play.example.org:http",
            "out of range host",
            long_host.as_str(),
        ] {
            let error = ServerAddress::parse_optional(invalid)
                .expect_err("an out-of-range destination must be rejected");
            assert!(
                error.contains("Enter a DNS name") && error.contains("1 to 65535"),
                "unexpected error: {error}"
            );
        }
    }

    #[test]
    fn validation_reason_names_the_operation_and_keeps_the_cause() {
        assert_eq!(
            validation_reason("boom", true, true, true),
            "Could not import this pack. boom"
        );
        assert_eq!(
            validation_reason("boom", false, true, true),
            "Could not save the library mode. boom"
        );
        assert_eq!(validation_reason("boom", false, false, true), "boom");
        assert_eq!(
            validation_reason("boom", false, false, false),
            "Could not save this instance. boom"
        );
        for reason in [
            validation_reason("boom", true, false, false),
            validation_reason("boom", false, true, false),
            validation_reason("boom", false, false, true),
            validation_reason("boom", false, false, false),
        ] {
            assert!(reason.contains("boom"), "the cause must survive: {reason}");
        }
    }

    #[test]
    fn validation_band_scrolls_by_line_page_and_edges() {
        assert_eq!(validation_scroll_target("down", 0., 100., 50.), Some(-24.));
        assert_eq!(
            validation_scroll_target("pagedown", -24., 100., 50.),
            Some(-74.)
        );
        assert_eq!(
            validation_scroll_target("down", -90., 100., 50.),
            Some(-100.)
        );
        assert_eq!(validation_scroll_target("up", 0., 100., 50.), Some(0.));
        assert_eq!(
            validation_scroll_target("pageup", -100., 100., 50.),
            Some(-50.)
        );
        assert_eq!(validation_scroll_target("home", -80., 100., 50.), Some(0.));
        assert_eq!(validation_scroll_target("end", 0., 100., 50.), Some(-100.));
        assert_eq!(validation_scroll_target("tab", 0., 100., 50.), None);
        assert_eq!(
            validation_scroll_target("down", 0., 0., 0.),
            None,
            "a short alert has nothing to scroll"
        );
    }

    #[test]
    fn validation_focus_returns_after_the_band_disappears() {
        assert_eq!(
            validation_focus_transition(true, true),
            ValidationFocus::Keep,
            "focus stays on a visible band"
        );
        assert_eq!(
            validation_focus_transition(true, false),
            ValidationFocus::Remember,
            "the control that opened the band is the return target"
        );
        assert_eq!(
            validation_focus_transition(false, true),
            ValidationFocus::Restore,
            "unmounting the focused band must hand focus back"
        );
        assert_eq!(
            validation_focus_transition(false, false),
            ValidationFocus::Remember,
            "ordinary renders keep tracking the focused control"
        );
    }

    #[test]
    fn folder_validation_reaches_the_shared_band() {
        assert_eq!(
            combined_validation(None, Some("Folders changed in another window.".into())),
            Some("Folders changed in another window.".into()),
            "a folder error must not need a popup-level error to become visible"
        );
        assert_eq!(
            combined_validation(
                Some("Could not save this instance.".into()),
                Some("Retry.".into())
            ),
            Some("Could not save this instance. Retry.".into()),
            "both messages stay readable when they coexist"
        );
        assert_eq!(combined_validation(None, None), None);
    }

    #[test]
    fn profile_modes_route_to_distinct_titles_and_actions() {
        assert_eq!(
            title(&Kind::Profile(Mode::Create, None)),
            "New vanilla instance"
        );
        assert_eq!(title(&Kind::Profile(Mode::Edit, None)), "Edit instance");
        assert_eq!(title(&Kind::Profile(Mode::Clone, None)), "Clone instance");

        let original = profile("Source");
        let created = draft_action(
            Mode::Create,
            None,
            "New".into(),
            "2048",
            "1280",
            "720",
            original.version,
        )
        .expect("create draft");
        assert!(matches!(created, ProfileAction::Create { name, .. } if name == "New"));
        let edited = draft_action(
            Mode::Edit,
            Some(&original),
            "Edited".into(),
            "4096",
            "1600",
            "900",
            original.version,
        )
        .expect("edit draft");
        match edited {
            ProfileAction::Edit(profile) => {
                assert_eq!(profile.id, original.id);
                assert_eq!(profile.memory_mib, 4096);
                assert_eq!(profile.window_width, 1600);
                assert_eq!(profile.window_height, 900);
            }
            other => panic!("unexpected edit action: {other:?}"),
        }
        let cloned = draft_action(
            Mode::Clone,
            Some(&original),
            "Source copy".into(),
            "",
            "",
            "",
            original.version,
        )
        .expect("clone draft");
        assert!(
            matches!(cloned, ProfileAction::Clone { id, name } if id == original.id && name == "Source copy")
        );
    }

    #[test]
    fn settings_mode_choice_persists_both_modes_and_is_idempotent() {
        let dir = tempfile::tempdir().expect("temp root");
        assert_eq!(
            carbon_profiles::set_library_mode(dir.path(), LibraryMode::Instances)
                .expect("save mode"),
            LibraryMode::Instances
        );
        assert_eq!(
            carbon_profiles::library_mode(dir.path()).expect("read mode"),
            LibraryMode::Instances
        );
        // Re-selecting the active mode is the documented repair action.
        assert_eq!(
            carbon_profiles::set_library_mode(dir.path(), LibraryMode::Instances)
                .expect("resave mode"),
            LibraryMode::Instances
        );
        assert_eq!(
            carbon_profiles::set_library_mode(dir.path(), LibraryMode::Worlds).expect("save mode"),
            LibraryMode::Worlds
        );
        assert_eq!(
            carbon_profiles::library_mode(dir.path()).expect("read mode"),
            LibraryMode::Worlds
        );
    }

    #[test]
    fn destination_search_matches_exact_case_insensitive_and_address_queries() {
        use targets::destination_matches;

        // Exact name.
        assert!(destination_matches(
            "Lantern Bay",
            "play.example.org",
            "lantern bay"
        ));
        // Case-insensitive name substring, on either side.
        assert!(destination_matches(
            "Lantern Bay",
            "play.example.org",
            "bay"
        ));
        assert!(destination_matches(
            "LANTERN BAY",
            "play.example.org",
            "bay"
        ));
        // Address substring, including the port.
        assert!(destination_matches(
            "Lantern Bay",
            "play.example.org:25565",
            "example.org"
        ));
        assert!(destination_matches(
            "Lantern Bay",
            "play.example.org:25565",
            "25565"
        ));
        // Non-matching needles.
        assert!(!destination_matches(
            "Lantern Bay",
            "play.example.org",
            "skylands"
        ));
        assert!(!destination_matches(
            "Lantern Bay",
            "play.example.org",
            "25566"
        ));
    }

    #[test]
    fn destination_search_with_an_empty_query_matches_every_destination() {
        use targets::destination_matches;

        assert!(destination_matches("Lantern Bay", "play.example.org", ""));
        assert!(destination_matches("", "", ""));
    }

    #[test]
    fn destination_search_matches_unicode_names_case_insensitively() {
        use targets::destination_matches;

        assert!(destination_matches(
            "Ümlaut Bay",
            "play.example.org",
            "ümlaut"
        ));
        assert!(destination_matches(
            "ÜMLAUT BAY",
            "play.example.org",
            "ümlaut"
        ));
        assert!(destination_matches(
            "ランタン湾",
            "play.example.org",
            "ランタン"
        ));
        assert!(!destination_matches(
            "Ümlaut Bay",
            "play.example.org",
            "üiber"
        ));
        assert!(!destination_matches(
            "ランタン湾",
            "play.example.org",
            "みなと"
        ));
    }
}
