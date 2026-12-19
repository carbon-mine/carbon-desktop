//! Bounded, read-only metadata reader for server and proxy plugin jars.
//!
//! The reader inspects `plugin.yml`, `paper-plugin.yml` and `fabric.mod.json`
//! without extracting the archive, loading classes or opening a socket. Every
//! input is treated as untrusted: archive sizes, entry counts, entry names and
//! descriptor syntax are all checked before the corresponding data is used.
//! Descriptor names are selected exactly, and only ordinary files at the
//! archive root count: case variants, directories and nested copies are not
//! descriptors.
//!
//! The YAML subset is deliberately small. It accepts top-level scalars, block
//! lists and flat flow lists for the descriptor keys Carbon needs, and returns
//! [`PluginJarError::UnsupportedDescriptorSyntax`] for anchors, aliases, tags,
//! tabs, flow maps and other constructs it cannot read unambiguously.
//!
//! No other plugin metadata format is read. Velocity, BungeeCord and NeoForge
//! descriptors are not parsed: a jar that carries only those is reported as
//! [`PluginJarError::MissingDescriptor`].

use crate::valid_path;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    fs::OpenOptions,
    io::{Cursor, Read, Seek},
    path::Path,
};
use zip::{read::ZipFile, ZipArchive};

/// Largest jar accepted, in bytes.
pub const MAX_JAR_BYTES: u64 = 64 * 1024 * 1024;
/// Largest archive entry accepted, in bytes.
pub const MAX_ENTRY_BYTES: u64 = 1024 * 1024;
/// Largest metadata descriptor accepted, in bytes.
pub const MAX_DESCRIPTOR_BYTES: u64 = MAX_ENTRY_BYTES;
/// Largest number of entries an archive may record.
pub const MAX_ARCHIVE_ENTRIES: usize = 64;
/// Largest number of metadata-looking entries an archive may contain.
pub const MAX_METADATA_DESCRIPTORS: usize = 64;

const BUKKIT_DESCRIPTOR: &str = "plugin.yml";
const PAPER_DESCRIPTOR: &str = "paper-plugin.yml";
const FABRIC_DESCRIPTOR: &str = "fabric.mod.json";
const READ_CHUNK: usize = 64 * 1024;
const MAX_PLUGIN_ID_BYTES: usize = 64;
const MAX_VERSION_BYTES: usize = 128;
const MAX_MAIN_BYTES: usize = 256;
const MAX_SCALAR_BYTES: usize = 256;
const MAX_LIST_ITEMS: usize = 64;
const MAX_INDENT: usize = 64;
const MAX_LINE_BYTES: usize = 4096;
const MAX_LINES: usize = 4096;

/// Metadata read from the descriptors in a plugin jar.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PluginJarMetadata {
    /// Lowercase hex SHA-256 of the complete jar bytes.
    pub sha256: String,
    /// Bukkit/Spigot-style `plugin.yml` metadata, when present.
    pub bukkit: Option<BukkitPluginDescriptor>,
    /// Paper-style `paper-plugin.yml` metadata, when present.
    pub paper: Option<PaperPluginDescriptor>,
    /// Fabric `fabric.mod.json` metadata, when present.
    pub fabric: Option<FabricModDescriptor>,
}

/// Metadata from a Bukkit/Spigot `plugin.yml`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BukkitPluginDescriptor {
    /// Plugin name.
    pub name: String,
    /// Plugin version.
    pub version: String,
    /// Optional Bukkit API version.
    pub api_version: Option<String>,
    /// Main plugin class.
    pub main: String,
    /// Hard dependencies.
    pub depend: Vec<String>,
    /// Optional dependencies.
    pub softdepend: Vec<String>,
    /// Plugins that must load after this one.
    pub loadbefore: Vec<String>,
}

/// Explicit `required` declaration on a Paper dependency.
///
/// The three states stay distinct: an omitted key is recorded as
/// [`RequiredDeclaration::Omitted`] and is never treated as `true`, as
/// `false`, or as a compatibility verdict.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequiredDeclaration {
    /// The dependency declared `required: true`.
    True,
    /// The dependency declared `required: false`.
    False,
    /// The dependency did not declare `required`.
    Omitted,
}

/// One entry under `dependencies.server` or `dependencies.bootstrap` in a
/// Paper descriptor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaperDependency {
    /// Dependency plugin name.
    pub name: String,
    /// The explicit `required` declaration, or [`RequiredDeclaration::Omitted`].
    pub required: RequiredDeclaration,
}

/// Metadata from a Paper `paper-plugin.yml`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaperPluginDescriptor {
    /// Plugin name.
    pub name: String,
    /// Plugin version.
    pub version: String,
    /// Optional Paper API version.
    pub api_version: Option<String>,
    /// Main plugin class, when the plugin has one.
    pub main: Option<String>,
    /// Bootstrapper class, when the plugin has one.
    pub bootstrapper: Option<String>,
    /// Legacy hard dependencies.
    pub depend: Vec<String>,
    /// Legacy optional dependencies.
    pub softdepend: Vec<String>,
    /// Legacy load-before list.
    pub loadbefore: Vec<String>,
    /// Dependencies from `dependencies.server`, with their `required`
    /// declarations.
    pub server_dependencies: Vec<PaperDependency>,
    /// Dependencies from `dependencies.bootstrap`, with their `required`
    /// declarations.
    pub bootstrap_dependencies: Vec<PaperDependency>,
}

/// Metadata from a Fabric `fabric.mod.json`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FabricModDescriptor {
    /// Mod schema version. Only version 1 is understood.
    pub schema_version: u32,
    /// Mod id.
    pub id: String,
    /// Mod version.
    pub version: String,
    /// Optional display name.
    pub name: Option<String>,
    /// Raw `environment` declaration, when present.
    ///
    /// Preserved exactly as written; see [`FabricEnvironment`]. It is
    /// metadata evidence only and never validates runnability or selects a
    /// host environment.
    pub environment: Option<FabricEnvironment>,
    /// Entrypoint lists keyed by their declared name, with list order preserved.
    pub entrypoints: BTreeMap<String, Vec<FabricEntrypoint>>,
    /// Dependency identifiers keyed by their dependency kind.
    pub depends: BTreeMap<String, Vec<String>>,
    /// Incompatibility ranges declared under `breaks`, keyed by dependency
    /// identifier.
    ///
    /// Kept distinct from [`FabricModDescriptor::conflicts`]: the pinned
    /// Fabric loader treats the two declarations separately. Each range keeps
    /// its declared string-or-array form and array order, and is retained as
    /// written without evaluating satisfaction.
    pub breaks: BTreeMap<String, FabricRange>,
    /// Incompatibility ranges declared under `conflicts`, keyed by dependency
    /// identifier.
    ///
    /// Kept distinct from [`FabricModDescriptor::breaks`].
    pub conflicts: BTreeMap<String, FabricRange>,
}

/// One Fabric schema v1 entrypoint declaration, retained as metadata.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(untagged)]
pub enum FabricEntrypoint {
    /// String shorthand for an entrypoint using the default adapter.
    Simple(String),
    /// Explicit object form. Its value is interpreted by the named adapter.
    Adapter {
        /// Adapter name, defaulting to `default` when omitted in the object.
        #[serde(default = "default_fabric_adapter")]
        adapter: String,
        /// The adapter-specific entrypoint value.
        value: String,
    },
}

fn default_fabric_adapter() -> String {
    "default".to_owned()
}

/// Reason a plugin jar could not be inspected.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PluginJarError {
    /// The path does not have a `.jar` extension.
    NotAJar,
    /// The file could not be opened or read.
    UnreadableJar,
    /// The path is not a regular file.
    NotARegularFile,
    /// The jar is larger than [`MAX_JAR_BYTES`].
    JarTooLarge,
    /// The archive records more than [`MAX_ARCHIVE_ENTRIES`] entries.
    ArchiveEntryCountExceeded,
    /// An archive entry is larger than [`MAX_ENTRY_BYTES`].
    EntryTooLarge,
    /// More than [`MAX_METADATA_DESCRIPTORS`] entries look like metadata.
    MetadataDescriptorCountExceeded,
    /// Two entries share a name, ignoring ASCII case.
    DuplicateEntryName,
    /// An entry name failed the safe-relative-path check.
    UnsupportedEntryPath,
    /// A descriptor entry is encrypted.
    EncryptedEntry,
    /// A descriptor entry is a symbolic link or another special file.
    LinkedEntry,
    /// The archive is malformed or has overlapping entries.
    InvalidArchive,
    /// No supported descriptor is present.
    MissingDescriptor,
    /// A descriptor entry exceeds [`MAX_DESCRIPTOR_BYTES`]; the label is the
    /// descriptor name.
    DescriptorTooLarge(&'static str),
    /// A descriptor is not valid UTF-8; the label is the descriptor name.
    DescriptorNotUtf8(&'static str),
    /// A descriptor is not valid for its format; the label is the descriptor
    /// name.
    InvalidDescriptor(&'static str),
    /// The descriptor used YAML the reader refuses to interpret. The label is
    /// the descriptor name and the number is the 1-based line.
    UnsupportedDescriptorSyntax(&'static str, usize),
    /// The same descriptor key appears twice; the label is the descriptor name.
    DuplicateDescriptorKey(&'static str, String),
    /// A required descriptor field is missing.
    MissingDescriptorField(&'static str, &'static str),
    /// A descriptor field has an invalid value.
    InvalidDescriptorValue(&'static str, &'static str),
    /// A `fabric.mod.json` declares a schema version other than 1.
    UnsupportedSchemaVersion(u32),
}

impl fmt::Display for PluginJarError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAJar => write!(formatter, "path does not have a .jar extension"),
            Self::UnreadableJar => write!(formatter, "plugin jar could not be opened or read"),
            Self::NotARegularFile => write!(formatter, "plugin jar is not a regular file"),
            Self::JarTooLarge => write!(
                formatter,
                "plugin jar exceeds the {} MiB limit",
                MAX_JAR_BYTES / (1024 * 1024)
            ),
            Self::ArchiveEntryCountExceeded => write!(
                formatter,
                "plugin jar records more than {MAX_ARCHIVE_ENTRIES} entries"
            ),
            Self::EntryTooLarge => write!(
                formatter,
                "plugin jar contains an entry larger than {} MiB",
                MAX_ENTRY_BYTES / (1024 * 1024)
            ),
            Self::MetadataDescriptorCountExceeded => write!(
                formatter,
                "plugin jar contains more than {MAX_METADATA_DESCRIPTORS} metadata descriptors"
            ),
            Self::DuplicateEntryName => write!(formatter, "plugin jar has duplicate entry names"),
            Self::UnsupportedEntryPath => {
                write!(formatter, "plugin jar has an unsafe entry name")
            }
            Self::EncryptedEntry => write!(formatter, "plugin descriptor entry is encrypted"),
            Self::LinkedEntry => write!(
                formatter,
                "plugin descriptor entry is a link or special file"
            ),
            Self::InvalidArchive => write!(formatter, "plugin jar is not a valid archive"),
            Self::MissingDescriptor => write!(
                formatter,
                "plugin jar has no plugin.yml, paper-plugin.yml or fabric.mod.json"
            ),
            Self::DescriptorTooLarge(label) => {
                write!(formatter, "{label} exceeds the 1 MiB descriptor limit")
            }
            Self::DescriptorNotUtf8(label) => write!(formatter, "{label} is not valid UTF-8"),
            Self::InvalidDescriptor(label) => {
                write!(formatter, "{label} is not valid for its format")
            }
            Self::UnsupportedDescriptorSyntax(label, line) => {
                write!(formatter, "{label} uses unsupported syntax at line {line}")
            }
            Self::DuplicateDescriptorKey(label, key) => {
                write!(formatter, "{label} declares the key {key:?} more than once")
            }
            Self::MissingDescriptorField(label, field) => {
                write!(formatter, "{label} is missing the required field {field:?}")
            }
            Self::InvalidDescriptorValue(label, field) => {
                write!(formatter, "{label} has an invalid value for {field:?}")
            }
            Self::UnsupportedSchemaVersion(version) => {
                write!(
                    formatter,
                    "fabric.mod.json schema version {version} is not supported"
                )
            }
        }
    }
}

impl std::error::Error for PluginJarError {}

/// Inspects a plugin jar stored on disk.
///
/// The file is opened without following symbolic links, must be a regular file
/// and is rejected when its size exceeds [`MAX_JAR_BYTES`].
pub fn inspect_jar_file(path: &Path) -> Result<PluginJarMetadata, PluginJarError> {
    if !path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("jar"))
    {
        return Err(PluginJarError::NotAJar);
    }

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
        use std::path::{Component, Prefix};
        if !matches!(
            path.components().next(),
            Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        ) {
            return Err(PluginJarError::UnreadableJar);
        }
        options.custom_flags(0x0020_0000);
    }

    let mut file = options
        .open(path)
        .map_err(|_| PluginJarError::UnreadableJar)?;
    let metadata = file.metadata().map_err(|_| PluginJarError::UnreadableJar)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(PluginJarError::UnreadableJar);
        }
    }
    if !metadata.is_file() {
        return Err(PluginJarError::NotARegularFile);
    }
    ensure_jar_size(metadata.len())?;

    let mut data = Vec::with_capacity(metadata.len() as usize);
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; READ_CHUNK];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|_| PluginJarError::UnreadableJar)?;
        if read == 0 {
            break;
        }
        data.extend_from_slice(&buffer[..read]);
        if data.len() as u64 > MAX_JAR_BYTES {
            return Err(PluginJarError::JarTooLarge);
        }
        hasher.update(&buffer[..read]);
    }

    inspect(&data, hex::encode(hasher.finalize()))
}

