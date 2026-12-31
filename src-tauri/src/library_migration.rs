// SPDX-License-Identifier: MPL-2.0
//! Safe, one-time copy migration from an existing GPUI library root into a new
//! destination root supplied internally by Rust.
//!
//! Security and storage policy:
//! - Supports existing GPUI data only (`library-v1`). Never seeds, redirects,
//!   merges, overwrites, or auto-activates any root.
//! - Callers in trusted Rust must supply explicit absolute `source` and
//!   `destination` paths. This module exposes no Tauri command and accepts no
//!   arbitrary UI path.
//! - Never modifies the source root. Retains the source for rollback.
//! - Never copies vault credentials, account registries, client bindings, lock
//!   files, legacy playback preferences (`home-scenery.json`), or host-bound
//!   Windows protected state.
//! - Rejects symlinks, Windows reparse points, special files, overlapping roots,
//!   existing destinations (empty or non-empty), concurrent writers (via
//!   non-blocking exclusive OS locks on all existing source locks plus an
//!   in-process active-migration guard), partial/in-progress source artifacts,
//!   malformed or dangling references, insufficient free space, cancellation,
//!   mid-copy source changes, and staged integrity mismatches.
//! - Owner-selected target identifier is `dev.carbonmine.desktop` with a fresh
//!   app-local `library-v1` root and reauthentication (never copies vault secrets).
//! - Callers on macOS must pass canonicalized roots (not `/var/folders/...` or
//!   `/tmp/...`) because symlinked ancestors are deliberately refused.
//! - `MAX_ENTRIES` counts both files and directories; libraries with 4+ prepared
//!   instances and shared caches/views can reach this cap unless
//!   `include_shared_caches` is `false` or the cap is revised separately.
//! - Stages into a sibling directory on the destination volume, holds a per-stage
//!   exclusive lock during staging, verifies every staged file and re-walks the
//!   entire source tree (names, directories, locks, exclusions, sizes, and
//!   SHA-256 digests), fsyncs created subdirectories bottom-up on Unix, writes a
//!   migration receipt, unlinks the stage lock, and publishes via an OS
//!   no-replace atomic directory rename (or fails closed where unsupported).
//!   Removes its own stage on any failure and logs cleanup errors.

use carbon_profiles::{
    validation::{self, ValidationState},
    FolderMember, FolderScope, JavaChoice, LibraryMode, Profile, SavedDestination, TargetKey,
};
use carbon_store::{Generation, InstanceId, Phase};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fmt,
    fs::{self, File, Metadata, OpenOptions, TryLockError},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
};
use uuid::{Uuid, Version};

/// Windows vendor directory used by GPUI (`crates/gpui-launcher/src/data.rs`).
pub const WINDOWS_GPUI_VENDOR_DIR: &str = "CarbonDesktopGpui";
/// Unix vendor directory used by GPUI (`crates/gpui-launcher/src/data.rs`).
pub const UNIX_GPUI_VENDOR_DIR: &str = "carbon-desktop-gpui";
/// Library leaf directory shared by Windows and Unix GPUI roots.
pub const GPUI_LIBRARY_DIR: &str = "library-v1";
/// Owner-selected stable Tauri application identifier (`src-tauri/tauri.conf.json`).
#[allow(dead_code)]
pub const TAURI_APP_IDENTIFIER: &str = "dev.carbonmine.desktop";
/// Owner-selected fresh app-local Tauri library directory.
#[allow(dead_code)]
pub const TAURI_LIBRARY_DIR: &str = "library-v1";

/// Receipt written into a freshly published migrated root.
pub const MIGRATION_RECEIPT_FILE: &str = ".carbon-migration-receipt-v1.json";
/// Prefix used for sibling staging directories on the destination volume.
pub const STAGE_PREFIX: &str = ".carbon-migration-stage-";
/// Exclusive lock file held inside an active staging directory (removed before publish).
const STAGE_LOCK_FILE: &str = ".carbon-migration-stage.lock";
/// Source schema recorded in migration receipts.
pub const SOURCE_SCHEMA_GPUI_V1: &str = "gpui-library-v1";
/// Default free-space safety margin reserved beyond estimated allocation.
pub const DEFAULT_SPACE_MARGIN_BYTES: u64 = 64 * 1024 * 1024;

const RECEIPT_FORMAT_VERSION: u32 = 1;
const DEFAULT_ALLOCATION_BLOCK_BYTES: u64 = 4096;
const DIR_ENTRY_OVERHEAD_BYTES: u64 = 4096;
const COPY_BUFFER_BYTES: usize = 64 * 1024;
/// Counts both files and directories. Four or more prepared instances with
/// shared caches/views can exceed this cap unless `include_shared_caches` is
/// disabled or the cap is revised separately.
const MAX_ENTRIES: usize = 131_072;
const MAX_TOTAL_BYTES: u64 = 256 * 1024 * 1024 * 1024;
const MAX_INDEX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_RECEIPT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_FIXTURE_INDEX_BYTES: u64 = 16 * 1024;
const MAX_SMALL_PREF_BYTES: u64 = 4096;
const MAX_HOME_ORDER_BYTES: u64 = 32 * 1024;
const MAX_MODE_BYTES: u64 = 1024;
const MAX_CONTENT_INDEX_BYTES: u64 = 1024 * 1024;
const MAX_CONTENT_ENTRIES: usize = 4096;
const MAX_CONTENT_FILE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_CONTENT_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_WORLD_LABELS: usize = 64;
const MAX_FOLDERS_PER_SCOPE: usize = 128;
const MAX_MEMBERS_PER_FOLDER: usize = 4096;
const MAX_PENDING_PACK_FILES: usize = 4096;
const MAX_HOME_ORDER_IDS: usize = 128;
const RECEIPT_OVERHEAD_RESERVE: u64 = 1024 * 1024;

#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
#[cfg(windows)]
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
#[cfg(windows)]
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
#[cfg(windows)]
const FILE_SHARE_READ: u32 = 0x0000_0001;
#[cfg(windows)]
const FILE_SHARE_WRITE: u32 = 0x0000_0002;
#[cfg(windows)]
const ERROR_ACCESS_DENIED: i32 = 5;
#[cfg(windows)]
const ERROR_SHARING_VIOLATION: i32 = 32;
#[cfg(windows)]
const ERROR_LOCK_VIOLATION: i32 = 33;
#[cfg(windows)]
const ERROR_FILE_EXISTS: i32 = 80;
#[cfg(windows)]
const ERROR_DIR_NOT_EMPTY: i32 = 145;
#[cfg(windows)]
const ERROR_ALREADY_EXISTS: i32 = 183;

const PERSONAL_DIR: &str = "personal";
const INSTANCES_DIR: &str = "instances-v1";
const WORLD_BACKUPS_DIR: &str = "world-backups-v1";
const VANILLA_METADATA_DIR: &str = "vanilla-metadata-v1";
const GAME_FILES_DIR: &str = "game-files-v1";
const PROTECTED_STATE_DIR: &str = "protected-state-v1";
const PROTECTED_HOST_DIR: &str = ".protected-state-host-v1";
const PROTECTED_RUN_JOURNAL: &str = "run.json";
const SAMPLE_SESSIONS_DIR: &str = "sample-sessions";
const SAMPLE_PENDING_V1: &str = "pending-run-v1";
const SAMPLE_PENDING_V2: &str = "pending-run-v2";
const SAMPLE_TRANSIENT_DIR: &str = "transient";
const SAMPLE_LEGACY_OWNER: &str = "owner-v1";
const FIXTURE_INDEX_FILE: &str = "library.json";
const FIXTURE_LOCK_FILE: &str = "library.lock";
const FIXTURE_DIRS: [&str; 3] = ["objects", "players", "backups"];

const PROFILES_INDEX_FILE: &str = "profiles.json";
const INITIALIZED_MARKER: &str = "initialized";
const JAVA_CHOICES_FILE: &str = "java.json";
const LIBRARY_MODE_FILE: &str = "library-mode.json";
const FOLDERS_FILE: &str = "folders.json";
const PACK_IMPORT_JOURNAL: &str = "pack-import.json";
const CONTENT_INSTALL_JOURNAL: &str = "content-install.json";
const CONTENT_INDEX_FILE: &str = "content-index.json";

const SHELL_APPEARANCE_FILE: &str = "shell-appearance.json";
const SHELL_PLACEMENT_FILE: &str = "shell-placement.json";
const HOME_ORDER_FILE: &str = "home-order.json";
const HOME_SCENERY_FILE: &str = "home-scenery.json";
const ACCOUNT_CLIENT_FILE: &str = "account-client.json";
const ACCOUNT_VAULT_LOCK: &str = "account-vault.lock";
const SYNTHETIC_CREDENTIALS_FILE: &str = "synthetic-credentials.json";
const DEV_ACCOUNT_SIMULATION_DIR: &str = "dev-account-simulation";
const DEV_PREVIEW_FIXTURES_FILE: &str = "dev-preview-fixtures.json";

/// Platform convention for pure GPUI and Tauri root resolution.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataPlatform {
    Windows,
    Unix,
    MacOs,
}

/// Why an existing file or directory in the source library was not copied.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExcludedReason {
    /// Cooperative lock file probed for contention but never copied.
    LockFile,
    /// Account registry, public client binding, vault lock, or credential file.
    VaultOrAuth,
    /// Legacy Home playback preference ignored by the static-still launcher.
    LegacyPlayback,
    /// Windows AppContainer ACL-bound host state tied to source file IDs.
    ProtectedHostState,
    /// Malformed or oversized optional shell preference excluded so GPUI defaults apply.
    MalformedOptionalPreference,
    /// Instance prepared view skipped because shared caches were excluded.
    SkippedInstanceView,
}

/// One source entry intentionally excluded from copying.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExcludedEntry {
    pub relative_path: String,
    pub reason: ExcludedReason,
    pub bytes: u64,
}

/// One regular source file planned for copying and integrity verification.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlannedFile {
    pub relative_path: String,
    pub bytes: u64,
    pub allocated_estimate: u64,
    pub sha256: String,
}

/// Per-file integrity record stored in [`MigrationReceipt`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReceiptFileEntry {
    pub relative_path: String,
    pub bytes: u64,
    pub sha256: String,
}

/// Durable completion receipt written inside a newly migrated destination.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MigrationReceipt {
    pub format: u32,
    pub migration_id: Uuid,
    pub source_schema: String,
    pub profile_count: usize,
    pub copied_files: usize,
    pub copied_bytes: u64,
    pub vault_migrated: bool,
    pub reauthentication_required: bool,
    pub legacy_playback_excluded: bool,
    pub excluded_count: usize,
    pub manifest_sha256: String,
    pub files: Vec<ReceiptFileEntry>,
}

/// Options controlling inventory and copy execution.
#[derive(Clone, Debug)]
pub struct MigrationOptions {
    /// Must be explicitly `true` before [`execute_library_migration`] will write.
    pub user_confirmed: bool,
    /// Extra free bytes required on the destination volume beyond estimated allocation.
    pub space_margin_bytes: u64,
    /// Whether to copy shared caches (`vanilla-metadata-v1`, `game-files-v1`, `java-<major>-*`).
    pub include_shared_caches: bool,
    /// Optional digest from a prior [`inventory_library`] preview to bind execution
    /// to the exact reviewed source state.
    pub expected_inventory_digest: Option<String>,
    /// Optional cooperative cancellation flag polled during copy and verification.
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Default for MigrationOptions {
    fn default() -> Self {
        Self {
            user_confirmed: false,
            space_margin_bytes: DEFAULT_SPACE_MARGIN_BYTES,
            include_shared_caches: true,
            expected_inventory_digest: None,
            cancel: None,
        }
    }
}

/// Read-only dry-run inventory produced before copying any data.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MigrationInventory {
    pub source_canonical: PathBuf,
    pub destination_parent_canonical: PathBuf,
    pub destination_path: PathBuf,
    pub has_personal_library: bool,
    pub has_fixture_store: bool,
    pub has_game_files: bool,
    pub has_metadata_cache: bool,
    pub has_managed_runtimes: bool,
    pub profile_count: usize,
    pub profile_ids: Vec<Uuid>,
    pub instance_dirs: Vec<Uuid>,
    pub files_to_copy: Vec<PlannedFile>,
    pub directories_to_create: Vec<String>,
    pub excluded_entries: Vec<ExcludedEntry>,
    pub lock_files_found: Vec<String>,
    pub stale_stages_in_destination_parent: Vec<String>,
    pub warnings: Vec<String>,
    pub allocation_block_bytes: u64,
    pub total_logical_bytes: u64,
    pub total_allocated_estimate_bytes: u64,
    pub available_destination_bytes: u64,
    pub required_destination_bytes: u64,
    pub inventory_digest: String,
    pub reauthentication_required: bool,
    pub legacy_playback_excluded: bool,
}

impl MigrationInventory {
    /// Returns `true` when the destination volume has enough space for this copy
    /// plus the configured safety margin.
    pub fn has_sufficient_space(&self) -> bool {
        self.available_destination_bytes >= self.required_destination_bytes
    }
}

/// Outcome returned after atomic publication of a migrated destination.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MigrationReport {
    pub receipt: MigrationReceipt,
    pub destination_path: PathBuf,
    /// Always `true`; migration never deletes or modifies the source root.
    pub source_retained: bool,
    /// Always `false`; caller must explicitly decide when to activate the new root.
    pub auto_activated: bool,
    pub excluded_entries: Vec<ExcludedEntry>,
    pub warnings: Vec<String>,
}

/// Read-only comparison of saves, backups, and game options between the retained
/// source and a migrated root so rollback can require explicit handling of any
/// newer or modified data.
///
/// Inspected paths: `instances-v1/<id>/game/saves/**`,
/// `instances-v1/<id>/game/backups/**`, `instances-v1/<id>/game/options.txt`,
/// `world-backups-v1/**`, and `players/*/sample-save.json`. Profile/target JSON
/// edits outside those paths are not compared here.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RollbackCheck {
    pub source_retained: bool,
    /// Relative save paths that exist in both roots with differing content or size.
    pub newer_or_modified_saves: Vec<String>,
    /// Relative save paths present only in the migrated root.
    pub added_in_migrated: Vec<String>,
    /// Relative save paths present only in the source root.
    pub removed_in_migrated: Vec<String>,
    /// `true` whenever any save differs, was added, or was removed.
    pub requires_explicit_confirmation: bool,
}

/// Typed failure returned by inventory, execution, verification, and rollback checks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MigrationError {
    InvalidPath {
        role: &'static str,
        reason: String,
    },
    ReparseLink {
        path: String,
    },
    UnsupportedEntry {
        path: String,
    },
    SourceMissing,
    SourceNotDirectory,
    OverlappingRoots,
    DestinationConflict {
        reason: String,
    },
    ConcurrentAccess {
        path: String,
    },
    PartialCopyDetected {
        path: String,
        reason: String,
    },
    InsufficientSpace {
        required_bytes: u64,
        available_bytes: u64,
    },
    ValidationFailed {
        path: String,
        reason: String,
    },
    IntegrityMismatch {
        path: String,
        reason: String,
    },
    SourceModified {
        path: String,
    },
    LimitExceeded {
        reason: String,
    },
    Cancelled,
    Io {
        context: &'static str,
        path: Option<String>,
        message: String,
    },
}

impl fmt::Display for MigrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPath { role, reason } => write!(f, "Invalid {role} path: {reason}"),
            Self::ReparseLink { path } => {
                write!(f, "Refusing linked or reparse-point path: {path}")
            }
            Self::UnsupportedEntry { path } => {
                write!(f, "Unsupported non-regular filesystem entry: {path}")
            }
            Self::SourceMissing => f.write_str("The GPUI source library does not exist."),
            Self::SourceNotDirectory => f.write_str("The GPUI source path is not a directory."),
            Self::OverlappingRoots => {
                f.write_str("Source and destination directories must not match or overlap.")
            }
            Self::DestinationConflict { reason } => write!(f, "Destination conflict: {reason}"),
            Self::ConcurrentAccess { path } => {
                write!(f, "Library is in use by another process or task: {path}")
            }
            Self::PartialCopyDetected { path, reason } => {
                write!(f, "Partial or in-progress data detected at {path}: {reason}")
            }
            Self::InsufficientSpace {
                required_bytes,
                available_bytes,
            } => write!(
                f,
                "Insufficient free space on destination volume (required {required_bytes} bytes, available {available_bytes} bytes)."
            ),
            Self::ValidationFailed { path, reason } => {
                write!(f, "Validation failed for {path}: {reason}")
            }
            Self::IntegrityMismatch { path, reason } => {
                write!(f, "Integrity verification failed for {path}: {reason}")
            }
            Self::SourceModified { path } => {
                write!(
                    f,
                    "Source changed during migration; nothing was published ({path})."
                )
            }
            Self::LimitExceeded { reason } => write!(f, "Migration limit exceeded: {reason}"),
            Self::Cancelled => f.write_str("Library migration was cancelled; nothing was published."),
            Self::Io {
                context,
                path,
                message,
            } => match path {
                Some(path) => write!(f, "{context} ({path}): {message}"),
                None => write!(f, "{context}: {message}"),
            },
        }
    }
}

impl std::error::Error for MigrationError {}

/// Outcome of attempting to reclaim orphaned `.carbon-migration-stage-*` directories.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[allow(dead_code)]
pub struct StaleStageReclaimReport {
    pub reclaimed: Vec<String>,
    pub skipped_active: Vec<String>,
    pub skipped_unverified: Vec<String>,
    pub errors: Vec<String>,
}

/// Pure path resolver matching the owner-selected fresh app-local Tauri
/// `library-v1` destination without reading environment variables or touching
/// the filesystem.
#[allow(dead_code)]
pub fn resolve_tauri_destination_from_roots(
    platform: DataPlatform,
    local_app_data: Option<&Path>,
    xdg_data_home: Option<&Path>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    match platform {
        DataPlatform::Windows => local_app_data
            .filter(|p| !p.as_os_str().is_empty() && p.is_absolute())
            .map(|p| p.join(TAURI_APP_IDENTIFIER).join(TAURI_LIBRARY_DIR)),
        DataPlatform::Unix => xdg_data_home
            .filter(|p| !p.as_os_str().is_empty() && p.is_absolute())
            .map(Path::to_path_buf)
            .or_else(|| {
                home.filter(|p| !p.as_os_str().is_empty() && p.is_absolute())
                    .map(|p| p.join(".local/share"))
            })
            .map(|p| p.join(TAURI_APP_IDENTIFIER).join(TAURI_LIBRARY_DIR)),
        DataPlatform::MacOs => home
            .filter(|p| !p.as_os_str().is_empty() && p.is_absolute())
            .map(|p| {
                p.join("Library/Application Support")
                    .join(TAURI_APP_IDENTIFIER)
                    .join(TAURI_LIBRARY_DIR)
            }),
    }
}

/// Pure path resolver matching GPUI's documented data-root conventions without
/// reading environment variables or touching the filesystem.
pub fn resolve_gpui_source_from_roots(
    platform: DataPlatform,
    local_app_data: Option<&Path>,
    xdg_data_home: Option<&Path>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    match platform {
        DataPlatform::Windows => local_app_data
            .filter(|p| !p.as_os_str().is_empty() && p.is_absolute())
            .map(|p| p.join(WINDOWS_GPUI_VENDOR_DIR).join(GPUI_LIBRARY_DIR)),
        DataPlatform::Unix | DataPlatform::MacOs => xdg_data_home
            .filter(|p| !p.as_os_str().is_empty() && p.is_absolute())
            .map(Path::to_path_buf)
            .or_else(|| {
                home.filter(|p| !p.as_os_str().is_empty() && p.is_absolute())
                    .map(|p| p.join(".local/share"))
            })
            .map(|p| p.join(UNIX_GPUI_VENDOR_DIR).join(GPUI_LIBRARY_DIR)),
    }
}

/// Inspect and validate an existing GPUI library without creating or modifying
/// any file or directory in either `source` or `destination`.
pub fn inventory_library(
    source: &Path,
    destination: &Path,
    options: &MigrationOptions,
) -> Result<MigrationInventory, MigrationError> {
    let hooks = ExecutionHooks::production();
    let (inventory, _locks, _active) =
        prepare_migration_with_mode(source, destination, options, &hooks, PrepareMode::Inventory)?;
    Ok(inventory)
}

/// Execute a user-confirmed, one-time copy migration from `source` to `destination`.
///
/// Always retains `source` untouched, never copies vault secrets or credentials,
/// never auto-activates `destination`, and removes its sibling staging directory
/// on any error or cancellation.
pub fn execute_library_migration(
    source: &Path,
    destination: &Path,
    options: &MigrationOptions,
) -> Result<MigrationReport, MigrationError> {
    let hooks = ExecutionHooks::production();
    execute_with_hooks(source, destination, options, &hooks)
}

/// Verify a migrated destination against its embedded receipt without modifying it.
pub fn verify_migrated_destination(destination: &Path) -> Result<MigrationReceipt, MigrationError> {
    verify_migrated_destination_with_cancel(destination, None)
}

fn verify_migrated_destination_with_cancel(
    destination: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<MigrationReceipt, MigrationError> {
    check_cancelled(cancel)?;
    let root = validate_root_syntax(destination, "destination")?;
    ensure_existing_ancestors_ordinary(&root, "destination")?;
    let meta = match fs::symlink_metadata(&root) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(MigrationError::PartialCopyDetected {
                path: display_path(&root),
                reason: "Destination root does not exist.".into(),
            });
        }
        Err(err) => {
            return Err(io_err(
                "Could not inspect destination root",
                Some(&root),
                err,
            ))
        }
    };
    if is_reparse_or_symlink(&meta) {
        return Err(MigrationError::ReparseLink {
            path: display_path(&root),
        });
    }
    if !meta.is_dir() {
        return Err(MigrationError::DestinationConflict {
            reason: "Destination root is not a directory.".into(),
        });
    }

    #[cfg(unix)]
    let pinned = PinnedDir::open_root(&root, "destination")?;
    let access = RootAccess {
        path: &root,
        #[cfg(unix)]
        dir: &pinned,
    };
    check_cancelled(cancel)?;
    let receipt_bytes =
        read_regular_bounded_at(&access, MIGRATION_RECEIPT_FILE, MAX_RECEIPT_BYTES)?;
    let receipt: MigrationReceipt =
        serde_json::from_slice(&receipt_bytes).map_err(|_| MigrationError::IntegrityMismatch {
            path: MIGRATION_RECEIPT_FILE.into(),
            reason: "Migration receipt is unreadable.".into(),
        })?;
    validate_receipt_schema(&receipt)?;
    check_cancelled(cancel)?;

    verify_tree_against_entries(
        &root,
        &receipt.files,
        VerifyMode::PublishedDestination,
        cancel,
    )?;
    Ok(receipt)
}

/// Reclaim orphaned staging directories inside `destination_parent` only when
/// each stage carries an ordinary, single-link `.carbon-migration-stage.lock`
/// whose exclusive OS lock can be acquired non-blockingly. Active or unmarked
/// stages are left untouched.
#[allow(dead_code)]
pub fn reclaim_stale_stages(
    destination_parent: &Path,
) -> Result<StaleStageReclaimReport, MigrationError> {
    let parent = validate_existing_dir_root(destination_parent, "destination parent")?;
    let mut report = StaleStageReclaimReport::default();

    for name in detect_stale_stages(&parent)? {
        let stage_path = parent.join(&name);
        let stage_meta = match fs::symlink_metadata(&stage_path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => {
                report
                    .errors
                    .push(format!("{name}: could not inspect stage ({})", err.kind()));
                continue;
            }
        };
        if is_reparse_or_symlink(&stage_meta) || !stage_meta.is_dir() {
            report.skipped_unverified.push(name);
            continue;
        }

        let lock_path = stage_path.join(STAGE_LOCK_FILE);
        match fs::symlink_metadata(&lock_path) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                report.skipped_unverified.push(name);
                continue;
            }
            Ok(meta) if is_reparse_or_symlink(&meta) || !meta.is_file() => {
                report.skipped_unverified.push(name);
                continue;
            }
            Err(err) => {
                report.errors.push(format!(
                    "{name}: could not inspect stage lock ({})",
                    err.kind()
                ));
                continue;
            }
            Ok(_) => {}
        }

        #[cfg(unix)]
        let stage_pinned = match PinnedDir::open_root(&stage_path, "staging directory") {
            Ok(dir) => dir,
            Err(MigrationError::ReparseLink { .. }) => {
                report.skipped_unverified.push(name);
                continue;
            }
            Err(err) => {
                report.errors.push(format!("{name}: {err}"));
                continue;
            }
        };
        let stage_access = RootAccess {
            path: &stage_path,
            #[cfg(unix)]
            dir: &stage_pinned,
        };
        let lock_rel = format!("{name}/{STAGE_LOCK_FILE}");
        let guard = match acquire_existing_lock_at(&stage_access, STAGE_LOCK_FILE, &lock_rel) {
            Ok(guard) => guard,
            Err(MigrationError::ConcurrentAccess { .. }) => {
                report.skipped_active.push(name);
                continue;
            }
            Err(MigrationError::ReparseLink { .. })
            | Err(MigrationError::UnsupportedEntry { .. }) => {
                report.skipped_unverified.push(name);
                continue;
            }
            Err(err) => {
                report.errors.push(format!("{name}: {err}"));
                continue;
            }
        };

        // Remove all children except the held lock file, then drop the lock so
        // Windows can unlink the lock file and remove the empty stage root.
        let remove_res = remove_stage_contents_except_lock(&stage_path);
        drop(guard);
        let final_res = remove_res.and_then(|()| {
            match fs::remove_file(&lock_path) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
            match fs::remove_dir(&stage_path) {
                Ok(()) => Ok(()),
                Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(err) => Err(err),
            }
        });
        match final_res {
            Ok(()) => report.reclaimed.push(name),
            Err(err) => report
                .errors
                .push(format!("{name}: failed to remove stage ({})", err.kind())),
        }
    }

    Ok(report)
}

/// Compare saves, backups, and game options between the retained `source` and a
/// `migrated` root so rollback can require explicit handling of any newer or
/// modified data.
pub fn inspect_rollback_saves(
    source: &Path,
    migrated: &Path,
) -> Result<RollbackCheck, MigrationError> {
    let source_root = validate_existing_dir_root(source, "source")?;
    let migrated_root = validate_existing_dir_root(migrated, "migrated destination")?;
    check_roots_disjoint(&source_root, &migrated_root)?;

    let source_saves = collect_save_digests(&source_root)?;
    let migrated_saves = collect_save_digests(&migrated_root)?;

    let mut newer_or_modified_saves = Vec::new();
    let mut added_in_migrated = Vec::new();
    let mut removed_in_migrated = Vec::new();

    for (rel, (mig_len, mig_hash)) in &migrated_saves {
        match source_saves.get(rel) {
            None => added_in_migrated.push(rel.clone()),
            Some((src_len, src_hash)) if src_len != mig_len || src_hash != mig_hash => {
                newer_or_modified_saves.push(rel.clone());
            }
            Some(_) => {}
        }
    }
    for rel in source_saves.keys() {
        if !migrated_saves.contains_key(rel) {
            removed_in_migrated.push(rel.clone());
        }
    }

    let requires_explicit_confirmation = !newer_or_modified_saves.is_empty()
        || !added_in_migrated.is_empty()
        || !removed_in_migrated.is_empty();
    Ok(RollbackCheck {
        source_retained: true,
        newer_or_modified_saves,
        added_in_migrated,
        removed_in_migrated,
        requires_explicit_confirmation,
    })
}

/// Query free bytes available to the caller on the volume containing `existing_dir`.
#[allow(dead_code)]
pub fn available_disk_space(existing_dir: &Path) -> Result<u64, MigrationError> {
    let path = validate_existing_dir_root(existing_dir, "destination parent")?;
    os_available_space(&path)
        .map_err(|err| io_err("Could not query destination free space", Some(&path), err))
}

// ---------------------------------------------------------------------------
// Internal execution pipeline & test seams
// ---------------------------------------------------------------------------

type SpaceProbe<'a> = dyn Fn(&Path) -> io::Result<u64> + 'a;
type FileHook<'a> = dyn Fn(&str, &Path) -> Result<(), MigrationError> + 'a;
type StageHook<'a> = dyn Fn(&Path) -> Result<(), MigrationError> + 'a;

struct ExecutionHooks<'a> {
    available_space: &'a SpaceProbe<'a>,
    cluster_size: &'a SpaceProbe<'a>,
    after_copy_file: Option<&'a FileHook<'a>>,
    before_publish: Option<&'a StageHook<'a>>,
}

impl ExecutionHooks<'static> {
    fn production() -> Self {
        Self {
            available_space: &os_available_space,
            cluster_size: &os_cluster_size,
            after_copy_file: None,
            before_publish: None,
        }
    }
}

