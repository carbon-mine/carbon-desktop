//! Bounded offline parsing and read-only preview of a CurseForge manifest.
//!
//! `parse_manifest` validates the local manifest document. `preview_archive`
//! additionally inspects a supplied ZIP under the shared archive bounds and
//! path rules. Neither performs filesystem or profile writes, provider requests,
//! download resolution or loader installation, and every listed file remains
//! an unresolved requirement. Nothing here can acquire, verify or install
//! content.
//!
//! The loader policy is deliberately narrow: only exact Fabric, Quilt, Forge
//! and NeoForge provider ids are accepted. A valid CurseForge manifest naming
//! another loader is outside this offline parser's supported scope and is
//! refused explicitly rather than guessed.

use super::{
    archive_entry_name, check_game_path, label, open_archive, read_archive, register_path,
    valid_path, MAX_ENTRIES, MAX_INDEX, MAX_UNPACKED,
};
use carbon_compat::{GameVersion, LoaderSpec};
use carbon_profiles::VanillaVersion;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fmt,
    io::Read,
    path::Path,
};

/// The only CurseForge manifest type this offline boundary accepts.
pub const MANIFEST_TYPE: &str = "minecraftModpack";
/// The only CurseForge manifest schema version this offline boundary accepts.
pub const MANIFEST_VERSION: u64 = 1;
/// Carbon's positive upper bound for both `projectID` and `fileID`.
///
/// This is a parser bound, not a CurseForge schema limit. A larger identifier
/// is refused as outside this parser's supported scope rather than clamped,
/// and every accepted value fits the `u32` result fields.
pub const MAX_PROVIDER_ID: u64 = i32::MAX as u64;
/// The format default when the manifest does not declare an overrides leaf.
pub const DEFAULT_OVERRIDES: &str = "overrides";
/// The manifest document must be at the archive root under this exact name.
pub const MANIFEST: &str = "manifest.json";

/// One manifest `files` entry. It remains unresolved because the offline
/// manifest carries no verified digest, download URL or distribution decision.
///
/// A manifest may list multiple distinct files for one project. Each pair is
/// retained independently; no entry implies that a file is installed, is
/// installable, or grants installation authority for the project.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnresolvedRequirement {
    pub project_id: u32,
    pub file_id: u32,
    pub required: bool,
}

/// The only resolution state this offline parser can report.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResolutionState {
    /// No listed file has a verified digest, approved download decision or
    /// installed copy. An empty requirement list still has this state: it
    /// means the manifest listed no files, not that installation was verified.
    Unresolved,
}

/// The validated offline manifest context plus unresolved file requirements.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CurseForgeManifest {
    /// The manifest name after the same trimming applied to profile names.
    pub name: String,
    /// The validated manifest version exactly as declared.
    pub version: String,
    pub game_version: VanillaVersion,
    pub loader: LoaderSpec,
    pub overrides: String,
    pub requirements: Vec<UnresolvedRequirement>,
    /// Explicitly unresolved even when `requirements` is empty.
    pub resolution: ResolutionState,
}

/// A read-only preview of one local CurseForge manifest archive.
///
/// The preview parses the root `manifest.json` and counts declared override
/// files that passed the shared archive path and size checks. It never
/// extracts content, writes a profile, resolves provider files or downloads
/// anything.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArchivePreview {
    /// The validated manifest, including its explicit unresolved state.
    pub manifest: CurseForgeManifest,
    /// Files under the manifest's declared overrides leaf, not yet copied.
    pub override_files: usize,
}