/// Inspects plugin jar bytes already in memory.
pub fn inspect_jar_bytes(data: &[u8]) -> Result<PluginJarMetadata, PluginJarError> {
    ensure_jar_size(data.len() as u64)?;
    inspect(data, hex::encode(Sha256::digest(data)))
}

fn inspect(data: &[u8], sha256: String) -> Result<PluginJarMetadata, PluginJarError> {
    let mut archive = open_archive(data)?;
    let mut names = BTreeSet::new();
    let mut slots: [Option<usize>; 3] = [None; 3];
    let mut candidates = 0usize;

    for index in 0..archive.len() {
        let (name, is_directory) = {
            let entry = archive
                .by_index_raw(index)
                .map_err(|_| PluginJarError::InvalidArchive)?;
            archive_entry_name(&entry)?
        };

        // Names stay folded for duplicate detection: entries that differ only
        // in case, or only by a trailing slash, are aliases and must not hide
        // each other. Descriptor selection below is exact instead.
        if !names.insert(name.to_ascii_lowercase()) {
            return Err(PluginJarError::DuplicateEntryName);
        }
        if descriptor_slot(&name).is_some() || is_metadata_like(&name) {
            candidates += 1;
            if candidates > MAX_METADATA_DESCRIPTORS {
                return Err(PluginJarError::MetadataDescriptorCountExceeded);
            }
        }
        if let Some(slot) = descriptor_slot(&name).filter(|_| !is_directory) {
            slots[slot] = Some(index);
        }
    }

    if slots.iter().all(Option::is_none) {
        return Err(PluginJarError::MissingDescriptor);
    }

    let bukkit = match slots[0] {
        Some(index) => {
            let bytes = read_descriptor(&mut archive, index, BUKKIT_DESCRIPTOR)?;
            let text = std::str::from_utf8(&bytes)
                .map_err(|_| PluginJarError::DescriptorNotUtf8(BUKKIT_DESCRIPTOR))?;
            Some(build_bukkit(parse_yaml(text, BUKKIT_DESCRIPTOR)?)?)
        }
        None => None,
    };
    let paper = match slots[1] {
        Some(index) => {
            let bytes = read_descriptor(&mut archive, index, PAPER_DESCRIPTOR)?;
            let text = std::str::from_utf8(&bytes)
                .map_err(|_| PluginJarError::DescriptorNotUtf8(PAPER_DESCRIPTOR))?;
            Some(build_paper(parse_yaml(text, PAPER_DESCRIPTOR)?)?)
        }
        None => None,
    };
    let fabric = match slots[2] {
        Some(index) => {
            let bytes = read_descriptor(&mut archive, index, FABRIC_DESCRIPTOR)?;
            Some(build_fabric(&bytes)?)
        }
        None => None,
    };

    Ok(PluginJarMetadata {
        sha256,
        bukkit,
        paper,
        fabric,
    })
}

fn open_archive(data: &[u8]) -> Result<ZipArchive<Cursor<&[u8]>>, PluginJarError> {
    ensure_jar_size(data.len() as u64)?;
    let mut archive =
        ZipArchive::new(Cursor::new(data)).map_err(|_| PluginJarError::InvalidArchive)?;
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(PluginJarError::ArchiveEntryCountExceeded);
    }
    for index in 0..archive.len() {
        let entry = archive
            .by_index_raw(index)
            .map_err(|_| PluginJarError::InvalidArchive)?;
        if entry.size() > MAX_ENTRY_BYTES {
            return Err(PluginJarError::EntryTooLarge);
        }
    }
    if archive.has_duplicate_names() {
        return Err(PluginJarError::DuplicateEntryName);
    }
    if archive.offset() != 0 {
        return Err(PluginJarError::InvalidArchive);
    }
    if archive
        .has_overlapping_entries()
        .map_err(|_| PluginJarError::InvalidArchive)?
    {
        return Err(PluginJarError::InvalidArchive);
    }
    Ok(archive)
}

fn ensure_jar_size(size: u64) -> Result<(), PluginJarError> {
    if size > MAX_JAR_BYTES {
        return Err(PluginJarError::JarTooLarge);
    }
    Ok(())
}

fn is_metadata_like(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".yml") || lower.ends_with(".yaml")
}

/// Jar entry names follow the shared instance-path rule except for `$`, which
/// compiled classes legitimately use for nested and anonymous classes. The
/// substitution keeps every other shape check of [`valid_path`].
fn valid_entry_name(name: &str) -> bool {
    valid_path(name) || (name.contains('$') && valid_path(&name.replace('$', "_")))
}

fn descriptor_slot(name: &str) -> Option<usize> {
    if name == BUKKIT_DESCRIPTOR {
        Some(0)
    } else if name == PAPER_DESCRIPTOR {
        Some(1)
    } else if name == FABRIC_DESCRIPTOR {
        Some(2)
    } else {
        None
    }
}

/// Returns the normalized entry name and whether the entry is a directory.
fn archive_entry_name<R: Read + ?Sized>(
    entry: &ZipFile<'_, R>,
) -> Result<(String, bool), PluginJarError> {
    let raw =
        std::str::from_utf8(entry.name_raw()).map_err(|_| PluginJarError::UnsupportedEntryPath)?;
    let name = raw.strip_suffix('/').unwrap_or(raw);
    if !valid_entry_name(name) {
        return Err(PluginJarError::UnsupportedEntryPath);
    }
    if entry.encrypted() {
        return Err(PluginJarError::EncryptedEntry);
    }
    let mode = entry.unix_mode().unwrap_or_default() & 0o170000;
    if !matches!(mode, 0 | 0o040000 | 0o100000) {
        return Err(PluginJarError::LinkedEntry);
    }
    let is_directory = entry.is_dir() || mode == 0o040000;
    Ok((name.to_owned(), is_directory))
}

fn read_descriptor<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
    label: &'static str,
) -> Result<Vec<u8>, PluginJarError> {
    let declared = {
        let entry = archive
            .by_index_raw(index)
            .map_err(|_| PluginJarError::InvalidArchive)?;
        entry.size()
    };
    if declared > MAX_DESCRIPTOR_BYTES {
        return Err(PluginJarError::DescriptorTooLarge(label));
    }

    let mut entry = archive
        .by_index(index)
        .map_err(|_| PluginJarError::InvalidArchive)?;
    let mut bytes = Vec::new();
    Read::take(&mut entry, MAX_DESCRIPTOR_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| PluginJarError::InvalidArchive)?;
    if bytes.len() as u64 > MAX_DESCRIPTOR_BYTES {
        return Err(PluginJarError::DescriptorTooLarge(label));
    }
    Ok(bytes)
}

#[derive(Default)]
struct YamlMetadata {
    name: Option<String>,
    version: Option<String>,
    api_version: Option<String>,
    main: Option<String>,
    bootstrapper: Option<String>,
    depend: Vec<String>,
    softdepend: Vec<String>,
    loadbefore: Vec<String>,
    server_dependencies: Vec<PaperDependency>,
    bootstrap_dependencies: Vec<PaperDependency>,
}

#[derive(Clone, Copy)]
enum RowKind {
    Blank,
    Comment,
    Sequence,
    Entry,
}

fn classify_row(raw: &str) -> RowKind {
    let trimmed = raw.trim_start();
    if trimmed.is_empty() {
        return RowKind::Blank;
    }
    if trimmed.starts_with('#') {
        return RowKind::Comment;
    }
    if is_sequence_marker(trimmed) {
        return RowKind::Sequence;
    }
    RowKind::Entry
}

fn is_sequence_marker(content: &str) -> bool {
    content.starts_with('-') && matches!(content.as_bytes().get(1), None | Some(b' ') | Some(b'\t'))
}

fn next_content_row(rows: &[(usize, usize, &str)], start: usize) -> usize {
    let mut index = start;
    while index < rows.len() {
        match classify_row(rows[index].2) {
            RowKind::Blank | RowKind::Comment => index += 1,
            _ => break,
        }
    }
    index
}

fn skip_block(rows: &[(usize, usize, &str)], index: &mut usize, same_indent_sequences: bool) {
    let base = rows[*index].1;
    *index += 1;
    while *index < rows.len() {
        let (_, indent, raw) = rows[*index];
        match classify_row(raw) {
            RowKind::Blank | RowKind::Comment => *index += 1,
            RowKind::Sequence if same_indent_sequences && indent == base => *index += 1,
            _ if indent > base => *index += 1,
            _ => break,
        }
    }
}

fn ensure_no_block(
    rows: &[(usize, usize, &str)],
    start: usize,
    label: &'static str,
) -> Result<(), PluginJarError> {
    let next = next_content_row(rows, start);
    if next < rows.len() && rows[next].1 > 0 {
        return Err(unsupported(label, rows[next].0));
    }
    Ok(())
}

