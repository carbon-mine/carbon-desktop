//! Bounded, non-authoritative normalization of verified Fabric and Quilt loader
//! profiles.
//!
//! This module is the Q08/Q09 metadata-resolution slice of
//! `docs/discovery/fabric-quilt-loader-qualification.md`. It consumes only
//! [`VerifiedLoaderMetadata`]: the pin fixes the exact game version and loader
//! family/build, and the bytes have already matched the pinned length, SHA-1 and
//! SHA-512. One document is normalized into a [`LoaderProfilePlan`].
//!
//! The plan is data for a later reviewed slice. It is not a qualification: it
//! converts to no `LoaderTarget`, `LoaderQualification` or `CarbonQualification`,
//! exposes no `permits_launch` path, and grants no write, install or launch
//! authority. It performs no fetch, filesystem write, archive parse, process
//! execution or launch.
//!
//! ## Reviewed subset
//!
//! The document shape is a reviewed convention for synthetic fixtures, not a
//! claim about a live provider document. Only `id`, `inheritsFrom`, `mainClass`,
//! optional `arguments` (`game` and `jvm` only), `libraries` (`name`, `url`,
//! `sha1`, `size`) and the inert `releaseTime`, `time` and `type` fields are
//! accepted. Any other field is refused, as are `processors`, `data` and
//! `installer`. Argument text is never retained: only counts and recognized
//! placeholder names are kept, and no value is resolved.

use crate::forge_family_plan::{json, ForgePlanError};
use crate::loader_metadata::VerifiedLoaderMetadata;
use carbon_compat::{FileOrigin, GameVersion, LoaderFamily, LoaderVersion, RuntimeTarget};
use std::{error::Error, fmt};

/// Conservative policy ceiling for one loader profile document, in bytes.
///
/// This is a reviewed policy choice, not a measurement of a live document:
/// measuring one needs Q01/Q02 approval.
const MAX_DOCUMENT_BYTES: usize = 256 * 1024;
/// Maximum number of library entries in one reviewed plan.
const MAX_LIBRARIES: usize = 512;
/// Maximum byte length of the normalized main class.
const MAX_MAIN_CLASS_BYTES: usize = 256;
/// Maximum byte length of one normalized Maven library name.
const MAX_LIBRARY_NAME_BYTES: usize = 512;

/// Placeholder names the reviewed subset recognizes.
///
/// Only the names are retained. No value is resolved and no account token is
/// stored.
const REVIEWED_PLACEHOLDERS: &[&str] = &[
    "auth_player_name",
    "auth_uuid",
    "auth_access_token",
    "auth_xuid",
    "clientid",
    "user_type",
    "version_name",
    "version_type",
    "game_directory",
    "assets_root",
    "assets_index_name",
    "natives_directory",
    "launcher_name",
    "launcher_version",
    "classpath",
    "classpath_separator",
    "library_directory",
    "primary_jar",
];

/// A typed reason a verified loader profile was refused.
///
/// Every variant is closed data naming a field, an index or an exact identity.
/// No argument text, placeholder value or account token is carried.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LoaderProfileError {
    /// The document is longer than the reviewed byte ceiling.
    DocumentTooLarge { limit: usize, actual: usize },
    /// The document is not well-formed JSON, or it has trailing bytes.
    MalformedJson { offset: usize },
    /// A JSON object declared the same key twice.
    DuplicateField,
    /// A field outside the reviewed subset is present.
    UnknownField { field: String },
    /// A required top-level field is absent.
    MissingField { field: &'static str },
    /// A field has the wrong JSON kind.
    FieldType {
        field: String,
        expected: &'static str,
    },
    /// The `id` is outside `<pack-key>-<loader-version>-<game>`.
    MalformedId,
    /// The document declares a family other than the pinned one.
    FamilyMismatch {
        pinned: LoaderFamily,
        declared: LoaderFamily,
    },
    /// The document targets a different Minecraft version than the pin.
    GameMismatch {
        pinned: GameVersion,
        declared: GameVersion,
    },
    /// The document targets a different loader build than the pin.
    LoaderMismatch {
        pinned: LoaderVersion,
        declared: LoaderVersion,
    },
    /// `inheritsFrom` names the document itself.
    InheritsCycle,
    /// `inheritsFrom` names another loader profile rather than the game.
    InheritsTooDeep,
    /// A processor, data or installer section is present.
    UnsupportedProcessor,
    /// An `arguments.jvm` entry is present; none has been reviewed.
    UnreviewedJvmFlag { index: usize },
    /// A `${...}` name is outside the reviewed placeholder allowlist.
    ///
    /// This fires for an *unrecognized* name. It is distinct from
    /// [`LoaderProfilePlan::unresolved_placeholders`], which lists the
    /// *recognized* names that remain unresolved.
    UnresolvedPlaceholder,
    /// A library origin is not one exact HTTPS source.
    UnsafeLibraryOrigin { index: usize },
    /// A library coordinate, digest or size is malformed.
    MalformedLibrary { index: usize },
    /// The main class is empty, oversized or not a Java binary name.
    MalformedMainClass,
    /// The document declares more libraries than the reviewed limit.
    TooManyLibraries,
}

