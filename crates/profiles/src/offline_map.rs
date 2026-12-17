// SPDX-License-Identifier: MPL-2.0
//! Read-only source contract for offline map data (CDESK-85, slice 85-A).
//!
//! This module names a map source and validates the path and layout
//! components a bounded reader may use. It performs no file I/O, decodes no
//! image and activates no UI. A tile presence never proves a world identity,
//! and nothing here selects a world from cache time: no timestamp is part of
//! the contract at all.
//!
//! # Provenance
//!
//! The JourneyMap mod is not public. Only forms documented by the public
//! JourneyMap documentation and TeamJM/journeymap-tools are pinned:
//!
//! - [`RootKind`]: `sp`, `mp`, and the reserved `mp/offline` child
//!   (`MinecraftDirectory.kt`).
//! - [`DimensionKey`]: the dimension directory name is the raw id
//!   (`Dimension.kt`). Only the three display names the public tools
//!   special-case are recognized; that allow-list is Carbon's conservative
//!   policy, not a claimed 6.0.x folder convention.
//! - [`LayerKey`]: `day`, `night`, `topo`, `biome` and numeric underground
//!   layers (`Dimension.kt`).
//! - [`TileCoord`]: `<x>,<z>.png` with x as column and z as row
//!   (`ImageStitcher.kt`). The strict canonical grammar is Carbon hardening.
//!
//! Every other root, dimension, layer, tile name or path component is
//! refused. Unknown input never falls back to a recognized neighbor.
//!
//! # Trust boundaries
//!
//! [`RelativePath`] validates untrusted request components. [`TrustedRoot`]
//! records that a caller-supplied absolute root is already normalized, and
//! [`InstanceDataRoot`] binds the JourneyMap data root to one instance UUID.
//! The contract never opens a file: reparse points, junctions, devices and
//! special files are refused on the opened handle by 85-B/C.
//!
//! World directory and path-component spelling is preserved exactly. Two
//! spellings that Windows folds onto one directory (case or Unicode
//! normalization variants) stay distinct keys here; 85-B discovery resolves
//! them against the actual directory listing instead of this contract
//! guessing.

use crate::world_preview::EntryKey;
use crate::WorldId;
use std::{
    fmt,
    path::{Path, PathBuf},
};
use uuid::Uuid;

/// Maximum depth of a validated relative request.
///
/// This is the structural bound the W1 witness was built against. It is not a
/// claim about a JourneyMap version.
pub const MAX_PATH_COMPONENTS: usize = 24;

/// JourneyMap's data directory below an instance's game directory.
pub const DATA_DIRECTORY: [&str; 2] = ["journeymap", "data"];

/// A refusal from the source contract.
///
/// Variants are deliberately closed: a caller maps them onto
/// `WorldMap::Unsupported` (layout or path) or reports a programming error
/// (bad root/budget) without inventing a new outcome.
///
/// This is the 85-A source-contract vocabulary only. 85-B discovery owns the
/// on-disk ambiguity outcomes (case-variant directories, duplicate tile keys,
/// two roots resolving to one key, depth mismatch) and will define them in
/// its own type rather than stretching this one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceError {
    /// A path component was empty (including a doubled or trailing separator).
    EmptyComponent,
    /// A component was `.` or `..`.
    ParentComponent,
    /// The request was absolute, including a drive-relative `C:name`.
    AbsolutePath,
    /// The request named a UNC share.
    UncPath,
    /// The request used a device namespace such as `\\?\` or `\\.\`.
    DevicePath,
    /// A component contained `/` or `\`.
    Separator,
    /// A component contained `:` or another character Windows cannot store.
    IllegalCharacter,
    /// A component was a reserved device name such as `CON` or `COM1`.
    ReservedName,
    /// A component ended in a dot or space, which Windows strips.
    TrailingDotOrSpace,
    /// A component contained a control character.
    ControlCharacter,
    /// The request was deeper than [`MAX_PATH_COMPONENTS`].
    TooManyComponents,
    /// A path join was given a root that is not absolute.
    RootNotAbsolute,
    /// A join root contained `.` or `..`.
    RootNotNormalized,
    /// A world key belonged to a different instance than the data root.
    InstanceMismatch,
    /// The root form was not exactly `sp`, `mp` or `mp/offline`.
    UnknownRoot,
    /// `offline` is reserved directly below `mp`.
    ReservedWorldDirectory,
    /// The dimension was not an exact recognized raw directory name.
    UnknownDimension,
    /// The layer was not a map type or a canonical signed layer.
    UnknownLayer,
    /// The tile name was not the exact canonical `<x>,<z>.png` form.
    MalformedTileName,
    /// The adapter version was zero.
    UnknownAdapterVersion,
    /// A read budget was zero or above a hard ceiling.
    InvalidBudget,
}

impl SourceError {
    /// Map a refusal onto the adapter plan's precedence step.
    ///
    /// The fixture's shorter labels (`parent_dir`, `absolute`, `device_name`,
    /// `unc`) name the same four conditions; the plan groups them as its
    /// `path_*` family, so this method returns the family-qualified spelling.
    pub fn reason(self) -> &'static str {
        match self {
            Self::EmptyComponent => "path_empty_component",
            Self::ParentComponent => "path_parent_dir",
            Self::AbsolutePath => "path_absolute",
            Self::UncPath => "path_unc",
            Self::DevicePath => "path_device_name",
            Self::Separator => "path_separator",
            Self::IllegalCharacter => "path_illegal_character",
            Self::ReservedName => "path_reserved_name",
            Self::TrailingDotOrSpace => "path_trailing_dot_or_space",
            Self::ControlCharacter => "path_control_character",
            Self::TooManyComponents => "path_components",
            Self::RootNotAbsolute => "path_root_not_absolute",
            Self::RootNotNormalized => "path_root_not_normalized",
            Self::InstanceMismatch => "instance_mismatch",
            Self::UnknownRoot => "root_layout",
            Self::ReservedWorldDirectory => "ambiguous_layout",
            Self::UnknownDimension => "unknown_dimension",
            Self::UnknownLayer => "unknown_layer",
            Self::MalformedTileName => "tile_name",
            Self::UnknownAdapterVersion => "adapter_version",
            Self::InvalidBudget => "budget",
        }
    }
}

impl fmt::Display for SourceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::EmptyComponent => "a path component is empty",
            Self::ParentComponent => "a path component is '.' or '..'",
            Self::AbsolutePath => "the path is absolute",
            Self::UncPath => "the path is a UNC share",
            Self::DevicePath => "the path uses a device namespace",
            Self::Separator => "a path component contains a separator",
            Self::IllegalCharacter => "a path component contains an illegal character",
            Self::ReservedName => "a path component is a reserved device name",
            Self::TrailingDotOrSpace => "a path component ends in a dot or space",
            Self::ControlCharacter => "a path component contains a control character",
            Self::TooManyComponents => "the path has too many components",
            Self::RootNotAbsolute => "the join root is not absolute",
            Self::RootNotNormalized => "the join root contains . or ..",
            Self::InstanceMismatch => "the world key belongs to another instance",
            Self::UnknownRoot => "the map root is not sp, mp or mp/offline",
            Self::ReservedWorldDirectory => "the world directory is reserved",
            Self::UnknownDimension => "the dimension directory is not recognized",
            Self::UnknownLayer => "the map layer directory is not recognized",
            Self::MalformedTileName => "the tile name is not canonical x,z.png",
            Self::UnknownAdapterVersion => "the adapter version is zero",
            Self::InvalidBudget => "the read budget is not bounded",
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for SourceError {}

