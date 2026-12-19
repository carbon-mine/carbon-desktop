// SPDX-License-Identifier: MPL-2.0
//! Branch-only, opt-in timing for the Home quick switcher.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    io::Write,
    rc::Rc,
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};

#[derive(Clone, Default)]
pub(crate) struct HomeSwitcherTrace(Option<Rc<Trace>>);

struct Trace {
    id: usize,
    start: Instant,
    phases_us: RefCell<BTreeMap<&'static str, u128>>,
    ready_rows: Cell<Option<usize>>,
    prepared_nodes: Cell<Option<usize>>,
    emitted: Cell<bool>,
}

impl HomeSwitcherTrace {
    pub(crate) fn start(enabled: bool) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        Self(enabled.then(|| {
            Rc::new(Trace {
                id: NEXT.fetch_add(1, Ordering::Relaxed),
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
                "phases_us": &*phases,
                "ready_rows": trace.ready_rows.get(),
                "prepared_nodes": trace.prepared_nodes.get(),
            });
            let mut stdout = std::io::stdout().lock();
            let _ = writeln!(stdout, "CARBON_HOME_SWITCHER {evidence}");
            let _ = stdout.flush();
        }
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

    pub(crate) fn ready_tree_prepared(&self, nodes: usize) {
        if let Some(trace) = &self.0 {
            trace.prepared_nodes.set(Some(nodes));
            self.mark("ready_tree_prepared");
        }
    }
}