impl fmt::Display for LoaderProfileError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DocumentTooLarge { limit, actual } => write!(
                formatter,
                "loader profile is {actual} bytes, over the reviewed {limit}-byte limit"
            ),
            Self::MalformedJson { offset } => {
                write!(formatter, "loader profile is not well-formed JSON at byte {offset}")
            }
            Self::DuplicateField => {
                formatter.write_str("loader profile declares the same field twice")
            }
            Self::UnknownField { field } => {
                write!(formatter, "loader profile field `{field}` is not reviewed")
            }
            Self::MissingField { field } => {
                write!(formatter, "loader profile is missing required field `{field}`")
            }
            Self::FieldType { field, expected } => {
                write!(formatter, "loader profile field `{field}` must be {expected}")
            }
            Self::MalformedId => formatter.write_str(
                "loader profile id is not `<pack-key>-<loader-version>-<game>`",
            ),
            Self::FamilyMismatch { pinned, declared } => write!(
                formatter,
                "loader profile declares {} for a pinned {} loader",
                declared.provider_id(),
                pinned.provider_id()
            ),
            Self::GameMismatch { pinned, declared } => write!(
                formatter,
                "loader profile targets Minecraft {declared}, not the pinned Minecraft {pinned}"
            ),
            Self::LoaderMismatch { pinned, declared } => write!(
                formatter,
                "loader profile targets loader {declared}, not the pinned loader {pinned}"
            ),
            Self::InheritsCycle => {
                formatter.write_str("loader profile inherits from itself")
            }
            Self::InheritsTooDeep => formatter.write_str(
                "loader profile inherits from another loader profile; only one game parent is reviewed",
            ),
            Self::UnsupportedProcessor => formatter.write_str(
                "loader profile declares an unreviewed processor, data or installer section",
            ),
            Self::UnreviewedJvmFlag { index } => write!(
                formatter,
                "loader profile declares unreviewed JVM argument {index}"
            ),
            Self::UnresolvedPlaceholder => formatter.write_str(
                "loader profile uses a placeholder that is not recognized; only allowlisted names are reported and no value is resolved",
            ),
            Self::UnsafeLibraryOrigin { index } => write!(
                formatter,
                "loader library {index} does not declare one exact HTTPS origin"
            ),
            Self::MalformedLibrary { index } => write!(
                formatter,
                "loader library {index} has a malformed coordinate, digest or size"
            ),
            Self::MalformedMainClass => formatter
                .write_str("loader profile main class is empty, oversized or not a Java binary name"),
            Self::TooManyLibraries => formatter
                .write_str("loader profile declares more libraries than the reviewed limit"),
        }
    }
}

impl Error for LoaderProfileError {}

/// One ordered loader library with a bounded name and an exact HTTPS origin.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoaderLibrary {
    name: String,
    origin: FileOrigin,
}

impl LoaderLibrary {
    /// The Maven `group:artifact:version` identity.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The exact declared HTTPS source.
    pub fn origin(&self) -> &FileOrigin {
        &self.origin
    }
}

/// A bounded, non-authoritative normalization of one verified loader profile.
///
/// The plan records the pin-bound runtime target, the main class, the ordered
/// libraries, argument counts and recognized placeholder names. Raw argument
/// text is not retained.
///
/// This type is deliberately not a qualification and has no conversion to one:
///
/// ```compile_fail,E0277
/// fn witness(plan: carbon_setup::LoaderProfilePlan) {
///     let _: carbon_compat::LoaderTarget = plan.into();
/// }
/// ```
///
/// ```compile_fail,E0599
/// fn witness(plan: carbon_setup::LoaderProfilePlan) {
///     let _ = plan.loader_target();
/// }
/// ```
///
/// ```compile_fail,E0599
/// fn witness(plan: carbon_setup::LoaderProfilePlan, target: carbon_compat::LoaderTarget) {
///     let _ = plan.permits_launch(&target);
/// }
/// ```
///
/// ```compile_fail,E0277
/// fn witness(plan: carbon_setup::LoaderProfilePlan) {
///     let _: carbon_compat::LoaderQualification = plan.into();
/// }
/// ```
///
/// ```compile_fail,E0277
/// fn witness(plan: carbon_setup::LoaderProfilePlan) {
///     let _: carbon_compat::CarbonQualification = plan.into();
/// }
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoaderProfilePlan {
    target: RuntimeTarget,
    main_class: String,
    libraries: Vec<LoaderLibrary>,
    game_argument_count: usize,
    jvm_argument_count: usize,
    unresolved_placeholders: Vec<String>,
}

