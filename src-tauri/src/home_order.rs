// SPDX-License-Identifier: MPL-2.0
//! Tauri bridge porting GPUI's `home.rs` `home-order.json` instance pin and
//! recent-order persistence.
//!
//! Preserves the GPUI schema (`{ version: 1, pinned: Uuid[], recent: Uuid[] }`,
//! omitting `deny_unknown_fields` and defaulting omitted fields for legacy
//! compatibility), the 32 KiB file budget, and the 128-entry caps matching
//! `library_migration.rs`. Only instance profile UUIDs are persisted (no world
//! pins and no filesystem paths).
//!
//! All commands require the `main` window, verify profile IDs against the
//! existing initialized personal library without creating any library files or
//! directories, refuse symlinks, Windows reparse points, non-regular entries,
//! and hardlinks, serialize operations through [`HomeOrderState`], and publish
//! updates via a same-directory atomic replace.

use crate::Library;
use carbon_profiles::{
    validation::{self, ValidationState},
    Profile,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File, Metadata, OpenOptions, TryLockError},
    io::{self, Read, Write},
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
};
use tauri::{State, WebviewWindow};
use uuid::{Uuid, Version};

const ORDER_FILE: &str = "home-order.json";
/// Two capped UUID lists need about 10 KiB, matching GPUI `home.rs` and
/// `library_migration.rs::MAX_HOME_ORDER_BYTES`.
const ORDER_FILE_LIMIT: u64 = 32 * 1024;
const ORDER_VERSION: u32 = 1;
const MAX_PINNED: usize = 128;
const MAX_RECENT: usize = 128;

const PERSONAL_DIR: &str = "personal";
const PROFILES_INDEX_FILE: &str = "profiles.json";
const PROFILES_LOCK_FILE: &str = "profiles.lock";
const INITIALIZED_MARKER: &str = "initialized";
const IMPORT_JOURNAL_FILE: &str = "pack-import.json";
const MAX_PROFILES_INDEX_BYTES: u64 = 4 * 1024 * 1024;

#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
#[cfg(windows)]
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
#[cfg(windows)]
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

const MAIN_WINDOW_ONLY: &str = "Home order commands are only available to the main window.";
const INVALID_PROFILE_ID: &str = "Invalid profile identity. Reload the profile library.";
const MISSING_PROFILE: &str = "This personal profile is unavailable. Reload the profile library.";
const INVALID_LIBRARY_ROOT: &str =
    "Expected a regular profile directory. Linked directories are refused.";
const INVALID_LIBRARY_FILE: &str =
    "Expected a regular profile file. Links and special files are refused.";
const INVALID_ORDER_FILE: &str =
    "Expected a regular home-order.json file. Links and special files are refused.";
const UNREADABLE_ORDER_FILE: &str =
    "Could not update home-order.json because it is unreadable or uses an unsupported version. Preserve the file before retrying.";
const LIBRARY_BUSY: &str = "The personal library is in use. Try again shortly.";
const LOCK_UNAVAILABLE: &str = "Could not read the personal library lock.";
const INVALID_LIBRARY_INDEX: &str =
    "Personal profile metadata is unreadable. Restore the library from a backup.";
const LIBRARY_READ_FAILED: &str = "Could not read the personal profile library.";
const ORDER_READ_FAILED: &str = "Could not read home-order.json.";
const ORDER_SAVE_FAILED: &str = "Could not save Home ordering.";
const ORDER_TOO_LARGE: &str = "Home ordering exceeds the supported 32 KiB limit.";
const PIN_LIMIT_REACHED: &str =
    "You can pin up to 128 instances. Unpin one before pinning another.";
const STATE_UNAVAILABLE: &str =
    "Home ordering state is unavailable. Restart Carbon Desktop and try again.";
const INTERRUPTED_READ: &str = "Reading Home ordering was interrupted.";
const INTERRUPTED_SAVE: &str = "Saving Home ordering was interrupted.";

/// In-process serialization guard for `home-order.json` reads and updates.
/// Register once with `tauri::Builder::manage(home_order::HomeOrderState::default())`.
#[derive(Clone, Default)]
pub struct HomeOrderState {
    lock: Arc<Mutex<()>>,
}

impl HomeOrderState {
    fn lock_serialized(&self) -> Result<MutexGuard<'_, ()>, String> {
        self.lock.lock().map_err(|_| STATE_UNAVAILABLE.to_owned())
    }
}

/// Ordered instance UUID lists returned to the renderer.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeOrderDto {
    pub pinned: Vec<String>,
    pub recent: Vec<String>,
}

/// Persisted v1 `home-order.json` document. Intentionally omits
/// `deny_unknown_fields` and defaults missing fields to match GPUI `home.rs`
/// and `library_migration.rs::StoredHomeOrder`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct HomeOrder {
    #[serde(default = "order_version")]
    version: u32,
    #[serde(default)]
    pinned: Vec<Uuid>,
    #[serde(default)]
    recent: Vec<Uuid>,
}

