// SPDX-License-Identifier: MPL-2.0
//! Branch-only sizing witness for a stable, already-painted saved-server list.

use crate::home_switcher_trace::{WarmTiming, emit_warm_scroll};
use gpui::{Bounds, Div, Pixels, Point, ScrollHandle, Size, TextStyle, Window, px, rems};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

const MAX_TIMED_FRAMES: usize = 6;

#[derive(Clone)]
pub(super) struct Probe {
    leaf: bool,
    timing: bool,
    raster_geometry: bool,
    state: Rc<State>,
}

#[derive(Default)]
struct State {
    eager: RefCell<Option<Observation>>,
    last_offset: Cell<Option<Point<Pixels>>>,
    reports: Cell<usize>,
    timed_frames: Cell<usize>,
    failed: Cell<bool>,
}

#[derive(Clone, PartialEq)]
struct Context {
    viewport: Size<Pixels>,
    scale: f32,
    rem: Pixels,
    text: TextStyle,
    rows: usize,
}

struct Observation {
    context: Context,
    clip: Bounds<Pixels>,
    scroll_bounds: Bounds<Pixels>,
    offset: Point<Pixels>,
    rows: Vec<Bounds<Pixels>>,
}

impl Probe {
    pub(super) fn from_env() -> Option<Self> {
        let leaf = match std::env::var("CARBON_EXPERIMENT_SAVED_SERVER_WARM_SCROLL")
            .ok()?
            .as_str()
        {
            "eager" => false,
            "leaf" => true,
            _ => return None,
        };
        Some(Self {
            leaf,
            timing: cfg!(windows)
                && std::env::var_os("CARBON_EXPERIMENT_SAVED_SERVER_WARM_TIMING")
                    .is_some_and(|value| value == "1"),
            raster_geometry: cfg!(windows)
                && std::env::var_os("CARBON_EXPERIMENT_SAVED_SERVER_RASTER_GEOMETRY")
                    .is_some_and(|value| value == "1"),
            state: Rc::default(),
        })
    }

    pub(super) fn invalidate(&self) {
        self.state.eager.take();
        self.state.last_offset.set(None);
    }

    pub(super) fn plan(&self, window: &Window, scroll: &ScrollHandle, rows: usize) -> Frame {
        let context = Context {
            viewport: window.viewport_size(),
            scale: window.scale_factor(),
            rem: window.rem_size(),
            text: window.text_style(),
            rows,
        };
        let offset = scroll.offset();
        let first = self.state.last_offset.get().is_none();
        let eager = self.state.eager.borrow();
        let predicted = eager
            .as_ref()
            .filter(|eager| {
                !self.state.failed.get()
                    && self
                        .state
                        .last_offset
                        .get()
                        .is_some_and(|last| last != offset)
                    && eager.context == context
                    && eager.scroll_bounds == scroll.bounds()
                    && offset.x == eager.offset.x
                    && f32::from(offset.y).is_finite()
                    && offset.y == offset.y.round()
                    && eager.offset.y == eager.offset.y.round()
                    && offset.y <= px(0.)
                    && offset.y >= -scroll.max_offset().height
                    && context.scale == 1.0
            })
            .map(|eager| {
                eager
                    .rows
                    .iter()
                    .map(|row| translated(row, eager.offset.y, offset.y))
                    .collect::<Vec<_>>()
            });

        let mut placeholders = vec![false; rows];
        if self.leaf
            && let (Some(predicted), Some(eager)) = (&predicted, eager.as_ref())
        {
            let band = eager.clip.dilate(px(116.));
            for (marker, row) in placeholders.iter_mut().zip(predicted) {
                *marker = !intersects(row, &band);
            }
        }
        // This is the original TextLayout calculation before Taffy snaps the
        // cumulative edges. At 1x the two native single-line labels add in
        // the same coordinate space as the fixed-height mark.
        let line = |size| context.text.line_height.to_pixels(size, context.rem);
        let body_height = (line(context.text.font_size) + line(rems(0.75).into())).max(px(26.));
        let timed_frames = self.state.timed_frames.get();
        let timing = if self.timing && predicted.is_some() && timed_frames < MAX_TIMED_FRAMES {
            self.state.timed_frames.set(timed_frames + 1);
            Some(WarmTiming::new())
        } else {
            None
        };
        Frame {
            probe: self.clone(),
            context,
            scroll: scroll.clone(),
            offset,
            predicted,
            placeholders,
            body_height,
            first,
            timing,
        }
    }
}

pub(super) struct Frame {
    probe: Probe,
    context: Context,
    scroll: ScrollHandle,
    offset: Point<Pixels>,
    predicted: Option<Vec<Bounds<Pixels>>>,
    placeholders: Vec<bool>,
    body_height: Pixels,
    first: bool,
    timing: Option<WarmTiming>,
}