impl LoaderProfilePlan {
    /// Normalize one length- and digest-verified loader profile.
    ///
    /// The pin remains the primary binding: the document's family, loader
    /// build and game version must agree with it. The returned plan is data
    /// only and grants no write, install or launch authority.
    pub fn from_verified(metadata: VerifiedLoaderMetadata<'_>) -> Result<Self, LoaderProfileError> {
        let bytes = metadata.bytes();
        if bytes.len() > MAX_DOCUMENT_BYTES {
            return Err(LoaderProfileError::DocumentTooLarge {
                limit: MAX_DOCUMENT_BYTES,
                actual: bytes.len(),
            });
        }
        let document = parse_document(bytes)?;
        let entries = expect_object("document", &document)?;
        let pin = metadata.pin();
        let pinned_loader = pin.loader();
        let pinned_family = pinned_loader.family();
        let pinned_game = pin.game_version();

        let mut id = None;
        let mut inherits_from = None;
        let mut main_class = None;
        let mut arguments = None;
        let mut libraries = None;
        for (key, value) in entries {
            match key.as_str() {
                "id" => id = Some(expect_string("id", value)?),
                "inheritsFrom" => {
                    inherits_from = Some(expect_string("inheritsFrom", value)?);
                }
                "mainClass" => main_class = Some(expect_string("mainClass", value)?),
                "arguments" => {
                    expect_object("arguments", value)?;
                    arguments = Some(value);
                }
                "libraries" => {
                    expect_array("libraries", value)?;
                    libraries = Some(value);
                }
                // Inert launcher metadata: type-checked and ignored.
                "releaseTime" | "time" | "type" => {
                    expect_string(key, value)?;
                }
                "processors" | "data" | "installer" => {
                    return Err(LoaderProfileError::UnsupportedProcessor);
                }
                other => {
                    return Err(LoaderProfileError::UnknownField {
                        field: other.to_owned(),
                    });
                }
            }
        }

        let id = id.ok_or(LoaderProfileError::MissingField { field: "id" })?;
        let inherits_from = inherits_from.ok_or(LoaderProfileError::MissingField {
            field: "inheritsFrom",
        })?;
        let main_class =
            main_class.ok_or(LoaderProfileError::MissingField { field: "mainClass" })?;
        let libraries = libraries.ok_or(LoaderProfileError::MissingField { field: "libraries" })?;

        // The pin is primary. The `id` prefix is the primary document witness
        // and the main-class namespace is a secondary check only.
        let declared_family = family_from_id(id).ok_or(LoaderProfileError::MalformedId)?;
        if declared_family != pinned_family {
            return Err(LoaderProfileError::FamilyMismatch {
                pinned: pinned_family,
                declared: declared_family,
            });
        }
        let remainder = id
            .strip_prefix(declared_family.pack_key())
            .and_then(|rest| rest.strip_prefix('-'))
            .ok_or(LoaderProfileError::MalformedId)?;
        let expected_prefix = format!("{}-", pinned_loader.version().as_str());
        if let Some(game) = remainder.strip_prefix(&expected_prefix) {
            if game != pinned_game.as_str() {
                let declared =
                    GameVersion::parse(game).map_err(|_| LoaderProfileError::MalformedId)?;
                return Err(LoaderProfileError::GameMismatch {
                    pinned: pinned_game.clone(),
                    declared,
                });
            }
        } else if let Some((declared_version, game)) = remainder.rsplit_once('-') {
            if game != pinned_game.as_str() {
                return Err(LoaderProfileError::MalformedId);
            }
            let declared = LoaderVersion::parse(declared_version)
                .map_err(|_| LoaderProfileError::MalformedId)?;
            return Err(LoaderProfileError::LoaderMismatch {
                pinned: pinned_loader.version().clone(),
                declared,
            });
        } else {
            return Err(LoaderProfileError::MalformedId);
        }

        if inherits_from == id {
            return Err(LoaderProfileError::InheritsCycle);
        }
        if family_from_id(inherits_from).is_some() {
            return Err(LoaderProfileError::InheritsTooDeep);
        }
        if inherits_from != pinned_game.as_str() {
            return Err(match GameVersion::parse(inherits_from) {
                Ok(declared) => LoaderProfileError::GameMismatch {
                    pinned: pinned_game.clone(),
                    declared,
                },
                Err(_) => LoaderProfileError::InheritsTooDeep,
            });
        }

        if !valid_main_class(main_class) {
            return Err(LoaderProfileError::MalformedMainClass);
        }
        if pinned_family == LoaderFamily::Quilt && main_class.contains(".fabricmc.") {
            return Err(LoaderProfileError::FamilyMismatch {
                pinned: pinned_family,
                declared: LoaderFamily::Fabric,
            });
        }
        if pinned_family == LoaderFamily::Fabric && main_class.contains(".quiltmc.") {
            return Err(LoaderProfileError::FamilyMismatch {
                pinned: pinned_family,
                declared: LoaderFamily::Quilt,
            });
        }

        let mut unresolved_placeholders = Vec::new();
        let game_argument_count = match arguments {
            Some(value) => read_arguments(value, &mut unresolved_placeholders)?,
            None => 0,
        };
        let libraries = read_libraries(libraries)?;

        Ok(Self {
            target: pin.target().clone(),
            main_class: main_class.to_owned(),
            libraries,
            game_argument_count,
            jvm_argument_count: 0,
            unresolved_placeholders,
        })
    }

    /// The exact game and loader target fixed by the verified pin.
    pub fn target(&self) -> &RuntimeTarget {
        &self.target
    }

    /// The bounded Java binary main class.
    pub fn main_class(&self) -> &str {
        &self.main_class
    }

    /// The ordered, bounded libraries.
    pub fn libraries(&self) -> &[LoaderLibrary] {
        &self.libraries
    }

