/* SPDX-License-Identifier: MPL-2.0 */
//! Native Home quick switcher for instances and their saved destinations.
use super::targets::destination_matches;
use super::*;
use crate::TargetsState;
use crate::accessibility;
use crate::icons::Icon;
use crate::theme::Palette;
use carbon_profiles::{InstanceTargets, Profile, TargetKey};
use gpui::{FocusHandle, Pixels, ScrollHandle, SharedString, Subscription, canvas};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq)]
struct InstanceRow {
    id: Uuid,
    name: String,
    kind: String,
    icon: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct TargetList {
    revision: Option<Uuid>,
    world_issue: Option<String>,
    worlds: Vec<(String, String)>,
    servers: Vec<(Uuid, String, String)>,
    selected: Option<TargetKey>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum TargetsSnapshot {
    #[default]
    None,
    Bound,
    Loading,
    Ready(TargetList),
    Error(String),
}

/// The popup never reads live filesystem state of its own. This is a small,
/// comparable copy of the owner's current Home data used for rendering.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HomeSnapshot {
    profiles: Vec<InstanceRow>,
    selected: Option<Uuid>,
    targets: TargetsSnapshot,
    issue: Option<String>,
    picker_open: bool,
}

impl HomeSnapshot {
    pub(super) fn read(launcher: &Launcher) -> Self {
        let by_id: HashMap<_, _> = launcher
            .profiles
            .iter()
            .map(|profile| (profile.id, profile))
            .collect();
        let profiles = launcher
            .home_order
            .ordered_ids(&launcher.profiles)
            .into_iter()
            .filter_map(|id| by_id.get(&id).map(|profile| InstanceRow::new(profile)))
            .collect();
        let selected_profile = launcher.selected_profile();
        let targets = match (launcher.personal, selected_profile) {
            (None, _) | (Some(_), None) => TargetsSnapshot::None,
            (Some(_), Some(profile)) if profile.server_address.is_some() => TargetsSnapshot::Bound,
            (Some(id), Some(_)) => match launcher.targets.get(&id) {
                Some(TargetsState::Ready(snapshot)) => {
                    TargetsSnapshot::Ready(TargetList::from(snapshot))
                }
                Some(TargetsState::Error(error)) => TargetsSnapshot::Error(error.clone()),
                Some(TargetsState::Loading(_)) | None => TargetsSnapshot::Loading,
            },
        };
        Self {
            profiles,
            selected: launcher
                .personal
                .filter(|id| launcher.profiles.iter().any(|profile| profile.id == *id)),
            targets,
            issue: launcher.profile_issue.clone(),
            picker_open: launcher.picker_open,
        }
    }
}

impl InstanceRow {
    fn new(profile: &Profile) -> Self {
        let icon = carbon_profiles::icons::displayed(profile);
        let mut kind = match &profile.imported_pack {
            Some(pack) => match &pack.loader {
                Some(loader) => format!("Minecraft {} · {loader}", profile.version.id()),
                None => format!("Minecraft {} · Modpack", profile.version.id()),
            },
            None => format!("Minecraft {} · Vanilla", profile.version.id()),
        };
        if profile.server_address.is_some() {
            kind.push_str(" · Saved server");
        }
        Self {
            id: profile.id,
            name: profile.name.clone(),
            kind,
            icon: icon.id,
        }
    }
}

impl From<&InstanceTargets> for TargetList {
    fn from(snapshot: &InstanceTargets) -> Self {
        Self {
            revision: snapshot.revision,
            world_issue: snapshot.world_issue.clone(),
            worlds: snapshot
                .worlds
                .iter()
                .filter_map(|world| match &world.key {
                    TargetKey::World(folder) => Some((folder.clone(), world.name.clone())),
                    TargetKey::Server(_) => None,
                })
                .collect(),
            servers: snapshot
                .destinations
                .iter()
                .map(|server| (server.id, server.name.clone(), server.address.to_string()))
                .collect(),
            selected: snapshot.selected.clone(),
        }
    }
}

pub(super) struct HomeTargets {
    snapshot: HomeSnapshot,
    trace: HomeSwitcherTrace,
    geometry: Option<home_geometry::Capture>,
    pub(super) scroll: ScrollHandle,
    close_focus: FocusHandle,
    import_focus: FocusHandle,
    instance_focus: HashMap<Uuid, FocusHandle>,
    target_focus: HashMap<String, FocusHandle>,
    /// Session-only filter over saved servers. The query lives in this
    /// input rather than in the snapshot or storage, so it survives
    /// owner refreshes and never reaches disk.
    search: Entity<InputState>,
    message: Option<String>,
    busy: bool,
    committed: bool,
    _changes: Option<Subscription>,
}

impl HomeTargets {
    pub(super) fn new(
        snapshot: HomeSnapshot,
        trace: HomeSwitcherTrace,
        geometry: Option<home_geometry::Capture>,
        owner: Option<Entity<Launcher>>,
        window: &mut Window,
        cx: &mut Context<Popup>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search saved servers"));
        cx.subscribe_in(&search, window, |popup, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(warm) = popup.home.as_ref().and_then(HomeTargets::warm) {
                    warm.invalidate();
                }
                cx.notify();
            }
        })
        .detach();
        let mut dialog = Self {
            snapshot,
            trace,
            geometry,
            scroll: ScrollHandle::new(),
            close_focus: cx.focus_handle().tab_stop(true),
            import_focus: cx.focus_handle().tab_stop(true),
            instance_focus: HashMap::new(),
            target_focus: HashMap::new(),
            search,
            message: None,
            busy: false,
            committed: false,
            _changes: None,
        };
        dialog.reconcile_focus(cx);
        dialog.focus_initial(window);
        dialog._changes = owner.map(|owner| {
            cx.observe(&owner, |this, owner, cx| {
                let owner = owner.read(cx);
                let ready = owner.personal.is_some_and(|id| {
                    matches!(owner.targets.get(&id), Some(TargetsState::Ready(_)))
                });
                if ready && let Some(home) = &this.home {
                    home.trace.mark("ready_owner_observed");
                }
                let snapshot = HomeSnapshot::read(owner);
                if let Some(home) = &mut this.home
                    && home.refresh(snapshot, cx)
                {
                    cx.notify();
                }
            })
        });
        dialog
    }

    fn refresh(&mut self, snapshot: HomeSnapshot, cx: &mut Context<Popup>) -> bool {
        if self.snapshot == snapshot {
            return false;
        }
        if let Some(warm) = self.warm() {
            warm.invalidate();
        }
        let ready = matches!(&snapshot.targets, TargetsSnapshot::Ready(_));
        if ready {
            self.trace.mark("ready_snapshot_prepared");
        }
        self.snapshot = snapshot;
        self.reconcile_focus(cx);
        if ready {
            self.trace.mark("ready_focus_reconciled");
        }
        true
    }

    /// Keep one caller-owned focus handle per stable row id so Tab order and
    /// explicit initial focus survive target loading and owner refreshes.
    fn reconcile_focus(&mut self, cx: &mut Context<Popup>) {
        let instances: HashSet<Uuid> = self.snapshot.profiles.iter().map(|row| row.id).collect();
        self.instance_focus.retain(|id, _| instances.contains(id));
        for row in &self.snapshot.profiles {
            self.instance_focus
                .entry(row.id)
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
        }

        let mut targets = HashSet::new();
        if let TargetsSnapshot::Ready(list) = &self.snapshot.targets {
            if list.world_issue.is_none() {
                for (folder, _) in &list.worlds {
                    targets.insert(format!("world:{folder}"));
                }
            }
            for (id, _, _) in &list.servers {
                targets.insert(format!("server:{id}"));
            }
        }
        self.target_focus.retain(|id, _| targets.contains(id));
        for id in targets {
            self.target_focus
                .entry(id)
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
    }

    fn focus_initial(&self, window: &mut Window) {
        let preferred = self
            .snapshot
            .selected
            .and_then(|id| self.instance_focus.get(&id))
            .or_else(|| {
                self.snapshot
                    .profiles
                    .first()
                    .and_then(|row| self.instance_focus.get(&row.id))
            })
            .unwrap_or(&self.close_focus);
        preferred.focus(window);
    }

    fn focus_for_target(&self, key: &TargetKey) -> FocusHandle {
        let id = match key {
            TargetKey::World(folder) => format!("world:{folder}"),
            TargetKey::Server(server) => format!("server:{server}"),
        };
        self.target_focus
            .get(&id)
            .cloned()
            .unwrap_or_else(|| self.close_focus.clone())
    }

    fn warm(&self) -> Option<&home_warm_scroll::Probe> {
        self.geometry
            .as_ref()
            .and_then(home_geometry::Capture::warm)
    }
}