fn parse_yaml(text: &str, label: &'static str) -> Result<YamlMetadata, PluginJarError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut rows = Vec::new();
    for (number, raw) in text.lines().enumerate() {
        let line = number + 1;
        if line > MAX_LINES || raw.len() > MAX_LINE_BYTES || raw.contains('\t') {
            return Err(unsupported(label, line));
        }
        let indent = raw.len() - raw.trim_start_matches(' ').len();
        if indent > MAX_INDENT {
            return Err(unsupported(label, line));
        }
        if has_unsupported_indicator(raw) {
            return Err(unsupported(label, line));
        }
        rows.push((line, indent, raw));
    }

    let mut index = 0usize;
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut metadata = YamlMetadata::default();

    while index < rows.len() {
        let (line, indent, raw) = rows[index];
        match classify_row(raw) {
            RowKind::Blank | RowKind::Comment => {
                index += 1;
                continue;
            }
            RowKind::Sequence | RowKind::Entry if indent != 0 => {
                return Err(unsupported(label, line));
            }
            RowKind::Sequence => return Err(unsupported(label, line)),
            RowKind::Entry => {}
        }

        let content = strip_comment(&raw[indent..]).trim_end();
        if content.is_empty() {
            return Err(unsupported(label, line));
        }
        let (key, rest) = split_entry(content).ok_or_else(|| unsupported(label, line))?;
        let key = validate_key(label, line, key)?;
        if !seen.insert(key) {
            return Err(PluginJarError::DuplicateDescriptorKey(
                label,
                key.to_owned(),
            ));
        }
        let rest = rest.trim_start();

        match key {
            "name" => metadata.name = take_scalar(&rows, &mut index, rest, label, line)?,
            "version" => metadata.version = take_scalar(&rows, &mut index, rest, label, line)?,
            "api-version" => {
                metadata.api_version = take_scalar(&rows, &mut index, rest, label, line)?;
            }
            "main" => metadata.main = take_scalar(&rows, &mut index, rest, label, line)?,
            "bootstrapper" => {
                metadata.bootstrapper = take_scalar(&rows, &mut index, rest, label, line)?;
            }
            "depend" => metadata.depend = consume_list(label, &rows, &mut index, rest, line)?,
            "softdepend" => {
                metadata.softdepend = consume_list(label, &rows, &mut index, rest, line)?;
            }
            "loadbefore" => {
                metadata.loadbefore = consume_list(label, &rows, &mut index, rest, line)?;
            }
            "dependencies" if label == PAPER_DESCRIPTOR => {
                let (server, bootstrap) =
                    parse_paper_dependencies(label, &rows, &mut index, rest, line)?;
                metadata.server_dependencies = server;
                metadata.bootstrap_dependencies = bootstrap;
            }
            _ => skip_block(&rows, &mut index, rest.is_empty()),
        }
    }

    Ok(metadata)
}

fn take_scalar(
    rows: &[(usize, usize, &str)],
    index: &mut usize,
    rest: &str,
    label: &'static str,
    line: usize,
) -> Result<Option<String>, PluginJarError> {
    let value = parse_scalar(label, line, rest)?;
    *index += 1;
    ensure_no_block(rows, *index, label)?;
    Ok(value)
}

fn consume_list(
    label: &'static str,
    rows: &[(usize, usize, &str)],
    index: &mut usize,
    rest: &str,
    line: usize,
) -> Result<Vec<String>, PluginJarError> {
    let mut values = Vec::new();
    if !rest.is_empty() {
        if rest.starts_with('[') {
            values = parse_flow_list(label, line, rest)?;
        } else {
            values.push(parse_scalar(label, line, rest)?.ok_or_else(|| unsupported(label, line))?);
        }
        *index += 1;
        ensure_no_block(rows, *index, label)?;
        return Ok(values);
    }

    *index += 1;
    while *index < rows.len() {
        let (row_line, indent, raw) = rows[*index];
        match classify_row(raw) {
            RowKind::Blank | RowKind::Comment => *index += 1,
            RowKind::Sequence => {
                let content = strip_comment(&raw[indent..]).trim();
                let item = content
                    .strip_prefix('-')
                    .ok_or_else(|| unsupported(label, row_line))?
                    .trim_start();
                let item = parse_scalar(label, row_line, item)?
                    .ok_or_else(|| unsupported(label, row_line))?;
                values.push(item);
                if values.len() > MAX_LIST_ITEMS {
                    return Err(unsupported(label, row_line));
                }
                *index += 1;
            }
            RowKind::Entry => break,
        }
    }
    Ok(values)
}

fn parse_paper_dependencies(
    label: &'static str,
    rows: &[(usize, usize, &str)],
    index: &mut usize,
    rest: &str,
    line: usize,
) -> Result<(Vec<PaperDependency>, Vec<PaperDependency>), PluginJarError> {
    if !rest.is_empty() {
        return Err(unsupported(label, line));
    }

    let mut dependencies: (Vec<PaperDependency>, Vec<PaperDependency>) = (Vec::new(), Vec::new());
    let mut seen_sections = BTreeSet::new();
    *index += 1;

    'block: while *index < rows.len() {
        let (row_line, indent, raw) = rows[*index];
        match classify_row(raw) {
            RowKind::Blank | RowKind::Comment => *index += 1,
            RowKind::Sequence => return Err(unsupported(label, row_line)),
            RowKind::Entry if indent == 0 => break 'block,
            RowKind::Entry if indent == 2 => {
                let content = strip_comment(&raw[indent..]).trim();
                let (key, value) =
                    split_entry(content).ok_or_else(|| unsupported(label, row_line))?;
                let key = validate_key(label, row_line, key)?;
                if !seen_sections.insert(key) {
                    return Err(PluginJarError::DuplicateDescriptorKey(
                        label,
                        key.to_owned(),
                    ));
                }
                let value = value.trim_start();
                if !value.is_empty() {
                    return Err(unsupported(label, row_line));
                }
                let section = match key {
                    "server" => &mut dependencies.0,
                    "bootstrap" => &mut dependencies.1,
                    _ => return Err(unsupported(label, row_line)),
                };
                *index += 1;
                while *index < rows.len() {
                    let (block_line, block_indent, block_raw) = rows[*index];
                    match classify_row(block_raw) {
                        RowKind::Blank | RowKind::Comment => *index += 1,
                        RowKind::Sequence => return Err(unsupported(label, block_line)),
                        RowKind::Entry if block_indent == 4 => {
                            let content = strip_comment(&block_raw[block_indent..]).trim();
                            let (element, options) = split_entry(content)
                                .ok_or_else(|| unsupported(label, block_line))?;
                            let element = validate_key(label, block_line, element)?;
                            validate_plugin_id(label, "dependencies", element)?;
                            if section.iter().any(|dependency| dependency.name == element) {
                                return Err(PluginJarError::DuplicateDescriptorKey(
                                    label,
                                    element.to_owned(),
                                ));
                            }
                            let options = options.trim_start();
                            if !options.is_empty() {
                                return Err(unsupported(label, block_line));
                            }
                            let mut required = RequiredDeclaration::Omitted;
                            let mut required_declared = false;
                            let mut option_indent: Option<usize> = None;
                            *index += 1;
                            while *index < rows.len() {
                                let (option_line, indent, option_raw) = rows[*index];
                                match classify_row(option_raw) {
                                    RowKind::Blank | RowKind::Comment => *index += 1,
                                    RowKind::Sequence => {
                                        return Err(unsupported(label, option_line));
                                    }
                                    RowKind::Entry if indent > 4 => {
                                        match option_indent {
                                            Some(expected) if expected != indent => {
                                                return Err(unsupported(label, option_line));
                                            }
                                            Some(_) => {}
                                            None => option_indent = Some(indent),
                                        }
                                        let content = strip_comment(&option_raw[indent..]).trim();
                                        let (option, value) = split_entry(content)
                                            .ok_or_else(|| unsupported(label, option_line))?;
                                        let option = validate_key(label, option_line, option)?;
                                        let value = value.trim_start();
                                        if value.is_empty() || !valid_text(value) {
                                            return Err(unsupported(label, option_line));
                                        }
                                        if option == "required" {
                                            if required_declared {
                                                return Err(
                                                    PluginJarError::DuplicateDescriptorKey(
                                                        label,
                                                        option.to_owned(),
                                                    ),
                                                );
                                            }
                                            required_declared = true;
                                            required = parse_required_declaration(label, value)?;
                                        }
                                        *index += 1;
                                    }
                                    _ => break,
                                }
                            }
                            section.push(PaperDependency {
                                name: element.to_owned(),
                                required,
                            });
                            if section.len() > MAX_LIST_ITEMS {
                                return Err(unsupported(label, block_line));
                            }
                        }
                        _ => break,
                    }
                }
            }
            RowKind::Entry => return Err(unsupported(label, row_line)),
        }
    }

    Ok(dependencies)
}

/// Reads the boolean literal after `required:`. Only the bare lowercase
/// literals are understood; anything else is a malformed declaration.
fn parse_required_declaration(
    label: &'static str,
    value: &str,
) -> Result<RequiredDeclaration, PluginJarError> {
    match value {
        "true" => Ok(RequiredDeclaration::True),
        "false" => Ok(RequiredDeclaration::False),
        _ => Err(PluginJarError::InvalidDescriptorValue(label, "required")),
    }
}

fn build_bukkit(yaml: YamlMetadata) -> Result<BukkitPluginDescriptor, PluginJarError> {
    let name = require(BUKKIT_DESCRIPTOR, "name", yaml.name)?;
    let version = require(BUKKIT_DESCRIPTOR, "version", yaml.version)?;
    let main = require(BUKKIT_DESCRIPTOR, "main", yaml.main)?;
    validate_plugin_id(BUKKIT_DESCRIPTOR, "name", &name)?;
    validate_version(BUKKIT_DESCRIPTOR, "version", &version)?;
    validate_main(BUKKIT_DESCRIPTOR, "main", &main)?;
    if let Some(api_version) = yaml.api_version.as_deref() {
        validate_version(BUKKIT_DESCRIPTOR, "api-version", api_version)?;
    }
    validate_dependencies(BUKKIT_DESCRIPTOR, "depend", &yaml.depend)?;
    validate_dependencies(BUKKIT_DESCRIPTOR, "softdepend", &yaml.softdepend)?;
    validate_dependencies(BUKKIT_DESCRIPTOR, "loadbefore", &yaml.loadbefore)?;

    Ok(BukkitPluginDescriptor {
        name,
        version,
        api_version: yaml.api_version,
        main,
        depend: yaml.depend,
        softdepend: yaml.softdepend,
        loadbefore: yaml.loadbefore,
    })
}

fn build_paper(yaml: YamlMetadata) -> Result<PaperPluginDescriptor, PluginJarError> {
    let name = require(PAPER_DESCRIPTOR, "name", yaml.name)?;
    let version = require(PAPER_DESCRIPTOR, "version", yaml.version)?;
    validate_plugin_id(PAPER_DESCRIPTOR, "name", &name)?;
    validate_version(PAPER_DESCRIPTOR, "version", &version)?;
    if yaml.main.is_none() && yaml.bootstrapper.is_none() {
        return Err(PluginJarError::MissingDescriptorField(
            PAPER_DESCRIPTOR,
            "main",
        ));
    }
    if let Some(main) = yaml.main.as_deref() {
        validate_main(PAPER_DESCRIPTOR, "main", main)?;
    }
    if let Some(bootstrapper) = yaml.bootstrapper.as_deref() {
        validate_main(PAPER_DESCRIPTOR, "bootstrapper", bootstrapper)?;
    }
    if let Some(api_version) = yaml.api_version.as_deref() {
        validate_version(PAPER_DESCRIPTOR, "api-version", api_version)?;
    }
    validate_dependencies(PAPER_DESCRIPTOR, "depend", &yaml.depend)?;
    validate_dependencies(PAPER_DESCRIPTOR, "softdepend", &yaml.softdepend)?;
    validate_dependencies(PAPER_DESCRIPTOR, "loadbefore", &yaml.loadbefore)?;
    validate_paper_dependencies(PAPER_DESCRIPTOR, "server", &yaml.server_dependencies)?;
    validate_paper_dependencies(PAPER_DESCRIPTOR, "bootstrap", &yaml.bootstrap_dependencies)?;

    Ok(PaperPluginDescriptor {
        name,
        version,
        api_version: yaml.api_version,
        main: yaml.main,
        bootstrapper: yaml.bootstrapper,
        depend: yaml.depend,
        softdepend: yaml.softdepend,
        loadbefore: yaml.loadbefore,
        server_dependencies: yaml.server_dependencies,
        bootstrap_dependencies: yaml.bootstrap_dependencies,
    })
}