    /// The number of reviewed `arguments.game` entries.
    pub fn game_argument_count(&self) -> usize {
        self.game_argument_count
    }

    /// The number of reviewed JVM arguments. Always zero in this slice.
    pub fn jvm_argument_count(&self) -> usize {
        self.jvm_argument_count
    }

    /// Recognized placeholder names, in first-appearance order, deduplicated.
    ///
    /// These are names only: no value is resolved and no account token is
    /// stored.
    pub fn unresolved_placeholders(&self) -> &[String] {
        &self.unresolved_placeholders
    }
}

fn parse_document(bytes: &[u8]) -> Result<json::Value, LoaderProfileError> {
    json::parse(bytes).map_err(|error| match error {
        ForgePlanError::MalformedJson { offset } => LoaderProfileError::MalformedJson { offset },
        ForgePlanError::DuplicateKey { .. } => LoaderProfileError::DuplicateField,
        // Today unreachable: the reader returns only the two variants above.
        // A future reader variant is refused as malformed rather than escaping.
        _ => LoaderProfileError::MalformedJson {
            offset: bytes.len(),
        },
    })
}

fn expect_string<'a>(field: &str, value: &'a json::Value) -> Result<&'a str, LoaderProfileError> {
    match value {
        json::Value::String(text) => Ok(text),
        _ => Err(LoaderProfileError::FieldType {
            field: field.to_owned(),
            expected: "string",
        }),
    }
}

fn expect_array<'a>(
    field: &str,
    value: &'a json::Value,
) -> Result<&'a [json::Value], LoaderProfileError> {
    match value {
        json::Value::Array(items) => Ok(items),
        _ => Err(LoaderProfileError::FieldType {
            field: field.to_owned(),
            expected: "array",
        }),
    }
}

fn expect_object<'a>(
    field: &str,
    value: &'a json::Value,
) -> Result<&'a [(String, json::Value)], LoaderProfileError> {
    match value {
        json::Value::Object(entries) => Ok(entries),
        _ => Err(LoaderProfileError::FieldType {
            field: field.to_owned(),
            expected: "object",
        }),
    }
}

fn family_from_id(id: &str) -> Option<LoaderFamily> {
    if id.starts_with("fabric-loader-") {
        Some(LoaderFamily::Fabric)
    } else if id.starts_with("quilt-loader-") {
        Some(LoaderFamily::Quilt)
    } else {
        None
    }
}

fn valid_main_class(value: &str) -> bool {
    if value.is_empty() || value.len() > MAX_MAIN_CLASS_BYTES {
        return false;
    }
    value.split('.').all(|segment| {
        let mut characters = segment.chars();
        match characters.next() {
            Some(first) if first.is_ascii_alphabetic() || first == '_' || first == '$' => {}
            _ => return false,
        }
        characters.all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '$'
        })
    })
}

fn valid_coordinate(value: &str) -> bool {
    let mut parts = value.split(':');
    let (Some(group), Some(artifact), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    [group, artifact, version].iter().all(|part| {
        !part.is_empty()
            && part.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'+')
            })
    })
}