/// The authorized JourneyMap data root of one instance.
///
/// `game` is Carbon's instance layout (the instance owns its game directory);
/// `journeymap/data` is the JourneyMap data directory from the public
/// tooling. The composition is recorded as an inference, not as a JourneyMap
/// convention.
///
/// The instance UUID travels with the path: composing a [`WorldKey`] from
/// another instance is refused instead of silently reading the wrong map.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstanceDataRoot {
    instance: Uuid,
    relative: RelativePath,
}

impl InstanceDataRoot {
    /// The instance this data root belongs to.
    pub fn instance(&self) -> Uuid {
        self.instance
    }

    /// The data root relative to the instance directory.
    pub fn relative_path(&self) -> &RelativePath {
        &self.relative
    }

    /// Compose one world path below this data root.
    ///
    /// Returns [`SourceError::InstanceMismatch`] when `world` belongs to a
    /// different instance.
    pub fn world_path(&self, world: &WorldKey) -> Result<RelativePath, SourceError> {
        if world.instance() != self.instance {
            return Err(SourceError::InstanceMismatch);
        }
        self.relative.join_path(&world.relative_path()?)
    }

    /// Compose one absolute world path below a trusted instance directory.
    pub fn contained_world_path(
        &self,
        instance_root: &TrustedRoot,
        world: &WorldKey,
    ) -> Result<PathBuf, SourceError> {
        Ok(instance_root.join(&self.world_path(world)?))
    }
}

/// The JourneyMap data root of `instance`.
pub fn instance_data_root(instance: Uuid) -> Result<InstanceDataRoot, SourceError> {
    Ok(InstanceDataRoot {
        instance,
        relative: RelativePath::from_strings(&["game"])?
            .join_path(&RelativePath::from_strings(&DATA_DIRECTORY)?)?,
    })
}

/// One validated path component: a single ordinary file or directory name.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Component(String);

