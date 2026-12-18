//! Read-only discovery of a MultiMC-family instance.
//!
//! The module reads the two files every reviewed Prism and MultiMC release
//! writes at the instance root, validates them against the reviewed contract and
//! walks the game directory without following links. Every refusal carries a
//! typed reason; nothing here writes, copies or repairs.

use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    fs::{self, Metadata, OpenOptions},
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

/// Largest metadata file accepted, in bytes.
pub(crate) const MAX_METADATA_BYTES: u64 = 256 * 1024;

/// Largest component list accepted.
const MAX_COMPONENTS: usize = 256;

/// Largest component field accepted, in bytes.
pub(crate) const MAX_COMPONENT_FIELD_BYTES: usize = 128;

/// Largest instance display name accepted, in bytes.
pub(crate) const MAX_DISPLAY_NAME_BYTES: usize = 256;

/// Largest number of directory entries one discovery may visit.
const MAX_SCAN_ENTRIES: usize = 65_536;

/// Largest number of save directories one discovery may record.
const MAX_WORLDS: usize = 4_096;

/// Component identifier that carries the declared game version.
pub(crate) const MINECRAFT_UID: &str = "net.minecraft";

/// Instance settings file written by Prism and MultiMC.
const INSTANCE_CONFIG: &str = "instance.cfg";

/// Component map written by Prism and MultiMC.
const COMPONENT_MAP: &str = "mmc-pack.json";

/// Top-level names that must be directories when present.
const MAPPED_DIRECTORIES: [&str; 8] = [
    "mods",
    "config",
    "defaultconfigs",
    "kubejs",
    "resourcepacks",
    "shaderpacks",
    "saves",
    "screenshots",
];

/// Which MultiMC-family launcher wrote the instance layout.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LauncherShape {
    /// Prism writes a visible `minecraft` game directory.
    Prism,
    /// MultiMC writes a hidden `.minecraft` game directory.
    MultiMc,
}

/// The conventional game directory an instance resolved to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GameDirectory {
    /// Visible `minecraft` directory, the reviewed Prism layout.
    Minecraft,
    /// Hidden `.minecraft` directory, the reviewed MultiMC layout.
    DotMinecraft,
}

impl GameDirectory {
    /// The on-disk folder name, relative to the instance root.
    pub fn folder_name(self) -> &'static str {
        match self {
            GameDirectory::Minecraft => "minecraft",
            GameDirectory::DotMinecraft => ".minecraft",
        }
    }
}

/// One component entry from `mmc-pack.json`, in declared order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceComponent {
    /// Component identifier such as `net.minecraft`.
    ///
    /// Validated at the boundary as a safe path component: bounded ASCII
    /// without separators, reserved device names or a trailing dot or space.
    pub uid: String,
    /// Declared component version string, absent when the launcher wrote only a
    /// resolved version.
    ///
    /// When present, validated at the boundary as a safe path component: bounded
    /// ASCII without separators, reserved device names or a trailing dot or
    /// space.
    pub version: Option<String>,
    /// Resolved version the launcher cached, when it wrote one.
    ///
    /// Validated at the boundary the same way as [`SourceComponent::version`].
    pub cached_version: Option<String>,
}

/// Window size declared by the instance, before later validation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WindowSize {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// Settings the instance declares and that discovery records without judging.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceSettings {
    /// Requested heap size in MiB, when the instance overrides memory.
    pub memory_mib: Option<u32>,
    /// Requested window size, when the instance overrides it.
    pub window: Option<WindowSize>,
    /// Whether the instance asks to launch maximized.
    pub launch_maximized: bool,
    /// Optional join-server address, exactly as declared.
    pub server_address: Option<String>,
    /// Whether a regular `options.txt` is present in the game directory.
    pub options_file: bool,
}

/// Number of mapped regular files and directories found in the game directory.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CategoryCounts {
    /// Regular files under `mods`.
    pub mods: usize,
    /// Regular files under `config`.
    pub config: usize,
    /// Regular files under `defaultconfigs`.
    pub default_configs: usize,
    /// Regular files under `kubejs`.
    pub kubejs: usize,
    /// Regular files under `resourcepacks`.
    pub resource_packs: usize,
    /// Regular files under `shaderpacks`.
    pub shader_packs: usize,
    /// Directories directly under `saves`.
    pub worlds: usize,
    /// Regular files under `screenshots`.
    pub screenshots: usize,
}

/// Sibling entries whose names differ only by letter case.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CaseCollision {
    /// Colliding paths relative to the game directory, in sorted order.
    pub paths: Vec<String>,
}