fn execute_with_hooks(
    source: &Path,
    destination: &Path,
    options: &MigrationOptions,
    hooks: &ExecutionHooks<'_>,
) -> Result<MigrationReport, MigrationError> {
    if !options.user_confirmed {
        return Err(MigrationError::ValidationFailed {
            path: display_path(destination),
            reason: "Explicit user confirmation is required before copying a library.".into(),
        });
    }
    check_cancelled(options.cancel.as_deref())?;

    let (inventory, source_locks, _active_guard) =
        prepare_migration(source, destination, options, hooks)?;

    if !inventory.has_sufficient_space() {
        return Err(MigrationError::InsufficientSpace {
            required_bytes: inventory.required_destination_bytes,
            available_bytes: inventory.available_destination_bytes,
        });
    }

    let migration_id = Uuid::new_v4();
    let stage_name = format!("{STAGE_PREFIX}{}", migration_id.simple());
    let stage_path = inventory.destination_parent_canonical.join(&stage_name);

    let stage_lock = create_locked_stage_with(&stage_path, &stage_name, create_stage_lock)?;
    let mut stage_cleanup = StageCleanup::new(stage_path.clone(), stage_name.clone(), stage_lock);

    let excluded_optional_prefs = inventory.excluded_optional_pref_paths();

    let run = (|| -> Result<MigrationReceipt, MigrationError> {
        #[cfg(unix)]
        let src_pinned = PinnedDir::open_root(&inventory.source_canonical, "source")?;
        #[cfg(unix)]
        let stage_pinned = PinnedDir::open_root(&stage_path, "staging directory")?;
        let src_access = RootAccess {
            path: &inventory.source_canonical,
            #[cfg(unix)]
            dir: &src_pinned,
        };
        let stage_access = RootAccess {
            path: &stage_path,
            #[cfg(unix)]
            dir: &stage_pinned,
        };

        // Pre-create every planned directory under stage without following links.
        for dir_rel in &inventory.directories_to_create {
            check_cancelled(options.cancel.as_deref())?;
            create_stage_dir_all_under(&stage_access, dir_rel)?;
        }

        // Copy every planned file with streaming SHA-256 verification.
        for planned in &inventory.files_to_copy {
            check_cancelled(options.cancel.as_deref())?;
            if let Some((parent_rel, _)) = planned.relative_path.rsplit_once('/') {
                create_stage_dir_all_under(&stage_access, parent_rel)?;
            }
            copy_verified_file(
                &src_access,
                &stage_access,
                planned,
                options.cancel.as_deref(),
            )?;
            if let Some(hook) = hooks.after_copy_file {
                hook(&planned.relative_path, &stage_path)?;
            }
        }

        // Re-discover locks and re-walk the entire source tree (names, dirs,
        // exclusions, sizes, and SHA-256 digests) to catch any added/removed
        // entry, new lock/journal, or mid-copy modification.
        let mut post_locks = Vec::new();
        discover_lock_files(&inventory.source_canonical, &mut post_locks)?;
        post_locks.sort();
        post_locks.dedup();
        if post_locks != inventory.lock_files_found {
            return Err(MigrationError::SourceModified {
                path: first_string_diff(&inventory.lock_files_found, &post_locks)
                    .unwrap_or_else(|| "lock files".to_owned()),
            });
        }
        verify_world_locks(&src_access, &source_locks)?;

        let mut post_walk = WalkState::new(
            options.include_shared_caches,
            inventory.allocation_block_bytes,
        );
        walk_source_root(
            &inventory.source_canonical,
            &mut post_walk,
            options.cancel.as_deref(),
        )?;
        for rel in &excluded_optional_prefs {
            post_walk.exclude_optional_pref_by_path(rel);
        }
        post_walk
            .files_to_copy
            .sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
        post_walk.directories_to_create.sort();
        post_walk.directories_to_create.dedup();
        post_walk
            .excluded_entries
            .sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

        if post_walk.directories_to_create != inventory.directories_to_create {
            return Err(MigrationError::SourceModified {
                path: first_string_diff(
                    &inventory.directories_to_create,
                    &post_walk.directories_to_create,
                )
                .unwrap_or_else(|| "directories".to_owned()),
            });
        }
        if post_walk.files_to_copy != inventory.files_to_copy {
            return Err(MigrationError::SourceModified {
                path: first_planned_diff(&inventory.files_to_copy, &post_walk.files_to_copy)
                    .unwrap_or_else(|| "files".to_owned()),
            });
        }
        if post_walk.excluded_entries != inventory.excluded_entries {
            return Err(MigrationError::SourceModified {
                path: first_excluded_diff(&inventory.excluded_entries, &post_walk.excluded_entries)
                    .unwrap_or_else(|| "excluded entries".to_owned()),
            });
        }

        // Build and validate receipt before writing.
        let receipt_files: Vec<ReceiptFileEntry> = inventory
            .files_to_copy
            .iter()
            .map(|entry| ReceiptFileEntry {
                relative_path: entry.relative_path.clone(),
                bytes: entry.bytes,
                sha256: entry.sha256.clone(),
            })
            .collect();
        let manifest_sha256 = compute_manifest_sha256(&receipt_files);
        let receipt = MigrationReceipt {
            format: RECEIPT_FORMAT_VERSION,
            migration_id,
            source_schema: SOURCE_SCHEMA_GPUI_V1.to_owned(),
            profile_count: inventory.profile_count,
            copied_files: receipt_files.len(),
            copied_bytes: inventory.total_logical_bytes,
            vault_migrated: false,
            reauthentication_required: inventory.reauthentication_required,
            legacy_playback_excluded: inventory.legacy_playback_excluded,
            excluded_count: inventory.excluded_entries.len(),
            manifest_sha256,
            files: receipt_files,
        };
        validate_receipt_schema(&receipt)?;

        // Verify staged tree matches every planned file with no missing/extra/corrupt entries.
        verify_tree_against_entries(
            &stage_path,
            &receipt.files,
            VerifyMode::PrePublishStage,
            options.cancel.as_deref(),
        )?;

        // Write completion receipt last and sync it.
        let receipt_bytes =
            serde_json::to_vec_pretty(&receipt).map_err(|err| MigrationError::Io {
                context: "Could not serialize migration receipt",
                path: Some(MIGRATION_RECEIPT_FILE.into()),
                message: err.to_string(),
            })?;
        write_new_synced_file_at(&stage_access, MIGRATION_RECEIPT_FILE, &receipt_bytes)?;

        // Sync every created staging subdirectory bottom-up on Unix before publishing.
        sync_stage_subdirs_bottom_up(
            &stage_access,
            &inventory.directories_to_create,
            &inventory.files_to_copy,
        )?;
        sync_directory_best_effort(&stage_path, "Could not sync staging directory")?;

        if let Some(hook) = hooks.before_publish {
            hook(&stage_path)?;
        }
        check_cancelled(options.cancel.as_deref())?;

        // Release and unlink the stage lock file immediately before publishing
        // so it never enters the published destination.
        stage_cleanup.release_and_unlink_lock(&stage_path)?;
        sync_directory_best_effort(&stage_path, "Could not sync staging directory")?;

        // Re-check destination absence right before no-replace atomic rename.
        ensure_destination_absent(&inventory.destination_path)?;
        atomic_publish_directory(
            &inventory.destination_parent_canonical,
            &stage_name,
            &stage_path,
            &inventory.destination_path,
            Some((&receipt, options.cancel.as_deref())),
        )?;
        sync_directory_best_effort(
            &inventory.destination_parent_canonical,
            "Could not sync destination parent directory",
        )?;

        Ok(receipt)
    })();

    match run {
        Ok(receipt) => {
            stage_cleanup.disarm();
            Ok(MigrationReport {
                receipt,
                destination_path: inventory.destination_path,
                source_retained: true,
                auto_activated: false,
                excluded_entries: inventory.excluded_entries,
                warnings: inventory.warnings,
            })
        }
        Err(err) => {
            if let Err(cleanup_err) = stage_cleanup.cleanup() {
                eprintln!(
                    "Library migration stage cleanup failed for {stage_name} ({:?}).",
                    cleanup_err.kind()
                );
            }
            Err(err)
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PrepareMode {
    Inventory,
    Execute,
}

struct ResolvedDestParent {
    parent_canonical: PathBuf,
    space_probe_dir: PathBuf,
    exists: bool,
}

fn prepare_migration(
    source: &Path,
    destination: &Path,
    options: &MigrationOptions,
    hooks: &ExecutionHooks<'_>,
) -> Result<(MigrationInventory, Vec<LockGuard>, ActiveMigrationGuard), MigrationError> {
    prepare_migration_with_mode(source, destination, options, hooks, PrepareMode::Execute)
}

fn prepare_migration_with_mode(
    source: &Path,
    destination: &Path,
    options: &MigrationOptions,
    hooks: &ExecutionHooks<'_>,
    mode: PrepareMode,
) -> Result<(MigrationInventory, Vec<LockGuard>, ActiveMigrationGuard), MigrationError> {
    let source_checked = validate_root_syntax(source, "source")?;
    let dest_checked = validate_root_syntax(destination, "destination")?;

    ensure_existing_ancestors_ordinary(&source_checked, "source")?;
    let source_meta = match fs::symlink_metadata(&source_checked) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(MigrationError::SourceMissing);
        }
        Err(err) => {
            return Err(io_err(
                "Could not inspect source library",
                Some(&source_checked),
                err,
            ));
        }
    };
    if is_reparse_or_symlink(&source_meta) {
        return Err(MigrationError::ReparseLink {
            path: display_path(&source_checked),
        });
    }
    if !source_meta.is_dir() {
        return Err(MigrationError::SourceNotDirectory);
    }
    let source_canonical = source_checked
        .canonicalize()
        .map_err(|err| io_err("Could not resolve source path", Some(&source_checked), err))?;

    let dest_name = dest_checked
        .file_name()
        .ok_or_else(|| MigrationError::InvalidPath {
            role: "destination",
            reason: "Destination must name a new library directory.".into(),
        })?;
    if dest_name.is_empty() || dest_name == "." || dest_name == ".." {
        return Err(MigrationError::InvalidPath {
            role: "destination",
            reason: "Destination leaf name is invalid.".into(),
        });
    }
    let dest_parent = dest_checked
        .parent()
        .ok_or_else(|| MigrationError::InvalidPath {
            role: "destination",
            reason: "Destination must have a parent directory.".into(),
        })?;
    let dest_parent_resolved = match mode {
        PrepareMode::Execute => {
            let canonical = validate_existing_dir_root(dest_parent, "destination parent")?;
            ResolvedDestParent {
                space_probe_dir: canonical.clone(),
                parent_canonical: canonical,
                exists: true,
            }
        }
        PrepareMode::Inventory => {
            resolve_dest_parent_for_inventory(dest_parent, "destination parent")?
        }
    };
    let dest_parent_canonical = dest_parent_resolved.parent_canonical;
    let destination_path = dest_parent_canonical.join(dest_name);

    check_roots_disjoint(&source_canonical, &destination_path)?;
    if dest_parent_resolved.exists {
        ensure_destination_absent(&destination_path)?;
    }

    let active_guard = ActiveMigrationGuard::acquire(&source_canonical, &destination_path)?;
    let stale_stages = if dest_parent_resolved.exists {
        detect_stale_stages(&dest_parent_canonical)?
    } else {
        Vec::new()
    };

    let allocation_block_bytes = (hooks.cluster_size)(&dest_parent_resolved.space_probe_dir)
        .unwrap_or(DEFAULT_ALLOCATION_BLOCK_BYTES)
        .max(DEFAULT_ALLOCATION_BLOCK_BYTES);

    // Discover and acquire non-blocking OS locks on every existing lock file
    // in the source (and reject armed run fences) before reading or hashing.
    #[cfg(unix)]
    let src_pinned = PinnedDir::open_root(&source_canonical, "source")?;
    let src_access = RootAccess {
        path: &source_canonical,
        #[cfg(unix)]
        dir: &src_pinned,
    };
    let mut lock_paths = Vec::new();
    discover_lock_files(&source_canonical, &mut lock_paths)?;
    lock_paths.sort();
    lock_paths.dedup();
    let mut lock_guards = Vec::with_capacity(lock_paths.len());
    let mut lock_files_found = Vec::with_capacity(lock_paths.len());
    for rel in lock_paths {
        let guard = if is_world_session_lock_path(&rel) {
            acquire_existing_world_lock_at(&src_access, &rel)?
        } else {
            acquire_existing_lock_at(&src_access, &rel, &rel)?
        };
        lock_guards.push(guard);
        lock_files_found.push(rel);
    }

    // Walk and classify the source tree while holding all source locks.
    let mut walk = WalkState::new(options.include_shared_caches, allocation_block_bytes);
    walk_source_root(&source_canonical, &mut walk, options.cancel.as_deref())?;
    verify_world_locks(&src_access, &lock_guards)?;

    if !walk.has_existing_data() {
        return Err(MigrationError::ValidationFailed {
            path: display_path(&source_canonical),
            reason: "No existing GPUI library data was found at source.".into(),
        });
    }

    // Validate JSON formats, schema versions, identities, and cross-file references.
    let validation = validate_source_formats(&source_canonical, &walk)?;

    for rel in &validation.excluded_optional_prefs {
        walk.exclude_optional_pref_by_path(rel);
    }

    let mut warnings = walk.warnings;
    warnings.extend(validation.warnings);
    if !stale_stages.is_empty() {
        warnings.push(format!(
            "Found {} stale staging director{} in destination parent; they were left untouched.",
            stale_stages.len(),
            if stale_stages.len() == 1 { "y" } else { "ies" }
        ));
    }

    let available_destination_bytes =
        (hooks.available_space)(&dest_parent_resolved.space_probe_dir).map_err(|err| {
            io_err(
                "Could not query destination free space",
                Some(dest_parent_resolved.space_probe_dir.as_path()),
                err,
            )
        })?;
    walk.directories_to_create.sort();
    walk.directories_to_create.dedup();
    let dir_overhead = (walk.directories_to_create.len() as u64)
        .checked_mul(DIR_ENTRY_OVERHEAD_BYTES.max(allocation_block_bytes))
        .ok_or_else(|| MigrationError::LimitExceeded {
            reason: "Directory metadata overhead calculation overflowed.".into(),
        })?;
    let required_destination_bytes = walk
        .total_allocated_estimate_bytes
        .checked_add(dir_overhead)
        .and_then(|v| v.checked_add(RECEIPT_OVERHEAD_RESERVE))
        .and_then(|v| v.checked_add(options.space_margin_bytes))
        .ok_or_else(|| MigrationError::LimitExceeded {
            reason: "Required free space calculation overflowed.".into(),
        })?;

    walk.files_to_copy
        .sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    walk.excluded_entries
        .sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

    let reauthentication_required = walk.reauthentication_required;
    let legacy_playback_excluded = walk.legacy_playback_excluded;
    let inventory_digest = compute_inventory_digest(
        options.include_shared_caches,
        walk.has_personal_library,
        walk.has_fixture_store,
        walk.has_game_files,
        walk.has_metadata_cache,
        walk.has_managed_runtimes,
        &lock_files_found,
        &walk.directories_to_create,
        &walk.files_to_copy,
        &walk.excluded_entries,
    );

    if let Some(expected) = options.expected_inventory_digest.as_deref() {
        if expected != inventory_digest {
            return Err(MigrationError::SourceModified {
                path: "inventory".into(),
            });
        }
    }

    let inventory = MigrationInventory {
        source_canonical,
        destination_parent_canonical: dest_parent_canonical,
        destination_path,
        has_personal_library: walk.has_personal_library,
        has_fixture_store: walk.has_fixture_store,
        has_game_files: walk.has_game_files,
        has_metadata_cache: walk.has_metadata_cache,
        has_managed_runtimes: walk.has_managed_runtimes,
        profile_count: validation.profile_ids.len(),
        profile_ids: validation.profile_ids,
        instance_dirs: walk.instance_dirs,
        files_to_copy: walk.files_to_copy,
        directories_to_create: walk.directories_to_create,
        excluded_entries: walk.excluded_entries,
        lock_files_found,
        stale_stages_in_destination_parent: stale_stages,
        warnings,
        allocation_block_bytes,
        total_logical_bytes: walk.total_logical_bytes,
        total_allocated_estimate_bytes: walk.total_allocated_estimate_bytes,
        available_destination_bytes,
        required_destination_bytes,
        inventory_digest,
        reauthentication_required,
        legacy_playback_excluded,
    };

    Ok((inventory, lock_guards, active_guard))
}

// ---------------------------------------------------------------------------
// Active in-process migration reservation
// ---------------------------------------------------------------------------

struct ActiveMigrationPair {
    source_key: String,
    dest_key: String,
}

struct ActiveMigrationGuard {
    id: Uuid,
}

fn active_registry() -> &'static Mutex<HashMap<Uuid, ActiveMigrationPair>> {
    static REGISTRY: OnceLock<Mutex<HashMap<Uuid, ActiveMigrationPair>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn overlap_keys_collide(a: &str, b: &str) -> bool {
    let a_path = Path::new(a);
    let b_path = Path::new(b);
    a_path == b_path || a_path.starts_with(b_path) || b_path.starts_with(a_path)
}

impl ActiveMigrationGuard {
    fn acquire(source: &Path, destination: &Path) -> Result<Self, MigrationError> {
        let source_key = normalized_overlap_key(source);
        let dest_key = normalized_overlap_key(destination);
        let mut map = active_registry()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for pair in map.values() {
            if overlap_keys_collide(&source_key, &pair.source_key)
                || overlap_keys_collide(&source_key, &pair.dest_key)
            {
                return Err(MigrationError::ConcurrentAccess {
                    path: display_path(source),
                });
            }
            if overlap_keys_collide(&dest_key, &pair.source_key)
                || overlap_keys_collide(&dest_key, &pair.dest_key)
            {
                return Err(MigrationError::ConcurrentAccess {
                    path: display_path(destination),
                });
            }
        }
        let id = Uuid::new_v4();
        map.insert(
            id,
            ActiveMigrationPair {
                source_key,
                dest_key,
            },
        );
        Ok(Self { id })
    }
}

impl Drop for ActiveMigrationGuard {
    fn drop(&mut self) {
        let mut map = active_registry()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.remove(&self.id);
    }
}

// ---------------------------------------------------------------------------
// Source walking, classification, and exclusion rules
// ---------------------------------------------------------------------------

struct WalkState {
    include_shared_caches: bool,
    allocation_block_bytes: u64,
    has_personal_library: bool,
    has_fixture_store: bool,
    has_fixture_data_dirs: bool,
    has_game_files: bool,
    has_metadata_cache: bool,
    has_managed_runtimes: bool,
    reauthentication_required: bool,
    legacy_playback_excluded: bool,
    has_any_copyable_root_item: bool,
    instance_dirs: Vec<Uuid>,
    files_to_copy: Vec<PlannedFile>,
    directories_to_create: Vec<String>,
    excluded_entries: Vec<ExcludedEntry>,
    warnings: Vec<String>,
    total_entries: usize,
    total_logical_bytes: u64,
    total_allocated_estimate_bytes: u64,
}

impl WalkState {
    fn new(include_shared_caches: bool, allocation_block_bytes: u64) -> Self {
        Self {
            include_shared_caches,
            allocation_block_bytes: allocation_block_bytes.max(DEFAULT_ALLOCATION_BLOCK_BYTES),
            has_personal_library: false,
            has_fixture_store: false,
            has_fixture_data_dirs: false,
            has_game_files: false,
            has_metadata_cache: false,
            has_managed_runtimes: false,
            reauthentication_required: false,
            legacy_playback_excluded: false,
            has_any_copyable_root_item: false,
            instance_dirs: Vec::new(),
            files_to_copy: Vec::new(),
            directories_to_create: Vec::new(),
            excluded_entries: Vec::new(),
            warnings: Vec::new(),
            total_entries: 0,
            total_logical_bytes: 0,
            total_allocated_estimate_bytes: 0,
        }
    }

    fn has_existing_data(&self) -> bool {
        self.has_personal_library
            || self.has_fixture_store
            || self.has_fixture_data_dirs
            || self.has_game_files
            || self.has_metadata_cache
            || self.has_managed_runtimes
            || self.has_any_copyable_root_item
    }

    fn bump_entry(&mut self) -> Result<(), MigrationError> {
        if self.total_entries >= MAX_ENTRIES {
            return Err(MigrationError::LimitExceeded {
                reason: format!("Source exceeds the {MAX_ENTRIES} entry migration limit."),
            });
        }
        self.total_entries += 1;
        Ok(())
    }

    fn record_file(
        &mut self,
        access: &RootAccess<'_>,
        rel: String,
        meta_len: u64,
        cancel: Option<&AtomicBool>,
    ) -> Result<(), MigrationError> {
        self.bump_entry()?;
        let (len, sha256) = hash_regular_file_under(access, &rel, cancel)?;
        if len != meta_len {
            return Err(MigrationError::SourceModified { path: rel });
        }
        let allocated_estimate = round_up_block(len, self.allocation_block_bytes);
        self.total_logical_bytes = self.total_logical_bytes.checked_add(len).ok_or_else(|| {
            MigrationError::LimitExceeded {
                reason: "Logical library size overflowed.".into(),
            }
        })?;
        self.total_allocated_estimate_bytes = self
            .total_allocated_estimate_bytes
            .checked_add(allocated_estimate)
            .ok_or_else(|| MigrationError::LimitExceeded {
                reason: "Estimated library allocation overflowed.".into(),
            })?;
        if self.total_logical_bytes > MAX_TOTAL_BYTES {
            return Err(MigrationError::LimitExceeded {
                reason: "Source library exceeds the supported migration size limit.".into(),
            });
        }
        self.files_to_copy.push(PlannedFile {
            relative_path: rel,
            bytes: len,
            allocated_estimate,
            sha256,
        });
        Ok(())
    }

    fn exclude(&mut self, rel: String, reason: ExcludedReason, bytes: u64) {
        if reason == ExcludedReason::VaultOrAuth {
            self.reauthentication_required = true;
        }
        if reason == ExcludedReason::LegacyPlayback {
            self.legacy_playback_excluded = true;
        }
        self.excluded_entries.push(ExcludedEntry {
            relative_path: rel,
            reason,
            bytes,
        });
    }

    fn exclude_optional_pref_by_path(&mut self, rel: &str) {
        if let Some(pos) = self
            .files_to_copy
            .iter()
            .position(|entry| entry.relative_path == rel)
        {
            let removed = self.files_to_copy.remove(pos);
            self.total_logical_bytes = self.total_logical_bytes.saturating_sub(removed.bytes);
            self.total_allocated_estimate_bytes = self
                .total_allocated_estimate_bytes
                .saturating_sub(removed.allocated_estimate);
            self.exclude(
                removed.relative_path,
                ExcludedReason::MalformedOptionalPreference,
                removed.bytes,
            );
        }
    }
}

impl MigrationInventory {
    fn excluded_optional_pref_paths(&self) -> Vec<String> {
        self.excluded_entries
            .iter()
            .filter(|entry| entry.reason == ExcludedReason::MalformedOptionalPreference)
            .map(|entry| entry.relative_path.clone())
            .collect()
    }
}

fn is_known_vault_or_auth_entry(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower == ACCOUNT_CLIENT_FILE
        || lower == ACCOUNT_VAULT_LOCK
        || lower == SYNTHETIC_CREDENTIALS_FILE
        || lower == DEV_ACCOUNT_SIMULATION_DIR
    {
        return true;
    }
    if let Some(stem) = lower
        .strip_prefix("accounts-")
        .and_then(|rest| rest.strip_suffix(".json"))
    {
        if stem.len() == 32 && stem.bytes().all(|b| b.is_ascii_hexdigit()) {
            return true;
        }
    }
    false
}

fn is_sensitive_control_filename(name: &str) -> bool {
    if is_known_vault_or_auth_entry(name) {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    lower.contains("credential")
        || lower.contains("secret")
        || lower.contains("token")
        || lower.contains("vault")
}

fn is_transient_partial_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".next")
        || lower.ends_with(".tmp")
        || lower.starts_with(".tmp")
        || lower.ends_with(".stage")
        || lower.starts_with(".carbon-content-install-")
        || lower.starts_with(STAGE_PREFIX)
        || lower == ".carbon-migration-partial"
}

fn is_runtime_stage_dir(name: &str) -> bool {
    name.starts_with(".stage-java-")
        || name.starts_with("java-staging-")
        || name.starts_with(".java-")
        || name.starts_with("runtime-stage-")
}

fn is_managed_runtime_dir(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("java-") else {
        return false;
    };
    let Some((major, digest)) = rest.split_once('-') else {
        return false;
    };
    !major.is_empty()
        && major.bytes().all(|b| b.is_ascii_digit())
        && digest.len() == 64
        && digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_java_lock_file(name: &str) -> bool {
    name.strip_prefix("java-")
        .and_then(|rest| rest.strip_suffix(".lock"))
        .is_some_and(|major| !major.is_empty() && major.bytes().all(|b| b.is_ascii_digit()))
}

fn is_lock_file(name: &str) -> bool {
    name.ends_with(".lock")
}

fn is_world_session_lock_path(rel: &str) -> bool {
    let mut parts = rel.split('/');
    matches!(
        (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ),
        (
            Some(INSTANCES_DIR),
            Some(inst),
            Some("game"),
            Some("saves"),
            Some(world),
            Some("session.lock"),
            None,
        ) if parse_canonical_v4_uuid(inst).is_some() && valid_world_dir_name(world)
    )
}

fn walk_source_root(
    root: &Path,
    walk: &mut WalkState,
    cancel: Option<&AtomicBool>,
) -> Result<(), MigrationError> {
    #[cfg(unix)]
    let pinned = PinnedDir::open_root(root, "source")?;
    let access = RootAccess {
        path: root,
        #[cfg(unix)]
        dir: &pinned,
    };
    let names = sorted_dir_names_at(&access, "")?;
    for name in names {
        check_cancelled(cancel)?;
        let entry = inspect_ordinary_at(&access, &name, &name)?;

        if is_transient_partial_name(&name) {
            return Err(MigrationError::PartialCopyDetected {
                path: name,
                reason: "Found an in-progress temporary or staging entry in source root.".into(),
            });
        }
        if name == DEV_PREVIEW_FIXTURES_FILE {
            return Err(MigrationError::ValidationFailed {
                path: name,
                reason: "Development preview fixture roots cannot be migrated as personal GPUI libraries.".into(),
            });
        }
        if name == SAMPLE_SESSIONS_DIR {
            if entry.is_dir {
                check_sample_sessions_clear(&access, &name)?;
            }
            walk.exclude(
                name,
                ExcludedReason::ProtectedHostState,
                if entry.is_file { entry.len } else { 0 },
            );
            continue;
        }
        if is_sensitive_control_filename(&name) {
            let bytes = if entry.is_file { entry.len } else { 0 };
            walk.exclude(name, ExcludedReason::VaultOrAuth, bytes);
            continue;
        }
        if name == HOME_SCENERY_FILE {
            let bytes = if entry.is_file { entry.len } else { 0 };
            walk.exclude(name, ExcludedReason::LegacyPlayback, bytes);
            continue;
        }
        if name == FIXTURE_LOCK_FILE || is_java_lock_file(&name) || is_lock_file(&name) {
            walk.exclude(
                name,
                ExcludedReason::LockFile,
                if entry.is_file { entry.len } else { 0 },
            );
            continue;
        }
        if name == MIGRATION_RECEIPT_FILE {
            return Err(MigrationError::ValidationFailed {
                path: name,
                reason: "Source already contains a migration receipt.".into(),
            });
        }

        if entry.is_dir {
            if name == PERSONAL_DIR {
                walk.has_personal_library = true;
                walk_personal_dir(&access, walk, cancel)?;
            } else if name == INSTANCES_DIR {
                walk_instances_dir(&access, walk, cancel)?;
            } else if name == WORLD_BACKUPS_DIR {
                if !sorted_dir_names_at(&access, &name)?.is_empty() {
                    walk.has_any_copyable_root_item = true;
                }
                walk_generic_dir(&access, &name, walk, false, cancel)?;
            } else if FIXTURE_DIRS.contains(&name.as_str()) {
                if !sorted_dir_names_at(&access, &name)?.is_empty() {
                    walk.has_fixture_data_dirs = true;
                }
                walk_generic_dir(&access, &name, walk, true, cancel)?;
            } else if name == VANILLA_METADATA_DIR {
                walk.has_metadata_cache = true;
                if walk.include_shared_caches {
                    walk_generic_dir(&access, &name, walk, false, cancel)?;
                }
            } else if name == GAME_FILES_DIR {
                walk.has_game_files = true;
                if walk.include_shared_caches {
                    walk_generic_dir(&access, &name, walk, false, cancel)?;
                }
            } else if is_runtime_stage_dir(&name) {
                return Err(MigrationError::PartialCopyDetected {
                    path: name,
                    reason: "Found an in-progress managed runtime staging directory.".into(),
                });
            } else if is_managed_runtime_dir(&name) {
                walk.has_managed_runtimes = true;
                if walk.include_shared_caches {
                    walk_generic_dir(&access, &name, walk, false, cancel)?;
                }
            } else {
                return Err(MigrationError::ValidationFailed {
                    path: name,
                    reason: "Unrecognized top-level directory in source; refusing non-GPUI or unknown root entry.".into(),
                });
            }
        } else if entry.is_file {
            if name == FIXTURE_INDEX_FILE {
                walk.has_fixture_store = true;
            } else if matches!(
                name.as_str(),
                SHELL_APPEARANCE_FILE | SHELL_PLACEMENT_FILE | HOME_ORDER_FILE
            ) {
                walk.has_any_copyable_root_item = true;
            } else {
                return Err(MigrationError::ValidationFailed {
                    path: name,
                    reason: "Unrecognized top-level file in source; refusing non-GPUI or unknown root entry.".into(),
                });
            }
            walk.record_file(&access, name, entry.len, cancel)?;
        } else {
            return Err(MigrationError::UnsupportedEntry { path: name });
        }
    }
    Ok(())
}

fn walk_personal_dir(
    root: &RootAccess<'_>,
    walk: &mut WalkState,
    cancel: Option<&AtomicBool>,
) -> Result<(), MigrationError> {
    walk.bump_entry()?;
    walk.directories_to_create.push(PERSONAL_DIR.to_owned());
    for name in sorted_dir_names_at(root, PERSONAL_DIR)? {
        check_cancelled(cancel)?;
        let rel = format!("{PERSONAL_DIR}/{name}");
        let entry = inspect_ordinary_at(root, &rel, &rel)?;

        if is_transient_partial_name(&name)
            || name == PACK_IMPORT_JOURNAL
            || name == CONTENT_INSTALL_JOURNAL
        {
            return Err(MigrationError::PartialCopyDetected {
                path: rel,
                reason: "Finish or recover the interrupted operation in GPUI before migrating."
                    .into(),
            });
        }
        if is_sensitive_control_filename(&name) {
            walk.exclude(
                rel,
                ExcludedReason::VaultOrAuth,
                if entry.is_file { entry.len } else { 0 },
            );
            continue;
        }
        if is_lock_file(&name) {
            walk.exclude(
                rel,
                ExcludedReason::LockFile,
                if entry.is_file { entry.len } else { 0 },
            );
            continue;
        }
        if entry.is_dir {
            walk_generic_dir(root, &rel, walk, false, cancel)?;
        } else if entry.is_file {
            walk.record_file(root, rel, entry.len, cancel)?;
        } else {
            return Err(MigrationError::UnsupportedEntry { path: rel });
        }
    }
    Ok(())
}

fn walk_instances_dir(
    root: &RootAccess<'_>,
    walk: &mut WalkState,
    cancel: Option<&AtomicBool>,
) -> Result<(), MigrationError> {
    walk.bump_entry()?;
    walk.directories_to_create.push(INSTANCES_DIR.to_owned());
    for name in sorted_dir_names_at(root, INSTANCES_DIR)? {
        check_cancelled(cancel)?;
        let rel = format!("{INSTANCES_DIR}/{name}");
        let entry = inspect_ordinary_at(root, &rel, &rel)?;

        if name.starts_with(".pack-")
            || name.starts_with(".clone-")
            || is_transient_partial_name(&name)
        {
            return Err(MigrationError::PartialCopyDetected {
                path: rel,
                reason: "Found an interrupted pack import or clone stage in instances-v1.".into(),
            });
        }
        if !entry.is_dir {
            return Err(MigrationError::ValidationFailed {
                path: rel,
                reason: "Expected an instance UUID directory inside instances-v1.".into(),
            });
        }
        let id =
            parse_canonical_v4_uuid(&name).ok_or_else(|| MigrationError::ValidationFailed {
                path: rel.clone(),
                reason: "Instance directory name is not a canonical v4 UUID.".into(),
            })?;
        walk.instance_dirs.push(id);
        walk.bump_entry()?;
        walk.directories_to_create.push(rel.clone());

        for child in sorted_dir_names_at(root, &rel)? {
            check_cancelled(cancel)?;
            let child_rel = format!("{rel}/{child}");
            let child_entry = inspect_ordinary_at(root, &child_rel, &child_rel)?;

            if child == ".content-stage"
                || child == ".content-previous"
                || is_transient_partial_name(&child)
            {
                return Err(MigrationError::PartialCopyDetected {
                    path: child_rel,
                    reason: "Found an interrupted instance view stage.".into(),
                });
            }
            if child == PROTECTED_HOST_DIR {
                if child_entry.is_dir {
                    check_protected_host_clear(root, &child_rel)?;
                }
                walk.exclude(
                    child_rel,
                    ExcludedReason::ProtectedHostState,
                    if child_entry.is_file {
                        child_entry.len
                    } else {
                        0
                    },
                );
                continue;
            }
            if child == PROTECTED_STATE_DIR {
                walk.exclude(
                    child_rel,
                    ExcludedReason::ProtectedHostState,
                    if child_entry.is_file {
                        child_entry.len
                    } else {
                        0
                    },
                );
                continue;
            }
            if child == "content" && child_entry.is_dir && !walk.include_shared_caches {
                walk.warnings.push(format!(
                    "Skipped {child_rel} because include_shared_caches is false; re-prepare this instance before launching."
                ));
                walk.exclude(child_rel, ExcludedReason::SkippedInstanceView, 0);
                continue;
            }
            if is_sensitive_control_filename(&child) {
                walk.exclude(
                    child_rel,
                    ExcludedReason::VaultOrAuth,
                    if child_entry.is_file {
                        child_entry.len
                    } else {
                        0
                    },
                );
                continue;
            }
            if is_lock_file(&child) {
                walk.exclude(
                    child_rel,
                    ExcludedReason::LockFile,
                    if child_entry.is_file {
                        child_entry.len
                    } else {
                        0
                    },
                );
                continue;
            }
            if child_entry.is_dir {
                walk_generic_dir(root, &child_rel, walk, false, cancel)?;
            } else if child_entry.is_file {
                walk.record_file(root, child_rel, child_entry.len, cancel)?;
            } else {
                return Err(MigrationError::UnsupportedEntry { path: child_rel });
            }
        }
    }
    walk.instance_dirs.sort();
    Ok(())
}

fn walk_generic_dir(
    root: &RootAccess<'_>,
    rel_dir: &str,
    walk: &mut WalkState,
    exclude_content_locks: bool,
    cancel: Option<&AtomicBool>,
) -> Result<(), MigrationError> {
    walk.bump_entry()?;
    walk.directories_to_create.push(rel_dir.to_owned());
    for name in sorted_dir_names_at(root, rel_dir)? {
        check_cancelled(cancel)?;
        let rel = format!("{rel_dir}/{name}");
        let entry = inspect_ordinary_at(root, &rel, &rel)?;

        if is_transient_partial_name(&name) {
            return Err(MigrationError::PartialCopyDetected {
                path: rel,
                reason: "Found a temporary or partial write file inside the source library.".into(),
            });
        }
        if is_lock_file(&name)
            && (exclude_content_locks
                || name == "cache.lock"
                || name == "prepare.lock"
                || name == "view.lock"
                || (name == "session.lock" && is_world_session_lock_path(&rel)))
        {
            walk.exclude(
                rel,
                ExcludedReason::LockFile,
                if entry.is_file { entry.len } else { 0 },
            );
            continue;
        }
        if entry.is_dir {
            walk_generic_dir(root, &rel, walk, exclude_content_locks, cancel)?;
        } else if entry.is_file {
            walk.record_file(root, rel, entry.len, cancel)?;
        } else {
            return Err(MigrationError::UnsupportedEntry { path: rel });
        }
    }
    Ok(())
}

fn check_protected_host_clear(root: &RootAccess<'_>, rel: &str) -> Result<(), MigrationError> {
    let journal_rel = format!("{rel}/{PROTECTED_RUN_JOURNAL}");
    match optional_ordinary_entry_at(root, &journal_rel)? {
        Some(_) => Err(MigrationError::ConcurrentAccess { path: journal_rel }),
        None => Ok(()),
    }
}

fn check_sample_sessions_clear(root: &RootAccess<'_>, rel: &str) -> Result<(), MigrationError> {
    for child in sorted_dir_names_at(root, rel)? {
        let child_rel = format!("{rel}/{child}");
        let entry = inspect_ordinary_at(root, &child_rel, &child_rel)?;
        if !entry.is_dir {
            continue;
        }
        if child == SAMPLE_TRANSIENT_DIR {
            for run in sorted_dir_names_at(root, &child_rel)? {
                let run_rel = format!("{child_rel}/{run}");
                let run_entry = inspect_ordinary_at(root, &run_rel, &run_rel)?;
                if !run_entry.is_dir {
                    continue;
                }
                let legacy_rel = format!("{run_rel}/{SAMPLE_LEGACY_OWNER}");
                if optional_ordinary_entry_at(root, &legacy_rel)?.is_some() {
                    return Err(MigrationError::ConcurrentAccess { path: legacy_rel });
                }
            }
        } else {
            for pending in [SAMPLE_PENDING_V1, SAMPLE_PENDING_V2] {
                let pending_rel = format!("{child_rel}/{pending}");
                if optional_ordinary_entry_at(root, &pending_rel)?.is_some() {
                    return Err(MigrationError::ConcurrentAccess { path: pending_rel });
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Lock discovery and non-blocking OS locking
// ---------------------------------------------------------------------------

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Clone, Copy, Eq, PartialEq)]
enum UnixLockKind {
    FlockExclusive,
    #[cfg(target_os = "linux")]
    OfdRead,
    #[cfg(target_os = "macos")]
    PosixRead,
}

#[cfg(unix)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct FileIdentity {
    dev: u64,
    ino: u64,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct FileIdentity {
    volume_serial: u32,
    file_index_high: u32,
    file_index_low: u32,
}

#[cfg(any(unix, windows))]
struct WorldLockCheck {
    rel: String,
    identity: FileIdentity,
}

struct LockGuard {
    #[cfg_attr(not(unix), allow(dead_code))]
    file: File,
    #[cfg(unix)]
    owner_pid: u32,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    kind: UnixLockKind,
    #[cfg(any(unix, windows))]
    world_check: Option<WorldLockCheck>,
}

#[cfg(unix)]
impl Drop for LockGuard {
    fn drop(&mut self) {
        if self.owner_pid != std::process::id() {
            return;
        }
        #[cfg(target_os = "linux")]
        if self.kind == UnixLockKind::OfdRead {
            use std::os::fd::AsRawFd;
            // SAFETY: zero representation is valid for `libc::flock`; the fd
            // remains live until `self.file` drops after this call.
            let mut lock: libc::flock = unsafe { std::mem::zeroed() };
            lock.l_type = libc::F_UNLCK as libc::c_short;
            lock.l_whence = libc::SEEK_SET as libc::c_short;
            let _ = unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_OFD_SETLK, &lock) };
            return;
        }
        #[cfg(target_os = "macos")]
        if self.kind == UnixLockKind::PosixRead {
            use std::os::fd::AsRawFd;
            // SAFETY: zero representation is valid for `libc::flock`; the fd
            // remains live until `self.file` drops after this call.
            let mut lock: libc::flock = unsafe { std::mem::zeroed() };
            lock.l_type = libc::F_UNLCK;
            lock.l_whence = libc::SEEK_SET as libc::c_short;
            let _ = unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_SETLK, &lock) };
            return;
        }
        let _ = self.file.unlock();
    }
}

