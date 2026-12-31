// SPDX-License-Identifier: MPL-2.0
//! The same read-only redacted preview as the frozen GPUI support dialog.
use carbon_diagnostics::{
    export::{self, BundleContext, ExportError},
    DiagnosticsBuffer,
};
use serde::Serialize;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::State;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    event_count: usize,
    total_bytes: usize,
    text: String,
}

fn preview(buffer: &DiagnosticsBuffer) -> Result<Option<Preview>, String> {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "Check the system clock.")?
        .as_millis() as u64;
    preview_at(buffer, now_ms)
}

fn preview_at(buffer: &DiagnosticsBuffer, now_ms: u64) -> Result<Option<Preview>, String> {
    let snapshot = buffer.snapshot();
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
        Ok(bundle) => Ok(Some(Preview {
            event_count: bundle.window().event_count,
            total_bytes: bundle.total_bytes(),
            text: bundle.read_only_preview_text(),
        })),
        Err(ExportError::EmptyWindow) => Ok(None),
        Err(_) => Err("Carbon could not prepare a redacted preview.".into()),
    }
}

#[tauri::command]
pub async fn support_preview(
    buffer: State<'_, DiagnosticsBuffer>,
) -> Result<Option<Preview>, String> {
    let buffer = buffer.inner().clone();
    tauri::async_runtime::spawn_blocking(move || preview(&buffer))
        .await
        .map_err(|_| "Diagnostic preview interrupted.".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_reads_the_current_buffer_without_draining_it() {
        let buffer = DiagnosticsBuffer::default();
        assert!(preview(&buffer).unwrap().is_none());
        // Match the diagnostics export fixtures. Wall-clock values change
        // the serialized manifest and its redaction inputs on every run.
        let now = 1_796_600_000_000;
        buffer.record_code(now, carbon_diagnostics::DiagnosticCode::DownloadFailed);
        let snapshot = preview_at(&buffer, now + 3000).unwrap().unwrap();
        assert_eq!(snapshot.event_count, 1);
        assert!(!snapshot.text.is_empty());
        assert_eq!(buffer.snapshot().accepted(), 1);
    }
}
