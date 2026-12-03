/* SPDX-License-Identifier: MPL-2.0 */
//! Metadata-only inventory of direct screenshots for existing instances.
//!
//! The scan is deliberately narrow. It resolves one existing personal
//! instance's own game directory, lists only direct files below `screenshots`,
//! and never opens, decodes or copies an image. A screenshot is identified by
//! its exact direct child file name; no absolute path leaves this module.
use crate::storage;
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
use uuid::Uuid;

/// Observation bound for one instance's screenshots directory.
const MAX_SCREENSHOT_ENTRIES: usize = 4096;
/// One screenshot larger than this cannot be copied out in this slice.
const MAX_SCREENSHOT_BYTES: u64 = 64 * 1024 * 1024;
/// Aggregate screenshot bytes allowed for one instance.
const MAX_SCREENSHOT_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_SCREENSHOT_NAME_CHARS: usize = 255;
const PROFILE_UNAVAILABLE: &str =
    "This personal instance is unavailable. Reload the profile library.";
const SCAN_INCOMPLETE: &str =
    "Some local screenshots could not be checked safely. Refresh before opening a screenshot.";
const SCAN_OVER_LIMIT: &str = "This instance has too many screenshot entries to list safely.";
const SCREENSHOT_OVER_LIMIT: &str =
    "A local screenshot exceeds the supported size. Copying it out is unavailable.";
const SCREENSHOTS_OVER_TOTAL: &str =
    "This instance's screenshots exceed the supported total size. Copying them out is unavailable.";
const UNNAMED_SCREENSHOT: &str = "Screenshot";

/// The only media class this slice projects.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaKind {
    Screenshot,
}

/// One direct screenshot file below a known instance's `game/screenshots`.
///
/// `file` is the exact raw directory-entry name and stays addressable. `display`
/// is a safe rendering with control, directional and separator characters
/// removed for presentation only. Neither is a path.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MediaEntry {
    pub instance: Uuid,
    pub file: String,
    pub display: String,
    pub bytes: u64,
    pub modified_ms: Option<u64>,
    pub kind: MediaKind,
}

/// A passive listing. `issue` marks the list as explicitly incomplete or as
/// exceeding a bound; the entries that were checked safely are still reported.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MediaInventory {
    pub entries: Vec<MediaEntry>,
    pub issue: Option<String>,
}

impl MediaInventory {
    fn empty() -> Self {
        Self {
            entries: Vec::new(),
            issue: None,
        }
    }

    fn incomplete(entries: Vec<MediaEntry>, issue: &str) -> Self {
        Self {
            entries,
            issue: Some(issue.into()),
        }
    }
}

/// Inventory only direct ordinary PNG files below one existing personal
/// instance's `game/screenshots`.
///
/// A missing game directory or screenshots folder is an empty list, not an
/// error and not a directory to create. `instances-v1`, the instance directory
/// and `game` must each be ordinary directories: a missing component yields the
/// same empty list, while an existing component whose stat/type check fails or
/// shows it is linked, a reparse point or otherwise not an ordinary directory is
/// refused as an error so a different tree cannot be mistaken for this
/// instance. By contrast, when game metadata is accessible but the `screenshots`
/// child or its entries cannot be checked or enumerated safely - for example a
/// stat/type failure, ambiguous permission or child lookup/enumeration denial -
/// the scan is incomplete: entries that passed the checks stay listed and
/// nothing unsafe is followed. Links, reparse points and special entries do not
/// hide neighboring files.
pub fn screenshot_inventory(root: &Path, instance: Uuid) -> Result<MediaInventory, String> {
    // Read only an initialized library under its shared read lock. This
    // operation never creates the root, personal directory, game directory,
    // screenshots folder or a lock file.
    if crate::existing_profile(root, instance)?.is_none() {
        return Err(PROFILE_UNAVAILABLE.into());
    }
    let Some(game) = game_root(root, instance)? else {
        return Ok(MediaInventory::empty());
    };
    let folder = game.join("screenshots");
    match storage::ordinary_directory(&folder) {
        Ok(true) => Ok(scan_screenshots(instance, &folder)),
        Ok(false) => Ok(MediaInventory::empty()),
        // A child lookup/stat/type failure or an unsafe screenshots folder
        // (link, reparse point or non-directory) is never followed and never
        // reported as a complete empty list while game metadata is accessible.
        Err(_) => Ok(MediaInventory::incomplete(Vec::new(), SCAN_INCOMPLETE)),
    }
}