impl Component {
    /// Validate one component of an untrusted path.
    ///
    /// The component count is capped by [`RelativePath`]; a single name's
    /// length is left to the filesystem and the opened handle in 85-B.
    pub fn parse(raw: &str) -> Result<Self, SourceError> {
        if raw.is_empty() {
            return Err(SourceError::EmptyComponent);
        }
        if raw == "." || raw == ".." {
            return Err(SourceError::ParentComponent);
        }
        if raw.contains(['/', '\\']) {
            return Err(SourceError::Separator);
        }
        if has_drive_prefix(raw) {
            return Err(SourceError::AbsolutePath);
        }
        if raw.chars().any(char::is_control) {
            return Err(SourceError::ControlCharacter);
        }
        if raw
            .chars()
            .any(|character| matches!(character, ':' | '<' | '>' | '"' | '|' | '?' | '*'))
        {
            return Err(SourceError::IllegalCharacter);
        }
        if raw.ends_with('.') || raw.ends_with(' ') {
            return Err(SourceError::TrailingDotOrSpace);
        }
        if is_reserved_name(raw) {
            return Err(SourceError::ReservedName);
        }
        Ok(Self(raw.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// True for `C:`-style drive prefixes, including drive-relative `C:name`.
fn has_drive_prefix(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Windows reserves these names with or without an extension.
fn is_reserved_name(raw: &str) -> bool {
    let stem = raw
        .split('.')
        .next()
        .unwrap_or(raw)
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) {
        return true;
    }
    // Windows also treats the superscript digits as COM/LPT numbers.
    ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|number| {
            matches!(
                number,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

/// A non-empty, bounded sequence of validated relative components.
///
/// There is no constructor from a pre-joined untrusted string other than
/// [`RelativePath::parse`], and no component can be absolute, a parent, a
/// device, a UNC share or a reserved name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelativePath {
    components: Vec<Component>,
}

impl RelativePath {
    /// Validate a slash- or backslash-separated relative request.
    ///
    /// Containment is a refusal, not a normalization pass: a parent
    /// component is rejected even when the normalized path would stay inside.
    pub fn parse(raw: &str) -> Result<Self, SourceError> {
        if raw.is_empty() {
            return Err(SourceError::EmptyComponent);
        }
        let device = raw.starts_with(r"\\?\")
            || raw.starts_with(r"\\.\")
            || raw.starts_with("//?/")
            || raw.starts_with("//./");
        if device {
            return Err(SourceError::DevicePath);
        }
        if raw.starts_with(r"\\") || raw.starts_with("//") {
            return Err(SourceError::UncPath);
        }
        if raw.starts_with(['/', '\\']) || has_drive_prefix(raw) {
            return Err(SourceError::AbsolutePath);
        }
        let mut components = Vec::new();
        for part in raw.split(['/', '\\']) {
            // Enforce the cap while splitting: an over-deep request must not
            // allocate one string per separator before it is refused.
            if components.len() == MAX_PATH_COMPONENTS {
                return Err(SourceError::TooManyComponents);
            }
            components.push(Component::parse(part)?);
        }
        Self::from_components(components)
    }

    /// Validate an already separated list of names.
    pub fn from_strings(parts: &[&str]) -> Result<Self, SourceError> {
        if parts.len() > MAX_PATH_COMPONENTS {
            return Err(SourceError::TooManyComponents);
        }
        let components = parts
            .iter()
            .map(|part| Component::parse(part))
            .collect::<Result<Vec<_>, _>>()?;
        Self::from_components(components)
    }

    /// Accept only a non-empty component list within [`MAX_PATH_COMPONENTS`].
    pub fn from_components(components: Vec<Component>) -> Result<Self, SourceError> {
        if components.is_empty() {
            return Err(SourceError::EmptyComponent);
        }
        if components.len() > MAX_PATH_COMPONENTS {
            return Err(SourceError::TooManyComponents);
        }
        Ok(Self { components })
    }

    /// Append one validated component, keeping the depth cap.
    pub fn join(&self, component: &Component) -> Result<Self, SourceError> {
        if self.components.len() >= MAX_PATH_COMPONENTS {
            return Err(SourceError::TooManyComponents);
        }
        let mut components = self.components.clone();
        components.push(component.clone());
        Ok(Self { components })
    }

    /// Append every component of another validated path, keeping the cap.
    pub fn join_path(&self, other: &Self) -> Result<Self, SourceError> {
        if self.components.len() + other.components.len() > MAX_PATH_COMPONENTS {
            return Err(SourceError::TooManyComponents);
        }
        let mut components = self.components.clone();
        components.extend(other.components.iter().cloned());
        Ok(Self { components })
    }

    pub fn components(&self) -> impl Iterator<Item = &Component> {
        self.components.iter()
    }

    /// Join validated components; the result stays below its start.
    pub fn as_path(&self) -> PathBuf {
        let mut path = PathBuf::new();
        for component in &self.components {
            path.push(component.as_str());
        }
        path
    }
}

/// An absolute root that is already normalized and free of device prefixes.
///
/// Construction refuses relative roots, `.`/`..` components, UNC shares and
/// device namespaces, so joining a [`RelativePath`] cannot escape it
/// lexically. The caller still grounds it in a real directory: this is a
/// string-shape guarantee, not an opened-handle one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrustedRoot {
    path: PathBuf,
}

impl TrustedRoot {
    /// Validate an absolute, normalized root directory.
    pub fn new(path: impl Into<PathBuf>) -> Result<Self, SourceError> {
        let path = path.into();
        if !path.is_absolute() {
            return Err(SourceError::RootNotAbsolute);
        }
        // The prefix is checked first: a device namespace such as `\\.\`
        // contains a literal `.` that is part of the namespace, not a
        // traversal component.
        #[cfg(windows)]
        for component in path.components() {
            if let std::path::Component::Prefix(prefix) = component {
                match prefix.kind() {
                    std::path::Prefix::Disk(_) => {}
                    std::path::Prefix::UNC(_, _) | std::path::Prefix::VerbatimUNC(_, _) => {
                        return Err(SourceError::UncPath);
                    }
                    _ => return Err(SourceError::DevicePath),
                }
            }
        }
        // `Path::components` normalizes away `.`, so inspect the text too.
        if path
            .to_string_lossy()
            .split(['/', std::path::MAIN_SEPARATOR])
            .any(|part| part == "." || part == "..")
        {
            return Err(SourceError::RootNotNormalized);
        }
        Ok(Self { path })
    }

    pub fn as_path(&self) -> &Path {
        &self.path
    }

    /// Join a validated relative path below this root.
    pub fn join(&self, relative: &RelativePath) -> PathBuf {
        self.path.join(relative.as_path())
    }
}

/// Join a validated relative path below a trusted absolute root.
///
/// This is a lexical containment guarantee only. A caller that opens the
/// result must still refuse reparse points, junctions, devices and special
/// files on the opened handle: the handle is the authority, not this string.
pub fn contained_path(root: &Path, relative: &RelativePath) -> Result<PathBuf, SourceError> {
    Ok(TrustedRoot::new(root)?.join(relative))
}

/// The three documented JourneyMap world roots below the data directory.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RootKind {
    Sp,
    Mp,
    /// The reserved `mp/offline` child of `mp`.
    MpOffline,
}

impl RootKind {
    pub const ALL: [Self; 3] = [Self::Sp, Self::Mp, Self::MpOffline];

    /// Parse only the exact documented forms. Case and separators are not
    /// normalized.
    pub fn parse(raw: &str) -> Result<Self, SourceError> {
        match raw {
            "sp" => Ok(Self::Sp),
            "mp" => Ok(Self::Mp),
            "mp/offline" => Ok(Self::MpOffline),
            _ => Err(SourceError::UnknownRoot),
        }
    }

    /// The exact relative root below the journey map data directory.
    pub fn relative_path(self) -> Result<RelativePath, SourceError> {
        match self {
            Self::Sp => RelativePath::from_strings(&["sp"]),
            Self::Mp => RelativePath::from_strings(&["mp"]),
            Self::MpOffline => RelativePath::from_strings(&["mp", "offline"]),
        }
    }
}

/// A dimension directory name, exact and case-sensitive.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum DimensionKey {
    Overworld,
    Nether,
    End,
}

impl DimensionKey {
    pub const ALL: [Self; 3] = [Self::Overworld, Self::Nether, Self::End];

    /// Recognize only exact raw names.
    ///
    /// A namespaced id such as `minecraft:the_nether` is `Unsupported`; it is
    /// never stripped, aliased or case-folded onto `the_nether`.
    pub fn parse(raw: &str) -> Result<Self, SourceError> {
        match raw {
            "overworld" => Ok(Self::Overworld),
            "the_nether" => Ok(Self::Nether),
            "the_end" => Ok(Self::End),
            _ => Err(SourceError::UnknownDimension),
        }
    }

    /// Read the dimension of a confirmed entry.
    ///
    /// The entry is the authority for the visit, not for the map layout. Its
    /// dimension is accepted only when it already is an exact raw directory
    /// name; a namespaced id cannot produce a source until a qualified
    /// observer records a confirmed directory form.
    pub fn from_entry(entry: &EntryKey) -> Result<Self, SourceError> {
        Self::parse(&entry.dimension)
    }

    pub fn directory_name(self) -> &'static str {
        match self {
            Self::Overworld => "overworld",
            Self::Nether => "the_nether",
            Self::End => "the_end",
        }
    }
}

/// A JourneyMap map-type layer directory.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum MapType {
    Day,
    Night,
    Topo,
    Biome,
}

impl MapType {
    pub const ALL: [Self; 4] = [Self::Day, Self::Night, Self::Topo, Self::Biome];

    pub fn directory_name(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Night => "night",
            Self::Topo => "topo",
            Self::Biome => "biome",
        }
    }
}

/// A map type or a signed underground layer.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum LayerKey {
    Map(MapType),
    Underground(i32),
}

impl LayerKey {
    /// Parse only the documented forms with a canonical spelling.
    ///
    /// Non-canonical numeric names (`+1`, `01`, `-0`) are refused rather than
    /// collapsed onto a second directory with the same key. The W1 manifest's
    /// `^-?[0-9]+$` is the discovery input pattern; this canonical check is the
    /// narrower Carbon policy so `01` and `1` can never name one key.
    pub fn parse(raw: &str) -> Result<Self, SourceError> {
        match raw {
            "day" => Ok(Self::Map(MapType::Day)),
            "night" => Ok(Self::Map(MapType::Night)),
            "topo" => Ok(Self::Map(MapType::Topo)),
            "biome" => Ok(Self::Map(MapType::Biome)),
            _ => {
                let layer: i32 = raw.parse().map_err(|_| SourceError::UnknownLayer)?;
                if layer.to_string() != raw {
                    return Err(SourceError::UnknownLayer);
                }
                Ok(Self::Underground(layer))
            }
        }
    }

    pub fn directory_name(self) -> String {
        match self {
            Self::Map(map) => map.directory_name().to_owned(),
            Self::Underground(layer) => layer.to_string(),
        }
    }
}

/// A tile grid coordinate, ordered x (column) then z (row).
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TileCoord {
    pub x: i32,
    pub z: i32,
}

impl TileCoord {
    pub fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    /// Parse exactly `^(-?[0-9]+),(-?[0-9]+)\.png$` in canonical decimal form.
    ///
    /// Leading zeros, a leading `+`, `-0`, extra components and out-of-range
    /// coordinates are refused. Negative coordinates keep their sign.
    pub fn parse_file_name(raw: &str) -> Result<Self, SourceError> {
        let stem = raw
            .strip_suffix(".png")
            .ok_or(SourceError::MalformedTileName)?;
        let (x, z) = stem.split_once(',').ok_or(SourceError::MalformedTileName)?;
        if z.contains(',') {
            return Err(SourceError::MalformedTileName);
        }
        Ok(Self {
            x: canonical_i32(x)?,
            z: canonical_i32(z)?,
        })
    }