#[derive(Deserialize)]
struct FabricMetadata {
    #[serde(rename = "schemaVersion")]
    schema_version: u32,
    id: String,
    version: String,
    name: Option<String>,
    environment: Option<FabricEnvironment>,
    #[serde(default)]
    entrypoints: BTreeMap<String, Vec<FabricEntrypoint>>,
    #[serde(default)]
    depends: BTreeMap<String, FabricRange>,
    #[serde(default)]
    breaks: BTreeMap<String, FabricRange>,
    #[serde(default)]
    conflicts: BTreeMap<String, FabricRange>,
}

/// A Fabric dependency range: either one predicate string or an array of
/// predicate strings.
///
/// The declared form is preserved. A single string stays
/// [`FabricRange::Single`], and an array stays [`FabricRange::Multiple`] in
/// declared order, including duplicates and an empty array. The text is
/// retained as written; predicates are never evaluated for satisfaction here.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(untagged)]
pub enum FabricRange {
    /// One predicate string.
    Single(String),
    /// An array of predicate strings, preserved in order.
    Multiple(Vec<String>),
}

impl FabricRange {
    fn values(&self) -> &[String] {
        match self {
            Self::Single(value) => std::slice::from_ref(value),
            Self::Multiple(values) => values,
        }
    }
}

/// A Fabric `environment` declaration, preserved exactly as written.
///
/// Fabric Loader 0.20.1 accepts only a single case-insensitive string:
/// `""` or `"*"` means universal, `"client"` and `"server"` select an
/// environment, and anything else is rejected. The wiki schema v1 page also
/// advertises an array, which the loader does not accept. Both forms are kept
/// verbatim, including casing, empty or wildcard strings and array order, as
/// metadata evidence only: this does not validate that a mod can run in any
/// environment. Defaulting and evaluation belong to a later compatibility
/// layer.
///
/// JSON `null` is treated as absent (`None`), matching [`Option`]; Fabric
/// Loader rejects it. Any other non-string, non-array value (number, boolean,
/// object, or an array containing non-strings) fails the whole descriptor as
/// [`PluginJarError::InvalidDescriptor`].
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(untagged)]
pub enum FabricEnvironment {
    /// The string form accepted by Fabric Loader.
    Single(String),
    /// The array form advertised by the wiki schema, preserved in order.
    Multiple(Vec<String>),
}

fn build_fabric(bytes: &[u8]) -> Result<FabricModDescriptor, PluginJarError> {
    let metadata: FabricMetadata = serde_json::from_slice(bytes)
        .map_err(|_| PluginJarError::InvalidDescriptor(FABRIC_DESCRIPTOR))?;
    if metadata.schema_version != 1 {
        return Err(PluginJarError::UnsupportedSchemaVersion(
            metadata.schema_version,
        ));
    }
    validate_plugin_id(FABRIC_DESCRIPTOR, "id", &metadata.id)?;
    validate_version(FABRIC_DESCRIPTOR, "version", &metadata.version)?;
    if let Some(name) = metadata.name.as_deref() {
        if !valid_text(name) {
            return Err(PluginJarError::InvalidDescriptorValue(
                FABRIC_DESCRIPTOR,
                "name",
            ));
        }
    }

    let entrypoints = metadata.entrypoints;
    let invalid_entrypoints =
        || PluginJarError::InvalidDescriptorValue(FABRIC_DESCRIPTOR, "entrypoints");
    if entrypoints.len() > MAX_LIST_ITEMS {
        return Err(invalid_entrypoints());
    }
    for (name, values) in &entrypoints {
        if !valid_text(name) || values.len() > MAX_LIST_ITEMS {
            return Err(invalid_entrypoints());
        }
        for value in values {
            match value {
                FabricEntrypoint::Simple(value) => {
                    validate_main(FABRIC_DESCRIPTOR, "entrypoints", value)?;
                }
                FabricEntrypoint::Adapter { adapter, value } => {
                    // An adapter can use syntax other than a Java class/member name.
                    if !valid_text(adapter) || !valid_text(value) {
                        return Err(invalid_entrypoints());
                    }
                }
            }
        }
    }

    validate_fabric_ranges("depends", &metadata.depends)?;
    validate_fabric_ranges("breaks", &metadata.breaks)?;
    validate_fabric_ranges("conflicts", &metadata.conflicts)?;

    let depends = metadata
        .depends
        .into_iter()
        .map(|(kind, values)| (kind, values.values().to_vec()))
        .collect();

    Ok(FabricModDescriptor {
        schema_version: metadata.schema_version,
        id: metadata.id,
        version: metadata.version,
        name: metadata.name,
        environment: metadata.environment,
        entrypoints,
        depends,
        breaks: metadata.breaks,
        conflicts: metadata.conflicts,
    })
}

fn validate_fabric_ranges(
    field: &'static str,
    ranges: &BTreeMap<String, FabricRange>,
) -> Result<(), PluginJarError> {
    if ranges.len() > MAX_LIST_ITEMS {
        return Err(PluginJarError::InvalidDescriptorValue(
            FABRIC_DESCRIPTOR,
            field,
        ));
    }
    for (kind, values) in ranges {
        validate_plugin_id(FABRIC_DESCRIPTOR, field, kind)?;
        if values.values().len() > MAX_LIST_ITEMS {
            return Err(PluginJarError::InvalidDescriptorValue(
                FABRIC_DESCRIPTOR,
                field,
            ));
        }
        for value in values.values() {
            validate_fabric_range(field, value)?;
        }
    }
    Ok(())
}

/// Checks that a Fabric version range is plausible text without parsing or
/// evaluating it.
///
/// Fabric predicates are ASCII tokens such as `>=1.20`, `~1.20.1` or `1.20.x`,
/// and a compound predicate joins several tokens with spaces (`">=1.20 <1.21"`).
/// The text is kept verbatim; only its length and characters are bounded.
fn validate_fabric_range(field: &'static str, value: &str) -> Result<(), PluginJarError> {
    let valid = !value.trim().is_empty()
        && value.len() <= MAX_VERSION_BYTES
        && value.bytes().all(|byte| {
            byte == b' ' || (byte.is_ascii_graphic() && !matches!(byte, b'\'' | b'"' | b'\\'))
        });
    if valid {
        Ok(())
    } else {
        Err(PluginJarError::InvalidDescriptorValue(
            FABRIC_DESCRIPTOR,
            field,
        ))
    }
}

fn require(
    label: &'static str,
    field: &'static str,
    value: Option<String>,
) -> Result<String, PluginJarError> {
    value.ok_or(PluginJarError::MissingDescriptorField(label, field))
}

fn validate_plugin_id(
    label: &'static str,
    field: &'static str,
    value: &str,
) -> Result<(), PluginJarError> {
    let valid = !value.is_empty()
        && value.len() <= MAX_PLUGIN_ID_BYTES
        && value.bytes().any(|byte| byte.is_ascii_alphanumeric())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'));
    if valid {
        Ok(())
    } else {
        Err(PluginJarError::InvalidDescriptorValue(label, field))
    }
}

fn validate_version(
    label: &'static str,
    field: &'static str,
    value: &str,
) -> Result<(), PluginJarError> {
    let valid = !value.is_empty()
        && value.len() <= MAX_VERSION_BYTES
        && value
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'\'' | b'"' | b'\\'));
    if valid {
        Ok(())
    } else {
        Err(PluginJarError::InvalidDescriptorValue(label, field))
    }
}

fn validate_main(
    label: &'static str,
    field: &'static str,
    value: &str,
) -> Result<(), PluginJarError> {
    let valid = !value.is_empty()
        && value.len() <= MAX_MAIN_BYTES
        && value.bytes().any(|byte| byte.is_ascii_alphanumeric())
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'$' | b'/' | b':')
        });
    if valid {
        Ok(())
    } else {
        Err(PluginJarError::InvalidDescriptorValue(label, field))
    }
}

fn validate_dependencies(
    label: &'static str,
    field: &'static str,
    values: &[String],
) -> Result<(), PluginJarError> {
    if values.len() > MAX_LIST_ITEMS {
        return Err(PluginJarError::InvalidDescriptorValue(label, field));
    }
    for value in values {
        validate_plugin_id(label, field, value)?;
    }
    Ok(())
}

fn validate_paper_dependencies(
    label: &'static str,
    field: &'static str,
    values: &[PaperDependency],
) -> Result<(), PluginJarError> {
    if values.len() > MAX_LIST_ITEMS {
        return Err(PluginJarError::InvalidDescriptorValue(label, field));
    }
    for value in values {
        validate_plugin_id(label, field, &value.name)?;
    }
    Ok(())
}

fn unsupported(label: &'static str, line: usize) -> PluginJarError {
    PluginJarError::UnsupportedDescriptorSyntax(label, line)
}

fn valid_text(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_SCALAR_BYTES
        && !value.chars().any(|character| {
            character.is_control()
                || matches!(
                    character,
                    '\u{200e}'
                        | '\u{200f}'
                        | '\u{202a}'..='\u{202e}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
}

fn has_unsupported_indicator(raw: &str) -> bool {
    let content = strip_comment(raw).trim();
    let content = content.strip_prefix("- ").unwrap_or(content);
    let value = match split_entry(content) {
        Some((_, rest)) => rest.trim_start(),
        None => content,
    };
    matches!(
        value.chars().next(),
        Some('&' | '*' | '!' | '|' | '>' | '{')
    )
}

fn strip_comment(value: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut previous_space = true;
    for (index, character) in value.char_indices() {
        match quote {
            Some('"') => {
                if escaped {
                    escaped = false;
                } else if character == '\\' {
                    escaped = true;
                } else if character == '"' {
                    quote = None;
                }
            }
            Some(_) => {
                if character == '\'' {
                    quote = None;
                }
            }
            None => match character {
                '\'' | '"' => quote = Some(character),
                '#' if previous_space => return &value[..index],
                _ => {}
            },
        }
        previous_space = character == ' ';
    }
    value
}

fn split_entry(content: &str) -> Option<(&str, &str)> {
    let mut quote: Option<char> = None;
    for (index, character) in content.char_indices() {
        match quote {
            Some(current) => {
                if character == current {
                    quote = None;
                }
            }
            None => match character {
                '\'' | '"' => quote = Some(character),
                ':' => {
                    let rest = &content[index + 1..];
                    if rest.is_empty() || rest.starts_with(' ') {
                        let key = content[..index].trim_end();
                        return (!key.is_empty()).then_some((key, rest));
                    }
                }
                _ => {}
            },
        }
    }
    None
}

fn validate_key<'a>(
    label: &'static str,
    line: usize,
    key: &'a str,
) -> Result<&'a str, PluginJarError> {
    let valid = !key.is_empty()
        && key.len() <= MAX_SCALAR_BYTES
        && key
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'));
    if valid {
        Ok(key)
    } else {
        Err(unsupported(label, line))
    }
}

fn parse_scalar(
    label: &'static str,
    line: usize,
    raw: &str,
) -> Result<Option<String>, PluginJarError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }

    let value = if let Some(inner) = raw.strip_prefix('\'') {
        let inner = inner
            .strip_suffix('\'')
            .ok_or_else(|| unsupported(label, line))?;
        unquote_single(inner).ok_or_else(|| unsupported(label, line))?
    } else if let Some(inner) = raw.strip_prefix('"') {
        let inner = inner
            .strip_suffix('"')
            .ok_or_else(|| unsupported(label, line))?;
        unquote_double(inner).ok_or_else(|| unsupported(label, line))?
    } else {
        if raw.chars().any(|character| {
            matches!(
                character,
                '&' | '*' | '!' | '{' | '}' | '[' | ']' | '|' | '>' | ':' | '\'' | '"'
            )
        }) {
            return Err(unsupported(label, line));
        }
        raw.to_owned()
    };

    if value.is_empty() {
        return Ok(None);
    }
    if !valid_text(&value) {
        return Err(unsupported(label, line));
    }
    Ok(Some(value))
}

