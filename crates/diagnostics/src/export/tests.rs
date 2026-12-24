// SPDX-License-Identifier: MPL-2.0
//! Export contract tests.
//!
//! The canary table is the design's own synthetic list. Tests assert that a
//! match never echoes the matched bytes, so a failing case names the row index
//! rather than the value.

use super::*;
use crate::{
    DiagnosticCode, DiagnosticDetail, DiagnosticEvent, DiagnosticExitKind, DiagnosticsBuffer,
    DiagnosticsLimits, DiagnosticsSnapshot, Percent,
};
use serde_json::Value;
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

const BASE_TS: u64 = 1_796_600_000_000;
const NOW_MS: u64 = BASE_TS + 3_000;

/// The synthetic canary table from the design.
const CANARY_TABLE: &[&str] = &[
    "Authorization: Bearer canary-token-0123456789abcdef",
    "person@canary.invalid",
    "11111111-1111-4111-8111-111111111111",
    r"C:\Users\canary\AppData\Roaming\Carbon\secret.bin",
    r"\\canary-host\share\secret.bin",
    "/home/canary/.config/carbon/secret.bin",
    "play.canary.invalid:25565",
    "https://canary.invalid/support",
    "CARBON_CANARY=do-not-export",
    "-----BEGIN PRIVATE KEY-----",
    "eyJhbGciOiJSUzI1NiJ9.canary.payload",
    "ghp_canarycanarycanarycanary",
];

fn context() -> BundleContext<'static> {
    BundleContext {
        app_version: "0.0.0",
        build_profile: "debug",
        os: "windows",
        arch: "x86_64",
        now_ms: NOW_MS,
    }
}