/// One validated instance directory, ready for the preview slice.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceInstance {
    /// Launcher layout inferred from the game directory name.
    pub shape: LauncherShape,
    /// Instance name exactly as declared, before later trimming.
    ///
    /// Bounded in length and free of control characters. It is never used to
    /// build a filesystem path.
    pub display_name: String,
    /// Game version declared by the `net.minecraft` component.
    pub version: String,
    /// All components in declared order.
    pub components: Vec<SourceComponent>,
    /// Game directory the instance resolved to.
    pub game_directory: GameDirectory,
    /// Mapped content found in the game directory.
    pub categories: CategoryCounts,
    /// Every regular file under `mods`, as rendered relative paths in sorted
    /// order.
    ///
    /// The pure preview checks these names against the destination path rules,
    /// so it can list a refused mod by name and reconcile `categories.mods`
    /// with what publication accepts without reopening the source.
    pub mod_files: Vec<String>,
    /// World folders directly under `saves`, as rendered names in sorted order.
    ///
    /// The preview offers these names for per-world opt-in: a selected name is
    /// copied as its own tree instead of the whole `saves` directory. Names are
    /// rendered like [`SourceInstance::mod_files`], so a name that is not valid
    /// UTF-8 is escaped rather than collapsed.
    pub world_names: Vec<String>,
    /// Sibling entries that differ only by letter case.
    ///
    /// Recorded during the scan so the pure preview can list the collisions the
    /// copy step will refuse without opening the source again.
    pub case_collisions: Vec<CaseCollision>,
    /// Recorded settings, including ones migration may omit.
    pub settings: SourceSettings,
}

/// Why a directory could not be accepted as a migration source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DiscoveryError {
    /// The selected path does not exist.
    RootMissing,
    /// The selected path could not be inspected.
    RootUnreadable,
    /// The selected path is a link or reparse point.
    RootLinked,
    /// An ancestor of the selected path is a link or reparse point.
    RootAncestorLinked,
    /// The selected path is not a directory.
    RootNotDirectory,
    /// A required metadata file is absent.
    MetadataMissing {
        /// File name relative to the instance root.
        file: &'static str,
    },
    /// A required metadata file could not be read.
    MetadataUnreadable {
        /// File name relative to the instance root.
        file: &'static str,
    },
    /// A required metadata file exceeds the size bound.
    MetadataOversized {
        /// File name relative to the instance root.
        file: &'static str,
    },
    /// A metadata file ended before its declared length.
    MetadataTruncated {
        /// File name relative to the instance root.
        file: &'static str,
    },
    /// A metadata file is a link or reparse point.
    MetadataLinked {
        /// File name relative to the instance root.
        file: &'static str,
    },
    /// A metadata file is not in the reviewed format.
    MetadataInvalid {
        /// File name relative to the instance root.
        file: &'static str,
        /// Which part of the format failed.
        reason: &'static str,
    },
    /// `instance.cfg` has no `InstanceType`.
    MissingInstanceType,
    /// `instance.cfg` declares an instance type other than `OneSix`.
    UnsupportedInstanceType {
        /// Declared instance type.
        instance_type: String,
    },
    /// `instance.cfg` has no `name`.
    MissingName,
    /// A declared setting cannot be parsed.
    InvalidSetting {
        /// Setting key that failed.
        key: &'static str,
    },
    /// `mmc-pack.json` has no `net.minecraft` component.
    MissingMinecraftComponent,
    /// `mmc-pack.json` declares one component more than once.
    DuplicateComponent {
        /// Repeated component identifier.
        uid: String,
    },
    /// A component field is empty, oversized or not printable ASCII.
    InvalidComponent {
        /// Field that failed, `uid`, `version` or `cachedVersion`.
        field: &'static str,
    },
    /// `mmc-pack.json` declares more components than reviewed.
    TooManyComponents,
    /// `mmc-pack.json` uses a format version other than 1.
    UnsupportedFormatVersion {
        /// Declared format version.
        format_version: u32,
    },
    /// `IntendedVersion` disagrees with the `net.minecraft` component.
    VersionDisagreement {
        /// Version declared by `IntendedVersion`.
        declared: String,
        /// Version declared by the component.
        component: String,
    },
    /// Neither `minecraft` nor `.minecraft` exists.
    MissingGameDirectory,
    /// Both `minecraft` and `.minecraft` exist, so the layout is ambiguous.
    AmbiguousGameDirectory,
    /// The game directory is a link or reparse point.
    GameDirectoryLinked {
        /// Folder name that is linked.
        directory: &'static str,
    },
    /// The game directory exists but is not a directory.
    GameDirectoryNotDirectory {
        /// Folder name that is not a directory.
        directory: &'static str,
    },
    /// The game directory could not be inspected.
    GameDirectoryUnreadable {
        /// Folder name that could not be inspected.
        directory: &'static str,
    },
    /// The game directory contains a link or reparse point.
    LinkedEntry {
        /// Path relative to the game directory.
        path: String,
    },
    /// The game directory contains a special file or an unsupported world entry.
    UnsupportedEntry {
        /// Path relative to the game directory.
        path: String,
    },
    /// A directory entry could not be inspected.
    UnreadableEntry {
        /// Path relative to the game directory.
        path: String,
    },
    /// The walk visited more entries than reviewed.
    ScanLimitExceeded,
    /// `saves` holds more world directories than reviewed.
    TooManyWorlds,
}