/// Resolve the established instance game path through ordinary directories.
/// Every component is checked without following a link or reparse point. An
/// existing non-ordinary parent is an error, not an empty or partial inventory.
fn game_root(root: &Path, instance: Uuid) -> Result<Option<PathBuf>, String> {
    let instances = root.join("instances-v1");
    if !storage::ordinary_directory(&instances)? {
        return Ok(None);
    }
    let instance = instances.join(instance.to_string());
    if !storage::ordinary_directory(&instance)? {
        return Ok(None);
    }
    let game = instance.join("game");
    if !storage::ordinary_directory(&game)? {
        return Ok(None);
    }
    Ok(Some(game))
}

fn scan_screenshots(instance: Uuid, screenshots: &Path) -> MediaInventory {
    let entries = match fs::read_dir(screenshots) {
        Ok(entries) => entries,
        Err(_) => return MediaInventory::incomplete(Vec::new(), SCAN_INCOMPLETE),
    };
    let mut media = Vec::new();
    let mut issue = None;
    let mut budget = ScreenshotBudget::default();
    for (position, entry) in entries.enumerate() {
        if position == MAX_SCREENSHOT_ENTRIES {
            issue.get_or_insert(SCAN_OVER_LIMIT);
            break;
        }
        let Ok(entry) = entry else {
            issue.get_or_insert(SCAN_INCOMPLETE);
            break;
        };
        let Ok(metadata) = fs::symlink_metadata(entry.path()) else {
            issue.get_or_insert(SCAN_INCOMPLETE);
            break;
        };
        if !storage::ordinary(&metadata) {
            // Links, reparse points and special files are reported and skipped
            // without being followed; neighboring entries are still checked.
            issue.get_or_insert(SCAN_INCOMPLETE);
            continue;
        }
        if metadata.is_dir() {
            // An ordinary directory is not a direct screenshot file.
            continue;
        }
        if !metadata.is_file() {
            issue.get_or_insert(SCAN_INCOMPLETE);
            continue;
        }
        let name = entry.file_name();
        if !is_png(&name) {
            continue;
        }
        let Ok(file) = name.into_string() else {
            // An otherwise eligible screenshot whose name cannot be represented
            // cannot be addressed or displayed by the DTO. Report the list as
            // incomplete instead of silently omitting a file in the folder.
            issue.get_or_insert(SCAN_INCOMPLETE);
            continue;
        };
        budget.observe(metadata.len());
        if let Some(bound) = budget.issue {
            issue.get_or_insert(bound);
        }
        media.push(MediaEntry {
            instance,
            display: display_name(&file),
            file,
            bytes: metadata.len(),
            modified_ms: modified_ms(&metadata),
            kind: MediaKind::Screenshot,
        });
    }
    media.sort_by(|left, right| left.file.cmp(&right.file));
    MediaInventory {
        entries: media,
        issue: issue.map(str::to_owned),
    }
}

#[derive(Default)]
struct ScreenshotBudget {
    total: u64,
    issue: Option<&'static str>,
}

impl ScreenshotBudget {
    fn observe(&mut self, bytes: u64) {
        if bytes > MAX_SCREENSHOT_BYTES {
            self.issue.get_or_insert(SCREENSHOT_OVER_LIMIT);
        }
        self.total = self.total.saturating_add(bytes);
        if self.total > MAX_SCREENSHOT_TOTAL_BYTES {
            self.issue.get_or_insert(SCREENSHOTS_OVER_TOTAL);
        }
    }
}

/// Only direct ordinary `png` files are screenshots. The extension check uses
/// the raw OS name, is case-insensitive and never opens the file.
fn is_png(file: &OsStr) -> bool {
    Path::new(file)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
}