    pub fn file_name(self) -> String {
        format!("{},{}.png", self.x, self.z)
    }
}

fn canonical_i32(raw: &str) -> Result<i32, SourceError> {
    let value: i32 = raw.parse().map_err(|_| SourceError::MalformedTileName)?;
    if value.to_string() != raw {
        return Err(SourceError::MalformedTileName);
    }
    Ok(value)
}

/// The outermost source namespace: one instance, one root, one opaque world
/// directory.
///
/// Equal display names never merge: the instance UUID is part of the key.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct WorldKey {
    instance: Uuid,
    root: RootKind,
    directory: Component,
}

impl WorldKey {
    /// Name a world directory under one instance root.
    ///
    /// `directory` is opaque: it is never a display name, never a Carbon save
    /// directory and never a server address. `offline` is reserved directly
    /// below `mp` so it cannot be a multiplayer world by accident. The check is
    /// ASCII case-insensitive because Windows stores `Offline` and `offline`
    /// as one directory.
    ///
    /// The spelling is otherwise preserved exactly: case or Unicode
    /// normalization variants stay distinct keys until 85-B reconciliation
    /// against the directory listing.
    pub fn new(instance: Uuid, root: RootKind, directory: &str) -> Result<Self, SourceError> {
        let directory = Component::parse(directory)?;
        if root == RootKind::Mp && directory.as_str().eq_ignore_ascii_case("offline") {
            return Err(SourceError::ReservedWorldDirectory);
        }
        Ok(Self {
            instance,
            root,
            directory,
        })
    }

    /// Carry the instance identity of a projected world.
    ///
    /// [`WorldId::directory`] is a save-directory name. No public source
    /// establishes how it maps onto a JourneyMap world directory, so it is
    /// deliberately not used here: the JourneyMap directory is supplied
    /// separately and stays opaque.
    pub fn for_world(
        world: &WorldId,
        root: RootKind,
        directory: &str,
    ) -> Result<Self, SourceError> {
        Self::new(world.instance, root, directory)
    }

    /// Carry the instance identity of a confirmed entry.
    ///
    /// The destination is not consulted: it does not say whether multiplayer
    /// data lives under `mp` or `mp/offline`, and tile presence never selects
    /// a root. The world directory is supplied separately.
    pub fn for_entry(
        entry: &EntryKey,
        root: RootKind,
        directory: &str,
    ) -> Result<Self, SourceError> {
        Self::new(entry.instance, root, directory)
    }

    pub fn instance(&self) -> Uuid {
        self.instance
    }

    pub fn root(&self) -> RootKind {
        self.root
    }

    pub fn directory(&self) -> &str {
        self.directory.as_str()
    }

    /// The world path below the JourneyMap data directory.
    pub fn relative_path(&self) -> Result<RelativePath, SourceError> {
        self.root.relative_path()?.join(&self.directory)
    }
}

/// One named map source: world, exact dimension, layer and adapter revision.
///
/// The adapter revision namespaces Carbon's interpretation. It is not a
/// JourneyMap version pin: no version is qualified by this slice.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct MapSourceId {
    world: WorldKey,
    dimension: DimensionKey,
    layer: LayerKey,
    adapter_version: u16,
}

impl MapSourceId {
    pub fn new(
        world: WorldKey,
        dimension: DimensionKey,
        layer: LayerKey,
        adapter_version: u16,
    ) -> Result<Self, SourceError> {
        if adapter_version == 0 {
            return Err(SourceError::UnknownAdapterVersion);
        }
        Ok(Self {
            world,
            dimension,
            layer,
            adapter_version,
        })
    }

    pub fn world(&self) -> &WorldKey {
        &self.world
    }

    pub fn dimension(&self) -> DimensionKey {
        self.dimension
    }

    pub fn layer(&self) -> LayerKey {
        self.layer
    }

    pub fn adapter_version(&self) -> u16 {
        self.adapter_version
    }

    /// The layer path below the JourneyMap data directory.
    pub fn relative_path(&self) -> Result<RelativePath, SourceError> {
        let dimension = Component::parse(self.dimension.directory_name())?;
        let layer = Component::parse(&self.layer.directory_name())?;
        self.world.relative_path()?.join(&dimension)?.join(&layer)
    }
}

/// One tile request identity: a source plus an exact grid coordinate.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TileKey {
    source: MapSourceId,
    coordinate: TileCoord,
}

impl TileKey {
    pub fn new(source: MapSourceId, coordinate: TileCoord) -> Self {
        Self { source, coordinate }
    }

    pub fn source(&self) -> &MapSourceId {
        &self.source
    }

    pub fn coordinate(&self) -> TileCoord {
        self.coordinate
    }

    /// The exact tile path below the JourneyMap data directory.
    pub fn relative_path(&self) -> Result<RelativePath, SourceError> {
        self.source
            .relative_path()?
            .join(&Component::parse(&self.coordinate.file_name())?)
    }
}

/// An explicit per-request read budget.
///
/// There is deliberately no default: the production byte cap is not qualified
/// by real samples, so every request must state its bounds. This slice only
/// declares the type; the bounded read and decode belong to 85-C.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TileBudget {
    max_tiles: u32,
    max_tile_bytes: u64,
    max_decoded_pixels: u64,
}

impl TileBudget {
    /// Tile edge from the W1 manifest and the public stitcher's stride.
    pub const TILE_EXTENT: u32 = 512;

    /// Pixels in one decoded tile: `TILE_EXTENT * TILE_EXTENT`.
    pub const TILE_PIXELS: u64 = Self::TILE_EXTENT as u64 * Self::TILE_EXTENT as u64;

    /// Hard decode ceiling from the adapter plan. It is a ceiling, not a
    /// production recommendation.
    pub const MAX_DECODED_PIXELS: u64 = 1024 * 1024;

    /// Build a budget whose aggregate decode allowance covers every tile.
    ///
    /// `max_decoded_pixels` is an aggregate ceiling, so
    /// `max_tiles * TILE_PIXELS` must not exceed it.
    pub fn new(
        max_tiles: u32,
        max_tile_bytes: u64,
        max_decoded_pixels: u64,
    ) -> Result<Self, SourceError> {
        if max_tiles == 0
            || max_tile_bytes == 0
            || max_decoded_pixels == 0
            || max_decoded_pixels > Self::MAX_DECODED_PIXELS
            || u64::from(max_tiles) * Self::TILE_PIXELS > max_decoded_pixels
        {
            return Err(SourceError::InvalidBudget);
        }
        Ok(Self {
            max_tiles,
            max_tile_bytes,
            max_decoded_pixels,
        })
    }

