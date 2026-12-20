#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
// SPDX-License-Identifier: MPL-2.0

mod accessibility;
mod account_mode;
mod account_panel;
mod artwork;
mod data;
#[cfg(feature = "dev-account-simulation")]
mod dev_account_simulation;
mod dev_fixtures;
mod fixture_activity;
mod home_playback;
use carbon_desktop_gpui::scenery;
mod home;
mod icons;
mod layout;
mod library_folders;
mod motion;
mod popup;
mod progress;
mod screenshot_inventory_panel;
mod setup_validation;
mod shell;
mod theme;
mod view;

use account_mode::AccountMode;
use anyhow::Context as _;
use carbon_profiles::{
    ContentInventory, LibraryMode, LibraryWorld, Profile, WorldId, WorldLibrary,
};
use carbon_store::{Action, InstanceId, InstanceView, Snapshot};
use carbon_vanilla::{GameFilePlan, GameFileStoreSummary, GameFilesPrepared};
use data::{Activity, DataRoot, Inspection, size_label};
use gpui::{
    AnyWindowHandle, App, Application, Context, Entity, FocusHandle, KeyBinding, MouseButton,
    Point, ScrollAnchor, ScrollHandle, TitlebarOptions, Window, WindowDecorations, WindowOptions,
    actions, prelude::*, px,
};
use gpui_component::{Root, input::InputState};
use std::{
    collections::HashMap,
    io::Write,
    path::PathBuf,
    sync::{
        atomic::Ordering,
        mpsc::{self, RecvTimeoutError, TryRecvError},
    },
    time::{Duration, Instant},
};
use theme::Preference;
use uuid::Uuid;

actions!(
    desktop,
    [
        FindInstance,
        NewInstance,
        ImportPack,
        Back,
        HistoryBack,
        FocusActivity
    ]
);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    Overview,
    Settings,
    Storage,
    Content,
}

impl Tab {
    const fn index(self) -> usize {
        match self {
            Self::Overview => 0,
            Self::Settings => 1,
            Self::Storage => 2,
            Self::Content => 3,
        }
    }
}

/// The two persistent top-level destinations. Home is the ordinary first
/// screen; the direct review launch still starts in the Library so the
/// established automation and readiness checks keep their original entry.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Surface {
    Home,
    Library,
}

/// The state restored by Back. Only launcher-owned identity and view choices
/// are retained, never a filesystem path or a worker snapshot.
#[derive(Clone, PartialEq, Eq, Debug)]
struct HistoryEntry {
    origin: Option<gpui::ElementId>,
    surface: Surface,
    review: bool,
    personal: Option<Uuid>,
    fixture: InstanceId,
    tab: Tab,
    show_detail: bool,
}
#[derive(Clone, Copy)]
enum Picker {
    Pack,
    Migration,
    Client,
    Java,
}

