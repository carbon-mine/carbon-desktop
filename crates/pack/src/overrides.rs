//! Provenance receipt for the overrides extracted from an imported pack.
//!
//! `pack.sha256` records only the digest of the source archive. It cannot say
//! which files in `instances-v1/<id>/game` came from the pack and which the
//! player created afterwards. `pack.overrides.json` is the missing seam: a
//! bounded, sorted receipt listing every extracted override with its normalized
//! game-relative path, the winning layer, its size and its SHA-256.
//!
//! Export may treat only receipt-tracked files as pack content. An instance
//! without a receipt is refused with [`ReceiptError::LegacyInstance`]; its
//! provenance is never guessed at from paths.

use carbon_compat::is_safe_path_component;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fmt,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
};

use crate::{check_game_path, MAX_ENTRIES, MAX_UNPACKED};

/// The receipt file name, stored beside `pack.sha256` in the instance root.
pub const OVERRIDES_RECEIPT: &str = "pack.overrides.json";
/// The only receipt format this launcher reads or writes.
pub const RECEIPT_FORMAT: u32 = 1;
/// Upper bound on the receipt file itself.
pub const MAX_OVERRIDE_RECEIPT: u64 = 512 * 1024;

const SOURCE_RECEIPT: &str = "pack.sha256";
const MAX_PATH: usize = 240;

/// An exact lowercase SHA-256 file digest.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Sha256Digest(String);

impl Sha256Digest {
    /// Parse exactly 64 hexadecimal digits; the stored form is lowercase.
    pub fn parse(value: &str) -> Option<Self> {
        (value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .then(|| Self(value.to_ascii_lowercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Sha256Digest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl TryFrom<String> for Sha256Digest {
    type Error = ReceiptError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value).ok_or(ReceiptError::Malformed)
    }
}

impl From<Sha256Digest> for String {
    fn from(value: Sha256Digest) -> Self {
        value.0
    }
}

/// Why an override receipt could not be used.
///
/// Messages are user-facing and never contain a local path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReceiptError {
    LegacyInstance,
    MissingSourceReceipt,
    Unreadable,
    TooLarge,
    Malformed,
    UnsupportedFormat,
    UnsafePath,
    DuplicatePath,
    TooManyEntries,
    TooLargeUnpacked,
    SourceMismatch,
}

impl fmt::Display for ReceiptError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::LegacyInstance => {
                "This instance has no pack override receipt, so its files cannot be treated as pack content."
            }
            Self::MissingSourceReceipt => "This instance has no readable pack receipt.",
            Self::Unreadable => "Could not read the pack override receipt.",
            Self::TooLarge => "The pack override receipt exceeds the supported size.",
            Self::Malformed => "The pack override receipt is malformed.",
            Self::UnsupportedFormat => "The pack override receipt uses an unsupported format.",
            Self::UnsafePath => "The pack override receipt contains an unsupported path.",
            Self::DuplicatePath => "The pack override receipt contains duplicate paths.",
            Self::TooManyEntries => "The pack override receipt lists too many files.",
            Self::TooLargeUnpacked => {
                "The pack override receipt exceeds the unpacked size limit."
            }
            Self::SourceMismatch => "The pack override receipt does not belong to this pack.",
        })
    }
}

impl std::error::Error for ReceiptError {}

/// The archive directory an override was imported from.
///
/// A `client-overrides` entry shadows a common `overrides` entry with the same
/// path; the receipt records only the winning copy.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub enum OverrideLayer {
    #[serde(rename = "overrides")]
    Common,
    #[serde(rename = "client-overrides")]
    Client,
}

/// One extracted override, relative to `game/`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct OverrideEntry {
    /// Normalized path relative to `game/`.
    pub path: String,
    /// The layer whose copy was extracted.
    pub layer: OverrideLayer,
    pub size: u64,
    pub sha256: Sha256Digest,
}

/// The bound and validated provenance of one imported pack.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct OverrideReceipt {
    pub format: u32,
    /// The source archive digest, equal to `pack.sha256`.
    pub source_sha256: Sha256Digest,
    pub entries: Vec<OverrideEntry>,
}

