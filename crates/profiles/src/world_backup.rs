/* SPDX-License-Identifier: MPL-2.0 */
//! Versioned world backup manifest: bounded validation and local display
//! projection.
//!
//! This module is pure over supplied data. It never reads, creates, copies,
//! publishes, lists or restores a backup or save directory, and it takes no
//! lock. [`BackupManifest::parse`] is the trust boundary for manifest bytes and
//! [`BackupManifest::summary`] is the projection for local display. Manifest
//! bytes are read as a named object graph: the manifest, `world` and each file
//! record must be JSON objects, and duplicate fields are refused.
//!
//! A manifest keeps the exact [`WorldId`] of the backed-up save as private
//! identity. The directory must be one bounded directory-entry name, not a
//! path, but it may still be unsafe to display; such a name is retained
//! exactly, never refused for display reasons, renamed or normalized here. The
//! summary omits the directory, every per-file relative path and every digest;
//! it carries the recorded display label, counts, recorded version and loader,
//! the local instance UUID and the exact recorded creation time.
//!
//! The recorded label is not necessarily user-authored: [`recorded_label`]
//! falls back to the exact save-directory name when no safe custom label
//! exists, so an apparently ordinary label may still disclose a local
//! directory name. The summary is therefore a local display projection and not
//! a telemetry-safe record. Its label, instance UUID and exact creation time
//! must not be sent to analytics, crash reports or other shared or off-device
//! destinations without a separate privacy decision covering those fields.
//!
//! Path shape and duplicate checks are conservative and intentionally partial.
//! They apply Unicode default lowercasing plus only the listed Latin
//! decomposition aliases, but they do not perform Unicode normalization and they
//! do not claim that a recorded name is portable to every platform. A future
//! native restore must re-check every recorded name against the destination
//! platform's own case, normalization and alias rules before publishing or
//! replacing a save.

use crate::{targets::valid_label, WorldId};
use serde::{
    de::{value::MapAccessDeserializer, Deserializer, MapAccess, SeqAccess, Visitor},
    Deserialize, Serialize,
};
use std::{error::Error, fmt, marker::PhantomData};
use uuid::{Uuid, Variant, Version};

/// The only supported manifest schema version.
pub const MANIFEST_VERSION: u32 = 1;

/// Supplied manifest bytes above this size are refused before parsing, and a
/// validated manifest whose encoded form exceeds this size is refused before it
/// can be written. The bound is a refusal, not truncation.
pub const MAX_MANIFEST_BYTES: usize = 8 * 1024 * 1024;

/// Files allowed in one backup tree. Mirrors the contract's save-entry bound.
pub const MAX_BACKUP_FILES: usize = 4096;

/// Bytes allowed in one backed-up file (1 GiB).
pub const MAX_BACKUP_FILE_BYTES: u64 = 1024 * 1024 * 1024;

/// Total bytes allowed in one backup (8 GiB).
pub const MAX_BACKUP_TOTAL_BYTES: u64 = 8 * 1024 * 1024 * 1024;

/// Fixed neutral label used when neither candidate name is safe to display.
pub const FALLBACK_LABEL: &str = "World backup";

const MAX_LABEL_CHARS: usize = 80;
const MAX_RECORDED_VALUE_CHARS: usize = 128;
const MAX_RELATIVE_PATH_BYTES: usize = 1024;
const MAX_PATH_COMPONENT_CHARS: usize = 255;
const SHA256_HEX_CHARS: usize = 64;

/// One copied file recorded by a backup manifest.
///
/// `path` is the exact relative path with `/` separators. It is private
/// verification and restore identity, so a display projection never exposes it.
/// Each component must pass the conservative shape checks, but a structurally
/// valid name may still be unsafe to display and is retained exactly. The shape
/// checks do not make a name portable; a future native restore re-checks it on
/// the destination platform.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BackupFile {
    pub path: String,
    pub bytes: u64,
    /// Canonical lowercase 64-character SHA-256 hex digest.
    pub sha256: String,
}

impl fmt::Debug for BackupFile {
    /// Redact the private path and digest; a debug line is not a display
    /// projection and must not become a leak of restore identity.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BackupFile")
            .field("path", &"<private>")
            .field("bytes", &self.bytes)
            .field("sha256", &"<private>")
            .finish()
    }
}

/// One immutable world backup record as read from its local manifest.
///
/// `world` is the exact private identity: the backing instance UUID and the
/// exact save-directory name. The directory is one bounded component, not a
/// path, and a display-unsafe name is retained rather than replaced. `label` is
/// the recorded display label chosen by [`recorded_label`]; it may be exactly
/// the directory name when that name is safe to display. The two are
/// deliberately separate: [`BackupManifest::summary`] never exposes the
/// directory field itself, but a directory-derived label is still local
/// metadata that the summary carries.
#[derive(Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupManifest {
    /// Schema version. Only [`MANIFEST_VERSION`] is accepted.
    pub version: u32,
    pub world: WorldId,
    pub label: String,
    /// Recorded profile version at backup time. `None` is an explicit unknown.
    pub profile_version: Option<String>,
    /// Recorded loader at backup time. `None` is an explicit unknown.
    pub loader: Option<String>,
    pub created_ms: u64,
    pub file_count: usize,
    pub total_bytes: u64,
    pub files: Vec<BackupFile>,
}

impl<'de> Deserialize<'de> for BackupManifest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Fields {
            version: u32,
            #[serde(deserialize_with = "deserialize_world_object")]
            world: WorldId,
            label: String,
            profile_version: Option<String>,
            loader: Option<String>,
            created_ms: u64,
            file_count: usize,
            total_bytes: u64,
            #[serde(deserialize_with = "deserialize_files")]
            files: Vec<BackupFile>,
        }

        let ObjectForm(fields) = ObjectForm::<Fields>::deserialize(deserializer)?;
        Ok(Self {
            version: fields.version,
            world: fields.world,
            label: fields.label,
            profile_version: fields.profile_version,
            loader: fields.loader,
            created_ms: fields.created_ms,
            file_count: fields.file_count,
            total_bytes: fields.total_bytes,
            files: fields.files,
        })
    }
}

impl fmt::Debug for BackupManifest {
    /// Redact the private save directory and re-check recorded display values
    /// defensively. Per-file debug output is already redacted by [`BackupFile`].
    /// The instance UUID and safe recorded display values are the same fields
    /// [`BackupSummary`] exposes.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = if safe_label(&self.label) {
            self.label.as_str()
        } else {
            FALLBACK_LABEL
        };
        let profile_version = self
            .profile_version
            .as_deref()
            .filter(|value| safe_recorded_value(value));
        let loader = self
            .loader
            .as_deref()
            .filter(|value| safe_recorded_value(value));
        formatter
            .debug_struct("BackupManifest")
            .field("version", &self.version)
            .field("instance", &self.world.instance)
            .field("world_directory", &"<private>")
            .field("label", &label)
            .field("profile_version", &profile_version)
            .field("loader", &loader)
            .field("created_ms", &self.created_ms)
            .field("file_count", &self.file_count)
            .field("total_bytes", &self.total_bytes)
            .field("files", &self.files)
            .finish()
    }
}