/// Strip presentation hazards while preserving the raw `file` for addressing.
/// A name made only of stripped characters still gets a stable safe label.
fn display_name(file: &str) -> String {
    let cleaned: String = file
        .chars()
        .filter(|ch| {
            !ch.is_control()
                && !matches!(*ch,
                    '\u{061c}'
                        | '\u{200e}'
                        | '\u{200f}'
                        | '\u{2028}'..='\u{202e}'
                        | '\u{2066}'..='\u{2069}'
                        | '/' | '\\'
                )
        })
        .collect();
    if cleaned.is_empty() {
        UNNAMED_SCREENSHOT.to_owned()
    } else {
        cleaned.chars().take(MAX_SCREENSHOT_NAME_CHARS).collect()
    }
}

fn modified_ms(metadata: &fs::Metadata) -> Option<u64> {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(root: &Path) -> Uuid {
        crate::seed_review_library(root, false).unwrap();
        crate::list(root).unwrap()[0].id
    }

    fn game(root: &Path, id: Uuid) -> PathBuf {
        root.join("instances-v1").join(id.to_string()).join("game")
    }

    fn screenshots(root: &Path, id: Uuid) -> PathBuf {
        game(root, id).join("screenshots")
    }

    /// Create a directory link without requiring elevation. A junction is a
    /// reparse point and is refused exactly like a symbolic link.
    #[cfg(windows)]
    fn link_directory(target: &Path, link: &Path) -> bool {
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

    #[cfg(unix)]
    fn link_directory(target: &Path, link: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }

    #[cfg(not(any(unix, windows)))]
    fn link_directory(_: &Path, _: &Path) -> bool {
        false
    }

    #[cfg(windows)]
    fn remove_directory_link(link: &Path) {
        fs::remove_dir(link).unwrap();
    }

    #[cfg(not(windows))]
    fn remove_directory_link(link: &Path) {
        fs::remove_file(link).unwrap();
    }

    #[test]
    fn refuses_unknown_profiles_without_initializing_or_creating_paths() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        assert!(screenshot_inventory(root, Uuid::new_v4()).is_err());
        assert!(!root.join("personal").exists());
        assert!(!root.join("instances-v1").exists());

        let id = profile(root);
        assert!(screenshot_inventory(root, Uuid::new_v4()).is_err());
        let missing = screenshot_inventory(root, id).unwrap();
        assert!(missing.entries.is_empty());
        assert!(missing.issue.is_none());
        assert!(!root.join("instances-v1").exists());
    }

    #[test]
    fn missing_and_empty_screenshot_folders_are_not_errors() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);

        let no_game = screenshot_inventory(root, id).unwrap();
        assert!(no_game.entries.is_empty());
        assert!(no_game.issue.is_none());
        assert!(!root.join("instances-v1").exists());

        fs::create_dir_all(game(root, id)).unwrap();
        let no_folder = screenshot_inventory(root, id).unwrap();
        assert!(no_folder.entries.is_empty());
        assert!(no_folder.issue.is_none());
        assert!(!screenshots(root, id).exists());

        fs::create_dir_all(screenshots(root, id)).unwrap();
        let empty = screenshot_inventory(root, id).unwrap();
        assert!(empty.entries.is_empty());
        assert!(empty.issue.is_none());
        assert_eq!(fs::read_dir(screenshots(root, id)).unwrap().count(), 0);
    }

    #[test]
    fn lists_only_direct_ordinary_png_files_without_reading_them() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let folder = screenshots(root, id);
        fs::create_dir_all(folder.join("nested")).unwrap();
        fs::write(folder.join("Shot.PNG"), b"not a decoded image one").unwrap();
        fs::write(folder.join("two.png"), b"not a decoded image two").unwrap();
        fs::write(folder.join("notes.txt"), b"SECRET PACK BYTES").unwrap();
        fs::write(folder.join("nested/inside.png"), b"not direct").unwrap();
        fs::create_dir_all(folder.join("folder.png")).unwrap();

        let inventory = screenshot_inventory(root, id).unwrap();
        assert!(inventory.issue.is_none());
        let files: Vec<_> = inventory
            .entries
            .iter()
            .map(|entry| entry.file.as_str())
            .collect();
        assert_eq!(files, ["Shot.PNG", "two.png"]);
        assert_eq!(inventory.entries[0].instance, id);
        assert_eq!(inventory.entries[0].kind, MediaKind::Screenshot);
        assert_eq!(inventory.entries[0].bytes, 23);
        assert!(inventory.entries[0].modified_ms.is_some());
        assert_eq!(inventory.entries[0].display, "Shot.PNG");
        assert_eq!(inventory.entries[1].display, "two.png");
        assert!(inventory
            .entries
            .iter()
            .all(|entry| !entry.file.contains(['/', '\\'])));
    }

    // macOS filesystems reject invalid UTF-8 filenames before the inventory scan can run.
    #[cfg(target_os = "linux")]
    #[test]
    fn unrepresentable_png_name_reports_an_incomplete_list() {
        use std::{ffi::OsString, os::unix::ffi::OsStringExt};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let folder = screenshots(root, id);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("good.png"), b"good").unwrap();
        let unrepresentable = folder.join(OsString::from_vec(b"shot-\xff.png".to_vec()));
        fs::write(&unrepresentable, b"synthetic screenshot").unwrap();

        let inventory = screenshot_inventory(root, id).unwrap();
        assert_eq!(inventory.issue.as_deref(), Some(SCAN_INCOMPLETE));
        let files: Vec<_> = inventory
            .entries
            .iter()
            .map(|entry| entry.file.as_str())
            .collect();
        assert_eq!(files, ["good.png"]);
        assert_eq!(fs::read(&unrepresentable).unwrap(), b"synthetic screenshot");
    }

    #[test]
    fn unsafe_entry_is_reported_and_neighbors_stay_listed() {
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let folder = screenshots(root, id);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("good.png"), b"good").unwrap();
        fs::write(outside.path().join("outside.png"), b"outside").unwrap();
        let link = folder.join("evil.png");
        if !link_directory(outside.path(), &link) {
            eprintln!("skipping link check: this host cannot create a directory link");
            return;
        }

        let inventory = screenshot_inventory(root, id).unwrap();
        assert_eq!(inventory.issue.as_deref(), Some(SCAN_INCOMPLETE));
        let files: Vec<_> = inventory
            .entries
            .iter()
            .map(|entry| entry.file.as_str())
            .collect();
        assert_eq!(files, ["good.png"]);
        assert_eq!(
            fs::read(outside.path().join("outside.png")).unwrap(),
            b"outside"
        );
        assert!(fs::symlink_metadata(&link).is_ok());
    }

    #[test]
    fn unsafe_or_non_directory_screenshot_root_is_explicitly_incomplete() {
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let game = game(root, id);
        fs::create_dir_all(&game).unwrap();
        fs::write(outside.path().join("outside.png"), b"outside").unwrap();

        let folder = game.join("screenshots");
        if !link_directory(outside.path(), &folder) {
            eprintln!("skipping link check: this host cannot create a directory link");
        } else {
            let linked = screenshot_inventory(root, id).unwrap();
            assert!(linked.entries.is_empty());
            assert_eq!(linked.issue.as_deref(), Some(SCAN_INCOMPLETE));
            assert_eq!(
                fs::read(outside.path().join("outside.png")).unwrap(),
                b"outside"
            );
            remove_directory_link(&folder);
        }

        fs::write(&folder, b"not a directory").unwrap();
        let blocked = screenshot_inventory(root, id).unwrap();
        assert!(blocked.entries.is_empty());
        assert_eq!(blocked.issue.as_deref(), Some(SCAN_INCOMPLETE));
        assert_eq!(fs::read(&folder).unwrap(), b"not a directory");
    }

    #[test]
    fn ordinary_wrong_type_parent_is_refused_not_reported_as_empty() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let instance = root.join("instances-v1").join(id.to_string());
        fs::create_dir_all(&instance).unwrap();
        let game = instance.join("game");
        fs::write(&game, b"not a directory").unwrap();

        assert!(screenshot_inventory(root, id).is_err());
        assert_eq!(fs::read(&game).unwrap(), b"not a directory");
    }

    #[test]
    fn over_limit_directory_scan_reports_an_explicitly_incomplete_list() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let folder = screenshots(root, id);
        fs::create_dir_all(&folder).unwrap();
        for index in 0..=MAX_SCREENSHOT_ENTRIES {
            fs::write(folder.join(format!("shot-{index:04}.png")), b"x").unwrap();
        }

        let inventory = screenshot_inventory(root, id).unwrap();
        assert_eq!(inventory.entries.len(), MAX_SCREENSHOT_ENTRIES);
        assert_eq!(inventory.issue.as_deref(), Some(SCAN_OVER_LIMIT));
        assert_eq!(
            fs::read_dir(&folder).unwrap().count(),
            MAX_SCREENSHOT_ENTRIES + 1
        );
    }

    #[test]
    fn an_oversized_screenshot_is_listed_with_a_bound_issue() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let folder = screenshots(root, id);
        fs::create_dir_all(&folder).unwrap();
        let file = fs::File::create(folder.join("Huge.png")).unwrap();
        file.set_len(MAX_SCREENSHOT_BYTES + 1).unwrap();
        drop(file);

        let inventory = screenshot_inventory(root, id).unwrap();
        assert_eq!(inventory.entries.len(), 1);
        assert_eq!(inventory.entries[0].bytes, MAX_SCREENSHOT_BYTES + 1);
        assert_eq!(inventory.issue.as_deref(), Some(SCREENSHOT_OVER_LIMIT));
    }

    #[test]
    fn screenshot_byte_bounds_are_reported_as_issues() {
        let mut single = ScreenshotBudget::default();
        single.observe(MAX_SCREENSHOT_BYTES);
        assert!(single.issue.is_none());
        single.observe(MAX_SCREENSHOT_BYTES + 1);
        assert_eq!(single.issue, Some(SCREENSHOT_OVER_LIMIT));

        let mut total = ScreenshotBudget::default();
        for _ in 0..(MAX_SCREENSHOT_TOTAL_BYTES / MAX_SCREENSHOT_BYTES) {
            total.observe(MAX_SCREENSHOT_BYTES);
        }
        assert!(total.issue.is_none());
        total.observe(MAX_SCREENSHOT_BYTES);
        assert_eq!(total.issue, Some(SCREENSHOTS_OVER_TOTAL));
    }

    #[test]
    fn display_strips_presentation_hazards_and_keeps_the_raw_name() {
        assert_eq!(display_name("Plain.png"), "Plain.png");
        assert_eq!(display_name("safe\u{202e}name.png"), "safename.png");
        assert_eq!(display_name("line\nname.png"), "linename.png");
        assert_eq!(display_name("path/name\\shot.png"), "pathnameshot.png");
        assert_eq!(display_name("\u{202e}\u{2066}"), UNNAMED_SCREENSHOT);
        assert_eq!(
            display_name(&"a".repeat(MAX_SCREENSHOT_NAME_CHARS + 10)).len(),
            MAX_SCREENSHOT_NAME_CHARS
        );
    }

    #[test]
    fn serialized_inventory_never_discloses_paths_or_image_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = profile(root);
        let folder = screenshots(root, id);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("Shot.png"), b"SECRET IMAGE BYTES").unwrap();

        let inventory = screenshot_inventory(root, id).unwrap();
        let json = serde_json::to_string(&inventory).unwrap();
        assert!(json.contains("\"file\":\"Shot.png\""));
        assert!(json.contains("\"display\":\"Shot.png\""));
        assert!(json.contains("\"kind\":\"screenshot\""));
        assert!(json.contains("\"modifiedMs\""));
        assert!(!json.contains("SECRET IMAGE BYTES"));
        assert!(!json.contains("instances-v1"));
        let escaped_root = root.to_string_lossy().replace('\\', "\\\\");
        assert!(!json.contains(escaped_root.as_str()));
    }
}