impl std::fmt::Display for DiscoveryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DiscoveryError::RootMissing => formatter.write_str("the instance path does not exist"),
            DiscoveryError::RootUnreadable => {
                formatter.write_str("the instance path is unreadable")
            }
            DiscoveryError::RootLinked => {
                formatter.write_str("the instance path is a link or reparse point")
            }
            DiscoveryError::RootAncestorLinked => {
                formatter.write_str("an ancestor of the instance path is a link or reparse point")
            }
            DiscoveryError::RootNotDirectory => {
                formatter.write_str("the instance path is not a directory")
            }
            DiscoveryError::MetadataMissing { file } => write!(formatter, "{file} is missing"),
            DiscoveryError::MetadataUnreadable { file } => {
                write!(formatter, "{file} is unreadable")
            }
            DiscoveryError::MetadataOversized { file } => write!(formatter, "{file} is too large"),
            DiscoveryError::MetadataTruncated { file } => write!(formatter, "{file} is truncated"),
            DiscoveryError::MetadataLinked { file } => {
                write!(formatter, "{file} is a link or reparse point")
            }
            DiscoveryError::MetadataInvalid { file, reason } => {
                write!(formatter, "{file} is not a valid instance file: {reason}")
            }
            DiscoveryError::MissingInstanceType => {
                formatter.write_str("instance.cfg does not declare InstanceType")
            }
            DiscoveryError::UnsupportedInstanceType { instance_type } => {
                write!(formatter, "instance type {instance_type} is not supported")
            }
            DiscoveryError::MissingName => {
                formatter.write_str("instance.cfg does not declare a name")
            }
            DiscoveryError::InvalidSetting { key } => {
                write!(formatter, "instance.cfg setting {key} is invalid")
            }
            DiscoveryError::MissingMinecraftComponent => {
                formatter.write_str("mmc-pack.json does not declare net.minecraft")
            }
            DiscoveryError::DuplicateComponent { uid } => {
                write!(formatter, "mmc-pack.json declares {uid} more than once")
            }
            DiscoveryError::InvalidComponent { field } => {
                write!(formatter, "mmc-pack.json component {field} is invalid")
            }
            DiscoveryError::TooManyComponents => {
                formatter.write_str("mmc-pack.json declares too many components")
            }
            DiscoveryError::UnsupportedFormatVersion { format_version } => {
                write!(
                    formatter,
                    "mmc-pack.json format {format_version} is not supported"
                )
            }
            DiscoveryError::VersionDisagreement {
                declared,
                component,
            } => write!(
                formatter,
                "instance.cfg declares version {declared} but mmc-pack.json declares {component}"
            ),
            DiscoveryError::MissingGameDirectory => {
                formatter.write_str("the instance has neither minecraft nor .minecraft")
            }
            DiscoveryError::AmbiguousGameDirectory => {
                formatter.write_str("the instance has both minecraft and .minecraft")
            }
            DiscoveryError::GameDirectoryLinked { directory } => {
                write!(formatter, "{directory} is a link or reparse point")
            }
            DiscoveryError::GameDirectoryNotDirectory { directory } => {
                write!(formatter, "{directory} is not a directory")
            }
            DiscoveryError::GameDirectoryUnreadable { directory } => {
                write!(formatter, "{directory} is unreadable")
            }
            DiscoveryError::LinkedEntry { path } => {
                write!(formatter, "{path} is a link or reparse point")
            }
            DiscoveryError::UnsupportedEntry { path } => {
                write!(formatter, "{path} is not a supported entry")
            }
            DiscoveryError::UnreadableEntry { path } => write!(formatter, "{path} is unreadable"),
            DiscoveryError::ScanLimitExceeded => {
                formatter.write_str("the game directory holds too many entries")
            }
            DiscoveryError::TooManyWorlds => {
                formatter.write_str("the game directory holds too many worlds")
            }
        }
    }
}

impl std::error::Error for DiscoveryError {}