/// Projection for local display of one manifest.
///
/// It never carries the private save directory, a per-file relative path or a
/// digest, but it is not a telemetry-safe record. `label` is the recorded
/// display label, which [`recorded_label`] may have derived from the
/// save-directory name, so it can disclose a local filesystem name even though
/// it is safe to render. `instance` is the local instance UUID and `created_ms`
/// is the exact recorded creation time; both are precise local metadata. Use
/// this shape only for local reports, receipts, progress, errors, logs,
/// accessibility text or UI defaults, and keep it off shared or off-device
/// destinations unless a separate privacy decision covers those fields.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BackupSummary {
    pub instance: Uuid,
    pub label: String,
    pub profile_version: Option<String>,
    pub loader: Option<String>,
    pub created_ms: u64,
    pub file_count: usize,
    pub total_bytes: u64,
}

/// A typed reason supplied manifest data was refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ManifestError {
    /// The supplied or encoded bytes exceed [`MAX_MANIFEST_BYTES`].
    TooLarge,
    /// The bytes are not one valid manifest object with the required fields.
    Malformed,
    /// The manifest schema version is not [`MANIFEST_VERSION`].
    UnsupportedVersion,
    /// The manifest does not name one version 4 RFC 4122 UUID and one exact
    /// bounded directory-entry name.
    InvalidWorldIdentity,
    /// The recorded display label is unsafe to show.
    UnsafeLabel,
    /// The recorded version or loader is unsafe to record or show.
    UnsafeRecordedValue,
    /// The manifest lists more than [`MAX_BACKUP_FILES`] files.
    TooManyFiles,
    /// `file_count` does not match the listed files.
    FileCountMismatch,
    /// A relative path is absolute, escapes its root, aliases a path or is
    /// otherwise not one well-formed relative path.
    InvalidRelativePath,
    /// Two files name the same relative path or collide as a file and its
    /// parent directory, including the case and Latin normalization aliases
    /// this module folds.
    DuplicatePath,
    /// A file exceeds [`MAX_BACKUP_FILE_BYTES`].
    InvalidFileSize,
    /// A file does not carry one 64-character SHA-256 hex digest.
    InvalidDigest,
    /// The files exceed [`MAX_BACKUP_TOTAL_BYTES`].
    TotalBytesTooLarge,
    /// `total_bytes` does not match the sum of the listed files.
    TotalBytesMismatch,
}

impl fmt::Display for ManifestError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::TooLarge => "backup manifest exceeds the 8 MiB limit",
            Self::Malformed => "backup manifest is not one valid manifest object",
            Self::UnsupportedVersion => "backup manifest version is unsupported",
            Self::InvalidWorldIdentity => "backup manifest does not name one exact world identity",
            Self::UnsafeLabel => "backup manifest display label is not safe to show",
            Self::UnsafeRecordedValue => "backup manifest records an unsafe version or loader",
            Self::TooManyFiles => "backup manifest lists too many files",
            Self::FileCountMismatch => "backup manifest file count does not match its file list",
            Self::InvalidRelativePath => "backup manifest contains an invalid relative path",
            Self::DuplicatePath => "backup manifest contains duplicate or aliasing relative paths",
            Self::InvalidFileSize => "a backed-up file size is beyond the 1 GiB limit",
            Self::InvalidDigest => "a backed-up file does not carry a SHA-256 digest",
            Self::TotalBytesTooLarge => "backup manifest total bytes exceed the 8 GiB limit",
            Self::TotalBytesMismatch => "backup manifest total bytes do not match its files",
        })
    }
}

impl Error for ManifestError {}

/// One deserializer adapter that accepts only a JSON object.
///
/// `serde` can deserialize a struct from a positional JSON array, so a bare
/// derive would accept an array carrying fields in declaration order. This
/// adapter calls `deserialize_map`, then hands the same map to `T` through
/// `MapAccessDeserializer`; the derived visitor still performs typed field
/// matching and duplicate-field rejection.
struct ObjectForm<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for ObjectForm<T> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct ObjectVisitor<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
            type Value = ObjectForm<T>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object")
            }

            fn visit_map<A>(self, map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                T::deserialize(MapAccessDeserializer::new(map)).map(ObjectForm)
            }
        }

        deserializer.deserialize_map(ObjectVisitor(PhantomData))
    }
}

fn deserialize_world_object<'de, D>(deserializer: D) -> Result<WorldId, D::Error>
where
    D: Deserializer<'de>,
{
    ObjectForm::<WorldId>::deserialize(deserializer).map(|object| object.0)
}

/// Read the file list as an array of object-shaped records. At most one record
/// beyond [`MAX_BACKUP_FILES`] is retained, and any remaining elements of an
/// oversized array are drained without allocating, so validation can still
/// return [`ManifestError::TooManyFiles`] while allocation stays bounded.
///
/// The cap also bounds the initial `Vec` capacity derived from `size_hint`.
fn deserialize_files<'de, D>(deserializer: D) -> Result<Vec<BackupFile>, D::Error>
where
    D: Deserializer<'de>,
{
    struct FilesVisitor;

    impl<'de> Visitor<'de> for FilesVisitor {
        type Value = Vec<BackupFile>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                formatter,
                "an array of at most {MAX_BACKUP_FILES} file objects"
            )
        }

        fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
        where
            A: SeqAccess<'de>,
        {
            let capacity = sequence
                .size_hint()
                .unwrap_or(0)
                .min(MAX_BACKUP_FILES.saturating_add(1));
            let mut files = Vec::with_capacity(capacity);
            while files.len() <= MAX_BACKUP_FILES {
                match sequence.next_element::<ObjectForm<BackupFile>>()? {
                    Some(ObjectForm(file)) => files.push(file),
                    None => return Ok(files),
                }
            }
            // One record over the limit is enough for `validate` to report the
            // typed error; drain the rest so the input is still fully consumed.
            while sequence.next_element::<serde::de::IgnoredAny>()?.is_some() {}
            Ok(files)
        }
    }

    deserializer.deserialize_seq(FilesVisitor)
}