/// One synthetic snapshot that carries every code and every detail shape.
fn full_snapshot() -> DiagnosticsSnapshot {
    let buffer = DiagnosticsBuffer::new(DiagnosticsLimits::default());
    for (index, code) in DiagnosticCode::ALL.iter().enumerate() {
        let detail = match index % 4 {
            0 => DiagnosticDetail::None,
            1 => DiagnosticDetail::Attempt(3),
            2 => DiagnosticDetail::Percent(Percent::new(42).expect("42 is a valid percent")),
            _ => DiagnosticDetail::Exit(DiagnosticExitKind::Failed),
        };
        buffer.record(DiagnosticEvent::new(
            BASE_TS + index as u64 * 1_000,
            *code,
            detail,
        ));
    }
    buffer.snapshot()
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

fn entries(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .expect("temp directory is readable")
        .map(|entry| {
            entry
                .expect("directory entry is readable")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

fn assert_no_scratch(dir: &Path) {
    assert!(
        entries(dir)
            .iter()
            .all(|name| !name.starts_with(".carbon-support-")),
        "a scratch file was left behind"
    );
}

fn expect_preview_error(result: Result<SupportBundlePreview, ExportError>, expected: ExportError) {
    match result {
        Ok(_) => panic!("expected {expected:?}, got a preview"),
        Err(error) => assert_eq!(error, expected),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    redact::sha256_hex(bytes)
}

#[test]
fn canary_table_is_rejected_by_scanner() {
    let expected = [
        "auth_header",
        "email",
        "uuid",
        "windows_path",
        "unc_path",
        "unix_path",
        "host_port",
        "url",
        "env_assignment",
        "private_key",
        "jwt",
        "secret_prefix",
    ];

    for (index, (value, category)) in CANARY_TABLE.iter().zip(expected).enumerate() {
        let result = redact::scan(value.as_bytes());
        assert_eq!(result, Some(category), "canary row {index}");
        let category = result.expect("row matched");
        assert!(
            !category.contains(*value),
            "canary row {index} echoed content"
        );
    }

    // A second scan over the final archive bytes must not find a canary either.
    let snapshot = full_snapshot();
    let preview = preview(&snapshot, context()).expect("clean window builds a preview");
    for (index, value) in CANARY_TABLE.iter().enumerate() {
        assert!(
            !contains(&preview.archive, value),
            "canary row {index} reached the archive"
        );
        for name in preview.file_names() {
            let bytes = preview.file_bytes(name).expect("listed file has bytes");
            assert!(!contains(bytes, value), "canary row {index} reached {name}");
        }
    }
}

#[test]
fn preview_contains_only_allowlisted_fields() {
    let snapshot = full_snapshot();
    let preview = preview(&snapshot, context()).expect("clean window builds a preview");

    let events = preview.file_bytes("events.jsonl").expect("events entry");
    let lines: Vec<&str> = std::str::from_utf8(events)
        .expect("events.jsonl is UTF-8")
        .lines()
        .collect();
    assert_eq!(lines.len(), DiagnosticCode::ALL.len());

    let mut allowed_strings: Vec<String> = Vec::new();
    for code in DiagnosticCode::ALL {
        allowed_strings.push(code.phase().as_str().to_owned());
        allowed_strings.push(code.level().as_str().to_owned());
        allowed_strings.push(code.as_str().to_owned());
        allowed_strings.push(code.summary().to_owned());
    }
    for value in ["none", "attempt", "percent", "exit"] {
        allowed_strings.push(value.to_owned());
    }
    for kind in [
        DiagnosticExitKind::Completed,
        DiagnosticExitKind::StopRequested,
        DiagnosticExitKind::StopForced,
        DiagnosticExitKind::Failed,
        DiagnosticExitKind::Cancelled,
    ] {
        allowed_strings.push(
            serde_json::to_value(kind)
                .expect("exit kind serializes")
                .as_str()
                .expect("exit kind is a string")
                .to_owned(),
        );
    }

    for (index, (line, code)) in lines.iter().zip(DiagnosticCode::ALL).enumerate() {
        let value: Value = serde_json::from_str(line).expect("event line is JSON");
        let object = value.as_object().expect("event line is an object");
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["code", "detail", "level", "phase", "summary", "ts_ms"],
            "event {index} keys"
        );
        assert_eq!(
            value["ts_ms"].as_u64(),
            Some(BASE_TS + index as u64 * 1_000)
        );
        assert_eq!(value["code"], code.as_str());
        assert_eq!(value["phase"], code.phase().as_str());
        assert_eq!(value["level"], code.level().as_str());
        assert_eq!(value["summary"], code.summary());

        let detail = value["detail"].as_object().expect("detail is an object");
        let mut detail_keys: Vec<&str> = detail.keys().map(String::as_str).collect();
        detail_keys.sort_unstable();
        let kind = detail["kind"].as_str().expect("detail kind is a string");
        match index % 4 {
            0 => {
                assert_eq!(kind, "none");
                assert_eq!(detail_keys, ["kind"]);
            }
            1 => {
                assert_eq!(kind, "attempt");
                assert_eq!(detail_keys, ["kind", "value"]);
                assert_eq!(detail["value"].as_u64(), Some(3));
            }
            2 => {
                assert_eq!(kind, "percent");
                assert_eq!(detail_keys, ["kind", "value"]);
                assert_eq!(detail["value"].as_u64(), Some(42));
            }
            _ => {
                assert_eq!(kind, "exit");
                assert_eq!(detail_keys, ["kind", "value"]);
                assert_eq!(detail["value"], "failed");
            }
        }
    }

    // No string in events.jsonl may come from anywhere but the closed enums.
    for line in &lines {
        let value: Value = serde_json::from_str(line).expect("event line is JSON");
        for string in collect_strings(&value) {
            assert!(
                allowed_strings.iter().any(|allowed| allowed == string),
                "event string outside the allowlist"
            );
        }
    }

    let manifest_bytes = preview.file_bytes("manifest.json").expect("manifest entry");
    let manifest: Value = serde_json::from_slice(manifest_bytes).expect("manifest is JSON");

    let object = manifest.as_object().expect("manifest is an object");
    let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "app",
            "created_at_ms",
            "files",
            "limits",
            "payload_sha256",
            "redaction",
            "schema",
            "window",
        ]
    );
    assert_eq!(manifest["schema"], BUNDLE_SCHEMA);
    assert_eq!(manifest["created_at_ms"].as_u64(), Some(NOW_MS));

    let app = manifest["app"].as_object().expect("app is an object");
    let mut app_keys: Vec<&str> = app.keys().map(String::as_str).collect();
    app_keys.sort_unstable();
    assert_eq!(app_keys, ["arch", "os", "profile", "version"]);
    assert_eq!(manifest["app"]["version"], "0.0.0");
    assert_eq!(manifest["app"]["profile"], "debug");
    assert_eq!(manifest["app"]["os"], "windows");
    assert_eq!(manifest["app"]["arch"], "x86_64");

    let window = manifest["window"].as_object().expect("window is an object");
    let mut window_keys: Vec<&str> = window.keys().map(String::as_str).collect();
    window_keys.sort_unstable();
    assert_eq!(
        window_keys,
        [
            "accepted",
            "dropped_oldest",
            "event_count",
            "first_ts_ms",
            "is_truncated",
            "last_ts_ms",
            "rejected_oversize",
        ]
    );
    assert_eq!(manifest["window"]["event_count"].as_u64(), Some(22));
    assert_eq!(manifest["window"]["accepted"].as_u64(), Some(22));
    assert_eq!(manifest["window"]["dropped_oldest"].as_u64(), Some(0));
    assert_eq!(manifest["window"]["rejected_oversize"].as_u64(), Some(0));
    assert_eq!(manifest["window"]["is_truncated"].as_bool(), Some(false));
    assert_eq!(manifest["window"]["first_ts_ms"].as_u64(), Some(BASE_TS));
    assert_eq!(
        manifest["window"]["last_ts_ms"].as_u64(),
        Some(BASE_TS + 21_000)
    );

    let limits = manifest["limits"].as_object().expect("limits is an object");
    let mut limits_keys: Vec<&str> = limits.keys().map(String::as_str).collect();
    limits_keys.sort_unstable();
    assert_eq!(limits_keys, ["max_bytes", "max_entries", "max_event_bytes"]);
    assert_eq!(
        manifest["limits"]["max_entries"].as_u64(),
        Some(snapshot.limits().max_entries() as u64)
    );
    assert_eq!(
        manifest["limits"]["max_bytes"].as_u64(),
        Some(snapshot.limits().max_bytes() as u64)
    );
    assert_eq!(
        manifest["limits"]["max_event_bytes"].as_u64(),
        Some(snapshot.limits().max_event_bytes() as u64)
    );

    let files = manifest["files"].as_array().expect("files is an array");
    assert_eq!(files.len(), 2);
    assert_eq!(manifest["files"][0]["name"], "events.jsonl");
    assert_eq!(manifest["files"][1]["name"], "redaction.md");
    for (index, entry) in files.iter().enumerate() {
        let mut entry_keys: Vec<&str> = entry
            .as_object()
            .expect("file entry is an object")
            .keys()
            .map(String::as_str)
            .collect();
        entry_keys.sort_unstable();
        assert_eq!(entry_keys, ["bytes", "name", "sha256"], "file {index}");
    }
    assert_eq!(
        manifest["files"][0]["bytes"].as_u64(),
        Some(events.len() as u64)
    );
    assert_eq!(manifest["files"][0]["sha256"], sha256_hex(events));

    let redaction = manifest["redaction"]
        .as_object()
        .expect("redaction is an object");
    let mut redaction_keys: Vec<&str> = redaction.keys().map(String::as_str).collect();
    redaction_keys.sort_unstable();
    assert_eq!(
        redaction_keys,
        [
            "correlation_tokens",
            "free_text",
            "identifiers",
            "policy",
            "scanner_matches",
        ]
    );
    assert_eq!(manifest["redaction"]["policy"], REDACTION_POLICY);
    assert_eq!(manifest["redaction"]["identifiers"], "omitted");
    assert_eq!(
        manifest["redaction"]["correlation_tokens"].as_bool(),
        Some(false)
    );
    assert_eq!(manifest["redaction"]["free_text"], "none");
    assert_eq!(manifest["redaction"]["scanner_matches"].as_u64(), Some(0));

    let redaction_text =
        std::str::from_utf8(preview.file_bytes("redaction.md").expect("redaction entry"))
            .expect("redaction.md is UTF-8");
    assert!(redaction_text.contains("manifest.json` cannot hash itself"));
    assert!(redaction_text.contains("Schema: carbon-support-bundle/1"));
    assert!(redaction_text.contains("Events: 22 retained, 0 dropped, 0 rejected"));
}

fn collect_strings(value: &Value) -> Vec<&str> {
    match value {
        Value::String(text) => vec![text.as_str()],
        Value::Array(items) => items.iter().flat_map(collect_strings).collect(),
        Value::Object(map) => map.values().flat_map(collect_strings).collect(),
        _ => Vec::new(),
    }
}

#[test]
fn preview_is_deterministic() {
    let snapshot = full_snapshot();
    let first = preview(&snapshot, context()).expect("first preview");
    let second = preview(&snapshot, context()).expect("second preview");
    assert_eq!(first.archive, second.archive);
    assert_eq!(first.window(), second.window());
    assert_eq!(
        first.file_bytes("manifest.json"),
        second.file_bytes("manifest.json")
    );
}

#[test]
fn ring_bounds_are_reported_not_hidden() {
    let limits = DiagnosticsLimits::new(2, 4_096, 256).expect("limits are valid");
    let buffer = DiagnosticsBuffer::new(limits);
    buffer.record_code(100, DiagnosticCode::JvmReady);
    buffer.record_code(200, DiagnosticCode::JvmReady);
    buffer.record_code(300, DiagnosticCode::LoaderReady);

    let snapshot = buffer.snapshot();
    let events = snapshot.events();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].ts_ms(), 200);
    assert_eq!(events[1].ts_ms(), 300);
    assert_eq!(snapshot.accepted(), 3);
    assert_eq!(snapshot.dropped_oldest(), 1);
    assert!(snapshot.is_truncated());
    assert!(snapshot.has_loss());

    let preview = preview(&snapshot, context()).expect("truncated window still previews");
    let manifest: Value =
        serde_json::from_slice(preview.file_bytes("manifest.json").expect("manifest entry"))
            .expect("manifest is JSON");
    assert_eq!(manifest["window"]["event_count"].as_u64(), Some(2));
    assert_eq!(manifest["window"]["accepted"].as_u64(), Some(3));
    assert_eq!(manifest["window"]["dropped_oldest"].as_u64(), Some(1));
    assert_eq!(manifest["window"]["is_truncated"].as_bool(), Some(true));
    let redaction =
        std::str::from_utf8(preview.file_bytes("redaction.md").expect("redaction entry"))
            .expect("redaction.md is UTF-8");
    assert!(redaction.contains("Events: 2 retained, 1 dropped, 0 rejected"));

    // A per-event over-size refusal is counted, not silently ignored.
    let big = DiagnosticEvent::new(
        1,
        DiagnosticCode::IsolationRecoveryRequired,
        DiagnosticDetail::None,
    );
    let limits =
        DiagnosticsLimits::new(8, 16_384, big.estimated_bytes() - 1).expect("limits are valid");
    let buffer = DiagnosticsBuffer::new(limits);
    buffer.record(big);
    buffer.record_code(2, DiagnosticCode::JvmReady);
    let snapshot = buffer.snapshot();
    assert_eq!(snapshot.events().len(), 1);
    assert_eq!(snapshot.rejected_oversize(), 1);
    assert!(snapshot.has_loss());
    assert!(!snapshot.is_truncated());

    let preview = super::preview(&snapshot, context()).expect("retained window previews");
    let manifest: Value =
        serde_json::from_slice(preview.file_bytes("manifest.json").expect("manifest entry"))
            .expect("manifest is JSON");
    assert_eq!(manifest["window"]["rejected_oversize"].as_u64(), Some(1));
}

