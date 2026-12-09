/* SPDX-License-Identifier: MPL-2.0 */
//! Read-only screenshot metadata for one instance.
//!
//! Presentation only. The caller loads `carbon_profiles::MediaInventory` off the
//! UI thread and hands the result back through an instance-tagged ticket. Rows
//! use the service's sanitized `display` label; the raw `file` name is ignored.

use crate::{
    accessibility::Accessibility,
    data::size_label,
    theme::{Palette, Preference},
};
use accesskit::Role;
use carbon_profiles::MediaInventory;
use gpui::{Context, Div, IntoElement, Render, Window, div, prelude::*, px};
use gpui_component::StyledExt;
use uuid::Uuid;

/// The largest number of metadata rows painted at once. The overview keeps a
/// compact preview in normal page flow instead of a nested scroll region.
const MAX_ROWS: usize = 8;

const LOADING: &str = "Reading screenshot metadata…";
const EMPTY: &str = "No screenshots yet.";
const INCOMPLETE: &str = "This list may be incomplete.";
const INCOMPLETE_EMPTY: &str = "No screenshots could be listed safely.";
const ERROR: &str = "Screenshot metadata is unavailable for this instance.";

/// One accepted load request. The instance tag prevents another instance's
/// result from being adopted; the sequence prevents an older reload from
/// replacing a newer one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LoadTicket {
    instance: Uuid,
    sequence: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Row {
    label: String,
    bytes: u64,
}

impl Row {
    fn accessible_label(&self) -> String {
        format!(
            "Screenshot: {}, {}",
            self.label,
            screenshot_size_label(self.bytes)
        )
    }
}

/// One instance's bounded, already-sanitized metadata.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Snapshot {
    instance: Uuid,
    rows: Vec<Row>,
    listed: usize,
    incomplete: bool,
}

impl Snapshot {
    fn from_inventory(instance: Uuid, inventory: MediaInventory) -> Self {
        let listed = inventory
            .entries
            .iter()
            .filter(|entry| entry.instance == instance)
            .count();
        let rows = inventory
            .entries
            .into_iter()
            .filter(|entry| entry.instance == instance)
            .take(MAX_ROWS)
            .map(|entry| Row {
                label: entry.display,
                bytes: entry.bytes,
            })
            .collect();
        Self {
            instance,
            rows,
            listed,
            incomplete: inventory.issue.is_some(),
        }
    }

    fn hidden(&self) -> usize {
        self.listed.saturating_sub(self.rows.len())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum State {
    Loading,
    Loaded(Snapshot),
    Error,
}

/// Pure state for one panel, kept separate from GPUI so the tagged handoff and
/// bounds are testable without a window.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Model {
    instance: Uuid,
    label: String,
    state: State,
    sequence: u64,
    pending: Option<LoadTicket>,
}

impl Model {
    fn new(instance: Uuid, label: impl Into<String>) -> Self {
        Self {
            instance,
            label: label.into(),
            state: State::Loading,
            sequence: 0,
            pending: None,
        }
    }

    fn set_instance(&mut self, instance: Uuid, label: impl Into<String>) {
        self.instance = instance;
        self.label = label.into();
        self.sequence = self.sequence.wrapping_add(1);
        self.pending = None;
        self.state = State::Loading;
    }

    /// Keep the visible name current without invalidating rows or a pending
    /// scan.
    fn set_label(&mut self, label: impl Into<String>) {
        self.label = label.into();
    }

    fn begin(&mut self) -> LoadTicket {
        self.sequence = self.sequence.wrapping_add(1);
        let ticket = LoadTicket {
            instance: self.instance,
            sequence: self.sequence,
        };
        self.pending = Some(ticket);
        self.state = State::Loading;
        ticket
    }

    /// Invalidate the current request without adopting anything that is still
    /// in flight. A later visible transition starts a fresh sequence.
    fn reset(&mut self) {
        self.sequence = self.sequence.wrapping_add(1);
        self.pending = None;
        self.state = State::Loading;
    }

    fn complete(&mut self, ticket: LoadTicket, result: Result<MediaInventory, String>) -> bool {
        if self.pending != Some(ticket) || ticket.instance != self.instance {
            return false;
        }
        self.pending = None;
        self.state = match result {
            Ok(inventory) => State::Loaded(Snapshot::from_inventory(self.instance, inventory)),
            // The service error string is dropped: it may contain a local path.
            Err(_) => State::Error,
        };
        true
    }
}

/// A bounded, read-only screenshot metadata subsection for one instance.
pub struct ScreenshotInventoryPanel {
    model: Model,
    preference: Preference,
    accessibility: Accessibility,
}

impl ScreenshotInventoryPanel {
    pub fn new(
        instance: Uuid,
        label: impl Into<String>,
        preference: Preference,
        accessibility: Accessibility,
    ) -> Self {
        Self {
            model: Model::new(instance, label),
            preference,
            accessibility,
        }
    }