impl BackupManifest {
    /// Parse and validate one manifest from supplied bytes.
    ///
    /// Bytes beyond [`MAX_MANIFEST_BYTES`] are refused before any parsing.
    /// The manifest and its nested records must be JSON objects, not positional
    /// arrays, and duplicate fields are refused. Unknown fields, a wrong schema
    /// version, invalid identity, unsafe display values, invalid or duplicate
    /// paths, and inconsistent counts are all refusals rather than truncations
    /// or repairs.
    pub fn parse(bytes: &[u8]) -> Result<Self, ManifestError> {
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Err(ManifestError::TooLarge);
        }
        let mut manifest: Self =
            serde_json::from_slice(bytes).map_err(|_| ManifestError::Malformed)?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Validate and canonicalize a manifest assembled in memory before writing
    /// it. Digests are lowercased; nothing else is changed. The canonical
    /// encoded form is bounded by [`MAX_MANIFEST_BYTES`] so a validated manifest
    /// can always be read back through [`BackupManifest::parse`].
    pub fn validate(&mut self) -> Result<(), ManifestError> {
        if self.version != MANIFEST_VERSION {
            return Err(ManifestError::UnsupportedVersion);
        }
        if self.world.instance.get_version() != Some(Version::Random)
            || self.world.instance.get_variant() != Variant::RFC4122
            || !valid_private_directory(&self.world.directory)
        {
            return Err(ManifestError::InvalidWorldIdentity);
        }
        if !safe_label(&self.label) {
            return Err(ManifestError::UnsafeLabel);
        }
        for value in [&self.profile_version, &self.loader].into_iter().flatten() {
            if !safe_recorded_value(value) {
                return Err(ManifestError::UnsafeRecordedValue);
            }
        }
        if self.files.len() > MAX_BACKUP_FILES {
            return Err(ManifestError::TooManyFiles);
        }
        if self.file_count != self.files.len() {
            return Err(ManifestError::FileCountMismatch);
        }
        let mut comparisons: Vec<(String, usize)> = Vec::with_capacity(self.files.len());
        let mut total = 0u64;
        for (index, file) in self.files.iter_mut().enumerate() {
            if !valid_relative_path(&file.path) {
                return Err(ManifestError::InvalidRelativePath);
            }
            // Store one comparison key per file, not every ancestor prefix.
            // Collision checks below derive ancestors from the sorted keys so a
            // deeply nested path cannot multiply materialized prefixes.
            comparisons.push((comparison_path(&file.path), index));
            if file.bytes > MAX_BACKUP_FILE_BYTES {
                return Err(ManifestError::InvalidFileSize);
            }
            total = total
                .checked_add(file.bytes)
                .ok_or(ManifestError::TotalBytesTooLarge)?;
            if total > MAX_BACKUP_TOTAL_BYTES {
                return Err(ManifestError::TotalBytesTooLarge);
            }
            if file.sha256.len() != SHA256_HEX_CHARS
                || !file.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                return Err(ManifestError::InvalidDigest);
            }
            file.sha256.make_ascii_lowercase();
        }
        if self.total_bytes != total {
            return Err(ManifestError::TotalBytesMismatch);
        }
        // Comparison keys apply Unicode default lowercasing plus only the listed
        // Latin decomposition aliases. Sorting lets exact-key duplicates and
        // file-versus-directory prefix collisions be verified without
        // materializing every ancestor prefix. Shared ancestor spelling
        // mismatches are only opportunistically spotted between adjacent sorted
        // entries; a future native restore must still re-check the exact names
        // on the destination platform.
        comparisons.sort_by(|left, right| left.0.cmp(&right.0));
        for (index, (comparison, file_index)) in comparisons.iter().enumerate() {
            if let Some((next_comparison, next_file_index)) = comparisons.get(index + 1) {
                if next_comparison == comparison {
                    return Err(ManifestError::DuplicatePath);
                }
                let path = self.files[*file_index].path.as_str();
                let next_path = self.files[*next_file_index].path.as_str();
                if shared_directory_spelling_differs(comparison, path, next_comparison, next_path) {
                    return Err(ManifestError::DuplicatePath);
                }
            }
            // A file may not also be a directory. Keys are sorted, so every
            // descendant of this key forms one contiguous range.
            let mut descendant = String::with_capacity(comparison.len() + 1);
            descendant.push_str(comparison);
            descendant.push('/');
            let first = comparisons
                .partition_point(|(candidate, _)| candidate.as_str() < descendant.as_str());
            if comparisons
                .get(first)
                .is_some_and(|(candidate, _)| candidate.starts_with(descendant.as_str()))
            {
                return Err(ManifestError::DuplicatePath);
            }
        }
        // `parse` bounds the supplied bytes before deserializing. Bound the
        // canonical encoded form too so `validate` cannot accept a manifest
        // that a writer could not read back through `parse`.
        let encoded = serde_json::to_vec(&*self).map_err(|_| ManifestError::Malformed)?;
        if encoded.len() > MAX_MANIFEST_BYTES {
            return Err(ManifestError::TooLarge);
        }
        Ok(())
    }

    /// Project only fields intended for local display.
    ///
    /// Call [`BackupManifest::validate`] or [`BackupManifest::parse`] first.
    /// The label is re-checked defensively so a hand-built record can never
    /// expose an unsafe name; an unsafe version or loader is omitted. The
    /// result still carries the local instance UUID, the exact creation time
    /// and a label that [`recorded_label`] may have derived from the save
    /// directory, so see [`BackupSummary`] before sharing it.
    pub fn summary(&self) -> BackupSummary {
        BackupSummary {
            instance: self.world.instance,
            label: if safe_label(&self.label) {
                self.label.clone()
            } else {
                FALLBACK_LABEL.to_owned()
            },
            profile_version: self
                .profile_version
                .as_deref()
                .filter(|value| safe_recorded_value(value))
                .map(str::to_owned),
            loader: self
                .loader
                .as_deref()
                .filter(|value| safe_recorded_value(value))
                .map(str::to_owned),
            created_ms: self.created_ms,
            file_count: self.file_count,
            total_bytes: self.total_bytes,
        }
    }
}

/// Choose the display label recorded at backup time.
///
/// The custom label wins when it is safe after trimming. Otherwise the exact
/// save-directory name is used only when it is itself safe to display. If
/// neither candidate is safe, the fixed neutral [`FALLBACK_LABEL`] is recorded.
/// A label returned here can therefore be directory-derived: it is safe to
/// render, but it may still name a local save directory and should be treated
/// as local metadata rather than as telemetry-safe text. The save directory
/// itself is never altered.
pub fn recorded_label(custom: Option<&str>, directory: &str) -> String {
    if let Some(label) = custom.map(str::trim).filter(|label| safe_label(label)) {
        return label.to_owned();
    }
    if safe_label(directory) {
        return directory.to_owned();
    }
    FALLBACK_LABEL.to_owned()
}

/// Control and directional formatting characters are presentation hazards.
fn presentation_hazard(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{061c}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
        )
}

/// A display label is bounded, trimmed and refused when it contains a common
/// path, drive, credential or `host:port` marker. The marker check is a
/// conservative heuristic, not a general sanitizer; opaque tokens and bare host
/// names without a recognized marker cannot be distinguished from labels.
fn safe_label(value: &str) -> bool {
    valid_label(value, MAX_LABEL_CHARS) && value.trim() == value && !path_or_endpoint_marker(value)
}

/// Recorded version and loader are optional display text. A present value is
/// bounded and may not carry presentation hazards or a recognized path,
/// credential or endpoint marker. `None` records an explicit unknown.
fn safe_recorded_value(value: &str) -> bool {
    (1..=MAX_RECORDED_VALUE_CHARS).contains(&value.chars().count())
        && value.trim() == value
        && !value.chars().any(presentation_hazard)
        && !path_or_endpoint_marker(value)
}