/// Discover one Prism or MultiMC instance selected by the user.
///
/// The path is the instance folder itself, not the enclosing launcher
/// directory. Every read is bounded and read-only; a refusal never writes.
pub fn discover(root: &Path) -> Result<SourceInstance, DiscoveryError> {
    // Normalize away a trailing `.` or separator before either check. The
    // metadata check would otherwise follow `linked/.` to the link's target
    // while `Path::ancestors` dropped the `.` and never inspected `linked`.
    // Discovery and scanning then use the same normalized path.
    let normalized = root.components().collect::<PathBuf>();
    let root = if normalized.as_os_str().is_empty() {
        Path::new(".")
    } else {
        normalized.as_path()
    };
    let root_metadata = match fs::symlink_metadata(root) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(DiscoveryError::RootMissing);
        }
        Err(_) => return Err(DiscoveryError::RootUnreadable),
    };
    if is_link(&root_metadata) {
        return Err(DiscoveryError::RootLinked);
    }
    if !root_metadata.is_dir() {
        return Err(DiscoveryError::RootNotDirectory);
    }
    reject_linked_ancestors(root)?;

    let config_bytes = read_metadata(root, INSTANCE_CONFIG)?;
    let values = parse_instance_config(&config_bytes)?;
    match values.get("InstanceType").map(String::as_str) {
        Some("OneSix") => {}
        Some(instance_type) => {
            return Err(DiscoveryError::UnsupportedInstanceType {
                instance_type: instance_type.to_owned(),
            });
        }
        None => return Err(DiscoveryError::MissingInstanceType),
    }
    let display_name = values
        .get("name")
        .cloned()
        .ok_or(DiscoveryError::MissingName)?;
    if !valid_display_name(&display_name) {
        return Err(DiscoveryError::MetadataInvalid {
            file: INSTANCE_CONFIG,
            reason: "the instance name is invalid",
        });
    }
    let mut settings = source_settings(&values)?;

    let pack_bytes = read_metadata(root, COMPONENT_MAP)?;
    let pack: PackFile = serde_json::from_slice(&pack_bytes).map_err(|error| {
        if error.is_eof() {
            DiscoveryError::MetadataTruncated {
                file: COMPONENT_MAP,
            }
        } else {
            DiscoveryError::MetadataInvalid {
                file: COMPONENT_MAP,
                reason: "the component map is not in the reviewed format",
            }
        }
    })?;
    if pack.format_version != 1 {
        return Err(DiscoveryError::UnsupportedFormatVersion {
            format_version: pack.format_version,
        });
    }
    if pack.components.len() > MAX_COMPONENTS {
        return Err(DiscoveryError::TooManyComponents);
    }

    let mut components = Vec::with_capacity(pack.components.len());
    let mut seen = BTreeSet::new();
    for component in pack.components {
        if !valid_component_field(&component.uid) {
            return Err(DiscoveryError::InvalidComponent { field: "uid" });
        }
        if let Some(version) = component.version.as_deref() {
            if !valid_component_field(version) {
                return Err(DiscoveryError::InvalidComponent { field: "version" });
            }
        } else if component.uid == MINECRAFT_UID {
            // Only the game component carries the declared game version.
            return Err(DiscoveryError::InvalidComponent { field: "version" });
        }
        if component
            .cached_version
            .as_deref()
            .is_some_and(|cached| !valid_component_field(cached))
        {
            return Err(DiscoveryError::InvalidComponent {
                field: "cachedVersion",
            });
        }
        if !seen.insert(component.uid.clone()) {
            return Err(DiscoveryError::DuplicateComponent { uid: component.uid });
        }
        components.push(SourceComponent {
            uid: component.uid,
            version: component.version,
            cached_version: component.cached_version,
        });
    }
    let minecraft = components
        .iter()
        .find(|component| component.uid == MINECRAFT_UID)
        .ok_or(DiscoveryError::MissingMinecraftComponent)?;
    let version = minecraft
        .version
        .clone()
        .ok_or(DiscoveryError::InvalidComponent { field: "version" })?;
    let declared = values
        .get("IntendedVersion")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty());
    if let Some(declared) = declared {
        if declared != version.as_str() {
            return Err(DiscoveryError::VersionDisagreement {
                declared: declared.to_owned(),
                component: version,
            });
        }
    }

    let (game_directory, game_path) = resolve_game_directory(root)?;
    let scanned = scan(&game_path)?;
    settings.options_file = scanned.options_file;

    Ok(SourceInstance {
        shape: shape(game_directory),
        display_name,
        version,
        components,
        game_directory,
        categories: scanned.categories,
        mod_files: scanned.mod_files,
        world_names: scanned.world_names,
        case_collisions: scanned.case_collisions,
        settings,
    })
}

/// Reject a selected path that resolves through a linked ancestor.
///
/// `symlink_metadata` on the root only describes the final name, so an instance
/// selected below a linked directory would otherwise be followed. Walk the
/// ancestors that already exist and refuse when any of them is a link or
/// reparse point. The walk stops at the volume root, which is the one ancestor
/// discovery does not validate as part of the selection.
fn reject_linked_ancestors(root: &Path) -> Result<(), DiscoveryError> {
    for ancestor in root.ancestors().skip(1) {
        if ancestor.as_os_str().is_empty() || ancestor.parent().is_none() {
            break;
        }
        let metadata = match fs::symlink_metadata(ancestor) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(DiscoveryError::RootMissing);
            }
            Err(_) => return Err(DiscoveryError::RootUnreadable),
        };
        if is_link(&metadata) {
            return Err(DiscoveryError::RootAncestorLinked);
        }
    }
    Ok(())
}

fn shape(game_directory: GameDirectory) -> LauncherShape {
    match game_directory {
        GameDirectory::Minecraft => LauncherShape::Prism,
        GameDirectory::DotMinecraft => LauncherShape::MultiMc,
    }
}