fn unquote_single(inner: &str) -> Option<String> {
    let mut value = String::new();
    let mut characters = inner.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\'' {
            if characters.peek() == Some(&'\'') {
                characters.next();
                value.push('\'');
            } else {
                return None;
            }
        } else {
            value.push(character);
        }
    }
    Some(value)
}

fn unquote_double(inner: &str) -> Option<String> {
    let mut value = String::new();
    let mut characters = inner.chars();
    while let Some(character) = characters.next() {
        match character {
            '\\' => match characters.next()? {
                '\\' => value.push('\\'),
                '"' => value.push('"'),
                _ => return None,
            },
            '"' => return None,
            _ => value.push(character),
        }
    }
    Some(value)
}

fn parse_flow_list(
    label: &'static str,
    line: usize,
    value: &str,
) -> Result<Vec<String>, PluginJarError> {
    let inner = value
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .ok_or_else(|| unsupported(label, line))?;
    if inner.trim().is_empty() {
        return Ok(Vec::new());
    }
    if inner
        .chars()
        .any(|character| matches!(character, '[' | ']' | '{' | '}'))
    {
        return Err(unsupported(label, line));
    }

    let mut values = Vec::new();
    for item in inner.split(',') {
        let item = item.trim();
        let item = parse_scalar(label, line, item)?.ok_or_else(|| unsupported(label, line))?;
        values.push(item);
        if values.len() > MAX_LIST_ITEMS {
            return Err(unsupported(label, line));
        }
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_jar::PluginJarError;
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    const BUKKIT: &[u8] = b"name: Forest\nversion: 1.2.3\nmain: com.example.ForestPlugin\ndepend:\n  - Vault\n  - PlaceholderAPI\nsoftdepend: [WorldEdit]\n";

    fn jar(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn jar_owned(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            zip.start_file(name.as_str(), SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn jar_with_entries(entries: &[(&str, Option<&[u8]>)]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            match bytes {
                Some(bytes) => {
                    zip.start_file(*name, SimpleFileOptions::default()).unwrap();
                    zip.write_all(bytes).unwrap();
                }
                None => {
                    zip.add_directory(*name, SimpleFileOptions::default())
                        .unwrap();
                }
            }
        }
        zip.finish().unwrap().into_inner()
    }

    fn build_fabric_field(
        field: &str,
        value: serde_json::Value,
    ) -> Result<FabricModDescriptor, PluginJarError> {
        let mut json = serde_json::json!({
            "schemaVersion": 1, "id": "forest", "version": "1.0.0",
        });
        json[field] = value;
        build_fabric(&serde_json::to_vec(&json).unwrap())
    }

    #[test]
    fn reads_bukkit_descriptor() {
        let bytes = jar(&[("plugin.yml", BUKKIT)]);
        let metadata = inspect_jar_bytes(&bytes).unwrap();

        assert_eq!(metadata.sha256, hex::encode(Sha256::digest(&bytes)));
        assert!(metadata.paper.is_none());
        assert!(metadata.fabric.is_none());
        let bukkit = metadata.bukkit.unwrap();
        assert_eq!(bukkit.name, "Forest");
        assert_eq!(bukkit.version, "1.2.3");
        assert_eq!(bukkit.main, "com.example.ForestPlugin");
        assert_eq!(
            bukkit.depend,
            vec!["Vault".to_owned(), "PlaceholderAPI".to_owned()]
        );
        assert_eq!(bukkit.softdepend, vec!["WorldEdit".to_owned()]);
        assert!(bukkit.loadbefore.is_empty());
    }

    #[test]
    fn reads_paper_descriptor_with_dependencies() {
        let paper: &[u8] = b"name: Forest\nversion: \"2.0.0\"\nmain: com.example.ForestPlugin\napi-version: '1.20'\ndependencies:\n  server:\n    Vault:\n      required: true\n    PlaceholderAPI:\n      load: BEFORE\n      required: false\n  bootstrap:\n    Spark:\n";
        let metadata = inspect_jar_bytes(&jar(&[("paper-plugin.yml", paper)])).unwrap();
        let paper = metadata.paper.unwrap();

        assert_eq!(paper.name, "Forest");
        assert_eq!(paper.version, "2.0.0");
        assert_eq!(paper.api_version.as_deref(), Some("1.20"));
        assert_eq!(paper.main.as_deref(), Some("com.example.ForestPlugin"));
        assert_eq!(
            paper.server_dependencies,
            vec![
                PaperDependency {
                    name: "Vault".to_owned(),
                    required: RequiredDeclaration::True,
                },
                PaperDependency {
                    name: "PlaceholderAPI".to_owned(),
                    required: RequiredDeclaration::False,
                },
            ]
        );
        assert_eq!(
            paper.bootstrap_dependencies,
            vec![PaperDependency {
                name: "Spark".to_owned(),
                required: RequiredDeclaration::Omitted,
            }]
        );
    }

    #[test]
    fn paper_required_is_kept_per_phase_and_covers_omitted() {
        // The same dependency name appears in both phases with different
        // declarations, and one entry per phase omits `required` entirely.
        let paper: &[u8] = b"name: Forest\nversion: 1.0\nmain: com.example.ForestPlugin\ndependencies:\n  server:\n    Shared:\n      required: true\n    Missing:\n  bootstrap:\n    Shared:\n      required: false\n    Missing:\n";
        let metadata = inspect_jar_bytes(&jar(&[("paper-plugin.yml", paper)])).unwrap();
        let paper = metadata.paper.unwrap();

        assert_eq!(
            paper.server_dependencies,
            vec![
                PaperDependency {
                    name: "Shared".to_owned(),
                    required: RequiredDeclaration::True,
                },
                PaperDependency {
                    name: "Missing".to_owned(),
                    required: RequiredDeclaration::Omitted,
                },
            ]
        );
        assert_eq!(
            paper.bootstrap_dependencies,
            vec![
                PaperDependency {
                    name: "Shared".to_owned(),
                    required: RequiredDeclaration::False,
                },
                PaperDependency {
                    name: "Missing".to_owned(),
                    required: RequiredDeclaration::Omitted,
                },
            ]
        );
    }

    #[test]
    fn malformed_paper_required_is_refused() {
        for value in ["maybe", "yes", "TRUE", ""] {
            let paper = format!(
                "name: Forest\nversion: 1.0\nmain: com.example.ForestPlugin\ndependencies:\n  server:\n    Vault:\n      required: {value}\n"
            );
            assert!(
                inspect_jar_bytes(&jar(&[("paper-plugin.yml", paper.as_bytes())])).is_err(),
                "malformed required value was accepted: {value:?}"
            );
        }

        let paper: &[u8] = b"name: Forest\nversion: 1.0\nmain: com.example.ForestPlugin\ndependencies:\n  server:\n    Vault:\n      required: maybe\n";
        assert!(matches!(
            inspect_jar_bytes(&jar(&[("paper-plugin.yml", paper)])),
            Err(PluginJarError::InvalidDescriptorValue(
                "paper-plugin.yml",
                "required"
            ))
        ));
    }

    #[test]
    fn duplicate_paper_required_is_refused() {
        let paper: &[u8] = b"name: Forest\nversion: 1.0\nmain: com.example.ForestPlugin\ndependencies:\n  server:\n    Vault:\n      required: true\n      required: false\n";
        match inspect_jar_bytes(&jar(&[("paper-plugin.yml", paper)])) {
            Err(PluginJarError::DuplicateDescriptorKey(label, key)) => {
                assert_eq!(label, "paper-plugin.yml");
                assert_eq!(key, "required");
            }
            other => panic!("unexpected result: {other:?}"),
        }
    }

    #[test]
    fn duplicate_paper_dependency_name_is_refused_per_phase() {
        let paper: &[u8] = b"name: Forest\nversion: 1.0\nmain: com.example.ForestPlugin\ndependencies:\n  server:\n    Vault:\n      required: true\n    Vault:\n      required: false\n";
        match inspect_jar_bytes(&jar(&[("paper-plugin.yml", paper)])) {
            Err(PluginJarError::DuplicateDescriptorKey(label, key)) => {
                assert_eq!(label, "paper-plugin.yml");
                assert_eq!(key, "Vault");
            }
            other => panic!("unexpected result: {other:?}"),
        }
    }

    #[test]
    fn uneven_paper_dependency_option_indentation_is_refused() {
        // Both orders: the first option is deeper than the second, then the
        // reverse. A later option at a different width could be nested under
        // the first one or be its sibling, so it is ambiguous.
        let cases: &[&[u8]] = &[
            b"name: Forest\nversion: 1.0\nmain: com.example.ForestPlugin\ndependencies:\n  server:\n    Vault:\n        required: true\n      required: false\n",
            b"name: Forest\nversion: 1.0\nmain: com.example.ForestPlugin\ndependencies:\n  server:\n    Vault:\n      required: true\n        required: false\n",
        ];
        for paper in cases {
            assert!(
                matches!(
                    inspect_jar_bytes(&jar(&[("paper-plugin.yml", paper)])),
                    Err(PluginJarError::UnsupportedDescriptorSyntax(
                        "paper-plugin.yml",
                        8
                    ))
                ),
                "uneven option indentation was accepted: {}",
                String::from_utf8_lossy(paper)
            );
        }
    }

    #[test]
    fn paper_dependency_scalar_with_options_is_refused() {
        // A scalar RHS is not a supported dependency body, with or without
        // child options; only an empty RHS maps to an omitted declaration.
        let cases: &[&[u8]] = &[
            b"name: Forest\nversion: 1.0\nmain: com.example.ForestPlugin\ndependencies:\n  server:\n    Vault: eager\n      required: true\n",
            b"name: Forest\nversion: 1.0\nmain: com.example.ForestPlugin\ndependencies:\n  server:\n    Vault: eager\n",
        ];
        for paper in cases {
            assert!(
                matches!(
                    inspect_jar_bytes(&jar(&[("paper-plugin.yml", paper)])),
                    Err(PluginJarError::UnsupportedDescriptorSyntax(
                        "paper-plugin.yml",
                        6
                    ))
                ),
                "scalar dependency body was accepted: {}",
                String::from_utf8_lossy(paper)
            );
        }
    }

    #[test]
    fn paper_dependency_options_accept_consistent_alternate_indent() {
        // Any consistent option width is accepted, learned per dependency
        // after comments, and does not leak into the next dependency.
        let paper: &[u8] = b"name: Forest\nversion: 1.0\nmain: com.example.ForestPlugin\ndependencies:\n  server:\n    Vault:\n        # eight spaces\n        load: BEFORE\n        required: true\n    Spark:\n      required: false\n";
        let metadata = inspect_jar_bytes(&jar(&[("paper-plugin.yml", paper)])).unwrap();
        let paper = metadata.paper.unwrap();

        assert_eq!(
            paper.server_dependencies,
            vec![
                PaperDependency {
                    name: "Vault".to_owned(),
                    required: RequiredDeclaration::True,
                },
                PaperDependency {
                    name: "Spark".to_owned(),
                    required: RequiredDeclaration::False,
                },
            ]
        );
    }

    #[test]
    fn bukkit_dependencies_metadata_is_not_parsed_as_paper() {
        // `dependencies` is Paper-only. In `plugin.yml` it stays an unknown
        // block even when its contents would be refused as Paper syntax, and
        // the legacy lists keep their existing meaning.
        let yaml: &[u8] = b"name: Forest\nversion: 1.0\nmain: com.example.ForestPlugin\ndepend:\n  - Vault\n  - PlaceholderAPI\nsoftdepend: [WorldEdit]\nloadbefore:\n- Core\ndependencies:\n  server:\n    Strangely: eager\n      required: maybe\n";
        let metadata = inspect_jar_bytes(&jar(&[("plugin.yml", yaml)])).unwrap();
        assert!(metadata.paper.is_none());
        let bukkit = metadata.bukkit.unwrap();

        assert_eq!(
            bukkit.depend,
            vec!["Vault".to_owned(), "PlaceholderAPI".to_owned()]
        );
        assert_eq!(bukkit.softdepend, vec!["WorldEdit".to_owned()]);
        assert_eq!(bukkit.loadbefore, vec!["Core".to_owned()]);
    }

    #[test]
    fn reads_bootstrap_only_paper_descriptor() {
        let paper: &[u8] =
            b"name: Forest\nversion: 1.0\nbootstrapper: com.example.ForestBootstrap\n";
        let metadata = inspect_jar_bytes(&jar(&[("paper-plugin.yml", paper)])).unwrap();
        let paper = metadata.paper.unwrap();

        assert!(paper.main.is_none());
        assert_eq!(
            paper.bootstrapper.as_deref(),
            Some("com.example.ForestBootstrap")
        );
    }

    #[test]
    fn reads_fabric_descriptor() {
        let json: &[u8] = br#"{"schemaVersion":1,"id":"forest","version":"1.0.0","name":"Forest","depends":{"fabric-loader":">=0.15.0","minecraft":"~1.20.1"},"entrypoints":{"main":["com.example.Forest"]},"unknown":true}"#;
        let metadata = inspect_jar_bytes(&jar(&[("fabric.mod.json", json)])).unwrap();
        let fabric = metadata.fabric.unwrap();

        assert_eq!(fabric.schema_version, 1);
        assert_eq!(fabric.id, "forest");
        assert_eq!(fabric.version, "1.0.0");
        assert_eq!(fabric.name.as_deref(), Some("Forest"));
        assert_eq!(
            fabric.entrypoints,
            BTreeMap::from([(
                "main".to_owned(),
                vec![FabricEntrypoint::Simple("com.example.Forest".to_owned())],
            )]),
        );
        assert_eq!(fabric.depends["minecraft"], vec!["~1.20.1".to_owned()]);
    }

    #[test]
    fn preserves_named_fabric_entrypoints_and_list_order() {
        let json = br#"{
            "schemaVersion":1,"id":"forest","version":"1.0.0",
            "entrypoints":{
                "main":["com.example.Forest",{"value":"com.example.Main::init"},"com.example.Forest"],
                "client":["com.example.Client"],
                "server":["com.example.Server"],
                "forest:custom":[{"adapter":"Kotlin","value":"script(target @ 1)","kinds":["ignored"]}],
                "empty":[]
            }
        }"#;
        let metadata = inspect_jar_bytes(&jar(&[("fabric.mod.json", json)])).unwrap();
        let entrypoints = metadata.fabric.unwrap().entrypoints;
        assert_eq!(entrypoints.len(), 5);
        assert_eq!(
            entrypoints["main"],
            [
                FabricEntrypoint::Simple("com.example.Forest".to_owned()),
                FabricEntrypoint::Adapter {
                    adapter: "default".to_owned(),
                    value: "com.example.Main::init".to_owned(),
                },
                FabricEntrypoint::Simple("com.example.Forest".to_owned()),
            ],
        );
        assert_eq!(
            entrypoints["client"],
            [FabricEntrypoint::Simple("com.example.Client".to_owned())],
        );
        assert_eq!(
            entrypoints["server"],
            [FabricEntrypoint::Simple("com.example.Server".to_owned())],
        );
        assert_eq!(
            entrypoints["forest:custom"],
            [FabricEntrypoint::Adapter {
                adapter: "Kotlin".to_owned(),
                value: "script(target @ 1)".to_owned(),
            }],
        );
        assert!(entrypoints["empty"].is_empty());
    }

    #[test]
    fn malformed_fabric_entrypoints_are_refused() {
        for entrypoints in [
            serde_json::Value::Null,
            serde_json::json!([]),
            serde_json::json!({"main": "com.example.Forest"}),
            serde_json::json!({"main": [false]}),
            serde_json::json!({"main": [{"adapter": "custom"}]}),
            serde_json::json!({"main": [{"value": false}]}),
            serde_json::json!({"main": [{"adapter": null, "value": "com.example.Forest"}]}),
        ] {
            let json = serde_json::json!({
                "schemaVersion": 1, "id": "forest", "version": "1.0.0", "entrypoints": entrypoints,
            });
            assert_eq!(
                build_fabric(&serde_json::to_vec(&json).unwrap()),
                Err(PluginJarError::InvalidDescriptor(FABRIC_DESCRIPTOR)),
                "{entrypoints}",
            );
        }
    }

    #[test]
    fn fabric_entrypoint_limits_are_enforced() {
        let oversized = "a".repeat(MAX_SCALAR_BYTES + 1);
        let too_many_keys = (0..=MAX_LIST_ITEMS)
            .map(|index| (format!("key-{index}"), serde_json::json!([])))
            .collect::<serde_json::Map<_, _>>();
        for entrypoints in [
            serde_json::Value::Object(too_many_keys),
            serde_json::json!({"main": vec!["com.example.Forest"; MAX_LIST_ITEMS + 1]}),
            serde_json::json!({(oversized.clone()): []}),
            serde_json::json!({"main": [{"adapter": oversized.clone(), "value": "value"}]}),
            serde_json::json!({"main": [{"value": oversized}]}),
            serde_json::json!({"main": ["not a class name"]}),
            serde_json::json!({"main": [{"value": "control\0byte"}]}),
        ] {
            let json = serde_json::json!({
                "schemaVersion": 1, "id": "forest", "version": "1.0.0", "entrypoints": entrypoints,
            });
            assert_eq!(
                build_fabric(&serde_json::to_vec(&json).unwrap()),
                Err(PluginJarError::InvalidDescriptorValue(
                    FABRIC_DESCRIPTOR,
                    "entrypoints"
                )),
                "{entrypoints}",
            );
        }
    }

    #[test]
    fn preserves_fabric_environment_forms() {
        // Absent, null, wildcard, empty, uppercase and array forms stay
        // distinct (or absent) exactly as written: nothing is defaulted,
        // lowercased or interpreted. The array form is wiki-advertised but
        // rejected by Fabric Loader 0.20.1, so it is evidence only.
        let cases: &[(&[u8], Option<FabricEnvironment>)] = &[
            (
                br#"{"schemaVersion":1,"id":"forest","version":"1.0.0"}"#,
                None,
            ),
            // JSON null deserializes to `None`; Fabric Loader rejects it.
            (
                br#"{"schemaVersion":1,"id":"forest","version":"1.0.0","environment":null}"#,
                None,
            ),
            (
                br#"{"schemaVersion":1,"id":"forest","version":"1.0.0","environment":"*"}"#,
                Some(FabricEnvironment::Single("*".to_owned())),
            ),
            (
                br#"{"schemaVersion":1,"id":"forest","version":"1.0.0","environment":""}"#,
                Some(FabricEnvironment::Single(String::new())),
            ),
            (
                br#"{"schemaVersion":1,"id":"forest","version":"1.0.0","environment":"CLIENT"}"#,
                Some(FabricEnvironment::Single("CLIENT".to_owned())),
            ),
            (
                br#"{"schemaVersion":1,"id":"forest","version":"1.0.0","environment":["server","client","server"]}"#,
                Some(FabricEnvironment::Multiple(vec![
                    "server".to_owned(),
                    "client".to_owned(),
                    "server".to_owned(),
                ])),
            ),
        ];

        for (json, expected) in cases {
            let metadata = inspect_jar_bytes(&jar(&[(FABRIC_DESCRIPTOR, json)])).unwrap();
            assert_eq!(
                metadata.fabric.unwrap().environment.as_ref(),
                expected.as_ref(),
                "environment changed for {}",
                String::from_utf8_lossy(json)
            );
        }
    }

    #[test]
    fn fabric_selects_only_schema_version_one() {
        let json: &[u8] = br#"{"schemaVersion":1,"id":"forest","version":"1.0.0"}"#;
        let metadata = inspect_jar_bytes(&jar(&[(FABRIC_DESCRIPTOR, json)])).unwrap();
        assert_eq!(metadata.fabric.unwrap().schema_version, 1);

        for version in [0, 2] {
            let json = format!(r#"{{"schemaVersion":{version},"id":"forest","version":"1.0.0"}}"#);
            assert!(matches!(
                inspect_jar_bytes(&jar(&[(FABRIC_DESCRIPTOR, json.as_bytes())])),
                Err(PluginJarError::UnsupportedSchemaVersion(found)) if found == version
            ));
        }

        // A missing `schemaVersion` is malformed for this v1-only reader.
        assert!(matches!(
            inspect_jar_bytes(&jar(&[(
                FABRIC_DESCRIPTOR,
                br#"{"id":"forest","version":"1.0.0"}"#
            )])),
            Err(PluginJarError::InvalidDescriptor(FABRIC_DESCRIPTOR))
        ));
    }

    #[test]
    fn retains_fabric_breaks_and_conflicts_as_distinct_maps() {
        let json: &[u8] = br#"{
            "schemaVersion":1,"id":"forest","version":"1.0.0",
            "depends":{"minecraft":">=1.20","shared":"3.0"},
            "breaks":{"minecraft":">=1.21","shared":"1.0","one":["1.0"]},
            "conflicts":{"shared":["2.0","1.0"],"minecraft":["1.19.4","1.18"]}
        }"#;
        let fabric = inspect_jar_bytes(&jar(&[(FABRIC_DESCRIPTOR, json)]))
            .unwrap()
            .fabric
            .unwrap();
        assert_eq!(
            fabric.breaks,
            BTreeMap::from([
                (
                    "minecraft".to_owned(),
                    FabricRange::Single(">=1.21".to_owned())
                ),
                (
                    "one".to_owned(),
                    FabricRange::Multiple(vec!["1.0".to_owned()])
                ),
                ("shared".to_owned(), FabricRange::Single("1.0".to_owned())),
            ])
        );
        assert_eq!(
            fabric.conflicts,
            BTreeMap::from([
                (
                    "minecraft".to_owned(),
                    FabricRange::Multiple(vec!["1.19.4".to_owned(), "1.18".to_owned()]),
                ),
                (
                    "shared".to_owned(),
                    FabricRange::Multiple(vec!["2.0".to_owned(), "1.0".to_owned()]),
                ),
            ])
        );
        // The same id is declared with a different form in each map, and each
        // declaration stays independent.
        assert_eq!(fabric.depends["shared"], vec!["3.0".to_owned()]);
        assert_eq!(
            fabric.breaks["shared"],
            FabricRange::Single("1.0".to_owned())
        );
        assert_eq!(
            fabric.conflicts["shared"],
            FabricRange::Multiple(vec!["2.0".to_owned(), "1.0".to_owned()])
        );
    }

    #[test]
    fn missing_fabric_breaks_and_conflicts_default_to_empty() {
        let json: &[u8] = br#"{"schemaVersion":1,"id":"forest","version":"1.0.0"}"#;
        let fabric = inspect_jar_bytes(&jar(&[(FABRIC_DESCRIPTOR, json)]))
            .unwrap()
            .fabric
            .unwrap();
        assert!(fabric.breaks.is_empty());
        assert!(fabric.conflicts.is_empty());

        // Present empty declarations are retained rather than merged away.
        let json: &[u8] = br#"{
            "schemaVersion":1,"id":"forest","version":"1.0.0",
            "breaks":{},"conflicts":{"minecraft":[]}
        }"#;
        let fabric = inspect_jar_bytes(&jar(&[(FABRIC_DESCRIPTOR, json)]))
            .unwrap()
            .fabric
            .unwrap();
        assert!(fabric.breaks.is_empty());
        assert_eq!(
            fabric.conflicts["minecraft"],
            FabricRange::Multiple(Vec::new())
        );
    }

    #[test]
    fn compound_fabric_range_text_is_retained_unevaluated() {
        // Compound predicates join tokens with spaces. They are kept verbatim
        // as metadata evidence and are never tested for satisfaction.
        let json: &[u8] = br#"{
            "schemaVersion":1,"id":"forest","version":"1.0.0",
            "depends":{"minecraft":">=1.20 <1.21"},
            "breaks":{"minecraft":">=1.20.1- <1.21"},
            "conflicts":{"minecraft":"1.20.x"}
        }"#;
        let fabric = inspect_jar_bytes(&jar(&[(FABRIC_DESCRIPTOR, json)]))
            .unwrap()
            .fabric
            .unwrap();
        assert_eq!(fabric.depends["minecraft"], vec![">=1.20 <1.21".to_owned()]);
        assert_eq!(
            fabric.breaks["minecraft"],
            FabricRange::Single(">=1.20.1- <1.21".to_owned())
        );
        assert_eq!(
            fabric.conflicts["minecraft"],
            FabricRange::Single("1.20.x".to_owned())
        );
    }

    #[test]
    fn decoded_fabric_ranges_can_supply_pure_predicate_evidence() {
        use carbon_compat::fabric_predicate::{match_version, PredicateMatch};
        use carbon_compat::LoaderSpec;

        let json = br#"{
            "schemaVersion":1,"id":"forest","version":"1.0.0",
            "depends":{"minecraft":[" >=1.20  <1.21 ","1.22.0"]},
            "breaks":{"minecraft":"1.20.x"}
        }"#;
        let fabric = inspect_jar_bytes(&jar(&[(FABRIC_DESCRIPTOR, json)]))
            .unwrap()
            .fabric
            .unwrap();
        let loader = LoaderSpec::from_provider("fabric", "0.20.1").unwrap();
        let alternatives = &fabric.depends["minecraft"];
        assert_eq!(alternatives, &[" >=1.20  <1.21 ", "1.22.0"]);
        assert_eq!(
            match_version(
                &loader,
                Some("1.20.5"),
                alternatives.iter().map(String::as_str)
            ),
            PredicateMatch::Match
        );
        assert_eq!(
            match_version(
                &loader,
                Some("1.20.5"),
                fabric.breaks["minecraft"]
                    .values()
                    .iter()
                    .map(String::as_str),
            ),
            PredicateMatch::Unknown
        );
    }

    #[test]
    fn malformed_fabric_break_and_conflict_shapes_are_refused() {
        for (field, value) in [
            ("breaks", serde_json::Value::Null),
            ("breaks", serde_json::json!([])),
            ("breaks", serde_json::json!({"minecraft": true})),
            ("breaks", serde_json::json!({"minecraft": [1]})),
            ("breaks", serde_json::json!({"minecraft": {}})),
            ("conflicts", serde_json::Value::Null),
            ("conflicts", serde_json::json!("1.0")),
            ("conflicts", serde_json::json!({"minecraft": [null]})),
            (
                "conflicts",
                serde_json::json!({"minecraft": ["1.0", false]}),
            ),
        ] {
            assert_eq!(
                build_fabric_field(field, value.clone()),
                Err(PluginJarError::InvalidDescriptor(FABRIC_DESCRIPTOR)),
                "{field}: {value}"
            );
        }
    }

    #[test]
    fn fabric_range_limits_are_enforced() {
        let oversized = "a".repeat(MAX_VERSION_BYTES + 1);
        let too_many_ids = (0..=MAX_LIST_ITEMS)
            .map(|index| (format!("dep-{index}"), serde_json::json!("1.0")))
            .collect::<serde_json::Map<_, _>>();
        for (field, value) in [
            ("breaks", serde_json::Value::Object(too_many_ids)),
            (
                "conflicts",
                serde_json::json!({"minecraft": vec!["1.0"; MAX_LIST_ITEMS + 1]}),
            ),
            (
                "breaks",
                serde_json::json!({"minecraft": oversized.clone()}),
            ),
            (
                "depends",
                serde_json::json!({"minecraft": oversized.clone()}),
            ),
            (
                "conflicts",
                serde_json::json!({"minecraft": ["1.0", oversized.clone()]}),
            ),
            ("breaks", serde_json::json!({"not a valid id": "1.0"})),
            ("conflicts", serde_json::json!({"minecraft": ""})),
            ("depends", serde_json::json!({"minecraft": "   "})),
            ("breaks", serde_json::json!({"minecraft": ["1.20", " "]})),
            ("conflicts", serde_json::json!({"minecraft": ["  "]})),
            ("breaks", serde_json::json!({"minecraft": "control\0text"})),
            (
                "conflicts",
                serde_json::json!({"minecraft": "quoted\"text"}),
            ),
        ] {
            assert_eq!(
                build_fabric_field(field, value.clone()),
                Err(PluginJarError::InvalidDescriptorValue(
                    FABRIC_DESCRIPTOR,
                    field
                )),
                "{field}: {value}"
            );
        }
    }

    #[test]
    fn missing_descriptor_is_refused() {
        assert!(matches!(
            inspect_jar_bytes(&jar(&[("readme.txt", b"hello")])),
            Err(PluginJarError::MissingDescriptor)
        ));
        assert!(matches!(
            inspect_jar_bytes(&jar(&[])),
            Err(PluginJarError::MissingDescriptor)
        ));
    }

    #[test]
    fn invalid_bukkit_descriptors_are_refused() {
        let cases: &[&[u8]] = &[
            b"name: Forest\nversion: 1.0\n",
            b"name: Forest\nmain: a.B\n",
            b"version: 1.0\nmain: a.B\n",
            b"name: Forest\nversion: 1.0\nmain: a.B\napi-version: [1, 2]\n",
            b"name: Forest\nversion: 1.0\nmain: a.B\ndepend: {Vault: true}\n",
        ];
        for case in cases {
            assert!(
                inspect_jar_bytes(&jar(&[("plugin.yml", case)])).is_err(),
                "descriptor was accepted: {}",
                String::from_utf8_lossy(case)
            );
        }
    }

    #[test]
    fn ambiguous_yaml_is_refused() {
        let cases: &[&[u8]] = &[
            b"name: Forest\n\tversion: 1.0\nmain: a.B\n",
            b"name: &anchor Forest\nversion: 1.0\nmain: a.B\n",
            b"name: *anchor\nversion: 1.0\nmain: a.B\n",
            b"name: Forest\nversion: 1.0\nmain: a.B\ndepend:\n  - &vault Vault\n",
            b"name: Forest\nversion: 1.0\nmain: a.B\ndescription: |\n  folded\n  text\n",
        ];
        for case in cases {
            assert!(
                inspect_jar_bytes(&jar(&[("plugin.yml", case)])).is_err(),
                "descriptor was accepted: {}",
                String::from_utf8_lossy(case)
            );
        }
    }

    #[test]
    fn duplicate_descriptor_keys_are_refused() {
        let yaml: &[u8] = b"name: Forest\nname: Meadow\nversion: 1.0\nmain: a.B\n";
        match inspect_jar_bytes(&jar(&[("plugin.yml", yaml)])) {
            Err(PluginJarError::DuplicateDescriptorKey(label, key)) => {
                assert_eq!(label, "plugin.yml");
                assert_eq!(key, "name");
            }
            other => panic!("unexpected result: {other:?}"),
        }
    }

    #[test]
    fn duplicate_entry_names_are_refused_case_insensitively() {
        let bytes = jar(&[("plugin.yml", BUKKIT), ("Plugin.yml", BUKKIT)]);
        assert!(matches!(
            inspect_jar_bytes(&bytes),
            Err(PluginJarError::DuplicateEntryName)
        ));
    }

    #[test]
    fn unsafe_entry_paths_are_refused() {
        for name in ["../plugin.yml", "plugin.yml/../../evil", "C:/plugin.yml"] {
            let bytes = jar(&[(name, BUKKIT)]);
            assert!(
                matches!(
                    inspect_jar_bytes(&bytes),
                    Err(PluginJarError::UnsupportedEntryPath)
                ),
                "entry name was accepted: {name}"
            );
        }
    }

    #[test]
    fn nested_class_entries_are_accepted() {
        let bytes = jar(&[
            ("com/example/Forest$1.class", b"class"),
            ("META-INF/MANIFEST.MF", b"Manifest-Version: 1.0\n"),
            (BUKKIT_DESCRIPTOR, BUKKIT),
        ]);
        assert!(inspect_jar_bytes(&bytes).is_ok());
    }

    #[test]
    fn linked_entries_are_refused() {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.add_symlink("plugin.yml", "target.yml", SimpleFileOptions::default())
            .unwrap();
        let bytes = zip.finish().unwrap().into_inner();

        assert!(matches!(
            inspect_jar_bytes(&bytes),
            Err(PluginJarError::LinkedEntry)
        ));
    }

    #[test]
    fn non_utf8_descriptor_is_refused() {
        let invalid: &[u8] = &[0xff, 0xfe];
        assert!(matches!(
            inspect_jar_bytes(&jar(&[("plugin.yml", invalid)])),
            Err(PluginJarError::DescriptorNotUtf8("plugin.yml"))
        ));
    }

    #[test]
    fn oversized_entry_is_refused() {
        let oversized = vec![b'#'; MAX_ENTRY_BYTES as usize + 1];
        assert!(matches!(
            inspect_jar_bytes(&jar(&[("plugin.yml", oversized.as_slice())])),
            Err(PluginJarError::EntryTooLarge)
        ));
        assert!(matches!(
            inspect_jar_bytes(&jar(&[("assets/blob.bin", oversized.as_slice())])),
            Err(PluginJarError::EntryTooLarge)
        ));
    }

    #[test]
    fn too_many_metadata_entries_are_refused() {
        let mut entries: Vec<(String, Vec<u8>)> = (0..=MAX_METADATA_DESCRIPTORS)
            .map(|index| (format!("d{index}.yml"), Vec::new()))
            .collect();
        entries.push((BUKKIT_DESCRIPTOR.to_owned(), BUKKIT.to_vec()));

        // Every entry is metadata-looking and the archive cap is the outer bound.
        assert!(matches!(
            inspect_jar_bytes(&jar_owned(&entries)),
            Err(PluginJarError::ArchiveEntryCountExceeded)
        ));
    }

    #[test]
    fn declared_limits_are_enforced() {
        assert_eq!(MAX_JAR_BYTES, 64 * 1024 * 1024);
        assert_eq!(MAX_ARCHIVE_ENTRIES, 64);
        assert_eq!(MAX_METADATA_DESCRIPTORS, 64);
        assert_eq!(MAX_ENTRY_BYTES, 1024 * 1024);
        assert_eq!(MAX_DESCRIPTOR_BYTES, 1024 * 1024);
        assert!(ensure_jar_size(MAX_JAR_BYTES).is_ok());
        assert!(matches!(
            ensure_jar_size(MAX_JAR_BYTES + 1),
            Err(PluginJarError::JarTooLarge)
        ));
    }

    #[test]
    fn unknown_blocks_and_comments_are_skipped() {
        let yaml: &[u8] = b"name: Forest # display name\nversion: 1.0\nmain: a.B\ndescription: Something\ncommands:\n  forest:\n    description: x\nauthors:\n- Alice\n- Bob\n";
        let metadata = inspect_jar_bytes(&jar(&[("plugin.yml", yaml)])).unwrap();
        let bukkit = metadata.bukkit.unwrap();

        assert_eq!(bukkit.name, "Forest");
        assert!(bukkit.depend.is_empty());
    }

    #[test]
    fn stray_indentation_is_refused() {
        let yaml: &[u8] = b"name: Forest\n  version: 1.0\nmain: a.B\n";
        assert!(matches!(
            inspect_jar_bytes(&jar(&[("plugin.yml", yaml)])),
            Err(PluginJarError::UnsupportedDescriptorSyntax("plugin.yml", 2))
        ));
    }

    #[test]
    fn invalid_fabric_descriptors_are_refused() {
        let cases: &[&[u8]] = &[
            br#"{"schemaVersion":2,"id":"forest","version":"1.0"}"#,
            br#"{"schemaVersion":1,"version":"1.0"}"#,
            br#"{"schemaVersion":1,"id":"Bad Id","version":"1.0"}"#,
            br#"{"schemaVersion":1,"id":"forest","version":"1.0","depends":{"minecraft":true}}"#,
            br#"{"schemaVersion":1,"id":"forest","version":"1.0","environment":true}"#,
            br#"{"schemaVersion":1,"id":"forest","version":"1.0","environment":1}"#,
            br#"{"schemaVersion":1,"id":"forest","version":"1.0","environment":{"client":true}}"#,
            br#"{"schemaVersion":1,"id":"forest","version":"1.0","environment":["client",1]}"#,
        ];
        for case in cases {
            assert!(
                inspect_jar_bytes(&jar(&[("fabric.mod.json", case)])).is_err(),
                "descriptor was accepted: {}",
                String::from_utf8_lossy(case)
            );
        }
    }

    #[test]
    fn inspects_file_and_hashes_streamed_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("forest.jar");
        let bytes = jar(&[("plugin.yml", BUKKIT)]);
        std::fs::write(&path, &bytes).unwrap();

        let metadata = inspect_jar_file(&path).unwrap();
        assert_eq!(metadata.sha256, hex::encode(Sha256::digest(&bytes)));
        assert_eq!(metadata.bukkit.unwrap().name, "Forest");
    }

    #[test]
    fn refuses_non_jar_paths() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("forest.zip");
        std::fs::write(&path, jar(&[("plugin.yml", BUKKIT)])).unwrap();

        assert!(matches!(
            inspect_jar_file(&path),
            Err(PluginJarError::NotAJar)
        ));
    }

    #[test]
    fn fingerprints_are_stable() {
        let bytes = jar(&[("plugin.yml", BUKKIT)]);
        let first = inspect_jar_bytes(&bytes).unwrap();
        let second = inspect_jar_bytes(&bytes).unwrap();
        assert_eq!(first.sha256, second.sha256);
        assert_eq!(first.sha256.len(), 64);
    }

    #[test]
    fn reads_every_supported_descriptor_together() {
        let paper: &[u8] = b"name: Forest\nversion: 2.0.0\nmain: com.example.ForestPlugin\n";
        let fabric: &[u8] = br#"{"schemaVersion":1,"id":"forest","version":"1.0.0"}"#;
        let metadata = inspect_jar_bytes(&jar(&[
            (BUKKIT_DESCRIPTOR, BUKKIT),
            (PAPER_DESCRIPTOR, paper),
            (FABRIC_DESCRIPTOR, fabric),
        ]))
        .unwrap();

        assert_eq!(metadata.bukkit.unwrap().name, "Forest");
        assert_eq!(metadata.paper.unwrap().name, "Forest");
        assert_eq!(metadata.fabric.unwrap().id, "forest");
    }

    #[test]
    fn descriptor_entry_names_are_exact() {
        let paper: &[u8] = b"name: Forest\nversion: 2.0.0\nmain: com.example.ForestPlugin\n";
        let fabric: &[u8] = br#"{"schemaVersion":1,"id":"forest","version":"1.0.0"}"#;

        let metadata = inspect_jar_bytes(&jar(&[
            (BUKKIT_DESCRIPTOR, BUKKIT),
            (PAPER_DESCRIPTOR, paper),
            (FABRIC_DESCRIPTOR, fabric),
        ]))
        .unwrap();
        assert!(metadata.bukkit.is_some());
        assert!(metadata.paper.is_some());
        assert!(metadata.fabric.is_some());

        for (name, bytes) in [
            ("Plugin.yml", BUKKIT),
            ("Paper-Plugin.Yml", paper),
            ("FABRIC.MOD.JSON", fabric),
        ] {
            assert!(
                matches!(
                    inspect_jar_bytes(&jar(&[(name, bytes)])),
                    Err(PluginJarError::MissingDescriptor)
                ),
                "case variation {name} was treated as a descriptor"
            );
        }
    }

    #[test]
    fn descriptors_must_be_ordinary_root_files() {
        // Directory entries normalize to a descriptor name but are not files.
        assert!(matches!(
            inspect_jar_bytes(&jar_with_entries(&[("plugin.yml", None)])),
            Err(PluginJarError::MissingDescriptor)
        ));
        assert!(matches!(
            inspect_jar_bytes(&jar_with_entries(&[("Plugin.yml", None)])),
            Err(PluginJarError::MissingDescriptor)
        ));

        // Nested copies, file or directory, are not root descriptors.
        assert!(matches!(
            inspect_jar_bytes(&jar(&[("nested/plugin.yml", BUKKIT)])),
            Err(PluginJarError::MissingDescriptor)
        ));
        assert!(matches!(
            inspect_jar_bytes(&jar_with_entries(&[("nested/plugin.yml", None)])),
            Err(PluginJarError::MissingDescriptor)
        ));

        // The exact root file is still selected beside a nested copy.
        let metadata = inspect_jar_bytes(&jar(&[
            (
                "nested/plugin.yml",
                b"name: Nested\nversion: 1.0\nmain: a.B\n".as_slice(),
            ),
            (BUKKIT_DESCRIPTOR, BUKKIT),
        ]))
        .unwrap();
        assert_eq!(metadata.bukkit.unwrap().name, "Forest");

        // A directory in one slot does not displace another descriptor.
        let paper: &[u8] = b"name: Forest\nversion: 2.0.0\nmain: com.example.ForestPlugin\n";
        let metadata = inspect_jar_bytes(&jar_with_entries(&[
            ("plugin.yml", None),
            (PAPER_DESCRIPTOR, Some(paper)),
        ]))
        .unwrap();
        assert!(metadata.bukkit.is_none());
        assert!(metadata.paper.is_some());
    }

    #[test]
    fn unsupported_host_descriptors_are_not_recognized() {
        let unsupported = [
            "velocity-plugin.json",
            "bungee.yml",
            "META-INF/neoforge.mods.toml",
            "META-INF/mods.toml",
        ];
        for name in unsupported {
            assert!(descriptor_slot(name).is_none(), "recognized {name}");
            assert!(
                matches!(
                    inspect_jar_bytes(&jar(&[(name, b"name: Forest\n")])),
                    Err(PluginJarError::MissingDescriptor)
                ),
                "a jar with only {name} was accepted"
            );

            let metadata =
                inspect_jar_bytes(&jar(&[(BUKKIT_DESCRIPTOR, BUKKIT), (name, b"")])).unwrap();
            assert!(metadata.bukkit.is_some(), "{name} displaced plugin.yml");
            assert!(metadata.paper.is_none());
            assert!(metadata.fabric.is_none());
        }
    }

    #[test]
    fn exact_descriptor_size_limit_is_accepted() {
        let json = br#"{"schemaVersion":1,"id":"forest","version":"1.0.0"}"#;
        let mut padded = json.to_vec();
        padded.resize(MAX_DESCRIPTOR_BYTES as usize, b' ');
        assert_eq!(padded.len() as u64, MAX_DESCRIPTOR_BYTES);

        let metadata = inspect_jar_bytes(&jar(&[(FABRIC_DESCRIPTOR, padded.as_slice())])).unwrap();
        assert_eq!(metadata.fabric.unwrap().id, "forest");
    }

    #[test]
    fn archive_entry_count_boundary() {
        let mut at_limit: Vec<(String, Vec<u8>)> = (0..(MAX_ARCHIVE_ENTRIES - 1))
            .map(|index| (format!("e{index}.txt"), Vec::new()))
            .collect();
        at_limit.push((BUKKIT_DESCRIPTOR.to_owned(), BUKKIT.to_vec()));
        assert_eq!(at_limit.len(), MAX_ARCHIVE_ENTRIES);
        assert!(inspect_jar_bytes(&jar_owned(&at_limit)).is_ok());

        let mut over_limit = at_limit;
        over_limit.push(("extra.txt".to_owned(), Vec::new()));
        assert!(matches!(
            inspect_jar_bytes(&jar_owned(&over_limit)),
            Err(PluginJarError::ArchiveEntryCountExceeded)
        ));
    }

    #[test]
    fn metadata_descriptor_count_boundary() {
        let mut at_limit: Vec<(String, Vec<u8>)> = (0..(MAX_METADATA_DESCRIPTORS - 1))
            .map(|index| (format!("d{index}.yml"), Vec::new()))
            .collect();
        at_limit.push((BUKKIT_DESCRIPTOR.to_owned(), BUKKIT.to_vec()));
        assert_eq!(at_limit.len(), MAX_ARCHIVE_ENTRIES);
        assert!(inspect_jar_bytes(&jar_owned(&at_limit)).is_ok());

        // The archive entry cap is the outer bound, so it reports first.
        let mut over_limit = at_limit;
        over_limit.push(("extra.yml".to_owned(), Vec::new()));
        assert!(matches!(
            inspect_jar_bytes(&jar_owned(&over_limit)),
            Err(PluginJarError::ArchiveEntryCountExceeded)
        ));
    }

    #[test]
    fn metadata_like_bounds_only_yaml_entries() {
        // Descriptor entries are also counted through `descriptor_slot`; this
        // pins the current YAML-only bound instead of expanding it.
        assert!(is_metadata_like("plugin.yml"));
        assert!(is_metadata_like("PAPER.YAML"));
        assert!(!is_metadata_like("fabric.mod.json"));
        assert!(!is_metadata_like("mods.toml"));
    }

    #[test]
    fn invalid_archive_bytes_are_refused() {
        assert!(matches!(
            inspect_jar_bytes(b"not a zip archive"),
            Err(PluginJarError::InvalidArchive)
        ));
        let bytes = jar(&[("plugin.yml", BUKKIT)]);
        assert!(matches!(
            inspect_jar_bytes(&bytes[..bytes.len() - 1]),
            Err(PluginJarError::InvalidArchive)
        ));
    }

    #[test]
    fn empty_descriptors_are_refused() {
        assert!(matches!(
            inspect_jar_bytes(&jar(&[("plugin.yml", b"")])),
            Err(PluginJarError::MissingDescriptorField("plugin.yml", "name"))
        ));
        assert!(matches!(
            inspect_jar_bytes(&jar(&[("paper-plugin.yml", b"# comment only\n")])),
            Err(PluginJarError::MissingDescriptorField(
                "paper-plugin.yml",
                "name"
            ))
        ));
        assert!(matches!(
            inspect_jar_bytes(&jar(&[("fabric.mod.json", b"{}")])),
            Err(PluginJarError::InvalidDescriptor("fabric.mod.json"))
        ));
    }

    #[test]
    fn descriptors_with_bom_and_crlf_are_accepted() {
        let yaml: &[u8] =
            b"\xef\xbb\xbfname: Forest\r\nversion: 1.0\r\nmain: com.example.ForestPlugin\r\n";
        let metadata = inspect_jar_bytes(&jar(&[("plugin.yml", yaml)])).unwrap();
        assert_eq!(metadata.bukkit.unwrap().name, "Forest");
    }

    #[test]
    fn more_unsafe_entry_paths_are_refused() {
        for name in [
            "/plugin.yml",
            "plugin.yml.",
            "./plugin.yml",
            "con/plugin.yml",
            "..\\plugin.yml",
        ] {
            assert!(
                matches!(
                    inspect_jar_bytes(&jar(&[(name, BUKKIT)])),
                    Err(PluginJarError::UnsupportedEntryPath)
                ),
                "entry name was accepted: {name}"
            );
        }
    }
}