const fn order_version() -> u32 {
    ORDER_VERSION
}

impl Default for HomeOrder {
    fn default() -> Self {
        Self {
            version: ORDER_VERSION,
            pinned: Vec::new(),
            recent: Vec::new(),
        }
    }
}

impl HomeOrder {
    fn dedup_preserve_order(ids: &mut Vec<Uuid>) -> bool {
        let mut seen = HashSet::with_capacity(ids.len());
        let before = ids.len();
        ids.retain(|id| seen.insert(*id));
        ids.len() != before
    }

    /// Deduplicate preserving first occurrence. Returns `true` if any duplicate
    /// was removed.
    fn sanitize(&mut self) -> bool {
        let changed_pinned = Self::dedup_preserve_order(&mut self.pinned);
        let changed_recent = Self::dedup_preserve_order(&mut self.recent);
        changed_pinned || changed_recent
    }

    fn retain_known(&mut self, known: &HashSet<Uuid>) {
        self.pinned.retain(|id| known.contains(id));
        self.recent.retain(|id| known.contains(id));
    }

    fn to_dto(&self, known: &HashSet<Uuid>) -> HomeOrderDto {
        let filter = |ids: &[Uuid]| -> Vec<String> {
            let mut seen = HashSet::new();
            ids.iter()
                .filter(|&&id| known.contains(&id) && seen.insert(id))
                .map(ToString::to_string)
                .collect()
        };
        HomeOrderDto {
            pinned: filter(&self.pinned),
            recent: filter(&self.recent),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExistingLibrary {
    version: u32,
    profiles: Vec<Profile>,
}

enum BoundedRead {
    Bytes(Vec<u8>),
    Oversized,
}

enum LoadedOrder {
    Missing,
    Valid { order: HomeOrder, deduped: bool },
    Invalid,
}

fn ensure_main_label(label: &str) -> Result<(), String> {
    if label != "main" {
        return Err(MAIN_WINDOW_ONLY.to_owned());
    }
    Ok(())
}

fn ensure_main(window: &WebviewWindow) -> Result<(), String> {
    ensure_main_label(window.label())
}

fn ensure_random_profile_id(profile_id: Uuid) -> Result<(), String> {
    if profile_id.get_version() != Some(Version::Random) {
        return Err(INVALID_PROFILE_ID.to_owned());
    }
    Ok(())
}

async fn blocking<T: Send + 'static>(
    interrupted: &'static str,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| interrupted.to_owned())?
}

fn validate_root_syntax(root: &Path) -> Result<(), String> {
    let raw = root.as_os_str();
    if raw.is_empty() || !root.is_absolute() {
        return Err(INVALID_LIBRARY_ROOT.to_owned());
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        if raw.as_bytes().contains(&0) {
            return Err(INVALID_LIBRARY_ROOT.to_owned());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use std::path::{Component, Prefix};
        if raw.encode_wide().any(|unit| unit == 0) {
            return Err(INVALID_LIBRARY_ROOT.to_owned());
        }
        if !matches!(
            root.components().next(),
            Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        ) {
            return Err(INVALID_LIBRARY_ROOT.to_owned());
        }
    }
    if raw
        .as_encoded_bytes()
        .split(|b| *b == b'/' || (cfg!(windows) && *b == b'\\'))
        .any(|part| part == b"." || part == b"..")
    {
        return Err(INVALID_LIBRARY_ROOT.to_owned());
    }
    Ok(())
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

#[cfg(windows)]
fn windows_is_single_regular(file: &File) -> io::Result<bool> {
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
    // SAFETY: `file` is a live open handle and `info` matches the 52-byte Win32
    // `BY_HANDLE_FILE_INFORMATION` layout.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle().cast(), info.as_mut_ptr()) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `GetFileInformationByHandle` succeeded and initialized `info`.
    let info = unsafe { info.assume_init() };
    Ok(info.n_number_of_links == 1
        && info.dw_file_attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
        && info.dw_file_attributes & FILE_ATTRIBUTE_DIRECTORY == 0)
}

fn ensure_existing_ordinary_dir(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !is_reparse_or_symlink(&meta) && meta.is_dir() => Ok(true),
        Ok(_) => Err(INVALID_LIBRARY_ROOT.to_owned()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(INVALID_LIBRARY_ROOT.to_owned()),
    }
}

fn ensure_ordinary_optional_file(path: &Path, link_err: &'static str) -> Result<bool, String> {
    Ok(open_regular_read_checked(path, link_err, link_err)?.is_some())
}

fn open_regular_read_checked(
    path: &Path,
    link_err: &'static str,
    io_err: &'static str,
) -> Result<Option<File>, String> {
    let link_meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(io_err.to_owned()),
    };
    if is_reparse_or_symlink(&link_meta) || !link_meta.is_file() {
        return Err(link_err.to_owned());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        #[cfg(unix)]
        Err(err) if err.raw_os_error() == Some(libc::ELOOP) => return Err(link_err.to_owned()),
        Err(_) => return Err(io_err.to_owned()),
    };
    let open_meta = file.metadata().map_err(|_| io_err.to_owned())?;
    if is_reparse_or_symlink(&open_meta) || !open_meta.is_file() {
        return Err(link_err.to_owned());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if open_meta.dev() != link_meta.dev()
            || open_meta.ino() != link_meta.ino()
            || open_meta.nlink() != 1
        {
            return Err(link_err.to_owned());
        }
    }
    #[cfg(windows)]
    {
        if !windows_is_single_regular(&file).map_err(|_| io_err.to_owned())? {
            return Err(link_err.to_owned());
        }
    }
    Ok(Some(file))
}

fn read_bounded_optional(
    path: &Path,
    limit: u64,
    link_err: &'static str,
    io_err: &'static str,
) -> Result<Option<BoundedRead>, String> {
    let Some(file) = open_regular_read_checked(path, link_err, io_err)? else {
        return Ok(None);
    };
    let meta = file.metadata().map_err(|_| io_err.to_owned())?;
    if meta.len() > limit {
        return Ok(Some(BoundedRead::Oversized));
    }
    let mut bytes = Vec::with_capacity(meta.len().min(limit) as usize);
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| io_err.to_owned())?;
    if bytes.len() as u64 > limit {
        return Ok(Some(BoundedRead::Oversized));
    }
    Ok(Some(BoundedRead::Bytes(bytes)))
}

/// Read initialized personal profile IDs without creating any directory, lock,
/// marker, or index file. Matches `carbon_profiles::storage::existing` checks
/// plus explicit no-link / no-reparse / single-link verification.
fn read_existing_profile_ids(root: &Path) -> Result<Option<HashSet<Uuid>>, String> {
    if !ensure_existing_ordinary_dir(root)? {
        return Ok(None);
    }
    let personal = root.join(PERSONAL_DIR);
    if !ensure_existing_ordinary_dir(&personal)? {
        return Ok(None);
    }
    let Some(lock) = open_regular_read_checked(
        &personal.join(PROFILES_LOCK_FILE),
        INVALID_LIBRARY_FILE,
        LOCK_UNAVAILABLE,
    )?
    else {
        return Ok(None);
    };
    lock.try_lock_shared().map_err(|err| match err {
        TryLockError::WouldBlock => LIBRARY_BUSY.to_owned(),
        TryLockError::Error(_) => LOCK_UNAVAILABLE.to_owned(),
    })?;
    if !ensure_ordinary_optional_file(&personal.join(INITIALIZED_MARKER), INVALID_LIBRARY_FILE)?
        || ensure_ordinary_optional_file(&personal.join(IMPORT_JOURNAL_FILE), INVALID_LIBRARY_FILE)?
    {
        return Ok(None);
    }
    let index_read = read_bounded_optional(
        &personal.join(PROFILES_INDEX_FILE),
        MAX_PROFILES_INDEX_BYTES,
        INVALID_LIBRARY_FILE,
        LIBRARY_READ_FAILED,
    )?;
    let bytes = match index_read {
        None => return Ok(None),
        Some(BoundedRead::Oversized) => {
            return Err(
                "The personal profile library exceeds the supported size. Preserve the library."
                    .to_owned(),
            );
        }
        Some(BoundedRead::Bytes(bytes)) => bytes,
    };
    let library: ExistingLibrary =
        serde_json::from_slice(&bytes).map_err(|_| INVALID_LIBRARY_INDEX.to_owned())?;
    if library.version != 1 {
        return Err(
            "The personal profile library version is unsupported. Preserve the library.".to_owned(),
        );
    }
    let mut known = HashSet::with_capacity(library.profiles.len());
    for profile in &library.profiles {
        if profile.id.get_version() != Some(Version::Random)
            || validation::validate(profile).state == ValidationState::Invalid
            || !known.insert(profile.id)
        {
            return Err(INVALID_LIBRARY_INDEX.to_owned());
        }
    }
    Ok(Some(known))
}

fn load_order(root: &Path) -> Result<LoadedOrder, String> {
    let path = root.join(ORDER_FILE);
    let read = read_bounded_optional(
        &path,
        ORDER_FILE_LIMIT,
        INVALID_ORDER_FILE,
        ORDER_READ_FAILED,
    )?;
    let bytes = match read {
        None => return Ok(LoadedOrder::Missing),
        Some(BoundedRead::Oversized) => return Ok(LoadedOrder::Invalid),
        Some(BoundedRead::Bytes(bytes)) => bytes,
    };
    let Ok(mut order) = serde_json::from_slice::<HomeOrder>(&bytes) else {
        return Ok(LoadedOrder::Invalid);
    };
    if order.version != ORDER_VERSION
        || order.pinned.len() > MAX_PINNED
        || order.recent.len() > MAX_RECENT
    {
        return Ok(LoadedOrder::Invalid);
    }
    let deduped = order.sanitize();
    Ok(LoadedOrder::Valid { order, deduped })
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = OpenOptions::new();
    options.read(true);
    options.custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC);
    let dir = options
        .open(path)
        .map_err(|_| ORDER_SAVE_FAILED.to_owned())?;
    dir.sync_all().map_err(|_| ORDER_SAVE_FAILED.to_owned())
}

#[cfg(not(unix))]
fn sync_directory(_path: &Path) -> Result<(), String> {
    Ok(())
}

fn write_order_atomic(root: &Path, order: &HomeOrder) -> Result<(), String> {
    if !ensure_existing_ordinary_dir(root)? {
        return Err(MISSING_PROFILE.to_owned());
    }
    let dest = root.join(ORDER_FILE);
    ensure_ordinary_optional_file(&dest, INVALID_ORDER_FILE)?;

    let bytes = serde_json::to_vec(order).map_err(|_| ORDER_SAVE_FAILED.to_owned())?;
    if bytes.len() as u64 > ORDER_FILE_LIMIT {
        return Err(ORDER_TOO_LARGE.to_owned());
    }

    let mut staged =
        tempfile::NamedTempFile::new_in(root).map_err(|_| ORDER_SAVE_FAILED.to_owned())?;
    staged
        .write_all(&bytes)
        .and_then(|()| staged.flush())
        .and_then(|()| staged.as_file().sync_all())
        .map_err(|_| ORDER_SAVE_FAILED.to_owned())?;

    if !ensure_existing_ordinary_dir(root)? {
        return Err(MISSING_PROFILE.to_owned());
    }
    ensure_ordinary_optional_file(&dest, INVALID_ORDER_FILE)?;
    staged
        .persist(&dest)
        .map_err(|_| ORDER_SAVE_FAILED.to_owned())?;
    sync_directory(root)
}

fn read_home_order_impl(root: &Path) -> Result<HomeOrderDto, String> {
    validate_root_syntax(root)?;
    if !ensure_existing_ordinary_dir(root)? {
        return Ok(HomeOrderDto::default());
    }
    let order = match load_order(root)? {
        LoadedOrder::Valid { order, .. } => order,
        LoadedOrder::Missing | LoadedOrder::Invalid => HomeOrder::default(),
    };
    let Some(known) = read_existing_profile_ids(root)? else {
        return Ok(HomeOrderDto::default());
    };
    Ok(order.to_dto(&known))
}

fn mutate_home_order_impl(
    root: &Path,
    profile_id: Uuid,
    mutate: impl FnOnce(&mut HomeOrder) -> Result<(), String>,
) -> Result<HomeOrderDto, String> {
    ensure_random_profile_id(profile_id)?;
    validate_root_syntax(root)?;
    if !ensure_existing_ordinary_dir(root)? {
        return Err(MISSING_PROFILE.to_owned());
    }
    let known = read_existing_profile_ids(root)?.ok_or_else(|| MISSING_PROFILE.to_owned())?;
    if !known.contains(&profile_id) {
        return Err(MISSING_PROFILE.to_owned());
    }
    let (existed, mut order, deduped) = match load_order(root)? {
        LoadedOrder::Missing => (false, HomeOrder::default(), false),
        LoadedOrder::Valid { order, deduped } => (true, order, deduped),
        LoadedOrder::Invalid => return Err(UNREADABLE_ORDER_FILE.to_owned()),
    };
    let before = order.clone();
    order.retain_known(&known);
    mutate(&mut order)?;

    let should_write = if existed {
        deduped || order != before
    } else {
        !order.pinned.is_empty() || !order.recent.is_empty()
    };
    if should_write {
        write_order_atomic(root, &order)?;
    }
    Ok(order.to_dto(&known))
}

fn set_instance_pin_impl(
    root: &Path,
    profile_id: Uuid,
    pinned: bool,
) -> Result<HomeOrderDto, String> {
    mutate_home_order_impl(root, profile_id, |order| {
        if pinned {
            if !order.pinned.contains(&profile_id) {
                if order.pinned.len() >= MAX_PINNED {
                    return Err(PIN_LIMIT_REACHED.to_owned());
                }
                order.pinned.push(profile_id);
            }
        } else {
            order.pinned.retain(|candidate| *candidate != profile_id);
        }
        Ok(())
    })
}

fn touch_recent_instance_impl(root: &Path, profile_id: Uuid) -> Result<HomeOrderDto, String> {
    mutate_home_order_impl(root, profile_id, |order| {
        order.recent.retain(|candidate| *candidate != profile_id);
        order.recent.insert(0, profile_id);
        order.recent.truncate(MAX_RECENT);
        Ok(())
    })
}

#[tauri::command]
pub async fn read_home_order(
    window: WebviewWindow,
    root: State<'_, Library>,
    state: State<'_, HomeOrderState>,
) -> Result<HomeOrderDto, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    let state = state.inner().clone();
    blocking(INTERRUPTED_READ, move || {
        let _guard = state.lock_serialized()?;
        read_home_order_impl(&path)
    })
    .await
}