fn target_present(snapshot: &InstanceTargets, key: &TargetKey) -> bool {
    match key {
        TargetKey::World(_) if snapshot.world_issue.is_some() => false,
        TargetKey::World(folder) => snapshot
            .worlds
            .iter()
            .any(|world| matches!(&world.key, TargetKey::World(saved) if saved == folder)),
        TargetKey::Server(id) => snapshot.destinations.iter().any(|server| server.id == *id),
    }
}

impl Popup {
    pub(super) fn choose_instance(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.home.as_ref().is_some_and(|home| home.committed) {
            return;
        }
        let result = self.owner.update(cx, |launcher, cx| {
            if !launcher.profiles.iter().any(|profile| profile.id == id) {
                return Err("That instance is no longer available. Choose another.".to_owned());
            }
            launcher.home_select_instance(id, cx);
            Ok(())
        });
        match result {
            Ok(Ok(())) => {
                if let Some(home) = &mut self.home {
                    home.committed = true;
                }
                self.dismiss(window, cx);
            }
            Ok(Err(message)) => self.home_error(message, cx),
            Err(_) => self.home_error("Could not update the selected instance.".into(), cx),
        }
    }

    fn choose_target(
        &mut self,
        id: Uuid,
        key: TargetKey,
        rendered_revision: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.home.as_ref().is_some_and(|home| home.committed) {
            return;
        }
        let request = Uuid::new_v4();
        let started = self.owner.update(cx, |launcher, cx| {
            if launcher.personal != Some(id)
                || launcher
                    .selected_profile()
                    .is_none_or(|p| p.server_address.is_some())
            {
                return Err("The active instance changed. Choose a destination again.");
            }
            let Some(TargetsState::Ready(snapshot)) = launcher.targets.get(&id) else {
                return Err("Destinations are still loading. Choose again in a moment.");
            };
            if snapshot.revision != rendered_revision || !target_present(snapshot, &key) {
                return Err(
                    "The destinations changed. Review the current choices before selecting.",
                );
            }
            launcher.targets.insert(id, TargetsState::Loading(request));
            cx.notify();
            Ok(())
        });
        match started {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                self.home_error(error.into(), cx);
                return;
            }
            Err(_) => {
                self.home_error("The launcher is unavailable.".into(), cx);
                return;
            }
        }
        if let Some(home) = &mut self.home {
            home.committed = true;
            home.message = None;
        }
        let path = self.root_path.clone();
        let retry_key = key.clone();
        let work = cx.background_executor().spawn(async move {
            match carbon_profiles::change_instance_targets(
                &path,
                id,
                rendered_revision,
                carbon_profiles::TargetAction::Select(Some(key)),
            ) {
                Ok(snapshot) => (Ok(snapshot), None),
                Err(error) => (carbon_profiles::instance_targets(&path, id), Some(error)),
            }
        });
        let owner = self.owner.clone();
        cx.spawn_in(window, async move |popup, cx| {
            let (fresh, error) = work.await;
            let applied = owner
                .update(cx, |launcher, cx| {
                    let current = launcher
                        .targets
                        .get_mut(&id)
                        .is_some_and(|state| state.complete(request, fresh));
                    if current {
                        if launcher.personal == Some(id) {
                            launcher.message = error
                                .clone()
                                .unwrap_or_else(|| "Destination selected.".into());
                        }
                        cx.notify();
                    }
                    current
                })
                .unwrap_or(false);
            // A closed picker is a different entity from a later opening.
            let _ = popup.update_in(cx, |this, window, cx| {
                if let Some(home) = &mut this.home {
                    home.committed = false;
                }
                if let Some(error) = error {
                    if let Some(owner) = this.owner.upgrade()
                        && let Some(home) = &mut this.home
                    {
                        home.refresh(HomeSnapshot::read(owner.read(cx)), cx);
                        home.focus_for_target(&retry_key).focus(window);
                    }
                    this.home_error(error, cx);
                } else if applied {
                    this.dismiss(window, cx);
                } else {
                    this.home_error(
                        "The active instance changed. Review the current choices.".into(),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    /// Opt-in import of a vanilla `servers.dat` into the selected ordinary
    /// instance. The picker opens first; parsing and the single-row CAS run on
    /// the background executor so a large or hostile file cannot stall the UI.
    fn import_servers(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .home
            .as_ref()
            .is_some_and(|home| home.busy || home.committed)
        {
            return;
        }
        let started = self.owner.update(cx, |launcher, cx| {
            if launcher.picker_open {
                return Err("A file picker is already open.".to_owned());
            }
            if launcher.personal != Some(id)
                || launcher
                    .selected_profile()
                    .is_none_or(|profile| profile.server_address.is_some())
            {
                return Err(
                    "The active instance changed. Choose an ordinary instance again.".to_owned(),
                );
            }
            if !matches!(launcher.targets.get(&id), Some(TargetsState::Ready(_))) {
                return Err("Destinations are still loading. Try again in a moment.".to_owned());
            }
            launcher.picker_open = true;
            cx.notify();
            Ok(())
        });
        match started {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                self.home_error(error, cx);
                return;
            }
            Err(_) => {
                self.home_error("The launcher is unavailable.".into(), cx);
                return;
            }
        }
        if let Some(home) = &mut self.home {
            home.busy = true;
            home.message = None;
        }
        cx.notify();
        const TITLE: &str = "Import saved servers";
        #[cfg(target_os = "linux")]
        let selection = {
            let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some(TITLE.into()),
            });
            async move {
                match receiver.await {
                    Ok(Ok(paths)) => Ok(paths.and_then(|paths| paths.into_iter().next())),
                    Ok(Err(error)) => Err(format!("The file picker could not open. {error}")),
                    Err(_) => Err("The file picker was interrupted.".to_owned()),
                }
            }
        };
        #[cfg(not(target_os = "linux"))]
        let selection = {
            let dialog = crate::parent_file_dialog(
                rfd::AsyncFileDialog::new()
                    .set_title(TITLE)
                    .add_filter("Minecraft servers", &["dat"]),
                window,
            );
            async move { Ok::<_, String>(dialog.pick_file().await.map(|file| file.path().to_owned())) }
        };
        let owner = self.owner.clone();
        cx.spawn_in(window, async move |popup, cx| {
            let selected = selection.await;
            // Clear the flag on the launcher itself: the popup may have been
            // closed while the picker was outstanding, and a flag stranded on a
            // dead popup would refuse every later import until restart.
            let _ = owner.update(cx, |launcher, cx| {
                launcher.picker_open = false;
                cx.notify();
            });
            let _ = popup.update_in(cx, move |this, window, cx| match selected {
                Ok(Some(source)) => this.run_import(id, source, window, cx),
                Ok(None) => {
                    if let Some(home) = &mut this.home {
                        home.busy = false;
                    }
                    cx.notify();
                }
                Err(error) => {
                    if let Some(home) = &mut this.home {
                        home.busy = false;
                    }
                    this.home_error(error, cx);
                }
            });
        })
        .detach();
    }

    fn run_import(
        &mut self,
        id: Uuid,
        source: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.root_path.clone();
        let work = cx.background_executor().spawn(async move {
            carbon_profiles::import_saved_servers(&root, id, &source).and_then(|summary| {
                carbon_profiles::instance_targets(&root, id).map(|targets| (summary, targets))
            })
        });
        cx.spawn_in(window, async move |popup, cx| {
            let outcome = work.await;
            let _ = popup.update_in(cx, |this, _window, cx| {
                if let Some(home) = &mut this.home {
                    home.busy = false;
                }
                match outcome {
                    Ok((summary, targets)) => {
                        let _ = this.owner.update(cx, |launcher, cx| {
                            launcher.targets.insert(id, TargetsState::Ready(targets));
                            cx.notify();
                        });
                        if let Some(home) = &mut this.home {
                            home.message = Some(summary.message());
                        }
                        cx.notify();
                    }
                    Err(error) => this.home_error(error, cx),
                }
            });
        })
        .detach();
    }

    fn home_error(&mut self, message: String, cx: &mut Context<Self>) {
        if let Some(home) = &mut self.home {
            home.message = Some(message);
        }
        cx.notify();
    }

    pub(super) fn home_target_content(
        &self,
        dialog: &HomeTargets,
        window: &Window,
        cx: &Context<Self>,
        warm_timing: &mut Option<crate::home_switcher_trace::WarmTiming>,
    ) -> gpui::Div {
        let p = self.palette;
        let snapshot = &dialog.snapshot;
        if let TargetsSnapshot::Ready(list) = &snapshot.targets {
            dialog.trace.ready_content_start(list.servers.len());
        }
        let mut content = div().flex().flex_col().gap_2();
        content = content.child(
            self.accessibility.text(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child("Choose the instance or destination to use next time you play."),
                "home-targets-intro",
                "Choose the instance or destination to use next time you play.",
                Role::Label,
            ),
        );
        if let Some(issue) = &snapshot.issue {
            content = content.child(
                self.accessibility.text(
                    div()
                        .bg(p.layer)
                        .p_2()
                        .text_sm()
                        .text_color(p.warning)
                        .child(issue.clone()),
                    "home-instance-issue",
                    issue.clone(),
                    Role::Alert,
                ),
            );
        }
        if let Some(message) = &dialog.message {
            content = content.child(
                self.accessibility.text(
                    div()
                        .bg(p.layer)
                        .p_2()
                        .text_sm()
                        .text_color(p.warning)
                        .child(message.clone()),
                    "home-targets-message",
                    message.clone(),
                    Role::Alert,
                ),
            );
        }

        content = content.child(self.home_heading("Instances", "home-instances-heading"));
        if snapshot.profiles.is_empty() {
            content = content.child(self.home_muted(
                "No instances are saved yet. Create or import an instance first.",
                "home-instances-empty",
            ));
        } else {
            let mut list = div().flex().flex_col().gap_1();
            for row in &snapshot.profiles {
                list = list.child(self.home_instance_option(row, dialog, cx));
            }
            content = content.child(list);
        }

        let Some(active) = snapshot
            .selected
            .and_then(|id| snapshot.profiles.iter().find(|row| row.id == id))
        else {
            return content.child(self.home_muted(
                "Select an instance to choose a destination.",
                "home-targets-select",
            ));
        };
        content = content.child(self.home_heading("Destinations", "home-targets-heading"));
        let mut section = div().flex().flex_col().gap_1();
        match &snapshot.targets {
            TargetsSnapshot::Bound => {
                section = section.child(self.home_muted(
                    "This instance uses its saved server address. Destinations are not used.",
                    "home-targets-bound",
                ));
            }
            TargetsSnapshot::Loading | TargetsSnapshot::None => {
                section = section.child(
                    self.accessibility.text(
                        div()
                            .py_1()
                            .text_sm()
                            .text_color(p.muted)
                            .child("Reading local saves and saved destinations…"),
                        "home-targets-loading",
                        "Reading local saves and saved destinations",
                        Role::Status,
                    ),
                );
            }
            TargetsSnapshot::Error(error) => {
                section = section.child(
                    self.accessibility.text(
                        div()
                            .py_1()
                            .text_sm()
                            .text_color(p.warning)
                            .child(format!("{error} Close and reopen the switcher to retry.")),
                        "home-targets-error",
                        error.clone(),
                        Role::Alert,
                    ),
                );
            }
            TargetsSnapshot::Ready(list) => {
                section =
                    section.child(self.home_subheading("Local saves", "home-worlds-heading", p));
                if let Some(issue) = &list.world_issue {
                    section = section.child(
                        self.accessibility.text(
                            div()
                                .py_1()
                                .text_sm()
                                .text_color(p.warning)
                                .child(issue.clone()),
                            "home-worlds-scan-status",
                            issue.clone(),
                            Role::Alert,
                        ),
                    );
                } else if list.worlds.is_empty() {
                    section = section.child(
                        self.home_muted("No local saves for this instance.", "home-worlds-empty"),
                    );
                } else {
                    let mut worlds = div().flex().flex_col().gap_1();
                    for (folder, name) in &list.worlds {
                        let key = TargetKey::World(folder.clone());
                        let selected = list.selected.as_ref() == Some(&key);
                        let detail = (folder != name).then(|| folder.clone());
                        worlds = worlds.child(self.home_target_option::<false>(
                            SharedString::from(format!("switcher-world-{folder}")),
                            name.clone(),
                            detail,
                            key,
                            active.id,
                            list.revision,
                            selected,
                            dialog,
                            cx,
                            None,
                            None,
                        ));
                    }
                    section = section.child(worlds);
                }

                section =
                    section.child(self.home_subheading("Saved servers", "home-servers-heading", p));
                // Session-only display filter over the already-loaded list.
                // The query lives in the search input, never in the snapshot
                // or storage; clearing it restores the persisted order.
                let query = dialog.search.read(cx).value();
                let shown = filtered_saved_servers(list, &query);
                section = section.child(
                    self.accessibility
                        .input(
                            Input::new(&dialog.search).small().bordered(true),
                            "Search saved servers",
                            Role::SearchInput,
                            &dialog.search,
                            false,
                            cx,
                        )
                        .within_scroller(&dialog.scroll),
                );
                if list.servers.is_empty() {
                    section =
                        section.child(self.home_muted(
                            "No saved servers for this instance.",
                            "home-servers-empty",
                        ));
                } else {
                    if shown.is_empty() {
                        let message = format!("No saved servers match '{}'.", query.trim());
                        section = section.child(self.accessibility.text(
                            div().text_sm().text_color(p.muted).child(message.clone()),
                            "home-servers-no-match",
                            message,
                            Role::Status,
                        ));
                    }
                    let mut servers = div().flex().flex_col().gap_1();
                    let configured_warm = dialog.warm();
                    let warm = configured_warm.filter(|_| {
                        query.is_empty()
                            && !dialog.busy
                            && !dialog.committed
                            && dialog.message.is_none()
                            && matches!(shown.len(), 100 | 1000)
                            && shown
                                .iter()
                                .all(|(_, name, address)| name.is_ascii() && address.is_ascii())
                    });
                    if warm.is_none()
                        && let Some(probe) = configured_warm
                    {
                        probe.invalidate();
                    }
                    if let Some(warm) = warm {
                        let frame = warm.plan(window, &dialog.scroll, shown.len());
                        *warm_timing = frame.timing();
                        for (ordinal, server) in shown.into_iter().enumerate() {
                            servers = servers.child(self.home_server_option::<false>(
                                server,
                                active.id,
                                list,
                                dialog,
                                cx,
                                None,
                                frame.placeholder(ordinal),
                            ));
                        }
                        servers = frame.observe(servers);
                    } else if let Some(frame) = dialog
                        .geometry
                        .as_ref()
                        .and_then(|capture| capture.begin(shown.len(), &query))
                    {
                        for (ordinal, server) in shown.into_iter().enumerate() {
                            servers = servers.child(self.home_server_option::<true>(
                                server,
                                active.id,
                                list,
                                dialog,
                                cx,
                                frame.row(ordinal),
                                None,
                            ));
                        }
                        servers = frame.observe(servers, dialog.scroll.clone());
                    } else {
                        for server in shown {
                            servers = servers.child(self.home_server_option::<false>(
                                server, active.id, list, dialog, cx, None, None,
                            ));
                        }
                    }
                    section = section.child(servers);
                }
                let disabled = !import_enabled(snapshot, dialog.busy);
                section = section.child(
                    div()
                        .pt_2()
                        .child(self.home_import_control(active.id, disabled, dialog, cx)),
                );
            }
        }
        if matches!(&snapshot.targets, TargetsSnapshot::Ready(_)) {
            dialog.trace.mark("ready_content_built");
        }
        content.child(section)
    }

    fn home_instance_option(
        &self,
        row: &InstanceRow,
        dialog: &HomeTargets,
        cx: &Context<Self>,
    ) -> accessibility::Semantic {
        let p = self.palette;
        let selected = dialog.snapshot.selected == Some(row.id);
        let focus = dialog
            .instance_focus
            .get(&row.id)
            .cloned()
            .unwrap_or_else(|| dialog.close_focus.clone());
        let icon = carbon_profiles::icons::catalog()
            .iter()
            .find(|icon| icon.id == row.icon)
            .unwrap_or(&carbon_profiles::icons::catalog()[0]);
        let visual = div()
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .child(home_mark(p, Icon::Builtin(icon)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .items_start()
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .font_semibold()
                            .child(row.name.clone()),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_xs()
                            .text_color(p.muted)
                            .child(row.kind.clone()),
                    ),
            );
        let spoken = format!(
            "{}, {}{}",
            row.name,
            row.kind,
            if selected { ", current" } else { "" }
        );
        let id = SharedString::from(format!("switcher-instance-{}", row.id));
        let instance = row.id;
        self.home_choice::<false>(
            id,
            visual,
            &spoken,
            selected,
            focus,
            cx,
            None,
            move |this, window, cx| this.choose_instance(instance, window, cx),
        )
        .within_scroller(&dialog.scroll)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Use the same server control for all evidence arms."
    )]
    fn home_server_option<const CAPTURE: bool>(
        &self,
        (id, name, address): &(Uuid, String, String),
        instance: Uuid,
        list: &TargetList,
        dialog: &HomeTargets,
        cx: &Context<Self>,
        geometry: Option<home_geometry::Row>,
        placeholder: Option<Pixels>,
    ) -> accessibility::Semantic {
        let key = TargetKey::Server(*id);
        let selected = list.selected.as_ref() == Some(&key);
        self.home_target_option::<CAPTURE>(
            SharedString::from(format!("switcher-server-{id}")),
            name.clone(),
            Some(address.clone()),
            key,
            instance,
            list.revision,
            selected,
            dialog,
            cx,
            geometry,
            placeholder,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Keep a target's visual row, spoken name, focus and commit together."
    )]
    fn home_target_option<const CAPTURE: bool>(
        &self,
        id: SharedString,
        name: String,
        detail: Option<String>,
        key: TargetKey,
        instance: Uuid,
        revision: Option<Uuid>,
        selected: bool,
        dialog: &HomeTargets,
        cx: &Context<Self>,
        geometry: Option<home_geometry::Row>,
        placeholder: Option<Pixels>,
    ) -> accessibility::Semantic {
        let p = self.palette;
        let focus = dialog.focus_for_target(&key);
        let eager_body = || {
            let mark = if dialog.trace.canvas_server_mark() && matches!(&key, TargetKey::Server(_))
            {
                server_mark_canvas(p).into_any_element()
            } else {
                home_mark(p, Icon::Instance).into_any_element()
            };
            let observe_text = |element: gpui::Div, label| {
                if CAPTURE && let Some(sample) = geometry.as_ref() {
                    return sample.clone().observe_text(element, label);
                }
                element
            };
            let mut column = div()
                .flex()
                .flex_col()
                .min_w_0()
                .items_start()
                .child(observe_text(
                    div().w_full().truncate().child(name.clone()),
                    home_geometry::Label::Name,
                ))
                .when_some(detail.clone(), |col, detail| {
                    col.child(observe_text(
                        div()
                            .w_full()
                            .truncate()
                            .text_xs()
                            .text_color(p.muted)
                            .child(detail),
                        home_geometry::Label::Address,
                    ))
                });
            if CAPTURE && let Some(sample) = geometry.as_ref() {
                column = sample.clone().observe_labels(column);
            }
            let mut visual = div()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(mark)
                .child(column);
            if selected {
                visual = visual.child(observe_text(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(p.muted)
                        .child("Current"),
                    home_geometry::Label::Current,
                ));
            }
            if CAPTURE && let Some(sample) = geometry.as_ref() {
                visual = sample.clone().observe_body(visual, selected);
            }
            visual
        };
        let visual = placeholder.map_or_else(eager_body, |height| div().h(height).flex_none());
        let spoken = match &detail {
            Some(detail) => format!(
                "{name}, {detail}{}",
                if selected { ", current" } else { "" }
            ),
            None => format!("{name}{}", if selected { ", current" } else { "" }),
        };
        self.home_choice::<CAPTURE>(
            id,
            visual,
            &spoken,
            selected,
            focus,
            cx,
            geometry,
            move |this, window, cx| this.choose_target(instance, key.clone(), revision, window, cx),
        )
        .within_scroller(&dialog.scroll)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Reuse one accessible native row control for both lists."
    )]
    fn home_choice<const CAPTURE: bool>(
        &self,
        id: SharedString,
        visual: impl IntoElement,
        name: &str,
        selected: bool,
        focus: FocusHandle,
        cx: &Context<Self>,
        geometry: Option<home_geometry::Row>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> accessibility::Semantic {
        let p = self.palette;
        let f = Rc::new(f);
        let click = f.clone();
        let key = f.clone();
        let weak = cx.weak_entity();
        let mut row = div();
        if CAPTURE && let Some(sample) = geometry {
            row = sample.observe_shell(row);
        }
        let row = row
            .id(id.clone())
            .track_focus(&focus)
            .w_full()
            .min_h(px(42.))
            .px_2()
            .py_1()
            .flex()
            .items_center()
            .gap_2()
            .border_1()
            .border_color(if selected { p.accent } else { p.stroke })
            .bg(if selected { p.selected } else { p.layer })
            .when(selected, |row| row.border_2())
            .hover(|style| style.bg(p.selected))
            .focus(|style| style.border_color(p.accent))
            .on_click(cx.listener(move |this, _, window, cx| click(this, window, cx)))
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        key(this, window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .child(visual);
        self.accessibility
            .button(
                row,
                id.into(),
                name,
                Role::RadioButton,
                false,
                Some(selected),
                move |window, cx| {
                    let _ = weak.update(cx, |this, cx| f(this, window, cx));
                },
            )
            .with_focus(focus)
    }

    fn home_import_control(
        &self,
        instance: Uuid,
        disabled: bool,
        dialog: &HomeTargets,
        cx: &Context<Self>,
    ) -> accessibility::Semantic {
        let p = self.palette;
        let id = SharedString::from("home-import-servers");
        let focus = dialog.import_focus.clone();
        let weak = cx.weak_entity();
        let button = div()
            .id(id.clone())
            .track_focus(&focus)
            .h(px(32.))
            .px_3()
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(p.stroke)
            .bg(p.layer)
            .text_color(if disabled { p.muted.into() } else { p.ink() })
            .when(!disabled, |button| {
                button.hover(|style| style.bg(p.selected))
            })
            .focus(|style| style.border_color(p.accent))
            .on_click(cx.listener(move |this, _, window, cx| {
                if !disabled {
                    this.import_servers(instance, window, cx);
                }
            }))
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    if !disabled && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        this.import_servers(instance, window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .child("Import servers…");
        self.accessibility
            .button(
                button,
                id.into(),
                "Import saved servers from a Minecraft servers file",
                Role::Button,
                disabled,
                None,
                move |window, cx| {
                    if !disabled {
                        let _ =
                            weak.update(cx, |this, cx| this.import_servers(instance, window, cx));
                    }
                },
            )
            .with_focus(focus)
            .within_scroller(&dialog.scroll)
    }

    pub(super) fn home_close_control(
        &self,
        dialog: &HomeTargets,
        cx: &Context<Self>,
    ) -> accessibility::Semantic {
        let p = self.palette;
        let id = SharedString::from("close");
        let focus = dialog.close_focus.clone();
        let weak = cx.weak_entity();
        let button = div()
            .id(id.clone())
            .track_focus(&focus)
            .h(px(32.))
            .px_3()
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(p.stroke)
            .bg(p.layer)
            .text_color(p.ink())
            .hover(|style| style.bg(p.selected))
            .focus(|style| style.border_color(p.accent))
            .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx)))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.dismiss(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child("Close");
        self.accessibility
            .button(
                button,
                id.into(),
                "Close",
                Role::Button,
                false,
                None,
                move |window, cx| {
                    let _ = weak.update(cx, |this, cx| this.dismiss(window, cx));
                },
            )
            .with_focus(focus)
    }

    fn home_heading(&self, text: &'static str, id: &'static str) -> accessibility::Semantic {
        self.accessibility.text(
            div().pt_2().font_semibold().child(text),
            id,
            text,
            Role::Heading,
        )
    }

    fn home_subheading(
        &self,
        text: &'static str,
        id: &'static str,
        p: Palette,
    ) -> accessibility::Semantic {
        self.accessibility.text(
            div()
                .pt_1()
                .text_sm()
                .font_semibold()
                .text_color(p.muted)
                .child(text),
            id,
            text,
            Role::Heading,
        )
    }

    fn home_muted(&self, text: &'static str, id: &'static str) -> accessibility::Semantic {
        self.accessibility.text(
            div()
                .py_1()
                .text_sm()
                .text_color(self.palette.muted)
                .child(text),
            id,
            text,
            Role::Label,
        )
    }
}

/// The import action is offered only for an ordinary instance with no picker
/// or import already running. Bound instances never render it at all.
fn import_enabled(snapshot: &HomeSnapshot, busy: bool) -> bool {
    matches!(snapshot.targets, TargetsSnapshot::Ready(_)) && !busy && !snapshot.picker_open
}

/// Pure session-only display filter over a Home target list's saved
/// servers: keep the rows whose name or address matches the trimmed query
/// case-insensitively, in persisted order. The list, its IDs and its
/// selection are never mutated; an empty query returns every row, so
/// clearing the search restores the full persisted list. The match
/// contract is the already-tested `destination_matches`.
fn filtered_saved_servers<'a>(
    list: &'a TargetList,
    query: &str,
) -> Vec<&'a (Uuid, String, String)> {
    let needle = query.trim().to_lowercase();
    list.servers
        .iter()
        .filter(|(_, name, address)| destination_matches(name, address, &needle))
        .collect()
}