#[test]
fn preview_write_equality() {
    let directory = tempfile::tempdir().expect("temp directory");
    let destination = directory.path().join("bundle.zip");
    let snapshot = full_snapshot();
    let preview = preview(&snapshot, context()).expect("clean window builds a preview");

    write(&preview, &snapshot, &destination, Overwrite::Refuse).expect("bundle publishes");
    let written = fs::read(&destination).expect("bundle is readable");
    assert_eq!(written, preview.archive);

    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(&written)).expect("bundle is a ZIP");
    assert_eq!(archive.len(), 3);
    let names = ["manifest.json", "events.jsonl", "redaction.md"];
    for (index, name) in names.iter().enumerate() {
        {
            let entry = archive.by_index(index).expect("entry exists");
            assert_eq!(entry.name().expect("entry name is text").to_string(), *name);
        }
        let mut entry = archive.by_index(index).expect("entry reopens");
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut bytes).expect("entry reads");
        assert_eq!(
            bytes,
            preview.file_bytes(name).expect("preview lists the entry")
        );
    }

    let manifest: Value =
        serde_json::from_slice(preview.file_bytes("manifest.json").expect("manifest entry"))
            .expect("manifest is JSON");
    for entry in manifest["files"].as_array().expect("files is an array") {
        let name = entry["name"].as_str().expect("file name");
        let bytes = preview.file_bytes(name).expect("preview lists the file");
        assert_eq!(entry["bytes"].as_u64(), Some(bytes.len() as u64));
        assert_eq!(entry["sha256"], sha256_hex(bytes));
    }

    let mut payload = preview
        .file_bytes("events.jsonl")
        .expect("events entry")
        .to_vec();
    payload.extend_from_slice(preview.file_bytes("redaction.md").expect("redaction entry"));
    assert_eq!(manifest["payload_sha256"], sha256_hex(&payload));
}