fn discover_lock_files(root: &Path, out: &mut Vec<String>) -> Result<(), MigrationError> {
    #[cfg(unix)]
    let pinned = PinnedDir::open_root(root, "source")?;
    let access = RootAccess {
        path: root,
        #[cfg(unix)]
        dir: &pinned,
    };
    for name in sorted_dir_names_at(&access, "")? {
        let entry = inspect_ordinary_at(&access, &name, &name)?;
        if entry.is_file {
            if is_lock_file(&name) {
                out.push(name);
            }
            continue;
        }
        if !entry.is_dir {
            return Err(MigrationError::UnsupportedEntry { path: name });
        }
        if name == PERSONAL_DIR
            || name == VANILLA_METADATA_DIR
            || name == GAME_FILES_DIR
            || name == DEV_ACCOUNT_SIMULATION_DIR
        {
            collect_direct_locks(&access, &name, out)?;
        } else if name == INSTANCES_DIR {
            for inst in sorted_dir_names_at(&access, &name)? {
                let inst_rel = format!("{INSTANCES_DIR}/{inst}");
                let inst_entry = inspect_ordinary_at(&access, &inst_rel, &inst_rel)?;
                if !inst_entry.is_dir {
                    continue;
                }
                collect_direct_locks(&access, &inst_rel, out)?;
                let host_rel = format!("{inst_rel}/{PROTECTED_HOST_DIR}");
                if optional_ordinary_dir_at(&access, &host_rel)? {
                    check_protected_host_clear(&access, &host_rel)?;
                    collect_direct_locks(&access, &host_rel, out)?;
                }
                let game_rel = format!("{inst_rel}/game");
                if optional_ordinary_dir_at(&access, &game_rel)? {
                    let saves_rel = format!("{game_rel}/saves");
                    if optional_ordinary_dir_at(&access, &saves_rel)? {
                        for world in sorted_dir_names_at(&access, &saves_rel)? {
                            let world_rel = format!("{saves_rel}/{world}");
                            let world_entry = inspect_ordinary_at(&access, &world_rel, &world_rel)?;
                            if world_entry.is_dir {
                                let session_rel = format!("{world_rel}/session.lock");
                                if optional_ordinary_file_at(&access, &session_rel)? {
                                    out.push(session_rel);
                                }
                            }
                        }
                    }
                }
            }
        } else if name == "players" {
            for child in sorted_dir_names_at(&access, &name)? {
                let child_rel = format!("{name}/{child}");
                let child_entry = inspect_ordinary_at(&access, &child_rel, &child_rel)?;
                if child_entry.is_dir {
                    collect_direct_locks(&access, &child_rel, out)?;
                }
            }
        } else if name == SAMPLE_SESSIONS_DIR {
            check_sample_sessions_clear(&access, &name)?;
            for child in sorted_dir_names_at(&access, &name)? {
                let child_rel = format!("{name}/{child}");
                let child_entry = inspect_ordinary_at(&access, &child_rel, &child_rel)?;
                if !child_entry.is_dir {
                    continue;
                }
                collect_direct_locks(&access, &child_rel, out)?;
                if child == SAMPLE_TRANSIENT_DIR {
                    for run in sorted_dir_names_at(&access, &child_rel)? {
                        let run_rel = format!("{child_rel}/{run}");
                        let run_entry = inspect_ordinary_at(&access, &run_rel, &run_rel)?;
                        if run_entry.is_dir {
                            collect_direct_locks(&access, &run_rel, out)?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn collect_direct_locks(
    root: &RootAccess<'_>,
    rel_dir: &str,
    out: &mut Vec<String>,
) -> Result<(), MigrationError> {
    for name in sorted_dir_names_at(root, rel_dir)? {
        if !is_lock_file(&name) {
            continue;
        }
        let rel = format!("{rel_dir}/{name}");
        let entry = inspect_ordinary_at(root, &rel, &rel)?;
        if entry.is_file {
            out.push(rel);
        } else {
            return Err(MigrationError::UnsupportedEntry { path: rel });
        }
    }
    Ok(())
}

fn acquire_existing_lock_at(
    root: &RootAccess<'_>,
    rel: &str,
    display_rel: &str,
) -> Result<LockGuard, MigrationError> {
    #[cfg(unix)]
    let file = {
        let (parent, leaf) = open_parent_pinned(root.dir, rel)?;
        let dir = parent.as_ref().unwrap_or(root.dir);
        let (file, _stat) = dir.open_file_lock(&leaf, true, display_rel)?;
        file
    };
    #[cfg(not(unix))]
    let file = {
        let abs = check_parent_and_leaf_windows(root.path, rel)?;
        let meta = inspect_ordinary(&abs, display_rel)?;
        if !meta.is_file() {
            return Err(MigrationError::UnsupportedEntry {
                path: display_rel.to_owned(),
            });
        }

        let mut options = OpenOptions::new();
        options.read(true).write(true).create(false).truncate(false);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }

        let file = match options.open(&abs) {
            Ok(file) => file,
            Err(err) => {
                #[cfg(windows)]
                if matches!(
                    err.raw_os_error(),
                    Some(ERROR_SHARING_VIOLATION) | Some(ERROR_LOCK_VIOLATION)
                ) {
                    return Err(MigrationError::ConcurrentAccess {
                        path: display_rel.to_owned(),
                    });
                }
                return Err(io_err(
                    "Could not open source lock file",
                    Some(Path::new(display_rel)),
                    err,
                ));
            }
        };

        let open_meta = file.metadata().map_err(|err| {
            io_err(
                "Could not inspect open lock file",
                Some(Path::new(display_rel)),
                err,
            )
        })?;
        if is_reparse_or_symlink(&open_meta) || !open_meta.is_file() {
            return Err(MigrationError::ReparseLink {
                path: display_rel.to_owned(),
            });
        }
        if !one_link(&file, &open_meta).map_err(|err| {
            io_err(
                "Could not verify lock file link count",
                Some(Path::new(display_rel)),
                err,
            )
        })? {
            return Err(MigrationError::UnsupportedEntry {
                path: display_rel.to_owned(),
            });
        }
        file
    };

    file.try_lock().map_err(|err| match err {
        TryLockError::WouldBlock => MigrationError::ConcurrentAccess {
            path: display_rel.to_owned(),
        },
        TryLockError::Error(io) => io_err(
            "Could not acquire exclusive source lock",
            Some(Path::new(display_rel)),
            io,
        ),
    })?;

    Ok(LockGuard {
        file,
        #[cfg(unix)]
        owner_pid: std::process::id(),
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        kind: UnixLockKind::FlockExclusive,
        #[cfg(any(unix, windows))]
        world_check: None,
    })
}

/// Acquire a read lock on `instances-v1/<id>/game/saves/<world>/session.lock`
/// matching `carbon_lifecycle::world_writer::WorldReadGuard` and Java NIO
/// `FileChannel.tryLock()`.
///
/// - Linux: opens read-only via pinned parent directory (`O_NOFOLLOW |
///   O_NONBLOCK | O_CLOEXEC`) and takes an `fcntl` `F_OFD_SETLK` `F_RDLCK`
///   covering `[0, EOF)`. Fails closed if OFD locks are unavailable.
/// - macOS: opens read-only via pinned parent directory (`O_NOFOLLOW |
///   O_NONBLOCK | O_CLOEXEC`) and takes a POSIX `fcntl` `F_SETLK` `F_RDLCK`
///   covering `[0, EOF)` (conflicts with Java NIO `FileChannel.tryLock()`
///   `F_WRLCK` in another process). This module never re-opens `session.lock`
///   while the guard is held, so the process-scoped lock is not released early.
/// - Windows: validates parent directories, opens read-only with
///   `FILE_SHARE_READ | FILE_SHARE_WRITE` and `FILE_FLAG_OPEN_REPARSE_POINT`,
///   and takes a shared `LockFileEx` lock via `try_lock_shared()`.
/// - Other platforms: fail closed.
fn acquire_existing_world_lock_at(
    root: &RootAccess<'_>,
    rel: &str,
) -> Result<LockGuard, MigrationError> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use std::os::fd::AsRawFd;
        let (parent, leaf) = open_parent_pinned(root.dir, rel)?;
        let dir = parent.as_ref().unwrap_or(root.dir);
        let (file, stat) = dir.open_file_lock(&leaf, false, rel)?;
        #[allow(clippy::unnecessary_cast)]
        let identity = FileIdentity {
            dev: stat.st_dev as u64,
            ino: stat.st_ino as u64,
        };
        // SAFETY: zero representation is valid for `libc::flock`; the kernel
        // receives a live fd and pointer valid for this syscall.
        let mut lock: libc::flock = unsafe { std::mem::zeroed() };
        #[allow(clippy::unnecessary_cast)]
        {
            lock.l_type = libc::F_RDLCK as libc::c_short;
        }
        lock.l_whence = libc::SEEK_SET as libc::c_short;
        #[cfg(target_os = "linux")]
        let (cmd, kind) = (libc::F_OFD_SETLK, UnixLockKind::OfdRead);
        #[cfg(target_os = "macos")]
        let (cmd, kind) = (libc::F_SETLK, UnixLockKind::PosixRead);
        if unsafe { libc::fcntl(file.as_raw_fd(), cmd, &lock) } == -1 {
            let err = io::Error::last_os_error();
            return Err(match err.raw_os_error() {
                Some(libc::EACCES | libc::EAGAIN) => MigrationError::ConcurrentAccess {
                    path: rel.to_owned(),
                },
                #[cfg(target_os = "linux")]
                Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP) => {
                    MigrationError::ValidationFailed {
                        path: rel.to_owned(),
                        reason: "Kernel or filesystem does not support OFD locking for session.lock; failing closed."
                            .into(),
                    }
                }
                #[cfg(target_os = "macos")]
                Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP | libc::ENOTSUP) => {
                    MigrationError::ValidationFailed {
                        path: rel.to_owned(),
                        reason: "Filesystem does not support POSIX record locking for session.lock; failing closed."
                            .into(),
                    }
                }
                _ => io_err(
                    "Could not acquire read lock on world session.lock",
                    Some(Path::new(rel)),
                    err,
                ),
            });
        }
        let guard = LockGuard {
            file,
            owner_pid: std::process::id(),
            kind,
            world_check: Some(WorldLockCheck {
                rel: rel.to_owned(),
                identity,
            }),
        };
        verify_world_lock_guard(root, &guard)?;
        Ok(guard)
    }

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let abs = check_parent_and_leaf_windows(root.path, rel)?;
        let meta = inspect_ordinary(&abs, rel)?;
        if !meta.is_file() {
            return Err(MigrationError::UnsupportedEntry {
                path: rel.to_owned(),
            });
        }
        let mut options = OpenOptions::new();
        options
            .read(true)
            .create(false)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        let file = match options.open(&abs) {
            Ok(file) => file,
            Err(err) => {
                if matches!(
                    err.raw_os_error(),
                    Some(ERROR_SHARING_VIOLATION) | Some(ERROR_LOCK_VIOLATION)
                ) {
                    return Err(MigrationError::ConcurrentAccess {
                        path: rel.to_owned(),
                    });
                }
                return Err(io_err(
                    "Could not open world session.lock",
                    Some(Path::new(rel)),
                    err,
                ));
            }
        };
        let open_meta = file.metadata().map_err(|err| {
            io_err(
                "Could not inspect open world session.lock",
                Some(Path::new(rel)),
                err,
            )
        })?;
        if is_reparse_or_symlink(&open_meta) || !open_meta.is_file() {
            return Err(MigrationError::ReparseLink {
                path: rel.to_owned(),
            });
        }
        let info = windows_file_info(&file).map_err(|err| {
            io_err(
                "Could not verify world session.lock identity",
                Some(Path::new(rel)),
                err,
            )
        })?;
        if !info.is_single_regular {
            return Err(MigrationError::UnsupportedEntry {
                path: rel.to_owned(),
            });
        }
        file.try_lock_shared().map_err(|err| match err {
            TryLockError::WouldBlock => MigrationError::ConcurrentAccess {
                path: rel.to_owned(),
            },
            TryLockError::Error(io) => io_err(
                "Could not acquire shared lock on world session.lock",
                Some(Path::new(rel)),
                io,
            ),
        })?;
        let guard = LockGuard {
            file,
            world_check: Some(WorldLockCheck {
                rel: rel.to_owned(),
                identity: info.identity,
            }),
        };
        verify_world_lock_guard(root, &guard)?;
        Ok(guard)
    }

    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = root;
        Err(MigrationError::ValidationFailed {
            path: rel.to_owned(),
            reason: "Verifying session.lock against cooperating Java world writers is unsupported on this platform; failing closed."
                .into(),
        })
    }
}

fn verify_world_locks(root: &RootAccess<'_>, guards: &[LockGuard]) -> Result<(), MigrationError> {
    for guard in guards {
        verify_world_lock_guard(root, guard)?;
    }
    Ok(())
}

fn verify_world_lock_guard(root: &RootAccess<'_>, guard: &LockGuard) -> Result<(), MigrationError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Some(check) = &guard.world_check else {
            return Ok(());
        };
        let open_meta = guard.file.metadata().map_err(|err| {
            io_err(
                "Could not inspect held world session.lock",
                Some(Path::new(&check.rel)),
                err,
            )
        })?;
        if is_reparse_or_symlink(&open_meta)
            || !open_meta.is_file()
            || open_meta.nlink() != 1
            || open_meta.ino() == 0
            || (FileIdentity {
                dev: open_meta.dev(),
                ino: open_meta.ino(),
            }) != check.identity
        {
            return Err(MigrationError::SourceModified {
                path: check.rel.clone(),
            });
        }
        let (parent, leaf) = open_parent_pinned(root.dir, &check.rel)?;
        let dir = parent.as_ref().unwrap_or(root.dir);
        let c_leaf = c_component(&leaf, &check.rel)?;
        let stat = match dir.lstat_c(&c_leaf) {
            Ok(stat) => stat,
            Err(err) if err.raw_os_error() == Some(libc::ENOENT) => {
                return Err(MigrationError::SourceModified {
                    path: check.rel.clone(),
                });
            }
            Err(err) => {
                return Err(io_err(
                    "Could not re-check world session.lock",
                    Some(Path::new(&check.rel)),
                    err,
                ));
            }
        };
        let file_type = stat.st_mode & libc::S_IFMT;
        if file_type == libc::S_IFLNK {
            return Err(MigrationError::ReparseLink {
                path: check.rel.clone(),
            });
        }
        #[allow(clippy::unnecessary_cast)]
        let actual_identity = FileIdentity {
            dev: stat.st_dev as u64,
            ino: stat.st_ino as u64,
        };
        if file_type != libc::S_IFREG
            || stat.st_nlink != 1
            || stat.st_ino == 0
            || actual_identity != check.identity
        {
            return Err(MigrationError::SourceModified {
                path: check.rel.clone(),
            });
        }
        Ok(())
    }

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let Some(check) = &guard.world_check else {
            return Ok(());
        };
        let open_info = windows_file_info(&guard.file).map_err(|err| {
            io_err(
                "Could not inspect held world session.lock",
                Some(Path::new(&check.rel)),
                err,
            )
        })?;
        if !open_info.is_single_regular || open_info.identity != check.identity {
            return Err(MigrationError::SourceModified {
                path: check.rel.clone(),
            });
        }
        let abs = check_parent_and_leaf_windows(root.path, &check.rel)?;
        let meta = match fs::symlink_metadata(&abs) {
            Ok(meta) => meta,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return Err(MigrationError::SourceModified {
                    path: check.rel.clone(),
                });
            }
            Err(err) => {
                return Err(io_err(
                    "Could not re-check world session.lock",
                    Some(Path::new(&check.rel)),
                    err,
                ));
            }
        };
        if is_reparse_or_symlink(&meta) {
            return Err(MigrationError::ReparseLink {
                path: check.rel.clone(),
            });
        }
        if !meta.is_file() {
            return Err(MigrationError::SourceModified {
                path: check.rel.clone(),
            });
        }
        let mut options = OpenOptions::new();
        options
            .read(true)
            .create(false)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        let named = match options.open(&abs) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return Err(MigrationError::SourceModified {
                    path: check.rel.clone(),
                });
            }
            Err(err)
                if matches!(
                    err.raw_os_error(),
                    Some(ERROR_SHARING_VIOLATION) | Some(ERROR_LOCK_VIOLATION)
                ) =>
            {
                return Err(MigrationError::ConcurrentAccess {
                    path: check.rel.clone(),
                });
            }
            Err(err) => {
                return Err(io_err(
                    "Could not re-open world session.lock",
                    Some(Path::new(&check.rel)),
                    err,
                ));
            }
        };
        let named_info = windows_file_info(&named).map_err(|err| {
            io_err(
                "Could not verify world session.lock identity",
                Some(Path::new(&check.rel)),
                err,
            )
        })?;
        if !named_info.is_single_regular || named_info.identity != check.identity {
            return Err(MigrationError::SourceModified {
                path: check.rel.clone(),
            });
        }
        Ok(())
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = (root, guard);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// GPUI format & cross-file reference validators
// ---------------------------------------------------------------------------