    /// Retarget the panel and invalidate any in-flight result.
    pub fn set_instance(
        &mut self,
        instance: Uuid,
        label: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.model.set_instance(instance, label);
        cx.notify();
    }

    /// Refresh the instance name without starting another metadata scan.
    pub fn set_label(&mut self, label: impl Into<String>, cx: &mut Context<Self>) {
        let label = label.into();
        if self.model.label != label {
            self.model.set_label(label);
            cx.notify();
        }
    }

    /// Begin one load and return the ticket that must accompany its result.
    pub fn begin_load(&mut self, cx: &mut Context<Self>) -> LoadTicket {
        let ticket = self.model.begin();
        cx.notify();
        ticket
    }

    /// Invalidate an in-flight load when the panel stops being visible.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.model.reset();
        cx.notify();
    }

    /// Adopt a result only when it belongs to this instance and to the current
    /// pending request.
    pub fn complete_load(
        &mut self,
        ticket: LoadTicket,
        result: Result<MediaInventory, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let adopted = self.model.complete(ticket, result);
        if adopted {
            cx.notify();
        }
        adopted
    }

    /// Update the storefront palette used by the next paint.
    pub fn set_preference(&mut self, preference: Preference, cx: &mut Context<Self>) {
        if self.preference != preference {
            self.preference = preference;
            cx.notify();
        }
    }

    /// The instance this panel currently represents.
    pub fn instance(&self) -> Uuid {
        self.model.instance
    }

    fn count_text(&self) -> String {
        match &self.model.state {
            State::Loading => "Reading…".to_owned(),
            State::Error => "Unavailable".to_owned(),
            State::Loaded(snapshot) => match (snapshot.listed, snapshot.incomplete) {
                (0, _) => "0 screenshots".to_owned(),
                (1, true) => "At least 1 screenshot".to_owned(),
                (count, true) => format!("At least {count} screenshots"),
                (1, false) => "1 screenshot".to_owned(),
                (count, false) => format!("{count} screenshots"),
            },
        }
    }
}

impl Render for ScreenshotInventoryPanel {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::read(self.preference, window.appearance());
        let count = self.count_text();
        let scope = self.model.label.clone();
        let panel_label = format!("Screenshot metadata for {scope}");

        let header = row()
            .w_full()
            .min_w_0()
            .gap_3()
            .justify_between()
            .px_3()
            .py_2()
            .bg(p.layer)
            .border_b_1()
            .border_color(p.stroke)
            .child(
                self.accessibility.text(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(16.))
                        .font_semibold()
                        .child("Screenshots"),
                    "screenshot-heading",
                    "Screenshots",
                    Role::Heading,
                ),
            )
            .child(
                self.accessibility.text(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(p.muted)
                        .child(count.clone()),
                    "screenshot-count",
                    count,
                    Role::Label,
                ),
            );

        let mut body = col().w_full().min_w_0().gap_2().p_3();
        match &self.model.state {
            State::Loading => {
                body = body.child(self.accessibility.text(
                    div().text_sm().text_color(p.muted).child(LOADING),
                    "screenshot-loading",
                    LOADING,
                    Role::Status,
                ));
            }
            State::Error => {
                body = body.child(
                    self.accessibility.text(
                        div()
                            .w_full()
                            .min_w_0()
                            .border_1()
                            .border_color(p.warning)
                            .px_2()
                            .py_2()
                            .text_sm()
                            .text_color(p.warning)
                            .child(ERROR),
                        "screenshot-error",
                        ERROR,
                        Role::Alert,
                    ),
                );
            }
            State::Loaded(snapshot) => {
                if snapshot.incomplete {
                    body = body.child(
                        self.accessibility.text(
                            div()
                                .w_full()
                                .min_w_0()
                                .border_1()
                                .border_color(p.warning)
                                .px_2()
                                .py_2()
                                .text_sm()
                                .text_color(p.warning)
                                .child(INCOMPLETE),
                            "screenshot-incomplete",
                            INCOMPLETE,
                            Role::Status,
                        ),
                    );
                }

                if snapshot.rows.is_empty() {
                    let message = if snapshot.incomplete {
                        INCOMPLETE_EMPTY
                    } else {
                        EMPTY
                    };
                    body = body.child(self.accessibility.text(
                        div().text_sm().text_color(p.muted).child(message),
                        "screenshot-empty",
                        message,
                        Role::Label,
                    ));
                } else {
                    // A read-only preview stays in page flow. A nested scroll
                    // region here would be unreachable inside the overview's
                    // own scroll container.
                    let mut list = col().w_full().min_w_0().gap(px(2.));
                    for (index, entry) in snapshot.rows.iter().enumerate() {
                        list = list.child(self.accessibility.group(
                            row_element(entry, p),
                            format!("screenshot-row-{index}"),
                            entry.accessible_label(),
                            Role::ListItem,
                        ));
                    }
                    body = body.child(self.accessibility.group(
                        list,
                        "screenshot-rows",
                        "Screenshot entries",
                        Role::List,
                    ));

                    if snapshot.hidden() > 0 {
                        let summary = if snapshot.incomplete {
                            // The scan issue means `listed` is a lower bound, so
                            // do not present it as a complete total.
                            format!("Showing the first {} screenshots.", snapshot.rows.len())
                        } else {
                            format!(
                                "Showing {} of {} screenshots.",
                                snapshot.rows.len(),
                                snapshot.listed
                            )
                        };
                        body = body.child(self.accessibility.text(
                            div().text_xs().text_color(p.muted).child(summary.clone()),
                            "screenshot-overflow",
                            summary,
                            Role::Label,
                        ));
                    }
                }
            }
        }

        let panel = col()
            .id("screenshot-inventory")
            .w_full()
            .min_w_0()
            .bg(p.surface)
            .text_color(p.ink)
            .border_1()
            .border_color(p.stroke)
            .child(header)
            .child(body);

        self.accessibility
            .group(panel, "screenshot-inventory", panel_label, Role::Group)
    }
}