#[test]
fn stale_preview_is_refused() {
    let directory = tempfile::tempdir().expect("temp directory");
    let destination = directory.path().join("bundle.zip");
    let limits = DiagnosticsLimits::new(2, 4_096, 256).expect("limits are valid");
    let buffer = DiagnosticsBuffer::new(limits);
    buffer.record_code(100, DiagnosticCode::JvmReady);
    buffer.record_code(200, DiagnosticCode::JvmReady);

    let captured = buffer.snapshot();
    let preview = preview(&captured, context()).expect("preview");

    buffer.record_code(300, DiagnosticCode::JvmReady);
    let current = buffer.snapshot();

    assert_eq!(
        write(&preview, &current, &destination, Overwrite::Refuse),
        Err(ExportError::PreviewStale)
    );
    assert!(!destination.exists());
    assert_no_scratch(directory.path());
}

#[test]
fn empty_window_is_refused() {
    let snapshot = DiagnosticsBuffer::new(DiagnosticsLimits::default()).snapshot();
    expect_preview_error(preview(&snapshot, context()), ExportError::EmptyWindow);
}

#[test]
fn oversize_window_is_refused() {
    let directory = tempfile::tempdir().expect("temp directory");
    let destination = directory.path().join("bundle.zip");

    let limits = DiagnosticsLimits::new(20_000, 64 * 1024 * 1024, 2_048).expect("limits are valid");
    let buffer = DiagnosticsBuffer::new(limits);
    for index in 0..15_000 {
        buffer.record_code(index, DiagnosticCode::DownloadProgress);
    }
    let snapshot = buffer.snapshot();
    expect_preview_error(preview(&snapshot, context()), ExportError::BundleTooLarge);
    assert!(!destination.exists());
    assert_no_scratch(directory.path());

    // Defense in depth: a snapshot that violates its own per-event bound can
    // only come from a bug, and the preview refuses it.
    let limits = DiagnosticsLimits::new(8, 4_096, 70).expect("limits are valid");
    let event = DiagnosticEvent::new(
        1,
        DiagnosticCode::IsolationRecoveryRequired,
        DiagnosticDetail::None,
    );
    assert!(event.estimated_bytes() > limits.max_event_bytes());
    let stored_bytes = event.estimated_bytes();
    let snapshot = DiagnosticsSnapshot {
        events: vec![event],
        limits,
        stored_bytes,
        accepted: 1,
        dropped_oldest: 0,
        rejected_oversize: 0,
    };
    expect_preview_error(preview(&snapshot, context()), ExportError::EventTooLarge);
}