enum Outcome {
    Review(Inspection, GameFilePlan),
    Files(GameFilesPrepared, Result<Inspection, String>),
    Inspected(Inspection, &'static str),
    Storage(GameFileStoreSummary),
    LaunchInputs(carbon_setup::LaunchInputReview),
    OpenedFolder,
    Sandbox(carbon_session::SessionReport),
    Synthetic(fixture_activity::Outcome),
    Fixtures(Snapshot),
    Profiles(Result<Vec<Profile>, String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct InspectionRequest(Uuid);

struct Setup {
    version: String,
    inspection: Option<Inspection>,
    inspection_request: Option<InspectionRequest>,
    plan: Option<GameFilePlan>,
    receipt: Option<GameFilesPrepared>,
    storage: Option<GameFileStoreSummary>,
    launch_input_review: Option<String>,
    error: Option<String>,
}

impl Setup {
    fn game_files_prepared(&self) -> bool {
        self.inspection
            .as_ref()
            .is_some_and(|i| i.game_files_prepared && data::client_verified(i))
    }
}

/// What a task may do to the shared `game-files-v1` store. Each action passes
/// its policy explicitly; display labels never decide storage behavior.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TaskPolicy {
    /// Does not access the shared store.
    Untouched,
    /// Reviews installed launch inputs without changing shared files.
    LaunchReview,
    /// Reads the shared store and may publish one storage snapshot.
    StorageScan,
    ReviewInstall,
    CheckSetup,
    PrepareManagedJdk,
    SelectJava,
    VerifyClientJar,
    PrepareFiles,
    InstallInstance,
    InspectSelection,
    RunSandbox,
}

impl TaskPolicy {
    /// Every action that reaches `Store::open` can create or change the shared
    /// store, even when it only inspects setup.
    fn changes_shared_store(self) -> bool {
        matches!(
            self,
            Self::ReviewInstall
                | Self::CheckSetup
                | Self::PrepareManagedJdk
                | Self::SelectJava
                | Self::VerifyClientJar
                | Self::PrepareFiles
                | Self::InstallInstance
                | Self::InspectSelection
                | Self::RunSandbox
        )
    }

    /// These actions invalidate the reviewed setup when they fail.
    fn requires_recheck(self) -> bool {
        matches!(
            self,
            Self::CheckSetup | Self::PrepareManagedJdk | Self::SelectJava | Self::VerifyClientJar
        )
    }

    fn clears_acting_storage(self) -> bool {
        matches!(self, Self::StorageScan) || self.changes_shared_store()
    }

    /// A storage scan and a launch-input review leave unrelated setup errors and
    /// launch reviews alone.
    fn preserves_unrelated_setup(self) -> bool {
        matches!(self, Self::LaunchReview | Self::StorageScan)
    }

    /// The scan keeps the launch review that was already shown for its profile.
    fn preserves_acting_launch_review(self) -> bool {
        matches!(self, Self::StorageScan)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StoreTicket {
    epoch: u64,
    writers: u32,
}

/// Admission/result state for the shared store. Writers advance the epoch when
/// they start, so a scan admitted before the writer cannot be accepted. The
/// writer count is part of every scan ticket, so a scan admitted while a writer
/// is still in flight is also rejected even if the writer has not finished.
#[derive(Default)]
struct StoreCoordination {
    epoch: u64,
    writers: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StoreAdmission {
    Untouched,
    Write,
    Scan(StoreTicket),
}

impl StoreCoordination {
    fn admit(&mut self, policy: TaskPolicy, setups: &mut HashMap<Uuid, Setup>) -> StoreAdmission {
        if policy.changes_shared_store() {
            self.epoch = self.epoch.wrapping_add(1);
            self.writers = self.writers.saturating_add(1);
            invalidate_storage_snapshots(setups);
            return StoreAdmission::Write;
        }
        if matches!(policy, TaskPolicy::StorageScan) {
            return StoreAdmission::Scan(self.scan_ticket());
        }
        StoreAdmission::Untouched
    }

    fn finish(&mut self, admission: StoreAdmission) {
        if matches!(admission, StoreAdmission::Write) {
            self.writers = self.writers.saturating_sub(1);
        }
    }

    fn scan_ticket(&self) -> StoreTicket {
        StoreTicket {
            epoch: self.epoch,
            writers: self.writers,
        }
    }

    fn scan_is_current(&self, ticket: StoreTicket) -> bool {
        ticket.writers == 0 && self.writers == 0 && ticket.epoch == self.epoch
    }
}

impl StoreAdmission {
    fn scan_ticket(self) -> Option<StoreTicket> {
        match self {
            Self::Scan(ticket) => Some(ticket),
            Self::Untouched | Self::Write => None,
        }
    }
}

fn invalidate_storage_snapshots(setups: &mut HashMap<Uuid, Setup>) {
    for setup in setups.values_mut() {
        setup.storage = None;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StorageDecision {
    Apply,
    Cancelled,
    DiscardChanged,
}

fn storage_decision(
    cancelled: bool,
    admission: StoreAdmission,
    store: &StoreCoordination,
) -> StorageDecision {
    if cancelled {
        StorageDecision::Cancelled
    } else if admission
        .scan_ticket()
        .is_some_and(|ticket| store.scan_is_current(ticket))
    {
        StorageDecision::Apply
    } else {
        StorageDecision::DiscardChanged
    }
}

fn apply_storage_snapshot(
    setup: Option<&mut Setup>,
    profile_matches: bool,
    summary: GameFileStoreSummary,
) -> bool {
    if let Some(setup) = setup.filter(|_| profile_matches) {
        setup.storage = Some(summary);
        true
    } else {
        false
    }
}

fn storage_apply_message(stored: bool) -> &'static str {
    if stored {
        "Local game-file storage snapshot checked. Presence is unverified."
    } else {
        "Game-file storage snapshot was not stored because the selected instance is missing or changed."
    }
}

fn setup_blocks_selection_reinspection(setup: Option<&Setup>, version: &str) -> bool {
    setup.is_some_and(|setup| {
        setup.version == version
            && (setup.inspection.is_some() || setup.inspection_request.is_some())
    })
}

fn begin_detached_selection_inspection(setup: &mut Setup, version: &str) -> InspectionRequest {
    if setup.version != version {
        *setup = Setup {
            version: version.to_owned(),
            inspection: None,
            inspection_request: None,
            plan: None,
            receipt: None,
            storage: None,
            launch_input_review: None,
            error: None,
        };
    }
    setup.inspection = None;
    let request = InspectionRequest(Uuid::new_v4());
    setup.inspection_request = Some(request);
    setup.plan = None;
    setup.receipt = None;
    setup.launch_input_review = None;
    // A same-version explicit setup error belongs to the manual action that
    // produced it. Keep it visible until a matching inspection succeeds; the
    // version-switch reset above already cleared stale-version state.
    request
}

fn finish_detached_selection_inspection(
    setup: &mut Setup,
    request: InspectionRequest,
    version: &str,
    matching_profile: bool,
    result: Result<Inspection, String>,
) {
    if setup.inspection_request != Some(request) || setup.version != version {
        return;
    }
    setup.inspection_request = None;
    if matching_profile
        && setup.inspection.is_none()
        && let Ok(inspection) = result
    {
        setup.error = None;
        setup.inspection = Some(inspection);
    }
}

fn same_profile_active_work(active_profile: Option<Uuid>, id: Uuid) -> bool {
    active_profile == Some(id)
}

fn begin_setup_work(
    setups: &mut HashMap<Uuid, Setup>,
    id: Uuid,
    version: &str,
    policy: TaskPolicy,
) {
    if !policy.preserves_unrelated_setup() {
        for setup in setups.values_mut() {
            setup.launch_input_review = None;
        }
    }
    let setup = setups.entry(id).or_insert(Setup {
        version: version.to_owned(),
        inspection: None,
        inspection_request: None,
        plan: None,
        receipt: None,
        storage: None,
        launch_input_review: None,
        error: None,
    });
    if !policy.preserves_unrelated_setup() {
        setup.error = None;
    }
    if policy.clears_acting_storage() {
        setup.storage = None;
    }
    if !policy.preserves_acting_launch_review() {
        setup.launch_input_review = None;
    }
    // An explicit task supersedes any pending detached selection inspection.
    setup.inspection_request = None;
}

const LAUNCH_REVIEW_LABEL: &str = "Checking installed launch inputs";

/// The library rail stays narrow enough to leave the detail pane usable at the
/// default 1040 px window and wide enough to show a truncated instance name.
const RAIL_MIN_WIDTH: f32 = 190.;
const RAIL_MAX_WIDTH: f32 = 290.;
const RAIL_DEFAULT_WIDTH: f32 = 236.;
const RAIL_STEP: f32 = 8.;
const RAIL_STEP_LARGE: f32 = 20.;

fn clamp_rail_width(width: f32) -> f32 {
    width.clamp(RAIL_MIN_WIDTH, RAIL_MAX_WIDTH)
}

/// Translate a resize-handle key into the next bounded rail width.
fn rail_width_for_key(width: f32, key: &str, shift: bool) -> Option<f32> {
    let step = if shift { RAIL_STEP_LARGE } else { RAIL_STEP };
    match key {
        "left" => Some(clamp_rail_width(width - step)),
        "right" => Some(clamp_rail_width(width + step)),
        "home" => Some(RAIL_MIN_WIDTH),
        "end" => Some(RAIL_MAX_WIDTH),
        "enter" | "space" => Some(RAIL_DEFAULT_WIDTH),
        _ => None,
    }
}

struct RailDrag {
    start_x: f32,
    start_width: f32,
}

/// Read-only save and destination inventory for one instance. Loading and
/// errors live beside the detail pane so an empty list is never invented.
enum TargetsState {
    Loading(Uuid),
    Ready(carbon_profiles::InstanceTargets),
    Error(String),
}

impl TargetsState {
    fn complete(
        &mut self,
        request: Uuid,
        result: Result<carbon_profiles::InstanceTargets, String>,
    ) -> bool {
        if !matches!(self, Self::Loading(active) if *active == request) {
            return false;
        }
        *self = match result {
            Ok(snapshot) => Self::Ready(snapshot),
            Err(error) => Self::Error(error),
        };
        true
    }
}

/// The immutable context of a worker. `start_work` admits it once, then the
/// resulting task retains the typed policy and store admission for completion.
struct TaskContext {
    profile: Option<Profile>,
    fixture: Option<InstanceId>,
    label: &'static str,
    policy: TaskPolicy,
    can_cancel: bool,
}

/// Read-only content inventory for one selected personal profile. The request
/// token and profile identity are checked before a background result is shown.
enum ContentState {
    Loading { profile: Uuid, request: Uuid },
    Ready { profile: Uuid, scan: ContentScan },
}

struct ContentScan {
    packs: Result<ContentInventory, String>,
    mods: Result<carbon_content::ContentSnapshot, carbon_content::ContentError>,
}

impl ContentState {
    fn complete(&mut self, profile: Uuid, request: Uuid, scan: ContentScan) -> bool {
        if !matches!(
            self,
            Self::Loading {
                profile: active,
                request: active_request,
            } if *active == profile && *active_request == request
        ) {
            return false;
        }
        *self = Self::Ready { profile, scan };
        true
    }
}

struct Task {
    label: &'static str,
    policy: TaskPolicy,
    profile: Option<Uuid>,
    fixture: Option<InstanceId>,
    activity: Activity,
    meter: Entity<progress::Meter>,
    can_cancel: bool,
    protects_session: bool,
    sample_run: SampleRun,
    /// The admission ticket that decides whether this task's result is current.
    store: StoreAdmission,
}

/// Redacted live state for the protected sample. The view receives only the
/// phase and terminal record from `carbon_session`; no path, process ID or
/// account identity reaches it.
#[derive(Default)]
struct SampleRun {
    /// The run UUID the runner reports at admission. Following this exact ID
    /// means a task never adopts another run that shares its instance.
    admitted: Option<mpsc::Receiver<Uuid>>,
    run: Option<Uuid>,
    phase: Option<carbon_session::RunPhase>,
    outcome: Option<carbon_session::RunOutcome>,
    subscription: Option<carbon_session::RunSubscription>,
    closed: bool,
}

impl SampleRun {
    fn pending(admitted: mpsc::Receiver<Uuid>) -> Self {
        Self {
            admitted: Some(admitted),
            ..Self::default()
        }
    }

    /// Bind once to the admitted run, then drain its queued updates. Returns
    /// true when the visible status changed. A run that never reaches admission
    /// leaves the task with no status line, and a bound run is never replaced.
    fn observe(&mut self) -> bool {
        let mut changed = false;
        if self.subscription.is_none()
            && self.run.is_none()
            && !self.closed
            && let Some(admitted) = self.admitted.as_ref()
        {
            match admitted.try_recv() {
                Ok(run) => {
                    self.run = Some(run);
                    self.admitted = None;
                    changed = true;
                    match carbon_session::subscribe(run) {
                        Ok(subscription) => self.subscription = Some(subscription),
                        Err(_) => {
                            self.closed = true;
                            // The run retired before this observer attached; keep
                            // its retained terminal record when one exists.
                            if let Some(outcome) = carbon_session::outcome(run) {
                                self.outcome = Some(outcome);
                            }
                        }
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.admitted = None;
                    self.closed = true;
                    changed = true;
                }
            }
        }
        loop {
            let update = {
                let Some(subscription) = self.subscription.as_ref() else {
                    break;
                };
                subscription.recv_timeout(Duration::ZERO)
            };
            match update {
                Ok(update) => {
                    let finished = matches!(update, carbon_session::RunUpdate::Finished(_));
                    changed |= self.record(update);
                    if finished {
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    self.subscription = None;
                    self.closed = true;
                    changed = true;
                    if self.outcome.is_none()
                        && let Some(run) = self.run
                        && let Some(outcome) = carbon_session::outcome(run)
                    {
                        self.outcome = Some(outcome);
                    }
                    break;
                }
            }
        }
        changed
    }

    /// Apply one observed update. The session surface sends state changes in
    /// order and exactly one terminal record, so both are idempotent here.
    fn record(&mut self, update: carbon_session::RunUpdate) -> bool {
        match update {
            carbon_session::RunUpdate::State(state) => {
                let changed = self.phase != Some(state.phase);
                self.phase = Some(state.phase);
                changed
            }
            carbon_session::RunUpdate::Finished(outcome) => {
                self.outcome = Some(outcome);
                self.subscription = None;
                self.closed = true;
                true
            }
        }
    }

    /// The line shown while the sample task runs, or `None` until its run is
    /// published.
    fn status(&self) -> Option<String> {
        if let Some(outcome) = &self.outcome {
            return Some(end_label(outcome));
        }
        if let Some(phase) = self.phase {
            return Some(phase_label(phase).to_owned());
        }
        if self.closed && self.run.is_some() {
            return Some("The protected sample ended without a retained outcome.".to_owned());
        }
        None
    }

    /// The terminal record for the completion message. This prefers the
    /// update the task already drained and falls back to the process record.
    fn summary(&self) -> Option<String> {
        if let Some(outcome) = &self.outcome {
            return Some(end_label(outcome));
        }
        let run = self.run?;
        carbon_session::outcome(run).map(|outcome| end_label(&outcome))
    }

    /// The terminal record this task already drained, or the retained record for
    /// the exact run it bound to.
    fn terminal(&self) -> Option<carbon_session::RunOutcome> {
        self.outcome
            .clone()
            .or_else(|| self.run.and_then(carbon_session::outcome))
    }

    /// A requested stop-and-exit may close only when the run's own record
    /// confirms its OS boundary was empty. A lost observation, or a run still
    /// live for this instance, keeps Carbon open so the recovery fence and the
    /// reported state stay visible instead of the launcher implying the sample
    /// stopped cleanly.
    fn exit_blocked(&self, instance: Option<Uuid>) -> bool {
        let unconfirmed = self.run.is_some()
            && !self
                .terminal()
                .is_some_and(|record| record.drained == Some(true));
        unconfirmed
            || instance.is_some_and(|instance| {
                carbon_session::active_runs()
                    .iter()
                    .any(|live| live.instance == instance)
            })
    }
}

fn phase_label(phase: carbon_session::RunPhase) -> &'static str {
    use carbon_session::RunPhase;
    match phase {
        RunPhase::Starting => "Starting the protected sample in its isolated window…",
        RunPhase::Running => "The protected sample is running in its isolated window.",
        RunPhase::Stopping => "Stopping the protected sample…",
        RunPhase::Draining => "Waiting for the protected sample's processes to exit…",
        RunPhase::Finishing => "The protected sample exited. Confirming its save and boundary…",
        RunPhase::Finished => "The protected sample finished.",
    }
}

fn end_label(outcome: &carbon_session::RunOutcome) -> String {
    use carbon_session::RunEnd;
    let mut text = match outcome.end {
        RunEnd::Completed => "The protected sample completed.",
        RunEnd::StopRequested => "The protected sample stopped after your request.",
        RunEnd::StopForced => "The protected sample did not close in time, so Carbon ended it.",
        RunEnd::SampleFailed => "The protected sample exited after reporting a failure of its own.",
        RunEnd::Unsettled => "The protected sample ended without a confirmed outcome.",
    }
    .to_owned();
    match outcome.drained {
        Some(false) => text.push_str(" Remaining processes were closed."),
        None if outcome.end != RunEnd::Unsettled => {
            text.push_str(" Its process boundary could not be observed.");
        }
        _ => {}
    }
    if outcome.resource_limit.is_some() {
        text.push_str(" Its process boundary refused a process the sample tried to start.");
    }
    text
}

#[derive(Clone, Copy)]
enum ActivityTarget {
    Personal(Uuid),
    Fixture(InstanceId),
}

/// Outcome of asking the live-run directory to stop the sample task.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SampleStop {
    /// This launcher has no protected sample task.
    Unavailable,
    /// The task exists but its run has not been published yet.
    Waiting,
    /// This many runs were signalled.
    Requested(usize),
}

impl Task {
    fn target(&self) -> Option<ActivityTarget> {
        self.profile
            .map(ActivityTarget::Personal)
            .or_else(|| self.fixture.map(ActivityTarget::Fixture))
    }
}

/// The visible screenshot subject and its single bounded scan. A new selection
/// made while a scan is running replaces `pending`; stale results are rejected
/// by the panel's ticket and never retarget the visible panel.
#[derive(Default)]
struct ScreenshotSync {
    subject: Option<Uuid>,
    label: String,
    preference: Preference,
    in_flight: bool,
    pending: Option<(Uuid, String)>,
}

struct WorldPacksRead {
    world: WorldId,
    request: Uuid,
    result: Option<Result<carbon_profiles::ContentFolder, String>>,
}

impl WorldPacksRead {
    fn finish(
        &mut self,
        world: &WorldId,
        request: Uuid,
        result: Result<carbon_profiles::ContentFolder, String>,
    ) -> bool {
        if &self.world != world || self.request != request || self.result.is_some() {
            return false;
        }
        self.result = Some(result);
        true
    }
}

struct Launcher {
    #[cfg(target_os = "linux")]
    reduced_motion: bool,
    accessibility: accessibility::Accessibility,
    root: DataRoot,
    account: Entity<account_panel::AccountPanel>,
    profiles: Vec<Profile>,
    profile_issue: Option<String>,
    library_mode: LibraryMode,
    library_mode_issue: Option<String>,
    worlds: Option<WorldLibrary>,
    worlds_issue: Option<String>,
    worlds_loading: bool,
    worlds_request: Option<Uuid>,
    selected_world: Option<WorldId>,
    world_packs: Option<WorldPacksRead>,
    folders: Option<carbon_profiles::FolderSnapshot>,
    folders_issue: Option<String>,
    folders_request: Option<Uuid>,
    folders_epoch: u64,
    folders_write: bool,
    collapsed_folders: std::collections::HashSet<library_folders::FolderKey>,
    folder_focus: std::cell::RefCell<HashMap<library_folders::FolderKey, FocusHandle>>,
    fixtures: Option<Snapshot>,
    fixture_issue: Option<String>,
    search: Entity<InputState>,
    root_focus: FocusHandle,
    detail_focus: FocusHandle,
    home_focus: FocusHandle,
    rail_resize_focus: FocusHandle,
    activity_focus: FocusHandle,
    task_focus: FocusHandle,
    server_focus: FocusHandle,
    tab_focus: [FocusHandle; 4],
    rail_width: f32,
    rail_drag: Option<RailDrag>,
    world_previews:
        carbon_profiles::world_preview::WorldPreviews<std::sync::Arc<gpui::RenderImage>>,
    targets: HashMap<Uuid, TargetsState>,
    screenshot_panel: Option<Entity<screenshot_inventory_panel::ScreenshotInventoryPanel>>,
    screenshot_sync: ScreenshotSync,
    content: Option<ContentState>,
    search_back_to_detail: bool,
    search_query_before_temporary_find: Option<String>,
    review: bool,
    personal: Option<Uuid>,
    fixture: InstanceId,
    fixture_play_checked: Option<InstanceId>,
    tab: Tab,
    surface: Surface,
    history: Vec<HistoryEntry>,
    navigation_settle: motion::Settle,
    detail_settle: motion::Settle,
    motion_live: bool,
    artwork: artwork::HomeArtwork,
    home_order: home::HomeOrder,
    diagnostics_open: bool,
    show_detail: bool,
    library_scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
    task_anchor: ScrollAnchor,
    library_scroll_offset: Point<gpui::Pixels>,
    detail_scroll_offset: Point<gpui::Pixels>,
    preference: Preference,
    #[cfg(windows)]
    native_menu: Option<shell::NativeMenu>,
    #[cfg(windows)]
    _minimize_watch: Option<shell::MinimizeWatch>,
    applied_dark: Option<bool>,
    popup: Option<AnyWindowHandle>,
    main_window: Option<AnyWindowHandle>,
    exit_after_sample: bool,
    pending_sample_stop: bool,
    picker_open: bool,
    task: Option<Task>,
    fixture_task: Option<Task>,
    last_activity: Option<ActivityTarget>,
    fixture_activity: bool,
    setup: HashMap<Uuid, Setup>,
    diagnostics: carbon_diagnostics::DiagnosticsBuffer,
    /// Admission and invalidation state for the shared `game-files-v1` store.
    store: StoreCoordination,
    message: String,
    readiness: Option<(Instant, Option<PathBuf>)>,
    /// App-side responsiveness markers are switched on for this process.
    responsiveness: bool,
    /// False until startup selection and loading finish, so construction never
    /// reports an interaction marker.
    interactions_ready: bool,
    search_empty: bool,
    search_started: Option<Instant>,
    cancel_started: Option<Instant>,
    scroll_offsets: (Point<gpui::Pixels>, Point<gpui::Pixels>),
    scroll_changed_at: Option<Instant>,
}

impl Launcher {
    fn new(
        root: DataRoot,
        readiness: (Instant, Option<PathBuf>),
        start: Surface,
        account_mode: AccountMode,
        fixture_activity: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let profiles = carbon_profiles::list(&root.path);
        let fixtures = carbon_store::snapshot(&root.path);
        let mode = carbon_profiles::library_mode(&root.path);
        let library_mode_issue = mode.as_ref().err().cloned();
        let library_mode = mode.unwrap_or_default();
        let personal = profiles
            .as_ref()
            .ok()
            .and_then(|profiles| profiles.first())
            .map(|profile| profile.id);
        let profile_issue = profiles.as_ref().err().cloned();
        let fixture_issue = fixtures.as_ref().err().cloned();
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if library_mode == LibraryMode::Worlds {
                "Find a world"
            } else {
                "Find an instance"
            })
        });
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(
            &search,
            window,
            |this, input, event: &gpui_component::input::InputEvent, window, cx| {
                if matches!(event, gpui_component::input::InputEvent::Change) {
                    let query = input.read(cx).value();
                    this.note_search_change(&query);
                }
                if matches!(event, gpui_component::input::InputEvent::PressEnter { .. }) {
                    let query = input.read(cx).value().trim().to_lowercase();
                    if this.review {
                        if let Some(id) = this
                            .fixtures
                            .iter()
                            .flat_map(|store| &store.instances)
                            .find(|item| item.name.to_lowercase().contains(&query))
                            .map(|item| item.id)
                        {
                            this.choose_fixture(id);
                        }
                    } else if this.library_mode == LibraryMode::Worlds {
                        if let Some(id) = this
                            .worlds
                            .as_ref()
                            .and_then(|worlds| {
                                worlds.worlds.iter().find(|world| {
                                    world.display_name.to_lowercase().contains(&query)
                                        || world.instance_name.to_lowercase().contains(&query)
                                })
                            })
                            .map(|world| world.id.clone())
                        {
                            this.select_world(id, cx);
                        }
                    } else if let Some(id) = this
                        .profiles
                        .iter()
                        .find(|item| view::matches_profile_query(item, &query))
                        .map(|item| item.id)
                    {
                        this.select_personal(id, cx);
                    }
                    this.focus_detail(window);
                    cx.notify();
                }
            },
        )
        .detach();
        cx.observe_window_activation(window, |this, win, cx| {
            cx.notify();
            if win.is_window_active() {
                this.account
                    .update(cx, account_panel::AccountPanel::refresh);
                if let Some(child) = this.popup {
                    let _ = child.update(cx, |_, popup, _| popup.activate_window());
                }
            }
        })
        .detach();
        cx.observe_window_appearance(window, |_, _, cx| cx.notify())
            .detach();
        let root_focus = cx.focus_handle();
        root_focus.focus(window);
        let mut was_narrow = is_narrow(window);
        cx.observe_window_bounds(window, move |this, window, _| {
            let narrow = is_narrow(window);
            if narrow && !was_narrow {
                this.root_focus.focus(window);
            }
            was_narrow = narrow;
        })
        .detach();
        let account = cx.new(|_| account_mode.panel(&root.path));
        cx.observe(&account, |_, _, cx| cx.notify()).detach();
        account.update(cx, account_panel::AccountPanel::refresh);
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.account
                    .update(cx, account_panel::AccountPanel::refresh);
            }
        })
        .detach();
        let preference = shell::preference(&root.path);
        #[cfg(windows)]
        let native_menu = shell::NativeMenu::install(window, cx, preference);
        #[cfg(windows)]
        let initial_message = native_menu.as_ref().err().map_or_else(
            || "No active tasks".to_owned(),
            |err| format!("Application menus could not be attached: {err}"),
        );
        #[cfg(not(windows))]
        let initial_message = "No active tasks".to_owned();
        let home_order = home::HomeOrder::load(&root.path);
        let reduced_motion = progress::reduced_motion_preference();
        let artwork = artwork::HomeArtwork::new(
            &root.path,
            start == Surface::Home,
            reduced_motion,
            window,
            cx,
        );
        #[cfg(windows)]
        let minimize_watch = shell::watch_minimize(window, cx);
        let detail_scroll = ScrollHandle::new();
        let mut launcher = Self {
            #[cfg(target_os = "linux")]
            reduced_motion,
            accessibility: accessibility::Accessibility::new(window, cx, "Carbon Desktop".into()),
            root,
            account,
            profiles: profiles.unwrap_or_default(),
            profile_issue,
            library_mode,
            library_mode_issue,
            worlds: None,
            worlds_issue: None,
            worlds_loading: false,
            worlds_request: None,
            selected_world: None,
            world_packs: None,
            folders: None,
            folders_issue: None,
            folders_request: None,
            folders_epoch: 0,
            folders_write: false,
            collapsed_folders: std::collections::HashSet::new(),
            folder_focus: Default::default(),
            fixtures: fixtures.ok(),
            fixture_issue,
            search,
            root_focus,
            detail_focus: cx.focus_handle(),
            home_focus: cx.focus_handle().tab_stop(true),
            rail_resize_focus: cx.focus_handle().tab_stop(true),
            activity_focus: cx.focus_handle(),
            task_focus: cx.focus_handle(),
            server_focus: cx.focus_handle(),
            tab_focus: std::array::from_fn(|_| cx.focus_handle()),
            rail_width: RAIL_DEFAULT_WIDTH,
            rail_drag: None,
            world_previews: Default::default(),
            targets: HashMap::new(),
            screenshot_panel: None,
            screenshot_sync: ScreenshotSync::default(),
            content: None,
            search_back_to_detail: false,
            search_query_before_temporary_find: None,
            review: false,
            personal,
            fixture: InstanceId::Sample,
            fixture_play_checked: None,
            tab: Tab::Overview,
            surface: start,
            history: Vec::new(),
            navigation_settle: motion::Settle::new(),
            detail_settle: motion::Settle::new(),
            motion_live: false,
            home_order,
            artwork,
            diagnostics_open: false,
            show_detail: false,
            library_scroll: ScrollHandle::new(),
            task_anchor: ScrollAnchor::for_handle(detail_scroll.clone()),
            detail_scroll,
            library_scroll_offset: Point::default(),
            detail_scroll_offset: Point::default(),
            preference,
            #[cfg(windows)]
            native_menu: native_menu.ok(),
            #[cfg(windows)]
            _minimize_watch: minimize_watch,
            applied_dark: None,
            popup: None,
            main_window: None,
            exit_after_sample: false,
            pending_sample_stop: false,
            picker_open: false,
            task: None,
            fixture_task: None,
            last_activity: None,
            fixture_activity,
            setup: HashMap::new(),
            diagnostics: carbon_diagnostics::DiagnosticsBuffer::default(),
            store: StoreCoordination::default(),
            message: initial_message,
            readiness: Some(readiness),
            responsiveness: responsiveness_enabled(),
            interactions_ready: false,
            search_empty: true,
            search_started: None,
            cancel_started: None,
            scroll_offsets: (Point::default(), Point::default()),
            scroll_changed_at: None,
        };
        if let Some(id) = personal {
            launcher.choose_personal(id, cx);
            launcher.show_detail = false;
        }
        launcher.load_worlds(cx);
        // The flat list stays usable while this read is in flight; a missing
        // file simply means no folders.
        launcher.load_folders(cx);
        // The first populated frame is content immediacy, not a transition.
        launcher.motion_live = true;
        launcher.show_detail = false;
        #[cfg(target_os = "linux")]
        progress::observe_linux_motion(cx);
        launcher.interactions_ready = true;
        launcher.scroll_offsets = (
            launcher.library_scroll.offset(),
            launcher.detail_scroll.offset(),
        );
        launcher
    }