#[tauri::command]
pub async fn set_instance_pin(
    window: WebviewWindow,
    root: State<'_, Library>,
    state: State<'_, HomeOrderState>,
    profile_id: Uuid,
    pinned: bool,
) -> Result<HomeOrderDto, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    let state = state.inner().clone();
    blocking(INTERRUPTED_SAVE, move || {
        let _guard = state.lock_serialized()?;
        set_instance_pin_impl(&path, profile_id, pinned)
    })
    .await
}

#[tauri::command]
pub async fn touch_recent_instance(
    window: WebviewWindow,
    root: State<'_, Library>,
    state: State<'_, HomeOrderState>,
    profile_id: Uuid,
) -> Result<HomeOrderDto, String> {
    ensure_main(&window)?;
    let path = root.0.clone();
    let state = state.inner().clone();
    blocking(INTERRUPTED_SAVE, move || {
        let _guard = state.lock_serialized()?;
        touch_recent_instance_impl(&path, profile_id)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_profiles::{ProfileAction, VanillaVersion};
    use std::thread;

    fn create_profile(root: &Path, name: &str) -> Uuid {
        carbon_profiles::change(
            root,
            ProfileAction::Create {
                name: name.to_owned(),
                version: VanillaVersion::Release26_3,
                memory_mib: 2048,
                window_width: 1280,
                window_height: 720,
            },
        )
        .unwrap()
        .into_iter()
        .find(|profile| profile.name == name)
        .unwrap()
        .id
    }

    fn seed_profiles_index(root: &Path, count: usize) -> Vec<Uuid> {
        let personal = root.join(PERSONAL_DIR);
        fs::create_dir_all(&personal).unwrap();
        fs::write(personal.join(PROFILES_LOCK_FILE), b"").unwrap();
        fs::write(personal.join(INITIALIZED_MARKER), b"").unwrap();
        let ids: Vec<Uuid> = (0..count).map(|_| Uuid::new_v4()).collect();
        let profiles: Vec<Profile> = ids
            .iter()
            .enumerate()
            .map(|(index, &id)| Profile {
                icon_id: None,
                imported_pack: None,
                server_address: None,
                id,
                name: format!("Instance {index}"),
                version: VanillaVersion::Release26_3,
                memory_mib: 2048,
                window_width: 1280,
                window_height: 720,
            })
            .collect();
        let json = serde_json::json!({ "version": 1, "profiles": profiles });
        fs::write(
            personal.join(PROFILES_INDEX_FILE),
            serde_json::to_vec(&json).unwrap(),
        )
        .unwrap();
        ids
    }

    #[cfg(unix)]
    fn link_directory(target: &Path, link: &Path) {
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    #[cfg(windows)]
    fn link_directory(target: &Path, link: &Path) {
        use std::process::{Command, Stdio};
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return;
        }
        let status = Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("run mklink for the reparse-point fixture");
        assert!(status.success(), "create a directory junction fixture");
    }

    #[cfg(unix)]
    fn try_link_file(target: &Path, link: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).unwrap();
        true
    }

    #[cfg(windows)]
    fn try_link_file(target: &Path, link: &Path) -> bool {
        const ERROR_PRIVILEGE_NOT_HELD: i32 = 1314;
        match std::os::windows::fs::symlink_file(target, link) {
            Ok(()) => true,
            Err(err) if err.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD) => false,
            Err(err) => panic!("unexpected symlink_file error: {err}"),
        }
    }

    #[test]
    fn main_window_and_random_id_guards_reject_untrusted_callers() {
        assert!(ensure_main_label("main").is_ok());
        for label in ["", "account", "popup", "MAIN", "main-2"] {
            assert_eq!(ensure_main_label(label).unwrap_err(), MAIN_WINDOW_ONLY);
        }

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        for invalid in [Uuid::nil(), Uuid::from_u128(42)] {
            assert_eq!(
                set_instance_pin_impl(&root, invalid, true).unwrap_err(),
                INVALID_PROFILE_ID
            );
            assert_eq!(
                touch_recent_instance_impl(&root, invalid).unwrap_err(),
                INVALID_PROFILE_ID
            );
        }
        assert!(!root.exists(), "invalid ID checks must not create library");
    }

    #[test]
    fn missing_or_uninitialized_library_never_creates_files() {
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("missing-library");
        let id = Uuid::new_v4();

        assert_eq!(
            read_home_order_impl(&missing).unwrap(),
            HomeOrderDto::default()
        );
        assert_eq!(
            set_instance_pin_impl(&missing, id, true).unwrap_err(),
            MISSING_PROFILE
        );
        assert_eq!(
            touch_recent_instance_impl(&missing, id).unwrap_err(),
            MISSING_PROFILE
        );
        assert!(!missing.exists());

        let empty_root = temp.path().join("empty-root");
        fs::create_dir(&empty_root).unwrap();
        assert_eq!(
            read_home_order_impl(&empty_root).unwrap(),
            HomeOrderDto::default()
        );
        assert_eq!(
            set_instance_pin_impl(&empty_root, id, true).unwrap_err(),
            MISSING_PROFILE
        );
        assert_eq!(fs::read_dir(&empty_root).unwrap().count(), 0);

        // Uninitialized personal directory (missing marker and lock).
        let uninit = temp.path().join("uninit");
        fs::create_dir_all(uninit.join(PERSONAL_DIR)).unwrap();
        fs::write(
            uninit.join(PERSONAL_DIR).join(PROFILES_INDEX_FILE),
            br#"{"version":1,"profiles":[]}"#,
        )
        .unwrap();
        assert_eq!(
            read_home_order_impl(&uninit).unwrap(),
            HomeOrderDto::default()
        );
        assert_eq!(
            set_instance_pin_impl(&uninit, id, true).unwrap_err(),
            MISSING_PROFILE
        );
        assert!(!uninit.join(ORDER_FILE).exists());
        assert!(!uninit.join(PERSONAL_DIR).join(INITIALIZED_MARKER).exists());
        assert!(!uninit.join(PERSONAL_DIR).join(PROFILES_LOCK_FILE).exists());

        // Interrupted pack import journal blocks mutations without rewriting.
        let importing = temp.path().join("importing");
        let ids = seed_profiles_index(&importing, 1);
        fs::write(
            importing.join(PERSONAL_DIR).join(IMPORT_JOURNAL_FILE),
            b"{}",
        )
        .unwrap();
        assert_eq!(
            read_home_order_impl(&importing).unwrap(),
            HomeOrderDto::default()
        );
        assert_eq!(
            set_instance_pin_impl(&importing, ids[0], true).unwrap_err(),
            MISSING_PROFILE
        );
        assert!(!importing.join(ORDER_FILE).exists());
    }

    #[test]
    fn pins_and_recents_round_trip_with_gpui_order_and_dto_shape() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let a = create_profile(&root, "Alpha");
        let b = create_profile(&root, "Beta");
        let c = create_profile(&root, "Gamma");
        let unknown = Uuid::new_v4();

        assert_eq!(
            read_home_order_impl(&root).unwrap(),
            HomeOrderDto::default()
        );
        assert!(!root.join(ORDER_FILE).exists());

        // Unpinning when absent does not create home-order.json.
        assert_eq!(
            set_instance_pin_impl(&root, a, false).unwrap(),
            HomeOrderDto::default()
        );
        assert!(!root.join(ORDER_FILE).exists());

        // Unknown existing profile rejected without touching home-order.json.
        assert_eq!(
            set_instance_pin_impl(&root, unknown, true).unwrap_err(),
            MISSING_PROFILE
        );
        assert_eq!(
            touch_recent_instance_impl(&root, unknown).unwrap_err(),
            MISSING_PROFILE
        );
        assert!(!root.join(ORDER_FILE).exists());

        let pinned = set_instance_pin_impl(&root, b, true).unwrap();
        assert_eq!(pinned.pinned, vec![b.to_string()]);
        assert!(pinned.recent.is_empty());

        let _ = touch_recent_instance_impl(&root, c).unwrap();
        let _ = touch_recent_instance_impl(&root, a).unwrap();
        let touched = touch_recent_instance_impl(&root, c).unwrap();
        assert_eq!(touched.pinned, vec![b.to_string()]);
        assert_eq!(touched.recent, vec![c.to_string(), a.to_string()]);

        let wire = serde_json::to_value(&touched).unwrap();
        assert_eq!(
            wire,
            serde_json::json!({
                "pinned": [b.to_string()],
                "recent": [c.to_string(), a.to_string()],
            })
        );
        assert!(!wire.to_string().contains(&root.display().to_string()));

        // File on disk matches the GPUI v1 schema.
        let disk: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join(ORDER_FILE)).unwrap()).unwrap();
        assert_eq!(disk["version"], 1);
        assert_eq!(disk["pinned"], serde_json::json!([b.to_string()]));
        assert_eq!(
            disk["recent"],
            serde_json::json!([c.to_string(), a.to_string()])
        );

        let unpinned = set_instance_pin_impl(&root, b, false).unwrap();
        assert!(unpinned.pinned.is_empty());
        assert_eq!(unpinned.recent, vec![c.to_string(), a.to_string()]);

        // Only expected entries remain (no leftover staging temp files).
        let mut entries: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        entries.sort();
        assert_eq!(
            entries,
            vec![ORDER_FILE.to_owned(), PERSONAL_DIR.to_owned()]
        );
    }

    #[test]
    fn legacy_schema_unknown_fields_duplicates_and_stale_ids_are_handled() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let ids = seed_profiles_index(&root, 2);
        let a = ids[0];
        let b = ids[1];
        let stale = Uuid::new_v4();
        let order_path = root.join(ORDER_FILE);

        // Omitted version/pinned/recent default cleanly.
        fs::write(&order_path, b"{}").unwrap();
        assert_eq!(
            read_home_order_impl(&root).unwrap(),
            HomeOrderDto::default()
        );

        // Legacy payload with unknown extra field, duplicate IDs, and stale UUID.
        let legacy = serde_json::json!({
            "pinned": [stale, a, a],
            "recent": [b, stale, b, a],
            "futureNote": "ignored-on-read"
        });
        let raw = serde_json::to_vec(&legacy).unwrap();
        fs::write(&order_path, &raw).unwrap();

        let read = read_home_order_impl(&root).unwrap();
        assert_eq!(read.pinned, vec![a.to_string()]);
        assert_eq!(read.recent, vec![b.to_string(), a.to_string()]);
        assert_eq!(fs::read(&order_path).unwrap(), raw, "read never rewrites");

        // Mutation prunes stale IDs and duplicates and writes version 1.
        let updated = set_instance_pin_impl(&root, b, true).unwrap();
        assert_eq!(updated.pinned, vec![a.to_string(), b.to_string()]);
        assert_eq!(updated.recent, vec![b.to_string(), a.to_string()]);
        let disk: serde_json::Value =
            serde_json::from_slice(&fs::read(&order_path).unwrap()).unwrap();
        assert_eq!(disk["version"], 1);
        assert_eq!(
            disk["pinned"],
            serde_json::json!([a.to_string(), b.to_string()])
        );
    }

    #[test]
    fn full_capped_order_round_trips_and_enforces_128_and_32k_limits() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let ids = seed_profiles_index(&root, MAX_PINNED + 1);
        let full = HomeOrder {
            version: ORDER_VERSION,
            pinned: ids[..MAX_PINNED].to_vec(),
            recent: ids[..MAX_RECENT].to_vec(),
        };
        let encoded = serde_json::to_vec(&full).unwrap();
        assert!(encoded.len() as u64 <= ORDER_FILE_LIMIT);
        fs::write(root.join(ORDER_FILE), &encoded).unwrap();

        let loaded = read_home_order_impl(&root).unwrap();
        assert_eq!(loaded.pinned.len(), MAX_PINNED);
        assert_eq!(loaded.recent.len(), MAX_RECENT);

        // Pinning the 129th known profile fails explicitly and preserves all 128.
        let extra = ids[MAX_PINNED];
        assert_eq!(
            set_instance_pin_impl(&root, extra, true).unwrap_err(),
            PIN_LIMIT_REACHED
        );
        assert_eq!(
            read_home_order_impl(&root).unwrap().pinned.len(),
            MAX_PINNED
        );

        // Touching the 129th recent moves it to front and drops the oldest entry.
        let touched = touch_recent_instance_impl(&root, extra).unwrap();
        assert_eq!(touched.recent.len(), MAX_RECENT);
        assert_eq!(touched.recent[0], extra.to_string());
        assert_eq!(touched.recent[1], ids[0].to_string());
        assert!(!touched.recent.contains(&ids[MAX_RECENT - 1].to_string()));
    }

    #[test]
    fn malformed_wrong_version_over_cap_and_oversized_files_are_preserved() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let ids = seed_profiles_index(&root, 1);
        let a = ids[0];
        let order_path = root.join(ORDER_FILE);

        let over_cap: Vec<Uuid> = (0..=MAX_PINNED).map(|_| Uuid::new_v4()).collect();
        let bad_cases = vec![
            b"not-json".to_vec(),
            br#"{"version":0,"pinned":[]}"#.to_vec(),
            br#"{"version":2,"pinned":[]}"#.to_vec(),
            serde_json::to_vec(&serde_json::json!({ "version": 1, "pinned": over_cap })).unwrap(),
            serde_json::to_vec(&serde_json::json!({ "version": 1, "recent": over_cap })).unwrap(),
            vec![b' '; (ORDER_FILE_LIMIT + 1) as usize],
        ];

        for payload in bad_cases {
            fs::write(&order_path, &payload).unwrap();
            assert_eq!(
                read_home_order_impl(&root).unwrap(),
                HomeOrderDto::default()
            );
            assert_eq!(
                set_instance_pin_impl(&root, a, true).unwrap_err(),
                UNREADABLE_ORDER_FILE
            );
            assert_eq!(
                touch_recent_instance_impl(&root, a).unwrap_err(),
                UNREADABLE_ORDER_FILE
            );
            assert_eq!(fs::read(&order_path).unwrap(), payload);
        }
    }

    #[test]
    fn linked_root_and_non_regular_order_files_are_refused() {
        let outside = tempfile::tempdir().unwrap();
        let parent = tempfile::tempdir().unwrap();
        let linked_root = parent.path().join("linked-library");
        link_directory(outside.path(), &linked_root);
        let id = Uuid::new_v4();

        assert_eq!(
            read_home_order_impl(&linked_root).unwrap_err(),
            INVALID_LIBRARY_ROOT
        );
        assert_eq!(
            set_instance_pin_impl(&linked_root, id, true).unwrap_err(),
            INVALID_LIBRARY_ROOT
        );
        assert_eq!(
            touch_recent_instance_impl(&linked_root, id).unwrap_err(),
            INVALID_LIBRARY_ROOT
        );
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);

        // Directory standing in for home-order.json is refused.
        let dir_root = parent.path().join("dir-order");
        let ids = seed_profiles_index(&dir_root, 1);
        fs::create_dir(dir_root.join(ORDER_FILE)).unwrap();
        assert_eq!(
            read_home_order_impl(&dir_root).unwrap_err(),
            INVALID_ORDER_FILE
        );
        assert_eq!(
            set_instance_pin_impl(&dir_root, ids[0], true).unwrap_err(),
            INVALID_ORDER_FILE
        );
        assert_eq!(
            touch_recent_instance_impl(&dir_root, ids[0]).unwrap_err(),
            INVALID_ORDER_FILE
        );

        // Hardlinked home-order.json is refused without modifying the external target.
        let hard_root = parent.path().join("hard-order");
        let hard_ids = seed_profiles_index(&hard_root, 1);
        let external = parent.path().join("external.json");
        let sentinel = br#"{"version":1,"pinned":[],"recent":[]}"#;
        fs::write(&external, sentinel).unwrap();
        fs::hard_link(&external, hard_root.join(ORDER_FILE)).unwrap();
        assert_eq!(
            read_home_order_impl(&hard_root).unwrap_err(),
            INVALID_ORDER_FILE
        );
        assert_eq!(
            set_instance_pin_impl(&hard_root, hard_ids[0], true).unwrap_err(),
            INVALID_ORDER_FILE
        );
        assert_eq!(
            touch_recent_instance_impl(&hard_root, hard_ids[0]).unwrap_err(),
            INVALID_ORDER_FILE
        );
        assert_eq!(fs::read(&external).unwrap(), sentinel);

        // Symlinked home-order.json is refused (when the host allows creating file symlinks).
        let sym_root = parent.path().join("sym-order");
        let sym_ids = seed_profiles_index(&sym_root, 1);
        if try_link_file(&external, &sym_root.join(ORDER_FILE)) {
            assert_eq!(
                read_home_order_impl(&sym_root).unwrap_err(),
                INVALID_ORDER_FILE
            );
            assert_eq!(
                set_instance_pin_impl(&sym_root, sym_ids[0], true).unwrap_err(),
                INVALID_ORDER_FILE
            );
            assert_eq!(
                touch_recent_instance_impl(&sym_root, sym_ids[0]).unwrap_err(),
                INVALID_ORDER_FILE
            );
            assert_eq!(fs::read(&external).unwrap(), sentinel);
        }
    }

    #[test]
    fn concurrent_mutations_are_serialized_without_losing_updates() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let ids = seed_profiles_index(&root, 16);
        let state = HomeOrderState::default();

        let handles: Vec<_> = ids
            .iter()
            .copied()
            .map(|id| {
                let path = root.clone();
                let shared = state.clone();
                thread::spawn(move || {
                    let _guard = shared.lock_serialized().unwrap();
                    set_instance_pin_impl(&path, id, true).unwrap();
                    drop(_guard);
                    let _guard = shared.lock_serialized().unwrap();
                    touch_recent_instance_impl(&path, id).unwrap();
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }

        let final_order = read_home_order_impl(&root).unwrap();
        assert_eq!(final_order.pinned.len(), ids.len());
        assert_eq!(final_order.recent.len(), ids.len());
        for id in ids {
            let expected = id.to_string();
            assert!(final_order.pinned.contains(&expected));
            assert!(final_order.recent.contains(&expected));
        }

        let mut entries: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        entries.sort();
        assert_eq!(
            entries,
            vec![ORDER_FILE.to_owned(), PERSONAL_DIR.to_owned()]
        );
    }

    #[test]
    fn exclusive_library_lock_reports_busy_without_modifying_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let ids = seed_profiles_index(&root, 1);
        let lock_file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(root.join(PERSONAL_DIR).join(PROFILES_LOCK_FILE))
            .unwrap();
        lock_file.try_lock().unwrap();

        assert_eq!(read_home_order_impl(&root).unwrap_err(), LIBRARY_BUSY);
        assert_eq!(
            set_instance_pin_impl(&root, ids[0], true).unwrap_err(),
            LIBRARY_BUSY
        );
        assert!(!root.join(ORDER_FILE).exists());
    }
}