#[test]
fn destination_symlink_is_refused() {
    let directory = tempfile::tempdir().expect("temp directory");
    let target = directory.path().join("target.zip");
    fs::write(&target, b"keep me").expect("target writes");
    let link = directory.path().join("bundle.zip");

    if !try_symlink_file(&target, &link) {
        eprintln!("skipping destination_symlink_is_refused: symlinks are not available");
        return;
    }

    let snapshot = full_snapshot();
    let preview = preview(&snapshot, context()).expect("preview");
    assert_eq!(
        write(&preview, &snapshot, &link, Overwrite::ReplaceConfirmed),
        Err(ExportError::UnsafeDestination)
    );
    assert_eq!(fs::read(&target).expect("target is readable"), b"keep me");
    assert_no_scratch(directory.path());

    // A symlinked parent is not an ordinary directory.
    let real_parent = directory.path().join("real");
    fs::create_dir(&real_parent).expect("parent creates");
    let link_parent = directory.path().join("linked");
    if !try_symlink_dir(&real_parent, &link_parent) {
        eprintln!("skipping symlinked parent: symlinks are not available");
        return;
    }
    let nested = link_parent.join("bundle.zip");
    assert_eq!(
        write(&preview, &snapshot, &nested, Overwrite::Refuse),
        Err(ExportError::UnsafeParent)
    );
    assert!(!real_parent.join("bundle.zip").exists());
}

#[test]
fn destination_directory_is_refused() {
    let directory = tempfile::tempdir().expect("temp directory");
    let destination = directory.path().join("bundle.zip");
    fs::create_dir(&destination).expect("directory creates");
    let snapshot = full_snapshot();
    let preview = preview(&snapshot, context()).expect("preview");
    assert_eq!(
        write(
            &preview,
            &snapshot,
            &destination,
            Overwrite::ReplaceConfirmed
        ),
        Err(ExportError::UnsafeDestination)
    );
    assert!(destination.is_dir());
}

#[test]
fn destination_shape_table() {
    let base = absolute_base();
    let relative = Path::new("bundle.zip");

    let accepted = [
        base.join("bundle.zip"),
        base.join("bundle.ZIP"),
        base.join("dir.with.dots").join("bundle.zip"),
        base.join("a b").join("bundle.zip"),
    ];
    for path in accepted {
        assert_eq!(
            super::write::validate_destination_shape(&path),
            Ok(()),
            "{}",
            path.display()
        );
    }

    let refused = [
        relative.to_path_buf(),
        PathBuf::from("C:bundle.zip"),
        PathBuf::from("C:\\Users\\canary\\"),
        PathBuf::from("/home/canary/"),
        base.join("bundle.tar.gz"),
        base.join(".zip"),
        base.join("../bundle.zip"),
        base.join("./bundle.zip"),
        base.join("dir").join("..").join("bundle.zip"),
        base.join("dir//bundle.zip"),
        base.join("bundle.zip."),
        base.join("bundle.zip "),
        base.join("a<b.zip"),
        base.join("a>b.zip"),
        base.join("a:b.zip"),
        base.join("a\"b.zip"),
        base.join("a|b.zip"),
        base.join("a?b.zip"),
        base.join("a*b.zip"),
        base.join("a\u{7f}b.zip"),
        base.join("a\u{1}b.zip"),
    ];
    for path in refused {
        assert_eq!(
            super::write::validate_destination_shape(&path),
            Err(ExportError::UnsafeDestination),
            "{}",
            path.display()
        );
    }
}

fn absolute_base() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(r"C:\Users\canary")
    } else {
        PathBuf::from("/home/canary")
    }
}

#[cfg(windows)]
#[test]
fn windows_unc_and_device_paths_are_refused() {
    let refused = [
        r"\\server\share\b.zip",
        r"\\.\C:\b.zip",
        r"\\?\UNC\server\share\b.zip",
        r"\\?\b.zip",
        r"C:b.zip",
    ];
    for path in refused {
        assert_eq!(
            super::write::validate_destination_shape(Path::new(path)),
            Err(ExportError::UnsafeDestination),
            "{path}"
        );
    }
    assert_eq!(
        super::write::validate_destination_shape(Path::new(r"\\?\C:\b.zip")),
        Ok(())
    );
    assert_eq!(
        super::write::validate_destination_shape(Path::new(r"C:\b.zip")),
        Ok(())
    );
}

