// SPDX-License-Identifier: MPL-2.0
//! Read-only support bundle preview for one owned popup.

use super::Popup;
use crate::{accessibility::Accessibility, theme::Palette};
use accesskit::Role;
use carbon_diagnostics::{
    DiagnosticsSnapshot,
    export::{self, BundleContext, ExportError, Overwrite, SupportBundlePreview},
};
use gpui::{
    AnyElement, Context, Div, FocusHandle, ScrollHandle, SharedString, Stateful, Window, div,
    point, prelude::*, px,
};
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) struct Dialog {
    state: State,
    /// The captured window the preview was built from. `write` re-checks it.
    snapshot: DiagnosticsSnapshot,
    export: ExportState,
    /// True once any attempt published a bundle, even if a later attempt then
    /// failed or was cancelled. Keeps the note from denying an earlier save.
    published: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

enum State {
    Loading,
    Empty,
    Ready {
        preview: SupportBundlePreview,
        summary: SharedString,
        text: SharedString,
    },
    Failed,
}

enum ExportState {
    Idle,
    Busy,
    ReplacePending(PathBuf),
    Saved,
    Failed(ExportError),
    PickerFailed,
}

fn now_ms() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
}

fn build(snapshot: &DiagnosticsSnapshot, now_ms: u64) -> State {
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
    match export::preview(snapshot, context) {
        Ok(preview) => State::Ready {
            summary: format!(
                "Diagnostic events retained · {}   Bundle size · {} bytes",
                preview.window().event_count,
                preview.total_bytes(),
            )
            .into(),
            text: preview.read_only_preview_text().into(),
            preview,
        },
        Err(ExportError::EmptyWindow) => State::Empty,
        Err(_) => State::Failed,
    }
}

/// Fixed, destination-free failure labels. Never a path or event content.
fn error_label(error: ExportError) -> &'static str {
    match error {
        ExportError::EmptyWindow => "There are no diagnostics to export.",
        ExportError::BundleTooLarge => "The support bundle is too large to save.",
        ExportError::EventTooLarge => "A diagnostics event is too large to export.",
        ExportError::UnsafeContent { .. } => "The support bundle could not be prepared safely.",
        ExportError::UnsafeParent => "The chosen folder cannot hold the support bundle.",
        ExportError::UnsafeDestination => "The chosen file name is not a local zip path.",
        ExportError::DestinationExists => "A support bundle with that name already exists.",
        ExportError::PreviewStale => {
            "The diagnostics changed since this preview. Reopen it and try again."
        }
        ExportError::WriteFailed => "The support bundle could not be written.",
        ExportError::SyncFailed => {
            "The support bundle was saved, but the folder could not be synced."
        }
        ExportError::PublishFailed => "The support bundle could not be saved.",
    }
}

/// An existing destination waits for explicit confirmation; all else is final.
fn export_outcome(result: Result<(), ExportError>, destination: PathBuf) -> ExportState {
    match result {
        Ok(()) => ExportState::Saved,
        Err(ExportError::DestinationExists) => ExportState::ReplacePending(destination),
        Err(error) => ExportState::Failed(error),
    }
}

/// True when the outcome means a bundle reached the destination, even though a
/// later durability step failed. Such an attempt still published.
fn outcome_published(outcome: &ExportState) -> bool {
    matches!(
        outcome,
        ExportState::Saved | ExportState::Failed(ExportError::SyncFailed)
    )
}

/// The permanent note under the preview. Fixed, destination-free wording that
/// never denies a bundle an earlier attempt already saved.
fn note_for(export: &ExportState, published: bool) -> &'static str {
    match export {
        ExportState::Saved => "The support bundle was saved. Nothing has been sent.",
        ExportState::Failed(ExportError::SyncFailed) => {
            "The support bundle was written. Nothing has been sent."
        }
        _ if published => "An earlier support bundle was saved. Nothing has been sent.",
        _ => "Nothing has been saved or sent.",
    }
}