impl OverrideReceipt {
    /// Refuse a receipt that cannot be read as pack provenance.
    pub fn validate(&self) -> Result<(), ReceiptError> {
        if self.format != RECEIPT_FORMAT {
            return Err(ReceiptError::UnsupportedFormat);
        }
        if self.entries.len() > MAX_ENTRIES {
            return Err(ReceiptError::TooManyEntries);
        }
        let mut seen = BTreeSet::new();
        let mut unpacked = 0u64;
        for entry in &self.entries {
            if !valid_override_path(&entry.path) {
                return Err(ReceiptError::UnsafePath);
            }
            if !seen.insert(entry.path.to_ascii_lowercase()) {
                return Err(ReceiptError::DuplicatePath);
            }
            if entry.size > MAX_UNPACKED {
                return Err(ReceiptError::TooLargeUnpacked);
            }
            unpacked = unpacked
                .checked_add(entry.size)
                .ok_or(ReceiptError::TooLargeUnpacked)?;
            if unpacked > MAX_UNPACKED {
                return Err(ReceiptError::TooLargeUnpacked);
            }
        }
        Ok(())
    }
}

// Only game-owned content directories may appear, every component must be a
// safe ASCII leaf, and the path must stay relative to `game/`.
fn valid_override_path(path: &str) -> bool {
    path.len() <= MAX_PATH
        && path.is_ascii()
        && path.split('/').all(is_safe_path_component)
        && check_game_path(path).is_ok()
}

pub(crate) fn open_regular(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "not a regular file",
            ));
        }
    }
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok(file)
}

/// Write the receipt for a staged import.
///
/// The caller writes it after the accepted overrides are extracted and before
/// the stage is published, so a failed write fails the whole import.
pub(crate) fn write_receipt(stage: &Path, receipt: &OverrideReceipt) -> Result<(), String> {
    let mut receipt = receipt.clone();
    receipt.entries.sort_by_key(|entry| entry.path.clone());
    receipt.validate().map_err(|error| error.to_string())?;
    let bytes = serde_json::to_vec(&receipt)
        .map_err(|_| "Could not record the imported pack overrides.")?;
    if bytes.len() as u64 > MAX_OVERRIDE_RECEIPT {
        return Err("The imported pack has too many overrides to record.".into());
    }
    let mut file = File::create_new(stage.join(OVERRIDES_RECEIPT))
        .map_err(|_| "Could not record the imported pack overrides.")?;
    file.write_all(&bytes)
        .and_then(|_| file.sync_all())
        .map_err(|_| "Could not record the imported pack overrides.".to_owned())
}

/// Read and validate the receipt of a published instance directory.
///
/// An instance without a receipt is refused with
/// [`ReceiptError::LegacyInstance`] rather than having its provenance guessed.
pub fn read_receipt(instance: &Path) -> Result<OverrideReceipt, ReceiptError> {
    let path = instance.join(OVERRIDES_RECEIPT);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_file() && meta.len() <= MAX_OVERRIDE_RECEIPT => {}
        Ok(meta) if meta.file_type().is_file() => return Err(ReceiptError::TooLarge),
        Ok(_) => return Err(ReceiptError::Unreadable),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(ReceiptError::LegacyInstance)
        }
        Err(_) => return Err(ReceiptError::Unreadable),
    }
    let file = open_regular(&path).map_err(|_| ReceiptError::Unreadable)?;
    let mut data = Vec::new();
    file.take(MAX_OVERRIDE_RECEIPT + 1)
        .read_to_end(&mut data)
        .map_err(|_| ReceiptError::Unreadable)?;
    if data.len() as u64 > MAX_OVERRIDE_RECEIPT {
        return Err(ReceiptError::TooLarge);
    }
    let receipt: OverrideReceipt =
        serde_json::from_slice(&data).map_err(|_| ReceiptError::Malformed)?;
    receipt.validate()?;
    if read_source_sha256(instance)? != receipt.source_sha256 {
        return Err(ReceiptError::SourceMismatch);
    }
    Ok(receipt)
}

