use crate::Library;
use carbon_setup::{expected_choice, report, required_java, SetupReport};
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use uuid::{Uuid, Version};

const EVENT_SESSION_RUN_UPDATE: &str = "session-run-update";
const EVENT_SESSION_CLOSE_GUARD: &str = "session-close-guard";
const EVENT_SESSION_CLOSE_BLOCKED: &str = "session-close-blocked";

const CLOSE_GUARD_TITLE: &str = "Protected sample is running";
const CLOSE_GUARD_DESCRIPTION: &str =
    "Carbon Desktop stays open while the protected sample runs. Stopping the sample closes it after its processes have drained.";
const CLOSE_GUARD_ACCEPT: &str = "Stop sample and exit";

const INVALID_PROFILE_ID: &str = "Invalid profile identity. Reload the profile library.";
const MAIN_WINDOW_ONLY: &str = "Protected session controls are only available to the main window.";
const SESSION_NOT_ACTIVE: &str = "No active protected sample matches this instance.";
const SESSION_STILL_STARTING: &str =
    "The protected sample is still starting. Try again once it is running.";
const SESSION_STOP_FAILED: &str =
    "Could not stop the protected sample. Try again, or close the sample window yourself.";
const SESSION_EXIT_WHEN_STARTED: &str =
    "Carbon Desktop will stop the protected sample as soon as it starts, then close.";
const SESSION_UNKNOWN_OUTCOME: &str = "The protected sample ended without a retained outcome.";

const OBSERVER_POLL_INTERVAL: Duration = Duration::from_millis(100);

fn ensure_main(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err(MAIN_WINDOW_ONLY.to_owned());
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
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| "Setup was interrupted. Reopen the instance and check again.".to_owned())?
}

#[tauri::command]
pub async fn inspect_vanilla_profile(
    root: State<'_, Library>,
    profile_id: Uuid,
    offline: bool,
) -> Result<SetupReport, String> {
    let path = root.0.clone();
    blocking(move || carbon_setup::inspect(&path, profile_id, offline)).await
}

#[tauri::command]
pub async fn review_installed_launch_inputs(
    root: State<'_, Library>,
    jobs: State<'_, SetupJobs>,
    profile_id: Uuid,
) -> Result<carbon_setup::LaunchInputReview, String> {
    let path = root.0.clone();
    let job = jobs.begin(profile_id, Work::LaunchReview)?;
    blocking(move || {
        let _job = job;
        Ok(carbon_setup::review_installed_launch_inputs(
            &path, profile_id,
        ))
    })
    .await
}

#[tauri::command]
pub async fn select_profile_java(
    window: tauri::WebviewWindow,
    root: State<'_, Library>,
    jobs: State<'_, SetupJobs>,
    profile_id: Uuid,
) -> Result<Option<SetupReport>, String> {
    let _reservation = jobs.begin(profile_id, Work::Picker)?;
    let path = root.0.clone();
    let before = path.clone();
    let meta = blocking(move || carbon_vanilla::prepare(&before, profile_id, true)).await?;
    let chosen = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Choose an installed Java home")
        .pick_folder()
        .await;
    let Some(folder) = chosen else {
        return Ok(None);
    };
    let home = PathBuf::from(folder.path());
    blocking(move || carbon_setup::select_java_home(&path, meta, home).map(Some)).await
}

#[tauri::command]
pub async fn import_vanilla_client(
    window: tauri::WebviewWindow,
    root: State<'_, Library>,
    jobs: State<'_, SetupJobs>,
    profile_id: Uuid,
) -> Result<Option<SetupReport>, String> {
    let _reservation = jobs.begin(profile_id, Work::Picker)?;
    let path = root.0.clone();
    let before = path.clone();
    let meta = blocking(move || carbon_vanilla::prepare(&before, profile_id, true)).await?;
    let chosen = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title(format!("Select the Minecraft {} client JAR", meta.version))
        .add_filter("Minecraft client", &["jar"])
        .pick_file()
        .await;
    let Some(file) = chosen else {
        return Ok(None);
    };
    let selected = file.path().to_owned();
    blocking(move || {
        expected_choice(&path, &meta)?;
        let handle = carbon_vanilla::open_client_file(&selected)?;
        carbon_vanilla::import_client(&path, profile_id, handle)?;
        report(&path, meta).map(Some).map_err(|reason| {
            format!("Client JAR imported. Recheck setup to refresh this view. {reason}")
        })
    })
    .await
}

#[derive(Clone, Default)]
pub struct SetupJobs(Arc<Mutex<JobState>>);

#[derive(Default)]
struct JobState {
    active: Option<Install>,
    supervision: SampleSupervision,
}

#[derive(Clone, Copy, PartialEq)]
enum Work {
    StorageScan,
    Picker,
    Java,
    Game,
    Session,
    LaunchReview,
}

// The scan covers the shared store. Reserve the same lane as preparation,
// using a unique request ID so a stale cancel cannot stop a subsequent scan.
#[tauri::command]
pub async fn scan_game_store(
    window: WebviewWindow,
    root: State<'_, Library>,
    jobs: State<'_, SetupJobs>,
    request_id: Uuid,
) -> Result<Option<carbon_vanilla::GameFileStoreSummary>, String> {
    ensure_main(&window)?;
    ensure_random_profile_id(request_id)?;
    let reservation = jobs.begin(request_id, Work::StorageScan)?;
    let path = root.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = reservation;
        carbon_vanilla::game_file_store_summary(&path, || guard.cancelled.load(Ordering::Acquire))
    })
    .await
    .map_err(|_| "The storage scan was interrupted.".to_owned())
}

#[tauri::command]
pub fn cancel_store_scan(
    window: WebviewWindow,
    jobs: State<'_, SetupJobs>,
    request_id: Uuid,
) -> Result<(), String> {
    ensure_main(&window)?;
    jobs.cancel(request_id, Work::StorageScan)
}

struct Install {
    kind: Work,
    profile: Uuid,
    cancelled: Arc<AtomicBool>,
}

pub(crate) fn guard_picker(window: &WebviewWindow) {
    let jobs = window.state::<SetupJobs>().inner().clone();
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            let state = jobs.0.lock().unwrap_or_else(|e| e.into_inner());
            if state
                .active
                .as_ref()
                .is_some_and(|job| job.kind == Work::Picker)
            {
                api.prevent_close();
            }
        }
    });
}

pub(crate) fn reserve_picker(window: &WebviewWindow) -> Result<impl Drop, String> {
    ensure_main(window)?;
    window
        .state::<SetupJobs>()
        .begin(Uuid::new_v4(), Work::Picker)
}

struct Reservation {
    jobs: SetupJobs,
    cancelled: Arc<AtomicBool>,
    session_generation: Option<u64>,
}

/// Redacted live run state mirrored from `carbon_session::RunState`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRunStateDto {
    pub run: Uuid,
    pub instance: Uuid,
    pub phase: carbon_session::RunPhase,
}

impl From<&carbon_session::RunState> for SessionRunStateDto {
    fn from(state: &carbon_session::RunState) -> Self {
        Self {
            run: state.run,
            instance: state.instance,
            phase: state.phase,
        }
    }
}

/// Redacted terminal record mirrored from `carbon_session::RunOutcome`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionOutcomeDto {
    pub run: Uuid,
    pub instance: Uuid,
    pub end: carbon_session::RunEnd,
    pub drained: Option<bool>,
    pub resource_limit: Option<carbon_session::ResourceLimit>,
}

impl From<&carbon_session::RunOutcome> for SessionOutcomeDto {
    fn from(outcome: &carbon_session::RunOutcome) -> Self {
        Self {
            run: outcome.run,
            instance: outcome.instance,
            end: outcome.end,
            drained: outcome.drained,
            resource_limit: outcome.resource_limit,
        }
    }
}