/// Read one bounded metadata file without following links.
fn read_metadata(root: &Path, file: &'static str) -> Result<Vec<u8>, DiscoveryError> {
    let path = root.join(file);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(DiscoveryError::MetadataMissing { file });
        }
        Err(_) => return Err(DiscoveryError::MetadataUnreadable { file }),
    };
    if is_link(&metadata) {
        return Err(DiscoveryError::MetadataLinked { file });
    }
    if !metadata.is_file() {
        return Err(DiscoveryError::MetadataInvalid {
            file,
            reason: "the path is not a regular file",
        });
    }
    if metadata.len() > MAX_METADATA_BYTES {
        return Err(DiscoveryError::MetadataOversized { file });
    }

    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NONBLOCK keeps a FIFO swapped in after the check from blocking the
        // open; O_NOFOLLOW refuses a link swapped in at the same point.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT opens a link itself instead of its target.
        options.custom_flags(0x0020_0000);
    }
    let handle = options
        .open(&path)
        .map_err(|_| DiscoveryError::MetadataUnreadable { file })?;

    // Re-check the object the handle actually points at: the path may have been
    // swapped between the metadata check above and this open.
    let opened = handle
        .metadata()
        .map_err(|_| DiscoveryError::MetadataUnreadable { file })?;
    if is_link(&opened) {
        return Err(DiscoveryError::MetadataLinked { file });
    }
    if !opened.is_file() {
        return Err(DiscoveryError::MetadataInvalid {
            file,
            reason: "the path is not a regular file",
        });
    }
    if opened.len() > MAX_METADATA_BYTES {
        return Err(DiscoveryError::MetadataOversized { file });
    }

    let mut bytes = Vec::new();
    let mut reader = handle.take(MAX_METADATA_BYTES + 1);
    if reader.read_to_end(&mut bytes).is_err() {
        return Err(DiscoveryError::MetadataUnreadable { file });
    }
    if bytes.len() as u64 > MAX_METADATA_BYTES {
        return Err(DiscoveryError::MetadataOversized { file });
    }
    if (bytes.len() as u64) < opened.len() {
        return Err(DiscoveryError::MetadataTruncated { file });
    }
    Ok(bytes)
}

fn parse_instance_config(bytes: &[u8]) -> Result<BTreeMap<String, String>, DiscoveryError> {
    let invalid = |reason: &'static str| DiscoveryError::MetadataInvalid {
        file: INSTANCE_CONFIG,
        reason,
    };
    let text = std::str::from_utf8(bytes).map_err(|_| invalid("the file is not valid UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut values = BTreeMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if trimmed.starts_with('[') {
            if !trimmed.ends_with(']') {
                return Err(invalid("a section header is not closed"));
            }
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| invalid("a line is not a key/value pair"))?;
        let key = key.trim();
        if key.is_empty() {
            return Err(invalid("a key is empty"));
        }
        let value = decode_ini_value(value).map_err(invalid)?;
        if values.insert(key.to_owned(), value).is_some() {
            return Err(invalid("a key is declared more than once"));
        }
    }
    Ok(values)
}

/// Decode the string representation `QSettings` writes into `instance.cfg`.
///
/// Prism writes the file through Qt's `QSettings` INI backend, which quotes a
/// value containing `,`, `;`, `=` or surrounding spaces and escapes quotes,
/// backslashes and control characters. A plain value is kept exactly as
/// written, including its surrounding whitespace, because the preview owns
/// trimming. An escape that cannot be decoded is refused rather than repaired.
fn decode_ini_value(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim_start_matches([' ', '\t']);
    if !trimmed.starts_with('"') && !trimmed.contains('\\') {
        return Ok(raw.to_owned());
    }

    let mut decoded = String::with_capacity(trimmed.len());
    let mut chars = trimmed.chars().peekable();
    let mut quoted = false;
    while let Some(ch) = chars.next() {
        match ch {
            '"' => quoted = !quoted,
            '\\' => {
                let escape = chars.next().ok_or("a value ends in an escape")?;
                match escape {
                    'a' => decoded.push('\u{7}'),
                    'b' => decoded.push('\u{8}'),
                    'f' => decoded.push('\u{c}'),
                    'n' => decoded.push('\n'),
                    'r' => decoded.push('\r'),
                    't' => decoded.push('\t'),
                    'v' => decoded.push('\u{b}'),
                    '"' => decoded.push('"'),
                    '?' => decoded.push('?'),
                    '\'' => decoded.push('\''),
                    '\\' => decoded.push('\\'),
                    // MultiMC writes a `#` in an instance name as `\#`; accept
                    // it as the literal character instead of refusing the file.
                    '#' => decoded.push('#'),
                    'x' => {
                        let mut value = 0u32;
                        let mut digits = 0;
                        while let Some(digit) = chars.peek().and_then(|next| next.to_digit(16)) {
                            chars.next();
                            value = value
                                .checked_mul(16)
                                .and_then(|value| value.checked_add(digit))
                                .ok_or("a hex escape is too large")?;
                            digits += 1;
                        }
                        if digits == 0 {
                            return Err("a hex escape has no digits");
                        }
                        decoded
                            .push(char::from_u32(value).ok_or("a hex escape is not a character")?);
                    }
                    '0'..='7' => {
                        let mut value = escape.to_digit(8).expect("octal digit");
                        for _ in 0..2 {
                            match chars.peek().and_then(|next| next.to_digit(8)) {
                                Some(digit) => {
                                    chars.next();
                                    value = value.wrapping_mul(8).wrapping_add(digit);
                                }
                                None => break,
                            }
                        }
                        decoded.push(
                            char::from_u32(value).ok_or("an octal escape is not a character")?,
                        );
                    }
                    '\n' | '\r' => {}
                    _ => return Err("a value holds an unknown escape"),
                }
            }
            _ => decoded.push(ch),
        }
    }
    if quoted {
        return Err("a quoted value is not closed");
    }
    Ok(decoded)
}

