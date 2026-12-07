// SPDX-License-Identifier: MPL-2.0
//! Offline, read-only inventory of managed Java generations.
//!
//! This module never downloads, launches Java, or changes the runtime root. It
//! reports well-formed `java-<major>-<sha256>` directories for majors that have
//! a compiled-in pin, so later settings and cleanup surfaces can show what is
//! already present. Presence is deliberately cheap; only [`verify`] re-hashes
//! the archive and extracted files.

use super::{
    artifact::{artifact, host_pins, Artifact},
    cache_name, inspect_supported, storage, RuntimeError, RuntimeStatus,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// Cheap state of an enumerated generation.
///
/// This value never means an archive passed a hash check. [`GenerationState::Ready`]
/// and [`GenerationState::Unverified`] only describe the pinned presence check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GenerationState {
    /// Matches the current pin and the expected files appear present.
    Ready,
    /// A generation whose archive or required files are missing or the wrong
    /// size. Preparing its major republishes a complete pinned generation.
    RepairNeeded,
    /// A well-formed generation for a supported major that does not match the
    /// current pin. It may be intact, but this build cannot lease it.
    Unverified,
}

/// One generation directory found under the runtime root.
///
/// `release` is only known when the digest matches the current pin. Older
/// generations record their release inside `home/release`, which the inventory
/// does not parse. Paths stay on the trusted side and are never serialized with
/// this value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Generation {
    pub major: u16,
    pub release: Option<&'static str>,
    pub archive_sha256: String,
    pub archive_bytes: u64,
    pub state: GenerationState,
    pub generation_dir: PathBuf,
}

/// Enumerate the generations of every host-supported major.
///
/// The call is read-only and offline. A missing root yields no rows and creates
/// nothing. Foreign names, staging directories and files are ignored; a link or
/// reparse point named like a generation is refused with
/// [`RuntimeError::UnsafeStorage`] instead of being followed.
pub fn inventory(root: &Path) -> Result<Vec<Generation>, RuntimeError> {
    inventory_with(root, &host_pins())
}

/// Inventory against an explicit pin table.
///
/// Host lookup is split out so offline tests can exercise the presence check
/// with a small synthetic archive, matching the pin injection used by
/// preparation tests.
pub(crate) fn inventory_with(
    root: &Path,
    pins: &[(u16, &'static Artifact)],
) -> Result<Vec<Generation>, RuntimeError> {
    if !storage::check_root(root)? {
        return Ok(Vec::new());
    }
    let mut generations = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Some((major, digest)) = parse_name(&name) else {
            continue;
        };
        let Some(spec) = pins
            .iter()
            .find(|(pinned, _)| *pinned == major)
            .map(|(_, spec)| *spec)
        else {
            continue;
        };
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)?;
        if storage::is_link(&metadata) {
            return Err(RuntimeError::UnsafeStorage);
        }
        if !metadata.is_dir() {
            continue;
        }
        let pinned = digest == spec.sha256;
        let (state, archive_bytes) = observe(&path, spec, pinned)?;
        generations.push(Generation {
            major,
            release: pinned.then_some(spec.release),
            archive_sha256: digest,
            archive_bytes,
            state,
            generation_dir: path,
        });
    }
    generations.sort_by(|left, right| {
        left.major
            .cmp(&right.major)
            .then_with(|| left.archive_sha256.cmp(&right.archive_sha256))
    });
    Ok(generations)
}

/// Run the full verification path for one generation returned by [`inventory`].
///
/// The archive hash and extracted-file checks run only when the generation
/// matches the host's current pin, because [`RuntimeStatus::Ready`] describes a
/// pinned, leasable runtime. A generation from an older pin cannot be leased by
/// this build, so it reports [`RuntimeStatus::RepairNeeded`] for its major.
pub fn verify(root: &Path, generation: &Generation) -> Result<RuntimeStatus, RuntimeError> {
    let Some(spec) = artifact(generation.major) else {
        return Ok(RuntimeStatus::Unsupported {
            major: generation.major,
        });
    };
    verify_with(root, generation, spec)
}

pub(crate) fn verify_with(
    root: &Path,
    generation: &Generation,
    spec: &Artifact,
) -> Result<RuntimeStatus, RuntimeError> {
    if generation.archive_sha256 != spec.sha256
        || generation.generation_dir != root.join(cache_name(generation.major, spec))
    {
        return Ok(RuntimeStatus::RepairNeeded {
            major: generation.major,
            release: spec.release,
            download_bytes: spec.archive_bytes,
        });
    }
    inspect_supported(root, generation.major, spec)
}

/// Parse only canonical `java-<major>-<sha256>` names. `cache_name` already
/// emits exactly this shape, and older pins differ only in the digest.
fn parse_name(name: &str) -> Option<(u16, String)> {
    let (major_text, digest) = name.strip_prefix("java-")?.split_once('-')?;
    let major: u16 = major_text.parse().ok()?;
    if major == 0 || major.to_string() != major_text {
        return None;
    }
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    {
        return None;
    }
    Some((major, digest.to_owned()))
}

/// Cheap presence check. It never hashes the archive or reads its contents.
fn observe(
    generation: &Path,
    spec: &Artifact,
    pinned: bool,
) -> Result<(GenerationState, u64), RuntimeError> {
    let home = generation.join("home");
    let home_present = ordinary_dir_present(&home)?;
    let mut complete = home_present;
    let archive_bytes = archive_length(&generation.join("source.archive"))?;
    if archive_bytes == 0 || (pinned && archive_bytes != spec.archive_bytes) {
        complete = false;
    }
    if home_present {
        for file in ["release", spec.executable(), spec.compiler()] {
            if !regular_file_present(&home, file)? {
                complete = false;
            }
        }
    }
    Ok((
        match (complete, pinned) {
            (true, true) => GenerationState::Ready,
            (true, false) => GenerationState::Unverified,
            (false, _) => GenerationState::RepairNeeded,
        },
        archive_bytes,
    ))
}

fn ordinary_dir_present(path: &Path) -> Result<bool, RuntimeError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if storage::is_link(&metadata) => Err(RuntimeError::UnsafeStorage),
        Ok(metadata) => Ok(metadata.is_dir()),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(error.into()),
    }
}

fn archive_length(path: &Path) -> Result<u64, RuntimeError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if storage::is_link(&metadata) => Err(RuntimeError::UnsafeStorage),
        Ok(metadata) if metadata.is_file() => {
            Ok(storage::open_regular(path, false)?.metadata()?.len())
        }
        Ok(_) => Ok(0),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(0)
        }
        Err(error) => Err(error.into()),
    }
}

fn regular_file_present(home: &Path, relative: &str) -> Result<bool, RuntimeError> {
    let rel = Path::new(relative);
    if let Some(parent) = rel.parent() {
        let mut current = home.to_path_buf();
        for component in parent.components() {
            current.push(component);
            if !ordinary_dir_present(&current)? {
                return Ok(false);
            }
        }
    }
    let path = home.join(rel);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if storage::is_link(&metadata) => Err(RuntimeError::UnsafeStorage),
        Ok(metadata) if metadata.is_file() => match storage::open_regular(&path, false) {
            Ok(_) => Ok(true),
            Err(RuntimeError::Storage(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                Ok(false)
            }
            Err(error) => Err(error),
        },
        Ok(_) => Ok(false),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(error.into()),
    }
}