/// Compact UTC stamp for the suggested file name.
fn default_file_name(now_ms: u64) -> String {
    let seconds = now_ms / 1_000;
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    let (year, month, day) = civil_date(days);
    format!(
        "carbon-support-{year:04}{month:02}{day:02}-{:02}{:02}{:02}.zip",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

/// Howard Hinnant's `civil_from_days`, applied to a non-negative day count.
fn civil_date(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

impl Dialog {
    pub(super) fn new(
        snapshot: DiagnosticsSnapshot,
        window: &mut Window,
        cx: &mut Context<Popup>,
    ) -> Self {
        let captured = snapshot.clone();
        let work = cx.background_executor().spawn(async move {
            match now_ms() {
                Some(now_ms) => build(&captured, now_ms),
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
            snapshot,
            export: ExportState::Idle,
            published: false,
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
        }
    }

    /// True when a bundle is ready and no export is already running.
    pub(super) fn offers_export(&self) -> bool {
        matches!(self.state, State::Ready { .. })
            && matches!(
                self.export,
                ExportState::Idle
                    | ExportState::Saved
                    | ExportState::Failed(_)
                    | ExportState::PickerFailed
            )
    }

    /// True after a refused overwrite, while the user decides.
    pub(super) fn awaiting_replace(&self) -> bool {
        matches!(self.export, ExportState::ReplacePending(_))
    }

    pub(super) fn start_export(&mut self, window: &mut Window, cx: &mut Context<Popup>) {
        if !self.offers_export() {
            return;
        }
        let State::Ready { preview, .. } = &self.state else {
            return;
        };
        let preview = preview.clone();
        let snapshot = self.snapshot.clone();
        let file_name = now_ms().map_or_else(|| "carbon-support.zip".to_owned(), default_file_name);
        self.export = ExportState::Busy;
        cx.notify();

        #[cfg(target_os = "linux")]
        let selection = {
            let directory = std::env::var_os("HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| PathBuf::from("/"));
            let receiver = cx.prompt_for_new_path(&directory, Some(&file_name));
            async move {
                match receiver.await {
                    Ok(Ok(path)) => Ok(path),
                    _ => Err(()),
                }
            }
        };
        #[cfg(not(target_os = "linux"))]
        let selection = {
            let dialog = crate::parent_file_dialog(
                rfd::AsyncFileDialog::new()
                    .set_title("Save support bundle")
                    .set_file_name(file_name)
                    .add_filter("Support bundle", &["zip"]),
                window,
            );
            async move { Ok(dialog.save_file().await.map(|file| file.path().to_owned())) }
        };

        cx.spawn_in(window, async move |popup, cx| {
            let destination = match selection.await {
                Ok(Some(destination)) => destination,
                Ok(None) => {
                    let _ = popup.update_in(cx, |popup, _, cx| {
                        if let Some(dialog) = &mut popup.support_preview {
                            dialog.export = ExportState::Idle;
                            cx.notify();
                        }
                    });
                    return;
                }
                Err(()) => {
                    let _ = popup.update_in(cx, |popup, _, cx| {
                        if let Some(dialog) = &mut popup.support_preview {
                            dialog.export = ExportState::PickerFailed;
                            cx.notify();
                        }
                    });
                    return;
                }
            };
            let work = cx.background_executor().spawn(async move {
                let result = export::write(&preview, &snapshot, &destination, Overwrite::Refuse);
                export_outcome(result, destination)
            });
            let outcome = work.await;
            let _ = popup.update_in(cx, |popup, _, cx| {
                if let Some(dialog) = &mut popup.support_preview {
                    dialog.record_export(outcome);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Applies a finished attempt. A published bundle is remembered even when
    /// a later attempt fails, so the note never denies an earlier save.
    fn record_export(&mut self, outcome: ExportState) {
        if outcome_published(&outcome) {
            self.published = true;
        }
        self.export = outcome;
    }

    /// Re-run the refused write only after the explicit replace confirmation.
    pub(super) fn confirm_replace(&mut self, window: &mut Window, cx: &mut Context<Popup>) {
        let ExportState::ReplacePending(destination) = &self.export else {
            return;
        };
        let destination = destination.clone();
        let State::Ready { preview, .. } = &self.state else {
            self.export = ExportState::Idle;
            return;
        };
        let preview = preview.clone();
        let snapshot = self.snapshot.clone();
        self.export = ExportState::Busy;
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            export::write(
                &preview,
                &snapshot,
                &destination,
                Overwrite::ReplaceConfirmed,
            )
        });
        cx.spawn_in(window, async move |popup, cx| {
            let result = work.await;
            let _ = popup.update_in(cx, |popup, _, cx| {
                if let Some(dialog) = &mut popup.support_preview {
                    dialog.record_export(match result {
                        Ok(()) => ExportState::Saved,
                        Err(error) => ExportState::Failed(error),
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn cancel_replace(&mut self, cx: &mut Context<Popup>) {
        if matches!(self.export, ExportState::ReplacePending(_)) {
            self.export = ExportState::Idle;
            cx.notify();
        }
    }

    fn export_status(&self) -> Option<(&'static str, &'static str, Role)> {
        match &self.export {
            ExportState::Idle => None,
            ExportState::Busy => Some((
                "support-export-status",
                "Saving the support bundle…",
                Role::Status,
            )),
            ExportState::ReplacePending(_) => Some((
                "support-export-status",
                "A support bundle with that name already exists. Replace it?",
                Role::Alert,
            )),
            ExportState::Saved => Some((
                "support-export-status",
                "Support bundle saved. Nothing was sent.",
                Role::Status,
            )),
            ExportState::Failed(error) => {
                Some(("support-export-status", error_label(*error), Role::Alert))
            }
            ExportState::PickerFailed => Some((
                "support-export-status",
                "The save dialog could not open.",
                Role::Alert,
            )),
        }
    }

    fn note(&self) -> &'static str {
        note_for(&self.export, self.published)
    }

    pub(super) fn scroll_by_key(
        &self,
        key: &str,
        initial_focus: &FocusHandle,
        window: &Window,
    ) -> bool {
        if !matches!(self.state, State::Ready { .. })
            || !(initial_focus.is_focused(window) || self.focus.is_focused(window))
        {
            return false;
        }
        let offset = self.scroll.offset();
        let max = f32::from(self.scroll.max_offset().height);
        let page = f32::from(self.scroll.bounds().size.height);
        let Some(target) = super::validation_scroll_target(key, f32::from(offset.y), max, page)
        else {
            return false;
        };
        self.scroll.set_offset(point(offset.x, px(target)));
        true
    }

    pub(super) fn content(
        &self,
        body: Stateful<Div>,
        a11y: &Accessibility,
        palette: Palette,
    ) -> AnyElement {
        let note = self.note();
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
            State::Ready { summary, text, .. } => {
                let mut document = body
                    .track_focus(&self.focus)
                    .track_scroll(&self.scroll)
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
                if let Some((id, message, role)) = self.export_status() {
                    document = document.child(a11y.text(
                        div().text_sm().child(message),
                        id,
                        message,
                        role,
                    ));
                }
                return a11y
                    .focus_group(
                        document,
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
        assert!(matches!(build(&buffer.snapshot(), 42), State::Empty));
        buffer.record_code(12, DiagnosticCode::JvmReady);
        let State::Ready { summary, text, .. } = build(&buffer.snapshot(), 42) else {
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

    #[test]
    fn suggests_a_utc_zip_name() {
        // 2024-02-29T12:34:56Z
        assert_eq!(
            default_file_name(1_709_210_096_000),
            "carbon-support-20240229-123456.zip"
        );
        assert_eq!(default_file_name(0), "carbon-support-19700101-000000.zip");
    }

    #[test]
    fn error_labels_are_fixed_and_path_free() {
        let destination = PathBuf::from(r"C:\Users\someone\secret\bundle.zip");
        let errors = [
            ExportError::EmptyWindow,
            ExportError::BundleTooLarge,
            ExportError::EventTooLarge,
            ExportError::UnsafeContent { category: "path" },
            ExportError::UnsafeParent,
            ExportError::UnsafeDestination,
            ExportError::DestinationExists,
            ExportError::PreviewStale,
            ExportError::WriteFailed,
            ExportError::SyncFailed,
            ExportError::PublishFailed,
        ];
        for error in errors {
            let label = error_label(error);
            assert!(!label.is_empty());
            assert!(!label.contains("bundle.zip"));
            assert!(!label.contains("secret"));
            assert!(!label.contains(destination.to_string_lossy().as_ref()));
            if matches!(error, ExportError::DestinationExists) {
                assert!(matches!(
                    export_outcome(Err(error), destination.clone()),
                    ExportState::ReplacePending(path) if path == destination
                ));
            } else {
                assert!(matches!(
                    export_outcome(Err(error), destination.clone()),
                    ExportState::Failed(failed) if failed == error
                ));
            }
        }
        assert!(matches!(
            export_outcome(Ok(()), destination),
            ExportState::Saved
        ));
    }

    #[test]
    fn publication_is_tracked_independently_of_the_current_attempt() {
        assert!(outcome_published(&ExportState::Saved));
        assert!(outcome_published(&ExportState::Failed(
            ExportError::SyncFailed
        )));
        let not_published = [
            ExportState::Idle,
            ExportState::Busy,
            ExportState::ReplacePending(PathBuf::from(r"C:\Users\someone\secret\bundle.zip")),
            ExportState::Failed(ExportError::WriteFailed),
            ExportState::PickerFailed,
        ];
        for state in &not_published {
            assert!(!outcome_published(state));
        }
    }

    #[test]
    fn note_stays_truthful_after_an_earlier_save() {
        let later_attempts = [
            ExportState::Idle,
            ExportState::Busy,
            ExportState::ReplacePending(PathBuf::from(r"C:\Users\someone\secret\bundle.zip")),
            ExportState::Failed(ExportError::WriteFailed),
            ExportState::Failed(ExportError::PreviewStale),
            ExportState::PickerFailed,
        ];
        for state in &later_attempts {
            assert_eq!(note_for(state, false), "Nothing has been saved or sent.");
            let note = note_for(state, true);
            assert_eq!(
                note,
                "An earlier support bundle was saved. Nothing has been sent."
            );
            assert!(!note.contains("bundle.zip"));
            assert!(!note.contains("secret"));
        }
        assert_eq!(
            note_for(&ExportState::Saved, true),
            "The support bundle was saved. Nothing has been sent."
        );
        assert_eq!(
            note_for(&ExportState::Failed(ExportError::SyncFailed), true),
            "The support bundle was written. Nothing has been sent."
        );
    }
}