fn source_settings(values: &BTreeMap<String, String>) -> Result<SourceSettings, DiscoveryError> {
    let memory_mib = if flag(values, "OverrideMemory")? {
        Some(
            number(values, "MaxMemAlloc")?
                .ok_or(DiscoveryError::InvalidSetting { key: "MaxMemAlloc" })?,
        )
    } else {
        None
    };
    let override_window = flag(values, "OverrideWindow")?;
    let window = if override_window {
        Some(WindowSize {
            width: number(values, "MinecraftWinWidth")?.ok_or(DiscoveryError::InvalidSetting {
                key: "MinecraftWinWidth",
            })?,
            height: number(values, "MinecraftWinHeight")?.ok_or(
                DiscoveryError::InvalidSetting {
                    key: "MinecraftWinHeight",
                },
            )?,
        })
    } else {
        None
    };
    let server_address = values
        .get("JoinServerOnLaunchAddress")
        .filter(|value| !value.trim().is_empty())
        .cloned();
    Ok(SourceSettings {
        memory_mib,
        window,
        // Prism ignores the local maximize value unless the window override is
        // active, so an inactive value is not an instance request.
        launch_maximized: override_window && flag(values, "LaunchMaximized")?,
        server_address,
        options_file: false,
    })
}

fn flag(values: &BTreeMap<String, String>, key: &'static str) -> Result<bool, DiscoveryError> {
    match values.get(key).map(|value| value.trim()) {
        None => Ok(false),
        Some("true") | Some("1") => Ok(true),
        Some("false") | Some("0") => Ok(false),
        Some(_) => Err(DiscoveryError::InvalidSetting { key }),
    }
}

fn number(
    values: &BTreeMap<String, String>,
    key: &'static str,
) -> Result<Option<u32>, DiscoveryError> {
    match values.get(key) {
        None => Ok(None),
        Some(value) => value
            .trim()
            .parse::<u32>()
            .map(Some)
            .map_err(|_| DiscoveryError::InvalidSetting { key }),
    }
}

fn valid_component_field(value: &str) -> bool {
    is_safe_path_component(value) && value.len() <= MAX_COMPONENT_FIELD_BYTES
}

/// Whether a component field may safely become one filesystem leaf.
///
/// Mirrors the reviewed rule in `crates/compat/src/lib.rs`: bounded ASCII from
/// a conservative set, no trailing dot or space and no reserved DOS device name.
/// The byte-length ceiling here is [`MAX_COMPONENT_FIELD_BYTES`].
fn is_safe_path_component(value: &str) -> bool {
    !value.is_empty()
        && value.is_ascii()
        && !value.ends_with(['.', ' '])
        && !reserved_device_name(value)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._+- ()[]".contains(&byte))
}

fn reserved_device_name(name: &str) -> bool {
    let stem = name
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

fn valid_display_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_DISPLAY_NAME_BYTES
        && !value.chars().any(char::is_control)
}

fn resolve_game_directory(root: &Path) -> Result<(GameDirectory, PathBuf), DiscoveryError> {
    let visible = inspect_game_directory(root, "minecraft")?;
    let hidden = inspect_game_directory(root, ".minecraft")?;
    match (visible, hidden) {
        (Some(_), Some(_)) => Err(DiscoveryError::AmbiguousGameDirectory),
        (Some(path), None) => Ok((GameDirectory::Minecraft, path)),
        (None, Some(path)) => Ok((GameDirectory::DotMinecraft, path)),
        (None, None) => Err(DiscoveryError::MissingGameDirectory),
    }
}

fn inspect_game_directory(
    root: &Path,
    directory: &'static str,
) -> Result<Option<PathBuf>, DiscoveryError> {
    let path = root.join(directory);
    match fs::symlink_metadata(&path) {
        Ok(metadata) => {
            if is_link(&metadata) {
                return Err(DiscoveryError::GameDirectoryLinked { directory });
            }
            if !metadata.is_dir() {
                return Err(DiscoveryError::GameDirectoryNotDirectory { directory });
            }
            Ok(Some(path))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(DiscoveryError::GameDirectoryUnreadable { directory }),
    }
}

fn scan(game: &Path) -> Result<Scanned, DiscoveryError> {
    scan_bounded(game, MAX_SCAN_ENTRIES, MAX_WORLDS)
}

/// Everything one bounded walk of the game directory records.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Scanned {
    /// Mapped content found in the game directory.
    pub(crate) categories: CategoryCounts,
    /// Whether a regular `options.txt` is present.
    pub(crate) options_file: bool,
    /// Sibling entries that differ only by letter case.
    pub(crate) case_collisions: Vec<CaseCollision>,
    /// Regular files under `mods`, as rendered relative paths in sorted order.
    pub(crate) mod_files: Vec<String>,
    /// World folders directly under `saves`, as rendered names in sorted order.
    pub(crate) world_names: Vec<String>,
}