fn home_mark(p: Palette, icon: Icon) -> gpui::Div {
    div()
        .flex_none()
        .size(px(26.))
        .bg(p.surface)
        .border_1()
        .border_color(p.stroke)
        .flex()
        .items_center()
        .justify_center()
        .child(icon.render(px(16.), p.ink))
}

fn server_mark_canvas(p: Palette) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            let glyph = Bounds::centered_at(bounds.center(), size(px(16.), px(16.)));
            if let Err(error) = window.paint_svg(
                glyph,
                Icon::Instance.path(),
                Default::default(),
                p.ink.into(),
                cx,
            ) {
                eprintln!("Could not paint the saved-server icon: {error}");
            }
        },
    )
    .flex_none()
    .size(px(26.))
    .bg(p.surface)
    .border_1()
    .border_color(p.stroke)
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_profiles::{LocalWorld, SavedDestination, ServerAddress};

    fn snapshot(server: Uuid) -> InstanceTargets {
        InstanceTargets {
            world_issue: None,
            missing_labels: Default::default(),
            revision: None,
            worlds: vec![LocalWorld {
                key: TargetKey::World("alpha".into()),
                name: "Alpha".into(),
            }],
            destinations: vec![SavedDestination {
                id: server,
                name: "SMP".into(),
                address: ServerAddress::parse("play.example.org:25565").unwrap(),
            }],
            selected: None,
        }
    }

    #[test]
    fn an_incomplete_scan_exposes_its_error_and_keeps_servers_selectable() {
        let id = Uuid::new_v4();
        let mut snapshot = snapshot(id);
        snapshot.revision = Some(Uuid::new_v4());
        snapshot.world_issue = Some("Unable to read all saves".into());
        let displayed = TargetList::from(&snapshot);
        assert_eq!(displayed.world_issue, snapshot.world_issue);
        assert_eq!(displayed.revision, snapshot.revision);
        assert!(!target_present(
            &snapshot,
            &TargetKey::World("alpha".into())
        ));
        assert!(target_present(&snapshot, &TargetKey::Server(id)));
    }

    #[test]
    fn a_stale_destination_is_rejected_before_commit() {
        let server = Uuid::new_v4();
        let targets = snapshot(server);
        assert!(target_present(&targets, &TargetKey::World("alpha".into())));
        assert!(target_present(&targets, &TargetKey::Server(server)));
        assert!(!target_present(
            &targets,
            &TargetKey::World("removed".into())
        ));
        assert!(!target_present(
            &targets,
            &TargetKey::Server(Uuid::new_v4())
        ));
    }

    #[test]
    fn large_destination_lists_are_kept_whole_and_remain_selectable() {
        let mut targets = snapshot(Uuid::new_v4());
        targets.destinations = (0..300)
            .map(|index| SavedDestination {
                id: Uuid::new_v4(),
                name: format!("Destination {index}"),
                address: ServerAddress::parse(&format!("server-{index}.example.net")).unwrap(),
            })
            .collect();
        let last = targets.destinations.last().unwrap().clone();
        targets.selected = Some(TargetKey::Server(last.id));

        let displayed = TargetList::from(&targets);
        assert_eq!(displayed.servers.len(), 300);
        assert_eq!(displayed.servers[0].1, "Destination 0");
        assert_eq!(displayed.servers[299].1, "Destination 299");
        assert_eq!(displayed.selected, Some(TargetKey::Server(last.id)));
        assert!(target_present(&targets, &TargetKey::Server(last.id)));
    }

    #[test]
    fn importing_needs_an_ordinary_instance_and_an_idle_dialog() {
        let ready = HomeSnapshot {
            targets: TargetsSnapshot::Ready(TargetList::default()),
            ..HomeSnapshot::default()
        };
        let bound = HomeSnapshot {
            targets: TargetsSnapshot::Bound,
            ..HomeSnapshot::default()
        };
        let picking = HomeSnapshot {
            picker_open: true,
            ..ready.clone()
        };
        assert!(import_enabled(&ready, false));
        assert!(!import_enabled(&bound, false));
        assert!(!import_enabled(&ready, true));
        assert!(!import_enabled(&picking, false));
    }

    #[test]
    fn home_saved_server_search_filters_in_persisted_order_without_mutating_selection() {
        let zulu = Uuid::new_v4();
        let alpha = Uuid::new_v4();
        let mango = Uuid::new_v4();
        let mut targets = snapshot(mango);
        targets.destinations = vec![
            SavedDestination {
                id: zulu,
                name: "Zulu".into(),
                address: ServerAddress::parse("zulu.example.net").unwrap(),
            },
            SavedDestination {
                id: alpha,
                name: "Alpha".into(),
                address: ServerAddress::parse("alpha.example.net").unwrap(),
            },
            SavedDestination {
                id: mango,
                name: "Mango".into(),
                address: ServerAddress::parse("mango.example.net:25565").unwrap(),
            },
        ];
        targets.selected = Some(TargetKey::Server(mango));
        let list = TargetList::from(&targets);

        let by_address = filtered_saved_servers(&list, "example.net");
        assert_eq!(
            by_address
                .iter()
                .map(|(_, name, _)| name.as_str())
                .collect::<Vec<_>>(),
            vec!["Zulu", "Alpha", "Mango"]
        );
        assert_eq!(list.selected, Some(TargetKey::Server(mango)));

        let by_port = filtered_saved_servers(&list, "25565");
        assert_eq!(
            by_port.iter().map(|(id, _, _)| *id).collect::<Vec<_>>(),
            vec![mango]
        );
        assert_eq!(list.selected, Some(TargetKey::Server(mango)));

        let by_name_case_insensitive = filtered_saved_servers(&list, "ZULU");
        assert_eq!(
            by_name_case_insensitive
                .iter()
                .map(|(id, _, _)| *id)
                .collect::<Vec<_>>(),
            vec![zulu]
        );
        assert_eq!(list.selected, Some(TargetKey::Server(mango)));

        assert_eq!(filtered_saved_servers(&list, "").len(), 3);
        assert_eq!(list.selected, Some(TargetKey::Server(mango)));

        assert!(filtered_saved_servers(&list, "no-such-server").is_empty());
        assert_eq!(list.selected, Some(TargetKey::Server(mango)));

        assert_eq!(list.servers.len(), 3);
        assert_eq!(list.selected, Some(TargetKey::Server(mango)));
    }

    #[test]
    fn large_saved_server_search_keeps_persisted_order_and_selection() {
        // 100 saved servers in a deliberately non-sorted persisted order
        // (099 first, 000 last), so any incidental sort in the filter is
        // visible in the results. Row 007 matches "mango" by name and the
        // earlier-persisted row 042 matches it by address, witnessing the
        // combined name-or-address contract with one query.
        let mut targets = snapshot(Uuid::new_v4());
        targets.destinations = (0..100)
            .rev()
            .map(|index| {
                let name = if index == 7 {
                    "Mango patch".to_owned()
                } else {
                    format!("Saved server {index:03}")
                };
                let address = if index == 42 {
                    "mango.example.net:25565".to_owned()
                } else {
                    format!("server-{index:03}.example.net:25565")
                };
                SavedDestination {
                    id: Uuid::new_v4(),
                    name,
                    address: ServerAddress::parse(&address).unwrap(),
                }
            })
            .collect();
        let selected = targets
            .destinations
            .iter()
            .find(|destination| destination.name == "Saved server 050")
            .map(|destination| TargetKey::Server(destination.id))
            .unwrap();
        targets.selected = Some(selected.clone());

        let list = TargetList::from(&targets);
        assert_eq!(list.servers.len(), 100);
        assert_eq!(list.servers.first().unwrap().1, "Saved server 099");
        assert_eq!(list.servers.last().unwrap().1, "Saved server 000");

        // Empty query: every row, same IDs, same persisted order.
        let all = filtered_saved_servers(&list, "");
        assert_eq!(
            all.iter().map(|(id, _, _)| *id).collect::<Vec<_>>(),
            list.servers
                .iter()
                .map(|(id, _, _)| *id)
                .collect::<Vec<_>>()
        );

        // Address match at scale: every row, still in persisted order.
        let by_address = filtered_saved_servers(&list, "example.net");
        assert_eq!(
            by_address.iter().map(|(id, _, _)| *id).collect::<Vec<_>>(),
            list.servers
                .iter()
                .map(|(id, _, _)| *id)
                .collect::<Vec<_>>()
        );

        // Combined match: 042 by address precedes 007 by name in persisted
        // order; a name sort would put "Mango patch" first.
        let combined = filtered_saved_servers(&list, "mango");
        assert_eq!(
            combined
                .iter()
                .map(|(_, name, _)| name.as_str())
                .collect::<Vec<_>>(),
            vec!["Saved server 042", "Mango patch"]
        );

        assert!(filtered_saved_servers(&list, "no-such-server").is_empty());
        assert_eq!(list.selected, Some(selected));
        assert_eq!(list.servers.len(), 100);
    }
}