#[cfg(windows)]
#[test]
fn windows_reserved_device_names_are_refused() {
    let refused = [
        r"C:\CON.zip",
        r"C:\con.ZIP",
        r"C:\LPT9.zip",
        r"C:\NUL.zip",
        r"C:\COM9.zip",
        r"C:\CON .zip",
        r"C:\COM¹.zip",
    ];
    for path in refused {
        assert_eq!(
            super::write::validate_destination_shape(Path::new(path)),
            Err(ExportError::UnsafeDestination),
            "{path}"
        );
    }
    assert_eq!(
        super::write::validate_destination_shape(Path::new(r"C:\CONSOLE.zip")),
        Ok(())
    );
}

#[cfg(windows)]
#[test]
fn windows_invalid_name_characters_are_refused() {
    let refused = [
        r"C:\a<b.zip",
        r"C:\a:b.zip",
        r"C:\a?b.zip",
        "C:\\a\u{7f}b.zip",
        r"C:\a.zip.",
        r"C:\a.zip ",
    ];
    for path in refused {
        assert_eq!(
            super::write::validate_destination_shape(Path::new(path)),
            Err(ExportError::UnsafeDestination),
            "{path}"
        );
    }
}

#[test]
fn preview_text_truncates_on_line_boundary() {
    let limits = DiagnosticsLimits {
        max_entries: 1024,
        ..DiagnosticsLimits::default()
    };
    let buffer = DiagnosticsBuffer::new(limits);
    let detail = DiagnosticDetail::Percent(Percent::new(50).expect("50 is valid"));
    for index in 0..1024 {
        buffer.record(DiagnosticEvent::new(
            BASE_TS + index as u64,
            DiagnosticCode::DownloadProgress,
            detail,
        ));
    }
    let snapshot = buffer.snapshot();
    assert_eq!(snapshot.events().len(), 1024);
    let preview = preview(&snapshot, context()).expect("preview");

    let text = preview.preview_text();
    let marker = PREVIEW_TRUNCATION_MARKER;
    assert!(marker.contains("preview truncated at 65536 bytes; the written bundle is complete."));
    let (head, tail) = text.split_once(marker).expect("marker is present");
    assert_eq!(tail, "\n");
    assert!(head.len() <= MAX_PREVIEW_TEXT_BYTES);
    assert!(head.ends_with('\n'));
    assert!(text.len() <= MAX_PREVIEW_TEXT_BYTES);

    let last_line = head
        .trim_end_matches('\n')
        .rsplit('\n')
        .find(|line| !line.is_empty())
        .expect("last line");
    let value: Value = serde_json::from_str(last_line).expect("last line is complete JSON");
    assert!(value.get("ts_ms").is_some());

    let read_only = preview.read_only_preview_text();
    let (head, tail) = read_only
        .split_once(READ_ONLY_TRUNCATION_MARKER)
        .expect("read-only marker is present");
    assert_eq!(tail, "\n");
    assert!(read_only.len() <= MAX_PREVIEW_TEXT_BYTES);
    let last_line = head.lines().last().expect("one complete event");
    assert!(serde_json::from_str::<Value>(last_line)
        .unwrap()
        .get("ts_ms")
        .is_some());
    assert!(!read_only.contains("This file was written"));
    assert!(!read_only.contains("the written bundle"));
    assert!(!read_only.contains("----- redaction.md -----"));

    let small = super::preview(&full_snapshot(), context())
        .expect("preview")
        .preview_text();
    assert!(!small.contains("preview truncated"));
    let redaction_at = small
        .find("----- redaction.md -----")
        .expect("redaction banner");
    let manifest_at = small
        .find("----- manifest.json -----")
        .expect("manifest banner");
    let events_at = small
        .find("----- events.jsonl -----")
        .expect("events banner");
    assert!(redaction_at < manifest_at && manifest_at < events_at);
}

#[test]
fn preview_text_reserves_space_for_the_marker_at_utf8_boundaries() {
    for marker in [PREVIEW_TRUNCATION_MARKER, READ_ONLY_TRUNCATION_MARKER] {
        let exact = format!("{}é", "a".repeat(MAX_PREVIEW_TEXT_BYTES - 'é'.len_utf8()));
        assert_eq!(bound_preview_text(exact.clone(), marker), exact);

        let head_budget = MAX_PREVIEW_TEXT_BYTES - marker.len() - 2;
        let prefix = "a".repeat(head_budget - 1);
        let overflow = format!("{prefix}é{}", "b".repeat(marker.len() + 2));
        let bounded = bound_preview_text(overflow, marker);
        assert!(bounded.len() <= MAX_PREVIEW_TEXT_BYTES);
        assert_eq!(bounded, format!("{prefix}\n{marker}\n"));
    }
}

