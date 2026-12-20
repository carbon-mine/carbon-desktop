// SPDX-License-Identifier: MPL-2.0
//! Untimed eager SVG geometry for the disposable saved-server fixture.

use gpui::{Bounds, Div, Pixels, ScrollHandle, px};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    io::Write,
    path::Path,
    rc::Rc,
};

const FIXTURE_ROWS: usize = 100;
const ORDINALS: [usize; 4] = [0, 1, 2, FIXTURE_ROWS - 1];

pub(super) struct Capture {
    width: Pixels,
    emitted: Rc<Cell<bool>>,
    warm: Option<super::home_warm_scroll::Probe>,
}

impl Capture {
    pub(super) fn from_fixture(root: &Path) -> Option<Self> {
        if !cfg!(debug_assertions) {
            return None;
        }
        let width = match std::env::var("CARBON_EXPERIMENT_SAVED_SERVER_GEOMETRY")
            .ok()?
            .as_str()
        {
            "480" => px(480.),
            "330" => px(330.),
            _ => return None,
        };
        if std::env::var_os("CARBON_RESPONSIVENESS").is_some_and(|value| value == "1") {
            return None;
        }
        crate::dev_fixtures::reopen_set(root).ok()?;
        Some(Self {
            width,
            emitted: Rc::default(),
            warm: super::home_warm_scroll::Probe::from_env(),
        })
    }

    pub(super) fn width(&self) -> Pixels {
        self.width
    }

    pub(super) fn begin(&self, count: usize, query: &str) -> Option<Frame> {
        if self.warm.is_some() || self.emitted.get() || count != FIXTURE_ROWS || !query.is_empty() {
            return None;
        }
        Some(Frame {
            samples: Rc::default(),
            width: self.width,
            emitted: self.emitted.clone(),
        })
    }

    pub(super) fn warm(&self) -> Option<&super::home_warm_scroll::Probe> {
        self.warm.as_ref()
    }
}

#[derive(Default)]
struct Sample {
    body: Option<Bounds<Pixels>>,
    parts: Vec<Bounds<Pixels>>,
    labels: Vec<Bounds<Pixels>>,
    text: [Option<Bounds<Pixels>>; 3],
    selected: bool,
}

type Samples = Rc<RefCell<[Sample; ORDINALS.len()]>>;

pub(super) struct Frame {
    samples: Samples,
    width: Pixels,
    emitted: Rc<Cell<bool>>,
}

impl Frame {
    pub(super) fn row(&self, ordinal: usize) -> Option<Row> {
        ORDINALS
            .iter()
            .position(|index| *index == ordinal)
            .map(|slot| Row {
                samples: self.samples.clone(),
                slot,
            })
    }

    pub(super) fn observe(self, list: Div, scroll: ScrollHandle) -> Div {
        // The stack callback runs after its children, which all use the same
        // popup-local coordinates and the active scroll offset. The eager
        // tree lays out the tail even when it is outside the clip.
        list.on_children_prepainted(move |rows, window, _| {
            if self.emitted.get() || rows.len() != FIXTURE_ROWS {
                return;
            }
            let samples = self.samples.borrow();
            let Some(samples) = ORDINALS
                .iter()
                .zip(samples.iter())
                .map(|(&ordinal, sample)| {
                    let [name, address] = sample.labels.as_slice() else {
                        return None;
                    };
                    if sample.parts.len() != if sample.selected { 3 } else { 2 } {
                        return None;
                    }
                    Some(json!({
                        "index": ordinal,
                        "selected": sample.selected,
                        "row": rect(&rows[ordinal]),
                        "body": rect(sample.body.as_ref()?),
                        "mark": rect(&sample.parts[0]),
                        "column": rect(&sample.parts[1]),
                        "name": rect(name),
                        "name_text": rect(sample.text[0].as_ref()?),
                        "address": rect(address),
                        "address_text": rect(sample.text[1].as_ref()?),
                        "current": sample.parts.get(2).map(rect),
                        "current_text": sample.text[2].as_ref().map(rect),
                    }))
                })
                .collect::<Option<Vec<Value>>>()
            else {
                return;
            };
            let viewport = window.viewport_size();
            let offset = scroll.offset();
            let receipt = json!({
                "requested_width": f64::from(self.width),
                "scale": window.scale_factor(),
                "rem_size": f64::from(window.rem_size()),
                "client_size": [f64::from(viewport.width), f64::from(viewport.height)],
                "scroll_viewport": rect(&scroll.bounds()),
                "content_mask": rect(&window.content_mask().bounds),
                "scroll_offset": [f64::from(offset.x), f64::from(offset.y)],
                "rows": samples,
            });
            self.emitted.set(true);
            let mut stdout = std::io::stdout().lock();
            let _ = writeln!(stdout, "CARBON_SAVED_SERVER_GEOMETRY {receipt}");
            let _ = stdout.flush();
        })
    }
}

#[derive(Clone)]
pub(super) struct Row {
    samples: Samples,
    slot: usize,
}

#[derive(Clone, Copy)]
pub(super) enum Label {
    Name,
    Address,
    Current,
}

impl Row {
    pub(super) fn observe_shell(self, shell: Div) -> Div {
        shell.on_children_prepainted(move |children, _, _| {
            self.samples.borrow_mut()[self.slot].body = children.first().copied()
        })
    }

    pub(super) fn observe_body(self, body: Div, selected: bool) -> Div {
        body.on_children_prepainted(move |children, _, _| {
            let mut samples = self.samples.borrow_mut();
            samples[self.slot].selected = selected;
            samples[self.slot].parts = children;
        })
    }

    pub(super) fn observe_labels(self, column: Div) -> Div {
        column.on_children_prepainted(move |children, _, _| {
            self.samples.borrow_mut()[self.slot].labels = children
        })
    }

    pub(super) fn observe_text(self, element: Div, label: Label) -> Div {
        element.on_children_prepainted(move |children, _, _| {
            self.samples.borrow_mut()[self.slot].text[label as usize] = children.first().copied()
        })
    }
}

fn rect(bounds: &Bounds<Pixels>) -> [f64; 4] {
    [
        f64::from(bounds.origin.x),
        f64::from(bounds.origin.y),
        f64::from(bounds.size.width),
        f64::from(bounds.size.height),
    ]
}