struct ValidationOutcome {
    profile_ids: Vec<Uuid>,
    warnings: Vec<String>,
    excluded_optional_prefs: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfilesIndex {
    version: u32,
    profiles: Vec<Profile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredLibraryMode {
    version: u32,
    #[allow(dead_code)]
    mode: LibraryMode,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredFolder {
    id: Uuid,
    label: String,
    scope: FolderScope,
    members: Vec<FolderMember>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredFolderIndex {
    version: u32,
    #[serde(default)]
    revision: Option<Uuid>,
    folders: Vec<StoredFolder>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredTargets {
    revision: Option<Uuid>,
    selected: Option<TargetKey>,
    destinations: Vec<SavedDestination>,
    #[serde(default)]
    world_labels: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureProfile {
    generation: Generation,
    phase: Phase,
    prepared: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureLibrary {
    version: u8,
    instances: BTreeMap<InstanceId, FixtureProfile>,
    #[allow(dead_code)]
    source_bytes: u64,
    #[allow(dead_code)]
    reused_bytes: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum ShellAppearance {
    System,
    Light,
    Dark,
}

/// GPUI writes `shell-placement.json` (`{x,y,width,height,maximized,display_uuid}`).
/// Note: Tauri currently reads `window-placement.json` (`{left,top,right,bottom,maximized}`),
/// so preserving this file is benign and Tauri ignores it unless placement
/// compatibility is implemented separately.
#[derive(Deserialize)]
struct ShellPlacement {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    #[allow(dead_code)]
    maximized: bool,
    #[serde(default)]
    #[allow(dead_code)]
    display_uuid: Option<String>,
}

const fn default_home_order_version() -> u32 {
    1
}

#[derive(Deserialize)]
struct StoredHomeOrder {
    #[serde(default = "default_home_order_version")]
    version: u32,
    #[serde(default)]
    pinned: Vec<Uuid>,
    #[serde(default)]
    recent: Vec<Uuid>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoredGameReceipt {
    format: u32,
    profile_id: Uuid,
    version: String,
    metadata_sha1: String,
    platform: String,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum StoredContentSource {
    Provider {
        #[serde(rename = "projectId")]
        project_id: String,
        #[serde(rename = "versionId")]
        version_id: String,
    },
    Local,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoredContentEntry {
    filename: String,
    kind: String,
    size: u64,
    sha1: String,
    sha512: String,
    source: StoredContentSource,
    #[allow(dead_code)]
    enabled: bool,
    #[serde(default)]
    #[allow(dead_code)]
    pinned_at: Option<u64>,
    #[allow(dead_code)]
    installed_at: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoredContentIndex {
    format: u32,
    #[allow(dead_code)]
    generation: u64,
    entries: Vec<StoredContentEntry>,
}

fn validate_source_formats(
    source: &Path,
    walk: &WalkState,
) -> Result<ValidationOutcome, MigrationError> {
    #[cfg(unix)]
    let pinned = PinnedDir::open_root(source, "source")?;
    let access = RootAccess {
        path: source,
        #[cfg(unix)]
        dir: &pinned,
    };
    let mut warnings = Vec::new();
    let mut excluded_optional_prefs = Vec::new();
    let mut profile_ids = Vec::new();
    let mut profile_set = HashSet::new();

    if walk.has_personal_library {
        let index_rel = format!("{PERSONAL_DIR}/{PROFILES_INDEX_FILE}");
        if !optional_ordinary_file_at(&access, &index_rel)? {
            return Err(MigrationError::PartialCopyDetected {
                path: index_rel,
                reason: "Personal profile index is missing beside existing personal data.".into(),
            });
        }
        let bytes = read_regular_bounded_at(&access, &index_rel, MAX_INDEX_BYTES)?;
        let index: ProfilesIndex =
            serde_json::from_slice(&bytes).map_err(|_| MigrationError::ValidationFailed {
                path: index_rel.clone(),
                reason: "Personal profile index is malformed or has unknown fields.".into(),
            })?;
        if index.version != 1 {
            return Err(MigrationError::ValidationFailed {
                path: index_rel,
                reason: format!(
                    "Unsupported personal profile index version: {}.",
                    index.version
                ),
            });
        }
        for profile in &index.profiles {
            let static_check = validation::validate(profile);
            if static_check.state == ValidationState::Invalid {
                return Err(MigrationError::ValidationFailed {
                    path: index_rel,
                    reason: format!("Invalid saved profile identity or field ({}).", profile.id),
                });
            }
            if let Some(pack) = &profile.imported_pack {
                if pack.pending_files > MAX_PENDING_PACK_FILES {
                    return Err(MigrationError::ValidationFailed {
                        path: index_rel,
                        reason: "Imported pack pending file count exceeds supported limit.".into(),
                    });
                }
            }
            if !profile_set.insert(profile.id) {
                return Err(MigrationError::ValidationFailed {
                    path: index_rel,
                    reason: format!("Duplicate profile UUID: {}.", profile.id),
                });
            }
            profile_ids.push(profile.id);
        }

        // Check initialized marker exists or warn for older pre-marker layout.
        let marker_rel = format!("{PERSONAL_DIR}/{INITIALIZED_MARKER}");
        if !has_ordinary_file_at(&access, &marker_rel)? {
            warnings.push(
                "personal/initialized marker is absent; source appears to use an older layout."
                    .into(),
            );
        }

        // Validate java.json references (stale UUIDs are pruned lazily by GPUI).
        let java_rel = format!("{PERSONAL_DIR}/{JAVA_CHOICES_FILE}");
        if has_ordinary_file_at(&access, &java_rel)? {
            let bytes = read_regular_bounded_at(&access, &java_rel, MAX_INDEX_BYTES)?;
            let choices: BTreeMap<Uuid, JavaChoice> =
                serde_json::from_slice(&bytes).map_err(|_| MigrationError::ValidationFailed {
                    path: java_rel.clone(),
                    reason: "Saved Java selections are malformed.".into(),
                })?;
            for (id, choice) in choices {
                if !profile_set.contains(&id) {
                    warnings.push(format!(
                        "{java_rel} references profile {id} which is absent from profiles.json."
                    ));
                }
                if let JavaChoice::Directory(path) = choice {
                    if !path.is_absolute() {
                        return Err(MigrationError::ValidationFailed {
                            path: java_rel,
                            reason: format!(
                                "Java directory selection for {id} is not an absolute path."
                            ),
                        });
                    }
                }
            }
        }

        // Validate library-mode.json.
        let mode_rel = format!("{PERSONAL_DIR}/{LIBRARY_MODE_FILE}");
        if has_ordinary_file_at(&access, &mode_rel)? {
            let bytes = read_regular_bounded_at(&access, &mode_rel, MAX_MODE_BYTES)?;
            let stored: StoredLibraryMode =
                serde_json::from_slice(&bytes).map_err(|_| MigrationError::ValidationFailed {
                    path: mode_rel.clone(),
                    reason: "Saved library mode preference is malformed.".into(),
                })?;
            if stored.version != 1 {
                return Err(MigrationError::ValidationFailed {
                    path: mode_rel,
                    reason: format!("Unsupported library mode version: {}.", stored.version),
                });
            }
        }

        // Validate folders.json (dangling member UUIDs are preserved as missing by GPUI).
        let folders_rel = format!("{PERSONAL_DIR}/{FOLDERS_FILE}");
        if has_ordinary_file_at(&access, &folders_rel)? {
            let bytes = read_regular_bounded_at(&access, &folders_rel, MAX_INDEX_BYTES)?;
            let folder_index: StoredFolderIndex =
                serde_json::from_slice(&bytes).map_err(|_| MigrationError::ValidationFailed {
                    path: folders_rel.clone(),
                    reason: "Saved library folders are malformed.".into(),
                })?;
            validate_folder_index(&folder_index, &profile_set, &folders_rel, &mut warnings)?;
        }

        // Validate targets-<uuid>.json sidecars.
        for name in sorted_dir_names_at(&access, PERSONAL_DIR)? {
            let Some(stem) = name
                .strip_prefix("targets-")
                .and_then(|rest| rest.strip_suffix(".json"))
            else {
                continue;
            };
            let rel = format!("{PERSONAL_DIR}/{name}");
            let target_id =
                parse_canonical_v4_uuid(stem).ok_or_else(|| MigrationError::ValidationFailed {
                    path: rel.clone(),
                    reason: "Targets sidecar filename does not carry a canonical v4 UUID.".into(),
                })?;
            if !profile_set.contains(&target_id) {
                return Err(MigrationError::ValidationFailed {
                    path: rel,
                    reason: format!(
                        "Targets sidecar references unknown profile UUID: {target_id}."
                    ),
                });
            }
            let bytes = read_regular_bounded_at(&access, &rel, MAX_INDEX_BYTES)?;
            let stored: StoredTargets =
                serde_json::from_slice(&bytes).map_err(|_| MigrationError::ValidationFailed {
                    path: rel.clone(),
                    reason: "Saved launch targets are malformed.".into(),
                })?;
            validate_targets(&stored, &rel, &mut warnings)?;
        }
    } else if !walk.instance_dirs.is_empty() {
        return Err(MigrationError::ValidationFailed {
            path: INSTANCES_DIR.into(),
            reason: "Found instances-v1 directory without a personal profile index.".into(),
        });
    }

    // Ensure every instances-v1/<uuid> belongs to a known profile in profiles.json
    // and validate its content-index.json sidecar when present.
    for id in &walk.instance_dirs {
        if !profile_set.contains(id) {
            return Err(MigrationError::ValidationFailed {
                path: format!("{INSTANCES_DIR}/{id}"),
                reason: "Instance directory has no matching profile in personal/profiles.json."
                    .into(),
            });
        }
        let content_index_rel = format!("{INSTANCES_DIR}/{id}/{CONTENT_INDEX_FILE}");
        if has_ordinary_file_at(&access, &content_index_rel)? {
            let bytes =
                read_regular_bounded_at(&access, &content_index_rel, MAX_CONTENT_INDEX_BYTES)?;
            validate_content_index(&bytes, &content_index_rel)?;
        }
    }

    // Validate fixture store presence and invariants.
    if walk.has_fixture_store {
        let bytes = read_regular_bounded_at(&access, FIXTURE_INDEX_FILE, MAX_FIXTURE_INDEX_BYTES)?;
        let fixture: FixtureLibrary =
            serde_json::from_slice(&bytes).map_err(|_| MigrationError::ValidationFailed {
                path: FIXTURE_INDEX_FILE.into(),
                reason: "Fixture library index is malformed.".into(),
            })?;
        validate_fixture_library(&fixture)?;
    } else if walk.has_fixture_data_dirs {
        return Err(MigrationError::PartialCopyDetected {
            path: FIXTURE_INDEX_FILE.into(),
            reason: "Fixture data directories exist without library.json.".into(),
        });
    }

    // Validate optional top-level shell preferences. GPUI falls back to defaults
    // for malformed/oversized/out-of-range values, so warn and exclude those
    // instead of blocking profile/save migration. Link/special/IO errors still fail closed.
    if has_ordinary_file_at(&access, SHELL_APPEARANCE_FILE)? {
        let valid =
            match read_regular_bounded_at(&access, SHELL_APPEARANCE_FILE, MAX_SMALL_PREF_BYTES) {
                Ok(bytes) => serde_json::from_slice::<ShellAppearance>(&bytes).is_ok(),
                Err(MigrationError::LimitExceeded { .. }) => false,
                Err(err) => return Err(err),
            };
        if !valid {
            warnings.push(format!(
                "Excluded malformed optional preference {SHELL_APPEARANCE_FILE}; defaults will be used."
            ));
            excluded_optional_prefs.push(SHELL_APPEARANCE_FILE.to_owned());
        }
    }

    if has_ordinary_file_at(&access, SHELL_PLACEMENT_FILE)? {
        let valid =
            match read_regular_bounded_at(&access, SHELL_PLACEMENT_FILE, MAX_SMALL_PREF_BYTES) {
                Ok(bytes) => serde_json::from_slice::<ShellPlacement>(&bytes).is_ok_and(|p| {
                    p.x.is_finite()
                        && p.y.is_finite()
                        && (1.0..=32768.0).contains(&p.width)
                        && (1.0..=32768.0).contains(&p.height)
                }),
                Err(MigrationError::LimitExceeded { .. }) => false,
                Err(err) => return Err(err),
            };
        if !valid {
            warnings.push(format!(
                "Excluded malformed optional preference {SHELL_PLACEMENT_FILE}; defaults will be used."
            ));
            excluded_optional_prefs.push(SHELL_PLACEMENT_FILE.to_owned());
        }
    }

    if has_ordinary_file_at(&access, HOME_ORDER_FILE)? {
        let parsed = match read_regular_bounded_at(&access, HOME_ORDER_FILE, MAX_HOME_ORDER_BYTES) {
            Ok(bytes) => match serde_json::from_slice::<StoredHomeOrder>(&bytes) {
                Ok(order)
                    if order.version == 1
                        && order.pinned.len() <= MAX_HOME_ORDER_IDS
                        && order.recent.len() <= MAX_HOME_ORDER_IDS =>
                {
                    Some(order)
                }
                _ => None,
            },
            Err(MigrationError::LimitExceeded { .. }) => None,
            Err(err) => return Err(err),
        };
        match parsed {
            Some(order) => {
                for id in order.pinned.iter().chain(order.recent.iter()) {
                    if walk.has_personal_library && !profile_set.contains(id) {
                        warnings.push(format!(
                            "home-order.json references profile {id} which is absent from profiles.json."
                        ));
                    }
                }
            }
            None => {
                warnings.push(format!(
                    "Excluded malformed optional preference {HOME_ORDER_FILE}; defaults will be used."
                ));
                excluded_optional_prefs.push(HOME_ORDER_FILE.to_owned());
            }
        }
    }

    // Validate active game-files receipts (orphaned receipts remain valid until reclaimed).
    if walk.include_shared_caches && walk.has_game_files {
        let active_rel = format!("{GAME_FILES_DIR}/active");
        if optional_ordinary_dir_at(&access, &active_rel)? {
            for name in sorted_dir_names_at(&access, &active_rel)? {
                let Some(stem) = name.strip_suffix(".json") else {
                    continue;
                };
                let rel = format!("{active_rel}/{name}");
                let file_id = parse_canonical_v4_uuid(stem).ok_or_else(|| {
                    MigrationError::ValidationFailed {
                        path: rel.clone(),
                        reason: "Active game-files receipt name is not a canonical v4 UUID.".into(),
                    }
                })?;
                let bytes = read_regular_bounded_at(&access, &rel, MAX_SMALL_PREF_BYTES)?;
                let receipt: StoredGameReceipt = serde_json::from_slice(&bytes).map_err(|_| {
                    MigrationError::ValidationFailed {
                        path: rel.clone(),
                        reason: "Active game-files receipt is malformed.".into(),
                    }
                })?;
                if receipt.format != 1
                    || receipt.profile_id != file_id
                    || receipt.version.is_empty()
                    || !is_supported_game_platform_label(&receipt.platform)
                    || !is_lowercase_hex(&receipt.metadata_sha1, 40)
                {
                    return Err(MigrationError::ValidationFailed {
                        path: rel,
                        reason: "Active game-files receipt fields are invalid.".into(),
                    });
                }
                if !profile_set.contains(&receipt.profile_id) {
                    warnings.push(format!(
                        "{rel} references profile {} which is absent from profiles.json.",
                        receipt.profile_id
                    ));
                }
            }
        }
    }

    profile_ids.sort();
    Ok(ValidationOutcome {
        profile_ids,
        warnings,
        excluded_optional_prefs,
    })
}

fn is_lowercase_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_supported_game_platform_label(label: &str) -> bool {
    matches!(
        label,
        "windows-x86_64"
            | "windows-aarch64"
            | "windows-x86"
            | "linux-x86_64"
            | "linux-aarch64"
            | "linux-x86"
    )
}

fn is_safe_content_filename(value: &str) -> bool {
    if value.is_empty()
        || value.len() > 240
        || !value.is_ascii()
        || value.ends_with(['.', ' '])
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._+- ()[]".contains(&byte))
    {
        return false;
    }
    let stem = value
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|number| number.len() == 1 && number.as_bytes()[0].is_ascii_digit())
    });
    !reserved
}

fn validate_content_index(bytes: &[u8], rel: &str) -> Result<(), MigrationError> {
    let index: StoredContentIndex =
        serde_json::from_slice(bytes).map_err(|_| MigrationError::ValidationFailed {
            path: rel.to_owned(),
            reason: "Content index sidecar is malformed or has unknown fields.".into(),
        })?;
    if index.format != 1 {
        return Err(MigrationError::ValidationFailed {
            path: rel.to_owned(),
            reason: format!("Unsupported content index format: {}.", index.format),
        });
    }
    if index.entries.len() > MAX_CONTENT_ENTRIES {
        return Err(MigrationError::LimitExceeded {
            reason: format!("{rel} exceeds the {MAX_CONTENT_ENTRIES} content entry limit."),
        });
    }
    let mut names = BTreeSet::new();
    let mut total: u64 = 0;
    for entry in &index.entries {
        let valid_kind = matches!(
            entry.kind.as_str(),
            "mod" | "modpack" | "resourcepack" | "shader" | "datapack" | "plugin"
        );
        if !valid_kind
            || !is_safe_content_filename(&entry.filename)
            || (entry.kind == "mod" && !entry.filename.to_ascii_lowercase().ends_with(".jar"))
            || !is_lowercase_hex(&entry.sha1, 40)
            || !is_lowercase_hex(&entry.sha512, 128)
            || entry.size > MAX_CONTENT_FILE_BYTES
        {
            return Err(MigrationError::ValidationFailed {
                path: rel.to_owned(),
                reason: "Content index contains an invalid entry.".into(),
            });
        }
        if let StoredContentSource::Provider {
            project_id,
            version_id,
        } = &entry.source
        {
            let valid_id =
                |id: &str| id.len() == 8 && id.bytes().all(|b| b.is_ascii_alphanumeric());
            if !valid_id(project_id) || !valid_id(version_id) {
                return Err(MigrationError::ValidationFailed {
                    path: rel.to_owned(),
                    reason: "Content index contains an invalid provider identifier.".into(),
                });
            }
        }
        if !names.insert(entry.filename.to_ascii_lowercase()) {
            return Err(MigrationError::ValidationFailed {
                path: rel.to_owned(),
                reason: "Content index contains duplicate case-insensitive filenames.".into(),
            });
        }
        total = total
            .checked_add(entry.size)
            .ok_or_else(|| MigrationError::LimitExceeded {
                reason: "Content index total declared byte count overflowed.".into(),
            })?;
        if total > MAX_CONTENT_TOTAL_BYTES {
            return Err(MigrationError::LimitExceeded {
                reason: "Content index total declared size exceeds supported limit.".into(),
            });
        }
    }
    Ok(())
}

fn validate_folder_index(
    index: &StoredFolderIndex,
    known_profiles: &HashSet<Uuid>,
    rel: &str,
    warnings: &mut Vec<String>,
) -> Result<(), MigrationError> {
    if index.version != 1 {
        return Err(MigrationError::ValidationFailed {
            path: rel.to_owned(),
            reason: format!("Unsupported folder library version: {}.", index.version),
        });
    }
    if index
        .revision
        .is_some_and(|id| id.get_version() != Some(Version::Random))
    {
        return Err(MigrationError::ValidationFailed {
            path: rel.to_owned(),
            reason: "Folder library revision is not a v4 UUID.".into(),
        });
    }

    let mut ids = HashSet::new();
    let mut labels = HashSet::new();
    let mut filed: HashSet<(FolderScope, FolderMember)> = HashSet::new();
    let mut counts: HashMap<FolderScope, usize> = HashMap::new();

    for folder in &index.folders {
        if folder.id.get_version() != Some(Version::Random) || !ids.insert(folder.id) {
            return Err(MigrationError::ValidationFailed {
                path: rel.to_owned(),
                reason: "Invalid or duplicate folder UUID.".into(),
            });
        }
        if carbon_profiles::validate_target_label(&folder.label).ok() != Some(folder.label.as_str())
        {
            return Err(MigrationError::ValidationFailed {
                path: rel.to_owned(),
                reason: "Folder label is invalid.".into(),
            });
        }
        if !labels.insert((folder.scope, folder.label.to_lowercase())) {
            return Err(MigrationError::ValidationFailed {
                path: rel.to_owned(),
                reason: "Duplicate folder label within the same scope.".into(),
            });
        }
        let count = counts.entry(folder.scope).or_insert(0);
        *count += 1;
        if *count > MAX_FOLDERS_PER_SCOPE || folder.members.len() > MAX_MEMBERS_PER_FOLDER {
            return Err(MigrationError::ValidationFailed {
                path: rel.to_owned(),
                reason: "Folder index exceeds documented caps.".into(),
            });
        }
        for member in &folder.members {
            let fits = matches!(
                (member, folder.scope),
                (FolderMember::Instance { .. }, FolderScope::Instances)
                    | (FolderMember::World { .. }, FolderScope::Worlds)
            );
            if !fits || !filed.insert((folder.scope, member.clone())) {
                return Err(MigrationError::ValidationFailed {
                    path: rel.to_owned(),
                    reason: "Folder member scope mismatch or duplicate filing.".into(),
                });
            }
            match member {
                FolderMember::Instance { id } => {
                    if id.get_version() != Some(Version::Random) {
                        return Err(MigrationError::ValidationFailed {
                            path: rel.to_owned(),
                            reason: format!("Folder references invalid instance UUID: {id}."),
                        });
                    }
                    if !known_profiles.contains(id) {
                        warnings.push(format!(
                            "{rel} references instance profile {id} which is absent from profiles.json."
                        ));
                    }
                }
                FolderMember::World {
                    instance,
                    directory,
                } => {
                    if instance.get_version() != Some(Version::Random) {
                        return Err(MigrationError::ValidationFailed {
                            path: rel.to_owned(),
                            reason: format!(
                                "World folder member references invalid instance UUID: {instance}."
                            ),
                        });
                    }
                    if !known_profiles.contains(instance) {
                        warnings.push(format!(
                            "{rel} world folder member references instance profile {instance} which is absent from profiles.json."
                        ));
                    }
                    if !valid_world_dir_name(directory) {
                        return Err(MigrationError::ValidationFailed {
                            path: rel.to_owned(),
                            reason: "World folder member has an invalid directory name.".into(),
                        });
                    }
                }
            }
        }
    }
    Ok(())
}

fn validate_targets(
    targets: &StoredTargets,
    rel: &str,
    warnings: &mut Vec<String>,
) -> Result<(), MigrationError> {
    if targets
        .revision
        .is_none_or(|id| id.get_version() != Some(Version::Random))
    {
        return Err(MigrationError::ValidationFailed {
            path: rel.to_owned(),
            reason: "Targets sidecar revision must be a v4 UUID.".into(),
        });
    }
    if targets.world_labels.len() > MAX_WORLD_LABELS {
        return Err(MigrationError::ValidationFailed {
            path: rel.to_owned(),
            reason: "Targets sidecar exceeds 64 custom world labels.".into(),
        });
    }
    for (dir, label) in &targets.world_labels {
        if !valid_world_dir_name(dir)
            || carbon_profiles::validate_target_label(label).ok() != Some(label.as_str())
        {
            return Err(MigrationError::ValidationFailed {
                path: rel.to_owned(),
                reason: "Targets sidecar contains an invalid world label entry.".into(),
            });
        }
    }
    let mut dest_ids = HashSet::new();
    for server in &targets.destinations {
        if server.id.get_version() != Some(Version::Random)
            || !dest_ids.insert(server.id)
            || carbon_profiles::validate_target_label(&server.name).ok()
                != Some(server.name.as_str())
        {
            return Err(MigrationError::ValidationFailed {
                path: rel.to_owned(),
                reason: "Targets sidecar contains an invalid or duplicate server destination."
                    .into(),
            });
        }
    }
    if let Some(TargetKey::Server(selected_id)) = &targets.selected {
        if !dest_ids.contains(selected_id) {
            warnings.push(format!(
                "{rel} selects server destination {selected_id} which is absent from destinations."
            ));
        }
    }
    Ok(())
}

fn validate_fixture_library(fixture: &FixtureLibrary) -> Result<(), MigrationError> {
    if fixture.version != 1 {
        return Err(MigrationError::ValidationFailed {
            path: FIXTURE_INDEX_FILE.into(),
            reason: format!("Unsupported fixture library version: {}.", fixture.version),
        });
    }
    if !fixture.instances.is_empty() && !fixture.instances.contains_key(&InstanceId::Sample) {
        return Err(MigrationError::ValidationFailed {
            path: FIXTURE_INDEX_FILE.into(),
            reason: "Non-empty fixture library is missing the required Sample instance.".into(),
        });
    }
    for profile in fixture.instances.values() {
        let ok = match profile.phase {
            Phase::Idle => profile.prepared == 0,
            Phase::Review => profile.prepared == 0 && profile.generation == Generation::A,
            Phase::Interrupted => profile.prepared <= 4 && profile.generation == Generation::A,
            Phase::Staged => profile.prepared == 4 && profile.generation == Generation::A,
        };
        if !ok {
            return Err(MigrationError::ValidationFailed {
                path: FIXTURE_INDEX_FILE.into(),
                reason: "Fixture library has an inconsistent update phase.".into(),
            });
        }
    }
    Ok(())
}

fn validate_receipt_schema(receipt: &MigrationReceipt) -> Result<(), MigrationError> {
    if receipt.format != RECEIPT_FORMAT_VERSION
        || receipt.migration_id.get_version() != Some(Version::Random)
        || receipt.source_schema != SOURCE_SCHEMA_GPUI_V1
        || receipt.vault_migrated
        || receipt.copied_files != receipt.files.len()
    {
        return Err(MigrationError::IntegrityMismatch {
            path: MIGRATION_RECEIPT_FILE.into(),
            reason: "Migration receipt metadata is invalid or inconsistent.".into(),
        });
    }
    let mut sum: u64 = 0;
    let mut seen = BTreeSet::new();
    for entry in &receipt.files {
        if !valid_relative_slash_path(&entry.relative_path)
            || !seen.insert(entry.relative_path.as_str())
            || entry.sha256.len() != 64
            || !entry.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(MigrationError::IntegrityMismatch {
                path: MIGRATION_RECEIPT_FILE.into(),
                reason: "Migration receipt contains an invalid or duplicate file entry.".into(),
            });
        }
        sum = sum
            .checked_add(entry.bytes)
            .ok_or_else(|| MigrationError::IntegrityMismatch {
                path: MIGRATION_RECEIPT_FILE.into(),
                reason: "Migration receipt byte total overflowed.".into(),
            })?;
    }
    if sum != receipt.copied_bytes {
        return Err(MigrationError::IntegrityMismatch {
            path: MIGRATION_RECEIPT_FILE.into(),
            reason: "Migration receipt byte total does not match file entries.".into(),
        });
    }
    let expected_manifest = compute_manifest_sha256(&receipt.files);
    if receipt.manifest_sha256 != expected_manifest {
        return Err(MigrationError::IntegrityMismatch {
            path: MIGRATION_RECEIPT_FILE.into(),
            reason: "Migration receipt manifest digest does not match file entries.".into(),
        });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Copy, verification, rollback comparison, and atomic stage lifecycle
// ---------------------------------------------------------------------------

struct StageCleanup {
    path: PathBuf,
    stage_name: String,
    lock: Option<File>,
    armed: bool,
}

impl StageCleanup {
    fn new(path: PathBuf, stage_name: String, lock: File) -> Self {
        Self {
            path,
            stage_name,
            lock: Some(lock),
            armed: true,
        }
    }

    fn release_and_unlink_lock(&mut self, stage_path: &Path) -> Result<(), MigrationError> {
        // Drop the handle first so Windows permits unlinking the lock file.
        let lock_file = self.lock.take();
        #[cfg(unix)]
        if let Some(file) = lock_file {
            let _ = file.unlock();
        }
        #[cfg(not(unix))]
        drop(lock_file);

        let lock_path = stage_path.join(STAGE_LOCK_FILE);
        match fs::remove_file(&lock_path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(io_err(
                "Could not remove staging lock file before publish",
                Some(Path::new(STAGE_LOCK_FILE)),
                err,
            )),
        }
    }

    fn disarm(mut self) {
        self.armed = false;
    }

    fn cleanup(mut self) -> io::Result<()> {
        if !self.armed {
            return Ok(());
        }
        self.armed = false;
        let lock_file = self.lock.take();
        #[cfg(unix)]
        if let Some(file) = lock_file {
            let _ = file.unlock();
        }
        #[cfg(not(unix))]
        drop(lock_file);
        remove_tree_no_follow(&self.path)
    }
}

impl Drop for StageCleanup {
    fn drop(&mut self) {
        if self.armed {
            let lock_file = self.lock.take();
            #[cfg(unix)]
            if let Some(file) = lock_file {
                let _ = file.unlock();
            }
            #[cfg(not(unix))]
            drop(lock_file);
            if let Err(err) = remove_tree_no_follow(&self.path) {
                eprintln!(
                    "Library migration stage cleanup failed for {} ({:?}).",
                    self.stage_name,
                    err.kind()
                );
            }
        }
    }
}

fn create_locked_stage_with(
    stage_path: &Path,
    stage_name: &str,
    lock_fn: impl FnOnce(&Path) -> Result<File, MigrationError>,
) -> Result<File, MigrationError> {
    create_private_dir(stage_path)?;
    match lock_fn(stage_path) {
        Ok(lock) => Ok(lock),
        Err(err) => {
            if let Err(cleanup_err) = remove_empty_stage_dir(stage_path) {
                eprintln!(
                    "Library migration stage cleanup failed for {stage_name} ({:?}).",
                    cleanup_err.kind()
                );
            }
            Err(err)
        }
    }
}

fn remove_empty_stage_dir(stage_path: &Path) -> io::Result<()> {
    let meta = match fs::symlink_metadata(stage_path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    if is_reparse_or_symlink(&meta) || !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Refusing to remove non-ordinary staging directory.",
        ));
    }
    match fs::remove_dir(stage_path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn create_stage_lock(stage_path: &Path) -> Result<File, MigrationError> {
    let lock_path = stage_path.join(STAGE_LOCK_FILE);
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(&lock_path).map_err(|err| {
        io_err(
            "Could not create staging lock file",
            Some(Path::new(STAGE_LOCK_FILE)),
            err,
        )
    })?;
    file.try_lock().map_err(|err| match err {
        TryLockError::WouldBlock => MigrationError::ConcurrentAccess {
            path: STAGE_LOCK_FILE.to_owned(),
        },
        TryLockError::Error(io) => io_err(
            "Could not lock staging directory",
            Some(Path::new(STAGE_LOCK_FILE)),
            io,
        ),
    })?;
    Ok(file)
}

#[allow(dead_code)]
fn remove_stage_contents_except_lock(stage_path: &Path) -> io::Result<()> {
    for entry in fs::read_dir(stage_path)? {
        let entry = entry?;
        if entry.file_name() == STAGE_LOCK_FILE {
            continue;
        }
        remove_tree_no_follow(&entry.path())?;
    }
    Ok(())
}

fn remove_tree_no_follow(path: &Path) -> io::Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    if is_reparse_or_symlink(&meta) {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0 {
                return fs::remove_dir(path);
            }
        }
        return fs::remove_file(path);
    }
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            remove_tree_no_follow(&entry.path())?;
        }
        fs::remove_dir(path)
    } else {
        fs::remove_file(path)
    }
}

fn copy_verified_file(
    src_root: &RootAccess<'_>,
    dst_root: &RootAccess<'_>,
    planned: &PlannedFile,
    cancel: Option<&AtomicBool>,
) -> Result<(), MigrationError> {
    let mut src = open_regular_read_under(src_root, &planned.relative_path)?;
    let src_meta = src.metadata().map_err(|err| {
        io_err(
            "Could not inspect source file",
            Some(Path::new(&planned.relative_path)),
            err,
        )
    })?;
    if is_reparse_or_symlink(&src_meta) || !src_meta.is_file() {
        return Err(MigrationError::ReparseLink {
            path: planned.relative_path.clone(),
        });
    }
    if src_meta.len() != planned.bytes {
        return Err(MigrationError::SourceModified {
            path: planned.relative_path.clone(),
        });
    }

    #[cfg(unix)]
    let mode: u32 = {
        use std::os::unix::fs::MetadataExt;
        // Preserve owner-execute bit required by managed JDK binaries
        // (`crates/runtime/src/archive.rs`) while stripping group/other bits.
        if src_meta.mode() & 0o100 != 0 {
            0o700
        } else {
            0o600
        }
    };

    #[cfg(unix)]
    #[allow(clippy::unnecessary_cast)]
    let create_mode = mode as libc::mode_t;

    let mut dst = create_file_new_under(
        dst_root,
        &planned.relative_path,
        #[cfg(unix)]
        create_mode,
    )?;

    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; COPY_BUFFER_BYTES];
    let mut written: u64 = 0;

    loop {
        check_cancelled(cancel)?;
        let n = src.read(&mut buf).map_err(|err| {
            io_err(
                "Could not read source file",
                Some(Path::new(&planned.relative_path)),
                err,
            )
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        dst.write_all(&buf[..n]).map_err(|err| {
            io_err(
                "Could not write staged file",
                Some(Path::new(&planned.relative_path)),
                err,
            )
        })?;
        written = written
            .checked_add(n as u64)
            .ok_or_else(|| MigrationError::LimitExceeded {
                reason: "Copied file byte count overflowed.".into(),
            })?;
        if written > planned.bytes {
            return Err(MigrationError::SourceModified {
                path: planned.relative_path.clone(),
            });
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Apply exact mode after creation so process umask cannot strip 0o100.
        dst.set_permissions(fs::Permissions::from_mode(mode))
            .map_err(|err| {
                io_err(
                    "Could not apply permissions to staged file",
                    Some(Path::new(&planned.relative_path)),
                    err,
                )
            })?;
    }

    dst.sync_all().map_err(|err| {
        io_err(
            "Could not sync staged file",
            Some(Path::new(&planned.relative_path)),
            err,
        )
    })?;
    let actual_digest = format!("{:x}", hasher.finalize());
    if written != planned.bytes || actual_digest != planned.sha256 {
        return Err(MigrationError::IntegrityMismatch {
            path: planned.relative_path.clone(),
            reason: "Copied bytes or SHA-256 did not match the planned source file.".into(),
        });
    }
    Ok(())
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum VerifyMode {
    PrePublishStage,
    PublishedDestination,
}

fn verify_tree_against_entries(
    root: &Path,
    expected_entries: &[ReceiptFileEntry],
    mode: VerifyMode,
    cancel: Option<&AtomicBool>,
) -> Result<(), MigrationError> {
    #[cfg(unix)]
    let pinned = PinnedDir::open_root(root, "verification root")?;
    let access = RootAccess {
        path: root,
        #[cfg(unix)]
        dir: &pinned,
    };
    let mut expected: BTreeMap<&str, &ReceiptFileEntry> = BTreeMap::new();
    for entry in expected_entries {
        expected.insert(entry.relative_path.as_str(), entry);
    }
    let mut found_files: BTreeSet<String> = BTreeSet::new();
    collect_actual_files(&access, "", mode, &mut found_files, cancel)?;

    for rel in &found_files {
        check_cancelled(cancel)?;
        if !expected.contains_key(rel.as_str()) {
            return Err(MigrationError::IntegrityMismatch {
                path: rel.clone(),
                reason: "Unexpected extra file present in migrated tree.".into(),
            });
        }
    }
    for (rel, entry) in expected {
        check_cancelled(cancel)?;
        if !found_files.contains(rel) {
            return Err(MigrationError::PartialCopyDetected {
                path: rel.to_owned(),
                reason: "Expected file is missing from migrated tree.".into(),
            });
        }
        let (len, digest) = hash_regular_file_under(&access, rel, cancel)?;
        if len != entry.bytes || digest != entry.sha256 {
            return Err(MigrationError::IntegrityMismatch {
                path: rel.to_owned(),
                reason: "Staged or destination file size or SHA-256 mismatch.".into(),
            });
        }
    }
    Ok(())
}

fn collect_actual_files(
    root: &RootAccess<'_>,
    rel_dir: &str,
    mode: VerifyMode,
    out: &mut BTreeSet<String>,
    cancel: Option<&AtomicBool>,
) -> Result<(), MigrationError> {
    for name in sorted_dir_names_at(root, rel_dir)? {
        check_cancelled(cancel)?;
        let rel = if rel_dir.is_empty() {
            name.clone()
        } else {
            format!("{rel_dir}/{name}")
        };
        let entry = inspect_ordinary_at(root, &rel, &rel)?;
        if rel_dir.is_empty()
            && ((mode == VerifyMode::PublishedDestination && name == MIGRATION_RECEIPT_FILE)
                || (mode == VerifyMode::PrePublishStage && name == STAGE_LOCK_FILE))
        {
            continue;
        }
        if entry.is_dir {
            collect_actual_files(root, &rel, mode, out, cancel)?;
        } else if entry.is_file {
            if out.len() >= MAX_ENTRIES {
                return Err(MigrationError::LimitExceeded {
                    reason: format!("Migrated tree exceeds {MAX_ENTRIES} entries."),
                });
            }
            out.insert(rel);
        } else {
            return Err(MigrationError::UnsupportedEntry { path: rel });
        }
    }
    Ok(())
}

fn collect_save_digests(root: &Path) -> Result<BTreeMap<String, (u64, String)>, MigrationError> {
    #[cfg(unix)]
    let pinned = PinnedDir::open_root(root, "rollback root")?;
    let access = RootAccess {
        path: root,
        #[cfg(unix)]
        dir: &pinned,
    };
    let mut out = BTreeMap::new();
    let mut entry_count: usize = 0;

    if optional_ordinary_dir_at(&access, INSTANCES_DIR)? {
        for inst in sorted_dir_names_at(&access, INSTANCES_DIR)? {
            let inst_rel = format!("{INSTANCES_DIR}/{inst}");
            let inst_entry = inspect_ordinary_at(&access, &inst_rel, &inst_rel)?;
            if !inst_entry.is_dir {
                continue;
            }
            let game_rel = format!("{inst_rel}/game");
            if optional_ordinary_dir_at(&access, &game_rel)? {
                let saves_rel = format!("{game_rel}/saves");
                if optional_ordinary_dir_at(&access, &saves_rel)? {
                    collect_subtree_digests(&access, &saves_rel, &mut entry_count, &mut out)?;
                }
                let backups_rel = format!("{game_rel}/backups");
                if optional_ordinary_dir_at(&access, &backups_rel)? {
                    collect_subtree_digests(&access, &backups_rel, &mut entry_count, &mut out)?;
                }
                let options_rel = format!("{game_rel}/options.txt");
                if optional_ordinary_file_at(&access, &options_rel)? {
                    if entry_count >= MAX_ENTRIES {
                        return Err(MigrationError::LimitExceeded {
                            reason: format!("Rollback inspection exceeds {MAX_ENTRIES} entries."),
                        });
                    }
                    entry_count += 1;
                    let pair = hash_regular_file_under(&access, &options_rel, None)?;
                    out.insert(options_rel, pair);
                }
            }
        }
    }

    if optional_ordinary_dir_at(&access, WORLD_BACKUPS_DIR)? {
        collect_subtree_digests(&access, WORLD_BACKUPS_DIR, &mut entry_count, &mut out)?;
    }

    if optional_ordinary_dir_at(&access, "players")? {
        for player in sorted_dir_names_at(&access, "players")? {
            let player_rel = format!("players/{player}");
            let player_entry = inspect_ordinary_at(&access, &player_rel, &player_rel)?;
            if !player_entry.is_dir {
                continue;
            }
            let save_rel = format!("{player_rel}/sample-save.json");
            if optional_ordinary_file_at(&access, &save_rel)? {
                if entry_count >= MAX_ENTRIES {
                    return Err(MigrationError::LimitExceeded {
                        reason: format!("Rollback inspection exceeds {MAX_ENTRIES} entries."),
                    });
                }
                entry_count += 1;
                let pair = hash_regular_file_under(&access, &save_rel, None)?;
                out.insert(save_rel, pair);
            }
        }
    }
    Ok(out)
}

fn collect_subtree_digests(
    root: &RootAccess<'_>,
    rel_dir: &str,
    entry_count: &mut usize,
    out: &mut BTreeMap<String, (u64, String)>,
) -> Result<(), MigrationError> {
    if *entry_count >= MAX_ENTRIES {
        return Err(MigrationError::LimitExceeded {
            reason: format!("Rollback inspection exceeds {MAX_ENTRIES} entries."),
        });
    }
    *entry_count += 1;
    for name in sorted_dir_names_at(root, rel_dir)? {
        let rel = format!("{rel_dir}/{name}");
        let entry = inspect_ordinary_at(root, &rel, &rel)?;
        if is_lock_file(&name) {
            continue;
        }
        if entry.is_dir {
            collect_subtree_digests(root, &rel, entry_count, out)?;
        } else if entry.is_file {
            if *entry_count >= MAX_ENTRIES {
                return Err(MigrationError::LimitExceeded {
                    reason: format!("Rollback inspection exceeds {MAX_ENTRIES} entries."),
                });
            }
            *entry_count += 1;
            let pair = hash_regular_file_under(root, &rel, None)?;
            out.insert(rel, pair);
        } else {
            return Err(MigrationError::UnsupportedEntry { path: rel });
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Path safety, filesystem helpers, and OS free-space probes
// ---------------------------------------------------------------------------

fn validate_root_syntax(path: &Path, role: &'static str) -> Result<PathBuf, MigrationError> {
    let raw = path.as_os_str();
    if raw.is_empty() {
        return Err(MigrationError::InvalidPath {
            role,
            reason: "Path is empty.".into(),
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        if raw.as_bytes().contains(&0) {
            return Err(MigrationError::InvalidPath {
                role,
                reason: "Path contains a NUL byte.".into(),
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        if raw.encode_wide().any(|unit| unit == 0) {
            return Err(MigrationError::InvalidPath {
                role,
                reason: "Path contains a NUL code unit.".into(),
            });
        }
    }
    if !path.is_absolute() {
        return Err(MigrationError::InvalidPath {
            role,
            reason: "Path must be absolute.".into(),
        });
    }
    // Path::components normalizes interior "." segments. Inspect the original bytes.
    if path
        .as_os_str()
        .as_encoded_bytes()
        .split(|b| *b == b'/' || (cfg!(windows) && *b == 92))
        .any(|part| part == b"." || part == b"..")
    {
        return Err(MigrationError::InvalidPath {
            role,
            reason: "Path must not contain '.' or '..' traversal segments.".into(),
        });
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        if !matches!(
            path.components().next(),
            Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        ) {
            return Err(MigrationError::InvalidPath {
                role,
                reason: "Windows path must use a local drive prefix (no UNC or device paths)."
                    .into(),
            });
        }
    }
    Ok(path.to_path_buf())
}

fn validate_existing_dir_root(path: &Path, role: &'static str) -> Result<PathBuf, MigrationError> {
    let checked = validate_root_syntax(path, role)?;
    ensure_existing_ancestors_ordinary(&checked, role)?;
    let meta = fs::symlink_metadata(&checked)
        .map_err(|err| io_err("Could not inspect directory", Some(&checked), err))?;
    if is_reparse_or_symlink(&meta) {
        return Err(MigrationError::ReparseLink {
            path: display_path(&checked),
        });
    }
    if !meta.is_dir() {
        return Err(MigrationError::InvalidPath {
            role,
            reason: "Path is not a directory.".into(),
        });
    }
    checked
        .canonicalize()
        .map_err(|err| io_err("Could not resolve canonical directory", Some(&checked), err))
}

fn resolve_dest_parent_for_inventory(
    dest_parent: &Path,
    role: &'static str,
) -> Result<ResolvedDestParent, MigrationError> {
    let checked = validate_root_syntax(dest_parent, role)?;
    ensure_existing_ancestors_ordinary(&checked, role)?;

    let mut missing_suffix: Vec<std::ffi::OsString> = Vec::new();
    let mut cursor = checked;
    loop {
        match fs::symlink_metadata(&cursor) {
            Ok(meta) => {
                if is_reparse_or_symlink(&meta) {
                    return Err(MigrationError::ReparseLink {
                        path: display_path(&cursor),
                    });
                }
                if !meta.is_dir() {
                    return Err(MigrationError::InvalidPath {
                        role,
                        reason: "Path is not a directory.".into(),
                    });
                }
                let existing_canonical = cursor.canonicalize().map_err(|err| {
                    io_err("Could not resolve canonical directory", Some(&cursor), err)
                })?;
                let exists = missing_suffix.is_empty();
                let mut parent_canonical = existing_canonical.clone();
                for part in missing_suffix.iter().rev() {
                    parent_canonical.push(part);
                }
                return Ok(ResolvedDestParent {
                    parent_canonical,
                    space_probe_dir: existing_canonical,
                    exists,
                });
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                let name = match cursor.file_name() {
                    Some(name) if !name.is_empty() => name.to_os_string(),
                    _ => return Err(io_err("Could not inspect directory", Some(&cursor), err)),
                };
                if !cursor.pop() {
                    return Err(io_err("Could not inspect directory", Some(&cursor), err));
                }
                missing_suffix.push(name);
            }
            Err(err) => {
                return Err(io_err("Could not inspect directory", Some(&cursor), err));
            }
        }
    }
}

fn ensure_existing_ancestors_ordinary(
    path: &Path,
    role: &'static str,
) -> Result<(), MigrationError> {
    for ancestor in path.ancestors() {
        if !ancestor.has_root() || ancestor.as_os_str().is_empty() {
            continue;
        }
        match fs::symlink_metadata(ancestor) {
            Ok(meta) if is_reparse_or_symlink(&meta) => {
                return Err(MigrationError::ReparseLink {
                    path: display_path(ancestor),
                });
            }
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(MigrationError::InvalidPath {
                    role,
                    reason: format!("Ancestor is not a directory: {}", display_path(ancestor)),
                });
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) if err.kind() == io::ErrorKind::NotADirectory => {
                return Err(MigrationError::InvalidPath {
                    role,
                    reason: format!("Ancestor is not a directory: {}", display_path(ancestor)),
                });
            }
            Err(err) => {
                return Err(io_err(
                    "Could not inspect path ancestor",
                    Some(ancestor),
                    err,
                ));
            }
        }
    }
    Ok(())
}

fn ensure_destination_absent(destination: &Path) -> Result<(), MigrationError> {
    match fs::symlink_metadata(destination) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Ok(meta) if is_reparse_or_symlink(&meta) => Err(MigrationError::ReparseLink {
            path: display_path(destination),
        }),
        Ok(meta) if meta.is_dir() => {
            let empty = is_dir_empty(destination, &display_path(destination))?;
            let reason = if empty {
                "Destination directory already exists. Supply a new non-existent path for atomic publication."
            } else {
                "Destination already contains data. Stop and choose a new destination or handle existing data explicitly."
            };
            Err(MigrationError::DestinationConflict {
                reason: reason.into(),
            })
        }
        Ok(_) => Err(MigrationError::DestinationConflict {
            reason: "Destination path already exists and is not a directory.".into(),
        }),
        Err(err) => Err(io_err(
            "Could not inspect destination path",
            Some(destination),
            err,
        )),
    }
}

fn check_roots_disjoint(a: &Path, b: &Path) -> Result<(), MigrationError> {
    let a_key = normalized_overlap_key(a);
    let b_key = normalized_overlap_key(b);
    let a_path = Path::new(&a_key);
    let b_path = Path::new(&b_key);
    if a_path == b_path || a_path.starts_with(b_path) || b_path.starts_with(a_path) {
        return Err(MigrationError::OverlappingRoots);
    }
    Ok(())
}

fn normalized_overlap_key(path: &Path) -> String {
    let mut text = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        if let Some(rest) = text.strip_prefix("//?/") {
            text = rest.to_owned();
        }
    }
    let trimmed = text.trim_end_matches('/');
    if cfg!(windows) {
        trimmed.to_ascii_lowercase()
    } else {
        trimmed.to_owned()
    }
}

fn detect_stale_stages(destination_parent: &Path) -> Result<Vec<String>, MigrationError> {
    let mut found = Vec::new();
    for name in sorted_dir_names(destination_parent)? {
        if name.starts_with(STAGE_PREFIX) {
            found.push(name);
        }
    }
    Ok(found)
}

#[derive(Clone, Copy)]
struct EntryInfo {
    is_dir: bool,
    is_file: bool,
    len: u64,
}

struct RootAccess<'a> {
    path: &'a Path,
    #[cfg(unix)]
    dir: &'a PinnedDir,
}

#[cfg(unix)]
struct PinnedDir {
    fd: std::os::fd::OwnedFd,
}

#[cfg(unix)]
struct DirStream(*mut libc::DIR);

#[cfg(unix)]
impl Drop for DirStream {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a valid non-null `DIR*` returned by `fdopendir`.
        unsafe {
            libc::closedir(self.0);
        }
    }
}

#[cfg(unix)]
impl PinnedDir {
    fn open_root(path: &Path, role: &'static str) -> Result<Self, MigrationError> {
        use std::ffi::CString;
        use std::os::fd::FromRawFd;
        use std::os::unix::ffi::OsStrExt;

        let root_c = CString::new("/").expect("static root string has no NUL");
        // SAFETY: constant NUL-terminated path with directory flags.
        let root_fd = unsafe {
            libc::open(
                root_c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if root_fd < 0 {
            return Err(io_err(
                "Could not open filesystem root",
                Some(Path::new("/")),
                io::Error::last_os_error(),
            ));
        }
        // SAFETY: `open` returned a newly owned fd.
        let mut current = Self {
            fd: unsafe { std::os::fd::OwnedFd::from_raw_fd(root_fd) },
        };
        let mut walked = PathBuf::from("/");
        for component in path.components() {
            match component {
                Component::RootDir => continue,
                Component::Normal(part) => {
                    let name =
                        CString::new(part.as_bytes()).map_err(|_| MigrationError::InvalidPath {
                            role,
                            reason: "Path contains a NUL byte.".into(),
                        })?;
                    walked.push(part);
                    current = current.open_subdir_c(&name, &display_path(&walked))?;
                }
                _ => {
                    return Err(MigrationError::InvalidPath {
                        role,
                        reason: "Path contains an unexpected traversal component.".into(),
                    });
                }
            }
        }
        Ok(current)
    }

    fn as_raw_fd(&self) -> std::os::fd::RawFd {
        use std::os::fd::AsRawFd;
        self.fd.as_raw_fd()
    }

    fn open_subdir_c(
        &self,
        name: &std::ffi::CStr,
        display_rel: &str,
    ) -> Result<Self, MigrationError> {
        use std::os::fd::FromRawFd;
        // SAFETY: `self.fd` is a valid directory fd and `name` is NUL-terminated.
        let fd = unsafe {
            libc::openat(
                self.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::ELOOP) {
                return Err(MigrationError::ReparseLink {
                    path: display_rel.to_owned(),
                });
            }
            return Err(io_err(
                "Could not open directory without following links",
                Some(Path::new(display_rel)),
                err,
            ));
        }
        // SAFETY: `openat` returned a newly owned fd.
        Ok(Self {
            fd: unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) },
        })
    }

    fn open_subdir(&self, name: &str, display_rel: &str) -> Result<Self, MigrationError> {
        let c_name = c_component(name, display_rel)?;
        self.open_subdir_c(&c_name, display_rel)
    }

    fn create_subdir_if_absent(
        &self,
        name: &str,
        display_rel: &str,
    ) -> Result<Self, MigrationError> {
        let c_name = c_component(name, display_rel)?;
        // SAFETY: `self.fd` is a valid directory fd and `c_name` is NUL-terminated.
        let rc = unsafe { libc::mkdirat(self.as_raw_fd(), c_name.as_ptr(), 0o700) };
        if rc != 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::EEXIST) {
                return Err(io_err(
                    "Could not create staging subdirectory",
                    Some(Path::new(display_rel)),
                    err,
                ));
            }
        }
        self.open_subdir_c(&c_name, display_rel)
    }

    fn lstat_c(&self, name: &std::ffi::CStr) -> io::Result<libc::stat> {
        let mut stat = std::mem::MaybeUninit::<libc::stat>::zeroed();
        // SAFETY: `self.fd` is a valid dir fd, `name` is NUL-terminated, and
        // `stat` is a properly aligned writable buffer.
        let rc = unsafe {
            libc::fstatat(
                self.as_raw_fd(),
                name.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fstatat` succeeded and initialized `stat`.
        Ok(unsafe { stat.assume_init() })
    }

    fn sorted_names(&self, display_rel: &str) -> Result<Vec<String>, MigrationError> {
        use std::ffi::CStr;
        // SAFETY: duplicate our dir fd so `fdopendir`/`closedir` never closes `self.fd`.
        let dup_fd = unsafe { libc::fcntl(self.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
        if dup_fd < 0 {
            return Err(io_err(
                "Could not duplicate directory handle",
                Some(Path::new(display_rel)),
                io::Error::last_os_error(),
            ));
        }
        // SAFETY: `dup_fd` is a newly owned valid directory fd.
        let raw_dir = unsafe { libc::fdopendir(dup_fd) };
        if raw_dir.is_null() {
            let err = io::Error::last_os_error();
            unsafe {
                libc::close(dup_fd);
            }
            return Err(io_err(
                "Could not read directory",
                Some(Path::new(display_rel)),
                err,
            ));
        }
        let stream = DirStream(raw_dir);
        let mut names = Vec::new();
        loop {
            unsafe {
                clear_errno();
            }
            // SAFETY: `stream.0` is live for the duration of this loop.
            let entry = unsafe { libc::readdir(stream.0) };
            if entry.is_null() {
                let err = io::Error::last_os_error();
                if err.raw_os_error().unwrap_or(0) != 0 {
                    return Err(io_err(
                        "Could not iterate directory",
                        Some(Path::new(display_rel)),
                        err,
                    ));
                }
                break;
            }
            // SAFETY: `entry` is non-null and `d_name` is NUL-terminated.
            let c_name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
            let bytes = c_name.to_bytes();
            if bytes == b"." || bytes == b".." {
                continue;
            }
            let name = std::str::from_utf8(bytes)
                .map_err(|_| MigrationError::ValidationFailed {
                    path: display_rel.to_owned(),
                    reason: "Directory contains a non-UTF-8 filename.".into(),
                })?
                .to_owned();
            names.push(name);
        }
        names.sort();
        Ok(names)
    }

    fn open_file_read(&self, name: &str, display_rel: &str) -> Result<File, MigrationError> {
        let (file, _stat) = self.open_file_with_mode(name, libc::O_RDONLY, display_rel)?;
        Ok(file)
    }

    fn open_file_lock(
        &self,
        name: &str,
        writable: bool,
        display_rel: &str,
    ) -> Result<(File, libc::stat), MigrationError> {
        let mode = if writable {
            libc::O_RDWR
        } else {
            libc::O_RDONLY
        };
        self.open_file_with_mode(name, mode, display_rel)
    }

    fn open_file_with_mode(
        &self,
        name: &str,
        access_mode: libc::c_int,
        display_rel: &str,
    ) -> Result<(File, libc::stat), MigrationError> {
        use std::os::fd::FromRawFd;
        use std::os::unix::fs::MetadataExt;
        let c_name = c_component(name, display_rel)?;
        let stat = self
            .lstat_c(&c_name)
            .map_err(|err| io_err("Could not inspect entry", Some(Path::new(display_rel)), err))?;
        let file_type = stat.st_mode & libc::S_IFMT;
        if file_type == libc::S_IFLNK {
            return Err(MigrationError::ReparseLink {
                path: display_rel.to_owned(),
            });
        }
        if file_type != libc::S_IFREG {
            return Err(MigrationError::UnsupportedEntry {
                path: display_rel.to_owned(),
            });
        }
        // SAFETY: `self.fd` is a valid dir fd and `c_name` is NUL-terminated.
        let fd = unsafe {
            libc::openat(
                self.as_raw_fd(),
                c_name.as_ptr(),
                access_mode | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::ELOOP) {
                return Err(MigrationError::ReparseLink {
                    path: display_rel.to_owned(),
                });
            }
            return Err(io_err(
                "Could not open regular file",
                Some(Path::new(display_rel)),
                err,
            ));
        }
        // SAFETY: `openat` returned a newly owned fd.
        let file = unsafe { File::from_raw_fd(fd) };
        let open_meta = file.metadata().map_err(|err| {
            io_err(
                "Could not inspect open file",
                Some(Path::new(display_rel)),
                err,
            )
        })?;
        if is_reparse_or_symlink(&open_meta) || !open_meta.is_file() {
            return Err(MigrationError::ReparseLink {
                path: display_rel.to_owned(),
            });
        }
        #[allow(clippy::unnecessary_cast)]
        let identity_matches =
            open_meta.dev() == stat.st_dev as u64 && open_meta.ino() == stat.st_ino as u64;
        if !identity_matches {
            return Err(MigrationError::SourceModified {
                path: display_rel.to_owned(),
            });
        }
        if open_meta.ino() == 0
            || !one_link(&file, &open_meta).map_err(|err| {
                io_err(
                    "Could not verify file link count",
                    Some(Path::new(display_rel)),
                    err,
                )
            })?
        {
            return Err(MigrationError::UnsupportedEntry {
                path: display_rel.to_owned(),
            });
        }
        Ok((file, stat))
    }

    fn create_file_new(
        &self,
        name: &str,
        mode: libc::mode_t,
        display_rel: &str,
    ) -> Result<File, MigrationError> {
        use std::os::fd::FromRawFd;
        let c_name = c_component(name, display_rel)?;
        // SAFETY: `self.fd` is a valid dir fd and `c_name` is NUL-terminated.
        #[allow(clippy::unnecessary_cast)]
        let fd = unsafe {
            libc::openat(
                self.as_raw_fd(),
                c_name.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                mode as libc::c_uint,
            )
        };
        if fd < 0 {
            return Err(io_err(
                "Could not create staged file",
                Some(Path::new(display_rel)),
                io::Error::last_os_error(),
            ));
        }
        // SAFETY: `openat` returned a newly owned fd.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    fn sync(&self, display_rel: &str) -> Result<(), MigrationError> {
        // SAFETY: `self.fd` is a live readable directory fd.
        let rc = unsafe { libc::fsync(self.as_raw_fd()) };
        if rc != 0 {
            return Err(io_err(
                "Could not sync staging subdirectory",
                Some(Path::new(display_rel)),
                io::Error::last_os_error(),
            ));
        }
        Ok(())
    }
}

#[cfg(unix)]
fn c_component(name: &str, display_rel: &str) -> Result<std::ffi::CString, MigrationError> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return Err(MigrationError::ValidationFailed {
            path: display_rel.to_owned(),
            reason: "Unsafe path component.".into(),
        });
    }
    std::ffi::CString::new(name).map_err(|_| MigrationError::ValidationFailed {
        path: display_rel.to_owned(),
        reason: "Filename contains a NUL byte.".into(),
    })
}

#[cfg(target_os = "linux")]
unsafe fn clear_errno() {
    *libc::__errno_location() = 0;
}

#[cfg(target_os = "macos")]
unsafe fn clear_errno() {
    *libc::__error() = 0;
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
unsafe fn clear_errno() {}

#[cfg(unix)]
fn open_parent_pinned(
    root: &PinnedDir,
    rel: &str,
) -> Result<(Option<PinnedDir>, String), MigrationError> {
    if !valid_relative_slash_path(rel) {
        return Err(MigrationError::ValidationFailed {
            path: rel.to_owned(),
            reason: "Invalid relative path.".into(),
        });
    }
    let parts: Vec<&str> = rel.split('/').collect();
    if parts.len() == 1 {
        return Ok((None, parts[0].to_owned()));
    }
    let mut walked = parts[0].to_owned();
    let mut current = root.open_subdir(parts[0], &walked)?;
    for part in &parts[1..parts.len() - 1] {
        walked.push('/');
        walked.push_str(part);
        current = current.open_subdir(part, &walked)?;
    }
    Ok((Some(current), parts[parts.len() - 1].to_owned()))
}

#[cfg(unix)]
fn open_dir_pinned_rel(root: &PinnedDir, rel: &str) -> Result<PinnedDir, MigrationError> {
    let mut parts = rel.split('/');
    let first = parts
        .next()
        .ok_or_else(|| MigrationError::ValidationFailed {
            path: rel.to_owned(),
            reason: "Empty relative directory path.".into(),
        })?;
    let mut walked = first.to_owned();
    let mut current = root.open_subdir(first, &walked)?;
    for part in parts {
        walked.push('/');
        walked.push_str(part);
        current = current.open_subdir(part, &walked)?;
    }
    Ok(current)
}

#[cfg(unix)]
fn stat_to_entry_info(stat: &libc::stat, display_rel: &str) -> Result<EntryInfo, MigrationError> {
    let file_type = stat.st_mode & libc::S_IFMT;
    if file_type == libc::S_IFLNK {
        return Err(MigrationError::ReparseLink {
            path: display_rel.to_owned(),
        });
    }
    Ok(EntryInfo {
        is_dir: file_type == libc::S_IFDIR,
        is_file: file_type == libc::S_IFREG,
        len: if stat.st_size >= 0 {
            stat.st_size as u64
        } else {
            0
        },
    })
}

fn sorted_dir_names_at(
    root: &RootAccess<'_>,
    rel_dir: &str,
) -> Result<Vec<String>, MigrationError> {
    #[cfg(unix)]
    {
        if rel_dir.is_empty() {
            root.dir.sorted_names(&display_path(root.path))
        } else {
            let sub = open_dir_pinned_rel(root.dir, rel_dir)?;
            sub.sorted_names(rel_dir)
        }
    }
    #[cfg(not(unix))]
    {
        if rel_dir.is_empty() {
            sorted_dir_names(root.path)
        } else {
            let dir = check_intermediate_dirs_windows(root.path, rel_dir)?;
            sorted_dir_names(&dir)
        }
    }
}

#[cfg(not(unix))]
fn check_intermediate_dirs_windows(root: &Path, rel: &str) -> Result<PathBuf, MigrationError> {
    if !valid_relative_slash_path(rel) {
        return Err(MigrationError::ValidationFailed {
            path: rel.to_owned(),
            reason: "Invalid relative path.".into(),
        });
    }
    let mut current = root.to_path_buf();
    let mut walked = String::new();
    for part in rel.split('/') {
        if !walked.is_empty() {
            walked.push('/');
        }
        walked.push_str(part);
        current.push(part);
        let meta = inspect_ordinary(&current, &walked)?;
        if !meta.is_dir() {
            return Err(MigrationError::UnsupportedEntry { path: walked });
        }
    }
    Ok(current)
}

#[cfg(not(unix))]
fn check_parent_and_leaf_windows(root: &Path, rel: &str) -> Result<PathBuf, MigrationError> {
    if !valid_relative_slash_path(rel) {
        return Err(MigrationError::ValidationFailed {
            path: rel.to_owned(),
            reason: "Invalid relative path.".into(),
        });
    }
    let mut current = root.to_path_buf();
    let parts: Vec<&str> = rel.split('/').collect();
    let mut walked = String::new();
    for part in &parts[..parts.len() - 1] {
        if !walked.is_empty() {
            walked.push('/');
        }
        walked.push_str(part);
        current.push(part);
        let meta = inspect_ordinary(&current, &walked)?;
        if !meta.is_dir() {
            return Err(MigrationError::UnsupportedEntry { path: walked });
        }
    }
    current.push(parts[parts.len() - 1]);
    Ok(current)
}

fn inspect_ordinary_at(
    root: &RootAccess<'_>,
    rel: &str,
    display_rel: &str,
) -> Result<EntryInfo, MigrationError> {
    #[cfg(unix)]
    {
        let (parent, leaf) = open_parent_pinned(root.dir, rel)?;
        let dir = parent.as_ref().unwrap_or(root.dir);
        let c_leaf = c_component(&leaf, display_rel)?;
        let stat = dir
            .lstat_c(&c_leaf)
            .map_err(|err| io_err("Could not inspect entry", Some(Path::new(display_rel)), err))?;
        stat_to_entry_info(&stat, display_rel)
    }
    #[cfg(not(unix))]
    {
        let abs = check_parent_and_leaf_windows(root.path, rel)?;
        let meta = inspect_ordinary(&abs, display_rel)?;
        Ok(EntryInfo {
            is_dir: meta.is_dir(),
            is_file: meta.is_file(),
            len: meta.len(),
        })
    }
}

fn optional_ordinary_entry_at(
    root: &RootAccess<'_>,
    rel: &str,
) -> Result<Option<EntryInfo>, MigrationError> {
    #[cfg(unix)]
    {
        let (parent, leaf) = open_parent_pinned(root.dir, rel)?;
        let dir = parent.as_ref().unwrap_or(root.dir);
        let c_leaf = c_component(&leaf, rel)?;
        match dir.lstat_c(&c_leaf) {
            Ok(stat) => stat_to_entry_info(&stat, rel).map(Some),
            Err(err) if err.raw_os_error() == Some(libc::ENOENT) => Ok(None),
            Err(err) => Err(io_err("Could not inspect entry", Some(Path::new(rel)), err)),
        }
    }
    #[cfg(not(unix))]
    {
        let abs = check_parent_and_leaf_windows(root.path, rel)?;
        match fs::symlink_metadata(&abs) {
            Ok(meta) if is_reparse_or_symlink(&meta) => Err(MigrationError::ReparseLink {
                path: rel.to_owned(),
            }),
            Ok(meta) => Ok(Some(EntryInfo {
                is_dir: meta.is_dir(),
                is_file: meta.is_file(),
                len: meta.len(),
            })),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(io_err("Could not inspect entry", Some(Path::new(rel)), err)),
        }
    }
}

fn optional_ordinary_dir_at(root: &RootAccess<'_>, rel: &str) -> Result<bool, MigrationError> {
    Ok(optional_ordinary_entry_at(root, rel)?.is_some_and(|entry| entry.is_dir))
}

fn optional_ordinary_file_at(root: &RootAccess<'_>, rel: &str) -> Result<bool, MigrationError> {
    Ok(optional_ordinary_entry_at(root, rel)?.is_some_and(|entry| entry.is_file))
}

fn has_ordinary_file_at(root: &RootAccess<'_>, rel: &str) -> Result<bool, MigrationError> {
    match optional_ordinary_entry_at(root, rel)? {
        Some(entry) if entry.is_file => Ok(true),
        Some(_) => Err(MigrationError::UnsupportedEntry {
            path: rel.to_owned(),
        }),
        None => Ok(false),
    }
}

fn open_regular_read_under(root: &RootAccess<'_>, rel: &str) -> Result<File, MigrationError> {
    #[cfg(unix)]
    {
        let (parent, leaf) = open_parent_pinned(root.dir, rel)?;
        let dir = parent.as_ref().unwrap_or(root.dir);
        dir.open_file_read(&leaf, rel)
    }
    #[cfg(not(unix))]
    {
        let abs = check_parent_and_leaf_windows(root.path, rel)?;
        open_regular_read(&abs, rel)
    }
}

fn read_regular_bounded_at(
    root: &RootAccess<'_>,
    rel: &str,
    limit: u64,
) -> Result<Vec<u8>, MigrationError> {
    let file = open_regular_read_under(root, rel)?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| io_err("Could not read file", Some(Path::new(rel)), err))?;
    if bytes.len() as u64 > limit {
        return Err(MigrationError::LimitExceeded {
            reason: format!("{rel} exceeds the {limit} byte metadata limit."),
        });
    }
    Ok(bytes)
}

#[cfg(test)]
type HashReadHook = Box<dyn FnMut(&str)>;

#[cfg(test)]
thread_local! {
    static TEST_AFTER_HASH_READ: std::cell::RefCell<Option<HashReadHook>> = const { std::cell::RefCell::new(None) };
}

fn hash_regular_file_under(
    root: &RootAccess<'_>,
    rel: &str,
    cancel: Option<&AtomicBool>,
) -> Result<(u64, String), MigrationError> {
    let mut file = open_regular_read_under(root, rel)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; COPY_BUFFER_BYTES];
    let mut len: u64 = 0;
    loop {
        check_cancelled(cancel)?;
        let n = file
            .read(&mut buf)
            .map_err(|err| io_err("Could not hash file", Some(Path::new(rel)), err))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        #[cfg(test)]
        TEST_AFTER_HASH_READ.with(|slot| {
            if let Some(hook) = slot.borrow_mut().as_mut() {
                hook(rel);
            }
        });
        len = len
            .checked_add(n as u64)
            .ok_or_else(|| MigrationError::LimitExceeded {
                reason: "File size overflowed during hashing.".into(),
            })?;
    }
    Ok((len, format!("{:x}", hasher.finalize())))
}

fn create_file_new_under(
    root: &RootAccess<'_>,
    rel: &str,
    #[cfg(unix)] mode: libc::mode_t,
) -> Result<File, MigrationError> {
    #[cfg(unix)]
    {
        let (parent, leaf) = open_parent_pinned(root.dir, rel)?;
        let dir = parent.as_ref().unwrap_or(root.dir);
        dir.create_file_new(&leaf, mode, rel)
    }
    #[cfg(not(unix))]
    {
        let abs = check_parent_and_leaf_windows(root.path, rel)?;
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&abs)
            .map_err(|err| io_err("Could not create staged file", Some(Path::new(rel)), err))
    }
}

fn create_stage_dir_all_under(
    stage_root: &RootAccess<'_>,
    rel_dir: &str,
) -> Result<(), MigrationError> {
    if !valid_relative_slash_path(rel_dir) {
        return Err(MigrationError::InvalidPath {
            role: "staging target",
            reason: "Unexpected path component in staging target.".into(),
        });
    }
    #[cfg(unix)]
    {
        let mut parts = rel_dir.split('/');
        let first = parts.next().ok_or_else(|| MigrationError::InvalidPath {
            role: "staging target",
            reason: "Empty staging directory path.".into(),
        })?;
        let mut walked = first.to_owned();
        let mut current = stage_root.dir.create_subdir_if_absent(first, &walked)?;
        for part in parts {
            walked.push('/');
            walked.push_str(part);
            current = current.create_subdir_if_absent(part, &walked)?;
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let target_dir = stage_root.path.join(join_slash_relative(rel_dir));
        create_stage_dir_all(stage_root.path, &target_dir)
    }
}

fn sync_stage_subdirs_bottom_up(
    stage_root: &RootAccess<'_>,
    directories: &[String],
    files: &[PlannedFile],
) -> Result<(), MigrationError> {
    #[cfg(unix)]
    {
        let mut all_dirs: BTreeSet<String> = BTreeSet::new();
        for dir in directories {
            let mut walked = String::new();
            for part in dir.split('/') {
                if !walked.is_empty() {
                    walked.push('/');
                }
                walked.push_str(part);
                all_dirs.insert(walked.clone());
            }
        }
        for file in files {
            if let Some((parent, _)) = file.relative_path.rsplit_once('/') {
                let mut walked = String::new();
                for part in parent.split('/') {
                    if !walked.is_empty() {
                        walked.push('/');
                    }
                    walked.push_str(part);
                    all_dirs.insert(walked.clone());
                }
            }
        }
        let mut ordered: Vec<String> = all_dirs.into_iter().collect();
        ordered.sort_by(|a, b| {
            b.matches('/')
                .count()
                .cmp(&a.matches('/').count())
                .then_with(|| b.cmp(a))
        });
        for dir_rel in ordered {
            let dir = open_dir_pinned_rel(stage_root.dir, &dir_rel)?;
            dir.sync(&dir_rel)?;
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (stage_root, directories, files);
    }
    Ok(())
}

#[cfg(windows)]
struct WindowsFileInfo {
    identity: FileIdentity,
    is_single_regular: bool,
}

#[cfg(windows)]
fn windows_file_info(file: &File) -> io::Result<WindowsFileInfo> {
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    struct ByHandleFileInformation {
        dw_file_attributes: u32,
        ft_creation_time: [u32; 2],
        ft_last_access_time: [u32; 2],
        ft_last_write_time: [u32; 2],
        dw_volume_serial_number: u32,
        n_file_size_high: u32,
        n_file_size_low: u32,
        n_number_of_links: u32,
        n_file_index_high: u32,
        n_file_index_low: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(
            h_file: *mut std::ffi::c_void,
            lp_file_information: *mut ByHandleFileInformation,
        ) -> i32;
    }
    let mut info = std::mem::MaybeUninit::<ByHandleFileInformation>::zeroed();
    // SAFETY: `file` is a live handle and `info` matches the 52-byte Win32
    // `BY_HANDLE_FILE_INFORMATION` layout.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle().cast(), info.as_mut_ptr()) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `GetFileInformationByHandle` succeeded and initialized `info`.
    let info = unsafe { info.assume_init() };
    Ok(WindowsFileInfo {
        identity: FileIdentity {
            volume_serial: info.dw_volume_serial_number,
            file_index_high: info.n_file_index_high,
            file_index_low: info.n_file_index_low,
        },
        is_single_regular: info.n_number_of_links == 1
            && info.dw_file_attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
            && info.dw_file_attributes & FILE_ATTRIBUTE_DIRECTORY == 0,
    })
}

fn one_link(file: &File, meta: &Metadata) -> io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = file;
        Ok(meta.nlink() == 1)
    }
    #[cfg(windows)]
    {
        let _ = meta;
        Ok(windows_file_info(file)?.is_single_regular)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (file, meta);
        Ok(true)
    }
}

#[cfg(not(unix))]
fn inspect_ordinary(path: &Path, display_rel: &str) -> Result<Metadata, MigrationError> {
    let meta = fs::symlink_metadata(path)
        .map_err(|err| io_err("Could not inspect entry", Some(Path::new(display_rel)), err))?;
    if is_reparse_or_symlink(&meta) {
        return Err(MigrationError::ReparseLink {
            path: display_rel.to_owned(),
        });
    }
    Ok(meta)
}

fn is_reparse_or_symlink(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

fn is_dir_empty(dir: &Path, display_rel: &str) -> Result<bool, MigrationError> {
    let mut entries = fs::read_dir(dir).map_err(|err| {
        io_err(
            "Could not read directory",
            Some(Path::new(display_rel)),
            err,
        )
    })?;
    match entries.next() {
        None => Ok(true),
        Some(Ok(_)) => Ok(false),
        Some(Err(err)) => Err(io_err(
            "Could not iterate directory",
            Some(Path::new(display_rel)),
            err,
        )),
    }
}

fn sorted_dir_names(dir: &Path) -> Result<Vec<String>, MigrationError> {
    let mut names = Vec::new();
    for entry in
        fs::read_dir(dir).map_err(|err| io_err("Could not read directory", Some(dir), err))?
    {
        let entry = entry.map_err(|err| io_err("Could not iterate directory", Some(dir), err))?;
        let name =
            entry
                .file_name()
                .into_string()
                .map_err(|_| MigrationError::ValidationFailed {
                    path: display_path(dir),
                    reason: "Directory contains a non-UTF-8 filename.".into(),
                })?;
        names.push(name);
    }
    names.sort();
    Ok(names)
}

#[cfg(not(unix))]
fn open_regular_read(abs: &Path, rel: &str) -> Result<File, MigrationError> {
    let meta = inspect_ordinary(abs, rel)?;
    if !meta.is_file() {
        return Err(MigrationError::UnsupportedEntry {
            path: rel.to_owned(),
        });
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options
        .open(abs)
        .map_err(|err| io_err("Could not open regular file", Some(Path::new(rel)), err))?;
    let open_meta = file
        .metadata()
        .map_err(|err| io_err("Could not inspect open file", Some(Path::new(rel)), err))?;
    if is_reparse_or_symlink(&open_meta) || !open_meta.is_file() {
        return Err(MigrationError::ReparseLink {
            path: rel.to_owned(),
        });
    }
    if !one_link(&file, &open_meta).map_err(|err| {
        io_err(
            "Could not verify file link count",
            Some(Path::new(rel)),
            err,
        )
    })? {
        return Err(MigrationError::UnsupportedEntry {
            path: rel.to_owned(),
        });
    }
    Ok(file)
}

fn write_new_synced_file_at(
    root: &RootAccess<'_>,
    rel: &str,
    bytes: &[u8],
) -> Result<(), MigrationError> {
    let mut file = create_file_new_under(
        root,
        rel,
        #[cfg(unix)]
        0o600,
    )?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|err| io_err("Could not write and sync file", Some(Path::new(rel)), err))
}

fn create_private_dir(path: &Path) -> Result<(), MigrationError> {
    #[cfg(unix)]
    let created = {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)
    };
    #[cfg(not(unix))]
    let created = fs::create_dir(path);
    created.map_err(|err| io_err("Could not create staging directory", Some(path), err))
}

#[cfg(not(unix))]
fn create_stage_dir_all(stage_root: &Path, target: &Path) -> Result<(), MigrationError> {
    let rel = target
        .strip_prefix(stage_root)
        .map_err(|_| MigrationError::InvalidPath {
            role: "staging target",
            reason: "Target escapes staging directory.".into(),
        })?;
    let mut current = stage_root.to_path_buf();
    for component in rel.components() {
        let Component::Normal(part) = component else {
            return Err(MigrationError::InvalidPath {
                role: "staging target",
                reason: "Unexpected path component in staging target.".into(),
            });
        };
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(meta) if is_reparse_or_symlink(&meta) => {
                return Err(MigrationError::ReparseLink {
                    path: display_path(&current),
                });
            }
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(MigrationError::DestinationConflict {
                    reason: "Staging path collides with a non-directory entry.".into(),
                });
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                create_private_dir(&current)?;
            }
            Err(err) => {
                return Err(io_err(
                    "Could not inspect staging directory",
                    Some(&current),
                    err,
                ));
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn move_file_ex_no_replace(stage: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(
            lp_existing_file_name: *const u16,
            lp_new_file_name: *const u16,
            dw_flags: u32,
        ) -> i32;
    }
    let mut src_wide: Vec<u16> = stage.as_os_str().encode_wide().collect();
    src_wide.push(0);
    let mut dst_wide: Vec<u16> = destination.as_os_str().encode_wide().collect();
    dst_wide.push(0);
    // Flags = 0: never pass MOVEFILE_REPLACE_EXISTING so Windows refuses to
    // replace any existing file, symlink, reparse point, or directory.
    // SAFETY: both buffers are live NUL-terminated UTF-16 slices.
    if unsafe { MoveFileExW(src_wide.as_ptr(), dst_wide.as_ptr(), 0) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(windows)]
fn atomic_publish_directory_windows_with(
    stage: &Path,
    destination: &Path,
    retry: Option<(&MigrationReceipt, Option<&AtomicBool>)>,
    mut publish: impl FnMut() -> io::Result<()>,
    mut pause: impl FnMut(),
) -> Result<(), MigrationError> {
    let Err(mut err) = publish() else {
        return Ok(());
    };
    // A transient reader may deny directory renames. Retry once, only for a
    // fully verified migration, without weakening no-replace semantics.
    if matches!(
        err.raw_os_error(),
        Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
    ) {
        if let Some((expected, cancel)) = retry {
            ensure_destination_absent(destination)?;
            pause();
            check_cancelled(cancel)?;
            if verify_migrated_destination_with_cancel(stage, cancel)? != *expected {
                return Err(MigrationError::SourceModified {
                    path: "staging receipt".into(),
                });
            }
            check_cancelled(cancel)?;
            ensure_destination_absent(destination)?;
            let Err(second) = publish() else {
                return Ok(());
            };
            err = second;
        }
    }
    if matches!(fs::symlink_metadata(destination), Ok(meta) if is_reparse_or_symlink(&meta)) {
        return Err(MigrationError::ReparseLink {
            path: display_path(destination),
        });
    }
    match err.raw_os_error() {
        Some(ERROR_FILE_EXISTS) | Some(ERROR_ALREADY_EXISTS) | Some(ERROR_DIR_NOT_EMPTY) => {
            Err(MigrationError::DestinationConflict {
                reason: "Destination appeared concurrently during atomic rename.".into(),
            })
        }
        Some(ERROR_ACCESS_DENIED) if fs::symlink_metadata(destination).is_ok() => {
            Err(MigrationError::DestinationConflict {
                reason: "Destination appeared concurrently during atomic rename.".into(),
            })
        }
        _ => Err(io_err(
            "Could not atomically publish migrated library",
            Some(destination),
            err,
        )),
    }
}

fn atomic_publish_directory(
    destination_parent: &Path,
    stage_name: &str,
    stage: &Path,
    destination: &Path,
    retry: Option<(&MigrationReceipt, Option<&AtomicBool>)>,
) -> Result<(), MigrationError> {
    #[cfg(not(windows))]
    let _ = retry;
    #[cfg(windows)]
    {
        let _ = (destination_parent, stage_name);
        atomic_publish_directory_windows_with(
            stage,
            destination,
            retry,
            || move_file_ex_no_replace(stage, destination),
            || std::thread::sleep(std::time::Duration::from_millis(100)),
        )
    }

    #[cfg(target_os = "linux")]
    {
        const RENAME_NOREPLACE: libc::c_uint = 1;
        let _ = stage;
        let dest_leaf = destination
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| MigrationError::InvalidPath {
                role: "destination",
                reason: "Destination leaf name is not valid UTF-8.".into(),
            })?;
        let parent_dir = PinnedDir::open_root(destination_parent, "destination parent")?;
        let src_c = c_component(stage_name, stage_name)?;
        let dst_c = c_component(dest_leaf, dest_leaf)?;
        // SAFETY: `parent_dir` is a live directory fd, both names are
        // NUL-terminated, and `RENAME_NOREPLACE` forbids overwriting any
        // existing destination including an empty directory.
        let rc = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                parent_dir.as_raw_fd(),
                src_c.as_ptr(),
                parent_dir.as_raw_fd(),
                dst_c.as_ptr(),
                RENAME_NOREPLACE,
            )
        };
        if rc == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if matches!(fs::symlink_metadata(destination), Ok(meta) if is_reparse_or_symlink(&meta)) {
            return Err(MigrationError::ReparseLink {
                path: display_path(destination),
            });
        }
        match err.raw_os_error() {
            Some(libc::EEXIST) | Some(libc::ENOTEMPTY) | Some(libc::ENOTDIR)
            | Some(libc::EISDIR) => Err(MigrationError::DestinationConflict {
                reason: "Destination appeared concurrently during atomic no-replace rename.".into(),
            }),
            Some(libc::ENOSYS) | Some(libc::EINVAL) | Some(libc::EOPNOTSUPP) => Err(
                MigrationError::Io {
                    context: "Atomic no-replace directory publish is unsupported on this kernel or filesystem",
                    path: Some(display_path(destination)),
                    message: err.to_string(),
                },
            ),
            _ => Err(io_err(
                "Could not atomically publish migrated library",
                Some(destination),
                err,
            )),
        }
    }

    #[cfg(target_os = "macos")]
    {
        const RENAME_EXCL: libc::c_uint = 0x0000_0004;
        extern "C" {
            fn renameatx_np(
                fromfd: libc::c_int,
                from: *const libc::c_char,
                tofd: libc::c_int,
                to: *const libc::c_char,
                flags: libc::c_uint,
            ) -> libc::c_int;
        }
        let _ = stage;
        let dest_leaf = destination
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| MigrationError::InvalidPath {
                role: "destination",
                reason: "Destination leaf name is not valid UTF-8.".into(),
            })?;
        let parent_dir = PinnedDir::open_root(destination_parent, "destination parent")?;
        let src_c = c_component(stage_name, stage_name)?;
        let dst_c = c_component(dest_leaf, dest_leaf)?;
        // SAFETY: `parent_dir` is a live directory fd, both names are
        // NUL-terminated, and `RENAME_EXCL` forbids replacing any existing entry.
        let rc = unsafe {
            renameatx_np(
                parent_dir.as_raw_fd(),
                src_c.as_ptr(),
                parent_dir.as_raw_fd(),
                dst_c.as_ptr(),
                RENAME_EXCL,
            )
        };
        if rc == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if matches!(fs::symlink_metadata(destination), Ok(meta) if is_reparse_or_symlink(&meta)) {
            return Err(MigrationError::ReparseLink {
                path: display_path(destination),
            });
        }
        match err.raw_os_error() {
            Some(libc::EEXIST)
            | Some(libc::ENOTEMPTY)
            | Some(libc::ENOTDIR)
            | Some(libc::EISDIR) => Err(MigrationError::DestinationConflict {
                reason: "Destination appeared concurrently during atomic no-replace rename.".into(),
            }),
            Some(libc::ENOTSUP) | Some(libc::EINVAL) | Some(libc::ENOSYS) => {
                Err(MigrationError::Io {
                    context:
                        "Atomic no-replace directory publish is unsupported on this filesystem",
                    path: Some(display_path(destination)),
                    message: err.to_string(),
                })
            }
            _ => Err(io_err(
                "Could not atomically publish migrated library",
                Some(destination),
                err,
            )),
        }
    }

    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = (destination_parent, stage_name, stage);
        Err(MigrationError::Io {
            context: "Atomic no-replace directory publish is unsupported on this platform",
            path: Some(display_path(destination)),
            message: "Platform lacks RENAME_NOREPLACE/RENAME_EXCL primitive; failing closed."
                .into(),
        })
    }
}

fn sync_directory_best_effort(dir: &Path, context: &'static str) -> Result<(), MigrationError> {
    #[cfg(unix)]
    {
        let pinned = PinnedDir::open_root(dir, "directory sync")?;
        // SAFETY: `pinned` owns a live readable directory fd opened with
        // O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC at every component.
        let rc = unsafe { libc::fsync(pinned.as_raw_fd()) };
        if rc != 0 {
            return Err(io_err(context, Some(dir), io::Error::last_os_error()));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (dir, context);
    }
    Ok(())
}

#[cfg(windows)]
fn os_available_space(existing_dir: &Path) -> io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available_to_caller: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }

    let mut wide: Vec<u16> = existing_dir.as_os_str().encode_wide().collect();
    wide.push(0);
    let mut free_available: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    // SAFETY: `wide` is NUL-terminated UTF-16 and all output pointers reference
    // live stack-allocated `u64` values for the duration of the call.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free_available,
            &mut total,
            &mut total_free,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(free_available)
}

#[cfg(unix)]
fn unix_statvfs_block_size(frsize: u64, bsize: u64) -> u64 {
    if frsize > 0 {
        frsize
    } else {
        bsize
    }
}

#[cfg(unix)]
fn os_available_space(existing_dir: &Path) -> io::Result<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let c_path = CString::new(existing_dir.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Path contains NUL byte"))?;
    // SAFETY: `c_path` is a valid NUL-terminated path and `stat` is a zeroed
    // `libc::statvfs` struct populated by the kernel on success.
    unsafe {
        let mut stat: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c_path.as_ptr(), &mut stat) != 0 {
            return Err(io::Error::last_os_error());
        }
        #[allow(clippy::unnecessary_cast)]
        let block_size = unix_statvfs_block_size(stat.f_frsize as u64, stat.f_bsize as u64);
        #[allow(clippy::unnecessary_cast)]
        let available = (stat.f_bavail as u64).saturating_mul(block_size);
        Ok(available)
    }
}

#[cfg(not(any(windows, unix)))]
fn os_available_space(_existing_dir: &Path) -> io::Result<u64> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Free-space probing is unsupported on this platform.",
    ))
}

#[cfg(windows)]
fn os_cluster_size(existing_dir: &Path) -> io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceW(
            lp_root_path_name: *const u16,
            lp_sectors_per_cluster: *mut u32,
            lp_bytes_per_sector: *mut u32,
            lp_number_of_free_clusters: *mut u32,
            lp_total_number_of_clusters: *mut u32,
        ) -> i32;
    }

    let raw = existing_dir.to_string_lossy();
    let trimmed = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let root = if trimmed.len() >= 3
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':'
        && (trimmed.as_bytes()[2] == b'\\' || trimmed.as_bytes()[2] == b'/')
    {
        format!("{}:\\", &trimmed[..1])
    } else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Could not determine local Windows volume root for cluster size query.",
        ));
    };
    let mut wide: Vec<u16> = std::ffi::OsStr::new(&root).encode_wide().collect();
    wide.push(0);
    let mut sectors_per_cluster: u32 = 0;
    let mut bytes_per_sector: u32 = 0;
    let mut free_clusters: u32 = 0;
    let mut total_clusters: u32 = 0;
    // SAFETY: `wide` is NUL-terminated UTF-16 and all output pointers reference
    // live stack-allocated `u32` values for the duration of the call.
    let ok = unsafe {
        GetDiskFreeSpaceW(
            wide.as_ptr(),
            &mut sectors_per_cluster,
            &mut bytes_per_sector,
            &mut free_clusters,
            &mut total_clusters,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let cluster = u64::from(sectors_per_cluster).saturating_mul(u64::from(bytes_per_sector));
    if cluster == 0 {
        return Err(io::Error::other("Volume reported a zero cluster size."));
    }
    Ok(cluster.max(DEFAULT_ALLOCATION_BLOCK_BYTES))
}

#[cfg(unix)]
fn os_cluster_size(existing_dir: &Path) -> io::Result<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let c_path = CString::new(existing_dir.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Path contains NUL byte"))?;
    // SAFETY: `c_path` is a valid NUL-terminated path and `stat` is a zeroed
    // `libc::statvfs` struct populated by the kernel on success.
    unsafe {
        let mut stat: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c_path.as_ptr(), &mut stat) != 0 {
            return Err(io::Error::last_os_error());
        }
        #[allow(clippy::unnecessary_cast)]
        let block_size = unix_statvfs_block_size(stat.f_frsize as u64, stat.f_bsize as u64);
        Ok(block_size.max(DEFAULT_ALLOCATION_BLOCK_BYTES))
    }
}

#[cfg(not(any(windows, unix)))]
fn os_cluster_size(_existing_dir: &Path) -> io::Result<u64> {
    Ok(DEFAULT_ALLOCATION_BLOCK_BYTES)
}

fn check_cancelled(cancel: Option<&AtomicBool>) -> Result<(), MigrationError> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        Err(MigrationError::Cancelled)
    } else {
        Ok(())
    }
}

fn round_up_block(bytes: u64, block_bytes: u64) -> u64 {
    if bytes == 0 {
        return 0;
    }
    let block = block_bytes.max(DEFAULT_ALLOCATION_BLOCK_BYTES);
    let rem = bytes % block;
    if rem == 0 {
        bytes
    } else {
        bytes.saturating_add(block - rem)
    }
}

fn parse_canonical_v4_uuid(value: &str) -> Option<Uuid> {
    let id = Uuid::parse_str(value).ok()?;
    if id.get_version() == Some(Version::Random) && id.hyphenated().to_string() == value {
        Some(id)
    } else {
        None
    }
}

fn valid_world_dir_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 255
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\'])
        && !name.chars().any(|c| {
            c.is_control()
                || matches!(
                    c,
                    '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                )
        })
}

fn valid_relative_slash_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.ends_with('/')
        && !path.contains('\\')
        && !path.contains('\0')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

#[cfg(not(unix))]
fn join_slash_relative(rel: &str) -> PathBuf {
    let mut path = PathBuf::new();
    for part in rel.split('/') {
        path.push(part);
    }
    path
}

fn display_path(path: &Path) -> String {
    if path.is_absolute() {
        match path.file_name().and_then(|name| name.to_str()) {
            Some(leaf) if !leaf.is_empty() => format!("<redacted>/{leaf}"),
            _ => "<redacted>".to_owned(),
        }
    } else {
        path.to_string_lossy().into_owned()
    }
}

fn io_err(context: &'static str, path: Option<&Path>, err: io::Error) -> MigrationError {
    MigrationError::Io {
        context,
        path: path.map(display_path),
        message: err.to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_inventory_digest(
    include_shared_caches: bool,
    has_personal_library: bool,
    has_fixture_store: bool,
    has_game_files: bool,
    has_metadata_cache: bool,
    has_managed_runtimes: bool,
    lock_files_found: &[String],
    directories: &[String],
    files: &[PlannedFile],
    excluded: &[ExcludedEntry],
) -> String {
    let mut hasher = Sha256::new();
    for flag in [
        include_shared_caches,
        has_personal_library,
        has_fixture_store,
        has_game_files,
        has_metadata_cache,
        has_managed_runtimes,
    ] {
        hasher.update([u8::from(flag)]);
    }
    hasher.update(b"locks\0");
    for lock in lock_files_found {
        hasher.update(lock.as_bytes());
        hasher.update([0]);
    }
    hasher.update(b"dirs\0");
    for dir in directories {
        hasher.update(dir.as_bytes());
        hasher.update([0]);
    }
    hasher.update(b"files\0");
    for file in files {
        hasher.update(file.relative_path.as_bytes());
        hasher.update([0]);
        hasher.update(file.bytes.to_le_bytes());
        hasher.update(file.sha256.as_bytes());
        hasher.update([0xff]);
    }
    hasher.update(b"excluded\0");
    for entry in excluded {
        hasher.update(entry.relative_path.as_bytes());
        hasher.update([0]);
        hasher.update(entry.bytes.to_le_bytes());
        let reason_tag: u8 = match entry.reason {
            ExcludedReason::LockFile => 1,
            ExcludedReason::VaultOrAuth => 2,
            ExcludedReason::LegacyPlayback => 3,
            ExcludedReason::ProtectedHostState => 4,
            ExcludedReason::MalformedOptionalPreference => 5,
            ExcludedReason::SkippedInstanceView => 6,
        };
        hasher.update([reason_tag]);
    }
    format!("{:x}", hasher.finalize())
}

fn first_string_diff(expected: &[String], actual: &[String]) -> Option<String> {
    let exp_set: BTreeSet<&str> = expected.iter().map(String::as_str).collect();
    let act_set: BTreeSet<&str> = actual.iter().map(String::as_str).collect();
    exp_set
        .symmetric_difference(&act_set)
        .next()
        .map(|s| (*s).to_owned())
}

fn first_planned_diff(expected: &[PlannedFile], actual: &[PlannedFile]) -> Option<String> {
    let exp_map: BTreeMap<&str, &PlannedFile> = expected
        .iter()
        .map(|f| (f.relative_path.as_str(), f))
        .collect();
    let act_map: BTreeMap<&str, &PlannedFile> = actual
        .iter()
        .map(|f| (f.relative_path.as_str(), f))
        .collect();
    for (k, v) in &exp_map {
        match act_map.get(k) {
            Some(other) if other.bytes == v.bytes && other.sha256 == v.sha256 => {}
            _ => return Some((*k).to_owned()),
        }
    }
    for k in act_map.keys() {
        if !exp_map.contains_key(k) {
            return Some((*k).to_owned());
        }
    }
    None
}

fn first_excluded_diff(expected: &[ExcludedEntry], actual: &[ExcludedEntry]) -> Option<String> {
    let exp_map: BTreeMap<&str, &ExcludedEntry> = expected
        .iter()
        .map(|e| (e.relative_path.as_str(), e))
        .collect();
    let act_map: BTreeMap<&str, &ExcludedEntry> = actual
        .iter()
        .map(|e| (e.relative_path.as_str(), e))
        .collect();
    for (k, v) in &exp_map {
        if act_map.get(k) != Some(v) {
            return Some((*k).to_owned());
        }
    }
    for k in act_map.keys() {
        if !exp_map.contains_key(k) {
            return Some((*k).to_owned());
        }
    }
    None
}

fn compute_manifest_sha256(files: &[ReceiptFileEntry]) -> String {
    let mut ordered: Vec<&ReceiptFileEntry> = files.iter().collect();
    ordered.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    let mut hasher = Sha256::new();
    for entry in ordered {
        hasher.update(entry.relative_path.as_bytes());
        hasher.update([0]);
        hasher.update(entry.bytes.to_le_bytes());
        hasher.update(entry.sha256.as_bytes());
        hasher.update([0xff]);
    }
    format!("{:x}", hasher.finalize())
}

// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_root() -> tempfile::TempDir {
        let base = std::env::temp_dir().canonicalize().unwrap();
        tempfile::tempdir_in(base).unwrap()
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    fn confirmed_options() -> MigrationOptions {
        MigrationOptions {
            user_confirmed: true,
            space_margin_bytes: 0,
            include_shared_caches: true,
            expected_inventory_digest: None,
            cancel: None,
        }
    }

    fn default_cluster(_: &Path) -> io::Result<u64> {
        Ok(DEFAULT_ALLOCATION_BLOCK_BYTES)
    }

    fn seed_synthetic_gpui_root(root: &Path) -> (Uuid, Uuid) {
        let local_id = Uuid::new_v4();
        let imported_id = Uuid::new_v4();
        let server_id = Uuid::new_v4();
        let folder_id = Uuid::new_v4();
        let targets_rev = Uuid::new_v4();
        let folder_rev = Uuid::new_v4();

        let profiles = json!({
            "version": 1,
            "profiles": [
                {
                    "id": local_id,
                    "name": "Local survival",
                    "version": "26.3",
                    "memoryMiB": 2048,
                    "windowWidth": 1280,
                    "windowHeight": 720
                },
                {
                    "id": imported_id,
                    "name": "Imported pack",
                    "version": "1.21.1",
                    "memoryMiB": 4096,
                    "windowWidth": 1280,
                    "windowHeight": 720,
                    "importedPack": {
                        "name": "Imported pack",
                        "loader": null,
                        "pendingFiles": 2
                    }
                }
            ]
        });
        write_file(
            &root.join("personal/profiles.json"),
            &serde_json::to_vec(&profiles).unwrap(),
        );
        write_file(&root.join("personal/initialized"), b"");
        write_file(&root.join("personal/profiles.lock"), b"");
        write_file(&root.join("personal/lifecycle.lock"), b"");
        write_file(
            &root.join("personal/library-mode.json"),
            br#"{"version":1,"mode":"worlds"}"#,
        );
        write_file(
            &root.join("personal/java.json"),
            &serde_json::to_vec(&json!({ local_id.to_string(): "Managed" })).unwrap(),
        );
        let folders = json!({
            "version": 1,
            "revision": folder_rev,
            "folders": [
                {
                    "id": folder_id,
                    "label": "Favorites",
                    "scope": "instances",
                    "members": [{ "kind": "instance", "id": local_id }]
                }
            ]
        });
        write_file(
            &root.join("personal/folders.json"),
            &serde_json::to_vec(&folders).unwrap(),
        );
        let targets = json!({
            "revision": targets_rev,
            "selected": { "kind": "server", "id": server_id },
            "destinations": [{
                "id": server_id,
                "name": "Home server",
                "address": "example.org"
            }],
            "world_labels": {
                "Harbour": "Harbour Base"
            }
        });
        write_file(
            &root.join(format!("personal/targets-{local_id}.json")),
            &serde_json::to_vec(&targets).unwrap(),
        );

        // Saves, settings, mods, and backups inside instances-v1.
        let inst = root.join(format!("instances-v1/{local_id}"));
        write_file(&inst.join("view.lock"), b"");
        write_file(&inst.join("game/options.txt"), b"gamma:1.0\n");
        write_file(&inst.join("game/saves/Harbour/level.dat"), b"harbour-v1");
        write_file(&inst.join("game/saves/Harbour/session.lock"), b"");
        write_file(
            &inst.join("game/backups/harbour-backup.zip"),
            b"backup-bytes",
        );
        write_file(&inst.join("protected-state-v1/marker"), b"host-bound");
        write_file(&inst.join(".protected-state-host-v1/lease.lock"), b"");

        let imported_inst = root.join(format!("instances-v1/{imported_id}"));
        write_file(&imported_inst.join("game/config/pack.toml"), b"pack=true");

        // Fixture store.
        let fixture = json!({
            "version": 1,
            "instances": {
                "sample": { "generation": "A", "phase": "idle", "prepared": 0 }
            },
            "source_bytes": 100,
            "reused_bytes": 0
        });
        write_file(
            &root.join("library.json"),
            &serde_json::to_vec(&fixture).unwrap(),
        );
        write_file(&root.join("library.lock"), b"");
        write_file(&root.join("objects/obj-a"), b"object-a");
        write_file(&root.join("players/sample/settings.json"), b"0");
        write_file(
            &root.join("players/sample/sample-save.json"),
            br#"{"revision":1,"requires_b":false}"#,
        );
        write_file(&root.join("players/sample/content.lock"), b"");
        write_file(&root.join("backups/sample-before-b.json"), b"{}");

        // Shared caches and managed runtime.
        write_file(&root.join("vanilla-metadata-v1/cache.lock"), b"");
        write_file(
            &root.join("vanilla-metadata-v1/objects/meta"),
            b"meta-bytes",
        );
        write_file(&root.join("game-files-v1/prepare.lock"), b"");
        let sha1 = "a".repeat(40);
        let receipt = json!({
            "format": 1,
            "profileId": local_id,
            "version": "26.3",
            "metadataSha1": sha1,
            "platform": "windows-x86_64"
        });
        write_file(
            &root.join(format!("game-files-v1/active/{local_id}.json")),
            &serde_json::to_vec(&receipt).unwrap(),
        );
        let runtime_hash = "b".repeat(64);
        write_file(&root.join("java-25.lock"), b"");
        write_file(
            &root.join(format!("java-25-{runtime_hash}/home/release")),
            b"JAVA_VERSION=\"25.0.0\"",
        );

        // Top-level preferences, legacy playback, and vault/auth material.
        write_file(&root.join("shell-appearance.json"), br#""dark""#);
        write_file(
            &root.join("shell-placement.json"),
            br#"{"x":100.0,"y":50.0,"width":1368.0,"height":808.0,"maximized":false}"#,
        );
        write_file(
            &root.join("home-order.json"),
            &serde_json::to_vec(&json!({
                "version": 1,
                "pinned": [local_id],
                "recent": [imported_id]
            }))
            .unwrap(),
        );
        write_file(
            &root.join("home-scenery.json"),
            br#"{"last":"cherry-avenue","paused":true,"personal_worlds":false}"#,
        );
        write_file(&root.join("account-vault.lock"), b"");
        write_file(
            &root.join(format!("accounts-{}.json", "c".repeat(32))),
            br#"{"active":null,"accounts":[]}"#,
        );
        write_file(
            &root.join("account-client.json"),
            &serde_json::to_vec(&json!({ "clientId": Uuid::new_v4() })).unwrap(),
        );
        write_file(
            &root.join("synthetic-credentials.json"),
            br#"{"credentials":{"slot":"secret"}}"#,
        );

        (local_id, imported_id)
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        let mut h = Sha256::new();
        h.update(bytes);
        format!("{:x}", h.finalize())
    }

    #[test]
    fn sha256_matches_fips_180_4_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn resolve_gpui_source_matches_windows_and_unix_conventions() {
        #[cfg(windows)]
        {
            let win = resolve_gpui_source_from_roots(
                DataPlatform::Windows,
                Some(Path::new(r"C:\Users\Example\AppData\Local")),
                None,
                None,
            );
            assert_eq!(
                win,
                Some(PathBuf::from(
                    r"C:\Users\Example\AppData\Local\CarbonDesktopGpui\library-v1"
                ))
            );
        }
        #[cfg(unix)]
        {
            let xdg = resolve_gpui_source_from_roots(
                DataPlatform::Unix,
                None,
                Some(Path::new("/tmp/xdg-data")),
                Some(Path::new("/tmp/home")),
            );
            assert_eq!(
                xdg,
                Some(PathBuf::from(
                    "/tmp/xdg-data/carbon-desktop-gpui/library-v1"
                ))
            );
            let fallback = resolve_gpui_source_from_roots(
                DataPlatform::Unix,
                None,
                None,
                Some(Path::new("/tmp/home")),
            );
            assert_eq!(
                fallback,
                Some(PathBuf::from(
                    "/tmp/home/.local/share/carbon-desktop-gpui/library-v1"
                ))
            );
        }
        assert!(resolve_gpui_source_from_roots(
            DataPlatform::Windows,
            Some(Path::new("relative")),
            None,
            None
        )
        .is_none());
    }

    #[test]
    fn rejects_relative_parent_curdir_and_null_paths() {
        let base = temp_root();
        let src = base.path().join("src");
        let dst = base.path().join("dst");
        fs::create_dir_all(&src).unwrap();

        assert!(matches!(
            inventory_library(
                Path::new("relative/src"),
                &dst,
                &MigrationOptions::default()
            ),
            Err(MigrationError::InvalidPath { role: "source", .. })
        ));
        assert!(matches!(
            inventory_library(
                &PathBuf::from(format!(
                    "{}{}..{}src",
                    src.display(),
                    std::path::MAIN_SEPARATOR,
                    std::path::MAIN_SEPARATOR
                )),
                &dst,
                &MigrationOptions::default()
            ),
            Err(MigrationError::InvalidPath { role: "source", .. })
        ));
        assert!(matches!(
            inventory_library(
                &src,
                &PathBuf::from(format!(
                    "{}{}.{}dst",
                    base.path().display(),
                    std::path::MAIN_SEPARATOR,
                    std::path::MAIN_SEPARATOR
                )),
                &MigrationOptions::default()
            ),
            Err(MigrationError::InvalidPath {
                role: "destination",
                ..
            })
        ));
        #[cfg(unix)]
        {
            use std::ffi::OsStr;
            use std::os::unix::ffi::OsStrExt;
            let nul = Path::new(OsStr::from_bytes(b"/tmp/bad\0path"));
            assert!(matches!(
                inventory_library(nul, &dst, &MigrationOptions::default()),
                Err(MigrationError::InvalidPath { role: "source", .. })
            ));
        }
    }

    #[test]
    fn rejects_overlapping_source_and_destination() {
        let base = temp_root();
        let src = base.path().join("library");
        seed_synthetic_gpui_root(&src);

        assert!(matches!(
            inventory_library(&src, &src, &MigrationOptions::default()),
            Err(MigrationError::OverlappingRoots)
        ));
        assert!(matches!(
            inventory_library(&src, &src.join("nested"), &MigrationOptions::default()),
            Err(MigrationError::OverlappingRoots)
        ));
    }

    #[test]
    fn rejects_missing_and_empty_source() {
        let base = temp_root();
        let missing = base.path().join("missing");
        let empty = base.path().join("empty");
        fs::create_dir_all(&empty).unwrap();
        let dst = base.path().join("dst");

        assert!(matches!(
            inventory_library(&missing, &dst, &MigrationOptions::default()),
            Err(MigrationError::SourceMissing)
        ));
        assert!(matches!(
            inventory_library(&empty, &dst, &MigrationOptions::default()),
            Err(MigrationError::ValidationFailed { .. })
        ));
    }

    #[test]
    fn rejects_non_empty_and_existing_empty_destination_without_overwriting() {
        let base = temp_root();
        let src = base.path().join("src");
        seed_synthetic_gpui_root(&src);

        let existing_empty = base.path().join("existing-empty");
        fs::create_dir_all(&existing_empty).unwrap();
        assert!(matches!(
            execute_library_migration(&src, &existing_empty, &confirmed_options()),
            Err(MigrationError::DestinationConflict { .. })
        ));

        let existing_data = base.path().join("existing-data");
        write_file(&existing_data.join("keep.txt"), b"do not touch");
        assert!(matches!(
            execute_library_migration(&src, &existing_data, &confirmed_options()),
            Err(MigrationError::DestinationConflict { .. })
        ));
        assert_eq!(
            fs::read(existing_data.join("keep.txt")).unwrap(),
            b"do not touch"
        );
    }

    #[test]
    fn rejects_unconfirmed_execution() {
        let base = temp_root();
        let src = base.path().join("src");
        seed_synthetic_gpui_root(&src);
        let dst = base.path().join("dst");
        assert!(matches!(
            execute_library_migration(&src, &dst, &MigrationOptions::default()),
            Err(MigrationError::ValidationFailed { .. })
        ));
        assert!(!dst.exists());
    }

    #[test]
    fn migrates_complete_synthetic_gpui_library_and_excludes_vault_and_legacy_playback() {
        let base = temp_root();
        let src = base.path().join("gpui-src");
        let (local_id, imported_id) = seed_synthetic_gpui_root(&src);
        let dst = base.path().join("migrated-dst");

        let inv = inventory_library(&src, &dst, &confirmed_options()).unwrap();
        assert!(inv.has_personal_library);
        assert!(inv.has_fixture_store);
        assert!(inv.has_game_files);
        assert!(inv.has_metadata_cache);
        assert!(inv.has_managed_runtimes);
        assert_eq!(inv.profile_count, 2);
        assert!(inv.reauthentication_required);
        assert!(inv.legacy_playback_excluded);
        assert!(!dst.exists());

        let report = execute_library_migration(&src, &dst, &confirmed_options()).unwrap();
        assert!(report.source_retained);
        assert!(!report.auto_activated);
        assert!(!report.receipt.vault_migrated);
        assert!(report.receipt.reauthentication_required);
        assert!(report.receipt.legacy_playback_excluded);

        // Migrated data preserved verbatim.
        assert_eq!(
            fs::read(dst.join(format!(
                "instances-v1/{local_id}/game/saves/Harbour/level.dat"
            )))
            .unwrap(),
            b"harbour-v1"
        );
        assert_eq!(
            fs::read(dst.join(format!(
                "instances-v1/{local_id}/game/backups/harbour-backup.zip"
            )))
            .unwrap(),
            b"backup-bytes"
        );
        assert_eq!(
            fs::read(dst.join(format!("instances-v1/{imported_id}/game/config/pack.toml")))
                .unwrap(),
            b"pack=true"
        );
        assert_eq!(
            fs::read(dst.join("shell-appearance.json")).unwrap(),
            br#""dark""#
        );
        assert!(dst.join("personal/profiles.json").is_file());
        assert!(dst.join("library.json").is_file());
        assert!(dst.join(MIGRATION_RECEIPT_FILE).is_file());

        // Vault, credentials, client bindings, locks, legacy playback, and host state excluded.
        assert!(!dst.join("account-vault.lock").exists());
        assert!(!dst
            .join(format!("accounts-{}.json", "c".repeat(32)))
            .exists());
        assert!(!dst.join("account-client.json").exists());
        assert!(!dst.join("synthetic-credentials.json").exists());
        assert!(!dst.join("home-scenery.json").exists());
        assert!(!dst.join("personal/profiles.lock").exists());
        assert!(!dst.join("personal/lifecycle.lock").exists());
        assert!(!dst.join("library.lock").exists());
        assert!(!dst.join("java-25.lock").exists());
        assert!(!dst
            .join(format!("instances-v1/{local_id}/protected-state-v1"))
            .exists());
        assert!(!dst
            .join(format!("instances-v1/{local_id}/.protected-state-host-v1"))
            .exists());
        assert!(!dst
            .join(format!(
                "instances-v1/{local_id}/game/saves/Harbour/session.lock"
            ))
            .exists());

        // Source retained untouched.
        assert!(src.join("synthetic-credentials.json").is_file());
        assert!(src.join("home-scenery.json").is_file());
        assert!(src.join("personal/profiles.json").is_file());

        // Receipt verification passes.
        let verified = verify_migrated_destination(&dst).unwrap();
        assert_eq!(verified, report.receipt);
    }

    #[test]
    fn supports_older_preferences_missing_optional_fields() {
        let base = temp_root();
        let src = base.path().join("src");
        let id = Uuid::new_v4();
        write_file(
            &src.join("personal/profiles.json"),
            &serde_json::to_vec(&json!({
                "version": 1,
                "profiles": [{
                    "id": id,
                    "name": "Older profile",
                    "version": "1.20.4",
                    "memoryMiB": 2048,
                    "windowWidth": 1280,
                    "windowHeight": 720
                }]
            }))
            .unwrap(),
        );
        // No `version` field in home-order.json and no `display_uuid` in shell-placement.json.
        write_file(
            &src.join("home-order.json"),
            &serde_json::to_vec(&json!({ "pinned": [id] })).unwrap(),
        );
        write_file(
            &src.join("shell-placement.json"),
            br#"{"x":0.0,"y":0.0,"width":1040.0,"height":760.0,"maximized":false}"#,
        );
        let dst = base.path().join("dst");
        let report = execute_library_migration(&src, &dst, &confirmed_options()).unwrap();
        assert_eq!(report.receipt.profile_count, 1);
        assert!(report.warnings.iter().any(|w| w.contains("initialized")));
    }

    #[test]
    fn rejects_malformed_references_and_warns_on_dangling_uuids() {
        let base = temp_root();
        let src = base.path().join("src");
        let (local_id, _) = seed_synthetic_gpui_root(&src);
        let unknown = Uuid::new_v4();
        write_file(
            &src.join("personal/java.json"),
            &serde_json::to_vec(&json!({ unknown.to_string(): "Managed" })).unwrap(),
        );
        let folder_id = Uuid::new_v4();
        write_file(
            &src.join("personal/folders.json"),
            &serde_json::to_vec(&json!({
                "version": 1,
                "revision": Uuid::new_v4(),
                "folders": [{
                    "id": folder_id,
                    "label": "Orphaned",
                    "scope": "instances",
                    "members": [{ "kind": "instance", "id": unknown }]
                }]
            }))
            .unwrap(),
        );
        write_file(
            &src.join(format!("game-files-v1/active/{unknown}.json")),
            &serde_json::to_vec(&json!({
                "format": 1,
                "profileId": unknown,
                "version": "26.3",
                "metadataSha1": "d".repeat(40),
                "platform": "linux-x86_64"
            }))
            .unwrap(),
        );
        let dst = base.path().join("dst");
        let inv = inventory_library(&src, &dst, &confirmed_options()).unwrap();
        assert!(inv.warnings.iter().any(|w| w.contains("java.json")));
        assert!(inv.warnings.iter().any(|w| w.contains("folders.json")));
        assert!(inv
            .warnings
            .iter()
            .any(|w| w.contains("game-files-v1/active/")));

        // Restore valid java.json, break profiles.json by removing it beside personal/initialized.
        write_file(
            &src.join("personal/java.json"),
            &serde_json::to_vec(&json!({ local_id.to_string(): "Managed" })).unwrap(),
        );
        fs::remove_file(src.join("personal/profiles.json")).unwrap();
        assert!(matches!(
            execute_library_migration(&src, &dst, &confirmed_options()),
            Err(MigrationError::PartialCopyDetected { .. })
        ));
    }

    #[test]
    fn rejects_concurrent_source_writer_lock() {
        let base = temp_root();
        let src = base.path().join("src");
        seed_synthetic_gpui_root(&src);
        let dst = base.path().join("dst");

        for lock_rel in [
            "personal/profiles.lock",
            "library.lock",
            "account-vault.lock",
        ] {
            let lock = OpenOptions::new()
                .read(true)
                .write(true)
                .open(src.join(lock_rel))
                .unwrap();
            lock.try_lock().unwrap();
            let err = execute_library_migration(&src, &dst, &confirmed_options()).unwrap_err();
            assert!(
                matches!(err, MigrationError::ConcurrentAccess { .. }),
                "expected ConcurrentAccess for {lock_rel}, got {err:?}"
            );
            assert!(!dst.exists());
            drop(lock);
        }
    }

    #[test]
    fn rejects_insufficient_space_without_creating_stage_or_destination() {
        let base = temp_root();
        let src = base.path().join("src");
        seed_synthetic_gpui_root(&src);
        let dst = base.path().join("dst");
        let low = |_: &Path| Ok(128u64);
        let hooks = ExecutionHooks {
            available_space: &low,
            cluster_size: &default_cluster,
            after_copy_file: None,
            before_publish: None,
        };
        let err = execute_with_hooks(&src, &dst, &confirmed_options(), &hooks).unwrap_err();
        assert!(matches!(err, MigrationError::InsufficientSpace { .. }));
        assert!(!dst.exists());
        assert!(detect_stale_stages(base.path()).unwrap().is_empty());
    }

    #[test]
    fn cleans_up_stage_on_interrupted_copy_and_allows_clean_retry() {
        let base = temp_root();
        let src = base.path().join("src");
        seed_synthetic_gpui_root(&src);
        let dst = base.path().join("dst");
        let plenty = |_: &Path| Ok(u64::MAX / 2);
        let fail_mid = |rel: &str, _stage: &Path| {
            if rel.ends_with("options.txt") {
                return Err(MigrationError::Io {
                    context: "Injected write interruption",
                    path: Some(rel.to_owned()),
                    message: "simulated".into(),
                });
            }
            Ok(())
        };
        let hooks = ExecutionHooks {
            available_space: &plenty,
            cluster_size: &default_cluster,
            after_copy_file: Some(&fail_mid),
            before_publish: None,
        };
        assert!(execute_with_hooks(&src, &dst, &confirmed_options(), &hooks).is_err());
        assert!(!dst.exists());
        assert!(detect_stale_stages(base.path()).unwrap().is_empty());

        let report = execute_library_migration(&src, &dst, &confirmed_options()).unwrap();
        assert!(report.source_retained);
        assert!(verify_migrated_destination(&dst).is_ok());
    }

    #[test]
    fn rejects_cancelled_migration_and_cleans_up_stage() {
        let base = temp_root();
        let src = base.path().join("src");
        seed_synthetic_gpui_root(&src);
        let dst = base.path().join("dst");
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_copy = Arc::clone(&cancel);
        let trigger = |_: &str, _: &Path| {
            cancel_copy.store(true, Ordering::Release);
            Ok(())
        };
        let plenty = |_: &Path| Ok(u64::MAX / 2);
        let hooks = ExecutionHooks {
            available_space: &plenty,
            cluster_size: &default_cluster,
            after_copy_file: Some(&trigger),
            before_publish: None,
        };
        let options = MigrationOptions {
            user_confirmed: true,
            space_margin_bytes: 0,
            include_shared_caches: true,
            expected_inventory_digest: None,
            cancel: Some(cancel),
        };
        assert!(matches!(
            execute_with_hooks(&src, &dst, &options, &hooks),
            Err(MigrationError::Cancelled)
        ));
        assert!(!dst.exists());
        assert!(detect_stale_stages(base.path()).unwrap().is_empty());
    }

    #[test]
    fn rejects_source_modified_during_copy() {
        let base = temp_root();
        let src = base.path().join("src");
        let (local_id, _) = seed_synthetic_gpui_root(&src);
        let dst = base.path().join("dst");
        let target_src_file = src.join(format!("instances-v1/{local_id}/game/options.txt"));
        let mutate = |rel: &str, _: &Path| {
            if rel.ends_with("options.txt") {
                fs::write(&target_src_file, b"gamma:2.0\n").unwrap();
            }
            Ok(())
        };
        let plenty = |_: &Path| Ok(u64::MAX / 2);
        let hooks = ExecutionHooks {
            available_space: &plenty,
            cluster_size: &default_cluster,
            after_copy_file: Some(&mutate),
            before_publish: None,
        };
        assert!(matches!(
            execute_with_hooks(&src, &dst, &confirmed_options(), &hooks),
            Err(MigrationError::SourceModified { .. })
        ));
        assert!(!dst.exists());
        assert!(detect_stale_stages(base.path()).unwrap().is_empty());
    }

    #[test]
    fn rejects_partial_or_in_progress_source_markers() {
        let cases = [
            "personal/pack-import.json",
            "personal/profiles.next",
            "personal/.tmpabc123",
            ".tmpvault01",
            "instances-v1/.pack-00000000-0000-4000-8000-000000000001/marker",
            "instances-v1/.clone-00000000-0000-4000-8000-000000000002/marker",
            "instances-v1/.carbon-content-install-abc.stage",
            "java-staging-123456789012/part",
            ".stage-java-25-abcdef123456/part",
        ];
        for marker in cases {
            let base = temp_root();
            let src = base.path().join("src");
            seed_synthetic_gpui_root(&src);
            write_file(&src.join(marker), b"partial");
            let dst = base.path().join("dst");
            let err = execute_library_migration(&src, &dst, &confirmed_options()).unwrap_err();
            assert!(
                matches!(err, MigrationError::PartialCopyDetected { .. }),
                "expected PartialCopyDetected for {marker}, got {err:?}"
            );
            assert!(!dst.exists());
        }
    }

    #[test]
    fn verify_detects_missing_corrupted_and_extra_files() {
        let base = temp_root();
        let src = base.path().join("src");
        let (local_id, _) = seed_synthetic_gpui_root(&src);
        let dst = base.path().join("dst");
        execute_library_migration(&src, &dst, &confirmed_options()).unwrap();
        assert!(verify_migrated_destination(&dst).is_ok());

        // Extra file.
        let extra = dst.join("unexpected.bin");
        write_file(&extra, b"oops");
        assert!(matches!(
            verify_migrated_destination(&dst),
            Err(MigrationError::IntegrityMismatch { .. })
        ));
        fs::remove_file(&extra).unwrap();

        // Corrupted file.
        let save = dst.join(format!(
            "instances-v1/{local_id}/game/saves/Harbour/level.dat"
        ));
        write_file(&save, b"corrupted!");
        assert!(matches!(
            verify_migrated_destination(&dst),
            Err(MigrationError::IntegrityMismatch { .. })
        ));

        // Missing file.
        fs::remove_file(&save).unwrap();
        assert!(matches!(
            verify_migrated_destination(&dst),
            Err(MigrationError::PartialCopyDetected { .. })
        ));
    }

    #[test]
    fn rollback_check_reports_newer_added_and_removed_saves() {
        let base = temp_root();
        let src = base.path().join("src");
        let (local_id, _) = seed_synthetic_gpui_root(&src);
        let dst = base.path().join("dst");
        execute_library_migration(&src, &dst, &confirmed_options()).unwrap();

        let clean = inspect_rollback_saves(&src, &dst).unwrap();
        assert!(clean.source_retained);
        assert!(!clean.requires_explicit_confirmation);

        let save = dst.join(format!(
            "instances-v1/{local_id}/game/saves/Harbour/level.dat"
        ));
        write_file(&save, b"harbour-v2-newer");
        let new_world = dst.join(format!(
            "instances-v1/{local_id}/game/saves/Meadow/level.dat"
        ));
        write_file(&new_world, b"meadow-v1");

        let check = inspect_rollback_saves(&src, &dst).unwrap();
        assert!(check.requires_explicit_confirmation);
        assert_eq!(check.newer_or_modified_saves.len(), 1);
        assert_eq!(check.added_in_migrated.len(), 1);
        assert!(check.removed_in_migrated.is_empty());
    }

    #[cfg(unix)]
    fn create_directory_link(target: &Path, link: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }

    #[cfg(windows)]
    fn create_directory_link(target: &Path, link: &Path) -> bool {
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return true;
        }
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    #[test]
    fn rejects_symlink_or_reparse_point_in_source_and_destination() {
        let base = temp_root();
        let src = base.path().join("src");
        let outside = base.path().join("outside");
        seed_synthetic_gpui_root(&src);
        fs::create_dir_all(&outside).unwrap();
        write_file(&outside.join("secret.txt"), b"outside");

        let linked_root = base.path().join("linked-src");
        if !create_directory_link(&src, &linked_root) {
            eprintln!("skipping linked-path test: host cannot create directory link");
            return;
        }
        let dst = base.path().join("dst");
        assert!(matches!(
            execute_library_migration(&linked_root, &dst, &confirmed_options()),
            Err(MigrationError::ReparseLink { .. })
        ));
        assert!(!dst.exists());

        let linked_child = src.join("linked-dir");
        if create_directory_link(&outside, &linked_child) {
            assert!(matches!(
                execute_library_migration(&src, &dst, &confirmed_options()),
                Err(MigrationError::ReparseLink { .. })
            ));
            assert!(!dst.exists());
            let _ = remove_tree_no_follow(&linked_child);
        }

        let linked_dst = base.path().join("linked-dst");
        if create_directory_link(&outside, &linked_dst) {
            assert!(matches!(
                execute_library_migration(&src, &linked_dst, &confirmed_options()),
                Err(MigrationError::ReparseLink { .. })
            ));
            assert!(!outside.join(MIGRATION_RECEIPT_FILE).exists());
            let _ = remove_tree_no_follow(&linked_dst);
        }
    }

    #[test]
    fn resolve_tauri_destination_uses_owner_chosen_identifier_and_library_dir() {
        #[cfg(windows)]
        {
            let win = resolve_tauri_destination_from_roots(
                DataPlatform::Windows,
                Some(Path::new(r"C:\Users\Example\AppData\Local")),
                None,
                None,
            );
            assert_eq!(
                win,
                Some(PathBuf::from(
                    r"C:\Users\Example\AppData\Local\dev.carbonmine.desktop\library-v1"
                ))
            );
        }
        #[cfg(unix)]
        {
            let xdg = resolve_tauri_destination_from_roots(
                DataPlatform::Unix,
                None,
                Some(Path::new("/tmp/xdg-data")),
                Some(Path::new("/tmp/home")),
            );
            assert_eq!(
                xdg,
                Some(PathBuf::from(
                    "/tmp/xdg-data/dev.carbonmine.desktop/library-v1"
                ))
            );
            let fallback = resolve_tauri_destination_from_roots(
                DataPlatform::Unix,
                None,
                None,
                Some(Path::new("/tmp/home")),
            );
            assert_eq!(
                fallback,
                Some(PathBuf::from(
                    "/tmp/home/.local/share/dev.carbonmine.desktop/library-v1"
                ))
            );
            let mac = resolve_tauri_destination_from_roots(
                DataPlatform::MacOs,
                Some(Path::new("/ignored/local")),
                Some(Path::new("/ignored/xdg")),
                Some(Path::new("/Users/example")),
            );
            assert_eq!(
                mac,
                Some(PathBuf::from(
                    "/Users/example/Library/Application Support/dev.carbonmine.desktop/library-v1"
                ))
            );
            let gpui_mac = resolve_gpui_source_from_roots(
                DataPlatform::MacOs,
                None,
                None,
                Some(Path::new("/Users/example")),
            );
            assert_eq!(
                gpui_mac,
                Some(PathBuf::from(
                    "/Users/example/.local/share/carbon-desktop-gpui/library-v1"
                ))
            );
        }
    }

    #[test]
    fn b3_excludes_dev_account_simulation_and_refuses_preview_fixtures_and_unknown_roots() {
        let base = temp_root();
        let src = base.path().join("src");
        seed_synthetic_gpui_root(&src);
        write_file(
            &src.join("dev-account-simulation/synthetic-credentials.json"),
            br#"{"credentials":{}}"#,
        );
        write_file(&src.join("personal/nested-secret.json"), b"secret");
        write_file(&src.join("backups/nested-secret.json"), b"user-backup");
        let dst = base.path().join("dst");

        let report = execute_library_migration(&src, &dst, &confirmed_options()).unwrap();
        assert!(report.receipt.reauthentication_required);
        assert!(!dst.join("dev-account-simulation").exists());
        assert!(!dst.join("personal/nested-secret.json").exists());
        assert_eq!(
            fs::read(dst.join("backups/nested-secret.json")).unwrap(),
            b"user-backup"
        );

        // Development preview fixture marker must be refused.
        let fx_src = base.path().join("fx-src");
        seed_synthetic_gpui_root(&fx_src);
        write_file(
            &fx_src.join("dev-preview-fixtures.json"),
            br#"{"version":1}"#,
        );
        assert!(matches!(
            inventory_library(&fx_src, &base.path().join("fx-dst"), &confirmed_options()),
            Err(MigrationError::ValidationFailed { .. })
        ));

        // Unknown top-level directory must be refused (no open catch-all).
        let unk_dir_src = base.path().join("unk-dir-src");
        seed_synthetic_gpui_root(&unk_dir_src);
        write_file(&unk_dir_src.join("arbitrary-dir/file.txt"), b"data");
        assert!(matches!(
            inventory_library(
                &unk_dir_src,
                &base.path().join("unk-dst"),
                &confirmed_options()
            ),
            Err(MigrationError::ValidationFailed { .. })
        ));

        // Unknown top-level file must be refused.
        let unk_file_src = base.path().join("unk-file-src");
        seed_synthetic_gpui_root(&unk_file_src);
        write_file(&unk_file_src.join("unexpected.txt"), b"data");
        assert!(matches!(
            inventory_library(
                &unk_file_src,
                &base.path().join("unk-file-dst"),
                &confirmed_options()
            ),
            Err(MigrationError::ValidationFailed { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn b2_preserves_owner_exec_bit_on_unix_and_strips_group_other_bits() {
        use std::os::unix::fs::PermissionsExt;
        let base = temp_root();
        let src = base.path().join("src");
        seed_synthetic_gpui_root(&src);
        let runtime_hash = "b".repeat(64);
        let java_bin = src.join(format!("java-25-{runtime_hash}/home/bin/java"));
        write_file(&java_bin, b"#!/bin/sh\necho java\n");
        fs::set_permissions(&java_bin, fs::Permissions::from_mode(0o755)).unwrap();
        let release = src.join(format!("java-25-{runtime_hash}/home/release"));
        fs::set_permissions(&release, fs::Permissions::from_mode(0o644)).unwrap();

        let dst = base.path().join("dst");
        execute_library_migration(&src, &dst, &confirmed_options()).unwrap();
        let copied_java = fs::metadata(dst.join(format!("java-25-{runtime_hash}/home/bin/java")))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let copied_release = fs::metadata(dst.join(format!("java-25-{runtime_hash}/home/release")))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(copied_java, 0o700);
        assert_eq!(copied_release, 0o600);
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn b4_session_lock_contention_fails_closed_and_non_world_session_lock_is_not_excluded() {
        let base = temp_root();
        let src = base.path().join("src");
        let (local_id, _) = seed_synthetic_gpui_root(&src);
        let world_lock = src.join(format!(
            "instances-v1/{local_id}/game/saves/Harbour/session.lock"
        ));
        let dst = base.path().join("dst");

        #[cfg(target_os = "linux")]
        let held = {
            use std::os::fd::AsRawFd;
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&world_lock)
                .unwrap();
            let mut lock: libc::flock = unsafe { std::mem::zeroed() };
            lock.l_type = libc::F_WRLCK as libc::c_short;
            lock.l_whence = libc::SEEK_SET as libc::c_short;
            assert_eq!(
                unsafe { libc::fcntl(file.as_raw_fd(), libc::F_OFD_SETLK, &lock) },
                0
            );
            file
        };
        #[cfg(windows)]
        let held = {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&world_lock)
                .unwrap();
            file.try_lock().unwrap();
            file
        };

        let err = execute_library_migration(&src, &dst, &confirmed_options()).unwrap_err();
        assert!(matches!(err, MigrationError::ConcurrentAccess { .. }));
        drop(held);

        // A stray session.lock outside instances-v1/<id>/game/saves/<world>/ must not be treated as a world lock.
        let stray_rel = format!("instances-v1/{local_id}/game/notes/session.lock");
        assert!(!is_world_session_lock_path(&stray_rel));
        assert!(is_world_session_lock_path(&format!(
            "instances-v1/{local_id}/game/saves/Harbour/session.lock"
        )));
    }

    #[test]
    fn b5_rejects_armed_run_fences_and_mid_copy_added_files() {
        let base = temp_root();
        let src = base.path().join("src");
        let (local_id, _) = seed_synthetic_gpui_root(&src);
        let dst = base.path().join("dst");

        // Armed protected-state run journal.
        let run_journal = src.join(format!(
            "instances-v1/{local_id}/.protected-state-host-v1/run.json"
        ));
        write_file(&run_journal, br#"{"armed":true}"#);
        assert!(matches!(
            inventory_library(&src, &dst, &confirmed_options()),
            Err(MigrationError::ConcurrentAccess { .. })
        ));
        fs::remove_file(&run_journal).unwrap();

        // Pending sample-session records.
        for pending in ["pending-run-v1", "pending-run-v2"] {
            let path = src.join(format!("sample-sessions/{local_id}/{pending}"));
            write_file(&path, b"pending");
            assert!(matches!(
                inventory_library(&src, &dst, &confirmed_options()),
                Err(MigrationError::ConcurrentAccess { .. })
            ));
            fs::remove_file(&path).unwrap();
        }

        // Legacy transient owner marker.
        let run_id = Uuid::new_v4();
        let legacy_owner = src.join(format!("sample-sessions/transient/{run_id}/owner-v1"));
        write_file(&legacy_owner, b"legacy");
        assert!(matches!(
            inventory_library(&src, &dst, &confirmed_options()),
            Err(MigrationError::ConcurrentAccess { .. })
        ));
        fs::remove_file(&legacy_owner).unwrap();

        // Held transient owner.lock.
        let owner_lock_path = src.join(format!("sample-sessions/transient/{run_id}/owner.lock"));
        write_file(&owner_lock_path, b"");
        let owner_lock = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&owner_lock_path)
            .unwrap();
        owner_lock.try_lock().unwrap();
        assert!(matches!(
            inventory_library(&src, &dst, &confirmed_options()),
            Err(MigrationError::ConcurrentAccess { .. })
        ));
        drop(owner_lock);
        fs::remove_file(&owner_lock_path).unwrap();

        // Mid-copy newly added file in source must trigger SourceModified.
        let extra_src = src.join(format!("instances-v1/{local_id}/game/added-mid-copy.txt"));
        let add_file = |rel: &str, _: &Path| {
            if rel.ends_with("options.txt") {
                write_file(&extra_src, b"new-file");
            }
            Ok(())
        };
        let plenty = |_: &Path| Ok(u64::MAX / 2);
        let hooks = ExecutionHooks {
            available_space: &plenty,
            cluster_size: &default_cluster,
            after_copy_file: Some(&add_file),
            before_publish: None,
        };
        assert!(matches!(
            execute_with_hooks(&src, &dst, &confirmed_options(), &hooks),
            Err(MigrationError::SourceModified { .. })
        ));
        assert!(!dst.exists());
    }

    #[cfg(windows)]
    #[test]
    fn publication_refusal_preserves_staged_bytes_until_handle_released() {
        use std::os::windows::fs::OpenOptionsExt;
        let base = temp_root();
        let name = format!("{STAGE_PREFIX}locked");
        let stage = base.path().join(&name);
        let dst = base.path().join("destination");
        write_file(&stage.join("marker.txt"), b"staged");
        // Hold a directory handle without FILE_SHARE_DELETE. An absent
        // destination alone cannot guarantee the rename will be possible.
        let held = fs::File::options()
            .read(true)
            .share_mode(3)
            .custom_flags(0x0200_0000) // FILE_FLAG_BACKUP_SEMANTICS
            .open(&stage)
            .unwrap();
        assert!(atomic_publish_directory(base.path(), &name, &stage, &dst, None).is_err());
        assert!(!dst.exists());
        assert_eq!(fs::read(stage.join("marker.txt")).unwrap(), b"staged");
        drop(held);
        atomic_publish_directory(base.path(), &name, &stage, &dst, None).unwrap();
        assert_eq!(fs::read(dst.join("marker.txt")).unwrap(), b"staged");
        assert!(!stage.exists());
    }

    #[cfg(windows)]
    fn seed_verified_stage(stage: &Path, marker: &[u8]) -> MigrationReceipt {
        write_file(&stage.join("marker.txt"), marker);
        let files = vec![ReceiptFileEntry {
            relative_path: "marker.txt".to_owned(),
            bytes: marker.len() as u64,
            sha256: sha256_hex(marker),
        }];
        let receipt = MigrationReceipt {
            format: RECEIPT_FORMAT_VERSION,
            migration_id: Uuid::new_v4(),
            source_schema: SOURCE_SCHEMA_GPUI_V1.to_owned(),
            profile_count: 1,
            copied_files: files.len(),
            copied_bytes: marker.len() as u64,
            vault_migrated: false,
            reauthentication_required: true,
            legacy_playback_excluded: false,
            excluded_count: 0,
            manifest_sha256: compute_manifest_sha256(&files),
            files,
        };
        write_file(
            &stage.join(MIGRATION_RECEIPT_FILE),
            &serde_json::to_vec(&receipt).unwrap(),
        );
        receipt
    }

    #[cfg(windows)]
    #[test]
    fn windows_retry_succeeds_with_valid_receipt() {
        use std::os::windows::fs::OpenOptionsExt;
        let base = temp_root();
        let stage = base.path().join(format!("{STAGE_PREFIX}retry-denied"));
        let dst = base.path().join("destination-denied");
        let receipt = seed_verified_stage(&stage, b"staged");
        let mut held = Some(
            fs::File::options()
                .read(true)
                .share_mode(3)
                .custom_flags(0x0200_0000) // FILE_FLAG_BACKUP_SEMANTICS
                .open(&stage)
                .unwrap(),
        );
        let mut pauses = 0;
        atomic_publish_directory_windows_with(
            &stage,
            &dst,
            Some((&receipt, None)),
            || move_file_ex_no_replace(&stage, &dst),
            || {
                pauses += 1;
                drop(held.take());
            },
        )
        .unwrap();
        assert_eq!(pauses, 1);
        assert!(held.is_none());
        assert_eq!(fs::read(dst.join("marker.txt")).unwrap(), b"staged");
        assert_eq!(verify_migrated_destination(&dst).unwrap(), receipt);
        assert!(!stage.exists());

        // ERROR_SHARING_VIOLATION also enters the single-retry branch.
        let stage2 = base.path().join(format!("{STAGE_PREFIX}retry-sharing"));
        let dst2 = base.path().join("destination-sharing");
        let receipt2 = seed_verified_stage(&stage2, b"shared");
        let mut attempts = 0;
        let mut sharing_pauses = 0;
        atomic_publish_directory_windows_with(
            &stage2,
            &dst2,
            Some((&receipt2, None)),
            || {
                attempts += 1;
                if attempts == 1 {
                    Err(io::Error::from_raw_os_error(ERROR_SHARING_VIOLATION))
                } else {
                    move_file_ex_no_replace(&stage2, &dst2)
                }
            },
            || sharing_pauses += 1,
        )
        .unwrap();
        assert_eq!((attempts, sharing_pauses), (2, 1));
        assert_eq!(fs::read(dst2.join("marker.txt")).unwrap(), b"shared");
        assert!(!stage2.exists());
    }

    #[cfg(windows)]
    #[test]
    fn windows_retry_rejects_tampered_stage_and_receipt() {
        let base = temp_root();

        let stage_bytes = base.path().join(format!("{STAGE_PREFIX}tampered-bytes"));
        let dst_bytes = base.path().join("destination-tampered-bytes");
        let receipt_bytes = seed_verified_stage(&stage_bytes, b"original");
        let mut attempts = 0;
        let mut pauses = 0;
        let err = atomic_publish_directory_windows_with(
            &stage_bytes,
            &dst_bytes,
            Some((&receipt_bytes, None)),
            || {
                attempts += 1;
                Err(io::Error::from_raw_os_error(ERROR_ACCESS_DENIED))
            },
            || {
                pauses += 1;
                write_file(&stage_bytes.join("marker.txt"), b"tampered");
            },
        )
        .unwrap_err();
        assert_eq!((attempts, pauses), (1, 1));
        assert!(matches!(err, MigrationError::IntegrityMismatch { .. }));
        assert!(!dst_bytes.exists());

        // A valid receipt that does not match the expected one must also abort.
        let stage_rcpt = base.path().join(format!("{STAGE_PREFIX}tampered-receipt"));
        let dst_rcpt = base.path().join("destination-tampered-receipt");
        let receipt_rcpt = seed_verified_stage(&stage_rcpt, b"original");
        let mut replacement = receipt_rcpt.clone();
        replacement.migration_id = Uuid::new_v4();
        let mut attempts = 0;
        let mut pauses = 0;
        let err = atomic_publish_directory_windows_with(
            &stage_rcpt,
            &dst_rcpt,
            Some((&receipt_rcpt, None)),
            || {
                attempts += 1;
                Err(io::Error::from_raw_os_error(ERROR_ACCESS_DENIED))
            },
            || {
                pauses += 1;
                write_file(
                    &stage_rcpt.join(MIGRATION_RECEIPT_FILE),
                    &serde_json::to_vec(&replacement).unwrap(),
                );
            },
        )
        .unwrap_err();
        assert_eq!((attempts, pauses), (1, 1));
        assert!(matches!(
            err,
            MigrationError::SourceModified { ref path } if path == "staging receipt"
        ));
        assert!(!dst_rcpt.exists());
    }

    #[cfg(windows)]
    #[test]
    fn windows_retry_honors_cancellation_and_destination_conflict() {
        let base = temp_root();

        let stage_cancel = base.path().join(format!("{STAGE_PREFIX}retry-cancel"));
        let dst_cancel = base.path().join("destination-retry-cancel");
        let receipt_cancel = seed_verified_stage(&stage_cancel, b"staged");
        let cancel = AtomicBool::new(false);
        let mut attempts = 0;
        let mut pauses = 0;
        let err = atomic_publish_directory_windows_with(
            &stage_cancel,
            &dst_cancel,
            Some((&receipt_cancel, Some(&cancel))),
            || {
                attempts += 1;
                Err(io::Error::from_raw_os_error(ERROR_ACCESS_DENIED))
            },
            || {
                pauses += 1;
                cancel.store(true, Ordering::Release);
            },
        )
        .unwrap_err();
        assert_eq!((attempts, pauses), (1, 1));
        assert!(matches!(err, MigrationError::Cancelled));
        assert!(!dst_cancel.exists());
        assert!(stage_cancel.join("marker.txt").is_file());

        let stage_conflict = base.path().join(format!("{STAGE_PREFIX}retry-conflict"));
        let dst_conflict = base.path().join("destination-retry-conflict");
        let receipt_conflict = seed_verified_stage(&stage_conflict, b"staged");
        let mut attempts = 0;
        let mut pauses = 0;
        let err = atomic_publish_directory_windows_with(
            &stage_conflict,
            &dst_conflict,
            Some((&receipt_conflict, None)),
            || {
                attempts += 1;
                Err(io::Error::from_raw_os_error(ERROR_SHARING_VIOLATION))
            },
            || {
                pauses += 1;
                fs::create_dir(&dst_conflict).unwrap();
            },
        )
        .unwrap_err();
        assert_eq!((attempts, pauses), (1, 1));
        assert!(matches!(err, MigrationError::DestinationConflict { .. }));
        assert!(is_dir_empty(&dst_conflict, "dst_conflict").unwrap());
        assert!(stage_conflict.join("marker.txt").is_file());
    }

    #[test]
    fn create_locked_stage_cleans_up_empty_stage_and_preserves_existing_protections() {
        let base = temp_root();

        // Pre-existing empty stage directory must be untouched and lock_fn not invoked.
        let existing_empty_name = format!("{STAGE_PREFIX}existing-empty");
        let existing_empty = base.path().join(&existing_empty_name);
        fs::create_dir(&existing_empty).unwrap();
        let mut called = false;
        let err = create_locked_stage_with(&existing_empty, &existing_empty_name, |_| {
            called = true;
            unreachable!("lock_fn must not run when create_private_dir fails");
        })
        .unwrap_err();
        assert!(!called);
        assert!(matches!(err, MigrationError::Io { .. }));
        assert!(existing_empty.is_dir());

        // Pre-existing non-empty stage directory must be untouched.
        let existing_nonempty_name = format!("{STAGE_PREFIX}existing-nonempty");
        let existing_nonempty = base.path().join(&existing_nonempty_name);
        write_file(&existing_nonempty.join("keep.txt"), b"keep");
        let err = create_locked_stage_with(&existing_nonempty, &existing_nonempty_name, |_| {
            unreachable!("lock_fn must not run when create_private_dir fails");
        })
        .unwrap_err();
        assert!(matches!(err, MigrationError::Io { .. }));
        assert_eq!(
            fs::read(existing_nonempty.join("keep.txt")).unwrap(),
            b"keep"
        );

        // Newly created empty stage must be removed when lock creation fails.
        let empty_fail_name = format!("{STAGE_PREFIX}lock-fail-empty");
        let empty_fail = base.path().join(&empty_fail_name);
        let err = create_locked_stage_with(&empty_fail, &empty_fail_name, |stage| {
            assert!(stage.is_dir());
            Err(MigrationError::ConcurrentAccess {
                path: STAGE_LOCK_FILE.to_owned(),
            })
        })
        .unwrap_err();
        assert!(matches!(
            err,
            MigrationError::ConcurrentAccess { ref path } if path == STAGE_LOCK_FILE
        ));
        assert!(!empty_fail.exists());

        // Non-empty newly created stage (e.g., planted or created lock file) must be preserved.
        let nonempty_fail_name = format!("{STAGE_PREFIX}lock-fail-nonempty");
        let nonempty_fail = base.path().join(&nonempty_fail_name);
        let err = create_locked_stage_with(&nonempty_fail, &nonempty_fail_name, |stage| {
            write_file(&stage.join(STAGE_LOCK_FILE), b"lock");
            Err(MigrationError::ConcurrentAccess {
                path: STAGE_LOCK_FILE.to_owned(),
            })
        })
        .unwrap_err();
        assert!(matches!(
            err,
            MigrationError::ConcurrentAccess { ref path } if path == STAGE_LOCK_FILE
        ));
        assert_eq!(
            fs::read(nonempty_fail.join(STAGE_LOCK_FILE)).unwrap(),
            b"lock"
        );

        // Stage replaced with a symlink/junction before cleanup must not be removed.
        let outside = base.path().join("outside-target");
        write_file(&outside.join("sentinel.txt"), b"keep");
        let link_fail_name = format!("{STAGE_PREFIX}lock-fail-link");
        let link_fail = base.path().join(&link_fail_name);
        let mut linked = false;
        let err = create_locked_stage_with(&link_fail, &link_fail_name, |stage| {
            fs::remove_dir(stage).unwrap();
            linked = create_directory_link(&outside, stage);
            if !linked {
                fs::create_dir(stage).unwrap();
            }
            Err(MigrationError::ConcurrentAccess {
                path: STAGE_LOCK_FILE.to_owned(),
            })
        })
        .unwrap_err();
        assert!(matches!(
            err,
            MigrationError::ConcurrentAccess { ref path } if path == STAGE_LOCK_FILE
        ));
        if linked {
            assert!(is_reparse_or_symlink(
                &fs::symlink_metadata(&link_fail).unwrap()
            ));
            assert_eq!(fs::read(outside.join("sentinel.txt")).unwrap(), b"keep");
            let _ = remove_tree_no_follow(&link_fail);
        } else {
            assert!(!link_fail.exists());
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_retry_honors_cancellation_during_verification_hashing() {
        struct HashHookGuard;
        impl Drop for HashHookGuard {
            fn drop(&mut self) {
                TEST_AFTER_HASH_READ.with(|slot| {
                    *slot.borrow_mut() = None;
                });
            }
        }

        let base = temp_root();
        let stage = base.path().join(format!("{STAGE_PREFIX}retry-cancel-hash"));
        let dst = base.path().join("destination-retry-cancel-hash");
        let payload = vec![b'x'; COPY_BUFFER_BYTES + 1024];
        let receipt = seed_verified_stage(&stage, &payload);
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_in_hook = Arc::clone(&cancel);
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let reads_in_hook = Arc::clone(&reads);

        TEST_AFTER_HASH_READ.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |rel| {
                if rel == "marker.txt" {
                    let count = reads_in_hook.fetch_add(1, Ordering::AcqRel) + 1;
                    if count == 1 {
                        cancel_in_hook.store(true, Ordering::Release);
                    }
                }
            }));
        });
        let _guard = HashHookGuard;

        let mut attempts = 0;
        let mut pauses = 0;
        let err = atomic_publish_directory_windows_with(
            &stage,
            &dst,
            Some((&receipt, Some(cancel.as_ref()))),
            || {
                attempts += 1;
                Err(io::Error::from_raw_os_error(ERROR_ACCESS_DENIED))
            },
            || pauses += 1,
        )
        .unwrap_err();
        drop(_guard);

        assert_eq!((attempts, pauses), (1, 1));
        assert_eq!(reads.load(Ordering::Acquire), 1);
        assert!(matches!(err, MigrationError::Cancelled));
        assert!(!dst.exists());
        assert!(stage.join("marker.txt").is_file());

        // Pre-cancelled verification must short-circuit even on tampered contents.
        write_file(&stage.join("marker.txt"), b"tampered");
        assert!(matches!(
            verify_migrated_destination_with_cancel(&stage, Some(cancel.as_ref())),
            Err(MigrationError::Cancelled)
        ));
    }

    #[test]
    fn b6_atomic_publish_refuses_concurrent_empty_destination_dir() {
        let base = temp_root();
        let src = base.path().join("src");
        seed_synthetic_gpui_root(&src);
        let dst = base.path().join("dst");
        let race_dst = dst.clone();
        let create_empty = |_: &Path| {
            fs::create_dir(&race_dst).unwrap();
            Ok(())
        };
        let plenty = |_: &Path| Ok(u64::MAX / 2);
        let hooks = ExecutionHooks {
            available_space: &plenty,
            cluster_size: &default_cluster,
            after_copy_file: None,
            before_publish: Some(&create_empty),
        };
        let err = execute_with_hooks(&src, &dst, &confirmed_options(), &hooks).unwrap_err();
        assert!(matches!(err, MigrationError::DestinationConflict { .. }));
        assert!(is_dir_empty(&dst, "dst").unwrap());
        assert!(detect_stale_stages(base.path()).unwrap().is_empty());

        // Exercise the OS no-replace primitive directly against an existing empty dir.
        let stage_name = format!("{STAGE_PREFIX}direct");
        let stage_dir = base.path().join(&stage_name);
        write_file(&stage_dir.join("marker.txt"), b"stage-data");
        let direct_err =
            atomic_publish_directory(base.path(), &stage_name, &stage_dir, &dst, None).unwrap_err();
        assert!(matches!(
            direct_err,
            MigrationError::DestinationConflict { .. }
        ));
        assert!(is_dir_empty(&dst, "dst").unwrap());
        assert!(stage_dir.join("marker.txt").is_file());

        // And directly against a symlink/junction target.
        let outside = base.path().join("outside-publish");
        fs::create_dir_all(&outside).unwrap();
        let linked = base.path().join("linked-publish");
        if create_directory_link(&outside, &linked) {
            let link_err =
                atomic_publish_directory(base.path(), &stage_name, &stage_dir, &linked, None)
                    .unwrap_err();
            assert!(matches!(link_err, MigrationError::ReparseLink { .. }));
            assert!(!outside.join("marker.txt").exists());
            let _ = remove_tree_no_follow(&linked);
        }
        let _ = remove_tree_no_follow(&stage_dir);
    }

    #[test]
    fn h1_excludes_malformed_optional_shell_prefs_and_validates_active_receipt_strictly() {
        let base = temp_root();
        let src = base.path().join("src");
        let (local_id, _) = seed_synthetic_gpui_root(&src);
        write_file(&src.join("shell-appearance.json"), b"{not-json");
        write_file(
            &src.join("shell-placement.json"),
            br#"{"x":0.0,"y":0.0,"width":99999.0,"height":760.0,"maximized":false}"#,
        );
        write_file(&src.join("home-order.json"), br#"{"version":99}"#);

        let dst = base.path().join("dst");
        let report = execute_library_migration(&src, &dst, &confirmed_options()).unwrap();
        assert!(!dst.join("shell-appearance.json").exists());
        assert!(!dst.join("shell-placement.json").exists());
        assert!(!dst.join("home-order.json").exists());
        assert!(
            report
                .excluded_entries
                .iter()
                .filter(|e| e.reason == ExcludedReason::MalformedOptionalPreference)
                .count()
                == 3
        );

        // Uppercase SHA-1 in active receipt must fail validation.
        let bad_sha_src = base.path().join("bad-sha");
        let (id2, _) = seed_synthetic_gpui_root(&bad_sha_src);
        write_file(
            &bad_sha_src.join(format!("game-files-v1/active/{id2}.json")),
            &serde_json::to_vec(&json!({
                "format": 1,
                "profileId": id2,
                "version": "26.3",
                "metadataSha1": "A".repeat(40),
                "platform": "windows-x86_64"
            }))
            .unwrap(),
        );
        assert!(matches!(
            inventory_library(
                &bad_sha_src,
                &base.path().join("bad-sha-dst"),
                &confirmed_options()
            ),
            Err(MigrationError::ValidationFailed { .. })
        ));
        let _ = local_id;
    }

    #[test]
    fn h2_rejects_hard_linked_source_file_and_linked_player_dir_in_rollback() {
        let base = temp_root();
        let src = base.path().join("src");
        let (local_id, _) = seed_synthetic_gpui_root(&src);
        let original = src.join(format!("instances-v1/{local_id}/game/options.txt"));
        let alias = base.path().join("hardlink-alias.txt");
        if fs::hard_link(&original, &alias).is_ok() {
            let err = inventory_library(&src, &base.path().join("dst"), &confirmed_options())
                .unwrap_err();
            assert!(matches!(err, MigrationError::UnsupportedEntry { .. }));
            fs::remove_file(&alias).unwrap();
        }

        let dst = base.path().join("dst-rb");
        execute_library_migration(&src, &dst, &confirmed_options()).unwrap();
        let outside = base.path().join("outside-player");
        fs::create_dir_all(&outside).unwrap();
        write_file(&outside.join("sample-save.json"), b"{}");
        let linked_player = dst.join("players/linked-player");
        if create_directory_link(&outside, &linked_player) {
            assert!(matches!(
                inspect_rollback_saves(&src, &dst),
                Err(MigrationError::ReparseLink { .. })
            ));
            let _ = remove_tree_no_follow(&linked_player);
        }
    }

    #[test]
    fn h3_reclaim_stale_stages_skips_active_and_unmarked_and_reclaims_unlocked() {
        let base = temp_root();
        let unmarked = base.path().join(format!("{STAGE_PREFIX}unmarked"));
        write_file(&unmarked.join("data"), b"keep");

        let active = base.path().join(format!("{STAGE_PREFIX}active"));
        fs::create_dir_all(&active).unwrap();
        let active_lock = create_stage_lock(&active).unwrap();
        write_file(&active.join("data"), b"keep");

        let orphan = base.path().join(format!("{STAGE_PREFIX}orphan"));
        fs::create_dir_all(&orphan).unwrap();
        let orphan_lock = create_stage_lock(&orphan).unwrap();
        write_file(&orphan.join("data"), b"remove-me");
        drop(orphan_lock);

        let report = reclaim_stale_stages(base.path()).unwrap();
        assert!(report
            .skipped_unverified
            .contains(&format!("{STAGE_PREFIX}unmarked")));
        assert!(report
            .skipped_active
            .contains(&format!("{STAGE_PREFIX}active")));
        assert!(report.reclaimed.contains(&format!("{STAGE_PREFIX}orphan")));
        assert!(unmarked.exists());
        assert!(active.exists());
        assert!(!orphan.exists());
        drop(active_lock);
    }

    #[test]
    fn h4_active_guard_blocks_cross_role_and_overlap_and_binds_inventory_digest() {
        let base = temp_root();
        let src = base.path().join("src");
        seed_synthetic_gpui_root(&src);
        let dst = base.path().join("dst");

        let g1 = ActiveMigrationGuard::acquire(&src, &dst).unwrap();
        // Cross-role: B's source equals A's destination.
        assert!(matches!(
            ActiveMigrationGuard::acquire(&dst, &base.path().join("other")),
            Err(MigrationError::ConcurrentAccess { .. })
        ));
        // Ancestor/descendant overlap.
        assert!(matches!(
            ActiveMigrationGuard::acquire(&src.join("personal"), &base.path().join("other2")),
            Err(MigrationError::ConcurrentAccess { .. })
        ));
        drop(g1);

        let inv = inventory_library(&src, &dst, &confirmed_options()).unwrap();
        let mut stale_opts = confirmed_options();
        stale_opts.expected_inventory_digest = Some("0".repeat(64));
        assert!(matches!(
            execute_library_migration(&src, &dst, &stale_opts),
            Err(MigrationError::SourceModified { .. })
        ));
        assert!(!dst.exists());

        let mut bound_opts = confirmed_options();
        bound_opts.expected_inventory_digest = Some(inv.inventory_digest);
        assert!(execute_library_migration(&src, &dst, &bound_opts).is_ok());
    }

    #[test]
    fn p2_cluster_size_redaction_content_index_shared_cache_skip_and_rollback_scope() {
        let base = temp_root();
        let src = base.path().join("src");
        let (local_id, _) = seed_synthetic_gpui_root(&src);
        write_file(
            &src.join(format!("instances-v1/{local_id}/content/view.bin")),
            b"view",
        );
        let valid_content_index = json!({
            "format": 1,
            "generation": 1,
            "entries": [{
                "filename": "example.jar",
                "kind": "mod",
                "size": 10,
                "sha1": "a".repeat(40),
                "sha512": "b".repeat(128),
                "source": { "kind": "local" },
                "enabled": true,
                "installedAt": 1
            }]
        });
        write_file(
            &src.join(format!("instances-v1/{local_id}/content-index.json")),
            &serde_json::to_vec(&valid_content_index).unwrap(),
        );
        write_file(&src.join("world-backups-v1/backup.zip"), b"wb-v1");

        // Larger cluster size produces larger space estimate.
        let dst = base.path().join("dst");
        let plenty = |_: &Path| Ok(u64::MAX / 2);
        let c64 = |_: &Path| Ok(65_536u64);
        let hooks64 = ExecutionHooks {
            available_space: &plenty,
            cluster_size: &c64,
            after_copy_file: None,
            before_publish: None,
        };
        let hooks4 = ExecutionHooks {
            available_space: &plenty,
            cluster_size: &default_cluster,
            after_copy_file: None,
            before_publish: None,
        };
        let (inv64, l64, a64) =
            prepare_migration(&src, &dst, &confirmed_options(), &hooks64).unwrap();
        drop((l64, a64));
        let (inv4, l4, a4) = prepare_migration(&src, &dst, &confirmed_options(), &hooks4).unwrap();
        drop((l4, a4));
        assert!(inv64.required_destination_bytes > inv4.required_destination_bytes);

        // Redaction hides parent directories for absolute paths.
        let redacted = display_path(&src);
        assert!(redacted.starts_with("<redacted>/"));
        assert!(!redacted.contains(&base.path().to_string_lossy().into_owned()));

        // include_shared_caches: false skips instance content view with warning.
        let mut no_cache = confirmed_options();
        no_cache.include_shared_caches = false;
        let dst_nocache = base.path().join("dst-nocache");
        let report_nc = execute_library_migration(&src, &dst_nocache, &no_cache).unwrap();
        assert!(!dst_nocache
            .join(format!("instances-v1/{local_id}/content"))
            .exists());
        assert!(report_nc
            .excluded_entries
            .iter()
            .any(|e| e.reason == ExcludedReason::SkippedInstanceView));

        // Rollback detects options.txt and world-backups-v1 modifications.
        let dst_full = base.path().join("dst-full");
        execute_library_migration(&src, &dst_full, &confirmed_options()).unwrap();
        write_file(
            &dst_full.join(format!("instances-v1/{local_id}/game/options.txt")),
            b"gamma:2.0\n",
        );
        write_file(&dst_full.join("world-backups-v1/backup.zip"), b"wb-v2");
        let rb = inspect_rollback_saves(&src, &dst_full).unwrap();
        assert!(rb.requires_explicit_confirmation);
        assert!(rb
            .newer_or_modified_saves
            .iter()
            .any(|p| p.ends_with("options.txt")));
        assert!(rb
            .newer_or_modified_saves
            .iter()
            .any(|p| p == "world-backups-v1/backup.zip"));

        // Malformed content-index.json fails validation.
        write_file(
            &src.join(format!("instances-v1/{local_id}/content-index.json")),
            br#"{"format":99,"generation":0,"entries":[]}"#,
        );
        assert!(matches!(
            inventory_library(&src, &base.path().join("dst-bad-ci"), &confirmed_options()),
            Err(MigrationError::ValidationFailed { .. })
        ));
    }

    #[test]
    fn rb1_preserves_user_saves_mods_configs_backups_and_jdk_files_with_sensitive_substrings() {
        let base = temp_root();
        let src = base.path().join("src");
        let (local_id, _) = seed_synthetic_gpui_root(&src);
        let runtime_hash = "b".repeat(64);
        let preserved_files = [
            (
                format!("instances-v1/{local_id}/game/saves/Secret Base/level.dat"),
                b"secret-base-save".as_slice(),
            ),
            (
                format!("instances-v1/{local_id}/game/saves/Vault Hunters/level.dat"),
                b"vault-hunters-save".as_slice(),
            ),
            (
                format!("instances-v1/{local_id}/game/mods/vault-mod.jar"),
                b"vault-mod-bytes".as_slice(),
            ),
            (
                format!("instances-v1/{local_id}/game/config/token-hud.toml"),
                b"enabled=true".as_slice(),
            ),
            (
                "world-backups-v1/credential-backup.zip".to_owned(),
                b"backup-zip".as_slice(),
            ),
            (
                format!("java-25-{runtime_hash}/home/lib/secret.properties"),
                b"k=v".as_slice(),
            ),
        ];
        for (rel, bytes) in &preserved_files {
            write_file(&src.join(rel), bytes);
        }

        let dst = base.path().join("dst");
        let report = execute_library_migration(&src, &dst, &confirmed_options()).unwrap();
        assert!(report.receipt.reauthentication_required);
        for (rel, bytes) in &preserved_files {
            assert_eq!(
                fs::read(dst.join(rel)).unwrap().as_slice(),
                *bytes,
                "expected {rel} to be preserved verbatim"
            );
            assert!(
                !report
                    .excluded_entries
                    .iter()
                    .any(|e| e.relative_path == *rel),
                "expected {rel} not to be excluded"
            );
        }
        assert!(verify_migrated_destination(&dst).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn h2r_detects_session_lock_unlink_and_recreate_during_copy() {
        let base = temp_root();
        let src = base.path().join("src");
        let (local_id, _) = seed_synthetic_gpui_root(&src);
        let world_lock = src.join(format!(
            "instances-v1/{local_id}/game/saves/Harbour/session.lock"
        ));
        let dst = base.path().join("dst");
        let replace_lock = |rel: &str, _: &Path| {
            if rel.ends_with("options.txt") {
                fs::remove_file(&world_lock).unwrap();
                write_file(&world_lock, b"");
            }
            Ok(())
        };
        let plenty = |_: &Path| Ok(u64::MAX / 2);
        let hooks = ExecutionHooks {
            available_space: &plenty,
            cluster_size: &default_cluster,
            after_copy_file: Some(&replace_lock),
            before_publish: None,
        };
        let err = execute_with_hooks(&src, &dst, &confirmed_options(), &hooks).unwrap_err();
        assert!(matches!(err, MigrationError::SourceModified { .. }));
        assert!(!dst.exists());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn rb2_macos_session_lock_migrates_unlocked_and_rejects_cross_process_writer() {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};

        let base = temp_root();
        let src = base.path().join("src");
        let (local_id, _) = seed_synthetic_gpui_root(&src);
        let world_lock = src.join(format!(
            "instances-v1/{local_id}/game/saves/Harbour/session.lock"
        ));
        let dst = base.path().join("dst");

        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "rb2_macos_session_lock_child_helper",
                "--ignored",
                "--nocapture",
            ])
            .env("CARBON_TEST_HOLD_SESSION_LOCK", &world_lock)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // libtest prints its banner first and can prefix output with a test name.
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        loop {
            line.clear();
            if stdout.read_line(&mut line).unwrap() == 0 {
                let status = child.wait().unwrap();
                panic!("The lock helper exited before locking the world: {status}");
            }
            if line.split_whitespace().any(|word| word == "LOCKED") {
                break;
            }
        }

        let contended = execute_library_migration(&src, &dst, &confirmed_options());
        drop(child.stdin.take());
        let status = child.wait().unwrap();
        assert!(status.success());
        assert!(matches!(
            contended,
            Err(MigrationError::ConcurrentAccess { .. })
        ));
        assert!(!dst.exists());

        // Once the cross-process writer releases session.lock, migration succeeds.
        assert!(execute_library_migration(&src, &dst, &confirmed_options()).is_ok());
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn rb2_macos_session_lock_child_helper() {
        use std::os::fd::AsRawFd;
        let Some(path) = std::env::var_os("CARBON_TEST_HOLD_SESSION_LOCK") else {
            return;
        };
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .unwrap();
        // SAFETY: zero representation is valid for `libc::flock`; fd lives for this call.
        let mut lock: libc::flock = unsafe { std::mem::zeroed() };
        lock.l_type = libc::F_WRLCK;
        lock.l_whence = libc::SEEK_SET as libc::c_short;
        assert_eq!(
            unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &lock) },
            0
        );
        println!("LOCKED");
        let _ = io::stdout().flush();
        let mut buf = [0u8; 1];
        let _ = io::stdin().read(&mut buf);
    }

    #[cfg(unix)]
    #[test]
    fn x1_unix_statvfs_block_size_prefers_frsize_over_bsize() {
        assert_eq!(unix_statvfs_block_size(4096, 1_048_576), 4096);
        assert_eq!(unix_statvfs_block_size(0, 8192), 8192);
    }

    #[test]
    fn f1_inventory_with_missing_dest_parent_validates_ancestors_probes_existing_and_matches_digest(
    ) {
        use std::cell::RefCell;

        let base = temp_root();
        let src = base.path().join("src");
        seed_synthetic_gpui_root(&src);
        let ancestor_stage = base.path().join(format!("{STAGE_PREFIX}sibling"));
        fs::create_dir(&ancestor_stage).unwrap();
        let base_entries_before = sorted_dir_names(base.path()).unwrap();

        let app_root = base.path().join("app-root");
        let missing_parent = app_root.join("nested");
        let dst = missing_parent.join("library-v1");
        let expected_ancestor = base.path().canonicalize().unwrap();

        let space_probes = RefCell::new(Vec::new());
        let cluster_probes = RefCell::new(Vec::new());
        let space_probe = |p: &Path| {
            space_probes.borrow_mut().push(p.to_path_buf());
            Ok(42_000_000_000u64)
        };
        let cluster_probe = |p: &Path| {
            cluster_probes.borrow_mut().push(p.to_path_buf());
            Ok(8192u64)
        };
        let probe_hooks = ExecutionHooks {
            available_space: &space_probe,
            cluster_size: &cluster_probe,
            after_copy_file: None,
            before_publish: None,
        };
        let (inv_hooked, locks, active) = prepare_migration_with_mode(
            &src,
            &dst,
            &confirmed_options(),
            &probe_hooks,
            PrepareMode::Inventory,
        )
        .unwrap();
        drop((locks, active));
        assert_eq!(*space_probes.borrow(), vec![expected_ancestor.clone()]);
        assert_eq!(*cluster_probes.borrow(), vec![expected_ancestor.clone()]);
        assert_eq!(inv_hooked.available_destination_bytes, 42_000_000_000u64);
        assert_eq!(inv_hooked.allocation_block_bytes, 8192u64);
        assert!(inv_hooked.stale_stages_in_destination_parent.is_empty());
        assert!(!app_root.exists());
        assert_eq!(sorted_dir_names(base.path()).unwrap(), base_entries_before);

        // Public read-only inventory must create nothing and skip ancestor stale stages.
        let inv_before = inventory_library(&src, &dst, &confirmed_options()).unwrap();
        assert!(!app_root.exists());
        assert!(!missing_parent.exists());
        assert!(!dst.exists());
        assert_eq!(sorted_dir_names(base.path()).unwrap(), base_entries_before);
        assert_eq!(
            inv_before.destination_parent_canonical,
            expected_ancestor.join("app-root").join("nested")
        );
        assert_eq!(
            inv_before.destination_path,
            inv_before.destination_parent_canonical.join("library-v1")
        );
        assert!(inv_before.stale_stages_in_destination_parent.is_empty());

        // Insufficient space is detected against the nearest existing ancestor without writing.
        let low = |_: &Path| Ok(128u64);
        let low_hooks = ExecutionHooks {
            available_space: &low,
            cluster_size: &default_cluster,
            after_copy_file: None,
            before_publish: None,
        };
        let (inv_low, low_locks, low_active) = prepare_migration_with_mode(
            &src,
            &dst,
            &confirmed_options(),
            &low_hooks,
            PrepareMode::Inventory,
        )
        .unwrap();
        drop((low_locks, low_active));
        assert!(!inv_low.has_sufficient_space());
        assert!(!app_root.exists());

        // Write-phase execution must still fail closed when destination parent is absent.
        assert!(matches!(
            execute_library_migration(&src, &dst, &confirmed_options()),
            Err(MigrationError::Io { .. })
        ));
        assert!(!app_root.exists());

        // Overlapping destination under source with missing parent is rejected.
        assert!(matches!(
            inventory_library(
                &src,
                &src.join("missing-parent/library-v1"),
                &confirmed_options()
            ),
            Err(MigrationError::OverlappingRoots)
        ));
        assert!(!src.join("missing-parent").exists());

        // Regular file ancestor behind missing segments is rejected.
        let not_a_dir = base.path().join("not-a-dir");
        write_file(&not_a_dir, b"file");
        assert!(matches!(
            inventory_library(
                &src,
                &not_a_dir.join("missing-parent/library-v1"),
                &confirmed_options()
            ),
            Err(MigrationError::InvalidPath {
                role: "destination parent",
                ..
            })
        ));

        // After creating the parent, inventory digest and space parameters remain identical.
        fs::create_dir_all(&missing_parent).unwrap();
        let inv_after = inventory_library(&src, &dst, &confirmed_options()).unwrap();
        assert_eq!(inv_before.inventory_digest, inv_after.inventory_digest);
        assert_eq!(
            inv_before.destination_parent_canonical,
            inv_after.destination_parent_canonical
        );
        assert_eq!(inv_before.destination_path, inv_after.destination_path);
        assert_eq!(
            inv_before.allocation_block_bytes,
            inv_after.allocation_block_bytes
        );
        assert_eq!(
            inv_before.required_destination_bytes,
            inv_after.required_destination_bytes
        );

        let mut bound_opts = confirmed_options();
        bound_opts.expected_inventory_digest = Some(inv_before.inventory_digest);
        execute_library_migration(&src, &dst, &bound_opts).unwrap();
        assert!(verify_migrated_destination(&dst).is_ok());
    }

    #[test]
    fn f1_inventory_missing_dest_parent_allows_unrelated_sibling_links_and_rejects_linked_ancestors(
    ) {
        let base = temp_root();
        let src = base.path().join("src");
        seed_synthetic_gpui_root(&src);
        let outside = base.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        write_file(&outside.join("sentinel.txt"), b"keep");

        let sibling_link = base.path().join("sibling-link");
        if create_directory_link(&outside, &sibling_link) {
            // An unrelated sibling link must not block inventory of a missing destination parent.
            let missing_dst = base.path().join("new-parent/library-v1");
            let inv = inventory_library(&src, &missing_dst, &confirmed_options()).unwrap();
            assert!(!base.path().join("new-parent").exists());
            assert!(inv.stale_stages_in_destination_parent.is_empty());
            assert_eq!(fs::read(outside.join("sentinel.txt")).unwrap(), b"keep");
            assert_eq!(sorted_dir_names(&outside).unwrap(), vec!["sentinel.txt"]);

            // A linked ancestor with missing or existing child segments must be refused.
            let linked_missing_dst = sibling_link.join("missing-child/library-v1");
            assert!(matches!(
                inventory_library(&src, &linked_missing_dst, &confirmed_options()),
                Err(MigrationError::ReparseLink { .. })
            ));
            assert!(!outside.join("missing-child").exists());

            fs::create_dir_all(outside.join("existing-child")).unwrap();
            let linked_existing_dst = sibling_link.join("existing-child/library-v1");
            assert!(matches!(
                inventory_library(&src, &linked_existing_dst, &confirmed_options()),
                Err(MigrationError::ReparseLink { .. })
            ));

            let linked_direct_dst = sibling_link.join("library-v1");
            assert!(matches!(
                inventory_library(&src, &linked_direct_dst, &confirmed_options()),
                Err(MigrationError::ReparseLink { .. })
            ));
            let _ = remove_tree_no_follow(&sibling_link);
        }

        // A dangling symlink or junction ancestor must also be refused.
        let dangling_target = base.path().join("dangling-target");
        fs::create_dir_all(&dangling_target).unwrap();
        let dangling_link = base.path().join("dangling-parent");
        if create_directory_link(&dangling_target, &dangling_link) {
            fs::remove_dir(&dangling_target).unwrap();
            assert!(matches!(
                inventory_library(
                    &src,
                    &dangling_link.join("missing-child/library-v1"),
                    &confirmed_options()
                ),
                Err(MigrationError::ReparseLink { .. })
            ));
            assert!(matches!(
                inventory_library(
                    &src,
                    &dangling_link.join("library-v1"),
                    &confirmed_options()
                ),
                Err(MigrationError::ReparseLink { .. })
            ));
            let _ = remove_tree_no_follow(&dangling_link);
        } else {
            let _ = fs::remove_dir(&dangling_target);
        }
    }
}