/// Whether display text contains a common path, drive, credential or
/// `host:port` marker. Common fullwidth ASCII forms and the listed compatibility
/// colon and at characters are folded for this check only; the stored text is
/// unchanged. Tokens are split on non-alphanumeric characters except `.`, `:`
/// and `@`, then stripped of boundary punctuation, so wrapped endpoints are
/// still checked and a numeric clock time such as "Kickoff 8:30" or "20:30:15"
/// is not mistaken for an endpoint. This is a bounded refusal heuristic, not a
/// general sanitizer: a bare host name, opaque token, account identifier or
/// other sensitive free text without a recognized marker can pass.
fn path_or_endpoint_marker(value: &str) -> bool {
    let normalized = normalized_marker_token(value);
    let value = normalized.as_deref().unwrap_or(value);
    value.starts_with('~')
        || value.contains('/')
        || value.contains('\\')
        || value.split(marker_delimiter).any(|token| {
            let token = token.trim_matches(wrapping_punctuation);
            !token.is_empty()
                && (looks_like_drive(token)
                    || looks_like_credential(token)
                    || looks_like_endpoint(token))
        })
}

/// Fold common fullwidth ASCII forms and the listed compatibility colon and at
/// characters for marker checks only. This is not Unicode normalization and the
/// stored value is never changed.
fn normalized_marker_token(value: &str) -> Option<String> {
    if !value
        .chars()
        .any(|character| marker_compatibility(character).is_some())
    {
        return None;
    }
    Some(
        value
            .chars()
            .map(|character| marker_compatibility(character).unwrap_or(character))
            .collect(),
    )
}

fn marker_compatibility(character: char) -> Option<char> {
    match character {
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(character as u32 - 0xfee0),
        '\u{02d0}' | '\u{02f8}' | '\u{05c3}' | '\u{2236}' | '\u{a789}' | '\u{fe13}'
        | '\u{fe55}' => Some(':'),
        '\u{fe6b}' => Some('@'),
        _ => None,
    }
}

/// Characters that separate display-text tokens for marker checks. Anything
/// that is not alphanumeric separates, except `.`, `:` and `@`, which can join a
/// host, drive or account token. This is a heuristic split, not a grammar.
fn marker_delimiter(character: char) -> bool {
    !character.is_alphanumeric() && !matches!(character, '.' | ':' | '@')
}

/// Boundary punctuation stripped from a token before marker checks. Colon is
/// excluded so a drive prefix such as `C:` stays visible; endpoint checks trim
/// a trailing colon themselves.
fn wrapping_punctuation(character: char) -> bool {
    !character.is_alphanumeric() && character != ':'
}