/// A typed refusal for an input that the offline manifest boundary will not
/// accept. No variant implies resolution, download or installation authority.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ManifestError {
    /// The manifest document exceeds the shared metadata size ceiling.
    OversizedInput,
    /// The document is not valid JSON or omits/mistypes a required field.
    InvalidJson,
    /// `manifestType` is not `minecraftModpack`.
    WrongManifestType,
    /// `manifestVersion` is not the supported schema version.
    UnsupportedManifestVersion,
    /// The pack name is not profile-compatible or the pack version is not a
    /// bounded label.
    InvalidLabel,
    /// The Minecraft version value is not an exact identity.
    InvalidGameVersion,
    /// The Minecraft version is outside the supported Carbon catalogue.
    UnsupportedGameVersion,
    /// No loader component was declared.
    MissingLoader,
    /// More than one loader component was declared.
    MultipleLoaders,
    /// The loader component is outside this parser's narrow supported loader
    /// scope. A valid CurseForge manifest may name another loader; this refusal
    /// states unsupported scope rather than calling the manifest malformed.
    UnsupportedLoader,
    /// The overrides value is not a single safe archive leaf.
    InvalidOverrides,
    /// The manifest lists more files than the shared entry ceiling.
    TooManyFiles,
    /// A `projectID` is not a positive bounded integer.
    InvalidProjectId,
    /// A `fileID` is not a positive bounded integer.
    InvalidFileId,
    /// A `required` value is not a JSON boolean.
    InvalidRequiredIntent,
    /// The manifest repeats the exact same `(projectID, fileID)` pair.
    DuplicateRequirement,
}

impl fmt::Display for ManifestError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::OversizedInput => "CurseForge manifest exceeds the 256 KiB metadata limit",
            Self::InvalidJson => "CurseForge manifest is not a valid typed manifest",
            Self::WrongManifestType => "CurseForge manifest type must be minecraftModpack",
            Self::UnsupportedManifestVersion => "CurseForge manifest version is not supported",
            Self::InvalidLabel => {
                "CurseForge pack name is not profile-compatible or pack version is not bounded"
            }
            Self::InvalidGameVersion => "CurseForge Minecraft version is not an exact identity",
            Self::UnsupportedGameVersion => {
                "CurseForge Minecraft version is outside this launcher's supported catalogue"
            }
            Self::MissingLoader => "CurseForge manifest does not declare a loader component",
            Self::MultipleLoaders => "CurseForge manifest declares more than one loader component",
            Self::UnsupportedLoader => {
                "CurseForge manifest loader is outside Carbon's supported loader scope"
            }
            Self::InvalidOverrides => {
                "CurseForge overrides must be one safe single-component directory name"
            }
            Self::TooManyFiles => "CurseForge manifest lists too many files",
            Self::InvalidProjectId => "CurseForge projectID is not a positive bounded integer",
            Self::InvalidFileId => "CurseForge fileID is not a positive bounded integer",
            Self::InvalidRequiredIntent => "CurseForge required value must be a boolean",
            Self::DuplicateRequirement => {
                "CurseForge manifest lists the same project and file pair more than once"
            }
        })
    }
}

impl Error for ManifestError {}

/// A typed refusal for a CurseForge archive that the read-only preview will
/// not accept. No variant implies extraction, resolution or installation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArchiveError {
    /// The local file could not be opened under the shared read discipline.
    Unreadable,
    /// The ZIP directory is malformed, oversized, contains duplicate or
    /// overlapping entries, or an entry could not be opened for reading.
    InvalidArchive,
    /// An entry path, encoding, mode, encryption flag or case alias is unsafe.
    UnsafeEntry,
    /// No root `manifest.json` file entry was found. An entry that exists but
    /// cannot be opened is never reported this way.
    MissingManifest,
    /// The manifest entry exceeds the shared metadata size ceiling.
    OversizedManifest,
    /// A declared override path is outside the allowed game-content scope.
    InvalidOverridePath,
    /// Declared override sizes exceed the shared unpacked-size ceiling.
    OversizedOverrides,
    /// The root manifest document was refused by the offline parser.
    Manifest(ManifestError),
}

impl fmt::Display for ArchiveError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::Unreadable => "The CurseForge archive could not be read safely",
            Self::InvalidArchive => "The CurseForge archive has an invalid ZIP directory",
            Self::UnsafeEntry => "The CurseForge archive contains an unsafe entry",
            Self::MissingManifest => "The CurseForge archive has no root manifest.json",
            Self::OversizedManifest => "The CurseForge manifest exceeds the 256 KiB metadata limit",
            Self::InvalidOverridePath => {
                "The CurseForge archive contains an unsupported override path"
            }
            Self::OversizedOverrides => "The CurseForge overrides exceed the 64 MiB unpacked limit",
            Self::Manifest(error) => return error.fmt(formatter),
        };
        formatter.write_str(message)
    }
}