    fn open_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup.is_none() && !self.picker_open {
            self.account
                .update(cx, account_panel::AccountPanel::refresh);
            popup::open(self, popup::Kind::Account(self.account.clone()), window, cx);
        }
    }

    fn busy(&self) -> bool {
        self.task.is_some() || self.picker_open
    }

    fn fixture_busy(&self) -> bool {
        self.fixture_task.is_some() || self.picker_open
    }
    fn selected_profile(&self) -> Option<&Profile> {
        self.profiles
            .iter()
            .find(|profile| Some(profile.id) == self.personal)
    }
    fn selected_fixture(&self) -> Option<&InstanceView> {
        self.fixtures
            .as_ref()?
            .instances
            .iter()
            .find(|item| item.id == self.fixture)
    }

    fn selected_world(&self) -> Option<&LibraryWorld> {
        let id = self.selected_world.as_ref()?;
        self.worlds.as_ref()?.get(id)
    }

    fn load_worlds(&mut self, cx: &mut Context<Self>) {
        let request = Uuid::new_v4();
        self.worlds_request = Some(request);
        self.worlds_loading = true;
        self.worlds_issue = None;
        let path = self.root.path.clone();
        let work = cx
            .background_executor()
            .spawn(async move { carbon_profiles::world_library(&path) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                if this.worlds_request != Some(request) {
                    return;
                }
                this.worlds_loading = false;
                match result {
                    Ok(worlds) => {
                        this.worlds = Some(worlds);
                        this.worlds_issue = None;
                        if this.selected_world.as_ref().is_some_and(|id| {
                            this.worlds
                                .as_ref()
                                .and_then(|worlds| worlds.get(id))
                                .is_none()
                        }) {
                            // Keep the identity so a background reload cannot
                            // silently replace it with another readable world
                            // and backing instance.
                            this.world_packs = None;
                            this.message = "The selected world is no longer available. Choose another world or reload the library.".to_owned();
                        }
                        this.ensure_world_selection(cx);
                        // World references are resolved against the same save
                        // inventory, so refresh the folder read with it.
                        this.load_folders(cx);
                    }
                    Err(error) => this.worlds_issue = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Worlds is the initial presentation. Prefer a real readable world and
    /// select its backing instance without changing any saved data.
    fn ensure_world_selection(&mut self, cx: &mut Context<Self>) {
        if self.library_mode != LibraryMode::Worlds || self.review {
            return;
        }
        if self.selected_world.is_none() {
            let recommended = self
                .worlds
                .as_ref()
                .and_then(WorldLibrary::recommended)
                .map(|world| world.id.clone());
            self.selected_world = recommended;
        }
        let Some(instance) = self.selected_world().map(|world| world.id.instance) else {
            return;
        };
        if self.personal != Some(instance) {
            // Selecting the recommended backing instance must not force a
            // narrow workspace onto the detail pane at first paint.
            let showing_detail = self.show_detail;
            self.choose_personal(instance, cx);
            self.show_detail = showing_detail;
        }
    }

    fn select_world(&mut self, id: WorldId, cx: &mut Context<Self>) {
        self.world_packs = None;
        let Some(world) = self
            .worlds
            .as_ref()
            .and_then(|worlds| worlds.get(&id))
            .cloned()
        else {
            self.message = "This world is no longer available. Refresh the library.".to_owned();
            self.selected_world = None;
            cx.notify();
            return;
        };
        let instance = id.instance;
        self.choose_personal(instance, cx);
        self.selected_world = Some(id);
        self.remember_recent(instance);
        self.tab = Tab::Overview;
        self.message = format!(
            "Opened {}. Direct world launch remains unavailable until protected launch and entry are qualified.",
            world.display_name
        );
        cx.notify();
    }

    fn set_library_mode(&mut self, mode: LibraryMode, cx: &mut Context<Self>) {
        if self.library_mode != mode {
            self.world_packs = None;
        }
        self.library_mode = mode;
        // A switch from the workspace or empty state is the same preference as
        // the App settings radio, so persist it and survive the next start.
        // If the preference cannot be written, apply it for this session and
        // report the failed save instead of silently reverting on restart.
        self.library_mode_issue = carbon_profiles::set_library_mode(&self.root.path, mode).err();
        if mode == LibraryMode::Worlds {
            self.ensure_world_selection(cx);
        }
    }

    fn apply_library_mode(&mut self, mode: LibraryMode, cx: &mut Context<Self>) {
        self.set_library_mode(mode, cx);
        self.message = match mode {
            LibraryMode::Worlds => {
                "Library mode: Worlds. Existing instances and saves are unchanged.".to_owned()
            }
            LibraryMode::Instances => {
                "Library mode: Instances. Existing instances and saves are unchanged.".to_owned()
            }
        };
        cx.notify();
    }

    fn read_world_packs(&mut self, cx: &mut Context<Self>) {
        if self.review || self.library_mode != LibraryMode::Worlds || self.tab != Tab::Content {
            return;
        }
        let Some(world) = self.selected_world().map(|world| world.id.clone()) else {
            return;
        };
        let request = Uuid::new_v4();
        self.world_packs = Some(WorldPacksRead {
            world: world.clone(),
            request,
            result: None,
        });
        let root = self.root.path.clone();
        let target = world.clone();
        let read = cx
            .background_executor()
            .spawn(async move { carbon_profiles::world_data_packs(&root, &target) });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |this, cx| {
                if this.selected_world.as_ref() == Some(&world)
                    && this
                        .world_packs
                        .as_mut()
                        .is_some_and(|entry| entry.finish(&world, request, result))
                {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup.is_some() || self.picker_open {
            return;
        }
        popup::open(self, popup::Kind::Settings(self.library_mode), window, cx);
    }

    fn switch_view(&mut self, review: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.show_surface(Surface::Library, window, cx);
        let changes_detail = self.review != review;
        self.tab = Tab::Overview;
        self.review = review;
        self.show_detail = false;
        if changes_detail {
            self.begin_detail_settle();
        }
        self.clear_temporary_find();
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        if !review {
            // A world load that finished while Review tools was open skipped
            // automatic selection; reconcile once the personal library is back.
            self.ensure_world_selection(cx);
        }
    }
    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_library(window, cx, false);
    }

    /// Reveal the searchable library. A keyboard search started from a narrow
    /// detail pane remembers its origin so Escape returns there.
    fn reveal_library(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        return_to_detail: bool,
    ) {
        if self.popup.is_some() || self.picker_open {
            return;
        }
        let switched = self.show_surface(Surface::Library, window, cx);
        let narrow = is_narrow(window);
        let entering_temporary_find =
            narrow && return_to_detail && self.show_detail && !self.search_back_to_detail;
        if let Some(saved) =
            temporary_find_saved_query(entering_temporary_find, &self.search.read(cx).value())
        {
            self.search_query_before_temporary_find = Some(saved);
        }
        let next_back_to_detail =
            narrow && return_to_detail && (self.show_detail || self.search_back_to_detail);
        if !next_back_to_detail {
            self.search_query_before_temporary_find = None;
        }
        self.search_back_to_detail = next_back_to_detail;
        let reveal_search = self.show_detail && narrow;
        self.show_detail = false;
        if reveal_search || switched {
            let input = self.search.clone();
            window.on_next_frame(move |window, cx| {
                input.update(cx, |input, cx| input.focus(window, cx));
            });
        } else {
            self.search.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn clear_temporary_find(&mut self) {
        self.search_back_to_detail = false;
        self.search_query_before_temporary_find = None;
    }

    fn take_temporary_find_restore_query(&mut self) -> Option<String> {
        self.search_back_to_detail = false;
        self.search_query_before_temporary_find.take()
    }

    fn focus_detail(&mut self, window: &mut Window) {
        if self.show_detail && is_narrow(window) {
            self.clear_temporary_find();
            self.detail_focus.focus(window);
        }
    }

    fn set_rail_width(&mut self, width: f32) {
        self.rail_width = clamp_rail_width(width);
    }

    /// Start a first-key search marker when typing turns an empty query into a
    /// filtered one. The marker is emitted at the end of the next render, so
    /// its elapsed value covers filtering, element construction and commit.
    fn note_search_change(&mut self, query: &str) {
        if !(self.responsiveness && self.interactions_ready) {
            return;
        }
        let empty = query.is_empty();
        if !empty && self.search_empty {
            self.search_started.get_or_insert_with(Instant::now);
        }
        self.search_empty = empty;
    }

    /// Emit the pending first-key search marker with idle or under-load chosen
    /// when the filtered list commits. The elapsed value runs from the change
    /// to the end of the first render that consumed it, so it covers filtering
    /// and element construction but not the paint.
    fn finish_search_marker(&mut self) {
        let Some(started) = self.search_started.take() else {
            return;
        };
        let phase = if self.task.is_some() || self.fixture_task.is_some() {
            InteractionPhase::SearchLoaded
        } else {
            InteractionPhase::SearchIdle
        };
        emit_interaction_marker(phase, started.elapsed());
    }

    fn cancel_task(&mut self) {
        let mut requested = false;
        for task in [self.task.as_ref(), self.fixture_task.as_ref()]
            .into_iter()
            .flatten()
            .filter(|task| task.can_cancel)
        {
            task.activity.cancel.store(true, Ordering::Release);
            requested = true;
        }
        if requested && self.responsiveness && self.interactions_ready {
            self.cancel_started = Some(Instant::now());
        }
    }

    /// The visible task whose Cancel command belongs on the activity bar. A
    /// fixture task is included so the synthetic activity has the same real
    /// cancellation affordance as an install task.
    fn active_cancellable_task(&self) -> Option<&Task> {
        self.task
            .as_ref()
            .filter(|task| task.can_cancel)
            .or_else(|| self.fixture_task.as_ref().filter(|task| task.can_cancel))
    }

    /// Run IDs this launcher owns for one instance. The redacted directory is
    /// the only source, so a stop can never target another launcher's run.
    fn owned_sample_runs(runs: &[carbon_session::RunState], instance: Uuid) -> Vec<Uuid> {
        runs.iter()
            .filter(|run| run.instance == instance)
            .map(|run| run.run)
            .collect()
    }

    /// Ask each live run for the running sample instance to drain. The owner
    /// still decides the final outcome; this only requests termination.
    fn stop_sample_runs(&mut self, cx: &mut Context<Self>) -> SampleStop {
        let Some(instance) = self.task.as_ref().and_then(|task| task.profile) else {
            return SampleStop::Unavailable;
        };
        let runs = Self::owned_sample_runs(&carbon_session::active_runs(), instance);
        if runs.is_empty() {
            return SampleStop::Waiting;
        }
        let mut requested = 0usize;
        let mut failure = false;
        for run in runs {
            match carbon_session::stop(run) {
                Ok(_) => requested += 1,
                Err(error) => {
                    eprintln!("Could not stop protected sample: {error}");
                    failure = true;
                }
            }
        }
        self.message = if failure {
            "Could not stop the protected sample. Try again, or close the sample window yourself."
                .into()
        } else if requested == 1 {
            "Stopping the protected sample…".into()
        } else {
            format!("Stopping {requested} protected samples…")
        };
        cx.notify();
        SampleStop::Requested(requested)
    }

    /// Stop sample command for the task row. Waiting is reported rather than
    /// leaving the player unsure whether the request was seen.
    fn stop_sample(&mut self, cx: &mut Context<Self>) {
        if self.stop_sample_runs(cx) == SampleStop::Waiting {
            self.message =
                "The protected sample is still starting. Try again once it is running.".into();
            cx.notify();
        }
    }

    /// The player chose to keep Carbon Desktop open. A previously requested
    /// stop-and-exit must not close the window when the sample later drains.
    fn keep_sample_open(&mut self) {
        self.exit_after_sample = false;
        self.pending_sample_stop = false;
    }

    /// Stop the sample and close Carbon Desktop only after its tree has
    /// drained. The worker completes after the boundary is empty, so the
    /// completion path performs the actual close.
    fn stop_sample_and_exit(&mut self, cx: &mut Context<Self>) {
        self.exit_after_sample = true;
        match self.stop_sample_runs(cx) {
            SampleStop::Unavailable => self.close_after_sample(cx),
            SampleStop::Waiting => {
                self.pending_sample_stop = true;
                self.message =
                    "Carbon Desktop will stop the protected sample as soon as it starts, then close."
                        .into();
                cx.notify();
                self.poll_pending_sample_stop(cx);
            }
            SampleStop::Requested(_) => {}
        }
    }

    /// A sample that was still starting when the player asked to exit is
    /// stopped as soon as its run becomes visible. The instance filter still
    /// comes from the sample task, so no other run is touched.
    fn poll_pending_sample_stop(&mut self, cx: &mut Context<Self>) {
        let timer = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                timer.timer(Duration::from_millis(150)).await;
                let again = this
                    .update(cx, |this, cx| {
                        if !this.exit_after_sample || !this.pending_sample_stop {
                            return false;
                        }
                        if this.task.is_none() {
                            this.pending_sample_stop = false;
                            return false;
                        }
                        match this.stop_sample_runs(cx) {
                            SampleStop::Waiting => true,
                            SampleStop::Unavailable | SampleStop::Requested(_) => {
                                this.pending_sample_stop = false;
                                false
                            }
                        }
                    })
                    .unwrap_or(false);
                if !again {
                    break;
                }
            }
        })
        .detach();
    }

    fn close_after_sample(&mut self, cx: &mut Context<Self>) {
        self.exit_after_sample = false;
        if let Some(window) = self.main_window.take() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
        cx.notify();
    }

    fn profile_uses_saved_server(&self, id: Uuid) -> bool {
        self.profiles
            .iter()
            .find(|profile| profile.id == id)
            .is_some_and(|profile| profile.server_address.is_some())
    }

    /// Load save and destination inventory once per selection or explicit
    /// refresh. The filesystem walk never runs on the UI thread.
    fn load_targets(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.profile_uses_saved_server(id) {
            self.targets.remove(&id);
            return;
        }
        if matches!(self.targets.get(&id), Some(TargetsState::Loading(_))) {
            return;
        }
        let request = Uuid::new_v4();
        self.targets.insert(id, TargetsState::Loading(request));
        let path = self.root.path.clone();
        let work = cx
            .background_executor()
            .spawn(async move { carbon_profiles::instance_targets(&path, id) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                if this
                    .targets
                    .get_mut(&id)
                    .is_some_and(|entry| entry.complete(request, result))
                {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn refresh_targets(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.personal else {
            return;
        };
        self.targets.remove(&id);
        self.load_targets(id, cx);
    }

    /// The personal instance whose Overview is currently on screen. Review
    /// fixtures and the world-empty state have no backing instance to inspect.
    fn screenshot_subject(&self) -> Option<Uuid> {
        if self.review {
            return None;
        }
        match self.library_mode {
            LibraryMode::Instances => self
                .selected_profile()
                .filter(|profile| profile.server_address.is_none())
                .map(|profile| profile.id),
            LibraryMode::Worlds => {
                let instance = self.selected_world()?.id.instance;
                self.profiles
                    .iter()
                    .find(|profile| profile.id == instance)
                    .filter(|profile| profile.server_address.is_none())
                    .map(|profile| profile.id)
            }
        }
    }

    /// Whether the visible screenshot panel differs from what is on screen.
    /// Render only compares state; the actual sync and filesystem handoff run
    /// in one queued post-paint effect.
    fn screenshot_sync_needed(&self, visible: bool) -> bool {
        if self.screenshot_panel.is_some() && self.screenshot_sync.preference != self.preference {
            return true;
        }
        let subject = visible.then(|| self.screenshot_subject()).flatten();
        match subject {
            Some(id) => {
                self.screenshot_sync.subject != Some(id)
                    || self
                        .profiles
                        .iter()
                        .find(|profile| profile.id == id)
                        .is_none_or(|profile| self.screenshot_sync.label != profile.name)
            }
            None => self.screenshot_sync.subject.is_some(),
        }
    }

    /// Apply the visible screenshot state after paint. A rename updates the
    /// label without another scan. A retarget starts at most one bounded
    /// metadata scan; later selections wait in `pending` until it finishes.
    /// Leaving the view invalidates any in-flight ticket.
    fn sync_screenshot_inventory(&mut self, visible: bool, cx: &mut Context<Self>) {
        let preference = self.preference;
        self.screenshot_sync.preference = preference;
        if let Some(panel) = self.screenshot_panel.clone() {
            panel.update(cx, |panel, cx| panel.set_preference(preference, cx));
        }
        let subject = visible.then(|| self.screenshot_subject()).flatten();
        let Some(id) = subject else {
            self.clear_screenshot_inventory(cx);
            return;
        };
        let Some(name) = self
            .profiles
            .iter()
            .find(|profile| profile.id == id)
            .map(|profile| profile.name.clone())
        else {
            self.clear_screenshot_inventory(cx);
            return;
        };
        if self.screenshot_sync.subject != Some(id) {
            self.screenshot_sync.subject = Some(id);
            self.screenshot_sync.label = name.clone();
            self.screenshot_sync.pending = None;
            let accessibility = self.accessibility.clone();
            let panel = if let Some(panel) = self.screenshot_panel.clone() {
                panel
            } else {
                let panel = cx.new(|_| {
                    screenshot_inventory_panel::ScreenshotInventoryPanel::new(
                        id,
                        name.clone(),
                        preference,
                        accessibility,
                    )
                });
                self.screenshot_panel = Some(panel.clone());
                cx.notify();
                panel
            };
            panel.update(cx, |panel, cx| panel.set_instance(id, name.clone(), cx));
            self.request_screenshot_scan(id, name, cx);
        } else if self.screenshot_sync.label != name {
            self.screenshot_sync.label = name.clone();
            if let Some(panel) = self.screenshot_panel.clone() {
                panel.update(cx, |panel, cx| panel.set_label(name, cx));
            }
        }
    }

    fn clear_screenshot_inventory(&mut self, cx: &mut Context<Self>) {
        if self.screenshot_sync.subject.take().is_none() {
            return;
        }
        self.screenshot_sync.label.clear();
        self.screenshot_sync.pending = None;
        if let Some(panel) = self.screenshot_panel.clone() {
            panel.update(cx, |panel, cx| panel.reset(cx));
        }
    }

    /// Start one metadata scan or keep only the latest waiting selection.
    fn request_screenshot_scan(&mut self, id: Uuid, name: String, cx: &mut Context<Self>) {
        if self.screenshot_sync.in_flight {
            self.screenshot_sync.pending = Some((id, name));
            return;
        }
        let Some(panel) = self.screenshot_panel.clone() else {
            return;
        };
        self.screenshot_sync.in_flight = true;
        let ticket = panel.update(cx, |panel, cx| panel.begin_load(cx));
        let path = self.root.path.clone();
        let work = cx
            .background_executor()
            .spawn(async move { carbon_profiles::screenshot_inventory(&path, id) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = panel.update(cx, |panel, cx| panel.complete_load(ticket, result, cx));
            let _ = this.update(cx, |this, cx| this.finish_screenshot_scan(cx));
        })
        .detach();
    }

    /// Read one selected profile's top-level content inventory on the
    /// background executor. A result for an older profile or request is dropped.
    fn load_content(&mut self, id: Uuid, cx: &mut Context<Self>) {
        match &self.content {
            Some(ContentState::Loading { profile, .. }) if *profile == id => return,
            Some(ContentState::Ready { profile, .. }) if *profile == id => return,
            _ => {}
        }
        let request = Uuid::new_v4();
        self.content = Some(ContentState::Loading {
            profile: id,
            request,
        });
        let path = self.root.path.clone();
        let work = cx.background_executor().spawn(async move {
            let packs = carbon_profiles::content_inventory(&path, id);
            let mods = match &packs {
                Ok(_) => carbon_content::inspect(&path, id),
                Err(_) => Err(carbon_content::ContentError::NoInstance),
            };
            ContentScan { packs, mods }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                if this
                    .content
                    .as_mut()
                    .is_some_and(|entry| entry.complete(id, request, result))
                {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Release the in-flight slot and start the latest selection only while it
    /// is still the visible one.
    fn finish_screenshot_scan(&mut self, cx: &mut Context<Self>) {
        self.screenshot_sync.in_flight = false;
        let Some((id, name)) = self.screenshot_sync.pending.take() else {
            return;
        };
        if self.screenshot_sync.subject == Some(id) {
            self.request_screenshot_scan(id, name, cx);
        }
    }

    fn refresh_content(&mut self, cx: &mut Context<Self>) {
        self.content = None;
        let Some(id) = self.personal else {
            return;
        };
        self.load_content(id, cx);
    }

    /// Start a content settle for an explicit selection or tab change. A
    /// top-level surface settle owns the whole body, so the inner pane snaps
    /// rather than stacking two fades into one darker transition.
    fn begin_detail_settle(&mut self) {
        if !self.motion_live {
            return;
        }
        let now = Instant::now();
        if self.navigation_settle.active(now) {
            self.detail_settle.snap();
        } else {
            self.detail_settle.begin(now, self.reduced_motion());
        }
    }

    fn choose_personal(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let _timer = self.interaction_timer(InteractionPhase::Selection);
        let changes_detail = self.personal != Some(id) || self.review;
        if changes_detail {
            self.tab = Tab::Overview;
            self.diagnostics_open = false;
            // A pending or completed inventory belongs to the previous detail.
            self.content = None;
        }
        if self
            .selected_world
            .as_ref()
            .is_some_and(|world| world.instance != id)
        {
            self.selected_world = None;
        }
        self.personal = Some(id);
        self.review = false;
        self.show_detail = true;
        self.clear_temporary_find();
        if !self.targets.contains_key(&id) {
            self.load_targets(id, cx);
        }
        let Some(profile) = self.selected_profile().cloned() else {
            return;
        };
        if pack_has_requirements(&profile) {
            return;
        }
        if same_profile_active_work(self.task.as_ref().and_then(|task| task.profile), id) {
            return;
        }
        if setup_blocks_selection_reinspection(self.setup.get(&id), profile.version.id()) {
            return;
        }
        let version = profile.version.id().to_owned();
        let setup = self.setup.entry(id).or_insert(Setup {
            version: version.clone(),
            inspection: None,
            inspection_request: None,
            plan: None,
            receipt: None,
            storage: None,
            launch_input_review: None,
            error: None,
        });
        let request = begin_detached_selection_inspection(setup, &version);
        // Selection can inspect while another task is running. Treat that
        // inspection as a shared-store writer so an overlapping scan cannot be
        // accepted as current.
        let store = self
            .store
            .admit(TaskPolicy::InspectSelection, &mut self.setup);
        let path = self.root.path.clone();
        let work = cx
            .background_executor()
            .spawn(async move { data::inspect(&path, id, true) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                this.store.finish(store);
                let matching_profile = this.profiles.contains(&profile);
                if let Some(setup) = this.setup.get_mut(&id) {
                    finish_detached_selection_inspection(
                        setup,
                        request,
                        profile.version.id(),
                        matching_profile,
                        result,
                    );
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn choose_fixture(&mut self, id: InstanceId) {
        let _timer = self.interaction_timer(InteractionPhase::Selection);
        let changes_detail = !self.review || self.fixture != id;
        if changes_detail {
            self.tab = Tab::Overview;
        }
        self.content = None;
        self.fixture = id;
        self.review = true;
        self.show_detail = true;
        self.clear_temporary_find();
        if changes_detail {
            self.begin_detail_settle();
        }
    }

    fn select_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        let _timer = self.interaction_timer(InteractionPhase::Selection);
        if self.tab != tab {
            self.tab = tab;
            self.begin_detail_settle();
        }
        if tab == Tab::Content
            && !self.review
            && let Some(id) = self.personal
        {
            self.load_content(id, cx);
        }
        self.tab_focus[tab.index()].focus(window);
        cx.notify();
    }

    fn start_fixture_activity(&mut self, cx: &mut Context<Self>) {
        if !self.fixture_activity {
            return;
        }
        self.start_work(
            TaskContext {
                profile: None,
                fixture: Some(InstanceId::Sample),
                label: fixture_activity::LABEL,
                policy: TaskPolicy::Untouched,
                can_cancel: true,
            },
            cx,
            |_root, activity| Ok(Outcome::Synthetic(fixture_activity::run(&activity))),
        );
    }

    fn check_fixture_play(&mut self, cx: &mut Context<Self>) {
        if self.selected_fixture().is_some() && !self.fixture_busy() {
            self.fixture_play_checked = Some(self.fixture);
            self.last_activity = Some(ActivityTarget::Fixture(self.fixture));
            self.message = "This synthetic fixture cannot launch Minecraft.".to_owned();
            cx.notify();
        }
    }

    fn activity_target(&self) -> Option<ActivityTarget> {
        self.task
            .as_ref()
            .and_then(Task::target)
            .or_else(|| self.fixture_task.as_ref().and_then(Task::target))
            .or(self.last_activity)
    }

    fn activity_name(&self, target: ActivityTarget) -> Option<&str> {
        match target {
            ActivityTarget::Personal(id) => self
                .profiles
                .iter()
                .find(|row| row.id == id)
                .map(|row| row.name.as_str()),
            ActivityTarget::Fixture(id) => self
                .fixtures
                .as_ref()?
                .instances
                .iter()
                .find(|row| row.id == id)
                .map(|row| row.name),
        }
    }

    fn show_activity_target(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup.is_some() || self.picker_open {
            return;
        }
        self.show_surface(Surface::Library, window, cx);
        match self.activity_target() {
            Some(ActivityTarget::Personal(id))
                if self.profiles.iter().any(|profile| profile.id == id) =>
            {
                // A Worlds detail can show its own backing instance's task. An explicit
                // jump to any other instance needs the same persisted mode as a Home
                // instance card. Keep the task's completion message in Activity.
                if self.library_mode == LibraryMode::Worlds
                    && self
                        .selected_world()
                        .is_none_or(|world| world.id.instance != id)
                {
                    self.set_library_mode(LibraryMode::Instances, cx);
                    self.message
                        .push_str(" Library switched to Instances mode.");
                }
                self.select_personal(id, cx);
                self.tab = Tab::Overview;
                // The task may first be painted by this navigation. Scroll after that
                // layout has supplied its anchor, then show focus at the new position.
                let focus = self.task_focus.clone();
                let anchor = self.task_anchor.clone();
                window.on_next_frame(move |window, cx| {
                    anchor.scroll_to(window, cx);
                    window.on_next_frame(move |window, _| {
                        focus.focus(window);
                        window.refresh();
                    });
                });
            }
            Some(ActivityTarget::Fixture(id)) => {
                self.choose_fixture(id);
                self.focus_detail(window);
            }
            _ => return,
        }
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    fn work<F>(
        &mut self,
        profile: Option<Profile>,
        label: &'static str,
        policy: TaskPolicy,
        can_cancel: bool,
        cx: &mut Context<Self>,
        f: F,
    ) where
        F: FnOnce(PathBuf, Activity) -> Result<Outcome, String> + Send + 'static,
    {
        self.start_work(
            TaskContext {
                profile,
                fixture: None,
                label,
                policy,
                can_cancel,
            },
            cx,
            f,
        );
    }

    fn start_work<F>(&mut self, context: TaskContext, cx: &mut Context<Self>, f: F)
    where
        F: FnOnce(PathBuf, Activity) -> Result<Outcome, String> + Send + 'static,
    {
        let TaskContext {
            profile,
            fixture,
            label,
            policy,
            can_cancel,
        } = context;
        let fixture_work = fixture.is_some();
        let busy = if fixture_work {
            self.fixture_busy()
        } else {
            self.busy()
        };
        if busy || self.popup.is_some() {
            return;
        }
        let activity = Activity::default();
        // Admit the task before spawning it. A shared-store writer invalidates
        // snapshots for every profile and records that a write is in flight.
        let store = self.store.admit(policy, &mut self.setup);
        let path = self.root.path.clone();
        let operation = activity.clone();
        let reduced = self.reduced_motion();
        let meter = cx.new(|_| progress::Meter::new(Instant::now(), reduced));
        let meter_id = meter.entity_id();
        let task = Task {
            label,
            policy,
            profile: profile.as_ref().map(|profile| profile.id),
            fixture,
            activity,
            meter,
            can_cancel,
            protects_session: false,
            sample_run: SampleRun::default(),
            store,
        };
        if fixture_work {
            self.fixture_task = Some(task);
        } else {
            self.task = Some(task);
        }
        if let Some(profile) = &profile {
            begin_setup_work(&mut self.setup, profile.id, profile.version.id(), policy);
        }
        let work = cx
            .background_executor()
            .spawn(async move { f(path, operation) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                this.complete(profile.as_ref(), fixture_work, result, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        let timer = cx.background_executor().clone();
        let responsiveness = self.responsiveness;
        cx.spawn(async move |this, cx| {
            loop {
                timer.timer(Duration::from_millis(150)).await;
                let started = responsiveness.then(Instant::now);
                if !this
                    .update(cx, |this, cx| {
                        let reduced = this.reduced_motion();
                        let task = if fixture_work {
                            this.fixture_task.as_mut()
                        } else {
                            this.task.as_mut()
                        };
                        let Some(task) = task.filter(|task| task.meter.entity_id() == meter_id)
                        else {
                            return false;
                        };
                        let mut changed = false;
                        if task.protects_session {
                            changed |= task.sample_run.observe();
                        }
                        let progress = task.activity.latest();
                        changed |= task.meter.update(cx, |meter, cx| {
                            let changed = meter.retarget(progress, reduced, Instant::now());
                            if changed {
                                cx.notify();
                            }
                            changed
                        });
                        if changed {
                            cx.notify();
                        }
                        if changed && let Some(started) = started {
                            emit_interaction_marker(
                                InteractionPhase::ProgressRepaint,
                                started.elapsed(),
                            );
                        }
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn complete(
        &mut self,
        profile: Option<&Profile>,
        fixture_work: bool,
        result: Result<Outcome, String>,
        cx: &mut Context<Self>,
    ) {
        let mut task = if fixture_work {
            self.fixture_task.take()
        } else {
            self.task.take()
        };
        if let Some(task) = task.as_ref() {
            self.store.finish(task.store);
        }
        if self.exit_after_sample && !fixture_work {
            self.pending_sample_stop = false;
            // Drain admission and terminal evidence published before this
            // completion, so a run that retired inside one tick is still seen.
            if let Some(task) = task.as_mut() {
                task.sample_run.observe();
            }
            let instance = task.as_ref().and_then(|task| task.profile);
            // Closing must not imply a clean stop the run never confirmed. A
            // lost or still-populated boundary keeps the launcher open with the
            // recovery state instead of exiting silently.
            if task
                .as_ref()
                .is_some_and(|task| task.protects_session && task.sample_run.exit_blocked(instance))
            {
                self.exit_after_sample = false;
                self.last_activity = task.as_ref().and_then(Task::target);
                let summary = task
                    .as_ref()
                    .and_then(|task| task.sample_run.summary())
                    .unwrap_or_else(|| {
                        "The protected sample ended without a retained outcome.".to_owned()
                    });
                self.message = format!(
                    "Carbon Desktop stayed open because the protected sample's process tree was not confirmed empty. {summary}"
                );
                cx.notify();
                return;
            }
            self.close_after_sample(cx);
            return;
        }
        if !fixture_work {
            self.pending_sample_stop = false;
        }
        self.last_activity = task.as_ref().and_then(Task::target);
        let cancelled = task
            .as_ref()
            .is_some_and(|task| task.activity.cancel.load(Ordering::Acquire));
        let cancel_started = if cancelled {
            self.cancel_started.take()
        } else {
            None
        };
        let requires_recheck = task
            .as_ref()
            .is_some_and(|task| task.policy.requires_recheck());
        let storage_outcome = storage_decision(
            cancelled,
            task.as_ref()
                .map(|task| task.store)
                .unwrap_or(StoreAdmission::Untouched),
            &self.store,
        );
        let setup = profile.and_then(|profile| self.setup.get_mut(&profile.id));
        let mut profiles_reloaded = false;
        match result {
            Ok(Outcome::LaunchInputs(review)) => {
                if let Some(setup) = setup
                    && profile.is_some_and(|profile| self.profiles.contains(profile))
                {
                    setup.launch_input_review = Some(review.message);
                }
                self.message = "Launch input review finished.".into();
            }
            Ok(Outcome::Review(inspection, plan)) => {
                if let Some(setup) = setup {
                    setup.inspection = Some(inspection);
                    setup.plan = Some(plan);
                    setup.storage = None;
                }
                self.message = "Install review is ready.".to_owned();
            }
            Ok(Outcome::Files(receipt, refresh)) => {
                self.message = format!(
                    "{} game files verified for Minecraft {}.",
                    receipt.unique_files, receipt.version
                );
                if let Some(setup) = setup {
                    setup.plan = None;
                    setup.receipt = Some(receipt);
                    setup.storage = None;
                    match refresh {
                        Ok(inspection) => setup.inspection = Some(inspection),
                        Err(error) => {
                            setup.inspection = None;
                            let failure = format!(
                                "{} The instance could not be confirmed. Review setup again. {error}",
                                self.message
                            );
                            self.message = failure.clone();
                            setup.error = Some(failure);
                        }
                    }
                }
            }
            Ok(Outcome::Storage(summary)) => match storage_outcome {
                StorageDecision::Cancelled => {
                    self.message = "Game-file storage check cancelled.".to_owned();
                }
                StorageDecision::DiscardChanged => {
                    self.message =
                        "Game-file storage snapshot was discarded because shared game files changed."
                            .to_owned();
                }
                StorageDecision::Apply => {
                    let stored = apply_storage_snapshot(
                        setup,
                        profile.is_some_and(|profile| self.profiles.contains(profile)),
                        summary,
                    );
                    self.message = storage_apply_message(stored).to_owned();
                }
            },
            Ok(Outcome::Inspected(inspection, message)) => {
                if let Some(setup) = setup {
                    if setup
                        .plan
                        .as_ref()
                        .is_some_and(|plan| plan.metadata_sha1 != inspection.metadata.metadata_sha1)
                    {
                        setup.plan = None;
                    }
                    setup.inspection = Some(inspection);
                    setup.storage = None;
                }
                self.message = message.to_owned();
            }
            Ok(Outcome::OpenedFolder) => {
                self.message = "Opened this instance's game folder.".to_owned();
            }
            Ok(Outcome::Sandbox(report)) => {
                let mut message = if report.saved {
                    format!("Sandbox sample saved · Count {}.", report.sample_count)
                } else {
                    "Sandbox test closed without saving.".into()
                };
                if let Some(summary) = task.as_ref().and_then(|task| task.sample_run.summary()) {
                    message.push(' ');
                    message.push_str(&summary);
                }
                self.message = message;
            }
            Ok(Outcome::Synthetic(outcome)) => {
                self.message = outcome.message().to_owned();
            }
            Ok(Outcome::Fixtures(snapshot)) => {
                self.message = snapshot.message.clone();
                self.fixture_issue = None;
                self.fixtures = Some(snapshot);
                if self.selected_fixture().is_none() {
                    self.fixture = InstanceId::Sample;
                }
            }
            Ok(Outcome::Profiles(profiles)) => {
                match profiles {
                    Ok(profiles) => {
                        self.setup.retain(|id, setup| {
                            setup.launch_input_review = None;
                            profiles
                                .iter()
                                .any(|profile| profile.id == *id && self.profiles.contains(profile))
                        });
                        self.targets.clear();
                        self.content = None;
                        self.profiles = profiles;
                        self.home_order.retain_profiles(&self.profiles);
                        self.profile_issue = None;
                        self.load_worlds(cx);
                        if self.selected_profile().is_none() {
                            self.personal = self.profiles.first().map(|profile| profile.id);
                        }
                    }
                    Err(error) => self.profile_issue = Some(error),
                }
                self.message = "Library refresh completed.".to_owned();
                profiles_reloaded = true;
            }
            Err(error) => {
                if let Some(setup) = setup {
                    if let Some(inspection) = &mut setup.inspection
                        && let Some(jdk) = task.and_then(|task| {
                            task.activity
                                .take_prepared_jdk(&inspection.metadata.metadata_sha1)
                        })
                    {
                        inspection.managed_java = jdk;
                    }
                    if !cancelled {
                        setup.error = Some(error.clone());
                        if requires_recheck || setup.plan.is_none() {
                            setup.plan = None;
                            setup.receipt = None;
                            setup.inspection = None;
                        }
                    }
                }
                if fixture_work {
                    self.fixture_issue = Some(error.clone());
                }
                self.message = error;
            }
        }
        if profiles_reloaded && let Some(id) = self.personal {
            self.targets.remove(&id);
            self.load_targets(id, cx);
            if self.tab == Tab::Content && !self.review {
                self.load_content(id, cx);
            }
        }
        if let Some(started) = cancel_started {
            emit_interaction_marker(InteractionPhase::CancelAck, started.elapsed());
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if self.review {
            self.start_work(
                TaskContext {
                    profile: None,
                    fixture: Some(self.fixture),
                    label: "Reading review fixtures",
                    policy: TaskPolicy::Untouched,
                    can_cancel: false,
                },
                cx,
                |path, _| carbon_store::snapshot(&path).map(Outcome::Fixtures),
            );
        } else {
            self.work(
                None,
                "Reading library",
                TaskPolicy::Untouched,
                false,
                cx,
                |path, _| Ok(Outcome::Profiles(carbon_profiles::list(&path))),
            );
        }
    }

    fn open_game_folder(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_profile().map(|profile| profile.id) else {
            return;
        };
        self.work(
            None,
            "Opening game folder",
            TaskPolicy::Untouched,
            false,
            cx,
            move |root, _| {
                carbon_profiles::open_game_folder(&root, id).map(|()| Outcome::OpenedFolder)
            },
        );
    }

    fn review_install(&mut self, cx: &mut Context<Self>) {
        let Some(profile) = self.selected_profile().cloned() else {
            return;
        };
        if pack_has_requirements(&profile) || self.profile_issue.is_some() {
            return;
        }
        let id = profile.id;
        self.tab = Tab::Overview;
        self.work(
            Some(profile),
            "Reviewing install",
            TaskPolicy::ReviewInstall,
            false,
            cx,
            move |path, _| {
                let (inspection, plan) = data::review(&path, id)?;
                Ok(Outcome::Review(inspection, plan))
            },
        );
    }

    fn preview_support_bundle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup.is_none() && !self.picker_open {
            let snapshot = self.diagnostics.snapshot();
            popup::open(self, popup::Kind::SupportPreview(snapshot), window, cx);
        }
    }

    fn check_setup(&mut self, cx: &mut Context<Self>) {
        let Some(profile) = self.selected_profile().cloned() else {
            return;
        };
        if pack_has_requirements(&profile) || self.profile_issue.is_some() {
            return;
        }
        let id = profile.id;
        self.work(
            Some(profile),
            "Checking setup",
            TaskPolicy::CheckSetup,
            false,
            cx,
            move |path, _| {
                data::inspect(&path, id, false)
                    .map(|report| Outcome::Inspected(report, "Instance setup checked."))
            },
        );
    }

    fn check_storage(&mut self, cx: &mut Context<Self>) {
        let Some(profile) = self.selected_profile().cloned() else {
            return;
        };
        if pack_has_requirements(&profile) || self.profile_issue.is_some() {
            return;
        }
        // `work` supplies the launcher-owned DataRoot; the action never accepts a path.
        self.work(
            Some(profile),
            "Checking game-file storage",
            TaskPolicy::StorageScan,
            true,
            cx,
            move |path, activity| {
                activity.progress("Reading local game-file store…".into());
                carbon_vanilla::game_file_store_summary(&path, || {
                    activity.cancel.load(Ordering::Acquire)
                })
                .map(Outcome::Storage)
                .ok_or_else(|| "Game-file storage check cancelled.".into())
            },
        );
    }

    fn review_launch_inputs(&mut self, cx: &mut Context<Self>) {
        let Some(profile) = self.selected_profile().cloned() else {
            return;
        };
        let id = profile.id;
        if profile.imported_pack.is_some()
            || self.profile_issue.is_some()
            || !self.setup.get(&id).is_some_and(Setup::game_files_prepared)
        {
            return;
        }
        self.work(
            Some(profile),
            LAUNCH_REVIEW_LABEL,
            TaskPolicy::LaunchReview,
            false,
            cx,
            move |root, activity| {
                activity.progress("Verifying installed game files and managed Java…".into());
                Ok(Outcome::LaunchInputs(
                    carbon_setup::review_installed_launch_inputs(&root, id),
                ))
            },
        );
    }

    fn select_java(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick(Picker::Java, window, cx);
    }

    fn prepare_jdk(&mut self, cx: &mut Context<Self>) {
        let Some(profile) = self.selected_profile().cloned() else {
            return;
        };
        if pack_has_requirements(&profile) || self.profile_issue.is_some() {
            return;
        }
        let Some(report) = self
            .setup
            .get(&profile.id)
            .and_then(|setup| setup.inspection.as_ref())
        else {
            return;
        };
        let digest = report.metadata.metadata_sha1.clone();
        let id = profile.id;
        let diagnostics = self.diagnostics.clone();
        self.work(
            Some(profile),
            "Preparing managed JDK",
            TaskPolicy::PrepareManagedJdk,
            true,
            cx,
            move |path, activity| {
                carbon_setup::prepare_managed_java_observed(
                    &path,
                    id,
                    &digest,
                    |received, total| activity.java_progress(received, total),
                    &diagnostics,
                )
                .map(|report| Outcome::Inspected(report, "Managed JDK verified and selected."))
            },
        );
    }

    fn prepare_files(&mut self, offline: bool, cx: &mut Context<Self>) {
        let Some(profile) = self.selected_profile().cloned() else {
            return;
        };
        if pack_has_requirements(&profile) || self.profile_issue.is_some() {
            return;
        }
        let Some(state) = self.setup.get(&profile.id) else {
            return;
        };
        let digest = if offline {
            state
                .inspection
                .as_ref()
                .map(|i| i.metadata.metadata_sha1.clone())
        } else {
            state.plan.as_ref().map(|p| p.metadata_sha1.clone())
        };
        let Some(digest) = digest else { return };
        let id = profile.id;
        let diagnostics = self.diagnostics.clone();
        let (label, policy) = if offline {
            ("Verifying files", TaskPolicy::PrepareFiles)
        } else {
            ("Installing instance", TaskPolicy::InstallInstance)
        };
        self.work(
            Some(profile),
            label,
            policy,
            true,
            cx,
            move |path, activity| {
                let (receipt, refresh) =
                    data::prepare(&path, id, &digest, offline, &activity, &diagnostics)?;
                Ok(Outcome::Files(receipt, refresh))
            },
        );
    }
    fn launch_sandbox(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.popup.is_some() {
            return;
        }
        let Some(profile) = self.selected_profile().cloned() else {
            return;
        };
        let id = profile.id;
        let version = profile.version;
        let (admitted, admitted_rx) = mpsc::channel();
        self.work(
            Some(profile),
            "Running the protected sandbox sample",
            TaskPolicy::RunSandbox,
            false,
            cx,
            move |path, _| {
                let report = data::inspect(&path, id, true)?;
                if report.metadata.version != version.id() {
                    return Err("The profile version changed. Recheck setup.".into());
                }
                let major = u16::try_from(report.metadata.java_major)
                    .map_err(|_| "Unsupported Java major.")?;
                carbon_session::run_with_admission(&path, id, major, move |run| {
                    let _ = admitted.send(run);
                })
                .map(Outcome::Sandbox)
                .map_err(|e| e.to_string())
            },
        );
        if let Some(task) = self.task.as_mut() {
            task.protects_session = true;
            task.sample_run = SampleRun::pending(admitted_rx);
        }
    }

    fn fixture_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.fixture_issue.is_some() || self.fixture_busy() || self.popup.is_some() {
            return;
        }
        let target = match action {
            Action::CreateSample => InstanceId::Sample,
            Action::CreateRepeat => InstanceId::Repeat,
            Action::CreateOverlap => InstanceId::Overlap,
            Action::Review { instance }
            | Action::Stage { instance }
            | Action::Cancel { instance }
            | Action::Interrupt { instance }
            | Action::Resume { instance }
            | Action::Activate { instance }
            | Action::Rollback { instance }
            | Action::Repair { instance }
            | Action::SimulateMissing { instance }
            | Action::SimulateCorruption { instance }
            | Action::EditSetting { instance }
            | Action::EditSave { instance } => instance,
        };
        if matches!(
            action,
            Action::CreateSample | Action::CreateRepeat | Action::CreateOverlap
        ) {
            self.choose_fixture(target);
        }
        self.start_work(
            TaskContext {
                profile: None,
                fixture: Some(target),
                label: "Changing fixture",
                policy: TaskPolicy::Untouched,
                can_cancel: false,
            },
            cx,
            move |path, _| carbon_store::apply(&path, action).map(Outcome::Fixtures),
        );
    }

    fn pick(&mut self, kind: Picker, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.popup.is_some() || self.profile_issue.is_some() {
            return;
        }
        let profile = match kind {
            Picker::Client | Picker::Java => self.selected_profile().cloned(),
            Picker::Pack | Picker::Migration => None,
        };
        if !matches!(kind, Picker::Pack | Picker::Migration)
            && profile.as_ref().is_none_or(pack_has_requirements)
        {
            return;
        }
        let digest = profile
            .as_ref()
            .and_then(|profile| self.setup.get(&profile.id))
            .and_then(|setup| setup.inspection.as_ref())
            .map(|report| report.metadata.metadata_sha1.clone());
        if matches!(kind, Picker::Java) && digest.is_none() {
            return;
        }
        let (title, suffix) = match kind {
            Picker::Pack => ("Import a local Minecraft pack", Some("mrpack")),
            Picker::Migration => ("Import a Prism or MultiMC instance", None),
            Picker::Client => ("Import the selected Minecraft client JAR", Some("jar")),
            Picker::Java => ("Choose the Java home folder", None),
        };
        self.picker_open = true;
        self.last_activity = None;
        #[cfg(target_os = "linux")]
        let selection = {
            let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: suffix.is_some(),
                directories: suffix.is_none(),
                multiple: false,
                prompt: Some(title.into()),
            });
            async move {
                match receiver.await {
                    Ok(Ok(paths)) => Ok(paths.and_then(|paths| paths.into_iter().next())),
                    Ok(Err(error)) => Err(format!("The desktop picker could not open. {error}")),
                    Err(_) => Err("The desktop picker was interrupted.".to_owned()),
                }
            }
        };
        #[cfg(not(target_os = "linux"))]
        let selection = {
            let dialog = parent_file_dialog(rfd::AsyncFileDialog::new().set_title(title), window);
            async move {
                let result = if let Some(suffix) = suffix {
                    dialog.add_filter(title, &[suffix]).pick_file().await
                } else {
                    dialog.pick_folder().await
                };
                Ok::<_, String>(result.map(|file| file.path().to_owned()))
            }
        };
        cx.spawn_in(window, async move |this, cx| {
            let selected = selection.await;
            let _ = this.update_in(cx, move |this, window, cx| {
                this.picker_open = false;
                let selected = match selected {
                    Ok(selected) => selected,
                    Err(error) => {
                        this.message = error;
                        cx.notify();
                        return;
                    }
                };
                if let Some(path) = selected {
                    match kind {
                        Picker::Pack => this.review_pack(path, window, cx),
                        Picker::Migration => this.review_migration(path, window, cx),
                        Picker::Client => {
                            let profile = profile.expect("client picker has an owning profile");
                            let id = profile.id;
                            this.work(
                                Some(profile),
                                "Verifying client JAR",
                                TaskPolicy::VerifyClientJar,
                                false,
                                cx,
                                move |root, _| {
                                    let file = carbon_vanilla::open_client_file(&path)?;
                                    carbon_vanilla::import_client(&root, id, file)?;
                                    data::inspect(&root, id, true).map(|report| Outcome::Inspected(report, "Client JAR verified and added to the shared cache."))
                                },
                            );
                        }
                        Picker::Java => {
                            let (Some(profile), Some(digest)) = (profile, digest) else { return };
                            let id = profile.id;
                            this.work(Some(profile), "Checking selected Java folder", TaskPolicy::SelectJava, false, cx, move |root, _| {
                                let metadata = carbon_vanilla::prepare(&root, id, true)?;
                                if metadata.metadata_sha1 != digest {
                                    return Err("The instance version changed. Check setup before choosing Java.".into());
                                }
                                carbon_setup::select_java_home(&root, metadata, path)
                                    .map(|report| Outcome::Inspected(report, "Java folder verified and selected for this instance."))
                            });
                        }
                    }
                } else {
                    this.message = "Selection cancelled.".into();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn review_pack(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let work = cx
            .background_executor()
            .spawn(async move { carbon_pack::review_file(&path).map(|review| (path, review)) });
        self.picker_open = true;
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, move |this, window, cx| {
                this.picker_open = false;
                match result {
                    Ok((path, review)) => {
                        popup::open(this, popup::Kind::ImportPack(path, review), window, cx)
                    }
                    Err(error) => {
                        this.message = error;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn review_migration(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let work = cx
            .background_executor()
            .spawn(async move { popup::MigrationDialog::review(path) });
        self.picker_open = true;
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, move |this, window, cx| {
                this.picker_open = false;
                match result {
                    Ok(dialog) => {
                        popup::open(this, popup::Kind::Migration(Box::new(dialog)), window, cx)
                    }
                    Err(error) => this.message = error,
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_icon_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.personal else { return };
        match carbon_profiles::existing_profile(&self.root.path, id) {
            Ok(Some(profile)) => {
                if let Some(row) = self.profiles.iter_mut().find(|row| row.id == id) {
                    row.icon_id.clone_from(&profile.icon_id);
                }
                popup::open(self, popup::Kind::Icon(profile), window, cx);
            }
            Ok(None) => self.message = "This instance is unavailable. Reload the library.".into(),
            Err(error) => self.message = error,
        }
        cx.notify();
    }

    fn editor(&mut self, mode: popup::Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.popup.is_some() || self.profile_issue.is_some() {
            return;
        }
        let profile = (mode != popup::Mode::Create)
            .then(|| self.selected_profile().cloned())
            .flatten();
        if mode != popup::Mode::Create && profile.is_none() {
            return;
        }
        if mode == popup::Mode::Clone && profile.as_ref().is_some_and(|p| p.imported_pack.is_some())
        {
            return;
        }
        popup::open(self, popup::Kind::Profile(mode, profile), window, cx);
    }

    fn primary_label(profile: &Profile) -> &'static str {
        if profile.server_address.is_some() {
            "Review join"
        } else {
            "Play"
        }
    }

    fn activate_primary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup.is_some() || self.picker_open {
            return;
        }
        self.show_surface(Surface::Library, window, cx);
        self.tab = Tab::Overview;
        let focus = if self
            .selected_profile()
            .is_some_and(|profile| profile.server_address.is_some())
        {
            self.server_focus.clone()
        } else {
            self.task_focus.clone()
        };
        window.on_next_frame(move |window, _| focus.focus(window));
        cx.notify();
    }

    fn open_targets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup.is_some() || self.picker_open || self.profile_issue.is_some() {
            return;
        }
        let Some(profile) = self
            .selected_profile()
            .filter(|profile| profile.server_address.is_none())
        else {
            return;
        };
        let id = profile.id;
        match carbon_profiles::instance_targets(&self.root.path, id) {
            Ok(targets) => popup::open(self, popup::Kind::Targets(id, targets), window, cx),
            Err(error) => {
                self.message = error;
                self.last_activity = Some(ActivityTarget::Personal(id));
                if let Ok(profile) = carbon_profiles::server_profile(&self.root.path, id) {
                    self.refresh_server_binding(profile);
                }
                cx.notify();
            }
        }
    }

    fn server_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.popup.is_some() || self.profile_issue.is_some() {
            return;
        }
        let Some(id) = self.selected_profile().map(|profile| profile.id) else {
            return;
        };
        match carbon_profiles::server_profile(&self.root.path, id) {
            Ok(profile) => popup::open(self, popup::Kind::Server(profile), window, cx),
            Err(error) => {
                self.message = error;
                self.last_activity = Some(ActivityTarget::Personal(id));
                cx.notify();
            }
        }
    }

    fn refresh_server_binding(&mut self, updated: Profile) {
        if let Some(current) = self
            .profiles
            .iter_mut()
            .find(|profile| profile.id == updated.id)
        {
            current.server_address = updated.server_address;
        }
    }

    fn server_saved(
        &mut self,
        updated: carbon_profiles::ServerBindingUpdate,
        cx: &mut Context<Self>,
    ) {
        self.message = updated.message().into();
        let id = updated.profile.id;
        self.last_activity = Some(ActivityTarget::Personal(id));
        self.refresh_server_binding(updated.profile);
        self.load_worlds(cx);
        self.targets.remove(&id);
        self.load_targets(id, cx);
        cx.notify();
    }

    fn copy_server(&mut self, cx: &mut Context<Self>) {
        let Some(profile) = self.selected_profile() else {
            return;
        };
        let id = profile.id;
        let Some(address) = profile.server_address.clone() else {
            return;
        };
        match carbon_profiles::server_profile(&self.root.path, id) {
            Ok(profile) if profile.server_address.as_ref() == Some(&address) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(address.to_string()));
                self.message = "Server address copy requested.".into();
            }
            Ok(profile) => {
                self.message = if profile.server_address.is_some() {
                    "The server address changed. Review the updated address before copying.".into()
                } else {
                    "The server address was removed in another window.".into()
                };
                self.refresh_server_binding(profile);
            }
            Err(error) => self.message = error,
        }
        self.last_activity = Some(ActivityTarget::Personal(id));
        cx.notify();
    }

    fn set_profiles(&mut self, profiles: Vec<Profile>, id: Uuid, cx: &mut Context<Self>) {
        self.setup.remove(&id);
        self.targets.clear();
        self.profiles = profiles;
        self.load_worlds(cx);
        self.last_activity = Some(ActivityTarget::Personal(id));
        self.message = "Instance saved.".to_owned();
        self.choose_personal(id, cx);
        self.remember_recent(id);
    }

    fn pack_imported(
        &mut self,
        profile: Profile,
        profiles: Result<Vec<Profile>, String>,
        cx: &mut Context<Self>,
    ) {
        let id = profile.id;
        match profiles {
            Ok(profiles) => {
                self.set_profiles(profiles, id, cx);
                self.message =
                    "Pack imported. Review the instance's remaining requirements.".into();
            }
            Err(error) => {
                if !self.profiles.iter().any(|profile| profile.id == id) {
                    self.profiles.push(profile);
                }
                self.choose_personal(id, cx);
                self.profile_issue = Some(error);
                self.message = "Pack imported. Reload the library to resume editing.".into();
            }
        }
    }

    fn migration_imported(
        &mut self,
        profile: Profile,
        profiles: Result<Vec<Profile>, String>,
        cx: &mut Context<Self>,
    ) {
        let id = profile.id;
        match profiles {
            Ok(profiles) => {
                self.set_profiles(profiles, id, cx);
                self.message =
                    "Instance imported. Review the instance's remaining requirements.".into();
            }
            Err(error) => {
                if !self.profiles.iter().any(|profile| profile.id == id) {
                    self.profiles.push(profile);
                }
                self.choose_personal(id, cx);
                self.profile_issue = Some(error);
                self.message = "Instance imported. Reload the library to resume editing.".into();
            }
        }
    }

    fn interaction_timer(&self, phase: InteractionPhase) -> Option<InteractionTimer> {
        InteractionTimer::start(phase, self.responsiveness && self.interactions_ready)
    }

    /// Emit a `scroll` marker for the frame that first presents a new offset.
    /// The elapsed value is the interval since the previous frame that
    /// presented a different offset, which is the app-side spacing of wheel,
    /// key and `ScrollIntoView` scroll frames. A gap longer than
    /// `SCROLL_SAMPLE_WINDOW` starts a new burst and is not reported, so idle
    /// time between gestures never looks like latency.
    fn commit_scroll_marker(&mut self) {
        if !(self.responsiveness && self.interactions_ready) {
            return;
        }
        let offsets = (self.library_scroll.offset(), self.detail_scroll.offset());
        if offsets == self.scroll_offsets {
            return;
        }
        let now = Instant::now();
        self.scroll_offsets = offsets;
        if let Some(previous) = self.scroll_changed_at.replace(now) {
            let gap = now - previous;
            if gap <= SCROLL_SAMPLE_WINDOW {
                emit_interaction_marker(InteractionPhase::Scroll, gap);
            }
        }
    }

    fn frame_ready(&mut self, window: &mut Window) {
        self.finish_search_marker();
        self.commit_scroll_marker();
        if self.profiles.is_empty() || self.selected_profile().is_none() {
            return;
        }
        if let Some((began, destination)) = self.readiness.take() {
            window.on_next_frame(move |_, _| {
                let marker = format!("CARBON_LIBRARY_READY {}\n", began.elapsed().as_millis());
                print!("{marker}");
                let _ = std::io::stdout().flush();
                if let Some(path) = destination {
                    match std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&path)
                    {
                        Ok(mut file) => {
                            if let Err(error) = file.write_all(marker.as_bytes()) {
                                eprintln!(
                                    "Could not write the readiness file {}: {error}",
                                    path.display()
                                );
                            }
                        }
                        Err(error) => eprintln!(
                            "Could not create the readiness file {}: {error}",
                            path.display()
                        ),
                    }
                }
            });
        }
    }
}

/// Environment switch for the app-side responsiveness markers. It is read once
/// at startup; an ordinary launch creates no timer and prints nothing.
const RESPONSIVENESS_ENV: &str = "CARBON_RESPONSIVENESS";

/// Longest frame-to-frame gap still treated as part of one scroll burst.
const SCROLL_SAMPLE_WINDOW: Duration = Duration::from_secs(1);

/// The interaction phases reported by `CARBON_INTERACTION` lines. These names
/// are part of the marker contract consumed by the responsiveness harness.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum InteractionPhase {
    SearchIdle,
    SearchLoaded,
    Selection,
    Scroll,
    ProgressRepaint,
    CancelAck,
}

impl InteractionPhase {
    const fn name(self) -> &'static str {
        match self {
            Self::SearchIdle => "search-idle",
            Self::SearchLoaded => "search-loaded",
            Self::Selection => "selection",
            Self::Scroll => "scroll",
            Self::ProgressRepaint => "progress-repaint",
            Self::CancelAck => "cancel-ack",
        }
    }

    #[cfg(test)]
    const ALL: [Self; 6] = [
        Self::SearchIdle,
        Self::SearchLoaded,
        Self::Selection,
        Self::Scroll,
        Self::ProgressRepaint,
        Self::CancelAck,
    ];

    #[cfg(test)]
    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|phase| phase.name() == name)
    }
}

/// True when the responsiveness markers are switched on for this process.
fn responsiveness_enabled() -> bool {
    std::env::var_os(RESPONSIVENESS_ENV).is_some_and(|value| value.to_str() == Some("1"))
}

fn format_interaction_marker(phase: InteractionPhase, elapsed: Duration) -> String {
    format!(
        "CARBON_INTERACTION {} {}\n",
        phase.name(),
        elapsed.as_millis()
    )
}

#[cfg(test)]
fn parse_interaction_marker(line: &str) -> Option<(InteractionPhase, u128)> {
    let line = line.trim_end_matches(['\r', '\n']);
    let (prefix, rest) = line.split_once(' ')?;
    if prefix != "CARBON_INTERACTION" {
        return None;
    }
    let (name, millis) = rest.split_once(' ')?;
    Some((InteractionPhase::from_name(name)?, millis.parse().ok()?))
}

fn emit_interaction_marker(phase: InteractionPhase, elapsed: Duration) {
    print!("{}", format_interaction_marker(phase, elapsed));
    let _ = std::io::stdout().flush();
}

/// Times one main-thread interaction segment. The marker fires when the timer
/// drops, so the measured work is the commit itself and the line is printed
/// before the next paint.
struct InteractionTimer {
    phase: InteractionPhase,
    started: Instant,
}

impl InteractionTimer {
    fn start(phase: InteractionPhase, enabled: bool) -> Option<Self> {
        enabled.then(|| Self {
            phase,
            started: Instant::now(),
        })
    }
}

impl Drop for InteractionTimer {
    fn drop(&mut self) {
        emit_interaction_marker(self.phase, self.started.elapsed());
    }
}

fn pack_has_requirements(profile: &Profile) -> bool {
    profile
        .imported_pack
        .as_ref()
        .is_some_and(|pack| pack.loader.is_some() || pack.pending_files > 0)
}

fn is_narrow(window: &Window) -> bool {
    f32::from(window.viewport_size().width) < layout::COMPACT_MIN_WIDTH
}

/// Escape returns to the detail pane only when a keyboard search started there
/// and the library replaced it in a compact one-pane layout.
fn back_returns_to_detail(search_back_to_detail: bool, show_detail: bool, narrow: bool) -> bool {
    search_back_to_detail && !show_detail && narrow
}

/// Captures the pre-Find query only when a keyboard search is starting from a
/// compact detail pane. The saved query is restored when that temporary Find is
/// dismissed with Back.
fn temporary_find_saved_query(
    entering_temporary_find: bool,
    current_query: &str,
) -> Option<String> {
    entering_temporary_find.then(|| current_query.to_owned())
}

#[cfg(windows)]
fn parent_file_dialog(dialog: rfd::AsyncFileDialog, window: &Window) -> rfd::AsyncFileDialog {
    use raw_window_handle::{
        DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
    };

    struct Owner<'a>(&'a Window);

    impl HasWindowHandle for Owner<'_> {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            HasWindowHandle::window_handle(self.0)
        }
    }

    impl HasDisplayHandle for Owner<'_> {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            // GPUI 0.2.2 does not implement this on Windows. The Windows display
            // handle is empty and can be constructed without borrowing native state.
            Ok(DisplayHandle::windows())
        }
    }

    dialog.set_parent(&Owner(window))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn parent_file_dialog(dialog: rfd::AsyncFileDialog, window: &Window) -> rfd::AsyncFileDialog {
    dialog.set_parent(window)
}

fn argument_value(
    args: &[std::ffi::OsString],
    flag: &str,
) -> anyhow::Result<Option<std::ffi::OsString>> {
    let Some(index) = args.iter().position(|argument| argument == flag) else {
        return Ok(None);
    };
    let value = args
        .get(index + 1)
        .filter(|value| value.to_str().is_none_or(|text| !text.starts_with("--")));
    value.cloned().map(Some).ok_or_else(|| {
        anyhow::anyhow!("{flag} requires a value. See docs/dev-fixtures.md for the named sets.")
    })
}

#[cfg(feature = "dev-account-simulation")]
fn simulation_startup_precheck(fixture_root: Option<&std::path::Path>) -> anyhow::Result<()> {
    if !cfg!(debug_assertions) {
        anyhow::bail!("--dev-account-simulation is restricted to a debug or test build.");
    }
    if fixture_root.is_none() {
        anyhow::bail!(
            "--dev-account-simulation requires an explicit --fixture-root; implicit default fixture roots are only for ordinary fixture seeding."
        );
    }
    Ok(())
}

#[cfg(not(feature = "dev-account-simulation"))]
fn simulation_startup_precheck(_: Option<&std::path::Path>) -> anyhow::Result<()> {
    anyhow::bail!(
        "--dev-account-simulation requires a build with the non-default dev-account-simulation feature."
    )
}

#[cfg(feature = "dev-account-simulation")]
fn simulated_account_mode(
    root: &std::path::Path,
    removal_failure: bool,
) -> anyhow::Result<AccountMode> {
    let session = dev_account_simulation::prepare(root, removal_failure)?;
    Ok(AccountMode::simulated(session))
}

#[cfg(not(feature = "dev-account-simulation"))]
fn simulated_account_mode(_: &std::path::Path, _: bool) -> anyhow::Result<AccountMode> {
    anyhow::bail!(
        "--dev-account-simulation requires a build with the non-default dev-account-simulation feature."
    )
}

fn account_mode_for(
    simulation: bool,
    removal_failure: bool,
    root: &std::path::Path,
) -> anyhow::Result<AccountMode> {
    if simulation {
        simulated_account_mode(root, removal_failure)
    } else {
        Ok(AccountMode::production())
    }
}

fn main() -> anyhow::Result<()> {
    #[cfg(windows)]
    shell::configure_renderer();
    let began = Instant::now();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let comparison = args.iter().any(|a| a == "--comparison-review");
    let temporary = comparison || args.iter().any(|a| a == "--temporary-review");
    let seed = comparison || args.iter().any(|a| a == "--seed-review");
    let ready_file = args
        .windows(2)
        .find(|pair| pair[0] == "--ready-file")
        .map(|pair| PathBuf::from(&pair[1]));
    let fixture_root = argument_value(&args, "--fixture-root")?.map(PathBuf::from);
    let fixture_set = argument_value(&args, "--seed-fixtures")?;
    let reset_fixtures = args.iter().any(|a| a == "--reset-fixtures");
    let seed_only = args.iter().any(|a| a == "--seed-only");
    let fixture_activity = args.iter().any(|a| a == "--fixture-activity");
    let dev_account_simulation = args.iter().any(|a| a == "--dev-account-simulation");
    let dev_account_removal_failure = args.iter().any(|a| a == "--dev-account-removal-failure");
    if dev_account_removal_failure && !dev_account_simulation {
        anyhow::bail!("--dev-account-removal-failure requires --dev-account-simulation.");
    }
    if reset_fixtures && fixture_set.is_none() {
        anyhow::bail!(
            "--reset-fixtures requires --seed-fixtures <default|empty|large|faults|migration>."
        );
    }
    if seed_only && fixture_set.is_none() {
        anyhow::bail!(
            "--seed-only requires --seed-fixtures <default|empty|large|faults|migration>."
        );
    }
    if seed_only && fixture_activity {
        anyhow::bail!("--fixture-activity requires opening the window, not --seed-only.");
    }
    if (fixture_set.is_some() || fixture_root.is_some()) && (comparison || temporary || seed) {
        anyhow::bail!(
            "--fixture-root and --seed-fixtures are separate from --comparison-review, --temporary-review and --seed-review."
        );
    }
    if dev_account_simulation {
        simulation_startup_precheck(fixture_root.as_deref())?;
        if comparison || temporary || seed {
            anyhow::bail!(
                "--dev-account-simulation is separate from --comparison-review, --temporary-review and --seed-review."
            );
        }
        if seed_only {
            anyhow::bail!("--dev-account-simulation requires opening the window, not --seed-only.");
        }
    }
    // Never-merge hosted evidence hook. Use only the separately seeded fixture.
    let support_preview_seed = match std::env::var("CARBON_SUPPORT_PREVIEW_FIXTURE").as_deref() {
        Err(std::env::VarError::NotPresent) => false,
        Ok("populated") => {
            let fixture = fixture_root
                .as_deref()
                .context("Expected an explicit support fixture root")?;
            let root = dev_fixtures::guard(fixture)?.path;
            let runner_temp =
                PathBuf::from(std::env::var_os("RUNNER_TEMP").context("Missing runner scratch")?)
                    .canonicalize()?;
            let private = root.parent().context("Missing private fixture parent")?;
            let name = private
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            let nonce = name.strip_prefix("carbon-support-").unwrap_or_default();
            anyhow::ensure!(
                cfg!(all(windows, target_arch = "x86_64"))
                    && std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
                    && std::env::var("GITHUB_EVENT_NAME").as_deref() == Ok("workflow_dispatch")
                    && std::env::var("HOST_ENVIRONMENT").as_deref() == Ok("github-hosted")
                    && std::env::var("GITHUB_REPOSITORY").as_deref()
                        == Ok("carbon-mine/carbon-desktop")
                    && std::env::var("GITHUB_REF").as_deref()
                        == Ok("refs/heads/codex/cdesk52-hosted-preview-focus-evidence")
                    && fixture_set.is_none()
                    && !dev_account_simulation
                    && root.file_name().is_some_and(|leaf| leaf == "fixture")
                    && private.parent() == Some(runner_temp.as_path())
                    && nonce.len() == 32
                    && nonce.bytes().all(|byte| byte.is_ascii_hexdigit())
                    && dev_fixtures::reopen_set(&root)? == dev_fixtures::Set::Default,
                "Support preview evidence requires the guarded hosted fixture"
            );
            true
        }
        _ => anyhow::bail!("Unknown support preview evidence control"),
    };
    // Capture-only: allow window resizing for deterministic screenshot capture.
    // Must never be set by an installed build. Requires explicit --fixture-root.
    let screenshot_mode = fixture_root.is_some()
        && std::env::var_os("CARBON_README_SCREENSHOT").is_some_and(|value| value == "1");
    let (data, start, account_mode) = if let Some(set) = fixture_set {
        let set = dev_fixtures::Set::parse(
            set.to_str()
                .context("--seed-fixtures must be a UTF-8 set name")?,
        )?;
        if fixture_activity {
            dev_fixtures::require_large_for_activity(Some(set))?;
        }
        let root = match fixture_root {
            Some(root) => root,
            None => dev_fixtures::default_root(set)?,
        };
        let (root, marker) = dev_fixtures::prepare(&root, set, reset_fixtures)?;
        eprintln!(
            "Seeded '{}' development fixtures ({} rows) at {}",
            marker.set.as_str(),
            marker.rows.len(),
            root.display()
        );
        if seed_only {
            return Ok(());
        }
        let account_mode =
            account_mode_for(dev_account_simulation, dev_account_removal_failure, &root)?;
        (
            DataRoot::at(root),
            if set.starts_in_library() {
                Surface::Library
            } else {
                Surface::Home
            },
            account_mode,
        )
    } else if let Some(root) = fixture_root {
        let root = dev_fixtures::guard(&root)?.path;
        let set = dev_fixtures::reopen_set(&root)?;
        if fixture_activity {
            dev_fixtures::require_large_for_activity(Some(set))?;
        }
        let start = if set.starts_in_library() {
            Surface::Library
        } else {
            Surface::Home
        };
        let account_mode =
            account_mode_for(dev_account_simulation, dev_account_removal_failure, &root)?;
        (DataRoot::at(root), start, account_mode)
    } else {
        if fixture_activity {
            dev_fixtures::require_large_for_activity(None)?;
        }
        // The seeded comparison launch is the direct, automation-friendly Library
        // entry. Ordinary launches open Home first and keep Library one tab away.
        let start = if comparison {
            Surface::Library
        } else {
            Surface::Home
        };
        (
            DataRoot::open(temporary, seed, comparison)?,
            start,
            AccountMode::production(),
        )
    };
    // Existing comparison and README-capture harnesses are instance-first and
    // operate on disposable or fixture-owned roots. Keep their established
    // entry state deterministic; ordinary and fixture-preview launches retain
    // the Worlds default.
    if (comparison || temporary || screenshot_mode)
        && let Err(error) = carbon_profiles::set_library_mode(&data.path, LibraryMode::Instances)
    {
        eprintln!("Could not set the instance-first automation mode: {error}");
    }
    let app = Application::new().with_assets(icons::Assets);
    app.run(move |cx: &mut App| {
        gpui_component::init(cx);
        cx.bind_keys([
            KeyBinding::new("ctrl-f", FindInstance, Some("CarbonDesktop")),
            KeyBinding::new("ctrl-n", NewInstance, Some("CarbonDesktop")),
            KeyBinding::new("ctrl-o", ImportPack, Some("CarbonDesktop")),
            KeyBinding::new("ctrl-w", shell::CloseLauncher, Some("CarbonDesktop")),
            KeyBinding::new("escape", Back, Some("CarbonDesktop")),
            KeyBinding::new("alt-left", HistoryBack, Some("CarbonDesktop")),
            KeyBinding::new("f6", FocusActivity, Some("CarbonDesktop")),
            KeyBinding::new("escape", popup::Close, Some("CarbonPopup")),
            KeyBinding::new("enter", popup::Save, Some("CarbonPopup")),
        ]);
        shell::bind_menu_keys(cx);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let (initial, display_id) = shell::initial_bounds(&data.path, cx);
        #[cfg(target_os = "linux")]
        let fitted_size = initial.get_bounds().size;
        cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Carbon Desktop · GPUI".into()),
                    ..Default::default()
                }),
                window_bounds: Some(initial),
                display_id,
                is_resizable: screenshot_mode,
                // A fixed window cannot be resized by its user, and the Windows
                // minimum-track hint is applied while WM_DPICHANGED still reports
                // the previous monitor's non-client metrics. That grew the window
                // by the old frame depth after a mixed-DPI move. Linux keeps the
                // hint because compositors may otherwise ignore the fixed size.
                window_min_size: if screenshot_mode || cfg!(windows) {
                    None
                } else {
                    Some(initial.get_bounds().size)
                },
                window_decorations: Some(WindowDecorations::Server),
                app_id: Some("dev.carbonmine.gpui".into()),
                show: !cfg!(windows),
                focus: !cfg!(windows),
                ..Default::default()
            },
            |window, cx| {
                shell::configure_main_window(window, screenshot_mode);
                popup::set_app_icon(window);
                let view = cx.new(|cx| {
                    #[cfg(target_os = "linux")]
                    shell::keep_main_windowed(window, fitted_size, cx);
                    let launcher = Launcher::new(
                        data,
                        (began, ready_file),
                        start,
                        account_mode,
                        fixture_activity,
                        window,
                        cx,
                    );
                    if support_preview_seed {
                        for index in 0..24 {
                            launcher.diagnostics.record_code(
                                1_700_000_000_000 + index,
                                carbon_diagnostics::DiagnosticCode::JvmReady,
                            );
                        }
                    }
                    launcher
                });
                let weak = view.downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    weak.update(cx, |view, cx| view.allow_close(window, cx))
                        .unwrap_or(true)
                });
                let root = cx.new(|cx| Root::new(view, window, cx));
                #[cfg(windows)]
                window.activate_window();
                root
            },
        )
        .expect("Open Carbon Desktop GPUI");
        cx.activate(true);
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(feature = "dev-account-simulation"))]
    #[test]
    fn simulated_account_mode_is_refused_without_the_feature() {
        let root = tempfile::tempdir().unwrap();
        assert!(account_mode_for(true, false, root.path()).is_err());
        assert!(account_mode_for(false, false, root.path()).is_ok());
    }

    #[test]
    fn simulated_startup_rejects_a_missing_explicit_root() {
        assert!(simulation_startup_precheck(None).is_err());
    }

    #[test]
    fn owned_sample_runs_keep_other_instances_untouched() {
        let own = Uuid::new_v4();
        let other = Uuid::new_v4();
        let state = |run, instance| carbon_session::RunState {
            run,
            instance,
            phase: carbon_session::RunPhase::Running,
        };
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let runs = [
            state(first, own),
            state(second, other),
            state(Uuid::new_v4(), own),
        ];
        assert_eq!(
            Launcher::owned_sample_runs(&runs, own),
            vec![first, runs[2].run]
        );
        assert_eq!(
            Launcher::owned_sample_runs(&runs, Uuid::new_v4()),
            Vec::<Uuid>::new()
        );
    }

    #[test]
    fn rail_width_stays_within_the_reviewed_bounds() {
        assert_eq!(clamp_rail_width(0.), RAIL_MIN_WIDTH);
        assert_eq!(clamp_rail_width(120.), RAIL_MIN_WIDTH);
        assert_eq!(clamp_rail_width(236.), 236.);
        assert_eq!(clamp_rail_width(400.), RAIL_MAX_WIDTH);
        assert!((RAIL_MIN_WIDTH..=RAIL_MAX_WIDTH).contains(&RAIL_DEFAULT_WIDTH));
    }

    #[test]
    fn a_data_pack_read_cannot_replace_a_newer_world_or_refresh() {
        let instance = Uuid::new_v4();
        let world = WorldId::new(instance, "Valley");
        let request = Uuid::new_v4();
        let mut read = WorldPacksRead {
            world: world.clone(),
            request,
            result: None,
        };
        assert!(!read.finish(
            &WorldId::new(instance, "Peaks"),
            request,
            Err("old world".into())
        ));
        assert!(!read.finish(
            &WorldId::new(Uuid::new_v4(), "Valley"),
            request,
            Err("other instance".into())
        ));
        assert!(!read.finish(&world, Uuid::new_v4(), Err("older request".into())));
        assert!(read.result.is_none());
        assert!(read.finish(&world, request, Err("latest".into())));
        assert!(!read.finish(&world, request, Err("duplicate".into())));
        assert_eq!(read.result, Some(Err("latest".into())));
    }

    #[test]
    fn rail_keyboard_resize_clamps_and_resets() {
        assert_eq!(
            rail_width_for_key(RAIL_DEFAULT_WIDTH, "left", false),
            Some(RAIL_DEFAULT_WIDTH - RAIL_STEP)
        );
        assert_eq!(
            rail_width_for_key(RAIL_DEFAULT_WIDTH, "right", true),
            Some(RAIL_DEFAULT_WIDTH + RAIL_STEP_LARGE)
        );
        assert_eq!(
            rail_width_for_key(RAIL_DEFAULT_WIDTH, "home", false),
            Some(RAIL_MIN_WIDTH)
        );
        assert_eq!(
            rail_width_for_key(RAIL_DEFAULT_WIDTH, "end", false),
            Some(RAIL_MAX_WIDTH)
        );
        assert_eq!(
            rail_width_for_key(200., "enter", false),
            Some(RAIL_DEFAULT_WIDTH)
        );
        assert_eq!(
            rail_width_for_key(200., "space", false),
            Some(RAIL_DEFAULT_WIDTH)
        );
        assert_eq!(rail_width_for_key(200., "tab", false), None);

        let mut width = RAIL_DEFAULT_WIDTH;
        for _ in 0..40 {
            width = rail_width_for_key(width, "left", true).unwrap();
        }
        assert_eq!(width, RAIL_MIN_WIDTH);
        for _ in 0..40 {
            width = rail_width_for_key(width, "right", true).unwrap();
        }
        assert_eq!(width, RAIL_MAX_WIDTH);
    }

    #[test]
    fn late_inventory_completion_preserves_a_newer_result() {
        let obsolete = Uuid::new_v4();
        let current = Uuid::new_v4();
        let mut entry = TargetsState::Loading(current);
        assert!(!entry.complete(obsolete, Err("old read".into())));
        assert!(entry.complete(current, Err("current read".into())));
        assert!(!entry.complete(obsolete, Err("old read".into())));
        assert!(matches!(entry, TargetsState::Error(message) if message == "current read"));
    }

    #[test]
    fn late_content_completion_preserves_a_newer_profile_result() {
        let obsolete = Uuid::new_v4();
        let current = Uuid::new_v4();
        let request = Uuid::new_v4();
        let scan = || ContentScan {
            packs: Ok(ContentInventory {
                game_root: carbon_profiles::ContentRootState::Missing,
                folders: Vec::new(),
            }),
            mods: Err(carbon_content::ContentError::Busy),
        };
        let mut entry = ContentState::Loading {
            profile: current,
            request,
        };
        assert!(!entry.complete(obsolete, request, scan()));
        assert!(!entry.complete(current, Uuid::new_v4(), scan()));
        assert!(entry.complete(current, request, scan()));
        assert!(!entry.complete(current, request, scan()));
        assert!(matches!(
            entry,
            ContentState::Ready { profile, scan }
                if profile == current
                    && scan.packs.is_ok()
                    && matches!(scan.mods, Err(carbon_content::ContentError::Busy))
        ));
    }

    #[test]
    fn compact_search_returns_to_detail_only_from_its_origin() {
        assert!(back_returns_to_detail(true, false, true));
        assert!(!back_returns_to_detail(true, false, false));
        assert!(!back_returns_to_detail(true, true, true));
        assert!(!back_returns_to_detail(false, false, true));
    }

    #[test]
    fn compact_temporary_find_back_restores_pre_find_query() {
        assert_eq!(
            temporary_find_saved_query(true, "fabric"),
            Some("fabric".to_owned())
        );
        assert_eq!(temporary_find_saved_query(true, ""), Some(String::new()));
        assert_eq!(temporary_find_saved_query(false, "sky"), None);

        let saved = Some("fabric".to_owned());
        assert_eq!(
            back_returns_to_detail(true, false, true)
                .then(|| saved.clone())
                .flatten(),
            Some("fabric".to_owned())
        );
        assert_eq!(
            back_returns_to_detail(true, false, false)
                .then(|| saved.clone())
                .flatten(),
            None
        );
        assert_eq!(
            back_returns_to_detail(true, true, true)
                .then(|| saved.clone())
                .flatten(),
            None
        );
    }

    #[test]
    fn every_live_phase_has_a_player_facing_status() {
        use carbon_session::RunPhase;
        let phases = [
            RunPhase::Starting,
            RunPhase::Running,
            RunPhase::Stopping,
            RunPhase::Draining,
            RunPhase::Finishing,
            RunPhase::Finished,
        ];
        for phase in phases {
            let label = phase_label(phase);
            assert!(!label.is_empty());
            assert!(label.ends_with('…') || label.ends_with('.'));
        }
    }

    #[test]
    fn run_status_follows_observed_phases_and_keeps_the_terminal_record() {
        use carbon_session::{RunEnd, RunOutcome, RunPhase, RunState, RunUpdate};
        let run = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let state = |phase| {
            RunUpdate::State(RunState {
                run,
                instance,
                phase,
            })
        };
        let mut sample = SampleRun::default();
        assert_eq!(sample.status(), None);

        assert!(sample.record(state(RunPhase::Starting)));
        assert_eq!(
            sample.status().as_deref(),
            Some("Starting the protected sample in its isolated window…")
        );
        assert!(!sample.record(state(RunPhase::Starting)));
        assert!(sample.record(state(RunPhase::Running)));
        assert_eq!(
            sample.status().as_deref(),
            Some("The protected sample is running in its isolated window.")
        );
        assert!(sample.record(state(RunPhase::Draining)));
        assert_eq!(
            sample.status().as_deref(),
            Some("Waiting for the protected sample's processes to exit…")
        );

        assert!(sample.record(RunUpdate::Finished(RunOutcome {
            run,
            instance,
            end: RunEnd::StopRequested,
            drained: Some(true),
            resource_limit: None,
        })));
        let terminal = sample.status();
        assert_eq!(
            terminal.as_deref(),
            Some("The protected sample stopped after your request.")
        );
        assert_eq!(sample.summary(), terminal);
        assert!(sample.closed);

        // A stale state update cannot replace the settled terminal record.
        assert!(sample.record(state(RunPhase::Running)));
        assert_eq!(sample.status(), terminal);
    }

    #[test]
    fn a_bound_run_without_a_retained_record_is_reported_as_unknown() {
        let sample = SampleRun {
            run: Some(Uuid::new_v4()),
            closed: true,
            ..SampleRun::default()
        };
        assert_eq!(
            sample.status().as_deref(),
            Some("The protected sample ended without a retained outcome.")
        );
    }

    #[test]
    fn terminal_outcome_never_claims_more_than_the_record_holds() {
        use carbon_session::{RunEnd, RunOutcome};
        let outcome = |end, drained| RunOutcome {
            run: Uuid::new_v4(),
            instance: Uuid::new_v4(),
            end,
            drained,
            resource_limit: None,
        };
        assert_eq!(
            end_label(&outcome(RunEnd::Completed, Some(true))),
            "The protected sample completed."
        );
        assert_eq!(
            end_label(&outcome(RunEnd::StopRequested, Some(true))),
            "The protected sample stopped after your request."
        );
        assert_eq!(
            end_label(&outcome(RunEnd::StopRequested, Some(false))),
            "The protected sample stopped after your request. Remaining processes were closed."
        );
        assert_eq!(
            end_label(&outcome(RunEnd::StopForced, Some(true))),
            "The protected sample did not close in time, so Carbon ended it."
        );
        assert_eq!(
            end_label(&outcome(RunEnd::SampleFailed, Some(true))),
            "The protected sample exited after reporting a failure of its own."
        );
        assert_eq!(
            end_label(&outcome(RunEnd::SampleFailed, None)),
            "The protected sample exited after reporting a failure of its own. Its process boundary could not be observed."
        );
        assert_eq!(
            end_label(&outcome(RunEnd::Completed, None)),
            "The protected sample completed. Its process boundary could not be observed."
        );
        assert_eq!(
            end_label(&outcome(RunEnd::Unsettled, None)),
            "The protected sample ended without a confirmed outcome."
        );
        // A boundary refusal is named without exposing the payload or its paths.
        let refused = RunOutcome {
            run: Uuid::new_v4(),
            instance: Uuid::new_v4(),
            end: RunEnd::Completed,
            drained: Some(true),
            resource_limit: Some(carbon_session::ResourceLimit::ActiveProcess),
        };
        assert_eq!(
            end_label(&refused),
            "The protected sample completed. Its process boundary refused a process the sample tried to start."
        );
    }

    #[test]
    fn a_requested_exit_waits_for_a_confirmed_empty_boundary() {
        use carbon_session::{RunEnd, RunOutcome};
        let run = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let record = |end, drained| RunOutcome {
            run,
            instance,
            end,
            drained,
            resource_limit: None,
        };
        let settled = |outcome| SampleRun {
            run: Some(run),
            outcome: Some(outcome),
            closed: true,
            ..SampleRun::default()
        };

        // A start that never admitted a run has nothing to drain.
        assert!(!SampleRun::default().exit_blocked(None));
        assert!(!SampleRun::default().exit_blocked(Some(instance)));
        assert!(!settled(record(RunEnd::Completed, Some(true))).exit_blocked(None));
        assert!(!settled(record(RunEnd::StopRequested, Some(true))).exit_blocked(None));
        assert!(!settled(record(RunEnd::StopForced, Some(true))).exit_blocked(None));
        // A sample that reported its own failure still left an empty boundary.
        assert!(!settled(record(RunEnd::SampleFailed, Some(true))).exit_blocked(None));
        // A failed post-launch check still observed an empty boundary.
        assert!(!settled(record(RunEnd::Unsettled, Some(true))).exit_blocked(None));
        assert!(settled(record(RunEnd::StopRequested, Some(false))).exit_blocked(None));
        assert!(settled(record(RunEnd::Completed, None)).exit_blocked(None));
        assert!(settled(record(RunEnd::Unsettled, None)).exit_blocked(None));
        // A bound run whose record was never retained cannot confirm anything.
        assert!(
            SampleRun {
                run: Some(run),
                ..SampleRun::default()
            }
            .exit_blocked(None)
        );
    }

    fn setup_with_storage() -> Setup {
        Setup {
            version: "1.20.4".to_owned(),
            inspection: None,
            inspection_request: None,
            plan: None,
            receipt: None,
            storage: Some(GameFileStoreSummary {
                state: carbon_vanilla::GameFileStoreState::Readable,
                generations: carbon_vanilla::StoreGenerationCounts::default(),
                receipts: carbon_vanilla::StoreReceiptCounts::default(),
                objects: carbon_vanilla::StoreObjectCounts::default(),
            }),
            launch_input_review: Some("Previous launch review".to_owned()),
            error: Some("Previous setup error".to_owned()),
        }
    }

    #[test]
    fn read_only_storage_scan_preserves_setup_error_and_launch_review() {
        let id = Uuid::new_v4();
        let other = Uuid::new_v4();
        let mut setups = HashMap::new();
        setups.insert(id, setup_with_storage());
        setups.insert(other, setup_with_storage());

        begin_setup_work(&mut setups, id, "1.20.4", TaskPolicy::StorageScan);

        let setup = &setups[&id];
        assert!(setup.storage.is_none());
        assert_eq!(setup.error.as_deref(), Some("Previous setup error"));
        assert_eq!(
            setup.launch_input_review.as_deref(),
            Some("Previous launch review")
        );
        assert!(setups[&other].storage.is_some());
        assert_eq!(
            setups[&other].error.as_deref(),
            Some("Previous setup error")
        );
        assert_eq!(
            setups[&other].launch_input_review.as_deref(),
            Some("Previous launch review")
        );
    }

    #[test]
    fn shared_store_work_clears_every_snapshot_and_the_acting_setup() {
        let id = Uuid::new_v4();
        let other = Uuid::new_v4();
        let mut setups = HashMap::new();
        setups.insert(id, setup_with_storage());
        setups.insert(other, setup_with_storage());
        let mut store = StoreCoordination::default();

        // Production admits the writer first; admission invalidates every
        // profile's snapshot before the acting setup is updated.
        let admission = store.admit(TaskPolicy::ReviewInstall, &mut setups);
        assert_eq!(admission, StoreAdmission::Write);
        begin_setup_work(&mut setups, id, "1.20.4", TaskPolicy::ReviewInstall);

        assert!(setups.values().all(|setup| setup.storage.is_none()));
        assert!(setups[&id].error.is_none());
        assert!(setups[&id].launch_input_review.is_none());
        // An unrelated setup keeps its error; only the acting setup's error is
        // cleared. A shared-store write still clears every launch review.
        assert_eq!(
            setups[&other].error.as_deref(),
            Some("Previous setup error")
        );
        assert!(setups[&other].launch_input_review.is_none());
    }

    #[test]
    fn every_shared_store_path_is_admitted_as_a_writer() {
        // These are the actions that reach `Store::open` through review,
        // setup/Java checks, preparation, selection and the protected sample.
        let policies = [
            TaskPolicy::ReviewInstall,
            TaskPolicy::CheckSetup,
            TaskPolicy::PrepareManagedJdk,
            TaskPolicy::SelectJava,
            TaskPolicy::VerifyClientJar,
            TaskPolicy::PrepareFiles,
            TaskPolicy::InstallInstance,
            TaskPolicy::InspectSelection,
            TaskPolicy::RunSandbox,
        ];
        for policy in policies {
            let first = Uuid::new_v4();
            let second = Uuid::new_v4();
            let mut setups = HashMap::new();
            setups.insert(first, setup_with_storage());
            setups.insert(second, setup_with_storage());
            let mut store = StoreCoordination::default();

            let admission = store.admit(policy, &mut setups);

            assert!(matches!(admission, StoreAdmission::Write), "{policy:?}");
            assert_eq!(store.epoch, 1, "{policy:?}");
            assert_eq!(store.writers, 1, "{policy:?}");
            assert!(
                setups.values().all(|setup| setup.storage.is_none()),
                "{policy:?}"
            );

            store.finish(admission);
            assert_eq!(store.writers, 0, "{policy:?}");
        }
    }

    #[test]
    fn scan_admission_rejects_prior_and_in_flight_shared_store_writes() {
        let mut setups = HashMap::new();
        setups.insert(Uuid::new_v4(), setup_with_storage());
        let mut store = StoreCoordination::default();

        // A scan admitted before a writer is rejected once that writer starts.
        let before = store.admit(TaskPolicy::StorageScan, &mut setups);
        let writer = store.admit(TaskPolicy::ReviewInstall, &mut setups);
        assert_eq!(
            storage_decision(false, before, &store),
            StorageDecision::DiscardChanged
        );
        assert!(setups.values().all(|setup| setup.storage.is_none()));

        // A scan admitted while the writer is still in flight is rejected even
        // after that writer finishes.
        let overlapping = store.admit(TaskPolicy::StorageScan, &mut setups);
        assert_eq!(
            storage_decision(false, overlapping, &store),
            StorageDecision::DiscardChanged
        );
        store.finish(writer);
        assert_eq!(
            storage_decision(false, overlapping, &store),
            StorageDecision::DiscardChanged
        );

        // Only a scan admitted after every writer has finished is current.
        let after = store.admit(TaskPolicy::StorageScan, &mut setups);
        assert_eq!(
            storage_decision(false, after, &store),
            StorageDecision::Apply
        );
        assert_eq!(
            storage_decision(true, after, &store),
            StorageDecision::Cancelled
        );
    }

    #[test]
    fn setup_and_java_checks_request_a_recheck_but_storage_scans_do_not() {
        for policy in [
            TaskPolicy::CheckSetup,
            TaskPolicy::PrepareManagedJdk,
            TaskPolicy::SelectJava,
            TaskPolicy::VerifyClientJar,
        ] {
            assert!(policy.requires_recheck(), "{policy:?}");
        }
        for policy in [
            TaskPolicy::StorageScan,
            TaskPolicy::ReviewInstall,
            TaskPolicy::PrepareFiles,
            TaskPolicy::InstallInstance,
        ] {
            assert!(!policy.requires_recheck(), "{policy:?}");
        }
    }

    #[test]
    fn storage_only_setup_entry_does_not_block_selection_reinspection() {
        let id = Uuid::new_v4();
        let mut setups = HashMap::new();
        begin_setup_work(&mut setups, id, "1.20.4", TaskPolicy::StorageScan);

        // A storage scan may create an entry before any inspection exists; that
        // must not suppress the automatic selection inspection after a failure.
        assert!(setups[&id].inspection.is_none());
        assert!(!setup_blocks_selection_reinspection(
            setups.get(&id),
            "1.20.4"
        ));
        assert!(!setup_blocks_selection_reinspection(
            setups.get(&id),
            "1.20.5"
        ));
        assert!(!setup_blocks_selection_reinspection(None, "1.20.4"));
    }

    #[test]
    fn storage_snapshot_success_requires_storing_on_matching_instance() {
        let present_id = Uuid::new_v4();
        let missing_id = Uuid::new_v4();
        let mut setups = HashMap::new();
        setups.insert(present_id, setup_with_storage());
        setups.get_mut(&present_id).expect("setup present").storage = None;

        let summary = || GameFileStoreSummary {
            state: carbon_vanilla::GameFileStoreState::Readable,
            generations: carbon_vanilla::StoreGenerationCounts::default(),
            receipts: carbon_vanilla::StoreReceiptCounts::default(),
            objects: carbon_vanilla::StoreObjectCounts::default(),
        };

        let stored = apply_storage_snapshot(setups.get_mut(&present_id), true, summary());
        assert!(stored);
        assert!(setups[&present_id].storage.is_some());
        assert_eq!(
            storage_apply_message(stored),
            "Local game-file storage snapshot checked. Presence is unverified."
        );

        let stale = apply_storage_snapshot(setups.get_mut(&missing_id), true, summary());
        assert!(!stale);
        assert_eq!(
            storage_apply_message(stale),
            "Game-file storage snapshot was not stored because the selected instance is missing or changed."
        );

        let mismatched = apply_storage_snapshot(setups.get_mut(&present_id), false, summary());
        assert!(!mismatched);
        assert!(
            setups[&present_id].storage.is_some(),
            "stale profile must not overwrite an existing snapshot"
        );
        assert_eq!(
            storage_apply_message(mismatched),
            "Game-file storage snapshot was not stored because the selected instance is missing or changed."
        );
    }

    #[test]
    fn inflight_selection_inspect_blocks_duplicate_reinspection() {
        let mut setup = setup_with_storage();
        setup.inspection = None;
        setup.inspection_request = Some(InspectionRequest(Uuid::new_v4()));

        assert!(setup_blocks_selection_reinspection(Some(&setup), "1.20.4"));
        assert!(!setup_blocks_selection_reinspection(Some(&setup), "1.20.5"));

        setup.inspection_request = None;
        assert!(!setup_blocks_selection_reinspection(Some(&setup), "1.20.4"));
    }

    #[test]
    fn detached_selection_inspection_preserves_same_version_explicit_setup_error() {
        let mut setup = setup_with_storage();
        setup.inspection = None;
        let request = begin_detached_selection_inspection(&mut setup, "1.20.4");

        assert_eq!(setup.inspection_request, Some(request));
        assert!(setup.inspection.is_none());
        assert!(setup.plan.is_none());
        assert!(setup.receipt.is_none());
        assert!(setup.launch_input_review.is_none());
        assert_eq!(setup.error.as_deref(), Some("Previous setup error"));
    }

    #[test]
    fn detached_selection_inspection_version_switch_resets_stale_setup_error() {
        let mut setup = setup_with_storage();
        setup.inspection = None;
        let request = begin_detached_selection_inspection(&mut setup, "1.20.5");

        assert_eq!(setup.version, "1.20.5");
        assert_eq!(setup.inspection_request, Some(request));
        assert_eq!(setup.error, None);
        assert!(setup.storage.is_none());
        assert_eq!(setup.launch_input_review, None);
    }

    #[test]
    fn detached_selection_inspection_failure_and_stale_retry_preserve_setup_error() {
        let mut setup = setup_with_storage();
        setup.inspection = None;
        let request = begin_detached_selection_inspection(&mut setup, "1.20.4");

        finish_detached_selection_inspection(
            &mut setup,
            request,
            "1.20.4",
            true,
            Err("inspect failed".to_owned()),
        );

        assert_eq!(setup.inspection_request, None);
        assert_eq!(setup.error.as_deref(), Some("Previous setup error"));
        assert!(setup.inspection.is_none());

        let stale = InspectionRequest(Uuid::new_v4());
        setup.inspection_request = Some(stale);
        finish_detached_selection_inspection(
            &mut setup,
            request,
            "1.20.4",
            true,
            Err("late failure".to_owned()),
        );
        assert_eq!(setup.inspection_request, Some(stale));
        assert_eq!(setup.error.as_deref(), Some("Previous setup error"));

        finish_detached_selection_inspection(
            &mut setup,
            stale,
            "1.20.5",
            true,
            Err("version mismatch".to_owned()),
        );
        assert_eq!(setup.inspection_request, Some(stale));
        assert_eq!(setup.error.as_deref(), Some("Previous setup error"));

        finish_detached_selection_inspection(
            &mut setup,
            stale,
            "1.20.4",
            false,
            Err("profile missing".to_owned()),
        );
        assert_eq!(setup.inspection_request, None);
        assert_eq!(setup.error.as_deref(), Some("Previous setup error"));
    }

    #[test]
    fn same_profile_active_work_blocks_only_matching_profile() {
        let active = Uuid::new_v4();
        let other = Uuid::new_v4();

        assert!(same_profile_active_work(Some(active), active));
        assert!(!same_profile_active_work(Some(active), other));
        assert!(!same_profile_active_work(None, active));
    }

    #[test]
    fn interaction_marker_names_the_phase_and_elapsed_milliseconds() {
        assert_eq!(
            format_interaction_marker(InteractionPhase::SearchLoaded, Duration::from_millis(73)),
            "CARBON_INTERACTION search-loaded 73\n"
        );
        assert_eq!(
            format_interaction_marker(InteractionPhase::CancelAck, Duration::ZERO),
            "CARBON_INTERACTION cancel-ack 0\n"
        );
    }

    #[test]
    fn interaction_markers_round_trip_and_ignore_other_lines() {
        for phase in InteractionPhase::ALL {
            let marker = format_interaction_marker(phase, Duration::from_millis(12));
            assert_eq!(parse_interaction_marker(&marker), Some((phase, 12)));
        }

        assert_eq!(parse_interaction_marker("CARBON_LIBRARY_READY 12\n"), None);
        assert_eq!(
            parse_interaction_marker("CARBON_INTERACTION unknown 12\n"),
            None
        );
        assert_eq!(
            parse_interaction_marker("CARBON_INTERACTION scroll\n"),
            None
        );
        assert_eq!(
            parse_interaction_marker("CARBON_INTERACTION scroll 12 extra\n"),
            None
        );
        assert_eq!(parse_interaction_marker(""), None);
    }
}
