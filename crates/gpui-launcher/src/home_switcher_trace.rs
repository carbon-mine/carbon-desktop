// SPDX-License-Identifier: MPL-2.0
//! Branch-only, opt-in timing for the Home quick switcher.

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Window,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    io::Write,
    rc::Rc,
    sync::OnceLock,
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};

#[derive(Clone, Default)]
pub(crate) struct HomeSwitcherTrace(Option<Rc<Trace>>);

struct Trace {
    id: usize,
    canvas_server_mark: bool,
    start: Instant,
    phases_us: RefCell<BTreeMap<&'static str, u128>>,
    ready_rows: Cell<Option<usize>>,
    prepared_nodes: Cell<Option<usize>>,
    emitted: Cell<bool>,
}

impl HomeSwitcherTrace {
    pub(crate) fn start(enabled: bool) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        static CANVAS_SERVER_MARK: OnceLock<bool> = OnceLock::new();
        Self(enabled.then(|| {
            let canvas_server_mark = *CANVAS_SERVER_MARK.get_or_init(|| {
                std::env::var_os("CARBON_EXPERIMENT_SERVER_MARK_CANVAS")
                    .is_some_and(|value| value == "1")
            });
            Rc::new(Trace {
                id: NEXT.fetch_add(1, Ordering::Relaxed),
                canvas_server_mark,
                start: Instant::now(),
                phases_us: RefCell::default(),
                ready_rows: Cell::default(),
                prepared_nodes: Cell::default(),
                emitted: Cell::default(),
            })
        }))
    }

    pub(crate) fn mark(&self, phase: &'static str) {
        let Some(trace) = &self.0 else { return };
        if trace.emitted.get() {
            return;
        }
        let mut phases = trace.phases_us.borrow_mut();
        phases
            .entry(phase)
            .or_insert_with(|| trace.start.elapsed().as_micros());
        if phases.contains_key("window_open_return") && phases.contains_key("ready_tree_prepared") {
            trace.emitted.set(true);
            let evidence = serde_json::json!({
                "open": trace.id,
                "server_mark": if trace.canvas_server_mark { "canvas" } else { "svg" },
                "phases_us": &*phases,
                "ready_rows": trace.ready_rows.get(),
                "prepared_nodes": trace.prepared_nodes.get(),
            });
            let mut stdout = std::io::stdout().lock();
            let _ = writeln!(stdout, "CARBON_HOME_SWITCHER {evidence}");
            let _ = stdout.flush();
        }
    }

    pub(crate) fn canvas_server_mark(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|trace| trace.canvas_server_mark)
    }

    pub(crate) fn ready_content_start(&self, rows: usize) {
        if let Some(trace) = &self.0
            && trace.ready_rows.get().is_none()
        {
            trace.ready_rows.set(Some(rows));
            self.mark("ready_content_start");
        }
    }

    pub(crate) fn is_first_ready_tree(&self) -> bool {
        self.0.as_ref().is_some_and(|trace| {
            trace.ready_rows.get().is_some() && trace.prepared_nodes.get().is_none()
        })
    }

    pub(crate) fn wrap_ready_frame(&self, body: AnyElement) -> AnyElement {
        if self.is_first_ready_tree() {
            ReadyFrame {
                body,
                trace: self.clone(),
            }
            .into_any()
        } else {
            body
        }
    }

    pub(crate) fn ready_tree_prepared(&self, nodes: usize) {
        if let Some(trace) = &self.0 {
            trace.prepared_nodes.set(Some(nodes));
            self.mark("ready_tree_prepared");
        }
    }
}

// Only the opt-in Ready frame gets this wrapper. Its child paint returns to
// the outer accessibility frame, which then prepares and publishes the tree.
struct ReadyFrame {
    body: AnyElement,
    trace: HomeSwitcherTrace,
}

impl IntoElement for ReadyFrame {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for ReadyFrame {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.trace.mark("ready_frame_request_layout_start");
        let layout = self.body.request_layout(window, cx);
        self.trace.mark("ready_frame_request_layout_return");
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.trace.mark("ready_frame_prepaint_start");
        self.body.prepaint(window, cx);
        self.trace.mark("ready_frame_prepaint_return");
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.trace.mark("ready_frame_child_paint_start");
        self.body.paint(window, cx);
        self.trace.mark("ready_frame_child_paint_return");
    }
}
