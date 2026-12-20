// SPDX-License-Identifier: MPL-2.0
//! CDESK-38 S3. Only the disposable comparison library can present these
//! built-in samples. No provider, file picker or acquisition path is involved.

use super::{Kind, Popup};
use crate::{Launcher, Surface, Tab, accessibility::Accessibility, theme::Palette};
use accesskit::Role;
use carbon_catalog::{
    DependencyType, ExactVersionError, ExactVersionRequest, VersionDependency, match_exact_version,
};
use carbon_compat::{GameVersion, RuntimeTarget};
use carbon_profiles::{LibraryMode, Profile};
use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, ScrollHandle, Stateful, Subscription, Task,
    WeakEntity, Window, div, point, prelude::*, px,
};
use gpui_component::StyledExt;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Sample {
    First,
    Second,
}

impl Sample {
    fn id(self) -> &'static str {
        match self {
            Self::First => "Build001",
            Self::Second => "Build002",
        }
    }

    fn bytes(self) -> &'static [u8] {
        match self {
            Self::First => include_bytes!("version_review/sample-1.json"),
            Self::Second => include_bytes!("version_review/sample-2.json"),
        }
    }
}

impl Launcher {
    fn sample_profile(&self) -> Option<&Profile> {
        if !self.root.owns_comparison_library()
            || self.surface != Surface::Library
            || self.library_mode != LibraryMode::Instances
            || self.review
            || self.tab != Tab::Content
            || self.profile_issue.is_some()
        {
            return None;
        }
        self.selected_profile()
    }

    pub(crate) fn version_samples(&self, p: Palette, cx: &Context<Self>) -> Option<Div> {
        let profile = self.sample_profile()?;
        let title = "Sample catalog · offline";
        let mut buttons = div().flex().flex_wrap().gap_2();
        for sample in [Sample::First, Sample::Second] {
            let selected = profile.clone();
            buttons = buttons.child(self.command(
                p,
                sample.id(),
                format!("Review {}", sample.id()),
                false,
                self.busy() || self.popup.is_some(),
                cx,
                move |launcher, window, cx| {
                    // Recheck even for a queued accessibility activation.
                    if launcher.busy()
                        || launcher.popup.is_some()
                        || launcher.sample_profile() != Some(&selected)
                    {
                        return;
                    }
                    let request = Request::new(&selected, sample);
                    super::open(
                        launcher,
                        Kind::CatalogVersion(Box::new(request)),
                        window,
                        cx,
                    );
                },
            ));
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(self.accessibility.text(
                    div().font_semibold().child(title),
                    "sample-catalog-heading",
                    title,
                    Role::Heading,
                ))
                .child(buttons),
        )
    }
}

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct Request {
    token: Uuid,
    profile: Profile,
    sample: Sample,
    exact: ExactVersionRequest,
}

impl Request {
    fn new(profile: &Profile, sample: Sample) -> Self {
        Self {
            token: Uuid::new_v4(),
            profile: profile.clone(),
            sample,
            exact: ExactVersionRequest::parse("Demo0001", sample.id()).expect("fixed sample IDs"),
        }
    }

    fn read(&self, bytes: &[u8]) -> Result<Details, ExactVersionError> {
        let target = RuntimeTarget::new(
            GameVersion::parse(self.profile.version.id())
                .map_err(|_| ExactVersionError::InvalidGameVersion)?,
            self.profile
                .imported_pack
                .as_ref()
                .and_then(|pack| pack.loader.clone()),
        );
        let result = match_exact_version(bytes, &self.exact, &target)?;
        let record = result.record();
        let file = record.primary_file();
        let digest = file.identity().sha512().as_str();
        // Break the full digest into short groups for narrow popup widths.
        let grouped = (0..digest.len())
            .step_by(16)
            .map(|start| &digest[start..start + 16])
            .collect::<Vec<_>>()
            .join(" ");
        Ok(Details {
            matches_target: result.is_compatible(),
            file: format!(
                "{} · {} bytes\nSHA-512  {grouped}",
                file.filename(),
                file.identity().size()
            ),
            declarations: record.dependencies().map(declarations),
        })
    }
}

struct Details {
    matches_target: bool,
    file: String,
    declarations: Option<Vec<String>>,
}

// Only compare complete exact IDs from this declaration list. No target is
// inferred from a filename, and optional alternatives remain unselected.
fn contradicts(left: &VersionDependency, right: &VersionDependency) -> bool {
    use DependencyType::{Incompatible, Required};
    let (Some(a), Some(b), Some(v), Some(w)) = (
        left.project_id(),
        right.project_id(),
        left.version_id(),
        right.version_id(),
    ) else {
        return false;
    };
    a == b
        && match (left.relation(), right.relation()) {
            (Required, Required) => v != w,
            (Required, Incompatible) | (Incompatible, Required) => v == w,
            _ => false,
        }
}