#[test]
fn existing_destination_requires_confirmation() {
    let directory = tempfile::tempdir().expect("temp directory");
    let destination = directory.path().join("bundle.zip");
    let snapshot = full_snapshot();
    let preview = preview(&snapshot, context()).expect("preview");

    write(&preview, &snapshot, &destination, Overwrite::Refuse).expect("first write");
    let original = fs::read(&destination).expect("bundle is readable");
    assert_eq!(
        write(&preview, &snapshot, &destination, Overwrite::Refuse),
        Err(ExportError::DestinationExists)
    );
    assert_eq!(
        fs::read(&destination).expect("bundle is readable"),
        original
    );
    assert_no_scratch(directory.path());

    // A confirmed replace publishes the bundle over different existing bytes.
    fs::write(&destination, b"stale destination bytes").expect("stale destination writes");
    write(
        &preview,
        &snapshot,
        &destination,
        Overwrite::ReplaceConfirmed,
    )
    .expect("confirmed replace publishes");
    assert_eq!(
        fs::read(&destination).expect("bundle is readable"),
        preview.archive
    );

    // A target that became a link is refused even with confirmation.
    let target = directory.path().join("target.zip");
    fs::write(&target, b"keep me").expect("target writes");
    fs::remove_file(&destination).expect("bundle removes");
    if !try_symlink_file(&target, &destination) {
        eprintln!("skipping link replacement: symlinks are not available");
        return;
    }
    assert_eq!(
        write(
            &preview,
            &snapshot,
            &destination,
            Overwrite::ReplaceConfirmed,
        ),
        Err(ExportError::UnsafeDestination)
    );
    assert_eq!(fs::read(&target).expect("target is readable"), b"keep me");
}

thread_local! {
    /// Destination a hook creates while the scratch file is in flight, to
    /// simulate a file appearing between the checks and the publication.
    static WINDOW_DESTINATION: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

const WINDOW_BYTES: &[u8] = b"written while the export was in flight";

fn create_destination_during_window() -> Result<(), ExportError> {
    WINDOW_DESTINATION.with(|slot| {
        if let Some(destination) = slot.borrow().as_deref() {
            fs::write(destination, WINDOW_BYTES).expect("window destination writes");
        }
        Ok(())
    })
}

#[test]
fn destination_created_during_publish_is_not_replaced() {
    let directory = tempfile::tempdir().expect("temp directory");
    let destination = directory.path().join("bundle.zip");
    let snapshot = full_snapshot();
    let preview = preview(&snapshot, context()).expect("preview");

    WINDOW_DESTINATION.with(|slot| *slot.borrow_mut() = Some(destination.clone()));
    let result = super::write::publish_with(
        &preview,
        &snapshot,
        &destination,
        Overwrite::Refuse,
        create_destination_during_window,
        no_fault,
    );
    WINDOW_DESTINATION.with(|slot| *slot.borrow_mut() = None);

    assert_eq!(result, Err(ExportError::DestinationExists));
    assert_eq!(
        fs::read(&destination).expect("existing destination is readable"),
        WINDOW_BYTES
    );
    assert_no_scratch(directory.path());
}

#[test]
fn cancel_leaves_nothing() {
    let directory = tempfile::tempdir().expect("temp directory");
    let destination = directory.path().join("bundle.zip");
    let preview = preview(&full_snapshot(), context()).expect("preview");
    let pending = (preview, destination.clone());
    drop(pending);
    assert!(entries(directory.path()).is_empty());
    assert!(!destination.exists());
}

#[test]
fn destination_never_reaches_labels() {
    let directory = tempfile::tempdir().expect("temp directory");
    let token = "cdesk59-private-destination";
    let snapshot = full_snapshot();
    let preview = preview(&snapshot, context()).expect("preview");

    let invalid = directory.path().join(format!("{token}<.zip"));
    let error = write(&preview, &snapshot, &invalid, Overwrite::Refuse)
        .expect_err("invalid name is refused");
    let label = format!("{error}");
    assert!(!label.contains(token));
    assert!(!label.contains(&directory.path().display().to_string()));

    let missing_parent = directory.path().join(token).join("bundle.zip");
    let error = write(&preview, &snapshot, &missing_parent, Overwrite::Refuse)
        .expect_err("missing parent is refused");
    let label = format!("{error}");
    assert!(!label.contains(token));
    assert!(!label.contains(&directory.path().display().to_string()));

    let existing = directory.path().join(format!("{token}.zip"));
    fs::write(&existing, b"x").expect("existing file writes");
    let error = write(&preview, &snapshot, &existing, Overwrite::Refuse)
        .expect_err("existing file is refused");
    let label = format!("{error}");
    assert!(!label.contains(token));
}

#[test]
fn fault_before_publish_removes_scratch() {
    let directory = tempfile::tempdir().expect("temp directory");
    let destination = directory.path().join("bundle.zip");
    let snapshot = full_snapshot();
    let preview = preview(&snapshot, context()).expect("preview");

    let result = super::write::publish_with(
        &preview,
        &snapshot,
        &destination,
        Overwrite::Refuse,
        fail,
        no_fault,
    );
    assert_eq!(result, Err(ExportError::WriteFailed));
    assert!(!destination.exists());
    assert!(entries(directory.path()).is_empty());
}

#[test]
fn fault_after_publish_keeps_complete_bundle() {
    let directory = tempfile::tempdir().expect("temp directory");
    let destination = directory.path().join("bundle.zip");
    let snapshot = full_snapshot();
    let preview = preview(&snapshot, context()).expect("preview");

    let result = super::write::publish_with(
        &preview,
        &snapshot,
        &destination,
        Overwrite::Refuse,
        no_fault,
        fail,
    );
    assert_eq!(result, Err(ExportError::SyncFailed));
    assert_eq!(
        fs::read(&destination).expect("bundle is readable"),
        preview.archive
    );
    assert_no_scratch(directory.path());
}

fn no_fault() -> Result<(), ExportError> {
    Ok(())
}

fn fail() -> Result<(), ExportError> {
    Err(ExportError::WriteFailed)
}

#[test]
fn zip_metadata_is_fixed() {
    let snapshot = full_snapshot();
    let preview = preview(&snapshot, context()).expect("preview");
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(&preview.archive)).expect("bundle is a ZIP");
    let expected = zip::DateTime::from_date_and_time(1980, 1, 1, 0, 0, 0).expect("fixed time");

    let names = ["manifest.json", "events.jsonl", "redaction.md"];
    for (index, name) in names.iter().enumerate() {
        let entry = archive.by_index(index).expect("entry exists");
        assert_eq!(entry.name().expect("entry name is text").to_string(), *name);
        assert_eq!(entry.last_modified(), Some(expected));
        #[cfg(unix)]
        assert_eq!(entry.unix_mode().unwrap_or_default() & 0o777, 0o600);
        #[cfg(windows)]
        assert!(matches!(
            entry.unix_mode().unwrap_or_default() & 0o777,
            0o600 | 0o664
        ));
        assert_eq!(entry.compression(), zip::CompressionMethod::Deflated);
        assert!(entry.comment().is_empty());
        assert!(entry.extra_data().unwrap_or_default().is_empty());
        assert!(!entry.is_dir());
    }
}