fn looks_like_drive(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn looks_like_credential(token: &str) -> bool {
    token
        .split_once('@')
        .is_some_and(|(account, host)| !account.is_empty() && !host.is_empty())
}

/// Whether one token is `host:port`. A trailing colon is punctuation, so it is
/// dropped before the split. A token made only of colon-separated digits is a
/// clock time or other numeric text, not a server endpoint.
fn looks_like_endpoint(token: &str) -> bool {
    let token = token.trim_end_matches(':');
    if numeric_clock_time(token) {
        return false;
    }
    token.rsplit_once(':').is_some_and(|(host, port)| {
        !host.is_empty()
            && !host.bytes().all(|byte| byte.is_ascii_digit())
            && !port.is_empty()
            && port.len() <= 5
            && port.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// A clock time has two or three all-numeric parts of one or two digits each,
/// as in `8:30` or `20:30:15`.
fn numeric_clock_time(token: &str) -> bool {
    let mut parts = 0;
    for part in token.split(':') {
        parts += 1;
        if part.is_empty() || part.len() > 2 || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
    }
    (2..=3).contains(&parts)
}

/// Private identity is one exact directory-entry name, not a path. It may be
/// unsafe to display, but it may not escape into a parent or a second
/// component. The shape check is conservative; it does not claim platform
/// portability.
fn valid_private_directory(directory: &str) -> bool {
    valid_path_component(directory) && directory != "." && directory != ".."
}

/// One bounded relative path with `/` separators and conservative components.
fn valid_relative_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_RELATIVE_PATH_BYTES
        && !path.starts_with('/')
        && path.split('/').all(valid_path_component)
}

/// One conservative path component. Separators, drive or stream prefixes, dot
/// segments, trailing dots or spaces and reserved device names are refused
/// because they alias another path. That list is not a portability guarantee
/// and does not cover every platform alias. Control and directional characters
/// are private content identity rather than display text, so they are retained
/// instead of refused; a display projection never exposes them.
fn valid_path_component(component: &str) -> bool {
    (1..=MAX_PATH_COMPONENT_CHARS).contains(&component.chars().count())
        && !component.ends_with('.')
        && !component.ends_with(' ')
        && !component
            .chars()
            .any(|character| matches!(character, '/' | '\\' | ':' | '\0'))
        && !reserved_device_name(component)
}

/// A collision key for one relative path: Unicode default lowercasing, with only
/// the listed Latin precomposed characters decomposed so their NFC and NFD
/// spellings compare equal. This is deliberately partial: it is not Unicode
/// normalization and does not make a name portable. The exact stored path is
/// never changed.
fn comparison_path(path: &str) -> String {
    let mut key = String::with_capacity(path.len());
    for (index, component) in path.split('/').enumerate() {
        if index > 0 {
            key.push('/');
        }
        for lower in component.to_lowercase().chars() {
            if let Some(decomposed) = latin_decomposition(lower) {
                key.push_str(decomposed);
            } else {
                key.push(lower);
            }
        }
    }
    key
}

/// Whether two sorted paths spell a shared directory comparison two ways.
///
/// Comparison keys and exact paths are walked together. When the comparison
/// components differ the paths no longer share that directory, so the check
/// stops. When the comparison components match but the exact components differ,
/// one directory was spelled two ways and both keys are refused.
///
/// This check is only opportunistic: validation calls it for adjacent sorted
/// entries, so it can spot a shared ancestor spelling mismatch there, but it is
/// not a full-file directory-spelling audit. Exact-key duplicates and
/// file-versus-directory prefix safety are the verified invariants.
fn shared_directory_spelling_differs(
    left_key: &str,
    left_path: &str,
    right_key: &str,
    right_path: &str,
) -> bool {
    let mut left_key = left_key.split('/');
    let mut left_path = left_path.split('/');
    let mut right_key = right_key.split('/');
    let mut right_path = right_path.split('/');
    loop {
        match (
            left_key.next(),
            left_path.next(),
            right_key.next(),
            right_path.next(),
        ) {
            (Some(left_key), Some(left_path), Some(right_key), Some(right_path)) => {
                if left_key != right_key {
                    return false;
                }
                if left_path != right_path {
                    return true;
                }
            }
            _ => return false,
        }
    }
}

/// Canonical two-part decompositions for lowercase Latin-1 Supplement and Latin
/// Extended-A characters. This is a bounded alias table, not Unicode
/// normalization; unlisted characters already compare by scalar value.
fn latin_decomposition(character: char) -> Option<&'static str> {
    Some(match character {
        '\u{e0}' => "a\u{300}",
        '\u{e1}' => "a\u{301}",
        '\u{e2}' => "a\u{302}",
        '\u{e3}' => "a\u{303}",
        '\u{e4}' => "a\u{308}",
        '\u{e5}' => "a\u{30a}",
        '\u{e7}' => "c\u{327}",
        '\u{e8}' => "e\u{300}",
        '\u{e9}' => "e\u{301}",
        '\u{ea}' => "e\u{302}",
        '\u{eb}' => "e\u{308}",
        '\u{ec}' => "i\u{300}",
        '\u{ed}' => "i\u{301}",
        '\u{ee}' => "i\u{302}",
        '\u{ef}' => "i\u{308}",
        '\u{f1}' => "n\u{303}",
        '\u{f2}' => "o\u{300}",
        '\u{f3}' => "o\u{301}",
        '\u{f4}' => "o\u{302}",
        '\u{f5}' => "o\u{303}",
        '\u{f6}' => "o\u{308}",
        '\u{f9}' => "u\u{300}",
        '\u{fa}' => "u\u{301}",
        '\u{fb}' => "u\u{302}",
        '\u{fc}' => "u\u{308}",
        '\u{fd}' => "y\u{301}",
        '\u{ff}' => "y\u{308}",
        '\u{101}' => "a\u{304}",
        '\u{103}' => "a\u{306}",
        '\u{105}' => "a\u{328}",
        '\u{107}' => "c\u{301}",
        '\u{109}' => "c\u{302}",
        '\u{10b}' => "c\u{307}",
        '\u{10d}' => "c\u{30c}",
        '\u{10f}' => "d\u{30c}",
        '\u{113}' => "e\u{304}",
        '\u{115}' => "e\u{306}",
        '\u{117}' => "e\u{307}",
        '\u{119}' => "e\u{328}",
        '\u{11b}' => "e\u{30c}",
        '\u{11d}' => "g\u{302}",
        '\u{11f}' => "g\u{306}",
        '\u{121}' => "g\u{307}",
        '\u{123}' => "g\u{327}",
        '\u{125}' => "h\u{302}",
        '\u{129}' => "i\u{303}",
        '\u{12b}' => "i\u{304}",
        '\u{12d}' => "i\u{306}",
        '\u{12f}' => "i\u{328}",
        '\u{135}' => "j\u{302}",
        '\u{137}' => "k\u{327}",
        '\u{13a}' => "l\u{301}",
        '\u{13c}' => "l\u{327}",
        '\u{13e}' => "l\u{30c}",
        '\u{144}' => "n\u{301}",
        '\u{146}' => "n\u{327}",
        '\u{148}' => "n\u{30c}",
        '\u{14d}' => "o\u{304}",
        '\u{14f}' => "o\u{306}",
        '\u{151}' => "o\u{30b}",
        '\u{155}' => "r\u{301}",
        '\u{157}' => "r\u{327}",
        '\u{159}' => "r\u{30c}",
        '\u{15b}' => "s\u{301}",
        '\u{15d}' => "s\u{302}",
        '\u{15f}' => "s\u{327}",
        '\u{161}' => "s\u{30c}",
        '\u{163}' => "t\u{327}",
        '\u{165}' => "t\u{30c}",
        '\u{169}' => "u\u{303}",
        '\u{16b}' => "u\u{304}",
        '\u{16d}' => "u\u{306}",
        '\u{16f}' => "u\u{30a}",
        '\u{171}' => "u\u{30b}",
        '\u{173}' => "u\u{328}",
        '\u{175}' => "w\u{302}",
        '\u{177}' => "y\u{302}",
        '\u{17a}' => "z\u{301}",
        '\u{17c}' => "z\u{307}",
        '\u{17e}' => "z\u{30c}",
        _ => return None,
    })
}

fn reserved_device_name(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|number| number.len() == 1 && number.as_bytes()[0].is_ascii_digit())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn instance() -> Uuid {
        Uuid::parse_str("0f5b1b3c-9d2e-4a6f-8c71-2b4d5e6f7081").unwrap()
    }

    fn synthetic() -> BackupManifest {
        let files = vec![
            BackupFile {
                path: "level.dat".into(),
                bytes: 7,
                sha256: "0".repeat(SHA256_HEX_CHARS),
            },
            BackupFile {
                path: "region/r.0.0.mca".into(),
                bytes: 11,
                sha256: "a".repeat(SHA256_HEX_CHARS),
            },
        ];
        BackupManifest {
            version: MANIFEST_VERSION,
            world: WorldId::new(instance(), "Survival"),
            label: "Survival".into(),
            profile_version: Some("1.21.1".into()),
            loader: Some("Fabric 0.16.10".into()),
            created_ms: 1_765_000_000_000,
            file_count: files.len(),
            total_bytes: 18,
            files,
        }
    }

    fn value() -> Value {
        serde_json::to_value(synthetic()).unwrap()
    }

    fn parse(value: &Value) -> Result<BackupManifest, ManifestError> {
        BackupManifest::parse(&serde_json::to_vec(value).unwrap())
    }

    fn parse_text(text: &str) -> Result<BackupManifest, ManifestError> {
        BackupManifest::parse(text.as_bytes())
    }

    #[test]
    fn round_trips_bounded_bytes_with_exact_private_fields() {
        let manifest = synthetic();
        let bytes = serde_json::to_vec(&manifest).unwrap();
        assert!(bytes.len() < MAX_MANIFEST_BYTES);
        let parsed = BackupManifest::parse(&bytes).unwrap();
        assert_eq!(parsed, manifest);

        let json: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["version"], MANIFEST_VERSION);
        assert_eq!(json["world"]["instance"], instance().to_string());
        assert_eq!(json["world"]["directory"], "Survival");
        assert_eq!(json["label"], "Survival");
        assert_eq!(json["profileVersion"], "1.21.1");
        assert_eq!(json["loader"], "Fabric 0.16.10");
        assert_eq!(json["fileCount"], 2);
        assert_eq!(json["totalBytes"], 18);
        assert_eq!(json["files"][1]["path"], "region/r.0.0.mca");
    }

    #[test]
    fn refuses_bytes_beyond_the_bound_or_without_one_manifest_object() {
        assert_eq!(
            BackupManifest::parse(&vec![b' '; MAX_MANIFEST_BYTES + 1]).unwrap_err(),
            ManifestError::TooLarge
        );
        for bytes in [&b""[..], b"[]", b"not one manifest"] {
            assert_eq!(
                BackupManifest::parse(bytes).unwrap_err(),
                ManifestError::Malformed
            );
        }
        let mut unknown = value();
        unknown["extra"] = json!(true);
        assert_eq!(parse(&unknown).unwrap_err(), ManifestError::Malformed);
    }

    #[test]
    fn refuses_positional_arrays_for_the_manifest_and_named_records() {
        // `serde` can build a struct from a positional JSON array, so a
        // nonempty array in field order would otherwise pass the type check.
        let positional = json!([
            MANIFEST_VERSION,
            {"instance": instance().to_string(), "directory": "Survival"},
            "Survival",
            "1.21.1",
            "Fabric 0.16.10",
            1_765_000_000_000u64,
            2,
            18,
            [
                {"path": "level.dat", "bytes": 7, "sha256": "0".repeat(SHA256_HEX_CHARS)},
                {"path": "region/r.0.0.mca", "bytes": 11, "sha256": "a".repeat(SHA256_HEX_CHARS)}
            ]
        ]);
        assert_eq!(parse(&positional).unwrap_err(), ManifestError::Malformed);

        let mut world = value();
        world["world"] = json!([instance().to_string(), "Survival"]);
        assert_eq!(parse(&world).unwrap_err(), ManifestError::Malformed);

        let mut file = value();
        file["files"][0] = json!(["level.dat", 7, "0".repeat(SHA256_HEX_CHARS)]);
        assert_eq!(parse(&file).unwrap_err(), ManifestError::Malformed);

        let mut files_object = value();
        files_object["files"] = json!({"0": value()["files"][0].clone()});
        assert_eq!(parse(&files_object).unwrap_err(), ManifestError::Malformed);
    }

    #[test]
    fn refuses_duplicate_fields_in_each_named_record() {
        // A `serde_json::Value` would silently keep only the last duplicate, so
        // these cases must be parsed from raw bytes to exercise the typed
        // visitor's duplicate-field rejection.
        let text = serde_json::to_string(&value()).unwrap();
        let instance = instance().to_string();

        let duplicate_manifest = text.replacen("\"version\":1", "\"version\":1,\"version\":1", 1);
        assert_ne!(duplicate_manifest, text);
        assert_eq!(
            parse_text(&duplicate_manifest).unwrap_err(),
            ManifestError::Malformed
        );

        let duplicate_world = text.replacen(
            &format!("\"instance\":\"{instance}\""),
            &format!("\"instance\":\"{instance}\",\"instance\":\"{instance}\""),
            1,
        );
        assert_ne!(duplicate_world, text);
        assert_eq!(
            parse_text(&duplicate_world).unwrap_err(),
            ManifestError::Malformed
        );

        let duplicate_file = text.replacen(
            "\"path\":\"level.dat\"",
            "\"path\":\"level.dat\",\"path\":\"level.dat\"",
            1,
        );
        assert_ne!(duplicate_file, text);
        assert_eq!(
            parse_text(&duplicate_file).unwrap_err(),
            ManifestError::Malformed
        );
    }

    #[test]
    fn refuses_unsupported_versions_and_inconsistent_counts() {
        let mut version = value();
        version["version"] = json!(2);
        assert_eq!(
            parse(&version).unwrap_err(),
            ManifestError::UnsupportedVersion
        );

        let mut count = value();
        count["fileCount"] = json!(3);
        assert_eq!(parse(&count).unwrap_err(), ManifestError::FileCountMismatch);

        let mut total = value();
        total["totalBytes"] = json!(19);
        assert_eq!(
            parse(&total).unwrap_err(),
            ManifestError::TotalBytesMismatch
        );
    }

    #[test]
    fn refuses_a_missing_or_non_exact_world_identity() {
        let mut nil = value();
        nil["world"]["instance"] = json!(Uuid::nil().to_string());
        assert_eq!(
            parse(&nil).unwrap_err(),
            ManifestError::InvalidWorldIdentity
        );
        for directory in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "..\\..\\evil",
            "C:\\Users\\me\\Secret Save",
            "CON",
            "name.",
            "name ",
            "a\u{0}b",
        ] {
            let mut candidate = value();
            candidate["world"]["directory"] = json!(directory);
            assert_eq!(
                parse(&candidate).unwrap_err(),
                ManifestError::InvalidWorldIdentity,
                "{directory:?}"
            );
        }
    }

    #[test]
    fn refuses_a_v4_uuid_with_a_non_rfc_variant() {
        for instance in [
            // Version nibble 4, but NCS variant (high nibble 0).
            "0f5b1b3c-9d2e-4a6f-0c71-2b4d5e6f7081",
            // Version nibble 4, but Microsoft variant (high nibble c).
            "0f5b1b3c-9d2e-4a6f-c071-2b4d5e6f7081",
        ] {
            let mut candidate = value();
            candidate["world"]["instance"] = json!(instance);
            assert_eq!(
                parse(&candidate).unwrap_err(),
                ManifestError::InvalidWorldIdentity,
                "{instance}"
            );
        }

        // A v1 RFC 4122 UUID still fails the version check.
        let mut version = value();
        version["world"]["instance"] = json!("0f5b1b3c-9d2e-1a6f-8c71-2b4d5e6f7081");
        assert_eq!(
            parse(&version).unwrap_err(),
            ManifestError::InvalidWorldIdentity
        );
    }

    #[test]
    fn refuses_unsafe_labels_and_recorded_display_values() {
        for label in [
            "",
            " ",
            "C:\\Users\\me",
            "/home/me",
            "／home/me",
            "C: save",
            "«C:»",
            "Ｃ：",
            "user@example.org",
            "play.example.org:25565",
            "minecraft:25565",
            "~save",
            "bad\u{202e}label",
            &"a".repeat(MAX_LABEL_CHARS + 1),
        ] {
            let mut candidate = value();
            candidate["label"] = json!(label);
            assert_eq!(
                parse(&candidate).unwrap_err(),
                ManifestError::UnsafeLabel,
                "{label:?}"
            );
        }
        for (field, recorded) in [
            ("profileVersion", " 1.21.1"),
            ("loader", "Fabric\nLoader"),
            ("loader", ""),
            ("profileVersion", "play.example.org:25565"),
            ("loader", "user@example.org"),
            ("loader", "~user"),
        ] {
            let mut candidate = value();
            candidate[field] = json!(recorded);
            assert_eq!(
                parse(&candidate).unwrap_err(),
                ManifestError::UnsafeRecordedValue,
                "{field} {recorded:?}"
            );
        }
    }

    #[test]
    fn keeps_ordinary_punctuation_and_numeric_clock_times() {
        for label in [
            "Raid @ 8pm",
            "Season: 2",
            "Kickoff 8:30",
            "Kickoff 8:30.",
            "(Kickoff 8:30)",
            "Raid at 20:30:15.",
            "Kickoff 8：30",
            "“Kickoff 8:30”",
            "Kickoff 8:30…",
            "8:30、9:00",
            "Before raid",
        ] {
            let mut candidate = value();
            candidate["label"] = json!(label);
            let parsed = parse(&candidate).unwrap();
            assert_eq!(parsed.label, label);
            assert_eq!(recorded_label(Some(label), "Survival"), label);
        }

        let mut candidate = value();
        candidate["loader"] = json!("Quilt 0.20: stable");
        parse(&candidate).unwrap();
    }

    #[test]
    fn refuses_endpoints_and_credentials_wrapped_in_punctuation_or_unicode() {
        for label in [
            "play.example.org:25565.",
            "(play.example.org:25565)",
            "Join play.example.org:25565,",
            "<play.example.org:25565>",
            "play.example.org:25565!",
            "play.example.org:25565:",
            "“play.example.org:25565”",
            "«play.example.org:25565»",
            "（play.example.org:25565）",
            "play.example.org:25565。",
            "play.example.org:25565…",
            "play.example.org：25565",
            "play.example.org：２５５６５",
            "user@example.org,",
            "\"user@example.org\"",
            "user@example.org、next",
            "user＠example.org",
        ] {
            let mut candidate = value();
            candidate["label"] = json!(label);
            assert_eq!(
                parse(&candidate).unwrap_err(),
                ManifestError::UnsafeLabel,
                "{label:?}"
            );
            assert_eq!(
                recorded_label(Some(label), "C:\\Users\\me"),
                FALLBACK_LABEL,
                "{label:?}"
            );
        }
    }

    #[test]
    fn folds_only_the_listed_latin_aliases() {
        assert_eq!(
            comparison_path("region/caf\u{e9}.dat"),
            comparison_path("region/cafe\u{301}.dat")
        );
        // Unicode default lowercasing applies before the listed decomposition.
        assert_eq!(
            comparison_path("region/CAF\u{C9}.dat"),
            comparison_path("region/cafe\u{301}.dat")
        );
        assert_ne!(
            comparison_path("region/\u{439}.dat"),
            comparison_path("region/\u{438}\u{306}.dat")
        );
        // Documented nonfolded alias: outside the listed Latin decomposition table.
        assert_ne!(
            comparison_path("region/\u{1e01}.dat"),
            comparison_path("region/a\u{325}.dat")
        );
    }

    #[test]
    fn refuses_relative_paths_that_are_absolute_aliases_or_escape() {
        for path in [
            "",
            "/level.dat",
            "../level.dat",
            "region/../level.dat",
            "region//r.0.0.mca",
            "region/",
            "region\\r.0.0.mca",
            "C:/level.dat",
            "region/r.0.0.mca:stream",
            "CON",
            "region/nul.dat",
            "level.dat.",
            "level.dat ",
            "region/a\u{0}b.dat",
        ] {
            let mut candidate = value();
            candidate["files"][0]["path"] = json!(path);
            assert_eq!(
                parse(&candidate).unwrap_err(),
                ManifestError::InvalidRelativePath,
                "{path:?}"
            );
        }
        // The total path bound is byte-based, so five maximal components exceed
        // it even though every component is individually valid.
        let long = std::iter::repeat_n("a".repeat(250), 5)
            .collect::<Vec<_>>()
            .join("/");
        assert!(long.len() > MAX_RELATIVE_PATH_BYTES);
        let mut candidate = value();
        candidate["files"][0]["path"] = json!(long);
        assert_eq!(
            parse(&candidate).unwrap_err(),
            ManifestError::InvalidRelativePath
        );
    }

    #[test]
    fn retains_display_unsafe_private_relative_paths() {
        for path in [
            "region/\u{202e}evil.dat",
            "region/\u{1}control.dat",
            "region/ leading.dat",
        ] {
            let mut candidate = value();
            candidate["files"][0]["path"] = json!(path);
            let parsed = parse(&candidate).unwrap();
            assert_eq!(parsed.files[0].path, path);
            let public = serde_json::to_string(&parsed.summary()).unwrap();
            assert!(!public.contains("evil.dat"));
            assert!(!public.contains("control.dat"));
            assert!(!public.contains("leading.dat"));
        }
    }

    #[test]
    fn refuses_duplicate_paths_including_case_aliases() {
        for duplicate in ["level.dat", "LEVEL.DAT"] {
            let mut manifest = synthetic();
            manifest.files.push(BackupFile {
                path: duplicate.into(),
                bytes: 1,
                sha256: "b".repeat(SHA256_HEX_CHARS),
            });
            manifest.file_count = manifest.files.len();
            manifest.total_bytes += 1;
            assert_eq!(
                manifest.validate().unwrap_err(),
                ManifestError::DuplicatePath,
                "{duplicate}"
            );
        }
    }

    fn paths_manifest(paths: &[&str]) -> BackupManifest {
        let mut manifest = synthetic();
        manifest.files = paths
            .iter()
            .map(|path| BackupFile {
                path: (*path).into(),
                bytes: 0,
                sha256: "a".repeat(SHA256_HEX_CHARS),
            })
            .collect();
        manifest.file_count = manifest.files.len();
        manifest.total_bytes = 0;
        manifest
    }

    #[test]
    fn refuses_file_parent_and_path_spelling_collisions() {
        for paths in [
            &["a", "a/b"][..],
            &["a/b", "a"][..],
            &["A", "a/b"][..],
            &["a/b", "A"][..],
            &["a/b", "a/b/c"][..],
            &["a/b/c", "a/b"][..],
            &["A/x", "a/y"][..],
            &["a/x", "A/y"][..],
            &["a/b/x", "a/B/y", "a/c/z"][..],
            &["a", "A"][..],
            &["caf\u{e9}", "cafe\u{301}"][..],
        ] {
            let mut manifest = paths_manifest(paths);
            assert_eq!(
                manifest.validate().unwrap_err(),
                ManifestError::DuplicatePath,
                "{paths:?}"
            );
        }

        // The same directory spelling is a shared parent, not a collision.
        let mut shared = paths_manifest(&["A/x", "A/y"]);
        shared.validate().unwrap();
        let mut deep = paths_manifest(&["a/b/x", "a/b/y", "a/c/z"]);
        deep.validate().unwrap();
    }

    #[test]
    fn detects_deep_duplicate_and_parent_collisions() {
        let deep = std::iter::repeat_n("d", 400).collect::<Vec<_>>().join("/");
        assert!(deep.len() <= MAX_RELATIVE_PATH_BYTES);
        let mut duplicate = paths_manifest(&[deep.as_str(), deep.as_str()]);
        assert_eq!(
            duplicate.validate().unwrap_err(),
            ManifestError::DuplicatePath
        );

        let parent = std::iter::repeat_n("d", 200).collect::<Vec<_>>().join("/");
        let child = format!("{parent}/nested");
        let mut collision = paths_manifest(&[parent.as_str(), child.as_str()]);
        assert_eq!(
            collision.validate().unwrap_err(),
            ManifestError::DuplicatePath
        );
    }

    #[test]
    fn refuses_an_encoded_manifest_beyond_the_bound() {
        let quoted = "\"".repeat(250);
        let mut manifest = synthetic();
        manifest.files = (0..MAX_BACKUP_FILES)
            .map(|index| BackupFile {
                path: format!("{index:04}/{quoted}/{quoted}/{quoted}/{quoted}"),
                bytes: 0,
                sha256: "a".repeat(SHA256_HEX_CHARS),
            })
            .collect();
        manifest.file_count = manifest.files.len();
        manifest.total_bytes = 0;
        assert_eq!(manifest.validate().unwrap_err(), ManifestError::TooLarge);
    }

    #[test]
    fn refuses_count_file_and_total_byte_bounds() {
        let mut many = synthetic();
        many.files = (0..=MAX_BACKUP_FILES)
            .map(|index| BackupFile {
                path: format!("file{index}.dat"),
                bytes: 0,
                sha256: "a".repeat(SHA256_HEX_CHARS),
            })
            .collect();
        many.file_count = many.files.len();
        many.total_bytes = 0;
        assert_eq!(many.validate().unwrap_err(), ManifestError::TooManyFiles);
        let encoded = serde_json::to_vec(&many).unwrap();
        assert_eq!(
            BackupManifest::parse(&encoded).unwrap_err(),
            ManifestError::TooManyFiles
        );

        let mut oversized = synthetic();
        oversized.files[0].bytes = MAX_BACKUP_FILE_BYTES + 1;
        oversized.total_bytes = MAX_BACKUP_FILE_BYTES + 1 + 11;
        assert_eq!(
            oversized.validate().unwrap_err(),
            ManifestError::InvalidFileSize
        );

        let mut too_many_bytes = synthetic();
        too_many_bytes.files = (0..9)
            .map(|index| BackupFile {
                path: format!("file{index}.dat"),
                bytes: MAX_BACKUP_FILE_BYTES,
                sha256: "a".repeat(SHA256_HEX_CHARS),
            })
            .collect();
        too_many_bytes.file_count = too_many_bytes.files.len();
        too_many_bytes.total_bytes = MAX_BACKUP_FILE_BYTES * 9;
        assert_eq!(
            too_many_bytes.validate().unwrap_err(),
            ManifestError::TotalBytesTooLarge
        );
    }

    #[test]
    fn requires_sha256_digests_and_lowercases_them() {
        let mut invalid = synthetic();
        invalid.files[0].sha256 = "g".repeat(SHA256_HEX_CHARS);
        assert_eq!(
            invalid.validate().unwrap_err(),
            ManifestError::InvalidDigest
        );

        let mut short = synthetic();
        short.files[0].sha256 = "a".repeat(SHA256_HEX_CHARS - 1);
        assert_eq!(short.validate().unwrap_err(), ManifestError::InvalidDigest);

        let mut uppercase = synthetic();
        uppercase.files[0].sha256 = "A".repeat(SHA256_HEX_CHARS);
        uppercase.files[1].sha256 = "B".repeat(SHA256_HEX_CHARS);
        uppercase.validate().unwrap();
        assert_eq!(uppercase.files[0].sha256, "a".repeat(SHA256_HEX_CHARS));
        assert_eq!(uppercase.files[1].sha256, "b".repeat(SHA256_HEX_CHARS));
    }

    #[test]
    fn picks_a_safe_recorded_label_without_touching_the_directory() {
        assert_eq!(recorded_label(None, "Survival"), "Survival");
        assert_eq!(
            recorded_label(Some(" Before raid "), "Survival"),
            "Before raid"
        );
        assert_eq!(recorded_label(Some(""), "Survival"), "Survival");
        assert_eq!(
            recorded_label(Some("C:\\Users\\me"), "Survival"),
            "Survival"
        );
        assert_eq!(
            recorded_label(None, "C:\\Users\\me\\Secret Save"),
            FALLBACK_LABEL
        );
        assert_eq!(
            recorded_label(Some("user@example.org"), "C:\\Users\\me"),
            FALLBACK_LABEL
        );
    }

    #[test]
    fn keeps_an_unsafe_private_identity_but_never_projects_it() {
        let directory = "Secret\u{202e}Save";
        let mut manifest = synthetic();
        manifest.world = WorldId::new(manifest.world.instance, directory);
        manifest.label = recorded_label(None, directory);
        manifest.files[0].path = "hidden/secret file.dat".into();
        manifest.validate().unwrap();

        let reparsed = BackupManifest::parse(&serde_json::to_vec(&manifest).unwrap()).unwrap();
        assert_eq!(reparsed.world.directory, directory);
        assert_eq!(reparsed.label, FALLBACK_LABEL);

        let public = serde_json::to_string(&reparsed.summary()).unwrap();
        assert!(public.contains("\"label\":\"World backup\""));
        assert!(public.contains(&instance().to_string()));
        assert!(!public.contains("Secret"));
        assert!(!public.contains('\u{202e}'));
        assert!(!public.contains("secret file.dat"));
        assert!(!public.contains("region/r.0.0.mca"));
        assert!(!public.contains(&"a".repeat(SHA256_HEX_CHARS)));
        assert!(!public.contains("directory"));
    }

    #[test]
    fn debug_output_redacts_private_identity_and_content() {
        let directory = "Secret\u{202e}Save";
        let digest = "b".repeat(SHA256_HEX_CHARS);
        let mut manifest = synthetic();
        manifest.world = WorldId::new(manifest.world.instance, directory);
        // A hand-built record can bypass `validate`; debug output still redacts.
        manifest.label = "C:\\Users\\me".into();
        manifest.profile_version = Some("play.example.org:25565".into());
        manifest.loader = Some("user@example.org".into());
        manifest.files[0].path = "hidden/secret file.dat".into();
        manifest.files[0].sha256 = digest.clone();

        let debug = format!("{manifest:?}");
        assert!(!debug.contains(directory));
        assert!(!debug.contains("C:\\Users\\me"));
        assert!(!debug.contains("play.example.org:25565"));
        assert!(!debug.contains("user@example.org"));
        assert!(!debug.contains("secret file.dat"));
        assert!(!debug.contains(&digest));
        assert!(debug.contains("<private>"));

        let file_debug = format!("{:?}", manifest.files[0]);
        assert!(!file_debug.contains("secret file.dat"));
        assert!(!file_debug.contains(&digest));
    }

    #[test]
    fn summary_replaces_an_unsafe_hand_built_label() {
        let mut manifest = synthetic();
        manifest.label = "C:\\Users\\me".into();
        let summary = manifest.summary();
        assert_eq!(summary.label, FALLBACK_LABEL);
        assert_eq!(summary.instance, instance());
        assert_eq!(summary.created_ms, 1_765_000_000_000);
        assert_eq!(summary.file_count, 2);
        assert_eq!(summary.total_bytes, 18);
    }

    #[test]
    fn summary_keeps_local_metadata_and_a_directory_derived_label() {
        let directory = "Family World";
        let mut manifest = synthetic();
        manifest.world = WorldId::new(manifest.world.instance, directory);
        manifest.label = recorded_label(None, directory);
        manifest.validate().unwrap();

        // The label is safe to render because it is the directory name; the
        // summary still carries that local name, the instance UUID and the exact
        // creation time, so it must stay a local display projection.
        let summary = manifest.summary();
        assert_eq!(summary.label, directory);
        assert_eq!(summary.instance, instance());
        assert_eq!(summary.created_ms, 1_765_000_000_000);
    }

    #[test]
    fn summary_omits_unsafe_hand_built_recorded_values() {
        let mut manifest = synthetic();
        manifest.profile_version = Some("play.example.org:25565".into());
        manifest.loader = Some("user@example.org".into());
        // A hand-built record can bypass `validate`; projection still redacts.
        let summary = manifest.summary();
        assert!(summary.profile_version.is_none());
        assert!(summary.loader.is_none());

        let summary = synthetic().summary();
        assert_eq!(summary.profile_version.as_deref(), Some("1.21.1"));
        assert_eq!(summary.loader.as_deref(), Some("Fabric 0.16.10"));

        let mut unknown = synthetic();
        unknown.profile_version = None;
        unknown.loader = None;
        unknown.validate().unwrap();
        let summary = unknown.summary();
        assert!(summary.profile_version.is_none());
        assert!(summary.loader.is_none());
    }
}