impl Error for ArchiveError {}

impl From<ManifestError> for ArchiveError {
    fn from(error: ManifestError) -> Self {
        Self::Manifest(error)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawHeader {
    manifest_type: String,
    manifest_version: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawManifest {
    name: String,
    version: String,
    minecraft: RawMinecraft,
    files: Vec<RawFile>,
    #[serde(default)]
    overrides: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawMinecraft {
    version: String,
    #[serde(default)]
    mod_loaders: Vec<RawLoader>,
}

#[derive(Deserialize)]
struct RawLoader {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawFile {
    #[serde(rename = "projectID")]
    project_id: serde_json::Value,
    #[serde(rename = "fileID")]
    file_id: serde_json::Value,
    required: serde_json::Value,
}

/// Parse a local CurseForge manifest document without touching archives,
/// profiles, the game directory or any provider.
///
/// The returned requirements are always unresolved. Callers must not treat a
/// successful parse as permission to download or install anything.
pub fn parse_manifest(data: &[u8]) -> Result<CurseForgeManifest, ManifestError> {
    if data.len() as u64 > MAX_INDEX {
        return Err(ManifestError::OversizedInput);
    }
    let header: RawHeader = serde_json::from_slice(data).map_err(|_| ManifestError::InvalidJson)?;
    if header.manifest_type != MANIFEST_TYPE {
        return Err(ManifestError::WrongManifestType);
    }
    if header.manifest_version != MANIFEST_VERSION {
        return Err(ManifestError::UnsupportedManifestVersion);
    }
    let raw: RawManifest = serde_json::from_slice(data).map_err(|_| ManifestError::InvalidJson)?;
    let name = pack_name(&raw.name).ok_or(ManifestError::InvalidLabel)?;
    if !label(&raw.version) {
        return Err(ManifestError::InvalidLabel);
    }
    let game_version = GameVersion::parse(&raw.minecraft.version)
        .map_err(|_| ManifestError::InvalidGameVersion)?;
    let game_version = VanillaVersion::ALL
        .into_iter()
        .find(|version| version.id() == game_version.as_str())
        .ok_or(ManifestError::UnsupportedGameVersion)?;
    let loader = match raw.minecraft.mod_loaders.as_slice() {
        [] => return Err(ManifestError::MissingLoader),
        [loader] => loader,
        _ => return Err(ManifestError::MultipleLoaders),
    };
    let (family, version) = loader
        .id
        .split_once('-')
        .ok_or(ManifestError::UnsupportedLoader)?;
    let loader =
        LoaderSpec::from_provider(family, version).map_err(|_| ManifestError::UnsupportedLoader)?;
    let overrides = raw
        .overrides
        .as_deref()
        .unwrap_or(DEFAULT_OVERRIDES)
        .to_owned();
    if !valid_overrides_leaf(&overrides) {
        return Err(ManifestError::InvalidOverrides);
    }
    if raw.files.len() > MAX_ENTRIES {
        return Err(ManifestError::TooManyFiles);
    }
    let mut seen = BTreeSet::new();
    let mut requirements = Vec::with_capacity(raw.files.len());
    for file in &raw.files {
        let project_id = bounded_id(&file.project_id).ok_or(ManifestError::InvalidProjectId)?;
        let file_id = bounded_id(&file.file_id).ok_or(ManifestError::InvalidFileId)?;
        if !seen.insert((project_id, file_id)) {
            return Err(ManifestError::DuplicateRequirement);
        }
        requirements.push(UnresolvedRequirement {
            project_id,
            file_id,
            required: file
                .required
                .as_bool()
                .ok_or(ManifestError::InvalidRequiredIntent)?,
        });
    }
    Ok(CurseForgeManifest {
        name: name.to_owned(),
        version: raw.version,
        game_version,
        loader,
        overrides,
        requirements,
        resolution: ResolutionState::Unresolved,
    })
}

/// Preview a supplied CurseForge archive without writing or extracting.
///
/// The archive must carry `manifest.json` at its root; a nested manifest or a
/// Modrinth index is refused. The ZIP directory, entry names, declared
/// overrides and the manifest document all pass the same bounds and path
/// checks used by the existing pack path. An encrypted manifest is refused as an
/// unsafe entry rather than mistaken for a missing one, and only a genuinely
/// absent root entry is reported as `MissingManifest`. The result keeps every
/// listed file unresolved.
pub fn preview_archive(data: &[u8]) -> Result<ArchivePreview, ArchiveError> {
    let mut zip = open_archive(data).map_err(|_| ArchiveError::InvalidArchive)?;
    // Resolve the root manifest through the raw central-directory metadata, the
    // same way the Modrinth loop inspects entries. Opening by name would fail on
    // an encrypted entry before its flag could be classified, collapsing that
    // refusal into `MissingManifest`.
    let manifest_index = zip
        .index_for_name(MANIFEST)
        .ok_or(ArchiveError::MissingManifest)?;
    let manifest_size = {
        let entry = zip
            .by_index_raw(manifest_index)
            .map_err(|_| ArchiveError::InvalidArchive)?;
        archive_entry_name(&entry).map_err(|_| ArchiveError::UnsafeEntry)?;
        if !entry.is_file() {
            return Err(ArchiveError::MissingManifest);
        }
        entry.size()
    };
    if manifest_size > MAX_INDEX {
        return Err(ArchiveError::OversizedManifest);
    }
    let mut manifest_data = Vec::new();
    zip.by_index(manifest_index)
        .map_err(|_| ArchiveError::InvalidArchive)?
        .take(MAX_INDEX + 1)
        .read_to_end(&mut manifest_data)
        .map_err(|_| ArchiveError::InvalidArchive)?;
    if manifest_data.len() as u64 > MAX_INDEX {
        return Err(ArchiveError::OversizedManifest);
    }
    let manifest = parse_manifest(&manifest_data)?;
    let overrides_prefix = format!("{}/", manifest.overrides);
    let mut names = BTreeSet::new();
    let mut overrides = BTreeMap::new();
    let mut override_files = 0;
    let mut expanded = 0u64;
    for index in 0..zip.len() {
        let entry = zip
            .by_index_raw(index)
            .map_err(|_| ArchiveError::InvalidArchive)?;
        let name = archive_entry_name(&entry).map_err(|_| ArchiveError::UnsafeEntry)?;
        if !names.insert(name.to_ascii_lowercase()) {
            return Err(ArchiveError::UnsafeEntry);
        }
        if !entry.is_file() {
            continue;
        }
        let Some(path) = name.strip_prefix(&overrides_prefix) else {
            continue;
        };
        check_game_path(path).map_err(|_| ArchiveError::InvalidOverridePath)?;
        register_path(&mut overrides, path).map_err(|_| ArchiveError::InvalidOverridePath)?;
        expanded = expanded
            .checked_add(entry.size())
            .ok_or(ArchiveError::OversizedOverrides)?;
        if expanded > MAX_UNPACKED {
            return Err(ArchiveError::OversizedOverrides);
        }
        override_files += 1;
    }
    Ok(ArchivePreview {
        manifest,
        override_files,
    })
}

/// Preview a local CurseForge archive using the shared regular-file and
/// bounded-read discipline. Only `.zip` inputs are accepted.
pub fn preview_file(path: &Path) -> Result<ArchivePreview, ArchiveError> {
    let data = read_archive(path, "zip", "archive").map_err(|_| ArchiveError::Unreadable)?;
    preview_archive(&data)
}

/// Mirror profile-name handling: reject control and directional formatting
/// characters before trimming, then require 1 to 80 Unicode scalar values.
/// The trimmed value is what callers must persist.
fn pack_name(name: &str) -> Option<&str> {
    if name.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\u{061c}'
                    | '\u{200e}'
                    | '\u{200f}'
                    | '\u{2028}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}'
            )
    }) {
        return None;
    }
    let name = name.trim();
    (1..=80).contains(&name.chars().count()).then_some(name)
}

/// Reuse the shared archive path validator, then require exactly one leaf.
fn valid_overrides_leaf(name: &str) -> bool {
    valid_path(name) && !name.contains('/')
}

fn bounded_id(value: &serde_json::Value) -> Option<u32> {
    value
        .as_u64()
        .filter(|id| (1..=MAX_PROVIDER_ID).contains(id))
        .and_then(|id| u32::try_from(id).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_compat::LoaderFamily;
    use std::io::{Cursor, Write};
    use zip::{write::SimpleFileOptions, ZipWriter};

    const SAMPLE: &str = include_str!("../../../fixtures/curseforge-manifest.json");

    fn archive(manifest: &str, extra: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(MANIFEST, SimpleFileOptions::default())
            .unwrap();
        zip.write_all(manifest.as_bytes()).unwrap();
        for (name, bytes) in extra {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn sample() -> serde_json::Value {
        serde_json::from_str(SAMPLE).unwrap()
    }

    fn parse(value: &serde_json::Value) -> Result<CurseForgeManifest, ManifestError> {
        parse_manifest(value.to_string().as_bytes())
    }

    #[test]
    fn valid_manifest_returns_only_typed_unresolved_requirements() {
        let manifest = parse_manifest(SAMPLE.as_bytes()).unwrap();
        assert_eq!(manifest.name, "Synthetic Carbon CurseForge Fixture");
        assert_eq!(manifest.version, "1.0.0");
        assert_eq!(manifest.game_version, VanillaVersion::Release1_21_1);
        assert_eq!(manifest.loader.family(), LoaderFamily::Fabric);
        assert_eq!(manifest.loader.version().as_str(), "0.16.10");
        assert_eq!(manifest.overrides, DEFAULT_OVERRIDES);
        assert_eq!(manifest.resolution, ResolutionState::Unresolved);
        assert_eq!(
            manifest.requirements,
            vec![
                UnresolvedRequirement {
                    project_id: 1001,
                    file_id: 2002,
                    required: true,
                },
                UnresolvedRequirement {
                    project_id: 3003,
                    file_id: 4004,
                    required: false,
                },
            ]
        );
    }

    #[test]
    fn pack_title_is_trimmed_and_bounded_by_unicode_scalars() {
        let mut value = sample();
        let longest = "𝄞".repeat(80);
        value["name"] = format!("  {longest}  ").into();
        let manifest = parse(&value).unwrap();
        assert_eq!(manifest.name, longest);
        assert_eq!(manifest.name.chars().count(), 80);

        value["name"] = "𝄞".repeat(81).into();
        assert_eq!(parse(&value), Err(ManifestError::InvalidLabel));

        value["name"] = "  ".into();
        assert_eq!(parse(&value), Err(ManifestError::InvalidLabel));

        value["name"] = " name\u{202e} ".into();
        assert_eq!(parse(&value), Err(ManifestError::InvalidLabel));
    }

    #[test]
    fn an_empty_file_list_remains_explicitly_unresolved() {
        let mut value = sample();
        value["files"] = serde_json::json!([]);
        let manifest = parse(&value).unwrap();
        assert!(manifest.requirements.is_empty());
        assert_eq!(manifest.resolution, ResolutionState::Unresolved);
    }

    #[test]
    fn duplicate_pairs_are_refused_but_distinct_files_for_one_project_are_retained() {
        let mut value = sample();
        value["files"] = serde_json::json!([
            { "projectID": 1001, "fileID": 2002, "required": true },
            { "projectID": 1001, "fileID": 2002, "required": false },
        ]);
        assert_eq!(parse(&value), Err(ManifestError::DuplicateRequirement));

        value["files"] = serde_json::json!([
            { "projectID": 1001, "fileID": 2002, "required": true },
            { "projectID": 1001, "fileID": 2003, "required": false },
        ]);
        let manifest = parse(&value).unwrap();
        assert_eq!(manifest.requirements.len(), 2);
        assert!(manifest
            .requirements
            .iter()
            .all(|requirement| requirement.project_id == 1001));
        assert_eq!(manifest.resolution, ResolutionState::Unresolved);
    }

    #[test]
    fn provider_identifier_ceiling_is_an_inclusive_carbon_parser_bound() {
        let mut value = sample();
        value["files"] = serde_json::json!([
            { "projectID": MAX_PROVIDER_ID, "fileID": MAX_PROVIDER_ID, "required": true },
        ]);
        let manifest = parse(&value).unwrap();
        let boundary = u32::try_from(MAX_PROVIDER_ID).unwrap();
        assert_eq!(manifest.requirements[0].project_id, boundary);
        assert_eq!(manifest.requirements[0].file_id, boundary);
    }

    #[test]
    fn a_declared_overrides_leaf_is_validated_and_preserved() {
        let mut value = sample();
        value["overrides"] = "client-overrides".into();
        assert_eq!(parse(&value).unwrap().overrides, "client-overrides");
        value.as_object_mut().unwrap().remove("overrides");
        assert_eq!(parse(&value).unwrap().overrides, DEFAULT_OVERRIDES);
    }

    #[test]
    fn wrong_manifest_type_version_or_game_is_a_typed_refusal() {
        let mut value = sample();
        value["manifestType"] = "minecraftWorld".into();
        assert_eq!(parse(&value), Err(ManifestError::WrongManifestType));

        let mut value = sample();
        value["manifestVersion"] = 2.into();
        assert_eq!(
            parse(&value),
            Err(ManifestError::UnsupportedManifestVersion)
        );

        let mut value = sample();
        value["minecraft"]["version"] = "1.20.2".into();
        assert_eq!(parse(&value), Err(ManifestError::UnsupportedGameVersion));

        let mut value = sample();
        value["minecraft"]["version"] = " 1.21.1".into();
        assert_eq!(parse(&value), Err(ManifestError::InvalidGameVersion));
    }

    #[test]
    fn wrong_manifest_type_envelope_without_payload_is_refused() {
        let value = serde_json::json!({
            "manifestType": "minecraftWorld",
            "manifestVersion": 1,
        });
        assert_eq!(parse(&value), Err(ManifestError::WrongManifestType));
    }

    #[test]
    fn future_manifest_version_envelope_without_payload_is_refused() {
        let value = serde_json::json!({
            "manifestType": "minecraftModpack",
            "manifestVersion": 2,
        });
        assert_eq!(
            parse(&value),
            Err(ManifestError::UnsupportedManifestVersion)
        );
    }

    #[test]
    fn missing_unknown_or_multiple_loaders_are_typed_refusals() {
        let mut value = sample();
        value["minecraft"]["modLoaders"] = serde_json::json!([]);
        assert_eq!(parse(&value), Err(ManifestError::MissingLoader));

        let mut value = sample();
        value["minecraft"]["modLoaders"] = serde_json::json!([
            { "id": "fabric-0.16.10", "primary": true },
            { "id": "forge-47.2.0", "primary": false },
        ]);
        assert_eq!(parse(&value), Err(ManifestError::MultipleLoaders));

        for id in ["liteloader-1", "fabric", "fabric- 0.16.10"] {
            let mut value = sample();
            value["minecraft"]["modLoaders"] = serde_json::json!([{ "id": id }]);
            assert_eq!(parse(&value), Err(ManifestError::UnsupportedLoader), "{id}");
        }
        assert_eq!(
            ManifestError::UnsupportedLoader.to_string(),
            "CurseForge manifest loader is outside Carbon's supported loader scope"
        );
    }

    #[test]
    fn unsafe_overrides_leaves_are_refused() {
        for overrides in [
            "",
            "..",
            "../outside",
            "/absolute",
            "a/b",
            "con",
            "overrides.",
            "overrides ",
            "x\\y",
        ] {
            let mut value = sample();
            value["overrides"] = overrides.into();
            assert_eq!(
                parse(&value),
                Err(ManifestError::InvalidOverrides),
                "{overrides:?}"
            );
        }
    }

    #[test]
    fn identifiers_and_required_intent_are_typed_and_bounded() {
        for project_id in [
            serde_json::json!(0),
            serde_json::json!(-1),
            serde_json::json!("1001"),
            serde_json::json!("https://example.invalid/mod"),
            serde_json::json!(MAX_PROVIDER_ID + 1),
        ] {
            let mut value = sample();
            value["files"][0]["projectID"] = project_id.clone();
            assert_eq!(
                parse(&value),
                Err(ManifestError::InvalidProjectId),
                "{project_id}"
            );
        }
        for file_id in [
            serde_json::json!(0),
            serde_json::json!(-1),
            serde_json::json!("2002"),
            serde_json::json!("mods/file.jar"),
            serde_json::json!(MAX_PROVIDER_ID + 1),
        ] {
            let mut value = sample();
            value["files"][0]["fileID"] = file_id.clone();
            assert_eq!(
                parse(&value),
                Err(ManifestError::InvalidFileId),
                "{file_id}"
            );
        }
        for required in [
            serde_json::json!("true"),
            serde_json::json!(1),
            serde_json::json!(null),
        ] {
            let mut value = sample();
            value["files"][0]["required"] = required.clone();
            assert_eq!(
                parse(&value),
                Err(ManifestError::InvalidRequiredIntent),
                "{required}"
            );
        }
    }

    #[test]
    fn input_and_file_count_are_bounded_before_requirements_are_trusted() {
        assert_eq!(
            parse_manifest(&vec![b' '; MAX_INDEX as usize + 1]),
            Err(ManifestError::OversizedInput)
        );
        let mut value = sample();
        let entry = value["files"][0].clone();
        value["files"] = serde_json::Value::Array(vec![entry; MAX_ENTRIES + 1]);
        assert_eq!(parse(&value), Err(ManifestError::TooManyFiles));
    }

    #[test]
    fn malformed_documents_are_typed_refusals() {
        for data in [
            b"not json".as_slice(),
            b"{}".as_slice(),
            br#"{"manifestType":"minecraftModpack"}"#.as_slice(),
        ] {
            assert_eq!(
                parse_manifest(data),
                Err(ManifestError::InvalidJson),
                "{data:?}"
            );
        }
    }

    #[test]
    fn archive_preview_keeps_requirements_unresolved_and_counts_only_allowed_overrides() {
        let preview = preview_archive(&archive(
            SAMPLE,
            &[
                ("overrides/config/forest.txt", b"config".as_slice()),
                ("overrides/mods/example.jar", b"mod".as_slice()),
                ("other/ignored.txt", b"ignored".as_slice()),
            ],
        ))
        .unwrap();
        assert_eq!(
            preview.manifest.requirements,
            vec![
                UnresolvedRequirement {
                    project_id: 1001,
                    file_id: 2002,
                    required: true,
                },
                UnresolvedRequirement {
                    project_id: 3003,
                    file_id: 4004,
                    required: false,
                },
            ]
        );
        assert_eq!(preview.manifest.resolution, ResolutionState::Unresolved);
        assert_eq!(preview.override_files, 2);

        let mut empty = sample();
        empty["files"] = serde_json::json!([]);
        let empty = preview_archive(&archive(&empty.to_string(), &[])).unwrap();
        assert!(empty.manifest.requirements.is_empty());
        assert_eq!(empty.manifest.resolution, ResolutionState::Unresolved);

        let mut value = sample();
        value["overrides"] = "client-overrides".into();
        let custom = preview_archive(&archive(
            &value.to_string(),
            &[
                ("client-overrides/config/included.txt", b"in".as_slice()),
                ("overrides/config/not-counted.txt", b"out".as_slice()),
            ],
        ))
        .unwrap();
        assert_eq!(custom.manifest.overrides, "client-overrides");
        assert_eq!(custom.override_files, 1);
    }

    #[test]
    fn archive_preview_requires_the_root_manifest_schema() {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("pack/manifest.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(SAMPLE.as_bytes()).unwrap();
        let nested = zip.finish().unwrap().into_inner();
        assert_eq!(preview_archive(&nested), Err(ArchiveError::MissingManifest));

        assert_eq!(
            preview_archive(&archive("not json", &[])),
            Err(ArchiveError::Manifest(ManifestError::InvalidJson))
        );

        let mut value = sample();
        value["manifestType"] = "minecraftWorld".into();
        assert_eq!(
            preview_archive(&archive(&value.to_string(), &[])),
            Err(ArchiveError::Manifest(ManifestError::WrongManifestType))
        );
    }

    #[test]
    fn archive_preview_refuses_unopenable_manifest_entries_without_calling_them_missing() {
        // ZipWriter emits the manifest entry first, so its local header starts at
        // offset zero: magic(4) + version(2), then the general-purpose flags.
        let mut encrypted = archive(SAMPLE, &[]);
        encrypted[6] |= 1;
        let central = central_directory_entry(&encrypted, MANIFEST);
        encrypted[central + 8] |= 1;
        assert_eq!(preview_archive(&encrypted), Err(ArchiveError::UnsafeEntry));

        // A declared but unsupported compression method leaves the raw metadata
        // readable while the entry itself cannot be opened for reading.
        let mut unsupported = archive(SAMPLE, &[]);
        unsupported[8..10].copy_from_slice(&12u16.to_le_bytes());
        let central = central_directory_entry(&unsupported, MANIFEST);
        unsupported[central + 10..central + 12].copy_from_slice(&12u16.to_le_bytes());
        assert_eq!(
            preview_archive(&unsupported),
            Err(ArchiveError::InvalidArchive)
        );
    }

    fn central_directory_entry(archive: &[u8], name: &str) -> usize {
        let start = archive
            .windows(4)
            .rposition(|window| window == b"PK\x01\x02")
            .expect("archive ends with a central directory");
        assert_eq!(
            &archive[start + 46..start + 46 + name.len()],
            name.as_bytes(),
            "unexpected central directory entry"
        );
        start
    }

    #[test]
    fn archive_preview_refuses_unsafe_or_personal_override_entries() {
        for (name, expected) in [
            ("overrides/../config/x", ArchiveError::UnsafeEntry),
            ("overrides/config/con.txt", ArchiveError::UnsafeEntry),
            ("overrides/config/trailing.", ArchiveError::UnsafeEntry),
            (
                "overrides/saves/world/level.dat",
                ArchiveError::InvalidOverridePath,
            ),
            ("overrides/options.txt", ArchiveError::InvalidOverridePath),
        ] {
            assert_eq!(
                preview_archive(&archive(SAMPLE, &[(name, b"x".as_slice())])),
                Err(expected),
                "{name}"
            );
        }

        assert_eq!(
            preview_archive(&archive(
                SAMPLE,
                &[
                    ("overrides/config/a.txt", b"a".as_slice()),
                    ("overrides/config/A.txt", b"b".as_slice()),
                ],
            )),
            Err(ArchiveError::UnsafeEntry)
        );
    }

    #[test]
    fn archive_preview_bounds_the_archive_and_manifest_before_trusting_them() {
        assert_eq!(
            preview_archive(&vec![0; crate::MAX_ARCHIVE as usize + 1]),
            Err(ArchiveError::InvalidArchive)
        );
        assert_eq!(
            preview_archive(b"not a zip"),
            Err(ArchiveError::InvalidArchive)
        );
        assert_eq!(
            preview_archive(&archive(&" ".repeat(MAX_INDEX as usize + 1), &[])),
            Err(ArchiveError::OversizedManifest)
        );
    }

    #[test]
    fn local_preview_accepts_only_a_zip_archive() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("fixture.zip");
        std::fs::write(&source, archive(SAMPLE, &[])).unwrap();
        assert_eq!(
            preview_file(&source).unwrap().manifest.resolution,
            ResolutionState::Unresolved
        );

        let wrong_extension = temp.path().join("fixture.mrpack");
        std::fs::write(&wrong_extension, archive(SAMPLE, &[])).unwrap();
        assert_eq!(
            preview_file(&wrong_extension),
            Err(ArchiveError::Unreadable)
        );
    }
}