/// Redacted snapshot of protected sample supervision state. Carries no path,
/// process ID or account identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStatusSnapshot {
    pub session_supported: bool,
    pub active: bool,
    pub generation: u64,
    pub sequence: u64,
    pub profile_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub phase: Option<carbon_session::RunPhase>,
    pub outcome: Option<SessionOutcomeDto>,
    pub closed: bool,
    pub stop_requested: bool,
    pub pending_sample_stop: bool,
    pub exit_after_sample: bool,
    pub exit_blocked: bool,
    pub status_message: Option<String>,
    pub exit_blocked_message: Option<String>,
    pub active_runs: Vec<SessionRunStateDto>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionStopStatus {
    Unavailable,
    Waiting,
    Requested,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStopResult {
    pub status: SessionStopStatus,
    pub requested: usize,
    pub message: String,
    pub snapshot: SessionStatusSnapshot,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCloseBlockedEvent {
    pub profile_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub message: String,
    pub snapshot: SessionStatusSnapshot,
}

#[derive(Default)]
struct SampleSupervision {
    profile_id: Option<Uuid>,
    generation: u64,
    sequence: u64,
    run_id: Option<Uuid>,
    phase: Option<carbon_session::RunPhase>,
    outcome: Option<SessionOutcomeDto>,
    closed: bool,
    stop_requested: bool,
    pending_sample_stop: bool,
    exit_after_sample: bool,
    last_exit_blocked_message: Option<String>,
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

fn end_label(outcome: &SessionOutcomeDto) -> String {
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

/// Run IDs owned by one instance (and, once admitted, bound to one exact run).
/// Matches GPUI `Launcher::owned_sample_runs` while preventing adoption of an
/// unrelated run sharing the same instance.
fn owned_sample_runs(
    runs: &[carbon_session::RunState],
    instance: Uuid,
    bound_run: Option<Uuid>,
) -> Vec<Uuid> {
    runs.iter()
        .filter(|run| run.instance == instance && bound_run.is_none_or(|id| run.run == id))
        .map(|run| run.run)
        .collect()
}

/// Mirrors GPUI `SampleRun::exit_blocked`: a bound run without `drained == Some(true)`
/// or any live run for this instance keeps Carbon Desktop open.
fn exit_blocked_with_active(
    run_id: Option<Uuid>,
    outcome: Option<&SessionOutcomeDto>,
    instance: Option<Uuid>,
    active_runs: &[carbon_session::RunState],
) -> bool {
    let unconfirmed =
        run_id.is_some() && !outcome.is_some_and(|record| record.drained == Some(true));
    unconfirmed
        || instance.is_some_and(|instance| active_runs.iter().any(|live| live.instance == instance))
}

impl SampleSupervision {
    fn bump_sequence(&mut self) {
        self.sequence = self.sequence.wrapping_add(1);
    }

    fn matches_bound_run(&self, generation: u64, run: Uuid, instance: Uuid) -> bool {
        self.generation == generation
            && self.run_id == Some(run)
            && self.profile_id == Some(instance)
    }

    fn set_exit_blocked_message(&mut self, message: Option<String>) -> bool {
        if self.last_exit_blocked_message == message {
            return false;
        }
        self.last_exit_blocked_message = message;
        self.bump_sequence();
        true
    }

    fn reset_for_session(&mut self, profile_id: Uuid) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.bump_sequence();
        self.profile_id = Some(profile_id);
        self.run_id = None;
        self.phase = None;
        self.outcome = None;
        self.closed = false;
        self.stop_requested = false;
        self.pending_sample_stop = false;
        self.exit_after_sample = false;
        self.last_exit_blocked_message = None;
        self.generation
    }

    fn bind_admitted(&mut self, generation: u64, run_id: Uuid) -> bool {
        if self.generation != generation || self.run_id.is_some() {
            return false;
        }
        self.run_id = Some(run_id);
        self.last_exit_blocked_message = None;
        self.bump_sequence();
        true
    }

    fn record_update(&mut self, generation: u64, update: carbon_session::RunUpdate) -> bool {
        match update {
            carbon_session::RunUpdate::State(state) => {
                if self.closed || self.outcome.is_some() {
                    return false;
                }
                if !self.matches_bound_run(generation, state.run, state.instance) {
                    return false;
                }
                if self.phase == Some(state.phase) {
                    return false;
                }
                self.phase = Some(state.phase);
                self.bump_sequence();
                true
            }
            carbon_session::RunUpdate::Finished(outcome) => {
                if !self.matches_bound_run(generation, outcome.run, outcome.instance) {
                    return false;
                }
                let dto = SessionOutcomeDto::from(&outcome);
                let changed = self.outcome.as_ref() != Some(&dto) || !self.closed;
                if !changed {
                    return false;
                }
                self.outcome = Some(dto);
                self.closed = true;
                self.bump_sequence();
                true
            }
        }
    }

    fn record_retained_outcome(&mut self, generation: u64, outcome: SessionOutcomeDto) -> bool {
        if self.outcome.is_some()
            || !self.matches_bound_run(generation, outcome.run, outcome.instance)
        {
            return false;
        }
        self.outcome = Some(outcome);
        self.closed = true;
        self.bump_sequence();
        true
    }

    fn mark_closed(&mut self, generation: u64) -> bool {
        if self.generation != generation || self.closed {
            return false;
        }
        self.closed = true;
        self.bump_sequence();
        true
    }

    fn status_message(&self) -> Option<String> {
        if let Some(outcome) = &self.outcome {
            return Some(end_label(outcome));
        }
        if let Some(phase) = self.phase {
            return Some(phase_label(phase).to_owned());
        }
        if self.closed && self.run_id.is_some() {
            return Some(SESSION_UNKNOWN_OUTCOME.to_owned());
        }
        None
    }

    fn exit_blocked_message(&self) -> String {
        let summary = self
            .status_message()
            .unwrap_or_else(|| SESSION_UNKNOWN_OUTCOME.to_owned());
        format!(
            "Carbon Desktop stayed open because the protected sample's process tree was not confirmed empty. {summary}"
        )
    }

    fn exit_blocked(&self, active_runs: &[carbon_session::RunState]) -> bool {
        exit_blocked_with_active(
            self.run_id,
            self.outcome.as_ref(),
            self.profile_id,
            active_runs,
        )
    }

    fn snapshot(
        &self,
        active: bool,
        active_runs: &[carbon_session::RunState],
    ) -> SessionStatusSnapshot {
        SessionStatusSnapshot {
            session_supported: carbon_session::supported(),
            active,
            generation: self.generation,
            sequence: self.sequence,
            profile_id: self.profile_id,
            run_id: self.run_id,
            phase: self.phase,
            outcome: self.outcome.clone(),
            closed: self.closed,
            stop_requested: self.stop_requested,
            pending_sample_stop: self.pending_sample_stop,
            exit_after_sample: self.exit_after_sample,
            exit_blocked: self.exit_blocked(active_runs),
            status_message: self.status_message(),
            exit_blocked_message: self.last_exit_blocked_message.clone(),
            active_runs: active_runs.iter().map(SessionRunStateDto::from).collect(),
        }
    }
}

enum ExitDecision {
    None,
    CloseWindow(SessionStatusSnapshot),
    Blocked(SessionCloseBlockedEvent),
}

enum CloseGuardAction {
    Ignore,
    StopActiveSession(Uuid),
    Blocked(Box<SessionCloseBlockedEvent>),
    CloseWindow,
}

fn close_blocked_event(snapshot: SessionStatusSnapshot) -> SessionCloseBlockedEvent {
    let message = snapshot.exit_blocked_message.clone().unwrap_or_else(|| {
        let summary = snapshot
            .status_message
            .clone()
            .unwrap_or_else(|| SESSION_UNKNOWN_OUTCOME.to_owned());
        format!(
            "Carbon Desktop stayed open because the protected sample's process tree was not confirmed empty. {summary}"
        )
    });
    SessionCloseBlockedEvent {
        profile_id: snapshot.profile_id,
        run_id: snapshot.run_id,
        message,
        snapshot,
    }
}

impl SetupJobs {
    fn lock_state(&self) -> Result<std::sync::MutexGuard<'_, JobState>, String> {
        self.0
            .lock()
            .map_err(|_| "Restart Carbon Desktop to reset the setup service.".into())
    }

    fn begin(&self, profile: Uuid, kind: Work) -> Result<Reservation, String> {
        let mut state = self.lock_state()?;
        if state.active.is_some() {
            return Err("An instance operation is already running. Check Activity.".into());
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        state.active = Some(Install {
            kind,
            profile,
            cancelled: cancelled.clone(),
        });
        let session_generation =
            (kind == Work::Session).then(|| state.supervision.reset_for_session(profile));
        Ok(Reservation {
            jobs: self.clone(),
            cancelled,
            session_generation,
        })
    }

    fn cancel(&self, id: Uuid, kind: Work) -> Result<(), String> {
        let state = self
            .0
            .lock()
            .map_err(|_| "The Java installation service is unavailable.")?;
        if let Some(job) = state
            .active
            .as_ref()
            .filter(|j| j.profile == id && j.kind == kind)
        {
            job.cancelled.store(true, Ordering::Release);
        }
        Ok(())
    }

    fn has_active_job(&self) -> bool {
        self.0.lock().is_ok_and(|state| state.active.is_some())
    }

    fn active_session_generation(&self) -> Option<u64> {
        self.0.lock().ok().and_then(|state| {
            state
                .active
                .as_ref()
                .filter(|job| job.kind == Work::Session)
                .map(|_| state.supervision.generation)
        })
    }

    fn session_snapshot(&self, active_runs: &[carbon_session::RunState]) -> SessionStatusSnapshot {
        self.0
            .lock()
            .map(|state| {
                let active = state
                    .active
                    .as_ref()
                    .is_some_and(|job| job.kind == Work::Session);
                state.supervision.snapshot(active, active_runs)
            })
            .unwrap_or_else(|_| SampleSupervision::default().snapshot(false, active_runs))
    }

    fn bind_admitted(&self, generation: u64, run_id: Uuid) -> bool {
        self.0
            .lock()
            .is_ok_and(|mut state| state.supervision.bind_admitted(generation, run_id))
    }

    fn record_session_update(
        &self,
        generation: u64,
        update: carbon_session::RunUpdate,
    ) -> Option<SessionStatusSnapshot> {
        let active_runs = carbon_session::active_runs();
        let mut state = self.0.lock().ok()?;
        if !state.supervision.record_update(generation, update) {
            return None;
        }
        let active = state
            .active
            .as_ref()
            .is_some_and(|job| job.kind == Work::Session);
        Some(state.supervision.snapshot(active, &active_runs))
    }

    fn record_retained_outcome(
        &self,
        generation: u64,
        outcome: carbon_session::RunOutcome,
    ) -> Option<SessionStatusSnapshot> {
        let active_runs = carbon_session::active_runs();
        let mut state = self.0.lock().ok()?;
        if !state
            .supervision
            .record_retained_outcome(generation, SessionOutcomeDto::from(&outcome))
        {
            return None;
        }
        let active = state
            .active
            .as_ref()
            .is_some_and(|job| job.kind == Work::Session);
        Some(state.supervision.snapshot(active, &active_runs))
    }

    fn mark_session_closed(&self, generation: u64) -> Option<SessionStatusSnapshot> {
        let active_runs = carbon_session::active_runs();
        let mut state = self.0.lock().ok()?;
        if !state.supervision.mark_closed(generation) {
            return None;
        }
        let active = state
            .active
            .as_ref()
            .is_some_and(|job| job.kind == Work::Session);
        Some(state.supervision.snapshot(active, &active_runs))
    }

    #[cfg(test)]
    fn take_pending_stop_if_admitted(&self, generation: u64) -> Option<(Uuid, Uuid)> {
        self.take_pending_stop_if_admitted_matching(generation, None)
    }

    fn take_pending_stop_if_admitted_for_run(
        &self,
        generation: u64,
        expected_run_id: Uuid,
    ) -> Option<(Uuid, Uuid)> {
        self.take_pending_stop_if_admitted_matching(generation, Some(expected_run_id))
    }

    fn take_pending_stop_if_admitted_matching(
        &self,
        generation: u64,
        expected_run_id: Option<Uuid>,
    ) -> Option<(Uuid, Uuid)> {
        let mut state = self.0.lock().ok()?;
        let sup = &mut state.supervision;
        if sup.generation != generation || !sup.pending_sample_stop || sup.stop_requested {
            return None;
        }
        let profile_id = sup.profile_id?;
        let run_id = sup.run_id?;
        if expected_run_id.is_some_and(|expected| expected != run_id) {
            return None;
        }
        sup.pending_sample_stop = false;
        sup.bump_sequence();
        Some((profile_id, run_id))
    }

    fn mark_stop_requested(
        &self,
        generation: u64,
        requested: usize,
        clear_exit_on_failure: bool,
        already_retired: bool,
    ) {
        let Ok(mut state) = self.0.lock() else {
            return;
        };
        if state.supervision.generation != generation {
            return;
        }
        let mut changed = false;
        if requested > 0 {
            if !state.supervision.stop_requested {
                state.supervision.stop_requested = true;
                changed = true;
            }
            if state.supervision.pending_sample_stop {
                state.supervision.pending_sample_stop = false;
                changed = true;
            }
            if state.supervision.last_exit_blocked_message.take().is_some() {
                changed = true;
            }
        } else if clear_exit_on_failure {
            if state.supervision.exit_after_sample {
                state.supervision.exit_after_sample = false;
                changed = true;
            }
            if state.supervision.pending_sample_stop {
                state.supervision.pending_sample_stop = false;
                changed = true;
            }
            let message = Some(SESSION_STOP_FAILED.to_owned());
            if state.supervision.last_exit_blocked_message != message {
                state.supervision.last_exit_blocked_message = message;
                changed = true;
            }
        } else if already_retired && state.supervision.pending_sample_stop {
            state.supervision.pending_sample_stop = false;
            changed = true;
        }
        if changed {
            state.supervision.bump_sequence();
        }
    }

    #[cfg(test)]
    fn keep_sample_open(&self, active_runs: &[carbon_session::RunState]) -> SessionStatusSnapshot {
        self.0
            .lock()
            .map(|mut state| {
                let changed =
                    state.supervision.exit_after_sample || state.supervision.pending_sample_stop;
                state.supervision.exit_after_sample = false;
                state.supervision.pending_sample_stop = false;
                if changed {
                    state.supervision.bump_sequence();
                }
                let active = state
                    .active
                    .as_ref()
                    .is_some_and(|job| job.kind == Work::Session);
                state.supervision.snapshot(active, active_runs)
            })
            .unwrap_or_else(|_| SampleSupervision::default().snapshot(false, active_runs))
    }

    fn keep_sample_open_for_generation(
        &self,
        generation: u64,
        active_runs: &[carbon_session::RunState],
    ) -> Option<SessionStatusSnapshot> {
        let mut state = self.0.lock().ok()?;
        if state.supervision.generation != generation {
            return None;
        }
        let changed = state.supervision.exit_after_sample || state.supervision.pending_sample_stop;
        state.supervision.exit_after_sample = false;
        state.supervision.pending_sample_stop = false;
        if changed {
            state.supervision.bump_sequence();
        }
        let active = state
            .active
            .as_ref()
            .is_some_and(|job| job.kind == Work::Session);
        Some(state.supervision.snapshot(active, active_runs))
    }

    fn record_exit_blocked_message_for_generation(
        &self,
        generation: u64,
        message: String,
        active_runs: &[carbon_session::RunState],
    ) -> Option<SessionCloseBlockedEvent> {
        let mut state = self.0.lock().ok()?;
        if state.supervision.generation != generation {
            return None;
        }
        state
            .supervision
            .set_exit_blocked_message(Some(message.clone()));
        let active = state
            .active
            .as_ref()
            .is_some_and(|job| job.kind == Work::Session);
        let snapshot = state.supervision.snapshot(active, active_runs);
        Some(SessionCloseBlockedEvent {
            profile_id: snapshot.profile_id,
            run_id: snapshot.run_id,
            message,
            snapshot,
        })
    }

    fn close_guard_confirm_action_with(
        &self,
        guarded_generation: u64,
        active_runs: &[carbon_session::RunState],
        outcome_fn: impl FnOnce(Uuid) -> Option<carbon_session::RunOutcome>,
    ) -> CloseGuardAction {
        let missing_outcome = self.0.lock().ok().and_then(|state| {
            if state.active.is_some() {
                return None;
            }
            let sup = &state.supervision;
            if sup.generation != guarded_generation || sup.outcome.is_some() {
                return None;
            }
            Some((sup.run_id?, sup.profile_id?))
        });
        let retained = missing_outcome.and_then(|(run_id, profile_id)| {
            outcome_fn(run_id)
                .filter(|outcome| outcome.run == run_id && outcome.instance == profile_id)
                .map(|outcome| SessionOutcomeDto::from(&outcome))
        });

        let Ok(mut state) = self.0.lock() else {
            return CloseGuardAction::Ignore;
        };
        if let Some(dto) = retained {
            if state.supervision.outcome.is_none()
                && state
                    .supervision
                    .matches_bound_run(guarded_generation, dto.run, dto.instance)
            {
                state.supervision.outcome = Some(dto);
                state.supervision.bump_sequence();
            }
        }
        if let Some(job) = state.active.as_ref() {
            if job.kind == Work::Session && state.supervision.generation == guarded_generation {
                return CloseGuardAction::StopActiveSession(job.profile);
            }
            return CloseGuardAction::Ignore;
        }
        if state.supervision.generation != guarded_generation {
            return CloseGuardAction::Ignore;
        }
        if state.supervision.exit_blocked(active_runs) {
            let message = state.supervision.exit_blocked_message();
            state
                .supervision
                .set_exit_blocked_message(Some(message.clone()));
            let snapshot = state.supervision.snapshot(false, active_runs);
            CloseGuardAction::Blocked(Box::new(SessionCloseBlockedEvent {
                profile_id: snapshot.profile_id,
                run_id: snapshot.run_id,
                message,
                snapshot,
            }))
        } else {
            CloseGuardAction::CloseWindow
        }
    }

    #[cfg(test)]
    fn finish_session_exit_check(
        &self,
        generation: u64,
        active_runs: &[carbon_session::RunState],
    ) -> ExitDecision {
        self.finish_session_exit_check_with(generation, active_runs, carbon_session::outcome)
    }

    fn finish_session_exit_check_with(
        &self,
        generation: u64,
        active_runs: &[carbon_session::RunState],
        outcome_fn: impl FnOnce(Uuid) -> Option<carbon_session::RunOutcome>,
    ) -> ExitDecision {
        let missing_outcome = self.0.lock().ok().and_then(|state| {
            let sup = &state.supervision;
            if sup.generation != generation || sup.outcome.is_some() {
                return None;
            }
            Some((sup.run_id?, sup.profile_id?))
        });
        let retained = missing_outcome.and_then(|(run_id, profile_id)| {
            outcome_fn(run_id)
                .filter(|outcome| outcome.run == run_id && outcome.instance == profile_id)
                .map(|outcome| SessionOutcomeDto::from(&outcome))
        });

        let Ok(mut state) = self.0.lock() else {
            return ExitDecision::None;
        };
        if state.supervision.generation != generation {
            return ExitDecision::None;
        }
        let mut changed = false;
        if let Some(dto) = retained {
            if state.supervision.outcome.is_none()
                && state
                    .supervision
                    .matches_bound_run(generation, dto.run, dto.instance)
            {
                state.supervision.outcome = Some(dto);
                changed = true;
            }
        }
        if !state.supervision.closed {
            state.supervision.closed = true;
            changed = true;
        }
        if !state.supervision.exit_after_sample {
            if changed {
                state.supervision.bump_sequence();
            }
            return ExitDecision::None;
        }
        state.supervision.pending_sample_stop = false;
        state.supervision.exit_after_sample = false;
        if state.supervision.exit_blocked(active_runs) {
            let message = state.supervision.exit_blocked_message();
            state.supervision.last_exit_blocked_message = Some(message.clone());
            state.supervision.bump_sequence();
            let snapshot = state.supervision.snapshot(false, active_runs);
            ExitDecision::Blocked(SessionCloseBlockedEvent {
                profile_id: snapshot.profile_id,
                run_id: snapshot.run_id,
                message,
                snapshot,
            })
        } else {
            state.supervision.last_exit_blocked_message = None;
            state.supervision.bump_sequence();
            ExitDecision::CloseWindow(state.supervision.snapshot(false, active_runs))
        }
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Ok(mut state) = self.jobs.0.lock() {
            state.active = None;
            if let Some(generation) = self.session_generation {
                if state.supervision.generation == generation {
                    state.supervision.closed = true;
                    state.supervision.bump_sequence();
                }
            }
        }
    }
}

#[cfg(test)]
fn request_stop_with(
    jobs: &SetupJobs,
    profile_id: Uuid,
    exit_after_sample: bool,
    active_runs: &[carbon_session::RunState],
    stop_fn: impl FnMut(Uuid) -> Result<carbon_session::RunState, carbon_session::RunControlError>,
) -> Result<SessionStopResult, String> {
    request_stop_with_control(
        jobs,
        profile_id,
        None,
        exit_after_sample,
        active_runs,
        || active_runs.to_vec(),
        |_| None,
        stop_fn,
    )
}

/// Request stop for one owning profile's protected sample run(s) using the
/// injected directory, outcome and stop callbacks so unit tests stay
/// completely offline and process-free.
#[allow(clippy::too_many_arguments)]
fn request_stop_with_control(
    jobs: &SetupJobs,
    profile_id: Uuid,
    expected_generation: Option<u64>,
    exit_after_sample: bool,
    active_runs: &[carbon_session::RunState],
    refresh_runs: impl Fn() -> Vec<carbon_session::RunState>,
    outcome_fn: impl Fn(Uuid) -> Option<carbon_session::RunOutcome>,
    mut stop_fn: impl FnMut(Uuid) -> Result<carbon_session::RunState, carbon_session::RunControlError>,
) -> Result<SessionStopResult, String> {
    enum Plan {
        Return(SessionStopResult),
        Signal {
            generation: u64,
            bound_run: Option<Uuid>,
            runs: Vec<Uuid>,
            closed: bool,
            outcome_present: bool,
        },
    }

    let plan = {
        let mut state = jobs.lock_state()?;
        let active_session = state
            .active
            .as_ref()
            .filter(|job| job.kind == Work::Session);
        let owns_session = active_session.is_some_and(|job| {
            job.profile == profile_id
                && expected_generation
                    .is_none_or(|generation| state.supervision.generation == generation)
        });
        if !owns_session {
            if active_session.is_some() {
                return Err(SESSION_NOT_ACTIVE.to_owned());
            }
            if expected_generation
                .is_some_and(|generation| state.supervision.generation != generation)
            {
                let snapshot = state.supervision.snapshot(false, active_runs);
                Plan::Return(SessionStopResult {
                    status: SessionStopStatus::Unavailable,
                    requested: 0,
                    message: SESSION_NOT_ACTIVE.to_owned(),
                    snapshot,
                })
            } else if exit_after_sample
                && state.active.is_none()
                && state.supervision.exit_blocked(active_runs)
            {
                let message = state.supervision.exit_blocked_message();
                state
                    .supervision
                    .set_exit_blocked_message(Some(message.clone()));
                let snapshot = state.supervision.snapshot(false, active_runs);
                Plan::Return(SessionStopResult {
                    status: SessionStopStatus::Failed,
                    requested: 0,
                    message,
                    snapshot,
                })
            } else {
                let snapshot = state.supervision.snapshot(false, active_runs);
                Plan::Return(SessionStopResult {
                    status: SessionStopStatus::Unavailable,
                    requested: 0,
                    message: SESSION_NOT_ACTIVE.to_owned(),
                    snapshot,
                })
            }
        } else {
            let generation = state.supervision.generation;
            if exit_after_sample && !state.supervision.exit_after_sample {
                state.supervision.exit_after_sample = true;
                state.supervision.bump_sequence();
            }
            let bound_run = state.supervision.run_id;
            let runs = owned_sample_runs(active_runs, profile_id, bound_run);
            if bound_run.is_none() && runs.is_empty() {
                // Set pending_sample_stop atomically inside the same lock that
                // inspected bound_run so admission cannot race past it.
                if exit_after_sample && !state.supervision.pending_sample_stop {
                    state.supervision.pending_sample_stop = true;
                    state.supervision.bump_sequence();
                }
                let snapshot = state.supervision.snapshot(true, active_runs);
                let message = if exit_after_sample {
                    SESSION_EXIT_WHEN_STARTED
                } else {
                    SESSION_STILL_STARTING
                };
                Plan::Return(SessionStopResult {
                    status: SessionStopStatus::Waiting,
                    requested: 0,
                    message: message.to_owned(),
                    snapshot,
                })
            } else {
                Plan::Signal {
                    generation,
                    bound_run,
                    runs,
                    closed: state.supervision.closed,
                    outcome_present: state.supervision.outcome.is_some(),
                }
            }
        }
    };

    let (generation, bound_run, mut runs, closed, outcome_present) = match plan {
        Plan::Return(result) => return Ok(result),
        Plan::Signal {
            generation,
            bound_run,
            runs,
            closed,
            outcome_present,
        } => (generation, bound_run, runs, closed, outcome_present),
    };

    // If admission bound a run after active_runs was snapshotted, refresh once
    // after observing bound_run so we signal it directly.
    let mut post_runs: Option<Vec<carbon_session::RunState>> = None;
    if runs.is_empty() {
        if let Some(run_id) = bound_run {
            if !closed && !outcome_present {
                let refreshed = refresh_runs();
                runs = owned_sample_runs(&refreshed, profile_id, Some(run_id));
                post_runs = Some(refreshed);
            }
        }
    }
    let current_runs = post_runs.as_deref().unwrap_or(active_runs);

    if runs.is_empty() {
        if let Some(run_id) = bound_run {
            if !outcome_present {
                if let Some(outcome) = outcome_fn(run_id)
                    .filter(|outcome| outcome.run == run_id && outcome.instance == profile_id)
                {
                    let _ = jobs.record_retained_outcome(generation, outcome);
                }
            }
        }
        let snapshot = jobs.session_snapshot(current_runs);
        if bound_run.is_some() && (closed || outcome_present || snapshot.outcome.is_some()) {
            return Ok(SessionStopResult {
                status: SessionStopStatus::Unavailable,
                requested: 0,
                message: snapshot
                    .status_message
                    .clone()
                    .unwrap_or_else(|| SESSION_UNKNOWN_OUTCOME.to_owned()),
                snapshot,
            });
        }
        let message = if exit_after_sample {
            SESSION_EXIT_WHEN_STARTED
        } else {
            SESSION_STILL_STARTING
        };
        return Ok(SessionStopResult {
            status: SessionStopStatus::Waiting,
            requested: 0,
            message: message.to_owned(),
            snapshot,
        });
    }

    let mut requested = 0usize;
    let mut already_retired = 0usize;
    let mut failure = false;
    let mut retired_check_runs: Option<Vec<carbon_session::RunState>> = None;
    for run in runs {
        match stop_fn(run) {
            Ok(_) => requested += 1,
            Err(carbon_session::RunControlError::UnknownRun) => {
                let retained = outcome_fn(run)
                    .filter(|outcome| outcome.run == run && outcome.instance == profile_id);
                if let Some(outcome) = retained {
                    let _ = jobs.record_retained_outcome(generation, outcome);
                    already_retired += 1;
                } else {
                    let check = retired_check_runs.get_or_insert_with(&refresh_runs);
                    if !check
                        .iter()
                        .any(|live| live.run == run && live.instance == profile_id)
                    {
                        already_retired += 1;
                    } else {
                        failure = true;
                    }
                }
            }
            Err(error) => {
                eprintln!("Could not stop protected sample: {error}");
                failure = true;
            }
        }
    }
    let final_runs = retired_check_runs
        .as_deref()
        .or(post_runs.as_deref())
        .unwrap_or(active_runs);
    jobs.mark_stop_requested(
        generation,
        requested,
        failure && requested == 0,
        already_retired > 0,
    );
    let snapshot = jobs.session_snapshot(final_runs);
    let (status, message) = if failure && requested == 0 {
        (SessionStopStatus::Failed, SESSION_STOP_FAILED.to_owned())
    } else if failure {
        (SessionStopStatus::Requested, SESSION_STOP_FAILED.to_owned())
    } else if requested == 1 {
        (
            SessionStopStatus::Requested,
            "Stopping the protected sample…".to_owned(),
        )
    } else if requested > 1 {
        (
            SessionStopStatus::Requested,
            format!("Stopping {requested} protected samples…"),
        )
    } else {
        (
            SessionStopStatus::Unavailable,
            snapshot
                .status_message
                .clone()
                .unwrap_or_else(|| SESSION_UNKNOWN_OUTCOME.to_owned()),
        )
    };
    Ok(SessionStopResult {
        status,
        requested,
        message,
        snapshot,
    })
}

fn dispatch_pending_stop(
    jobs: &SetupJobs,
    generation: u64,
    expected_run_id: Uuid,
    active_runs_fn: impl Fn() -> Vec<carbon_session::RunState>,
    outcome_fn: impl FnOnce(Uuid) -> Option<carbon_session::RunOutcome>,
    stop_fn: impl FnOnce(Uuid) -> Result<carbon_session::RunState, carbon_session::RunControlError>,
) -> Option<SessionStatusSnapshot> {
    let (profile_id, admitted_run) =
        jobs.take_pending_stop_if_admitted_for_run(generation, expected_run_id)?;
    let mut runs: Option<Vec<carbon_session::RunState>> = None;
    match stop_fn(admitted_run) {
        Ok(_) => jobs.mark_stop_requested(generation, 1, false, false),
        Err(carbon_session::RunControlError::UnknownRun) => {
            let retained = outcome_fn(admitted_run)
                .filter(|outcome| outcome.run == admitted_run && outcome.instance == profile_id);
            if let Some(outcome) = retained {
                let _ = jobs.record_retained_outcome(generation, outcome);
                jobs.mark_stop_requested(generation, 0, false, true);
            } else {
                let fresh = runs.get_or_insert_with(&active_runs_fn);
                if !fresh
                    .iter()
                    .any(|live| live.run == admitted_run && live.instance == profile_id)
                {
                    jobs.mark_stop_requested(generation, 0, false, true);
                } else {
                    jobs.mark_stop_requested(generation, 0, true, false);
                }
            }
        }
        Err(error) => {
            eprintln!("Could not stop protected sample: {error}");
            jobs.mark_stop_requested(generation, 0, true, false);
        }
    }
    let current_runs = runs.unwrap_or_else(active_runs_fn);
    Some(jobs.session_snapshot(&current_runs))
}

fn finalize_session_with<T>(
    jobs: &SetupJobs,
    generation: u64,
    job: Reservation,
    work: impl FnOnce() -> Result<T, String>,
    active_runs_fn: impl FnOnce() -> Vec<carbon_session::RunState>,
    outcome_fn: impl FnOnce(Uuid) -> Option<carbon_session::RunOutcome>,
) -> (Result<T, String>, ExitDecision, SessionStatusSnapshot) {
    let result = work();
    let active_runs = active_runs_fn();
    let mut decision = jobs.finish_session_exit_check_with(generation, &active_runs, outcome_fn);
    // Release the job slot before closing the window so CloseRequested does
    // not re-enter the close guard after a confirmed drained stop.
    drop(job);
    let snapshot = jobs.session_snapshot(&active_runs);
    match &mut decision {
        ExitDecision::None => {}
        ExitDecision::Blocked(event) => {
            event.snapshot = snapshot.clone();
        }
        ExitDecision::CloseWindow(close_snapshot) => {
            *close_snapshot = snapshot.clone();
        }
    }
    (result, decision, snapshot)
}

fn stop_and_exit_for_profile(
    window: &WebviewWindow,
    jobs: &SetupJobs,
    profile_id: Uuid,
    expected_generation: u64,
) -> Result<SessionStopResult, String> {
    let active_runs = carbon_session::active_runs();
    let result = request_stop_with_control(
        jobs,
        profile_id,
        Some(expected_generation),
        true,
        &active_runs,
        carbon_session::active_runs,
        carbon_session::outcome,
        carbon_session::stop,
    )?;
    let _ = window.emit_to("main", EVENT_SESSION_RUN_UPDATE, result.snapshot.clone());
    if result.status == SessionStopStatus::Failed {
        let blocked = close_blocked_event(result.snapshot.clone());
        let _ = window.emit_to("main", EVENT_SESSION_CLOSE_BLOCKED, blocked);
    } else if result.status == SessionStopStatus::Unavailable && !result.snapshot.active {
        if result.snapshot.exit_blocked {
            let message = result
                .snapshot
                .exit_blocked_message
                .clone()
                .unwrap_or_else(|| close_blocked_event(result.snapshot.clone()).message);
            if let Some(blocked) = jobs.record_exit_blocked_message_for_generation(
                expected_generation,
                message,
                &carbon_session::active_runs(),
            ) {
                let _ = window.emit_to("main", EVENT_SESSION_RUN_UPDATE, blocked.snapshot.clone());
                let _ = window.emit_to("main", EVENT_SESSION_CLOSE_BLOCKED, blocked);
            }
        } else if !jobs.has_active_job() {
            let _ = window.close();
        }
    }
    Ok(result)
}

/// Drain one `carbon_session::RunUpdate` stream into `SetupJobs`, invoking
/// `on_snapshot` for every state change and `on_fallback_outcome` if the
/// subscription disconnects or the owner finishes before `Finished` arrives.
#[cfg(test)]
fn observe_run_updates(
    jobs: &SetupJobs,
    generation: u64,
    run_id: Uuid,
    owner_done: &AtomicBool,
    recv_next: impl FnMut(Duration) -> Result<carbon_session::RunUpdate, RecvTimeoutError>,
    on_fallback_outcome: impl FnMut(Uuid) -> Option<carbon_session::RunOutcome>,
    on_snapshot: impl FnMut(SessionStatusSnapshot),
) {
    observe_run_updates_with_pending(
        jobs,
        generation,
        run_id,
        owner_done,
        recv_next,
        || None,
        on_fallback_outcome,
        on_snapshot,
    );
}

#[allow(clippy::too_many_arguments)]
fn observe_run_updates_with_pending(
    jobs: &SetupJobs,
    generation: u64,
    run_id: Uuid,
    owner_done: &AtomicBool,
    mut recv_next: impl FnMut(Duration) -> Result<carbon_session::RunUpdate, RecvTimeoutError>,
    mut on_pending_poll: impl FnMut() -> Option<SessionStatusSnapshot>,
    mut on_fallback_outcome: impl FnMut(Uuid) -> Option<carbon_session::RunOutcome>,
    mut on_snapshot: impl FnMut(SessionStatusSnapshot),
) {
    loop {
        match recv_next(OBSERVER_POLL_INTERVAL) {
            Ok(update) => {
                let finished = matches!(update, carbon_session::RunUpdate::Finished(_));
                if let Some(snapshot) = jobs.record_session_update(generation, update) {
                    on_snapshot(snapshot);
                }
                if finished {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if !owner_done.load(Ordering::Acquire) {
                    if let Some(snapshot) = on_pending_poll() {
                        on_snapshot(snapshot);
                    }
                    continue;
                }
                if let Some(outcome) = on_fallback_outcome(run_id) {
                    if let Some(snapshot) = jobs.record_retained_outcome(generation, outcome) {
                        on_snapshot(snapshot);
                    }
                } else if let Some(snapshot) = jobs.mark_session_closed(generation) {
                    on_snapshot(snapshot);
                }
                break;
            }
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(outcome) = on_fallback_outcome(run_id) {
                    if let Some(snapshot) = jobs.record_retained_outcome(generation, outcome) {
                        on_snapshot(snapshot);
                    }
                } else if let Some(snapshot) = jobs.mark_session_closed(generation) {
                    on_snapshot(snapshot);
                }
                break;
            }
        }
    }
}

/// Guard the main window against closing while a protected sample session is
/// active. Mirrors GPUI's CloseGuard flow: keep open clears any pending stop,
/// and confirming "Stop sample and exit" stops the run and closes only after
/// the OS boundary is confirmed empty.
pub fn guard_test_window(window: &WebviewWindow, jobs: SetupJobs) {
    let showing = Arc::new(AtomicBool::new(false));
    let parent = window.clone();
    window.on_window_event(move |event| {
        let tauri::WindowEvent::CloseRequested { api, .. } = event else {
            return;
        };
        let Some(guarded_generation) = jobs.active_session_generation() else {
            return;
        };
        api.prevent_close();
        let snapshot = jobs.session_snapshot(&carbon_session::active_runs());
        let _ = parent.emit_to("main", EVENT_SESSION_CLOSE_GUARD, snapshot);
        if !showing.swap(true, Ordering::AcqRel) {
            let owner = parent.clone();
            let jobs = jobs.clone();
            let showing = showing.clone();
            tauri::async_runtime::spawn(async move {
                let confirmed = crate::dialogs::confirm(
                    owner.clone(),
                    CLOSE_GUARD_TITLE,
                    CLOSE_GUARD_DESCRIPTION.to_owned(),
                    CLOSE_GUARD_ACCEPT,
                )
                .await;
                showing.store(false, Ordering::Release);
                match confirmed {
                    Ok(true) => {
                        let active_runs = carbon_session::active_runs();
                        match jobs.close_guard_confirm_action_with(
                            guarded_generation,
                            &active_runs,
                            carbon_session::outcome,
                        ) {
                            CloseGuardAction::Ignore => {}
                            CloseGuardAction::StopActiveSession(profile_id) => {
                                if let Err(message) = stop_and_exit_for_profile(
                                    &owner,
                                    &jobs,
                                    profile_id,
                                    guarded_generation,
                                ) {
                                    if let Some(blocked) = jobs
                                        .record_exit_blocked_message_for_generation(
                                            guarded_generation,
                                            message,
                                            &carbon_session::active_runs(),
                                        )
                                    {
                                        let _ = owner.emit_to(
                                            "main",
                                            EVENT_SESSION_RUN_UPDATE,
                                            blocked.snapshot.clone(),
                                        );
                                        let _ = owner.emit_to(
                                            "main",
                                            EVENT_SESSION_CLOSE_BLOCKED,
                                            blocked,
                                        );
                                    }
                                }
                            }
                            CloseGuardAction::Blocked(blocked) => {
                                let _ = owner.emit_to(
                                    "main",
                                    EVENT_SESSION_RUN_UPDATE,
                                    blocked.snapshot.clone(),
                                );
                                let _ = owner.emit_to("main", EVENT_SESSION_CLOSE_BLOCKED, blocked);
                            }
                            CloseGuardAction::CloseWindow => {
                                let _ = owner.close();
                            }
                        }
                    }
                    Ok(false) | Err(_) => {
                        if let Some(snapshot) = jobs.keep_sample_open_for_generation(
                            guarded_generation,
                            &carbon_session::active_runs(),
                        ) {
                            let _ = owner.emit_to("main", EVENT_SESSION_RUN_UPDATE, snapshot);
                        }
                    }
                }
            });
        }
    });
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    profile_id: Uuid,
    received_bytes: u64,
    total_bytes: u64,
}

#[tauri::command]
pub fn cancel_java_install(jobs: State<'_, SetupJobs>, profile_id: Uuid) -> Result<(), String> {
    jobs.cancel(profile_id, Work::Java)
}

#[tauri::command]
pub async fn install_profile_java(
    app: AppHandle,
    root: State<'_, Library>,
    jobs: State<'_, SetupJobs>,
    profile_id: Uuid,
    metadata_sha1: String,
) -> Result<SetupReport, String> {
    let diagnostics = app
        .state::<carbon_diagnostics::DiagnosticsBuffer>()
        .inner()
        .clone();
    let path = root.0.clone();
    let job = jobs.begin(profile_id, Work::Java)?;
    blocking(move || {
        let mut last: Option<(Instant, u64)> = None;
        carbon_setup::prepare_managed_java_observed(
            &path,
            profile_id,
            &metadata_sha1,
            |received, total| {
                let now = Instant::now();
                if last.is_none_or(|(stamp, prev)| {
                    prev != received
                        && (received == total
                            || now.duration_since(stamp) >= Duration::from_millis(150))
                }) {
                    let _ = app.emit_to(
                        "main",
                        "java-progress",
                        Progress {
                            profile_id,
                            received_bytes: received,
                            total_bytes: total,
                        },
                    );
                    last = Some((now, received));
                }
                !job.cancelled.load(Ordering::Acquire)
            },
            &diagnostics,
        )
    })
    .await
}

#[tauri::command]
pub async fn plan_game_files(
    root: State<'_, Library>,
    profile_id: Uuid,
    offline: bool,
) -> Result<carbon_vanilla::GameFilePlan, String> {
    let path = root.0.clone();
    blocking(move || carbon_vanilla::game_file_plan(&path, profile_id, offline)).await
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct GameProgress {
    profile_id: Uuid,
    #[serde(flatten)]
    progress: carbon_vanilla::GameFileProgress,
}

#[tauri::command]
pub async fn prepare_game_files(
    app: AppHandle,
    root: State<'_, Library>,
    jobs: State<'_, SetupJobs>,
    profile_id: Uuid,
    offline: bool,
    metadata_sha1: String,
) -> Result<carbon_vanilla::GameFilesPrepared, String> {
    let path = root.0.clone();
    let job = jobs.begin(profile_id, Work::Game)?;
    blocking(move || {
        let mut last: Option<Instant> = None;
        carbon_vanilla::prepare_reviewed_instance(
            &path,
            profile_id,
            offline,
            &metadata_sha1,
            |progress| {
                let now = Instant::now();
                if last.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(150))
                    || progress.completed_files == progress.total_files
                {
                    let _ = app.emit_to(
                        "main",
                        "game-files-progress",
                        GameProgress {
                            profile_id,
                            progress,
                        },
                    );
                    last = Some(now);
                }
                !job.cancelled.load(Ordering::Acquire)
            },
        )
    })
    .await
}

#[tauri::command]
pub fn cancel_game_files(jobs: State<'_, SetupJobs>, profile_id: Uuid) -> Result<(), String> {
    jobs.cancel(profile_id, Work::Game)
}

#[tauri::command]
pub fn sandbox_session_status(
    window: WebviewWindow,
    jobs: State<'_, SetupJobs>,
) -> Result<SessionStatusSnapshot, String> {
    ensure_main(&window)?;
    Ok(jobs.session_snapshot(&carbon_session::active_runs()))
}

#[tauri::command]
pub fn stop_sandbox_session(
    app: AppHandle,
    window: WebviewWindow,
    jobs: State<'_, SetupJobs>,
    profile_id: Uuid,
) -> Result<SessionStopResult, String> {
    ensure_main(&window)?;
    ensure_random_profile_id(profile_id)?;
    let active_runs = carbon_session::active_runs();
    let result = request_stop_with_control(
        jobs.inner(),
        profile_id,
        None,
        false,
        &active_runs,
        carbon_session::active_runs,
        carbon_session::outcome,
        carbon_session::stop,
    )?;
    let _ = app.emit_to("main", EVENT_SESSION_RUN_UPDATE, result.snapshot.clone());
    Ok(result)
}

#[tauri::command]
pub async fn run_sandbox_session(
    app: AppHandle,
    window: WebviewWindow,
    root: State<'_, Library>,
    jobs: State<'_, SetupJobs>,
    profile_id: Uuid,
) -> Result<carbon_session::SessionReport, String> {
    ensure_main(&window)?;
    ensure_random_profile_id(profile_id)?;
    let path = root.0.clone();
    let jobs_handle = jobs.inner().clone();
    let job = jobs.begin(profile_id, Work::Session)?;
    let generation = job
        .session_generation
        .expect("Work::Session always allocates a supervision generation");
    let _ = app.emit_to(
        "main",
        EVENT_SESSION_RUN_UPDATE,
        jobs_handle.session_snapshot(&carbon_session::active_runs()),
    );
    blocking(move || {
        let (result, decision, snapshot) = finalize_session_with(
            &jobs_handle,
            generation,
            job,
            || {
                let meta = carbon_vanilla::prepare(&path, profile_id, true)?;
                expected_choice(&path, &meta)?;
                let major = required_java(&meta)?;

                let (admitted_tx, admitted_rx) = mpsc::channel::<Uuid>();
                let owner_done = Arc::new(AtomicBool::new(false));
                let observer_jobs = jobs_handle.clone();
                let observer_app = app.clone();
                let observer_done = owner_done.clone();

                let observer = std::thread::Builder::new()
                    .name("carbon-session-observer".to_owned())
                    .spawn(move || {
                        let Ok(run_id) = admitted_rx.recv() else {
                            return;
                        };
                        let _ = observer_app.emit_to(
                            "main",
                            EVENT_SESSION_RUN_UPDATE,
                            observer_jobs.session_snapshot(&carbon_session::active_runs()),
                        );
                        // If "Stop sample and exit" was requested before admission, stop
                        // immediately without blocking the runner's `on_admitted` callback.
                        if let Some(snapshot) = dispatch_pending_stop(
                            &observer_jobs,
                            generation,
                            run_id,
                            carbon_session::active_runs,
                            carbon_session::outcome,
                            carbon_session::stop,
                        ) {
                            let _ =
                                observer_app.emit_to("main", EVENT_SESSION_RUN_UPDATE, snapshot);
                        }
                        match carbon_session::subscribe(run_id) {
                            Ok(subscription) => {
                                observe_run_updates_with_pending(
                                    &observer_jobs,
                                    generation,
                                    run_id,
                                    &observer_done,
                                    |timeout| subscription.recv_timeout(timeout),
                                    || {
                                        dispatch_pending_stop(
                                            &observer_jobs,
                                            generation,
                                            run_id,
                                            carbon_session::active_runs,
                                            carbon_session::outcome,
                                            carbon_session::stop,
                                        )
                                    },
                                    carbon_session::outcome,
                                    |snapshot| {
                                        let _ = observer_app.emit_to(
                                            "main",
                                            EVENT_SESSION_RUN_UPDATE,
                                            snapshot,
                                        );
                                    },
                                );
                            }
                            Err(_) => {
                                // The run retired before this observer attached; keep its
                                // retained terminal record when one exists.
                                if let Some(outcome) = carbon_session::outcome(run_id) {
                                    if let Some(snapshot) =
                                        observer_jobs.record_retained_outcome(generation, outcome)
                                    {
                                        let _ = observer_app.emit_to(
                                            "main",
                                            EVENT_SESSION_RUN_UPDATE,
                                            snapshot,
                                        );
                                    }
                                } else if let Some(snapshot) =
                                    observer_jobs.mark_session_closed(generation)
                                {
                                    let _ = observer_app.emit_to(
                                        "main",
                                        EVENT_SESSION_RUN_UPDATE,
                                        snapshot,
                                    );
                                }
                            }
                        }
                    });

                let callback_jobs = jobs_handle.clone();
                let result =
                    carbon_session::run_with_admission(&path, profile_id, major, move |run| {
                        let _ = callback_jobs.bind_admitted(generation, run);
                        let _ = admitted_tx.send(run);
                    })
                    .map_err(|e| e.to_string());

                owner_done.store(true, Ordering::Release);
                match observer {
                    Ok(handle) => {
                        let _ = handle.join();
                    }
                    Err(error) => {
                        eprintln!("Could not start protected sample observer: {error}");
                    }
                }
                result
            },
            carbon_session::active_runs,
            carbon_session::outcome,
        );
        match decision {
            ExitDecision::None => {
                let _ = app.emit_to("main", EVENT_SESSION_RUN_UPDATE, snapshot);
            }
            ExitDecision::Blocked(event) => {
                let _ = app.emit_to("main", EVENT_SESSION_RUN_UPDATE, event.snapshot.clone());
                let _ = app.emit_to("main", EVENT_SESSION_CLOSE_BLOCKED, event);
            }
            ExitDecision::CloseWindow(close_snapshot) => {
                let _ = app.emit_to("main", EVENT_SESSION_RUN_UPDATE, close_snapshot);
                let _ = window.close();
            }
        }
        result
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_state(
        run: Uuid,
        instance: Uuid,
        phase: carbon_session::RunPhase,
    ) -> carbon_session::RunState {
        carbon_session::RunState {
            run,
            instance,
            phase,
        }
    }

    fn sample_outcome(
        run: Uuid,
        instance: Uuid,
        end: carbon_session::RunEnd,
        drained: Option<bool>,
    ) -> carbon_session::RunOutcome {
        carbon_session::RunOutcome {
            run,
            instance,
            end,
            drained,
            resource_limit: None,
        }
    }

    #[test]
    fn scan_reserves_preparation_and_only_matching_requests_cancel() {
        let jobs = SetupJobs::default();
        let id = Uuid::new_v4();
        let scan = jobs.begin(id, Work::StorageScan).unwrap();
        assert!(jobs.begin(Uuid::new_v4(), Work::Game).is_err());
        jobs.cancel(Uuid::new_v4(), Work::StorageScan).unwrap();
        assert!(!scan.cancelled.load(Ordering::Acquire));
        jobs.cancel(id, Work::StorageScan).unwrap();
        assert!(scan.cancelled.load(Ordering::Acquire));
        drop(scan);
        assert!(jobs.begin(Uuid::new_v4(), Work::Game).is_ok());
    }

    #[test]
    fn only_owning_profile_cancels_and_completion_releases_the_slot() {
        let jobs = SetupJobs::default();
        let profile = Uuid::new_v4();
        let job = jobs.begin(profile, Work::Java).unwrap();
        assert!(jobs.begin(Uuid::new_v4(), Work::Game).is_err());
        jobs.cancel(Uuid::new_v4(), Work::Java).unwrap();
        assert!(!job.cancelled.load(Ordering::Acquire));
        jobs.cancel(profile, Work::Game).unwrap();
        assert!(!job.cancelled.load(Ordering::Acquire));
        jobs.cancel(profile, Work::Java).unwrap();
        assert!(job.cancelled.load(Ordering::Acquire));
        drop(job);
        assert!(jobs.begin(profile, Work::Java).is_ok());
    }

    #[test]
    fn non_random_profile_ids_are_refused() {
        for invalid in [
            Uuid::nil(),
            Uuid::from_bytes([0x11; 16]),
            Uuid::from_bytes([0x31; 16]),
            Uuid::from_bytes([0x51; 16]),
        ] {
            assert_eq!(
                ensure_random_profile_id(invalid).unwrap_err(),
                INVALID_PROFILE_ID
            );
        }
        assert!(ensure_random_profile_id(Uuid::new_v4()).is_ok());
    }

    #[test]
    fn owned_sample_runs_keep_other_instances_and_runs_untouched() {
        let own = Uuid::new_v4();
        let other = Uuid::new_v4();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let third = Uuid::new_v4();
        let runs = [
            sample_state(first, own, carbon_session::RunPhase::Running),
            sample_state(second, other, carbon_session::RunPhase::Running),
            sample_state(third, own, carbon_session::RunPhase::Starting),
        ];
        assert_eq!(owned_sample_runs(&runs, own, None), vec![first, third]);
        assert_eq!(owned_sample_runs(&runs, own, Some(first)), vec![first]);
        assert_eq!(
            owned_sample_runs(&runs, own, Some(Uuid::new_v4())),
            Vec::<Uuid>::new()
        );
        assert_eq!(
            owned_sample_runs(&runs, Uuid::new_v4(), None),
            Vec::<Uuid>::new()
        );
    }

    #[test]
    fn every_live_phase_has_a_player_facing_status() {
        use carbon_session::RunPhase;
        for phase in [
            RunPhase::Starting,
            RunPhase::Running,
            RunPhase::Stopping,
            RunPhase::Draining,
            RunPhase::Finishing,
            RunPhase::Finished,
        ] {
            let label = phase_label(phase);
            assert!(!label.is_empty());
            assert!(label.ends_with('…') || label.ends_with('.'));
        }
    }

    #[test]
    fn run_status_follows_observed_phases_and_keeps_terminal_record() {
        use carbon_session::{RunEnd, RunPhase, RunUpdate};
        let run = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let mut sup = SampleSupervision::default();
        let generation = sup.reset_for_session(instance);
        assert_eq!(sup.status_message(), None);
        assert!(sup.bind_admitted(generation, run));
        assert!(!sup.bind_admitted(generation, Uuid::new_v4()));

        // Updates for a stale generation or mismatched run ID are ignored.
        assert!(!sup.record_update(
            generation.wrapping_add(1),
            RunUpdate::State(sample_state(run, instance, RunPhase::Running))
        ));
        assert!(!sup.record_update(
            generation,
            RunUpdate::State(sample_state(Uuid::new_v4(), instance, RunPhase::Running))
        ));

        assert!(sup.record_update(
            generation,
            RunUpdate::State(sample_state(run, instance, RunPhase::Starting))
        ));
        assert_eq!(
            sup.status_message().as_deref(),
            Some("Starting the protected sample in its isolated window…")
        );
        assert!(!sup.record_update(
            generation,
            RunUpdate::State(sample_state(run, instance, RunPhase::Starting))
        ));
        assert!(sup.record_update(
            generation,
            RunUpdate::State(sample_state(run, instance, RunPhase::Running))
        ));
        assert_eq!(
            sup.status_message().as_deref(),
            Some("The protected sample is running in its isolated window.")
        );
        assert!(sup.record_update(
            generation,
            RunUpdate::State(sample_state(run, instance, RunPhase::Draining))
        ));
        assert_eq!(
            sup.status_message().as_deref(),
            Some("Waiting for the protected sample's processes to exit…")
        );

        assert!(sup.record_update(
            generation,
            RunUpdate::Finished(sample_outcome(
                run,
                instance,
                RunEnd::StopRequested,
                Some(true)
            ))
        ));
        let terminal = sup.status_message();
        assert_eq!(
            terminal.as_deref(),
            Some("The protected sample stopped after your request.")
        );
        assert!(sup.closed);

        // Stale state and duplicate terminal records cannot overwrite it.
        assert!(!sup.record_update(
            generation,
            RunUpdate::State(sample_state(run, instance, RunPhase::Running))
        ));
        assert!(!sup.record_update(
            generation,
            RunUpdate::Finished(sample_outcome(
                run,
                instance,
                RunEnd::StopRequested,
                Some(true)
            ))
        ));
        assert_eq!(sup.status_message(), terminal);
    }

    #[test]
    fn a_bound_run_without_a_retained_record_is_reported_as_unknown() {
        let mut sup = SampleSupervision::default();
        let generation = sup.reset_for_session(Uuid::new_v4());
        sup.bind_admitted(generation, Uuid::new_v4());
        sup.mark_closed(generation);
        assert_eq!(
            sup.status_message().as_deref(),
            Some(SESSION_UNKNOWN_OUTCOME)
        );
    }

    #[test]
    fn terminal_outcome_never_claims_more_than_the_record_holds() {
        use carbon_session::RunEnd;
        let outcome = |end, drained, resource_limit| SessionOutcomeDto {
            run: Uuid::new_v4(),
            instance: Uuid::new_v4(),
            end,
            drained,
            resource_limit,
        };
        assert_eq!(
            end_label(&outcome(RunEnd::Completed, Some(true), None)),
            "The protected sample completed."
        );
        assert_eq!(
            end_label(&outcome(RunEnd::StopRequested, Some(true), None)),
            "The protected sample stopped after your request."
        );
        assert_eq!(
            end_label(&outcome(RunEnd::StopRequested, Some(false), None)),
            "The protected sample stopped after your request. Remaining processes were closed."
        );
        assert_eq!(
            end_label(&outcome(RunEnd::StopForced, Some(true), None)),
            "The protected sample did not close in time, so Carbon ended it."
        );
        assert_eq!(
            end_label(&outcome(RunEnd::SampleFailed, Some(true), None)),
            "The protected sample exited after reporting a failure of its own."
        );
        assert_eq!(
            end_label(&outcome(RunEnd::SampleFailed, None, None)),
            "The protected sample exited after reporting a failure of its own. Its process boundary could not be observed."
        );
        assert_eq!(
            end_label(&outcome(RunEnd::Completed, None, None)),
            "The protected sample completed. Its process boundary could not be observed."
        );
        assert_eq!(
            end_label(&outcome(RunEnd::Unsettled, None, None)),
            "The protected sample ended without a confirmed outcome."
        );
        assert_eq!(
            end_label(&outcome(
                RunEnd::Completed,
                Some(true),
                Some(carbon_session::ResourceLimit::ActiveProcess),
            )),
            "The protected sample completed. Its process boundary refused a process the sample tried to start."
        );
    }

    #[test]
    fn a_requested_exit_waits_for_a_confirmed_empty_boundary() {
        use carbon_session::{RunEnd, RunPhase};
        let run = Uuid::new_v4();
        let instance = Uuid::new_v4();
        let other = Uuid::new_v4();
        let dto = |end, drained| SessionOutcomeDto {
            run,
            instance,
            end,
            drained,
            resource_limit: None,
        };

        assert!(!exit_blocked_with_active(None, None, None, &[]));
        assert!(!exit_blocked_with_active(None, None, Some(instance), &[]));
        assert!(!exit_blocked_with_active(
            Some(run),
            Some(&dto(RunEnd::Completed, Some(true))),
            Some(instance),
            &[],
        ));
        assert!(!exit_blocked_with_active(
            Some(run),
            Some(&dto(RunEnd::StopRequested, Some(true))),
            Some(instance),
            &[],
        ));
        assert!(!exit_blocked_with_active(
            Some(run),
            Some(&dto(RunEnd::StopForced, Some(true))),
            Some(instance),
            &[],
        ));
        assert!(!exit_blocked_with_active(
            Some(run),
            Some(&dto(RunEnd::SampleFailed, Some(true))),
            Some(instance),
            &[],
        ));
        assert!(!exit_blocked_with_active(
            Some(run),
            Some(&dto(RunEnd::Unsettled, Some(true))),
            Some(instance),
            &[],
        ));
        assert!(exit_blocked_with_active(
            Some(run),
            Some(&dto(RunEnd::StopRequested, Some(false))),
            Some(instance),
            &[],
        ));
        assert!(exit_blocked_with_active(
            Some(run),
            Some(&dto(RunEnd::Completed, None)),
            Some(instance),
            &[],
        ));
        assert!(exit_blocked_with_active(
            Some(run),
            Some(&dto(RunEnd::Unsettled, None)),
            Some(instance),
            &[],
        ));
        assert!(exit_blocked_with_active(
            Some(run),
            None,
            Some(instance),
            &[]
        ));
        // Live run for the same instance blocks exit; unrelated instance does not.
        assert!(exit_blocked_with_active(
            Some(run),
            Some(&dto(RunEnd::Completed, Some(true))),
            Some(instance),
            &[sample_state(run, instance, RunPhase::Draining)],
        ));
        assert!(!exit_blocked_with_active(
            Some(run),
            Some(&dto(RunEnd::Completed, Some(true))),
            Some(instance),
            &[sample_state(Uuid::new_v4(), other, RunPhase::Running)],
        ));
    }

    #[test]
    fn pending_sample_stop_survives_until_admission_and_is_consumed_once() {
        let jobs = SetupJobs::default();
        let profile = Uuid::new_v4();
        let reservation = jobs.begin(profile, Work::Session).unwrap();
        let generation = reservation.session_generation.unwrap();

        let waiting = request_stop_with(&jobs, profile, true, &[], |_| {
            panic!("stop must not be called before admission");
        })
        .unwrap();
        assert_eq!(waiting.status, SessionStopStatus::Waiting);
        assert_eq!(waiting.requested, 0);
        assert_eq!(waiting.message, SESSION_EXIT_WHEN_STARTED);
        assert!(waiting.snapshot.pending_sample_stop);
        assert!(waiting.snapshot.exit_after_sample);
        assert!(jobs.take_pending_stop_if_admitted(generation).is_none());

        let run = Uuid::new_v4();
        assert!(jobs.bind_admitted(generation, run));
        assert_eq!(
            jobs.take_pending_stop_if_admitted(generation),
            Some((profile, run))
        );
        assert!(jobs.take_pending_stop_if_admitted(generation).is_none());

        // Keep open clears both exit_after_sample and pending_sample_stop.
        let waiting_again = request_stop_with(&jobs, profile, true, &[], |_| {
            panic!("unexpected stop call");
        });
        assert!(waiting_again.is_ok());
        let kept = jobs.keep_sample_open(&[]);
        assert!(!kept.exit_after_sample);
        assert!(!kept.pending_sample_stop);
        drop(reservation);
    }

    #[test]
    fn stop_sample_uses_gpui_wording_isolates_profiles_and_clears_exit_on_failure() {
        let jobs = SetupJobs::default();
        let profile = Uuid::new_v4();
        let other = Uuid::new_v4();
        let own_run = Uuid::new_v4();
        let other_run = Uuid::new_v4();
        let reservation = jobs.begin(profile, Work::Session).unwrap();
        let generation = reservation.session_generation.unwrap();
        jobs.bind_admitted(generation, own_run);

        let live = [
            sample_state(own_run, profile, carbon_session::RunPhase::Running),
            sample_state(other_run, other, carbon_session::RunPhase::Running),
        ];

        // Another profile cannot stop the owning session.
        assert_eq!(
            request_stop_with(&jobs, other, false, &live, |_| {
                panic!("foreign profile must never signal any run");
            })
            .unwrap_err(),
            SESSION_NOT_ACTIVE
        );

        // Failed stop keeps Carbon open (clears exit_after_sample) and records the notice.
        let failed = request_stop_with(&jobs, profile, true, &live, |run| {
            assert_eq!(run, own_run);
            Err(carbon_session::RunControlError::Unsupported)
        })
        .unwrap();
        assert_eq!(failed.status, SessionStopStatus::Failed);
        assert_eq!(failed.requested, 0);
        assert_eq!(failed.message, SESSION_STOP_FAILED);
        assert!(!failed.snapshot.exit_after_sample);
        assert_eq!(
            failed.snapshot.exit_blocked_message.as_deref(),
            Some(SESSION_STOP_FAILED)
        );

        // Successful stop signals only the owning run and clears the failure notice.
        let mut stopped = Vec::new();
        let requested = request_stop_with(&jobs, profile, true, &live, |run| {
            stopped.push(run);
            Ok(sample_state(
                run,
                profile,
                carbon_session::RunPhase::Draining,
            ))
        })
        .unwrap();
        assert_eq!(stopped, vec![own_run]);
        assert_eq!(requested.status, SessionStopStatus::Requested);
        assert_eq!(requested.requested, 1);
        assert_eq!(requested.message, "Stopping the protected sample…");
        assert!(requested.snapshot.stop_requested);
        assert!(requested.snapshot.exit_after_sample);
        assert!(requested.snapshot.exit_blocked_message.is_none());
        drop(reservation);

        // Multiple runs use plural wording when not bound to a single run ID.
        let reservation = jobs.begin(profile, Work::Session).unwrap();
        let two_runs = [
            sample_state(Uuid::new_v4(), profile, carbon_session::RunPhase::Running),
            sample_state(Uuid::new_v4(), profile, carbon_session::RunPhase::Running),
        ];
        let plural = request_stop_with(&jobs, profile, false, &two_runs, |run| {
            Ok(sample_state(
                run,
                profile,
                carbon_session::RunPhase::Draining,
            ))
        })
        .unwrap();
        assert_eq!(plural.requested, 2);
        assert_eq!(plural.message, "Stopping 2 protected samples…");
        drop(reservation);
    }

    #[test]
    fn finish_session_blocks_close_when_unconfirmed_and_allows_when_drained() {
        let jobs = SetupJobs::default();
        let profile = Uuid::new_v4();
        let run = Uuid::new_v4();

        // Case 1: unconfirmed drain blocks closing and clears exit_after_sample.
        let reservation = jobs.begin(profile, Work::Session).unwrap();
        let generation = reservation.session_generation.unwrap();
        jobs.bind_admitted(generation, run);
        request_stop_with(
            &jobs,
            profile,
            true,
            &[sample_state(
                run,
                profile,
                carbon_session::RunPhase::Running,
            )],
            |id| {
                Ok(sample_state(
                    id,
                    profile,
                    carbon_session::RunPhase::Draining,
                ))
            },
        )
        .unwrap();
        jobs.record_session_update(
            generation,
            carbon_session::RunUpdate::Finished(sample_outcome(
                run,
                profile,
                carbon_session::RunEnd::StopRequested,
                Some(false),
            )),
        );
        match jobs.finish_session_exit_check(generation, &[]) {
            ExitDecision::Blocked(event) => {
                assert_eq!(event.profile_id, Some(profile));
                assert_eq!(event.run_id, Some(run));
                assert!(event.message.contains("Carbon Desktop stayed open"));
                assert!(event.message.contains("Remaining processes were closed."));
                assert!(!event.snapshot.exit_after_sample);
                assert!(event.snapshot.exit_blocked);
            }
            _ => panic!("unconfirmed boundary must block window close"),
        }
        drop(reservation);
        assert!(jobs.0.lock().unwrap().active.is_none());

        // Case 2: confirmed empty boundary closes window and releases slot.
        let reservation = jobs.begin(profile, Work::Session).unwrap();
        let generation = reservation.session_generation.unwrap();
        let run2 = Uuid::new_v4();
        jobs.bind_admitted(generation, run2);
        request_stop_with(
            &jobs,
            profile,
            true,
            &[sample_state(
                run2,
                profile,
                carbon_session::RunPhase::Running,
            )],
            |id| {
                Ok(sample_state(
                    id,
                    profile,
                    carbon_session::RunPhase::Draining,
                ))
            },
        )
        .unwrap();
        jobs.record_session_update(
            generation,
            carbon_session::RunUpdate::Finished(sample_outcome(
                run2,
                profile,
                carbon_session::RunEnd::StopRequested,
                Some(true),
            )),
        );
        match jobs.finish_session_exit_check(generation, &[]) {
            ExitDecision::CloseWindow(snapshot) => {
                assert!(!snapshot.exit_after_sample);
                assert!(!snapshot.exit_blocked);
                assert!(snapshot.exit_blocked_message.is_none());
            }
            _ => panic!("confirmed empty boundary must allow window close"),
        }
        drop(reservation);
        assert!(jobs.begin(profile, Work::Java).is_ok());
    }

    #[test]
    fn observer_drains_channel_and_uses_retained_outcome_on_disconnect() {
        let jobs = SetupJobs::default();
        let profile = Uuid::new_v4();
        let run = Uuid::new_v4();
        let reservation = jobs.begin(profile, Work::Session).unwrap();
        let generation = reservation.session_generation.unwrap();
        jobs.bind_admitted(generation, run);

        let (tx, rx) = mpsc::channel();
        tx.send(carbon_session::RunUpdate::State(sample_state(
            run,
            profile,
            carbon_session::RunPhase::Starting,
        )))
        .unwrap();
        tx.send(carbon_session::RunUpdate::State(sample_state(
            run,
            profile,
            carbon_session::RunPhase::Running,
        )))
        .unwrap();
        drop(tx);

        let owner_done = AtomicBool::new(false);
        let mut emitted = Vec::new();
        observe_run_updates(
            &jobs,
            generation,
            run,
            &owner_done,
            |timeout| rx.recv_timeout(timeout),
            |id| {
                assert_eq!(id, run);
                Some(sample_outcome(
                    run,
                    profile,
                    carbon_session::RunEnd::Completed,
                    Some(true),
                ))
            },
            |snapshot| emitted.push(snapshot),
        );

        assert_eq!(emitted.len(), 3);
        assert_eq!(emitted[0].phase, Some(carbon_session::RunPhase::Starting));
        assert_eq!(emitted[1].phase, Some(carbon_session::RunPhase::Running));
        assert_eq!(
            emitted[2].outcome.as_ref().map(|o| (o.end, o.drained)),
            Some((carbon_session::RunEnd::Completed, Some(true)))
        );
        assert!(emitted[2].closed);
        drop(reservation);
    }

    #[test]
    fn supervision_payloads_serialize_camel_case_without_local_paths() {
        let profile = Uuid::new_v4();
        let run = Uuid::new_v4();
        let snapshot = SessionStatusSnapshot {
            session_supported: false,
            active: true,
            generation: 2,
            sequence: 7,
            profile_id: Some(profile),
            run_id: Some(run),
            phase: Some(carbon_session::RunPhase::Draining),
            outcome: Some(SessionOutcomeDto {
                run,
                instance: profile,
                end: carbon_session::RunEnd::StopRequested,
                drained: Some(true),
                resource_limit: Some(carbon_session::ResourceLimit::ActiveProcess),
            }),
            closed: true,
            stop_requested: true,
            pending_sample_stop: false,
            exit_after_sample: true,
            exit_blocked: false,
            status_message: Some("The protected sample stopped after your request.".to_owned()),
            exit_blocked_message: None,
            active_runs: vec![SessionRunStateDto {
                run,
                instance: profile,
                phase: carbon_session::RunPhase::Draining,
            }],
        };
        let value = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(value["sessionSupported"], false);
        assert_eq!(value["sequence"], 7);
        assert_eq!(value["profileId"], profile.to_string());
        assert_eq!(value["runId"], run.to_string());
        assert_eq!(value["phase"], "draining");
        assert_eq!(value["outcome"]["end"], "stopRequested");
        assert_eq!(value["outcome"]["resourceLimit"], "activeProcess");
        assert_eq!(value["stopRequested"], true);
        assert_eq!(value["pendingSampleStop"], false);
        assert_eq!(value["exitAfterSample"], true);
        assert_eq!(value["exitBlocked"], false);
        assert_eq!(value["activeRuns"][0]["phase"], "draining");

        let encoded = serde_json::to_string(&value).unwrap();
        assert!(!encoded.contains("C:\\"));
        assert!(!encoded.contains("/Users/"));
    }

    #[test]
    fn stop_refreshes_stale_runs_after_admission_and_never_sets_pending_when_bound() {
        let jobs = SetupJobs::default();
        let profile = Uuid::new_v4();
        let run = Uuid::new_v4();
        let reservation = jobs.begin(profile, Work::Session).unwrap();
        let generation = reservation.session_generation.unwrap();
        assert!(jobs.bind_admitted(generation, run));

        // Initial active_runs snapshot was taken before registration, so the
        // control path refreshes once after seeing bound_run and signals it.
        let mut stopped = Vec::new();
        let result = request_stop_with_control(
            &jobs,
            profile,
            Some(generation),
            true,
            &[],
            || {
                vec![sample_state(
                    run,
                    profile,
                    carbon_session::RunPhase::Running,
                )]
            },
            |_| None,
            |id| {
                stopped.push(id);
                Ok(sample_state(
                    id,
                    profile,
                    carbon_session::RunPhase::Draining,
                ))
            },
        )
        .unwrap();
        assert_eq!(stopped, vec![run]);
        assert_eq!(result.status, SessionStopStatus::Requested);
        assert!(!result.snapshot.pending_sample_stop);
        assert!(result.snapshot.exit_after_sample);
        drop(reservation);

        // Defense-in-depth: observer poll tick drains pending_sample_stop only
        // for the matching run ID and emits the updated snapshot.
        let reservation = jobs.begin(profile, Work::Session).unwrap();
        let generation = reservation.session_generation.unwrap();
        let run2 = Uuid::new_v4();
        let waiting = request_stop_with(&jobs, profile, true, &[], |_| {
            panic!("stop must not run before admission");
        })
        .unwrap();
        assert!(waiting.snapshot.pending_sample_stop);
        assert!(jobs.bind_admitted(generation, run2));
        assert!(jobs
            .take_pending_stop_if_admitted_for_run(generation, Uuid::new_v4())
            .is_none());

        let (tx, rx) = mpsc::channel::<carbon_session::RunUpdate>();
        let owner_done = AtomicBool::new(false);
        let mut polls = 0usize;
        let mut stopped_pending = Vec::new();
        let mut emitted = Vec::new();
        observe_run_updates_with_pending(
            &jobs,
            generation,
            run2,
            &owner_done,
            |timeout| {
                if polls == 0 {
                    polls += 1;
                    Err(RecvTimeoutError::Timeout)
                } else {
                    owner_done.store(true, Ordering::Release);
                    rx.recv_timeout(timeout)
                }
            },
            || {
                dispatch_pending_stop(
                    &jobs,
                    generation,
                    run2,
                    Vec::new,
                    |_| None,
                    |id| {
                        stopped_pending.push(id);
                        Ok(sample_state(
                            id,
                            profile,
                            carbon_session::RunPhase::Draining,
                        ))
                    },
                )
            },
            |_| None,
            |snapshot| emitted.push(snapshot),
        );
        drop(tx);
        assert_eq!(stopped_pending, vec![run2]);
        assert!(emitted
            .iter()
            .any(|snap| snap.stop_requested && !snap.pending_sample_stop));
        drop(reservation);
    }

    #[test]
    fn preflight_error_finalizes_exit_state_and_releases_session_slot() {
        let jobs = SetupJobs::default();
        let profile = Uuid::new_v4();

        // Without exit_after_sample: releases slot and reports active == false.
        let job = jobs.begin(profile, Work::Session).unwrap();
        let generation = job.session_generation.unwrap();
        let before_seq = jobs.session_snapshot(&[]).sequence;
        let (result, decision, snapshot) = finalize_session_with(
            &jobs,
            generation,
            job,
            || Err::<(), String>("preflight failed".to_owned()),
            Vec::new,
            |_| None,
        );
        assert_eq!(result.unwrap_err(), "preflight failed");
        assert!(matches!(decision, ExitDecision::None));
        assert!(!snapshot.active);
        assert!(snapshot.closed);
        assert!(snapshot.sequence > before_seq);
        assert!(jobs.begin(profile, Work::Java).is_ok());

        // With exit_after_sample: clears exit state and allows close.
        let job = jobs.begin(profile, Work::Session).unwrap();
        let generation = job.session_generation.unwrap();
        let waiting = request_stop_with(&jobs, profile, true, &[], |_| {
            panic!("stop must not run during preflight");
        })
        .unwrap();
        assert!(waiting.snapshot.exit_after_sample);
        assert!(waiting.snapshot.pending_sample_stop);
        let (result, decision, snapshot) = finalize_session_with(
            &jobs,
            generation,
            job,
            || Err::<(), String>("preflight failed".to_owned()),
            Vec::new,
            |_| None,
        );
        assert_eq!(result.unwrap_err(), "preflight failed");
        match decision {
            ExitDecision::CloseWindow(close_snapshot) => {
                assert!(!close_snapshot.active);
                assert!(!close_snapshot.exit_after_sample);
                assert!(!close_snapshot.pending_sample_stop);
                assert_eq!(close_snapshot.sequence, snapshot.sequence);
            }
            _ => panic!("preflight error with no admitted run must allow close"),
        }
    }

    #[test]
    fn close_guard_persists_blocked_notice_and_binds_generation() {
        let jobs = SetupJobs::default();
        let profile = Uuid::new_v4();
        let run = Uuid::new_v4();

        // Session 1 ends without confirmed drain; CloseGuard persists the notice.
        let job1 = jobs.begin(profile, Work::Session).unwrap();
        let gen1 = job1.session_generation.unwrap();
        assert!(jobs.bind_admitted(gen1, run));
        drop(job1);

        let before_seq = jobs.session_snapshot(&[]).sequence;
        match jobs.close_guard_confirm_action_with(gen1, &[], |_| {
            Some(sample_outcome(
                run,
                profile,
                carbon_session::RunEnd::StopRequested,
                Some(false),
            ))
        }) {
            CloseGuardAction::Blocked(event) => {
                assert_eq!(event.profile_id, Some(profile));
                assert_eq!(event.run_id, Some(run));
                assert_eq!(
                    event.snapshot.exit_blocked_message.as_deref(),
                    Some(event.message.as_str())
                );
                assert!(event.snapshot.sequence > before_seq);
            }
            _ => panic!("unconfirmed drain must block close and persist message"),
        }

        // If another job started while CloseGuard was open, confirm must ignore it.
        let java_job = jobs.begin(profile, Work::Java).unwrap();
        assert!(matches!(
            jobs.close_guard_confirm_action_with(gen1, &[], |_| None),
            CloseGuardAction::Ignore
        ));
        drop(java_job);

        // Stale CloseGuard must not clear exit state on a newer session generation.
        let job2 = jobs.begin(profile, Work::Session).unwrap();
        let gen2 = job2.session_generation.unwrap();
        let _ = request_stop_with(&jobs, profile, true, &[], |_| {
            panic!("stop must not run before admission");
        })
        .unwrap();
        assert!(jobs.keep_sample_open_for_generation(gen1, &[]).is_none());
        let snap2 = jobs.session_snapshot(&[]);
        assert!(snap2.exit_after_sample);
        assert!(snap2.pending_sample_stop);
        assert!(matches!(
            jobs.close_guard_confirm_action_with(gen1, &[], |_| None),
            CloseGuardAction::Ignore
        ));
        assert!(matches!(
            jobs.close_guard_confirm_action_with(gen2, &[], |_| None),
            CloseGuardAction::StopActiveSession(id) if id == profile
        ));
        drop(job2);
    }

    #[test]
    fn unknown_run_is_treated_as_already_retired_without_clearing_exit() {
        let jobs = SetupJobs::default();
        let profile = Uuid::new_v4();
        let run = Uuid::new_v4();
        let job = jobs.begin(profile, Work::Session).unwrap();
        let generation = job.session_generation.unwrap();
        assert!(jobs.bind_admitted(generation, run));
        let live = [sample_state(
            run,
            profile,
            carbon_session::RunPhase::Running,
        )];

        // Case 1: request_stop_with_control sees UnknownRun with a drained retained outcome.
        let result = request_stop_with_control(
            &jobs,
            profile,
            Some(generation),
            true,
            &live,
            Vec::new,
            |id| {
                (id == run).then(|| {
                    sample_outcome(run, profile, carbon_session::RunEnd::Completed, Some(true))
                })
            },
            |_| Err(carbon_session::RunControlError::UnknownRun),
        )
        .unwrap();
        assert_eq!(result.status, SessionStopStatus::Unavailable);
        assert_eq!(result.requested, 0);
        assert!(result.snapshot.exit_after_sample);
        assert!(result.snapshot.exit_blocked_message.is_none());
        assert!(matches!(
            jobs.finish_session_exit_check_with(generation, &[], |_| None),
            ExitDecision::CloseWindow(_)
        ));
        drop(job);

        // Case 2: dispatch_pending_stop treats UnknownRun (absent from active_runs) as retired.
        let job = jobs.begin(profile, Work::Session).unwrap();
        let generation = job.session_generation.unwrap();
        let run2 = Uuid::new_v4();
        let _ = request_stop_with(&jobs, profile, true, &[], |_| {
            panic!("stop must not run before admission");
        })
        .unwrap();
        assert!(jobs.bind_admitted(generation, run2));
        let snapshot = dispatch_pending_stop(
            &jobs,
            generation,
            run2,
            Vec::new,
            |_| None,
            |_| Err(carbon_session::RunControlError::UnknownRun),
        )
        .unwrap();
        assert!(snapshot.exit_after_sample);
        assert!(!snapshot.pending_sample_stop);
        assert!(snapshot.exit_blocked_message.is_none());
        assert!(matches!(
            jobs.finish_session_exit_check_with(generation, &[], |_| None),
            ExitDecision::Blocked(_)
        ));
        drop(job);
    }

    #[test]
    fn exact_id_matching_and_retained_outcome_fallback_are_enforced() {
        let mut sup = SampleSupervision::default();
        let instance = Uuid::new_v4();
        let other_instance = Uuid::new_v4();
        let run = Uuid::new_v4();
        let other_run = Uuid::new_v4();
        let generation = sup.reset_for_session(instance);

        // Updates before bind_admitted are rejected even if run/instance match.
        assert!(!sup.record_update(
            generation,
            carbon_session::RunUpdate::State(sample_state(
                run,
                instance,
                carbon_session::RunPhase::Running
            ))
        ));
        assert!(!sup.record_retained_outcome(
            generation,
            SessionOutcomeDto::from(&sample_outcome(
                run,
                instance,
                carbon_session::RunEnd::Completed,
                Some(true),
            ))
        ));

        assert!(sup.bind_admitted(generation, run));
        // Mismatched instance or mismatched run ID are rejected.
        assert!(!sup.record_update(
            generation,
            carbon_session::RunUpdate::State(sample_state(
                run,
                other_instance,
                carbon_session::RunPhase::Running
            ))
        ));
        assert!(!sup.record_update(
            generation,
            carbon_session::RunUpdate::Finished(sample_outcome(
                run,
                other_instance,
                carbon_session::RunEnd::Completed,
                Some(true),
            ))
        ));
        assert!(!sup.record_retained_outcome(
            generation,
            SessionOutcomeDto::from(&sample_outcome(
                other_run,
                instance,
                carbon_session::RunEnd::Completed,
                Some(true),
            ))
        ));
        assert!(!sup.record_retained_outcome(
            generation,
            SessionOutcomeDto::from(&sample_outcome(
                run,
                other_instance,
                carbon_session::RunEnd::Completed,
                Some(true),
            ))
        ));

        // finish_session_exit_check_with rejects mismatched fallback outcomes and
        // accepts a matching drained outcome.
        let jobs = SetupJobs::default();
        let job = jobs.begin(instance, Work::Session).unwrap();
        let generation = job.session_generation.unwrap();
        assert!(jobs.bind_admitted(generation, run));
        let _ = request_stop_with(
            &jobs,
            instance,
            true,
            &[sample_state(
                run,
                instance,
                carbon_session::RunPhase::Running,
            )],
            |id| {
                Ok(sample_state(
                    id,
                    instance,
                    carbon_session::RunPhase::Draining,
                ))
            },
        )
        .unwrap();
        assert!(matches!(
            jobs.finish_session_exit_check_with(generation, &[], |_| {
                Some(sample_outcome(
                    run,
                    other_instance,
                    carbon_session::RunEnd::Completed,
                    Some(true),
                ))
            }),
            ExitDecision::Blocked(_)
        ));
        drop(job);

        let job = jobs.begin(instance, Work::Session).unwrap();
        let generation = job.session_generation.unwrap();
        assert!(jobs.bind_admitted(generation, run));
        let _ = request_stop_with(
            &jobs,
            instance,
            true,
            &[sample_state(
                run,
                instance,
                carbon_session::RunPhase::Running,
            )],
            |id| {
                Ok(sample_state(
                    id,
                    instance,
                    carbon_session::RunPhase::Draining,
                ))
            },
        )
        .unwrap();
        assert!(matches!(
            jobs.finish_session_exit_check_with(generation, &[], |id| {
                assert_eq!(id, run);
                Some(sample_outcome(
                    run,
                    instance,
                    carbon_session::RunEnd::StopRequested,
                    Some(true),
                ))
            }),
            ExitDecision::CloseWindow(_)
        ));
        drop(job);
    }

    #[test]
    fn snapshot_sequence_is_strictly_monotonic_across_sessions() {
        let jobs = SetupJobs::default();
        let profile = Uuid::new_v4();
        let run1 = Uuid::new_v4();
        let job1 = jobs.begin(profile, Work::Session).unwrap();
        let gen1 = job1.session_generation.unwrap();
        let s1 = jobs.session_snapshot(&[]).sequence;
        assert!(jobs.bind_admitted(gen1, run1));
        let s2 = jobs.session_snapshot(&[]).sequence;
        assert!(jobs
            .record_session_update(
                gen1,
                carbon_session::RunUpdate::State(sample_state(
                    run1,
                    profile,
                    carbon_session::RunPhase::Running
                ))
            )
            .is_some());
        let s3 = jobs.session_snapshot(&[]).sequence;
        drop(job1);
        let s4 = jobs.session_snapshot(&[]).sequence;

        let job2 = jobs.begin(profile, Work::Session).unwrap();
        let s5 = jobs.session_snapshot(&[]).sequence;
        assert!(s1 < s2 && s2 < s3 && s3 < s4 && s4 < s5);
        drop(job2);
    }
}