#[test]
fn manifest_and_redaction_are_scanned_too() {
    let canary = CANARY_TABLE[0];
    for name in ["manifest.json", "redaction.md"] {
        let files = [BundleFile {
            name,
            bytes: format!("{{\"note\":\"{canary}\"}}").into_bytes(),
        }];
        assert_eq!(
            super::check_files(&files),
            Err(ExportError::UnsafeContent {
                category: "auth_header"
            }),
            "{name}"
        );
    }

    let files = [
        BundleFile {
            name: "manifest.json",
            bytes: b"{\"schema\":\"carbon-support-bundle/1\"}".to_vec(),
        },
        BundleFile {
            name: "redaction.md",
            bytes: b"# Carbon support bundle redaction summary".to_vec(),
        },
    ];
    assert_eq!(super::check_files(&files), Ok(()));
}

#[test]
fn invalid_utf8_is_refused() {
    let files = [BundleFile {
        name: "manifest.json",
        bytes: vec![0xff, 0xfe, 0x00],
    }];
    assert_eq!(
        super::check_files(&files),
        Err(ExportError::UnsafeContent {
            category: "encoding"
        })
    );
}

#[test]
fn window_fingerprint_tracks_counters_and_digest() {
    let snapshot = full_snapshot();
    let preview = preview(&snapshot, context()).expect("preview");
    let fingerprint = preview.window();
    assert_eq!(fingerprint, WindowFingerprint::of(&snapshot));
    assert_eq!(fingerprint.event_count, snapshot.events().len());
    assert_eq!(fingerprint.first_ts_ms, Some(BASE_TS));
    assert_eq!(fingerprint.last_ts_ms, Some(BASE_TS + 21_000));
    assert_eq!(
        fingerprint.events_sha256,
        redact::sha256(preview.file_bytes("events.jsonl").expect("events entry"))
    );
}

#[cfg(unix)]
fn try_symlink_file(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn try_symlink_file(target: &Path, link: &Path) -> bool {
    std::os::windows::fs::symlink_file(target, link).is_ok()
}

#[cfg(unix)]
fn try_symlink_dir(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn try_symlink_dir(target: &Path, link: &Path) -> bool {
    std::os::windows::fs::symlink_dir(target, link).is_ok()
}