fn read_source_sha256(instance: &Path) -> Result<Sha256Digest, ReceiptError> {
    let file = open_regular(&instance.join(SOURCE_RECEIPT))
        .map_err(|_| ReceiptError::MissingSourceReceipt)?;
    let mut text = String::new();
    file.take(MAX_OVERRIDE_RECEIPT)
        .read_to_string(&mut text)
        .map_err(|_| ReceiptError::MissingSourceReceipt)?;
    Sha256Digest::parse(text.trim()).ok_or(ReceiptError::MissingSourceReceipt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{import_reviewed, review_file};
    use sha2::{Digest, Sha256};
    use std::io::{Cursor, Write};
    use zip::{write::SimpleFileOptions, ZipWriter};

    const SAMPLE: &str = include_str!("../../../fixtures/pack-index.json");

    fn sha256_hex(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    fn pack(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(crate::INDEX, SimpleFileOptions::default())
            .unwrap();
        zip.write_all(SAMPLE.as_bytes()).unwrap();
        for (name, bytes) in entries {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn imported(temp: &tempfile::TempDir, entries: &[(&str, &[u8])]) -> std::path::PathBuf {
        let root = temp.path().join("library");
        let source = temp.path().join("fixture.mrpack");
        std::fs::write(&source, pack(entries)).unwrap();
        let review = review_file(&source).unwrap();
        let profile = import_reviewed(&root, &source, &review.sha256, review.import_id).unwrap();
        root.join("instances-v1").join(profile.id.to_string())
    }

    fn walk(dir: &Path, prefix: &str, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            if entry.file_type().unwrap().is_dir() {
                walk(&entry.path(), &path, found);
            } else {
                found.push(path);
            }
        }
    }

    fn entry(path: &str, layer: &str, size: u64, sha256: &str) -> serde_json::Value {
        serde_json::json!({ "path": path, "layer": layer, "size": size, "sha256": sha256 })
    }

    fn receipt_json(format: u32, source: &str, entries: &[serde_json::Value]) -> String {
        serde_json::json!({ "format": format, "sourceSha256": source, "entries": entries })
            .to_string()
    }

    #[test]
    fn import_records_exactly_the_extracted_overrides() {
        let temp = tempfile::tempdir().unwrap();
        let instance = imported(
            &temp,
            &[
                ("overrides/config/forest.txt", b"shared"),
                ("overrides/mods/example.txt", b"bundled"),
                ("client-overrides/config/client.txt", b"client"),
                ("server-overrides/config/private.txt", b"server"),
            ],
        );
        let receipt = read_receipt(&instance).unwrap();
        assert_eq!(receipt.format, RECEIPT_FORMAT);
        assert_eq!(
            receipt.source_sha256.as_str(),
            std::fs::read_to_string(instance.join("pack.sha256"))
                .unwrap()
                .trim()
        );
        assert_eq!(
            receipt
                .entries
                .iter()
                .map(|entry| (entry.path.as_str(), entry.layer, entry.size))
                .collect::<Vec<_>>(),
            vec![
                ("config/client.txt", OverrideLayer::Client, 6),
                ("config/forest.txt", OverrideLayer::Common, 6),
                ("mods/example.txt", OverrideLayer::Common, 7),
            ]
        );
        assert_eq!(
            receipt.entries[0].sha256,
            Sha256Digest::parse(&sha256_hex(b"client")).unwrap()
        );
        let raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(instance.join(OVERRIDES_RECEIPT)).unwrap())
                .unwrap();
        assert_eq!(raw["format"], 1);
        assert_eq!(raw["sourceSha256"], receipt.source_sha256.as_str());
        assert_eq!(
            raw["entries"]
                .as_array()
                .unwrap()
                .iter()
                .map(|entry| entry["layer"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["client-overrides", "overrides", "overrides"]
        );
        let mut found = Vec::new();
        walk(&instance.join("game"), "", &mut found);
        found.sort();
        assert_eq!(
            found,
            receipt
                .entries
                .iter()
                .map(|entry| entry.path.clone())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn client_overrides_shadow_common_and_record_the_winning_layer() {
        let temp = tempfile::tempdir().unwrap();
        let instance = imported(
            &temp,
            &[
                ("overrides/config/profile.txt", b"shared"),
                ("client-overrides/config/profile.txt", b"client"),
            ],
        );
        let receipt = read_receipt(&instance).unwrap();
        assert_eq!(receipt.entries.len(), 1);
        assert_eq!(receipt.entries[0].layer, OverrideLayer::Client);
        assert_eq!(
            receipt.entries[0].sha256,
            Sha256Digest::parse(&sha256_hex(b"client")).unwrap()
        );
        assert_eq!(
            std::fs::read(instance.join("game/config/profile.txt")).unwrap(),
            b"client"
        );
    }

    #[test]
    fn instances_without_a_receipt_are_refused_as_legacy() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::write(
            root.join("pack.sha256"),
            format!("{}\n", sha256_hex(b"source")),
        )
        .unwrap();
        assert_eq!(read_receipt(root), Err(ReceiptError::LegacyInstance));
        let empty = temp.path().join("empty");
        std::fs::create_dir(&empty).unwrap();
        assert_eq!(read_receipt(&empty), Err(ReceiptError::LegacyInstance));
    }

    #[test]
    fn malformed_receipts_are_refused() {
        let temp = tempfile::tempdir().unwrap();
        let instance = imported(&temp, &[("overrides/config/forest.txt", b"shared")]);
        let good = read_receipt(&instance).unwrap();
        let source = good.source_sha256.as_str().to_owned();
        let sha = good.entries[0].sha256.as_str().to_owned();
        let ok = entry("config/forest.txt", "overrides", 6, &sha);
        let full = receipt_json(1, &source, std::slice::from_ref(&ok));
        let cases = [
            ("not a receipt".to_owned(), ReceiptError::Malformed),
            (
                full.chars().take(full.chars().count() / 2).collect(),
                ReceiptError::Malformed,
            ),
            (
                receipt_json(2, &source, std::slice::from_ref(&ok)),
                ReceiptError::UnsupportedFormat,
            ),
            (
                receipt_json(
                    1,
                    &source,
                    &[
                        ok.clone(),
                        entry("config/FOREST.txt", "client-overrides", 6, &sha),
                    ],
                ),
                ReceiptError::DuplicatePath,
            ),
            (
                receipt_json(1, &source, &[ok.clone(), ok.clone()]),
                ReceiptError::DuplicatePath,
            ),
            (
                receipt_json(1, &source, &[entry("../config/x", "overrides", 0, &sha)]),
                ReceiptError::UnsafePath,
            ),
            (
                receipt_json(
                    1,
                    &source,
                    &[entry("saves/level.dat", "overrides", 0, &sha)],
                ),
                ReceiptError::UnsafePath,
            ),
            (
                receipt_json(1, &source, &[entry("config/CON.txt", "overrides", 0, &sha)]),
                ReceiptError::UnsafePath,
            ),
            (
                receipt_json(1, &source, &[entry("config/", "overrides", 0, &sha)]),
                ReceiptError::UnsafePath,
            ),
            (
                receipt_json(1, &source, &[entry("config/forest.txt", "server", 6, &sha)]),
                ReceiptError::Malformed,
            ),
            (
                receipt_json(
                    1,
                    &source,
                    &[entry(
                        "config/forest.txt",
                        "overrides",
                        MAX_UNPACKED + 1,
                        &sha,
                    )],
                ),
                ReceiptError::TooLargeUnpacked,
            ),
            (
                receipt_json(1, &"0".repeat(64), std::slice::from_ref(&ok)),
                ReceiptError::SourceMismatch,
            ),
            (
                r#"{"format": 1, "sourceSha256": "abcd"}"#.to_owned(),
                ReceiptError::Malformed,
            ),
        ];
        for (body, expected) in cases {
            std::fs::write(instance.join(OVERRIDES_RECEIPT), body).unwrap();
            assert_eq!(read_receipt(&instance), Err(expected));
        }
        std::fs::write(
            instance.join(OVERRIDES_RECEIPT),
            vec![b' '; MAX_OVERRIDE_RECEIPT as usize + 1],
        )
        .unwrap();
        assert_eq!(read_receipt(&instance), Err(ReceiptError::TooLarge));
        std::fs::remove_file(instance.join("pack.sha256")).unwrap();
        std::fs::write(
            instance.join(OVERRIDES_RECEIPT),
            receipt_json(1, &source, &[ok]),
        )
        .unwrap();
        assert_eq!(
            read_receipt(&instance),
            Err(ReceiptError::MissingSourceReceipt)
        );
    }

    #[test]
    fn receipts_round_trip_through_disk() {
        let temp = tempfile::tempdir().unwrap();
        let instance = temp.path().join("instance");
        std::fs::create_dir(&instance).unwrap();
        let source = Sha256Digest::parse(&sha256_hex(b"source")).unwrap();
        std::fs::write(instance.join("pack.sha256"), format!("{source}\n")).unwrap();
        let receipt = OverrideReceipt {
            format: RECEIPT_FORMAT,
            source_sha256: source,
            entries: vec![
                OverrideEntry {
                    path: "config/a.txt".into(),
                    layer: OverrideLayer::Common,
                    size: 3,
                    sha256: Sha256Digest::parse(&sha256_hex(b"abc")).unwrap(),
                },
                OverrideEntry {
                    path: "mods/b.jar".into(),
                    layer: OverrideLayer::Client,
                    size: 0,
                    sha256: Sha256Digest::parse(&sha256_hex(b"")).unwrap(),
                },
            ],
        };
        write_receipt(&instance, &receipt).unwrap();
        assert_eq!(read_receipt(&instance).unwrap(), receipt);
        assert!(write_receipt(&instance, &receipt).is_err());
    }
}