impl Frame {
    pub(super) fn placeholder(&self, index: usize) -> Option<Pixels> {
        self.placeholders[index].then_some(self.body_height)
    }

    pub(super) fn timing(&self) -> Option<WarmTiming> {
        self.timing.clone()
    }

    pub(super) fn observe(self, list: Div) -> Div {
        list.on_children_prepainted(move |rows, window, _| {
            let state = &self.probe.state;
            let actual_offset = self.scroll.offset();
            let scroll_bounds = self.scroll.bounds();
            let clip = window.content_mask().bounds;
            let omitted = self
                .placeholders
                .iter()
                .filter(|&&placeholder| placeholder)
                .count();
            let overlap = rows
                .iter()
                .zip(&self.placeholders)
                .any(|(row, placeholder)| *placeholder && intersects(row, &clip));
            let stable_clip = state
                .eager
                .borrow()
                .as_ref()
                .is_some_and(|eager| eager.clip == clip);
            let exact = self.predicted.as_ref().is_some_and(|expected| {
                expected.len() == rows.len()
                    && expected
                        .iter()
                        .zip(&rows)
                        .all(|(expected, actual)| edges(expected) == edges(actual))
            });
            let invalid_count = rows.len() != self.placeholders.len();
            let failed = invalid_count
                || (omitted != 0 && (overlap || !exact || !stable_clip || self.offset != actual_offset));
            if failed {
                // Evidence only: this provisional frame may already contain
                // a visible gap. Reject the run and return to eager next frame.
                state.failed.set(true);
                window.on_next_frame(|window, _| window.refresh());
            }
            let moved = state
                .last_offset
                .replace(Some(actual_offset))
                .is_some_and(|last| last != actual_offset);
            let reports = state.reports.get();
            if failed || (reports < 12 && (self.first || moved)) {
                state.reports.set(reports + 1);
                let arm = if self.probe.leaf { "leaf" } else { "eager" };
                let first = self.first;
                let client = self.context.viewport;
                let predicted = self.predicted.is_some();
                let raster_window = if self.probe.raster_geometry {
                    raster_window_id(window)
                } else {
                    None
                };
                let record = move |rows: &[Bounds<Pixels>]| {
                    let mut result = json!({
                        "arm": arm,
                        "first": first,
                        "rows": rows.len(),
                        "bodies": rows.len().saturating_sub(omitted),
                        "offset_y": f64::from(actual_offset.y),
                        "client": [f64::from(client.width), f64::from(client.height)],
                        "viewport": [f64::from(clip.size.width), f64::from(clip.size.height)],
                        "clip_origin": [f64::from(clip.origin.x), f64::from(clip.origin.y)],
                        "predicted": predicted,
                        "pixel_edges_match": exact,
                        "shell_edges": rows.iter().map(|row| edges(row).map(|edge| f64::from(edge) as i32)).collect::<Vec<_>>(),
                        "overlap": overlap,
                        "failed": failed,
                    });
                    if let Some(window_id) = raster_window.as_ref() {
                        result["raster_window"] = json!(window_id);
                    }
                    result
                };
                if let Some(timing) = &self.timing {
                    // Hold the same raw geometry in both arms. Large JSON
                    // allocation and stdout happen after the adapter interval.
                    let captured = rows.clone();
                    timing.attach(move || record(&captured));
                } else {
                    emit_warm_scroll(record(&rows));
                }
            }
            if omitted == 0 && rows.len() == self.context.rows {
                state.eager.replace(Some(Observation {
                    context: self.context.clone(),
                    clip,
                    scroll_bounds,
                    offset: actual_offset,
                    rows,
                }));
            }
        })
    }
}

#[cfg(windows)]
fn raster_window_id(window: &Window) -> Option<String> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(raw) => Some(raw.hwnd.get().to_string()),
        _ => None,
    }
}

#[cfg(not(windows))]
fn raster_window_id(_: &Window) -> Option<String> {
    None
}

fn intersects(row: &Bounds<Pixels>, clip: &Bounds<Pixels>) -> bool {
    row.bottom() > clip.top()
        && row.top() < clip.bottom()
        && row.right() > clip.left()
        && row.left() < clip.right()
}

fn translated(row: &Bounds<Pixels>, old_offset: Pixels, new_offset: Pixels) -> Bounds<Pixels> {
    // At 1x with integral offsets, both layout and scrolling use the same
    // device-pixel grid. Fractional offsets stay on the eager path.
    let mut row = *row;
    row.origin.y += new_offset - old_offset;
    row
}

fn edges(row: &Bounds<Pixels>) -> [Pixels; 4] {
    [
        row.left().round(),
        row.top().round(),
        row.right().round(),
        row.bottom().round(),
    ]
}