fn declarations(rows: &[VersionDependency]) -> Vec<String> {
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            let label = match row.relation() {
                DependencyType::Required => "Required",
                DependencyType::Optional => "Optional, unselected",
                DependencyType::Incompatible => "Declared incompatible",
                DependencyType::Embedded => "Declared embedded",
            };
            let target = match (row.project_id(), row.version_id()) {
                (Some(project), Some(version)) => format!("{project} / {version}"),
                (Some(project), None) => format!("Project {project}"),
                (None, Some(version)) => format!("Version {version}"),
                (None, None) => match row.display_filename() {
                    Some(name) => format!("Label only · {name}"),
                    None => "Unidentified target".to_owned(),
                },
            };
            let mut line = format!("{}. {label} · {target}", index + 1);
            if let Some(other) = rows
                .iter()
                .position(|candidate| contradicts(row, candidate))
            {
                line.push_str(&format!(" · Contradicts row {}", other + 1));
            }
            line
        })
        .collect()
}

enum State {
    Loading,
    Ready(Details),
    Failed,
    SelectionChanged,
    Closed,
}

struct Review {
    request: Request,
    state: State,
}

impl Review {
    fn close(&mut self) {
        self.state = State::Closed;
    }

    // Invalidation is terminal for this ticket, even if Back later restores
    // the same instance. A new selection must open its own review.
    fn invalidate_if_changed(&mut self, selected: Option<&Profile>) -> bool {
        if matches!(self.state, State::Loading | State::Ready(_))
            && selected != Some(&self.request.profile)
        {
            self.state = State::SelectionChanged;
            return true;
        }
        false
    }

    fn complete(
        &mut self,
        ticket: &Request,
        selected: Option<&Profile>,
        result: Result<Details, ExactVersionError>,
    ) -> bool {
        if !matches!(self.state, State::Loading) || ticket != &self.request {
            return false;
        }
        self.state = match result {
            _ if selected != Some(&ticket.profile) => State::SelectionChanged,
            Ok(details) => State::Ready(details),
            Err(_) => State::Failed,
        };
        true
    }
}