/// Collect at most `limit` entries, refusing as soon as one more is pulled.
///
/// The cap is applied while pulling, so a hostile listing is never fully
/// collected or sorted before the refusal. Exactly one entry past the limit is
/// inspected, which is how the overflow is detected.
pub(crate) fn collect_bounded_names<T>(
    entries: impl IntoIterator<Item = Result<T, DiscoveryError>>,
    limit: usize,
) -> Result<Vec<T>, DiscoveryError> {
    let mut names = Vec::new();
    for entry in entries {
        if names.len() == limit {
            return Err(DiscoveryError::ScanLimitExceeded);
        }
        names.push(entry?);
    }
    Ok(names)
}

/// Bounded traversal shared with the tests, which exercise the limits without
/// materialising tens of thousands of entries.
pub(crate) fn scan_bounded(
    game: &Path,
    max_entries: usize,
    max_worlds: usize,
) -> Result<Scanned, DiscoveryError> {
    let mut counts = CategoryCounts::default();
    let mut options_file = false;
    let mut case_collisions = Vec::new();
    let mut mod_files = Vec::new();
    let mut world_names = Vec::new();
    let mut visited = 0usize;
    let mut stack = vec![game.to_path_buf()];

    while let Some(directory) = stack.pop() {
        // Re-check the directory at open time: it may have been replaced after it
        // was pushed. std exposes no handle-based directory iteration, so this
        // revalidation is the closest available equivalent to re-checking a handle.
        let directory_metadata =
            fs::symlink_metadata(&directory).map_err(|_| DiscoveryError::UnreadableEntry {
                path: relative(game, &directory),
            })?;
        if is_link(&directory_metadata) {
            return Err(DiscoveryError::LinkedEntry {
                path: relative(game, &directory),
            });
        }
        if !directory_metadata.is_dir() {
            return Err(DiscoveryError::UnsupportedEntry {
                path: relative(game, &directory),
            });
        }

        // Apply the entry cap while enumerating, so a hostile directory is never
        // fully materialised or sorted before the bound fires.
        let listing = fs::read_dir(&directory).map_err(|_| DiscoveryError::UnreadableEntry {
            path: relative(game, &directory),
        })?;
        // Re-check the directory once its handle is open. `ReadDir` exposes no
        // handle in std, and children must still be addressed by pathname, so
        // this narrows the window where a directory is replaced by a link but
        // cannot close it. A link swapped in after this check can still redirect
        // the child `symlink_metadata` calls below to another tree.
        let opened_metadata =
            fs::symlink_metadata(&directory).map_err(|_| DiscoveryError::UnreadableEntry {
                path: relative(game, &directory),
            })?;
        if is_link(&opened_metadata) {
            return Err(DiscoveryError::LinkedEntry {
                path: relative(game, &directory),
            });
        }
        let directory_path = relative(game, &directory);
        let mut names = collect_bounded_names(
            listing.map(|entry| {
                entry
                    .map(|entry| entry.file_name())
                    .map_err(|_| DiscoveryError::UnreadableEntry {
                        path: directory_path.clone(),
                    })
            }),
            max_entries.saturating_sub(visited),
        )?;
        visited += names.len();
        names.sort();
        case_collisions.extend(case_collision_groups(game, &directory, &names));

        for name in names {
            let path = directory.join(&name);
            let relative = relative(game, &path);
            let metadata =
                fs::symlink_metadata(&path).map_err(|_| DiscoveryError::UnreadableEntry {
                    path: relative.clone(),
                })?;
            if is_link(&metadata) {
                return Err(DiscoveryError::LinkedEntry { path: relative });
            }
            if !metadata.is_file() && !metadata.is_dir() {
                return Err(DiscoveryError::UnsupportedEntry { path: relative });
            }
            let suffix = path.strip_prefix(game).unwrap_or(&path);
            let depth = suffix.components().count();
            let first = first_name(suffix);
            let depth_one = if depth == 1 { first } else { None };
            if depth_one.is_some_and(mapped_directory) && !metadata.is_dir() {
                return Err(DiscoveryError::UnsupportedEntry { path: relative });
            }
            if depth_one.is_some_and(|name| name == OsStr::new("options.txt"))
                && !metadata.is_file()
            {
                return Err(DiscoveryError::UnsupportedEntry { path: relative });
            }
            let world = depth == 2 && first.is_some_and(|name| name == OsStr::new("saves"));
            if metadata.is_dir() {
                if world {
                    counts.worlds += 1;
                    if counts.worlds > max_worlds {
                        return Err(DiscoveryError::TooManyWorlds);
                    }
                    world_names.push(
                        relative
                            .strip_prefix("saves/")
                            .unwrap_or(&relative)
                            .to_owned(),
                    );
                }
                stack.push(path);
                continue;
            }
            if world {
                return Err(DiscoveryError::UnsupportedEntry { path: relative });
            }
            if let Some(first) = first {
                if first == OsStr::new("mods") {
                    counts.mods += 1;
                    mod_files.push(relative);
                } else if first == OsStr::new("config") {
                    counts.config += 1;
                } else if first == OsStr::new("defaultconfigs") {
                    counts.default_configs += 1;
                } else if first == OsStr::new("kubejs") {
                    counts.kubejs += 1;
                } else if first == OsStr::new("resourcepacks") {
                    counts.resource_packs += 1;
                } else if first == OsStr::new("shaderpacks") {
                    counts.shader_packs += 1;
                } else if first == OsStr::new("screenshots") {
                    counts.screenshots += 1;
                } else if first == OsStr::new("options.txt") {
                    options_file = true;
                }
            }
        }
    }

    mod_files.sort();
    world_names.sort();
    Ok(Scanned {
        categories: counts,
        options_file,
        case_collisions,
        mod_files,
        world_names,
    })
}

