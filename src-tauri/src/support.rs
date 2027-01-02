// SPDX-License-Identifier: MPL-2.0
//! Keep the reviewed archive and the native save destination out of the webview.
use carbon_diagnostics::{
    export::{self, BundleContext, ExportError, Overwrite, SupportBundlePreview},
    DiagnosticsBuffer,
};
use serde::Serialize;
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{State, WebviewWindow};
use uuid::Uuid;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    review_id: Uuid,
    event_count: usize,
    total_bytes: usize,
    text: String,
}

#[derive(Default)]
struct Review {
    id: Uuid,
    bundle: Option<Arc<SupportBundlePreview>>,
}

#[derive(Default)]
pub struct SupportReview(Mutex<Review>);

impl SupportReview {
    // Reserve the slot before background work so a slow preview cannot replace a newer one.
    fn begin(&self) -> Uuid {
        let id = Uuid::new_v4();
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Review { id, bundle: None };
        id
    }

    fn finish(&self, id: Uuid, bundle: SupportBundlePreview) -> Option<Preview> {
        let preview = Preview {
            review_id: id,
            event_count: bundle.window().event_count,
            total_bytes: bundle.total_bytes(),
            text: bundle.preview_text(),
        };
        let mut review = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if review.id != id {
            return None;
        }
        review.bundle = Some(Arc::new(bundle));
        Some(preview)
    }

    fn get(&self, id: Uuid) -> Option<Arc<SupportBundlePreview>> {
        let review = self.0.lock().unwrap_or_else(|e| e.into_inner());
        review.bundle.as_ref().filter(|_| review.id == id).cloned()
    }

    fn discard(&self, id: Uuid) {
        let mut review = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if review.id == id {
            *review = Review::default();
        }
    }
}

fn preview_at(
    buffer: &DiagnosticsBuffer,
    now_ms: u64,
) -> Result<SupportBundlePreview, ExportError> {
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
    export::preview(&buffer.snapshot(), context)
}

#[tauri::command]
pub async fn support_preview(
    buffer: State<'_, DiagnosticsBuffer>,
    review: State<'_, SupportReview>,
) -> Result<Option<Preview>, String> {
    let id = review.begin();
    let buffer = buffer.inner().clone();
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "Check the system clock.")?
        .as_millis() as u64;
    match tauri::async_runtime::spawn_blocking(move || preview_at(&buffer, now_ms))
        .await
        .map_err(|_| "Diagnostic preview interrupted.")?
    {
        Ok(bundle) => Ok(review.finish(id, bundle)),
        Err(ExportError::EmptyWindow) => Ok(None),
        Err(_) => Err("Carbon could not prepare a redacted preview.".into()),
    }
}