fn valid_sha1(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn positive_integer(value: &json::Value) -> bool {
    let json::Value::Number(text) = value else {
        return false;
    };
    text.bytes().all(|byte| byte.is_ascii_digit())
        && text.parse::<u64>().is_ok_and(|number| number > 0)
}

fn scan_placeholders(text: &str, seen: &mut Vec<String>) -> Result<(), LoaderProfileError> {
    let mut at = 0;
    while let Some(found) = text[at..].find("${") {
        let start = at + found + 2;
        let end = text[start..]
            .find('}')
            .ok_or(LoaderProfileError::UnresolvedPlaceholder)?;
        let name = &text[start..start + end];
        if !REVIEWED_PLACEHOLDERS.contains(&name) {
            return Err(LoaderProfileError::UnresolvedPlaceholder);
        }
        if !seen.iter().any(|known| known == name) {
            seen.push(name.to_owned());
        }
        at = start + end + 1;
    }
    Ok(())
}

fn read_arguments(
    value: &json::Value,
    placeholders: &mut Vec<String>,
) -> Result<usize, LoaderProfileError> {
    let entries = expect_object("arguments", value)?;
    let mut game_argument_count = 0;
    for (key, entry) in entries {
        match key.as_str() {
            "game" => {
                let items = expect_array("arguments.game", entry)?;
                for item in items {
                    let text = expect_string("arguments.game", item)?;
                    game_argument_count += 1;
                    scan_placeholders(text, placeholders)?;
                }
            }
            "jvm" => {
                let items = expect_array("arguments.jvm", entry)?;
                if !items.is_empty() {
                    return Err(LoaderProfileError::UnreviewedJvmFlag { index: 0 });
                }
            }
            other => {
                return Err(LoaderProfileError::UnknownField {
                    field: format!("arguments.{other}"),
                });
            }
        }
    }
    Ok(game_argument_count)
}

fn read_libraries(value: &json::Value) -> Result<Vec<LoaderLibrary>, LoaderProfileError> {
    let items = expect_array("libraries", value)?;
    if items.len() > MAX_LIBRARIES {
        return Err(LoaderProfileError::TooManyLibraries);
    }
    let mut libraries = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let entries = expect_object(&format!("libraries[{index}]"), item)?;
        let mut name = None;
        let mut url = None;
        let mut sha1 = None;
        let mut size = None;
        for (key, entry) in entries {
            match key.as_str() {
                "name" => name = Some(entry),
                "url" => url = Some(entry),
                "sha1" => sha1 = Some(entry),
                "size" => size = Some(entry),
                other => {
                    return Err(LoaderProfileError::UnknownField {
                        field: format!("libraries[{index}].{other}"),
                    });
                }
            }
        }
        let (Some(name), Some(url), Some(sha1), Some(size)) = (name, url, sha1, size) else {
            return Err(LoaderProfileError::MalformedLibrary { index });
        };
        let name = expect_string(&format!("libraries[{index}].name"), name)?;
        let url = expect_string(&format!("libraries[{index}].url"), url)?;
        let sha1 = expect_string(&format!("libraries[{index}].sha1"), sha1)?;
        if !valid_coordinate(name) || name.len() > MAX_LIBRARY_NAME_BYTES {
            return Err(LoaderProfileError::MalformedLibrary { index });
        }
        if !valid_sha1(sha1) || !positive_integer(size) {
            return Err(LoaderProfileError::MalformedLibrary { index });
        }
        let origin = FileOrigin::https(url)
            .map_err(|_| LoaderProfileError::UnsafeLibraryOrigin { index })?;
        libraries.push(LoaderLibrary {
            name: name.to_owned(),
            origin,
        });
    }
    Ok(libraries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge_family_plan::MAX_JSON_DEPTH;
    use crate::loader_metadata::{LoaderMetadataDescriptor, PinnedLoaderMetadata};
    use carbon_compat::{FileIdentity, LoaderSpec, Sha1Digest, Sha512Digest};
    use sha1::{Digest as _, Sha1};
    use sha2::{Digest as _, Sha512};

    const FABRIC_MINIMAL: &str = include_str!("../fixtures/loader_profile/fabric_minimal.json");
    const QUILT_MINIMAL: &str = include_str!("../fixtures/loader_profile/quilt_minimal.json");
    const FABRIC_TRAILING: &str =
        include_str!("../fixtures/loader_profile/fabric_trailing_bytes.json");
    const FABRIC_DUPLICATE: &str =
        include_str!("../fixtures/loader_profile/fabric_duplicate_key.json");
    const FABRIC_UNKNOWN: &str =
        include_str!("../fixtures/loader_profile/fabric_unknown_field.json");
    const FABRIC_MALFORMED_ID: &str =
        include_str!("../fixtures/loader_profile/fabric_malformed_id.json");
    const FABRIC_PIN_QUILT: &str =
        include_str!("../fixtures/loader_profile/fabric_pin_quilt_body.json");
    const QUILT_PIN_FABRIC: &str =
        include_str!("../fixtures/loader_profile/quilt_pin_fabric_body.json");
    const FABRIC_GAME_MISMATCH: &str =
        include_str!("../fixtures/loader_profile/fabric_game_mismatch.json");
    const FABRIC_LOADER_MISMATCH: &str =
        include_str!("../fixtures/loader_profile/fabric_loader_mismatch.json");
    const FABRIC_CYCLE: &str =
        include_str!("../fixtures/loader_profile/fabric_inherits_cycle.json");
    const FABRIC_TOO_DEEP: &str =
        include_str!("../fixtures/loader_profile/fabric_inherits_too_deep.json");
    const FABRIC_PROCESSOR: &str = include_str!("../fixtures/loader_profile/fabric_processor.json");
    const FABRIC_JVM: &str = include_str!("../fixtures/loader_profile/fabric_jvm_flag.json");
    const FABRIC_PLACEHOLDER: &str =
        include_str!("../fixtures/loader_profile/fabric_unresolved_placeholder.json");
    const FABRIC_INSECURE: &str =
        include_str!("../fixtures/loader_profile/fabric_insecure_library.json");
    const FABRIC_MALFORMED_LIBRARY: &str =
        include_str!("../fixtures/loader_profile/fabric_malformed_library.json");
    const FABRIC_MALFORMED_MAIN: &str =
        include_str!("../fixtures/loader_profile/fabric_malformed_main_class.json");

    // Synthetic fixture pins. They were recorded once when the fixtures were
    // created and hand reviewed against their exact contents. Update only with
    // review.
    const FABRIC_MINIMAL_SIZE: u64 = 768;
    const FABRIC_MINIMAL_SHA1: &str = "5613a5d68864e5802e8c8e4413ca9011b59b58dd";
    const FABRIC_MINIMAL_SHA512: &str = "27c7f830f31b3516137db2eff9f9881ccfe44d77f0bf8534b1f149dbc553433ed0c0425725337efebb2b9a16f7ca4ca47b0f1381b4df7e750bb6d330bf9928e1";
    const QUILT_MINIMAL_SIZE: u64 = 771;
    const QUILT_MINIMAL_SHA1: &str = "87ebdede42eaf43be9f768ee6893ccb127e16ded";
    const QUILT_MINIMAL_SHA512: &str = "ae9b740d0c94adb97e29d17a5a50792ae698c3de575d6a29a36c2b8cfcf8c1041725d4711460eb7c91c552c5556a099bf5d09a52061d8945702d8ce0f631827a";

    const FABRIC_MAIN: &str = "net.fabricmc.loader.impl.launch.knot.KnotClient";
    const QUILT_MAIN: &str = "org.quiltmc.loader.impl.launch.knot.QLaunch";
    const PROFILE_ORIGIN: &str = "https://example.invalid/loader-profile.json";

    fn game(value: &str) -> GameVersion {
        GameVersion::parse(value).unwrap()
    }

    fn fabric(version: &str) -> LoaderSpec {
        LoaderSpec::from_provider("fabric", version).unwrap()
    }

    fn quilt(version: &str) -> LoaderSpec {
        LoaderSpec::from_provider("quilt", version).unwrap()
    }

    fn pinned(
        loader: LoaderSpec,
        game_version: &str,
        identity: FileIdentity,
    ) -> PinnedLoaderMetadata {
        PinnedLoaderMetadata::bind(
            RuntimeTarget::new(game(game_version), Some(loader.clone())),
            LoaderMetadataDescriptor::pinned(game(game_version), loader, identity).unwrap(),
        )
        .unwrap()
    }

    fn identity(bytes: &[u8]) -> FileIdentity {
        FileIdentity::new(
            FileOrigin::https(PROFILE_ORIGIN).unwrap(),
            bytes.len() as u64,
            Sha1Digest::parse(&hex::encode(Sha1::digest(bytes))).unwrap(),
            Sha512Digest::parse(&hex::encode(Sha512::digest(bytes))).unwrap(),
        )
    }

    /// Rejected fixtures derive their pin from their own bytes on purpose: the
    /// pin must accept the bytes, so the failure belongs to the resolver.
    fn own_pin(loader: LoaderSpec, game_version: &str, bytes: &[u8]) -> PinnedLoaderMetadata {
        pinned(loader, game_version, identity(bytes))
    }

    fn fabric_own_pin(bytes: &[u8]) -> PinnedLoaderMetadata {
        own_pin(fabric("0.16.10"), "1.21.1", bytes)
    }

    fn quilt_own_pin(bytes: &[u8]) -> PinnedLoaderMetadata {
        own_pin(quilt("0.27.1-beta.1"), "1.21.1", bytes)
    }

    fn rejected(pin: PinnedLoaderMetadata, bytes: &[u8]) -> LoaderProfileError {
        let verified = pin.verify(bytes).unwrap();
        LoaderProfilePlan::from_verified(verified).unwrap_err()
    }

    #[test]
    fn fabric_fixture_matches_its_hard_coded_pin_and_normalizes() {
        assert_eq!(FABRIC_MINIMAL.len() as u64, FABRIC_MINIMAL_SIZE);
        assert_eq!(
            hex::encode(Sha1::digest(FABRIC_MINIMAL)),
            FABRIC_MINIMAL_SHA1
        );
        assert_eq!(
            hex::encode(Sha512::digest(FABRIC_MINIMAL)),
            FABRIC_MINIMAL_SHA512
        );
        let pin = pinned(
            fabric("0.16.10"),
            "1.21.1",
            FileIdentity::new(
                FileOrigin::https(PROFILE_ORIGIN).unwrap(),
                FABRIC_MINIMAL_SIZE,
                Sha1Digest::parse(FABRIC_MINIMAL_SHA1).unwrap(),
                Sha512Digest::parse(FABRIC_MINIMAL_SHA512).unwrap(),
            ),
        );
        let verified = pin.verify(FABRIC_MINIMAL.as_bytes()).unwrap();
        let plan = LoaderProfilePlan::from_verified(verified).unwrap();
        assert_eq!(
            plan.target(),
            &RuntimeTarget::new(game("1.21.1"), Some(fabric("0.16.10")))
        );
        assert_eq!(plan.main_class(), FABRIC_MAIN);
        assert_eq!(plan.libraries().len(), 2);
        assert_eq!(plan.libraries()[0].name(), "org.example:alpha:1.0");
        assert_eq!(
            plan.libraries()[0].origin().as_str(),
            "https://example.invalid/maven/alpha-1.0.jar"
        );
        assert_eq!(plan.libraries()[1].name(), "org.example:beta:2.0");
        assert_eq!(
            plan.libraries()[1].origin().as_str(),
            "https://example.invalid/maven/beta-2.0.jar"
        );
        assert_eq!(plan.game_argument_count(), 4);
        assert_eq!(plan.jvm_argument_count(), 0);
        assert_eq!(
            plan.unresolved_placeholders(),
            &["auth_player_name", "auth_uuid"]
        );
        assert_eq!(plan, LoaderProfilePlan::from_verified(verified).unwrap());
    }

    #[test]
    fn quilt_fixture_matches_its_hard_coded_pin_and_normalizes() {
        assert_eq!(QUILT_MINIMAL.len() as u64, QUILT_MINIMAL_SIZE);
        assert_eq!(hex::encode(Sha1::digest(QUILT_MINIMAL)), QUILT_MINIMAL_SHA1);
        assert_eq!(
            hex::encode(Sha512::digest(QUILT_MINIMAL)),
            QUILT_MINIMAL_SHA512
        );
        let pin = pinned(
            quilt("0.27.1-beta.1"),
            "1.21.1",
            FileIdentity::new(
                FileOrigin::https(PROFILE_ORIGIN).unwrap(),
                QUILT_MINIMAL_SIZE,
                Sha1Digest::parse(QUILT_MINIMAL_SHA1).unwrap(),
                Sha512Digest::parse(QUILT_MINIMAL_SHA512).unwrap(),
            ),
        );
        let verified = pin.verify(QUILT_MINIMAL.as_bytes()).unwrap();
        let plan = LoaderProfilePlan::from_verified(verified).unwrap();
        assert_eq!(
            plan.target(),
            &RuntimeTarget::new(game("1.21.1"), Some(quilt("0.27.1-beta.1")))
        );
        assert_eq!(plan.main_class(), QUILT_MAIN);
        assert_eq!(plan.libraries().len(), 2);
        assert_eq!(plan.libraries()[0].name(), "org.example:gamma:3.0");
        assert_eq!(
            plan.libraries()[0].origin().as_str(),
            "https://example.invalid/maven/gamma-3.0.jar"
        );
        assert_eq!(plan.libraries()[1].name(), "org.example:delta:4.0");
        assert_eq!(
            plan.libraries()[1].origin().as_str(),
            "https://example.invalid/maven/delta-4.0.jar"
        );
        assert_eq!(plan.game_argument_count(), 4);
        assert_eq!(plan.jvm_argument_count(), 0);
        assert_eq!(
            plan.unresolved_placeholders(),
            &["auth_player_name", "auth_uuid"]
        );
        assert_eq!(plan, LoaderProfilePlan::from_verified(verified).unwrap());
    }

    #[test]
    fn trailing_bytes_are_malformed_json_at_the_first_extra_byte() {
        assert_eq!(FABRIC_TRAILING.len(), FABRIC_MINIMAL.len() + 1);
        assert_eq!(
            rejected(
                fabric_own_pin(FABRIC_TRAILING.as_bytes()),
                FABRIC_TRAILING.as_bytes()
            ),
            LoaderProfileError::MalformedJson {
                offset: FABRIC_MINIMAL.len()
            }
        );
    }

    #[test]
    fn duplicate_key_is_refused() {
        assert_eq!(
            rejected(
                fabric_own_pin(FABRIC_DUPLICATE.as_bytes()),
                FABRIC_DUPLICATE.as_bytes()
            ),
            LoaderProfileError::DuplicateField
        );
    }

    #[test]
    fn unknown_top_level_field_is_refused_by_name() {
        assert_eq!(
            rejected(
                fabric_own_pin(FABRIC_UNKNOWN.as_bytes()),
                FABRIC_UNKNOWN.as_bytes()
            ),
            LoaderProfileError::UnknownField {
                field: "bogus".into()
            }
        );
    }

    #[test]
    fn malformed_id_is_refused() {
        assert_eq!(
            rejected(
                fabric_own_pin(FABRIC_MALFORMED_ID.as_bytes()),
                FABRIC_MALFORMED_ID.as_bytes()
            ),
            LoaderProfileError::MalformedId
        );
    }

    #[test]
    fn cross_family_pins_fail_in_both_directions_naming_both_identities() {
        assert_eq!(
            rejected(
                fabric_own_pin(FABRIC_PIN_QUILT.as_bytes()),
                FABRIC_PIN_QUILT.as_bytes()
            ),
            LoaderProfileError::FamilyMismatch {
                pinned: LoaderFamily::Fabric,
                declared: LoaderFamily::Quilt,
            }
        );
        assert_eq!(
            rejected(
                quilt_own_pin(QUILT_PIN_FABRIC.as_bytes()),
                QUILT_PIN_FABRIC.as_bytes()
            ),
            LoaderProfileError::FamilyMismatch {
                pinned: LoaderFamily::Quilt,
                declared: LoaderFamily::Fabric,
            }
        );
    }

    #[test]
    fn inherited_game_mismatch_names_both_versions() {
        assert_eq!(
            rejected(
                fabric_own_pin(FABRIC_GAME_MISMATCH.as_bytes()),
                FABRIC_GAME_MISMATCH.as_bytes()
            ),
            LoaderProfileError::GameMismatch {
                pinned: game("1.21.1"),
                declared: game("1.20.1"),
            }
        );
    }

    #[test]
    fn loader_build_mismatch_names_both_versions() {
        assert_eq!(
            rejected(
                fabric_own_pin(FABRIC_LOADER_MISMATCH.as_bytes()),
                FABRIC_LOADER_MISMATCH.as_bytes()
            ),
            LoaderProfileError::LoaderMismatch {
                pinned: LoaderVersion::parse("0.16.10").unwrap(),
                declared: LoaderVersion::parse("0.15.0").unwrap(),
            }
        );
    }

    #[test]
    fn self_inheritance_is_a_cycle() {
        assert_eq!(
            rejected(
                fabric_own_pin(FABRIC_CYCLE.as_bytes()),
                FABRIC_CYCLE.as_bytes()
            ),
            LoaderProfileError::InheritsCycle
        );
    }

    #[test]
    fn inheriting_from_another_loader_profile_is_too_deep() {
        assert_eq!(
            rejected(
                fabric_own_pin(FABRIC_TOO_DEEP.as_bytes()),
                FABRIC_TOO_DEEP.as_bytes()
            ),
            LoaderProfileError::InheritsTooDeep
        );
    }

    #[test]
    fn processor_section_is_refused() {
        assert_eq!(
            rejected(
                fabric_own_pin(FABRIC_PROCESSOR.as_bytes()),
                FABRIC_PROCESSOR.as_bytes()
            ),
            LoaderProfileError::UnsupportedProcessor
        );
    }

    #[test]
    fn any_jvm_argument_is_refused_by_index() {
        assert_eq!(
            rejected(fabric_own_pin(FABRIC_JVM.as_bytes()), FABRIC_JVM.as_bytes()),
            LoaderProfileError::UnreviewedJvmFlag { index: 0 }
        );
    }

    #[test]
    fn unrecognized_placeholder_is_refused() {
        assert_eq!(
            rejected(
                fabric_own_pin(FABRIC_PLACEHOLDER.as_bytes()),
                FABRIC_PLACEHOLDER.as_bytes()
            ),
            LoaderProfileError::UnresolvedPlaceholder
        );
    }

    #[test]
    fn insecure_library_origin_is_refused_by_index() {
        assert_eq!(
            rejected(
                fabric_own_pin(FABRIC_INSECURE.as_bytes()),
                FABRIC_INSECURE.as_bytes()
            ),
            LoaderProfileError::UnsafeLibraryOrigin { index: 0 }
        );
    }

    #[test]
    fn malformed_library_is_refused_by_index() {
        assert_eq!(
            rejected(
                fabric_own_pin(FABRIC_MALFORMED_LIBRARY.as_bytes()),
                FABRIC_MALFORMED_LIBRARY.as_bytes()
            ),
            LoaderProfileError::MalformedLibrary { index: 0 }
        );
    }

    #[test]
    fn malformed_main_class_is_refused() {
        assert_eq!(
            rejected(
                fabric_own_pin(FABRIC_MALFORMED_MAIN.as_bytes()),
                FABRIC_MALFORMED_MAIN.as_bytes()
            ),
            LoaderProfileError::MalformedMainClass
        );
    }

    #[test]
    fn oversized_documents_are_refused_before_parsing() {
        let mut bytes = FABRIC_MINIMAL.as_bytes().to_vec();
        bytes.resize(MAX_DOCUMENT_BYTES + 1, b' ');
        assert_eq!(
            rejected(fabric_own_pin(&bytes), &bytes),
            LoaderProfileError::DocumentTooLarge {
                limit: MAX_DOCUMENT_BYTES,
                actual: MAX_DOCUMENT_BYTES + 1,
            }
        );
    }

    #[test]
    fn missing_and_mistyped_main_class_are_refused() {
        let missing = FABRIC_MINIMAL.replace(&format!("\"mainClass\": \"{FABRIC_MAIN}\","), "");
        assert!(!missing.contains("mainClass"));
        assert_eq!(
            rejected(fabric_own_pin(missing.as_bytes()), missing.as_bytes()),
            LoaderProfileError::MissingField { field: "mainClass" }
        );

        let mistyped = FABRIC_MINIMAL.replace(
            &format!("\"mainClass\": \"{FABRIC_MAIN}\""),
            "\"mainClass\": 7",
        );
        assert!(mistyped.contains("\"mainClass\": 7"));
        assert_eq!(
            rejected(fabric_own_pin(mistyped.as_bytes()), mistyped.as_bytes()),
            LoaderProfileError::FieldType {
                field: "mainClass".into(),
                expected: "string",
            }
        );
    }

    #[test]
    fn more_than_the_library_limit_is_refused() {
        let library = r#"{"name":"org.example:alpha:1.0","url":"https://example.invalid/maven/alpha-1.0.jar","sha1":"0000000000000000000000000000000000000000","size":1024}"#;
        let repeated = std::iter::repeat(library)
            .take(MAX_LIBRARIES + 1)
            .collect::<Vec<_>>()
            .join(",");
        let document = format!(
            r#"{{"id":"fabric-loader-0.16.10-1.21.1","inheritsFrom":"1.21.1","mainClass":"{FABRIC_MAIN}","libraries":[{repeated}]}}"#
        );
        assert_eq!(
            rejected(fabric_own_pin(document.as_bytes()), document.as_bytes()),
            LoaderProfileError::TooManyLibraries
        );
    }

    #[test]
    fn nesting_past_the_reader_depth_limit_is_malformed_json() {
        let mut document = "[".repeat(MAX_JSON_DEPTH + 2);
        document.push_str("null");
        document.push_str(&"]".repeat(MAX_JSON_DEPTH + 2));
        assert_eq!(
            rejected(fabric_own_pin(document.as_bytes()), document.as_bytes()),
            LoaderProfileError::MalformedJson {
                offset: MAX_JSON_DEPTH + 1
            }
        );
    }
}