/// Group sibling names that collide when compared case-insensitively.
pub(crate) fn case_collision_groups(
    game: &Path,
    directory: &Path,
    names: &[OsString],
) -> Vec<CaseCollision> {
    let mut folded: BTreeMap<Vec<u8>, Vec<&OsStr>> = BTreeMap::new();
    for name in names {
        folded
            .entry(collision_key(name.as_os_str()))
            .or_default()
            .push(name.as_os_str());
    }
    let mut collisions = Vec::new();
    for group in folded.into_values() {
        if group.len() > 1 {
            collisions.push(CaseCollision {
                paths: group
                    .into_iter()
                    .map(|name| relative(game, &directory.join(name)))
                    .collect(),
            });
        }
    }
    collisions
}

/// A lossless, case-folded key for one sibling name.
///
/// A name that is valid UTF-8 is folded with `str::to_lowercase`, so `A.jar`
/// and `a.jar` stay in one group. A name that is not valid UTF-8 is keyed by
/// its native encoded bytes with a distinct prefix and ASCII-only folding, so
/// two names differing only in an unrepresentable byte are never collapsed into
/// one U+FFFD key. The prefix keeps the two key spaces disjoint.
fn collision_key(name: &OsStr) -> Vec<u8> {
    let mut key = Vec::with_capacity(name.len() + 1);
    match name.to_str() {
        Some(text) => {
            key.push(0);
            key.extend_from_slice(text.to_lowercase().as_bytes());
        }
        None => {
            key.push(1);
            key.extend(
                name.as_encoded_bytes()
                    .iter()
                    .map(|byte| byte.to_ascii_lowercase()),
            );
        }
    }
    key
}

/// The first component of a relative path, when it is an ordinary name.
fn first_name(path: &Path) -> Option<&OsStr> {
    match path.components().next() {
        Some(Component::Normal(name)) => Some(name),
        _ => None,
    }
}

fn mapped_directory(name: &OsStr) -> bool {
    MAPPED_DIRECTORIES
        .iter()
        .any(|mapped| name == OsStr::new(mapped))
}

#[cfg(windows)]
fn relative(base: &Path, path: &Path) -> String {
    let suffix = path.strip_prefix(base).unwrap_or(path);
    // Windows names are UTF-16; the encoded form is WTF-8 with `\` separators.
    // Rewrite the separator byte before rendering so an escape we add cannot be
    // confused with a separator.
    let bytes = suffix
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .map(|&byte| if byte == b'\\' { b'/' } else { byte })
        .collect::<Vec<_>>();
    escape_invalid_utf8(&bytes)
}

#[cfg(not(windows))]
fn relative(base: &Path, path: &Path) -> String {
    // Native separators are already `/`; do not rewrite a literal backslash
    // inside a single Unix component, which is a legal file name.
    let suffix = path.strip_prefix(base).unwrap_or(path);
    escape_invalid_utf8(suffix.as_os_str().as_encoded_bytes())
}

/// Render native path bytes without collapsing distinct names together.
///
/// Valid UTF-8 is copied verbatim. Every byte of an invalid sequence is rendered
/// as `\xNN`, so two names that differ only in an unrepresentable byte produce
/// different text instead of one U+FFFD spelling.
pub(crate) fn escape_invalid_utf8(bytes: &[u8]) -> String {
    let mut rendered = String::with_capacity(bytes.len());
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(valid) => {
                rendered.push_str(valid);
                return rendered;
            }
            Err(error) => {
                let (valid, invalid) = rest.split_at(error.valid_up_to());
                rendered.push_str(std::str::from_utf8(valid).expect("valid UTF-8 prefix"));
                let length = error.error_len().unwrap_or(invalid.len());
                for byte in &invalid[..length] {
                    rendered.push_str(&format!("\\x{byte:02X}"));
                }
                rest = &invalid[length..];
            }
        }
    }
}

/// Whether a metadata record is a link or Windows reparse point.
fn is_link(metadata: &Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PackFile {
    format_version: u32,
    components: Vec<ComponentFile>,
}

#[derive(Deserialize)]
struct ComponentFile {
    uid: String,
    version: Option<String>,
    #[serde(rename = "cachedVersion")]
    cached_version: Option<String>,
}
