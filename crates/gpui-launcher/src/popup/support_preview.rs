// SPDX-License-Identifier: MPL-2.0
//! Read-only support bundle preview for one owned popup.

use super::Popup;
use crate::{accessibility::Accessibility, theme::Palette};
use accesskit::Role;
use carbon_diagnostics::{
    DiagnosticsSnapshot,
    export::{self, BundleContext, ExportError},
};
use gpui::{
    AnyElement, Context, Div, FocusHandle, ScrollHandle, SharedString, Stateful, Window, div,
    point, prelude::*, px,
};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) struct Dialog {
    state: State,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

enum State {
    Loading,
    Empty,
    Ready {
        summary: SharedString,
        text: SharedString,
    },
    Failed,
}

fn build(snapshot: DiagnosticsSnapshot, now_ms: u64) -> State {
    let context = BundleContext {
        app_version: env!("CARGO_PKG_VERSION"),
        build_profile: if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        now_ms,
    };
    match export::preview(&snapshot, context) {
        Ok(preview) => State::Ready {
            summary: format!(
                "Diagnostic events retained · {}   Bundle size · {} bytes",
                preview.window().event_count,
                preview.total_bytes(),
            )
            .into(),
            text: preview.read_only_preview_text().into(),
        },
        Err(ExportError::EmptyWindow) => State::Empty,
        Err(_) => State::Failed,
    }
}

impl Dialog {
    pub(super) fn new(
        snapshot: DiagnosticsSnapshot,
        window: &mut Window,
        cx: &mut Context<Popup>,
    ) -> Self {
        let work = cx.background_executor().spawn(async move {
            let now_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok());
            match now_ms {
                Some(now_ms) => build(snapshot, now_ms),
                None => State::Failed,
            }
        });
        cx.spawn_in(window, async move |popup, cx| {
            let state = work.await;
            // The weak entity and original window are both required to update.
            let _ = popup.update_in(cx, |popup, _, cx| {
                if let Some(preview) = &mut popup.support_preview {
                    preview.state = state;
                    cx.notify();
                }
            });
        })
        .detach();
        Self {
            state: State::Loading,
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
        }
    }

    pub(super) fn content(
        &self,
        body: Stateful<Div>,
        a11y: &Accessibility,
        palette: Palette,
        cx: &Context<Popup>,
    ) -> AnyElement {
        let note = "Nothing has been saved or sent.";
        let body = body.child(a11y.text(
            div().text_sm().child(note),
            "support-preview-note",
            note,
            Role::Label,
        ));
        let (status, role) = match &self.state {
            State::Loading => ("Preparing the redacted preview…", Role::Status),
            State::Empty => (
                "No diagnostics have been recorded in this session.",
                Role::Status,
            ),
            State::Failed => ("The redacted preview could not be prepared.", Role::Alert),
            State::Ready { summary, text } => {
                let scroll = self.scroll.clone();
                let body = body
                    .track_focus(&self.focus)
                    .track_scroll(&self.scroll)
                    .on_key_down(cx.listener(move |_, event: &gpui::KeyDownEvent, _, cx| {
                        let offset = scroll.offset();
                        let max = f32::from(scroll.max_offset().height);
                        let page = f32::from(scroll.bounds().size.height);
                        if let Some(target) = super::validation_scroll_target(
                            &event.keystroke.key,
                            f32::from(offset.y),
                            max,
                            page,
                        ) {
                            scroll.set_offset(point(offset.x, px(target)));
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }))
                    .child(a11y.text(
                        div().text_sm().child(summary.clone()),
                        "support-preview-summary",
                        summary.to_string(),
                        Role::Status,
                    ))
                    .child(
                        a11y.text(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_sm()
                                .whitespace_normal()
                                .child(text.clone()),
                            "support-preview-text",
                            text.to_string(),
                            Role::Label,
                        ),
                    );
                return a11y
                    .focus_group(
                        body,
                        "support-preview-document",
                        "Redacted support manifest and event log",
                        Role::Group,
                        &self.focus,
                    )
                    .with_focus_outline(palette.ink())
                    .into_any_element();
            }
        };
        body.child(a11y.text(
            div().text_sm().child(status),
            "support-preview-status",
            status,
            role,
        ))
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_diagnostics::{DiagnosticCode, DiagnosticsBuffer};

    #[test]
    fn shows_empty_or_the_bounded_redacted_preview() {
        let buffer = DiagnosticsBuffer::default();
        assert!(matches!(build(buffer.snapshot(), 42), State::Empty));
        buffer.record_code(12, DiagnosticCode::JvmReady);
        let State::Ready { summary, text } = build(buffer.snapshot(), 42) else {
            panic!("expected a typed diagnostic to produce a preview");
        };
        assert!(summary.starts_with("Diagnostic events retained · 1"));
        assert!(text.contains("----- manifest.json -----"));
        assert!(text.contains("----- events.jsonl -----"));
        assert!(text.contains("\"created_at_ms\":42"));
        assert!(text.contains("\"ts_ms\":12"));
        assert!(!text.contains("This file was written"));
        assert!(!text.contains("----- redaction.md -----"));
        assert!(text.len() <= export::MAX_PREVIEW_TEXT_BYTES);
    }
}