    pub fn max_tiles(self) -> u32 {
        self.max_tiles
    }

    pub fn max_tile_bytes(self) -> u64 {
        self.max_tile_bytes
    }

    pub fn max_decoded_pixels(self) -> u64 {
        self.max_decoded_pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_preview::{Destination, EntryKey};

    fn instance(seed: u128) -> Uuid {
        Uuid::from_u128(seed)
    }

    fn entry(instance: Uuid, dimension: &str) -> EntryKey {
        EntryKey {
            instance,
            sequence: 1,
            destination: Destination::LocalWorld("Forest".into()),
            dimension: dimension.into(),
        }
    }

    fn source(world: WorldKey, dimension: &str, layer: &str) -> MapSourceId {
        MapSourceId::new(
            world,
            DimensionKey::parse(dimension).unwrap(),
            LayerKey::parse(layer).unwrap(),
            1,
        )
        .unwrap()
    }

    #[test]
    fn only_the_three_documented_roots_are_accepted() {
        assert_eq!(RootKind::parse("sp"), Ok(RootKind::Sp));
        assert_eq!(RootKind::parse("mp"), Ok(RootKind::Mp));
        assert_eq!(RootKind::parse("mp/offline"), Ok(RootKind::MpOffline));

        for refused in [
            "",
            "offline",
            "mp\\offline",
            "mp/Offline",
            "SP",
            "sp/",
            "mp/",
            "mp/offline/world",
            "./sp",
        ] {
            assert_eq!(
                RootKind::parse(refused),
                Err(SourceError::UnknownRoot),
                "{refused:?}"
            );
        }
    }

    #[test]
    fn root_kinds_keep_their_exact_relative_layout() {
        assert_eq!(
            RootKind::Sp.relative_path().unwrap().as_path(),
            Path::new("sp")
        );
        assert_eq!(
            RootKind::Mp.relative_path().unwrap().as_path(),
            Path::new("mp")
        );
        assert_eq!(
            RootKind::MpOffline.relative_path().unwrap().as_path(),
            Path::new("mp").join("offline")
        );
        let data = instance_data_root(instance(10)).unwrap();
        assert_eq!(data.instance(), instance(10));
        assert_eq!(
            data.relative_path().as_path(),
            Path::new("game").join("journeymap").join("data")
        );
    }

    #[test]
    fn equal_world_names_never_merge_across_instances_or_roots() {
        let a = instance(1);
        let b = instance(2);
        let base = WorldKey::new(a, RootKind::Sp, "server-world-42").unwrap();

        assert_eq!(
            base,
            WorldKey::new(a, RootKind::Sp, "server-world-42").unwrap()
        );
        assert_ne!(
            base,
            WorldKey::new(b, RootKind::Sp, "server-world-42").unwrap()
        );
        assert_ne!(
            base,
            WorldKey::new(a, RootKind::Mp, "server-world-42").unwrap()
        );
        assert_ne!(
            base,
            WorldKey::new(a, RootKind::MpOffline, "server-world-42").unwrap()
        );

        // Three roots can share one display name; the full path separates them.
        let paths = [
            WorldKey::new(a, RootKind::Sp, "same").unwrap(),
            WorldKey::new(a, RootKind::Mp, "same").unwrap(),
            WorldKey::new(a, RootKind::MpOffline, "same").unwrap(),
        ]
        .map(|key| key.relative_path().unwrap().as_path());
        assert_eq!(paths[0], Path::new("sp").join("same"));
        assert_eq!(paths[1], Path::new("mp").join("same"));
        assert_eq!(paths[2], Path::new("mp").join("offline").join("same"));
        assert_ne!(paths[0], paths[1]);
        assert_ne!(paths[1], paths[2]);
    }

    #[test]
    fn offline_is_reserved_directly_below_mp() {
        let a = instance(3);
        // Windows resolves these spellings to the same directory as `offline`.
        for reserved in ["offline", "Offline", "OFFLINE", "oFfLiNe"] {
            assert_eq!(
                WorldKey::new(a, RootKind::Mp, reserved),
                Err(SourceError::ReservedWorldDirectory),
                "{reserved:?}"
            );
        }
        assert!(WorldKey::new(a, RootKind::MpOffline, "offline").is_ok());
        assert!(WorldKey::new(a, RootKind::MpOffline, "Offline").is_ok());
        assert!(WorldKey::new(a, RootKind::Sp, "offline").is_ok());
    }

    #[test]
    fn world_directory_is_one_opaque_component() {
        let a = instance(4);
        for refused in [
            "", ".", "..", "a/b", "a\\b", "C:", "C:world", "CON", "con.txt", "COM1", "name.",
            "name ", "a:b", "a?b",
        ] {
            assert!(
                WorldKey::new(a, RootKind::Sp, refused).is_err(),
                "{refused:?}"
            );
        }
        for accepted in ["world-alpha", "server-world-42", "offline", "世界"] {
            assert!(
                WorldKey::new(a, RootKind::Sp, accepted).is_ok(),
                "{accepted:?}"
            );
        }
    }

    #[test]
    fn dimension_is_exact_raw_name_and_never_aliased() {
        for (raw, expected) in [
            ("overworld", DimensionKey::Overworld),
            ("the_nether", DimensionKey::Nether),
            ("the_end", DimensionKey::End),
        ] {
            assert_eq!(DimensionKey::parse(raw), Ok(expected));
        }

        for refused in [
            "",
            "minecraft:the_nether",
            "minecraft:overworld",
            "modsauce:custom_dim",
            "Overworld",
            "overworld ",
            "custom_dim",
            "nether",
            "the_nether/",
        ] {
            assert_eq!(
                DimensionKey::parse(refused),
                Err(SourceError::UnknownDimension),
                "{refused:?}"
            );
        }

        // The namespaced form is never folded onto its bare neighbor.
        assert_ne!(
            DimensionKey::parse("minecraft:the_nether"),
            Ok(DimensionKey::Nether)
        );
    }

    #[test]
    fn confirmed_entry_dimension_is_refused_when_namespaced() {
        let a = instance(5);
        assert_eq!(
            DimensionKey::from_entry(&entry(a, "minecraft:overworld")),
            Err(SourceError::UnknownDimension)
        );
        assert_eq!(
            DimensionKey::from_entry(&entry(a, "overworld")),
            Ok(DimensionKey::Overworld)
        );
    }

    #[test]
    fn layer_is_a_map_type_or_a_canonical_signed_layer() {
        assert_eq!(LayerKey::parse("day"), Ok(LayerKey::Map(MapType::Day)));
        assert_eq!(LayerKey::parse("night"), Ok(LayerKey::Map(MapType::Night)));
        assert_eq!(LayerKey::parse("topo"), Ok(LayerKey::Map(MapType::Topo)));
        assert_eq!(LayerKey::parse("biome"), Ok(LayerKey::Map(MapType::Biome)));
        assert_eq!(LayerKey::parse("-1"), Ok(LayerKey::Underground(-1)));
        assert_eq!(LayerKey::parse("0"), Ok(LayerKey::Underground(0)));
        assert_eq!(LayerKey::parse("32"), Ok(LayerKey::Underground(32)));

        for refused in [
            "",
            "+1",
            "01",
            "-0",
            " 1",
            "1 ",
            "unknown_layer",
            "Day",
            "day\n",
            "99999999999",
        ] {
            assert_eq!(
                LayerKey::parse(refused),
                Err(SourceError::UnknownLayer),
                "{refused:?}"
            );
        }

        for layer in [
            LayerKey::Map(MapType::Day),
            LayerKey::Underground(-1),
            LayerKey::Underground(0),
        ] {
            assert_eq!(LayerKey::parse(&layer.directory_name()), Ok(layer));
        }
    }

    #[test]
    fn tile_name_is_exactly_signed_x_comma_z_png() {
        for (raw, x, z) in [
            ("0,0.png", 0, 0),
            ("-1,-1.png", -1, -1),
            ("12,-34.png", 12, -34),
            ("-2147483648,2147483647.png", i32::MIN, i32::MAX),
        ] {
            let coordinate = TileCoord::parse_file_name(raw).unwrap();
            assert_eq!(coordinate, TileCoord::new(x, z));
            assert_eq!(coordinate.file_name(), raw);
        }

        for refused in [
            "+1,0.png",
            "1,2,3.png",
            "1, 2.png",
            "not-a-tile.txt",
            "01,0.png",
            "-0,1.png",
            "1,0.PNG",
            "1,0.pngx",
            "1,0",
            ",1.png",
            "1,.png",
            "2147483648,0.png",
            "-2147483649,0.png",
        ] {
            assert_eq!(
                TileCoord::parse_file_name(refused),
                Err(SourceError::MalformedTileName),
                "{refused:?}"
            );
        }
    }

    #[test]
    fn path_attacks_are_refused_before_any_read() {
        // Five of the seven W1 path attacks are decidable from the grammar.
        for (raw, expected) in [
            ("../escape.png", SourceError::ParentComponent),
            ("/absolute/0,0.png", SourceError::AbsolutePath),
            (r"\\?\C:\device\0,0.png", SourceError::DevicePath),
            (r"\\server\share\0,0.png", SourceError::UncPath),
            (
                "sp/world-alpha/overworld/day/../../../../escape.png",
                SourceError::ParentComponent,
            ),
        ] {
            assert_eq!(RelativePath::parse(raw), Err(expected), "{raw:?}");
        }

        // The remaining two attacks are handle-level: a component name cannot
        // reveal a reparse point or a special file. 85-B/C must refuse them on
        // the opened handle; this contract never follows a link.
        assert!(RelativePath::parse("sp/world-alpha/overworld/day/link.png").is_ok());
        assert!(RelativePath::parse("sp/world-alpha/overworld/day/pipe").is_ok());
    }

    #[test]
    fn components_refuse_aliases_and_platform_escapes() {
        for (raw, expected) in [
            ("", SourceError::EmptyComponent),
            (".", SourceError::ParentComponent),
            ("..", SourceError::ParentComponent),
            ("a/b", SourceError::Separator),
            ("a\\b", SourceError::Separator),
            ("C:", SourceError::AbsolutePath),
            ("C:world", SourceError::AbsolutePath),
            ("a:b", SourceError::AbsolutePath),
            ("ab:c", SourceError::IllegalCharacter),
            ("a?b", SourceError::IllegalCharacter),
            ("a<b", SourceError::IllegalCharacter),
            ("name.", SourceError::TrailingDotOrSpace),
            ("name ", SourceError::TrailingDotOrSpace),
            ("CON", SourceError::ReservedName),
            ("con.txt", SourceError::ReservedName),
            ("NUL", SourceError::ReservedName),
            ("COM1", SourceError::ReservedName),
            ("LPT9", SourceError::ReservedName),
            ("COM¹", SourceError::ReservedName),
            ("LPT³", SourceError::ReservedName),
            ("CLOCK$", SourceError::ReservedName),
            ("a\u{0}b", SourceError::ControlCharacter),
            ("a\tb", SourceError::ControlCharacter),
        ] {
            assert_eq!(Component::parse(raw), Err(expected), "{raw:?}");
        }

        for accepted in ["sp", "world-alpha", "server-world-42", "-1", "世界"] {
            assert_eq!(
                Component::parse(accepted).unwrap().as_str(),
                accepted,
                "{accepted:?}"
            );
        }
    }

    #[test]
    fn component_count_is_capped_at_the_witness_bound() {
        let at_cap = vec!["a"; MAX_PATH_COMPONENTS].join("/");
        assert_eq!(
            RelativePath::parse(&at_cap).unwrap().components().count(),
            MAX_PATH_COMPONENTS
        );

        let over_cap = vec!["a"; MAX_PATH_COMPONENTS + 1].join("/");
        assert_eq!(
            RelativePath::parse(&over_cap),
            Err(SourceError::TooManyComponents)
        );

        // The cap is enforced while splitting: the 25th component is never
        // parsed, so an invalid tail cannot allocate or mask the depth refusal.
        let over_cap_with_parent_tail = vec!["a"; MAX_PATH_COMPONENTS].join("/") + "/..";
        assert_eq!(
            RelativePath::parse(&over_cap_with_parent_tail),
            Err(SourceError::TooManyComponents)
        );

        // Within the cap the specific refusal still wins.
        let parent_at_cap = vec!["a"; MAX_PATH_COMPONENTS - 1].join("/") + "/..";
        assert_eq!(
            RelativePath::parse(&parent_at_cap),
            Err(SourceError::ParentComponent)
        );

        // The separated-list entry point refuses an over-deep slice before
        // validating any of its parts.
        let parts = vec!["a"; MAX_PATH_COMPONENTS + 1];
        assert_eq!(
            RelativePath::from_strings(&parts),
            Err(SourceError::TooManyComponents)
        );

        assert_eq!(
            RelativePath::parse("sp/world/"),
            Err(SourceError::EmptyComponent)
        );
        assert_eq!(
            RelativePath::parse("sp//world"),
            Err(SourceError::EmptyComponent)
        );
    }

    #[test]
    fn contained_join_needs_a_normalized_absolute_root_and_stays_below_it() {
        let root = TrustedRoot::new(std::env::temp_dir()).unwrap();
        let relative = RelativePath::parse("sp/world-alpha/overworld/day/1,0.png").unwrap();
        let joined = root.join(&relative);
        assert!(joined.starts_with(root.as_path()));
        assert!(joined
            .components()
            .all(|component| !matches!(component, std::path::Component::ParentDir)));

        assert_eq!(
            contained_path(Path::new("relative"), &relative),
            Err(SourceError::RootNotAbsolute)
        );
        assert_eq!(
            TrustedRoot::new(std::env::temp_dir().join("..")),
            Err(SourceError::RootNotNormalized)
        );
        assert_eq!(
            TrustedRoot::new(std::env::temp_dir().join(".")),
            Err(SourceError::RootNotNormalized)
        );

        // A root that climbs out before the relative path is never trusted.
        let climbing = std::env::temp_dir().join("child").join("..");
        assert_eq!(
            contained_path(&climbing, &relative),
            Err(SourceError::RootNotNormalized)
        );
    }

    #[test]
    fn source_keys_derive_the_exact_layer_path_without_reading() {
        let world = WorldKey::new(instance(6), RootKind::MpOffline, "server-world-42").unwrap();
        let source = source(world, "the_nether", "-1");
        let tile = TileKey::new(source.clone(), TileCoord::new(-1, -1));

        assert_eq!(source.adapter_version(), 1);
        assert_eq!(source.dimension(), DimensionKey::Nether);
        assert_eq!(source.layer(), LayerKey::Underground(-1));
        assert_eq!(tile.source(), &source);
        assert_eq!(tile.coordinate(), TileCoord::new(-1, -1));
        assert_eq!(
            tile.relative_path().unwrap().as_path(),
            Path::new("mp")
                .join("offline")
                .join("server-world-42")
                .join("the_nether")
                .join("-1")
                .join("-1,-1.png")
        );
    }

    #[test]
    fn source_identity_includes_the_adapter_version() {
        let world = WorldKey::new(instance(7), RootKind::Sp, "world").unwrap();
        let first = source(world.clone(), "overworld", "day");
        let second = MapSourceId::new(
            world,
            DimensionKey::Overworld,
            LayerKey::Map(MapType::Day),
            2,
        )
        .unwrap();
        assert_ne!(first, second);
        assert_eq!(
            MapSourceId::new(
                first.world().clone(),
                DimensionKey::Overworld,
                LayerKey::Map(MapType::Day),
                0
            ),
            Err(SourceError::UnknownAdapterVersion)
        );
    }

    #[test]
    fn projected_world_and_confirmed_entry_lend_only_their_instance_identity() {
        let a = instance(8);
        let projected = WorldId::new(a, "save-folder");
        let world = WorldKey::for_world(&projected, RootKind::Sp, "world-alpha").unwrap();
        assert_eq!(world.instance(), a);
        assert_ne!(world.directory(), projected.directory.as_str());

        let confirmed = entry(a, "overworld");
        let from_entry = WorldKey::for_entry(&confirmed, RootKind::Sp, "world-alpha").unwrap();
        assert_eq!(from_entry.instance(), a);
        assert_eq!(from_entry, world);

        // Another instance with the same names is a different source.
        let other = WorldKey::for_entry(
            &entry(instance(9), "overworld"),
            RootKind::Sp,
            "world-alpha",
        )
        .unwrap();
        assert_ne!(from_entry, other);
    }

    #[test]
    fn confirmed_entry_supplies_instance_and_dimension_but_not_root_or_world_directory() {
        let a = instance(10);
        let projected = WorldId::new(a, "save-folder");
        let confirmed = entry(a, "overworld");

        // The entry supplies the same instance identity as a projected world.
        assert_eq!(
            WorldKey::for_entry(&confirmed, RootKind::Sp, "world-alpha").unwrap(),
            WorldKey::for_world(&projected, RootKind::Sp, "world-alpha").unwrap()
        );

        // The entry's dimension is carried exactly; a namespaced value is refused.
        assert_eq!(
            DimensionKey::from_entry(&confirmed),
            Ok(DimensionKey::Overworld)
        );
        assert_eq!(
            DimensionKey::from_entry(&entry(a, "minecraft:overworld")),
            Err(SourceError::UnknownDimension)
        );

        // Sequence and destination are not world-key inputs. A later entry and a
        // multiplayer entry for the same instance/root/directory keep the same key,
        // so neither can disambiguate the root or the opaque world directory.
        let later = EntryKey {
            sequence: 2,
            ..confirmed.clone()
        };
        let server = EntryKey {
            destination: Destination::Multiplayer(
                crate::ServerAddress::parse("play.example.org").unwrap(),
            ),
            ..confirmed.clone()
        };
        let sp = WorldKey::for_entry(&confirmed, RootKind::Sp, "world-alpha").unwrap();
        assert_eq!(
            WorldKey::for_entry(&later, RootKind::Sp, "world-alpha").unwrap(),
            sp
        );
        assert_eq!(
            WorldKey::for_entry(&server, RootKind::Sp, "world-alpha").unwrap(),
            sp
        );

        // Root comes from the provider layout, never from the entry: `mp` and the
        // reserved `mp/offline` are distinct, and `offline` is refused under `mp`.
        let mp = WorldKey::for_entry(&confirmed, RootKind::Mp, "world-alpha").unwrap();
        let mp_offline =
            WorldKey::for_entry(&confirmed, RootKind::MpOffline, "world-alpha").unwrap();
        assert_ne!(mp, mp_offline);
        assert_ne!(mp_offline, sp);
        assert_eq!(
            WorldKey::for_entry(&confirmed, RootKind::Mp, "offline"),
            Err(SourceError::ReservedWorldDirectory)
        );

        // Case variants stay distinct until 85-B reconciles them with a listing.
        assert_ne!(
            WorldKey::for_entry(&confirmed, RootKind::Sp, "World-Alpha").unwrap(),
            sp
        );
    }

    #[test]
    fn budget_has_no_default_and_covers_every_tile_under_the_decode_ceiling() {
        assert_eq!(
            TileBudget::new(0, 2048, TileBudget::TILE_PIXELS),
            Err(SourceError::InvalidBudget)
        );
        assert_eq!(
            TileBudget::new(1, 0, TileBudget::TILE_PIXELS),
            Err(SourceError::InvalidBudget)
        );
        assert_eq!(TileBudget::new(1, 2048, 0), Err(SourceError::InvalidBudget));
        assert_eq!(
            TileBudget::new(1, 2048, TileBudget::MAX_DECODED_PIXELS + 1),
            Err(SourceError::InvalidBudget)
        );

        // The aggregate ceiling must cover every tile the request may decode.
        for tiles in [5, 8] {
            assert_eq!(
                TileBudget::new(tiles, 2048, TileBudget::MAX_DECODED_PIXELS),
                Err(SourceError::InvalidBudget),
                "{tiles} tiles"
            );
        }
        assert_eq!(
            TileBudget::new(1, 2048, TileBudget::TILE_PIXELS - 1),
            Err(SourceError::InvalidBudget)
        );

        let budget = TileBudget::new(4, 2048, TileBudget::MAX_DECODED_PIXELS).unwrap();
        assert_eq!(budget.max_tiles(), 4);
        assert_eq!(budget.max_tile_bytes(), 2048);
        assert_eq!(budget.max_decoded_pixels(), TileBudget::MAX_DECODED_PIXELS);
        assert_eq!(4 * TileBudget::TILE_PIXELS, TileBudget::MAX_DECODED_PIXELS);
    }

    #[test]
    fn instance_data_root_refuses_a_foreign_world_key() {
        let a = instance(11);
        let b = instance(12);
        let data = instance_data_root(a).unwrap();
        let world = WorldKey::new(a, RootKind::Sp, "world-alpha").unwrap();
        assert_eq!(
            data.world_path(&world).unwrap().as_path(),
            Path::new("game")
                .join("journeymap")
                .join("data")
                .join("sp")
                .join("world-alpha")
        );

        let foreign = WorldKey::new(b, RootKind::Sp, "world-alpha").unwrap();
        assert_eq!(
            data.world_path(&foreign),
            Err(SourceError::InstanceMismatch)
        );

        let trusted = TrustedRoot::new(std::env::temp_dir()).unwrap();
        assert!(data
            .contained_world_path(&trusted, &world)
            .unwrap()
            .starts_with(trusted.as_path()));
        assert_eq!(
            data.contained_world_path(&trusted, &foreign),
            Err(SourceError::InstanceMismatch)
        );
    }

    #[cfg(windows)]
    #[test]
    fn trusted_root_refuses_unc_and_device_prefixes() {
        assert!(TrustedRoot::new(r"C:\temp").is_ok());
        assert_eq!(
            TrustedRoot::new(r"\\server\share"),
            Err(SourceError::UncPath)
        );
        assert_eq!(
            TrustedRoot::new(r"\\?\UNC\server\share"),
            Err(SourceError::UncPath)
        );
        assert_eq!(
            TrustedRoot::new(r"\\?\C:\temp"),
            Err(SourceError::DevicePath)
        );
        assert_eq!(
            TrustedRoot::new(r"\\.\C:\temp"),
            Err(SourceError::DevicePath)
        );
    }

    #[test]
    fn case_variant_world_directories_stay_distinct_until_discovery() {
        let a = instance(13);
        assert_ne!(
            WorldKey::new(a, RootKind::Sp, "World").unwrap(),
            WorldKey::new(a, RootKind::Sp, "world").unwrap()
        );
        // Only the reserved mp/offline child is matched case-insensitively.
        assert_eq!(
            WorldKey::new(a, RootKind::Mp, "Offline"),
            Err(SourceError::ReservedWorldDirectory)
        );
    }

    #[test]
    fn every_refusal_has_a_stable_reason() {
        for (error, reason) in [
            (SourceError::EmptyComponent, "path_empty_component"),
            (SourceError::ParentComponent, "path_parent_dir"),
            (SourceError::AbsolutePath, "path_absolute"),
            (SourceError::UncPath, "path_unc"),
            (SourceError::DevicePath, "path_device_name"),
            (SourceError::Separator, "path_separator"),
            (SourceError::IllegalCharacter, "path_illegal_character"),
            (SourceError::ReservedName, "path_reserved_name"),
            (
                SourceError::TrailingDotOrSpace,
                "path_trailing_dot_or_space",
            ),
            (SourceError::ControlCharacter, "path_control_character"),
            (SourceError::TooManyComponents, "path_components"),
            (SourceError::RootNotAbsolute, "path_root_not_absolute"),
            (SourceError::RootNotNormalized, "path_root_not_normalized"),
            (SourceError::InstanceMismatch, "instance_mismatch"),
            (SourceError::UnknownRoot, "root_layout"),
            (SourceError::ReservedWorldDirectory, "ambiguous_layout"),
            (SourceError::UnknownDimension, "unknown_dimension"),
            (SourceError::UnknownLayer, "unknown_layer"),
            (SourceError::MalformedTileName, "tile_name"),
            (SourceError::UnknownAdapterVersion, "adapter_version"),
            (SourceError::InvalidBudget, "budget"),
        ] {
            assert_eq!(error.reason(), reason, "{error:?}");
        }
    }

    #[test]
    fn variant_sets_name_every_member() {
        assert_eq!(
            RootKind::ALL,
            [RootKind::Sp, RootKind::Mp, RootKind::MpOffline]
        );
        assert_eq!(
            DimensionKey::ALL,
            [
                DimensionKey::Overworld,
                DimensionKey::Nether,
                DimensionKey::End
            ]
        );
        assert_eq!(
            MapType::ALL,
            [MapType::Day, MapType::Night, MapType::Topo, MapType::Biome]
        );
        for dimension in DimensionKey::ALL {
            assert_eq!(
                DimensionKey::parse(dimension.directory_name()),
                Ok(dimension)
            );
        }
        for map in MapType::ALL {
            assert_eq!(
                LayerKey::parse(map.directory_name()),
                Ok(LayerKey::Map(map))
            );
        }
    }

    #[test]
    fn w1_manifest_policy_examples_reconcile_without_the_fixture() {
        // Caps quoted by fixtures/offline-map-w1/manifest.json (W1 branch).
        assert_eq!(MAX_PATH_COMPONENTS, 24);
        assert_eq!(TileBudget::MAX_DECODED_PIXELS, 1_048_576);
        assert_eq!(TileBudget::TILE_EXTENT, 512);

        // roots: sp, mp and the reserved mp/offline child.
        for root in RootKind::ALL {
            assert!(root.relative_path().is_ok(), "{root:?}");
        }

        // dimension_policy: exact raw name only; namespaced ids are Unsupported.
        for raw in ["overworld", "the_nether", "the_end"] {
            assert!(DimensionKey::parse(raw).is_ok(), "{raw:?}");
        }
        for raw in [
            "minecraft:overworld",
            "minecraft:the_nether",
            "modsauce:custom_dim",
        ] {
            assert_eq!(
                DimensionKey::parse(raw),
                Err(SourceError::UnknownDimension),
                "{raw:?}"
            );
        }

        // layer_policy: map types plus signed numeric layers.
        for raw in ["day", "night", "topo", "biome", "-1", "0", "32"] {
            assert!(LayerKey::parse(raw).is_ok(), "{raw:?}");
        }

        // tile_name_policy: the negative example round-trips and the
        // manifest's rejected examples are refused.
        let negative = TileCoord::parse_file_name("-1,-1.png").unwrap();
        assert_eq!((negative.x, negative.z), (-1, -1));
        for raw in ["+1,0.png", "1,2,3.png", "1, 2.png", "not-a-tile.txt"] {
            assert_eq!(
                TileCoord::parse_file_name(raw),
                Err(SourceError::MalformedTileName),
                "{raw:?}"
            );
        }

        // Two instances can hold the same world and tile spellings.
        assert_ne!(
            WorldKey::new(instance(20), RootKind::Sp, "world-alpha").unwrap(),
            WorldKey::new(instance(21), RootKind::Sp, "world-alpha").unwrap()
        );

        // Five W1 path attacks are grammar-decidable here; the other two
        // (reparse point, special file) need the opened handle in 85-B/C.
        for raw in [
            "../escape.png",
            "/absolute/0,0.png",
            r"\\?\C:\device\0,0.png",
            r"\\server\share\0,0.png",
            "sp/world-alpha/overworld/day/../../../../escape.png",
        ] {
            assert!(RelativePath::parse(raw).is_err(), "{raw:?}");
        }

        // The .gitkeep world (a file where a world directory is expected) is
        // an 85-B discovery depth mismatch, not a grammar decision here.
    }
}