#[tauri::command]
pub fn discard_support_preview(review: State<'_, SupportReview>, review_id: Uuid) {
    review.discard(review_id);
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SaveOutcome {
    Cancelled,
    Saved,
    Stale,
    Exists,
    InvalidDestination,
    SyncFailed,
    Failed,
}

fn save(
    bundle: Option<&SupportBundlePreview>,
    buffer: &DiagnosticsBuffer,
    destination: Option<&Path>,
) -> SaveOutcome {
    let Some(destination) = destination else {
        return SaveOutcome::Cancelled;
    };
    let Some(bundle) = bundle else {
        return SaveOutcome::Stale;
    };
    // Capture the live ring *after* the picker, not the snapshot used to build the ZIP.
    match export::write(bundle, &buffer.snapshot(), destination, Overwrite::Refuse) {
        Ok(()) => SaveOutcome::Saved,
        Err(ExportError::PreviewStale) => SaveOutcome::Stale,
        Err(ExportError::DestinationExists) => SaveOutcome::Exists,
        Err(ExportError::UnsafeParent | ExportError::UnsafeDestination) => {
            SaveOutcome::InvalidDestination
        }
        Err(ExportError::SyncFailed) => SaveOutcome::SyncFailed,
        Err(_) => SaveOutcome::Failed,
    }
}

#[tauri::command]
pub async fn save_support_bundle(
    window: WebviewWindow,
    buffer: State<'_, DiagnosticsBuffer>,
    review: State<'_, SupportReview>,
    review_id: Uuid,
) -> Result<SaveOutcome, String> {
    let _reservation = crate::setup::reserve_picker(&window)?;
    if review.get(review_id).is_none() {
        return Ok(SaveOutcome::Stale);
    }
    let chosen = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Save support bundle as a new ZIP")
        .set_file_name("carbon-support.zip")
        .add_filter("Support bundle", &["zip"])
        .save_file()
        .await;
    let bundle = review.get(review_id);
    let buffer = buffer.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        save(
            bundle.as_deref(),
            &buffer,
            chosen.as_ref().map(|file| file.path()),
        )
    })
    .await
    .map_err(|_| "Saving the support bundle was interrupted.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_diagnostics::DiagnosticCode;
    use std::fs;

    const NOW: u64 = 1_796_600_000_000;

    fn fixture() -> (DiagnosticsBuffer, SupportReview, Preview) {
        let buffer = DiagnosticsBuffer::default();
        buffer.record_code(NOW, DiagnosticCode::DownloadFailed);
        let review = SupportReview::default();
        let id = review.begin();
        let preview = review
            .finish(id, preview_at(&buffer, NOW + 3000).unwrap())
            .unwrap();
        (buffer, review, preview)
    }

    #[test]
    fn preview_reads_the_current_buffer_without_draining_it() {
        assert!(matches!(
            preview_at(&DiagnosticsBuffer::default(), NOW),
            Err(ExportError::EmptyWindow)
        ));
        let (buffer, _, preview) = fixture();
        assert_eq!(preview.event_count, 1);
        for name in ["redaction.md", "manifest.json", "events.jsonl"] {
            assert!(preview.text.contains(name));
        }
        assert_eq!(buffer.snapshot().accepted(), 1);
        let dto = serde_json::to_value(preview).unwrap();
        assert_eq!(dto.as_object().unwrap().len(), 4);
        assert!(dto["reviewId"].is_string());
    }

    #[test]
    fn superseded_or_discarded_reviews_cannot_save() {
        let (buffer, review, preview) = fixture();
        let id = review.begin();
        assert!(review.get(preview.review_id).is_none());
        assert!(review
            .finish(preview.review_id, preview_at(&buffer, NOW + 3000).unwrap())
            .is_none());
        review
            .finish(id, preview_at(&buffer, NOW + 3000).unwrap())
            .unwrap();
        review.discard(preview.review_id);
        assert!(review.get(id).is_some());
        review.discard(id);
        assert!(review.get(id).is_none());
    }

    #[test]
    fn cancel_or_changed_window_writes_nothing() {
        let (buffer, review, preview) = fixture();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("support.zip");
        let bundle = review.get(preview.review_id).unwrap();
        assert_eq!(save(Some(&bundle), &buffer, None), SaveOutcome::Cancelled);
        assert_eq!(save(None, &buffer, Some(&path)), SaveOutcome::Stale);
        buffer.record_code(NOW + 4000, DiagnosticCode::JvmReady);
        assert_eq!(
            save(Some(&bundle), &buffer, Some(&path)),
            SaveOutcome::Stale
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn save_refuses_existing_files_and_returns_only_fixed_labels() {
        let (buffer, review, preview) = fixture();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("private-name.zip");
        let bundle = review.get(preview.review_id).unwrap();
        fs::write(&path, b"preserve").unwrap();
        let result = save(Some(&bundle), &buffer, Some(&path));
        assert_eq!(serde_json::to_value(result).unwrap(), "exists");
        assert_eq!(fs::read(&path).unwrap(), b"preserve");
        let new = dir.path().join("new.zip");
        assert_eq!(save(Some(&bundle), &buffer, Some(&new)), SaveOutcome::Saved);
        assert_eq!(fs::read(&new).unwrap().len(), preview.total_bytes);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}