fn screenshot_size_label(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        size_label(bytes)
    }
}

fn row_element(entry: &Row, p: Palette) -> Div {
    row()
        .w_full()
        .min_w_0()
        .gap_3()
        .px_2()
        .py_2()
        .border_b_1()
        .border_color(p.stroke)
        .child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_sm()
                .child(entry.label.clone()),
        )
        .child(
            div()
                .flex_none()
                .text_xs()
                .text_color(p.muted)
                .child(screenshot_size_label(entry.bytes)),
        )
}

fn col() -> Div {
    div().flex().flex_col()
}

fn row() -> Div {
    div().flex().items_center()
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_profiles::{MediaEntry, MediaKind};

    fn entry(instance: Uuid, display: &str, file: &str, bytes: u64) -> MediaEntry {
        MediaEntry {
            instance,
            file: file.to_owned(),
            display: display.to_owned(),
            bytes,
            modified_ms: None,
            kind: MediaKind::Screenshot,
        }
    }

    fn inventory(entries: Vec<MediaEntry>, issue: Option<&str>) -> MediaInventory {
        MediaInventory {
            entries,
            issue: issue.map(str::to_owned),
        }
    }

    fn finish(model: &mut Model, entries: Vec<MediaEntry>, issue: Option<&str>) {
        let ticket = model.begin();
        assert!(model.complete(ticket, Ok(inventory(entries, issue))));
    }

    fn snapshot(model: &Model) -> &Snapshot {
        match &model.state {
            State::Loaded(snapshot) => snapshot,
            other => panic!("expected a loaded snapshot, got {other:?}"),
        }
    }

    #[test]
    fn snapshot_is_instance_tagged_and_never_keeps_raw_file_names() {
        let instance = Uuid::new_v4();
        let other = Uuid::new_v4();
        let mut model = Model::new(instance, "Forest");
        finish(
            &mut model,
            vec![
                entry(
                    instance,
                    "safe.png",
                    "C:\\Users\\person\\secret\\safe.png",
                    2_048,
                ),
                entry(other, "other.png", "other.png", 1),
            ],
            None,
        );

        let snapshot = snapshot(&model);
        assert_eq!(snapshot.instance, instance);
        assert_eq!(snapshot.rows.len(), 1);
        assert_eq!(snapshot.rows[0].label, "safe.png");
        assert_eq!(snapshot.listed, 1);
        assert_eq!(
            snapshot.rows[0].accessible_label(),
            "Screenshot: safe.png, 2 KiB"
        );
        assert!(!snapshot.rows[0].accessible_label().contains("secret"));
        assert!(!format!("{model:?}").contains("secret"));
        assert!(!format!("{model:?}").contains("person"));
        assert!(!format!("{model:?}").contains("other.png"));
    }

    #[test]
    fn small_files_show_exact_bytes() {
        let instance = Uuid::new_v4();
        let mut model = Model::new(instance, "Forest");
        finish(
            &mut model,
            vec![entry(instance, "tiny.png", "tiny.png", 512)],
            None,
        );

        let snapshot = snapshot(&model);
        assert_eq!(
            snapshot.rows[0].accessible_label(),
            "Screenshot: tiny.png, 512 B"
        );
    }

    #[test]
    fn incomplete_snapshot_keeps_bounded_existing_rows() {
        let instance = Uuid::new_v4();
        let entries = (0..MAX_ROWS + 5)
            .map(|index| {
                entry(
                    instance,
                    &format!("Shot {index:03}.png"),
                    &format!("Shot {index:03}.png"),
                    1,
                )
            })
            .collect();
        let mut model = Model::new(instance, "Forest");
        finish(
            &mut model,
            entries,
            Some("scan failed at C:\\Users\\person"),
        );

        let snapshot = snapshot(&model);
        assert!(snapshot.incomplete);
        assert_eq!(snapshot.rows.len(), MAX_ROWS);
        assert_eq!(snapshot.listed, MAX_ROWS + 5);
        assert_eq!(snapshot.hidden(), 5);
        assert!(!format!("{snapshot:?}").contains("C:\\Users"));
    }

    #[test]
    fn states_are_distinct_for_loading_empty_incomplete_and_error() {
        let instance = Uuid::new_v4();
        let mut model = Model::new(instance, "Forest");
        assert!(matches!(&model.state, State::Loading));

        finish(&mut model, Vec::new(), None);
        assert!(snapshot(&model).rows.is_empty());
        assert!(!snapshot(&model).incomplete);

        let mut incomplete = Model::new(instance, "Forest");
        finish(&mut incomplete, Vec::new(), Some("scan issue"));
        assert!(snapshot(&incomplete).rows.is_empty());
        assert!(snapshot(&incomplete).incomplete);

        let ticket = incomplete.begin();
        assert!(incomplete.complete(ticket, Err("raw path C:\\secret".into())));
        assert!(matches!(&incomplete.state, State::Error));
        assert!(!format!("{:?}", incomplete.state).contains("secret"));
    }

    #[test]
    fn rejects_stale_cross_instance_and_replayed_completions() {
        let instance = Uuid::new_v4();
        let other = Uuid::new_v4();
        let mut model = Model::new(instance, "Forest");

        let first = model.begin();
        let second = model.begin();
        assert!(!model.complete(first, Ok(inventory(Vec::new(), None))));
        assert!(matches!(&model.state, State::Loading));

        let forged = LoadTicket {
            instance: other,
            sequence: second.sequence,
        };
        assert!(!model.complete(forged, Ok(inventory(Vec::new(), None))));
        assert!(matches!(&model.state, State::Loading));

        assert!(model.complete(second, Ok(inventory(Vec::new(), None))));
        assert!(matches!(&model.state, State::Loaded(_)));
        assert!(!model.complete(second, Ok(inventory(Vec::new(), None))));
    }

    #[test]
    fn changing_instances_invalidates_an_in_flight_ticket() {
        let instance = Uuid::new_v4();
        let other = Uuid::new_v4();
        let mut model = Model::new(instance, "Forest");
        let old = model.begin();

        model.set_instance(other, "Coast");
        assert!(matches!(&model.state, State::Loading));
        assert!(!model.complete(old, Ok(inventory(Vec::new(), None))));
        assert_eq!(model.label, "Coast");

        let current = model.begin();
        assert!(model.complete(
            current,
            Ok(inventory(
                vec![entry(other, "Other.png", "Other.png", 1)],
                None
            ))
        ));
        let snapshot = snapshot(&model);
        assert_eq!(snapshot.instance, other);
        assert_eq!(snapshot.rows.len(), 1);
    }

    #[test]
    fn relabeling_keeps_rows_and_a_pending_scan() {
        let instance = Uuid::new_v4();
        let mut model = Model::new(instance, "Forest");
        finish(
            &mut model,
            vec![entry(instance, "Shot.png", "Shot.png", 1)],
            None,
        );

        model.set_label("Coast");
        assert_eq!(model.label, "Coast");
        assert_eq!(snapshot(&model).rows.len(), 1);

        let ticket = model.begin();
        model.set_label("Harbor");
        assert_eq!(model.label, "Harbor");
        assert_eq!(model.pending, Some(ticket));
        assert!(model.complete(ticket, Ok(inventory(Vec::new(), None))));
    }

    #[test]
    fn reset_invalidates_an_in_flight_ticket() {
        let instance = Uuid::new_v4();
        let mut model = Model::new(instance, "Forest");
        let stale = model.begin();

        model.reset();
        assert!(matches!(&model.state, State::Loading));
        assert!(!model.complete(stale, Ok(inventory(Vec::new(), None))));

        let current = model.begin();
        assert!(model.complete(
            current,
            Ok(inventory(
                vec![entry(instance, "Fresh.png", "Fresh.png", 1)],
                None
            ))
        ));
        assert_eq!(snapshot(&model).rows[0].label, "Fresh.png");
    }
}
