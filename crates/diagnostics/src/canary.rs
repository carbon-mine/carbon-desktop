// SPDX-License-Identifier: MPL-2.0
//! Mandatory canary regression suite for [CDESK-52] Slice D and S52-4.
//!
//! The adapter API accepts no text, so these fixtures cannot be smuggled in
//! through a producer call. The suite still runs the whole pipeline — mapped
//! events, the retained snapshot, every serialized event, the preview text and
//! every generated bundle file — and asserts that no fixture survives it. It
//! also feeds each fixture through the one caller-controlled string surface,
//! [`BundleContext`], to prove the export scanner refuses it.
//!
//! The first test is a negative control: every fixture must be dangerous enough
//! for the scanner to match. A canary that the scanner cannot see would make the
//! rest of this suite meaningless.
//!
//! Fixture values are synthetic. Failure messages name the fixture label and
//! never echo its bytes.
//!
//! [CDESK-52]: https://carbonpanel.atlassian.net/browse/CDESK-52

use crate::adapter::{signal_event, ALL_SIGNALS};
use crate::export::{preview, redact, BundleContext, ExportError};
use crate::{DiagnosticCode, DiagnosticEvent, DiagnosticsBuffer, DiagnosticsSnapshot};
use serde_json::Value;

const BASE_TS: u64 = 1_796_600_000_000;

/// Required fixture categories from the design's mandatory canary set.
struct Canary {
    /// Safe failure label. Never a fixture value.
    label: &'static str,
    /// Synthetic value that must never reach storage or output.
    value: &'static str,
}

const CANARIES: &[Canary] = &[
    Canary {
        label: "authorization header",
        value: "Authorization: Bearer canary-token-0123456789abcdef",
    },
    Canary {
        label: "account email",
        value: "canary.person@example.invalid",
    },
    Canary {
        label: "account identifier",
        value: "11111111-1111-4111-8111-111111111111",
    },
    Canary {
        label: "run identifier",
        value: "22222222-2222-4222-8222-222222222222",
    },
    Canary {
        label: "instance identifier",
        value: "33333333-3333-4333-8333-333333333333",
    },
    Canary {
        label: "windows path",
        value: r"C:\Users\canary\AppData\Roaming\Carbon\saves\world",
    },
    Canary {
        label: "unix path",
        value: "/home/canary/.local/share/carbon/saves/world",
    },
    Canary {
        label: "server address",
        value: "play.canary.invalid:25565",
    },
    Canary {
        label: "environment assignment",
        value: "CARBON_CANARY=do-not-export",
    },
    Canary {
        label: "private key block",
        value: "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\n-----END PRIVATE KEY-----",
    },
];

fn clean_context() -> BundleContext<'static> {
    BundleContext {
        app_version: "0.0.0",
        build_profile: "debug",
        os: "windows",
        arch: "x86_64",
        now_ms: BASE_TS + 1_000,
    }
}

fn context_carrying(value: &str) -> BundleContext<'_> {
    BundleContext {
        os: value,
        ..clean_context()
    }
}

fn sample_snapshot() -> DiagnosticsSnapshot {
    let buffer = DiagnosticsBuffer::default();
    for (index, signal) in ALL_SIGNALS.iter().enumerate() {
        buffer.record(signal_event(BASE_TS + index as u64 * 1_000, *signal));
    }
    buffer.snapshot()
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

/// Fails when any fixture appears in `bytes`.
fn assert_clean(surface: &str, bytes: &[u8]) {
    for (index, canary) in CANARIES.iter().enumerate() {
        assert!(
            !contains(bytes, canary.value),
            "canary row {index} ({}) reached {surface}",
            canary.label
        );
    }
}

#[test]
fn every_canary_fixture_is_detected_by_the_scanner() {
    for (index, canary) in CANARIES.iter().enumerate() {
        let category = redact::scan(canary.value.as_bytes());
        let category = category.unwrap_or_else(|| {
            panic!(
                "canary row {index} ({}) is not detected; the suite would be vacuous",
                canary.label
            )
        });
        assert!(
            !category.contains(canary.value),
            "canary row {index} echoed its bytes in the category"
        );
    }
}

#[test]
fn canaries_never_reach_events_snapshots_or_serialized_output() {
    let snapshot = sample_snapshot();
    assert_eq!(snapshot.events().len(), DiagnosticCode::ALL.len());
    assert!(!snapshot.has_loss());

    // Every event, serialized independently, with a closed key set.
    for (index, event) in snapshot.events().iter().enumerate() {
        let text = serde_json::to_string(event).expect("event serializes");
        assert_clean(&format!("serialized event {index}"), text.as_bytes());

        let value: Value = serde_json::from_str(&text).expect("event is JSON");
        let object = value.as_object().expect("event is a JSON object");
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["code", "detail", "level", "phase", "ts_ms"],
            "event {index} keys must stay closed"
        );
        for forbidden in ["message", "path", "id", "error", "detail_text"] {
            assert!(
                !object.contains_key(forbidden),
                "event {index} gained a free-text field"
            );
        }
    }

    // The whole retained window, as a consumer would serialize it.
    let snapshot_json =
        serde_json::to_string(snapshot.events()).expect("retained window serializes");
    assert_clean("serialized snapshot", snapshot_json.as_bytes());

    // The export pipeline: preview text plus every generated bundle file.
    let preview = preview(&snapshot, clean_context()).expect("clean window builds a preview");
    assert_clean("preview text", preview.preview_text().as_bytes());
    let mut checked = 0;
    for name in preview.file_names() {
        let bytes = preview.file_bytes(name).expect("listed file has bytes");
        assert_clean(name, bytes);
        checked += 1;
    }
    assert_eq!(checked, 3, "the bundle must contain all three files");
}

#[test]
fn caller_text_containing_a_canary_is_refused_at_preview() {
    let snapshot = sample_snapshot();

    for (index, canary) in CANARIES.iter().enumerate() {
        match preview(&snapshot, context_carrying(canary.value)) {
            Err(ExportError::UnsafeContent { category }) => {
                assert!(
                    !category.is_empty(),
                    "canary row {index} ({}) produced an empty category",
                    canary.label
                );
            }
            Ok(_) => panic!(
                "canary row {index} ({}) survived into a preview",
                canary.label
            ),
            Err(other) => panic!(
                "canary row {index} ({}) failed with {other:?}, not UnsafeContent",
                canary.label
            ),
        }
    }
}

#[test]
fn every_taxonomy_code_is_exercised_by_a_signal() {
    assert_eq!(ALL_SIGNALS.len(), DiagnosticCode::ALL.len());
    let snapshot = sample_snapshot();
    let codes: Vec<DiagnosticCode> = snapshot
        .events()
        .iter()
        .map(DiagnosticEvent::code)
        .collect();
    assert_eq!(codes, DiagnosticCode::ALL);
}
