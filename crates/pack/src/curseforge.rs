//! Bounded, pure parsing of a CurseForge `manifest.json`.
//!
//! This module deliberately performs no archive access, filesystem or profile
//! writes, provider requests, download resolution or loader installation. It
//! validates the local manifest document and reports every listed file as an
//! unresolved requirement. Nothing here can acquire, verify or install content.

use super::{label, valid_path, MAX_ENTRIES, MAX_INDEX};
use carbon_compat::{GameVersion, LoaderSpec};
use carbon_profiles::VanillaVersion;
use serde::Deserialize;
use std::{error::Error, fmt};

/// The only CurseForge manifest type this offline boundary accepts.
pub const MANIFEST_TYPE: &str = "minecraftModpack";
/// The only CurseForge manifest schema version this offline boundary accepts.
pub const MANIFEST_VERSION: u64 = 1;
/// Positive upper bound for both `projectID` and `fileID`.
pub const MAX_PROVIDER_ID: u64 = i32::MAX as u64;
/// The format default when the manifest does not declare an overrides leaf.
pub const DEFAULT_OVERRIDES: &str = "overrides";

/// One manifest `files` entry. It remains unresolved because the offline
/// manifest carries no verified digest, download URL or distribution decision.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnresolvedRequirement {
    pub project_id: u32,
    pub file_id: u32,
    pub required: bool,
}

/// The validated offline manifest context plus unresolved file requirements.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CurseForgeManifest {
    pub game_version: VanillaVersion,
    pub loader: LoaderSpec,
    pub overrides: String,
    pub requirements: Vec<UnresolvedRequirement>,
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
    /// The pack name or pack version is not a bounded label.
    InvalidLabel,
    /// The Minecraft version value is not an exact identity.
    InvalidGameVersion,
    /// The Minecraft version is outside the supported Carbon catalogue.
    UnsupportedGameVersion,
    /// No loader component was declared.
    MissingLoader,
    /// More than one loader component was declared.
    MultipleLoaders,
    /// The loader component is not an exact recognised family and build.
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
}

impl fmt::Display for ManifestError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::OversizedInput => "CurseForge manifest exceeds the 256 KiB metadata limit",
            Self::InvalidJson => "CurseForge manifest is not a valid typed manifest",
            Self::WrongManifestType => "CurseForge manifest type must be minecraftModpack",
            Self::UnsupportedManifestVersion => "CurseForge manifest version is not supported",
            Self::InvalidLabel => "CurseForge pack name or version is not a bounded label",
            Self::InvalidGameVersion => "CurseForge Minecraft version is not an exact identity",
            Self::UnsupportedGameVersion => {
                "CurseForge Minecraft version is outside this launcher's supported catalogue"
            }
            Self::MissingLoader => "CurseForge manifest does not declare a loader component",
            Self::MultipleLoaders => "CurseForge manifest declares more than one loader component",
            Self::UnsupportedLoader => {
                "CurseForge manifest loader is not one recognised exact loader"
            }
            Self::InvalidOverrides => {
                "CurseForge overrides must be one safe single-component directory name"
            }
            Self::TooManyFiles => "CurseForge manifest lists too many files",
            Self::InvalidProjectId => "CurseForge projectID is not a positive bounded integer",
            Self::InvalidFileId => "CurseForge fileID is not a positive bounded integer",
            Self::InvalidRequiredIntent => "CurseForge required value must be a boolean",
        })
    }
}

impl Error for ManifestError {}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawManifest {
    manifest_type: String,
    manifest_version: u64,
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
    let raw: RawManifest = serde_json::from_slice(data).map_err(|_| ManifestError::InvalidJson)?;
    if raw.manifest_type != MANIFEST_TYPE {
        return Err(ManifestError::WrongManifestType);
    }
    if raw.manifest_version != MANIFEST_VERSION {
        return Err(ManifestError::UnsupportedManifestVersion);
    }
    if !label(&raw.name) || !label(&raw.version) {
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
    let requirements = raw
        .files
        .iter()
        .map(|file| {
            Ok(UnresolvedRequirement {
                project_id: bounded_id(&file.project_id).ok_or(ManifestError::InvalidProjectId)?,
                file_id: bounded_id(&file.file_id).ok_or(ManifestError::InvalidFileId)?,
                required: file
                    .required
                    .as_bool()
                    .ok_or(ManifestError::InvalidRequiredIntent)?,
            })
        })
        .collect::<Result<Vec<_>, ManifestError>>()?;
    Ok(CurseForgeManifest {
        game_version,
        loader,
        overrides,
        requirements,
    })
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

    const SAMPLE: &str = include_str!("../../../fixtures/curseforge-manifest.json");

    fn sample() -> serde_json::Value {
        serde_json::from_str(SAMPLE).unwrap()
    }

    fn parse(value: &serde_json::Value) -> Result<CurseForgeManifest, ManifestError> {
        parse_manifest(value.to_string().as_bytes())
    }

    #[test]
    fn valid_manifest_returns_only_typed_unresolved_requirements() {
        let manifest = parse_manifest(SAMPLE.as_bytes()).unwrap();
        assert_eq!(manifest.game_version, VanillaVersion::Release1_21_1);
        assert_eq!(manifest.loader.family(), LoaderFamily::Fabric);
        assert_eq!(manifest.loader.version().as_str(), "0.16.10");
        assert_eq!(manifest.overrides, DEFAULT_OVERRIDES);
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
}
