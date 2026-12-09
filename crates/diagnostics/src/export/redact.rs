// SPDX-License-Identifier: MPL-2.0
//! Second-pass canary scanner and content digests.
//!
//! The scanner is a fail-closed backstop, not the primary redaction control.
//! Patterns are deliberately conservative and return a stable category name,
//! never the matched bytes.

use regex::bytes::Regex;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::sync::OnceLock;

/// Ordered pattern table. The first match wins and supplies the category.
const PATTERNS: &[(&str, &str)] = &[
    ("auth_header", r"(?i)\bauthorization\s*:"),
    ("bearer", r"(?i)\bbearer\s+[A-Za-z0-9._~+/=-]{8,}"),
    ("cookie", r"(?i)\b(?:set-)?cookie\s*:"),
    ("email", r"(?i)\b[A-Z0-9._%+-]+@[A-Z0-9.-]+\.[A-Z]{2,}\b"),
    (
        "uuid",
        r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b",
    ),
    ("windows_path", r"(?i)\b[A-Z]:\\"),
    ("unc_path", r"\\\\[A-Za-z0-9._-]+\\"),
    ("unix_path", r#"(?:^|[\s"'(=:,])/(?:[A-Za-z0-9._-]+/)+"#),
    ("url", r"(?i)\b(?:https?|wss?)://"),
    // Not in the design table, but the mandatory canary `play.canary.invalid:25565`
    // has no other matching category. A dotted host is required so plain
    // `key:value` text and JSON number fields do not match.
    (
        "host_port",
        r"(?i)\b[A-Z0-9](?:[A-Z0-9-]*[A-Z0-9])?(?:\.[A-Z0-9](?:[A-Z0-9-]*[A-Z0-9])?)+:\d{2,5}\b",
    ),
    (
        "ipv4",
        r"\b(?:(?:25[0-5]|2[0-4]\d|1?\d?\d)\.){3}(?:25[0-5]|2[0-4]\d|1?\d?\d)\b",
    ),
    ("ipv6", r"\b(?:[0-9a-f]{1,4}:){2,7}[0-9a-f]{1,4}\b"),
    ("env_assignment", r"\b[A-Z][A-Z0-9_]{2,}="),
    (
        "private_key",
        r"-----BEGIN (?:[A-Z0-9 ]+ )?PRIVATE KEY-----",
    ),
    ("jwt", r"\beyJ[A-Za-z0-9_-]{8,}\."),
    (
        "secret_prefix",
        r"\b(?:gh[pousr]_|xox[baprs]-|sk-[A-Za-z0-9]{16,})",
    ),
];

fn compiled() -> &'static Vec<(&'static str, Regex)> {
    static SET: OnceLock<Vec<(&'static str, Regex)>> = OnceLock::new();
    SET.get_or_init(|| {
        PATTERNS
            .iter()
            .map(|(category, pattern)| {
                (
                    *category,
                    Regex::new(pattern).expect("canary scanner pattern is valid"),
                )
            })
            .collect()
    })
}

/// Returns the category of the first forbidden pattern found in `bytes`.
pub(crate) fn scan(bytes: &[u8]) -> Option<&'static str> {
    compiled()
        .iter()
        .find(|(_, pattern)| pattern.is_match(bytes))
        .map(|(category, _)| *category)
}

/// SHA-256 over exactly `bytes`.
pub(crate) fn sha256(bytes: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Lowercase hexadecimal SHA-256 over exactly `bytes`.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(64);
    for byte in sha256(bytes) {
        write!(out, "{byte:02x}").expect("writing to a String cannot fail");
    }
    out
}