pub(super) struct Dialog {
    review: Review,
    task: Option<Task<()>>,
    _changes: Option<Subscription>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl Dialog {
    pub(super) fn new(
        request: Request,
        owner: Option<Entity<Launcher>>,
        window: &mut Window,
        cx: &mut Context<Popup>,
    ) -> Self {
        // History can change in the launcher on hosts without native owner
        // disabling. Invalidate immediately even if the popup is otherwise idle.
        let changes = owner.map(|owner| {
            cx.observe(&owner, |popup, owner, cx| {
                if let Some(dialog) = &mut popup.version_review
                    && dialog
                        .review
                        .invalidate_if_changed(owner.read(cx).sample_profile())
                {
                    cx.notify();
                }
            })
        });
        let ticket = request.clone();
        let work = cx.background_executor().spawn(async move {
            let result = ticket.read(ticket.sample.bytes());
            (ticket, result)
        });
        let task = cx.spawn_in(window, async move |popup, cx| {
            let (ticket, result) = work.await;
            let _ = popup.update_in(cx, |popup, window, cx| {
                let Some(dialog) = &mut popup.version_review else {
                    return;
                };
                let Some(owner) = popup.owner.upgrade() else {
                    return;
                };
                let launcher = owner.read(cx);
                if launcher
                    .popup
                    .is_some_and(|handle| handle.window_id() == window.window_handle().window_id())
                    && dialog
                        .review
                        .complete(&ticket, launcher.sample_profile(), result)
                {
                    cx.notify();
                }
            });
        });
        let focus = cx.focus_handle().tab_stop(true);
        focus.focus(window);
        Self {
            review: Review {
                request,
                state: State::Loading,
            },
            task: Some(task),
            _changes: changes,
            focus,
            scroll: ScrollHandle::new(),
        }
    }

    // A paint can precede the owner notification. Only a completed result
    // needs this check; the launcher is still being edited during initial open.
    pub(super) fn check_ready(&mut self, owner: &WeakEntity<Launcher>, cx: &Context<Popup>) {
        if matches!(self.review.state, State::Ready(_)) {
            let owner = owner.upgrade();
            self.review.invalidate_if_changed(
                owner
                    .as_ref()
                    .and_then(|owner| owner.read(cx).sample_profile()),
            );
        }
    }

    // The native close path also drops the owned task with this dialog.
    pub(super) fn cancel(&mut self) {
        self.review.close();
        drop(self.task.take());
    }

    pub(super) fn restore_opener(&self, launcher: &Launcher) {
        if launcher.sample_profile() == Some(&self.review.request.profile) {
            launcher
                .accessibility
                .focus_button_after_paint(self.review.request.sample.id());
        }
    }

    pub(super) fn scroll_by_key(&self, key: &str, initial: &FocusHandle, window: &Window) -> bool {
        if !initial.is_focused(window) && !self.focus.is_focused(window) {
            return false;
        }
        let offset = self.scroll.offset();
        let max = f32::from(self.scroll.max_offset().height);
        let page = f32::from(self.scroll.bounds().size.height);
        let Some(y) = super::validation_scroll_target(key, f32::from(offset.y), max, page) else {
            return false;
        };
        self.scroll.set_offset(point(offset.x, px(y)));
        true
    }

    pub(super) fn content(
        &self,
        body: Stateful<Div>,
        a11y: &Accessibility,
        p: Palette,
    ) -> AnyElement {
        let req = &self.review.request;
        let title = format!(
            "{} · Minecraft {}",
            req.profile.name,
            req.profile.version.id()
        );
        let ids = format!(
            "Offline sample · {} / {}",
            req.exact.project_id(),
            req.exact.version_id()
        );
        let mut body = body
            .track_focus(&self.focus)
            .track_scroll(&self.scroll)
            .child(
                a11y.text(
                    div()
                        .font_semibold()
                        .whitespace_normal()
                        .child(title.clone()),
                    "catalog-instance",
                    title,
                    Role::Heading,
                ),
            )
            .child(a11y.text(
                div().text_sm().child(ids.clone()),
                "catalog-version",
                ids,
                Role::Label,
            ));
        let (status, role) = match &self.review.state {
            State::Loading => ("Checking sample metadata…", Role::Status),
            State::Failed => (
                "Could not verify this selection. Close and select a sample again.",
                Role::Alert,
            ),
            State::SelectionChanged => (
                "The instance changed. Close and select a sample again.",
                Role::Alert,
            ),
            State::Closed => ("Closed", Role::Label),
            State::Ready(details) if details.matches_target => (
                "The game version and loader match. Gameplay is unverified.",
                Role::Status,
            ),
            State::Ready(_) => (
                "The declared game version or loader does not match this instance.",
                Role::Status,
            ),
        };
        body = body.child(a11y.text(
            div().text_sm().whitespace_normal().child(status),
            "catalog-status",
            status,
            role,
        ));
        if let State::Ready(details) = &self.review.state {
            body = body.child(
                a11y.text(
                    div()
                        .text_sm()
                        .whitespace_normal()
                        .child(details.file.clone()),
                    "catalog-file",
                    details.file.clone(),
                    Role::Label,
                ),
            );
            let label = match details.declarations.as_deref() {
                None => "Dependency metadata unavailable",
                Some([]) => "No dependencies declared",
                Some(_) => "Dependency declarations",
            };
            body = body.child(a11y.text(
                div().font_semibold().child(label),
                "catalog-heading",
                label,
                Role::Heading,
            ));
            for (index, line) in details.declarations.iter().flatten().enumerate() {
                body = body.child(a11y.text(
                    div().text_sm().whitespace_normal().child(line.clone()),
                    format!("catalog-row-{index}"),
                    line.clone(),
                    Role::Label,
                ));
            }
        }
        a11y.focus_group(
            body,
            "catalog-details",
            "Sample version details",
            Role::Group,
            &self.focus,
        )
        .with_focus_outline(p.ink())
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_profiles::VanillaVersion;
    use serde_json::{Value, json};

    fn profile() -> Profile {
        Profile {
            id: Uuid::new_v4(),
            name: "Synthetic instance".into(),
            version: VanillaVersion::Release26_3,
            icon_id: None,
            imported_pack: None,
            server_address: None,
            memory_mib: 2048,
            window_width: 1280,
            window_height: 720,
        }
    }

    #[test]
    fn sample_ids_are_exact_and_relations_do_not_change_target_matching() {
        let profile = profile();
        let first = Request::new(&profile, Sample::First);
        let details = first.read(first.sample.bytes()).unwrap();
        assert!(details.matches_target);
        assert_eq!(
            details.declarations.unwrap(),
            [
                "1. Required · Base0001 / Part0001 · Contradicts row 3",
                "2. Optional, unselected · More0001 / More0002",
                "3. Declared incompatible · Base0001 / Part0001 · Contradicts row 1",
                "4. Declared embedded · Label only · included.jar",
            ]
        );
        let second = Request::new(&profile, Sample::Second);
        let other = second.read(second.sample.bytes()).unwrap();
        assert!(!other.matches_target);
        assert_eq!(
            other.declarations.unwrap(),
            [
                "1. Optional, unselected · More0001 / More0002",
                "2. Optional, unselected · More0001 / More0003",
                "3. Declared incompatible · Base0001 / Part0001",
            ]
        );
        assert!(matches!(
            first.read(second.sample.bytes()),
            Err(ExactVersionError::VersionMismatch)
        ));
        let mut value: Value = serde_json::from_slice(first.sample.bytes()).unwrap();
        value["project_id"] = json!("Demo0002");
        assert!(matches!(
            first.read(&serde_json::to_vec(&value).unwrap()),
            Err(ExactVersionError::ProjectMismatch)
        ));
    }

    #[test]
    fn only_complete_mandatory_identities_can_conflict_across_versions() {
        let request = Request::new(&profile(), Sample::First);
        let mut value: Value = serde_json::from_slice(request.sample.bytes()).unwrap();
        let rows = |value: &Value| {
            request
                .read(&serde_json::to_vec(value).unwrap())
                .unwrap()
                .declarations
        };
        value["dependencies"] = json!([
            {"dependency_type":"required","project_id":"Base0001","version_id":"Part0001"},
            {"dependency_type":"required","project_id":"Base0001","version_id":"Part0002"},
            {"dependency_type":"incompatible","project_id":"Base0001"},
            {"dependency_type":"required"}
        ]);
        assert_eq!(
            rows(&value).unwrap(),
            [
                "1. Required · Base0001 / Part0001 · Contradicts row 2",
                "2. Required · Base0001 / Part0002 · Contradicts row 1",
                "3. Declared incompatible · Project Base0001",
                "4. Required · Unidentified target",
            ]
        );
        value["dependencies"] = json!([]);
        assert_eq!(rows(&value), Some(vec![]));
        value.as_object_mut().unwrap().remove("dependencies");
        assert_eq!(rows(&value), None);
    }

    #[test]
    fn leaving_the_selection_invalidates_pending_and_ready_results_permanently() {
        let selected = profile();
        let ticket = Request::new(&selected, Sample::First);
        let mut edited = selected.clone();
        edited.version = VanillaVersion::Release1_21_1;
        for stale in [None, Some(profile()), Some(edited)] {
            for ready in [false, true] {
                let mut review = Review {
                    request: ticket.clone(),
                    state: State::Loading,
                };
                let result = || ticket.read(ticket.sample.bytes());
                if ready {
                    assert!(review.complete(&ticket, Some(&selected), result()));
                    assert!(matches!(review.state, State::Ready(_)));
                }
                assert!(!review.invalidate_if_changed(Some(&selected)));
                assert!(review.invalidate_if_changed(stale.as_ref()));
                assert!(!review.invalidate_if_changed(Some(&selected)));
                assert!(!review.complete(&ticket, Some(&selected), result()));
                assert!(matches!(review.state, State::SelectionChanged));
                review.close();
                assert!(!review.invalidate_if_changed(None));
                assert!(matches!(review.state, State::Closed));
            }
        }
    }

    #[test]
    fn only_the_original_pending_selection_can_receive_a_result_once() {
        let selected = profile();
        let ticket = Request::new(&selected, Sample::First);
        let result = || ticket.read(ticket.sample.bytes());
        let loading = || Review {
            request: ticket.clone(),
            state: State::Loading,
        };
        let mut review = loading();
        let old = Request::new(&selected, Sample::First);
        assert!(!review.complete(&old, Some(&selected), result()));
        let mut wrong_pair = ticket.clone();
        wrong_pair.exact = ExactVersionRequest::parse("Demo0001", Sample::Second.id()).unwrap();
        assert!(!review.complete(&wrong_pair, Some(&selected), result()));
        assert!(matches!(review.state, State::Loading));
        assert!(review.complete(&ticket, Some(&selected), result()));
        assert!(!review.complete(&ticket, Some(&selected), ticket.read(b"invalid")));
        assert!(matches!(review.state, State::Ready(_)));

        let mut changed = selected.clone();
        changed.version = VanillaVersion::Release1_21_1;
        for stale in [None, Some(profile()), Some(changed)] {
            let mut review = loading();
            review.complete(&ticket, stale.as_ref(), result());
            assert!(matches!(review.state, State::SelectionChanged));
        }
        let mut closed = loading();
        closed.close();
        assert!(!closed.complete(&ticket, Some(&selected), result()));
        assert!(matches!(closed.state, State::Closed));
        let mut failed = loading();
        failed.complete(&ticket, Some(&selected), ticket.read(b"invalid"));
        assert!(matches!(failed.state, State::Failed));
    }
}
