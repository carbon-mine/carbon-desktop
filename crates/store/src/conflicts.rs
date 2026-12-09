//! Pure conflict taxonomy and bounded planning for release updates.
//!
//! A conflict plan compares three in-memory views of a content tree:
//!
//! - `seeded`: the tracked files of the release the instance was installed from.
//! - `installed`: the files currently present in the instance.
//! - `release`: the tracked files of the release that may be applied.
//!
//! [`plan_conflicts`] classifies each relative path without touching the filesystem, mutating any
//! input deliberately or resolving a precedence rule on the caller's behalf. Rows are sorted by
//! path and capped at [`CONFLICT_ROW_LIMIT`], with explicit truncation and overflow counts in the
//! report so a caller can show "the first N of M" without silently dropping evidence.
//!
//! Unsafe relative paths are refused and reported separately. Accepted paths are non-empty,
//! forward-slash separated, contain no `.`/`..` components, no drive or alternate-stream prefix,
//! no backslashes, no control characters and no component that ends in a space or dot (which
//! Windows would silently rewrite). The planner performs no I/O.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// Maximum number of conflict rows returned by [`plan_conflicts`].
pub const CONFLICT_ROW_LIMIT: usize = 256;

/// Why a path needs a decision before the release is applied.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ConflictKind {
    /// The release changed a seeded file and the installed copy still matches the seed.
    SeededChangedOnly,
    /// The player changed a file whose seeded content did not change.
    PlayerChangedOnly,
    /// Both the release and the player changed the same file.
    BothChanged,
    /// The player deleted a seeded file that the release still ships or changes.
    DeletedLocally,
    /// The player added a path that the release also introduces.
    LocalAdditionCollides,
    /// The player changed only the file mode; the seeded content and release content are equal.
    ModeChanged,
    /// The release retired a seeded path that the player modified, so it becomes a personal copy.
    DeprecatedSeeded,
}

/// Recommended handling for a conflict row. Applying a release must still require explicit
/// acceptance from the caller; this value only states the non-destructive default.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DefaultResolutionAction {
    /// The installed copy is untouched, so the release copy can be applied.
    ApplyRelease,
    /// Preserve the installed bytes and mode.
    KeepLocal,
    /// Preserve the player's deletion; do not restore the seeded file.
    KeepLocalDeletion,
    /// Preserve the player's bytes as a personal copy before any seeded cleanup.
    ExportPersonalCopy,
    /// Stop and ask the player; never apply automatically.
    RequireReview,
}

/// The permission shape a manifest tracks for a path.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FileMode {
    /// Ordinary, non-executable file.
    #[default]
    Regular,
    /// Executable file.
    Executable,
}

/// One path in one of the three planner inputs.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileState {
    /// Content identity supplied by the caller. The planner compares values but never hashes.
    pub digest: String,
    /// Permission shape supplied by the caller.
    pub mode: FileMode,
}

impl FileState {
    /// A regular file with the supplied content digest.
    pub fn regular(digest: impl Into<String>) -> Self {
        Self {
            digest: digest.into(),
            mode: FileMode::Regular,
        }
    }

    /// An executable file with the supplied content digest.
    pub fn executable(digest: impl Into<String>) -> Self {
        Self {
            digest: digest.into(),
            mode: FileMode::Executable,
        }
    }
}

/// One classified path in a conflict plan.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConflictRow {
    /// Validated relative path shared by the compared trees.
    pub path: String,
    /// Digest of the seeded copy, when the path was seeded.
    pub seeded_digest: Option<String>,
    /// Digest of the installed copy, when the path exists locally.
    pub player_digest: Option<String>,
    /// Digest of the release copy, when the new release ships the path.
    pub release_digest: Option<String>,
    /// Classification for this path.
    pub kind: ConflictKind,
    /// Non-destructive default action.
    pub default_action: DefaultResolutionAction,
}

/// The result of a conflict plan. `rows` is sorted by path and bounded by
/// [`CONFLICT_ROW_LIMIT`]; `total_conflicts` and `overflow` describe what did not fit.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConflictReport {
    /// Sorted, bounded conflict rows.
    pub rows: Vec<ConflictRow>,
    /// Number of conflicts detected before the row cap was applied.
    pub total_conflicts: usize,
    /// Whether `total_conflicts` exceeds `rows.len()`.
    pub truncated: bool,
    /// Number of conflicts omitted by the row cap.
    pub overflow: usize,
    /// Sorted, bounded list of rejected paths.
    pub invalid_paths: Vec<String>,
    /// Number of rejected paths omitted by the same cap.
    pub invalid_overflow: usize,
}

impl ConflictReport {
    /// Whether the plan found no conflicts at all, including overflow rows.
    pub fn is_empty(&self) -> bool {
        self.total_conflicts == 0
    }
}

/// Classify and bound the conflicts between a seeded tree, the installed tree and a release tree.
///
/// The function is pure: it reads the three maps, allocates only the report and returns it. Inputs
/// are never mutated. The same inputs always produce the same row order.
pub fn plan_conflicts(
    seeded: &BTreeMap<String, FileState>,
    installed: &BTreeMap<String, FileState>,
    release: &BTreeMap<String, FileState>,
) -> ConflictReport {
    let mut paths = BTreeSet::new();
    paths.extend(seeded.keys().map(String::as_str));
    paths.extend(installed.keys().map(String::as_str));
    paths.extend(release.keys().map(String::as_str));

    let mut report = ConflictReport::default();
    let mut invalid_total = 0usize;

    for path in paths {
        if !is_safe_relative_path(path) {
            invalid_total += 1;
            if report.invalid_paths.len() < CONFLICT_ROW_LIMIT {
                report.invalid_paths.push(path.to_owned());
            }
            continue;
        }

        let Some((kind, default_action)) =
            classify(seeded.get(path), installed.get(path), release.get(path))
        else {
            continue;
        };

        report.total_conflicts += 1;
        if report.rows.len() < CONFLICT_ROW_LIMIT {
            report.rows.push(ConflictRow {
                path: path.to_owned(),
                seeded_digest: seeded.get(path).map(|state| state.digest.clone()),
                player_digest: installed.get(path).map(|state| state.digest.clone()),
                release_digest: release.get(path).map(|state| state.digest.clone()),
                kind,
                default_action,
            });
        }
    }

    report.truncated = report.total_conflicts > report.rows.len();
    report.overflow = report.total_conflicts - report.rows.len();
    report.invalid_overflow = invalid_total - report.invalid_paths.len();
    report
}

/// Whether `path` is a safe, normalized, relative path for a content tree.
pub fn is_safe_relative_path(path: &str) -> bool {
    if path.is_empty() || path.len() > 1024 {
        return false;
    }
    if path.starts_with('/') || path.contains('\\') || path.contains(':') {
        return false;
    }
    if path.chars().any(|c| c == '\0' || c.is_control()) {
        return false;
    }

    for component in path.split('/') {
        if component.is_empty() || component == "." || component == ".." {
            return false;
        }
        if component.ends_with(' ') || component.ends_with('.') {
            return false;
        }
    }
    true
}

fn classify(
    seeded: Option<&FileState>,
    installed: Option<&FileState>,
    release: Option<&FileState>,
) -> Option<(ConflictKind, DefaultResolutionAction)> {
    let Some(seeded) = seeded else {
        let installed = installed?;
        let release = release?;
        // The release introduces a path the player already created. Converged copies are clean.
        if installed == release {
            return None;
        }
        return Some((
            ConflictKind::LocalAdditionCollides,
            DefaultResolutionAction::KeepLocal,
        ));
    };

    let Some(installed) = installed else {
        // A local deletion only needs a row while the release still expects the file.
        release?;
        return Some((
            ConflictKind::DeletedLocally,
            DefaultResolutionAction::KeepLocalDeletion,
        ));
    };

    let player_content_changed = installed.digest != seeded.digest;
    let player_mode_changed = installed.mode != seeded.mode;
    let player_changed = player_content_changed || player_mode_changed;

    let Some(release) = release else {
        // A retired seeded path disappears when untouched; a player edit survives as a personal copy.
        return player_changed.then_some((
            ConflictKind::DeprecatedSeeded,
            DefaultResolutionAction::ExportPersonalCopy,
        ));
    };

    let release_content_changed = release.digest != seeded.digest;
    let release_mode_changed = release.mode != seeded.mode;
    let release_changed = release_content_changed || release_mode_changed;

    if !player_changed && !release_changed {
        return None;
    }
    if !player_changed {
        return Some((
            ConflictKind::SeededChangedOnly,
            DefaultResolutionAction::ApplyRelease,
        ));
    }
    if !release_changed {
        let kind = if player_mode_changed && !player_content_changed {
            ConflictKind::ModeChanged
        } else {
            ConflictKind::PlayerChangedOnly
        };
        return Some((kind, DefaultResolutionAction::KeepLocal));
    }

    // Both sides moved. If they landed on the same bytes and mode, there is nothing to decide.
    if installed == release {
        return None;
    }
    Some((
        ConflictKind::BothChanged,
        DefaultResolutionAction::RequireReview,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(entries: &[(&str, FileState)]) -> BTreeMap<String, FileState> {
        entries
            .iter()
            .map(|(path, state)| ((*path).to_owned(), state.clone()))
            .collect()
    }

    fn one(
        seeded: Option<FileState>,
        installed: Option<FileState>,
        release: Option<FileState>,
    ) -> ConflictReport {
        let seeded = seeded
            .into_iter()
            .map(|state| ("assets/terrain.bin".to_owned(), state))
            .collect();
        let installed = installed
            .into_iter()
            .map(|state| ("assets/terrain.bin".to_owned(), state))
            .collect();
        let release = release
            .into_iter()
            .map(|state| ("assets/terrain.bin".to_owned(), state))
            .collect();
        plan_conflicts(&seeded, &installed, &release)
    }

    struct Case {
        name: &'static str,
        seeded: Option<FileState>,
        installed: Option<FileState>,
        release: Option<FileState>,
        expected: Option<(ConflictKind, DefaultResolutionAction)>,
    }

    #[test]
    fn taxonomy_table_covers_every_kind_and_action() {
        let cases = [
            Case {
                name: "seeded changed only",
                seeded: Some(FileState::regular("seed-a")),
                installed: Some(FileState::regular("seed-a")),
                release: Some(FileState::regular("release-b")),
                expected: Some((
                    ConflictKind::SeededChangedOnly,
                    DefaultResolutionAction::ApplyRelease,
                )),
            },
            Case {
                name: "player changed only",
                seeded: Some(FileState::regular("seed-a")),
                installed: Some(FileState::regular("player-b")),
                release: Some(FileState::regular("seed-a")),
                expected: Some((
                    ConflictKind::PlayerChangedOnly,
                    DefaultResolutionAction::KeepLocal,
                )),
            },
            Case {
                name: "both changed",
                seeded: Some(FileState::regular("seed-a")),
                installed: Some(FileState::regular("player-b")),
                release: Some(FileState::regular("release-c")),
                expected: Some((
                    ConflictKind::BothChanged,
                    DefaultResolutionAction::RequireReview,
                )),
            },
            Case {
                name: "deleted locally",
                seeded: Some(FileState::regular("seed-a")),
                installed: None,
                release: Some(FileState::regular("release-b")),
                expected: Some((
                    ConflictKind::DeletedLocally,
                    DefaultResolutionAction::KeepLocalDeletion,
                )),
            },
            Case {
                name: "local addition collides",
                seeded: None,
                installed: Some(FileState::regular("player-b")),
                release: Some(FileState::regular("release-c")),
                expected: Some((
                    ConflictKind::LocalAdditionCollides,
                    DefaultResolutionAction::KeepLocal,
                )),
            },
            Case {
                name: "mode changed",
                seeded: Some(FileState::regular("seed-a")),
                installed: Some(FileState::executable("seed-a")),
                release: Some(FileState::regular("seed-a")),
                expected: Some((
                    ConflictKind::ModeChanged,
                    DefaultResolutionAction::KeepLocal,
                )),
            },
            Case {
                name: "deprecated seeded",
                seeded: Some(FileState::regular("seed-a")),
                installed: Some(FileState::regular("player-b")),
                release: None,
                expected: Some((
                    ConflictKind::DeprecatedSeeded,
                    DefaultResolutionAction::ExportPersonalCopy,
                )),
            },
        ];

        let mut seen = BTreeSet::new();
        for case in cases {
            let report = one(case.seeded, case.installed, case.release);
            match case.expected {
                Some((kind, action)) => {
                    assert_eq!(report.total_conflicts, 1, "{}", case.name);
                    assert_eq!(report.rows.len(), 1, "{}", case.name);
                    assert_eq!(report.rows[0].kind, kind, "{}", case.name);
                    assert_eq!(report.rows[0].default_action, action, "{}", case.name);
                    seen.insert(kind);
                }
                None => assert_eq!(report.total_conflicts, 0, "{}", case.name),
            }
        }
        assert_eq!(seen.len(), 7);
    }

    struct CleanCase {
        name: &'static str,
        seeded: Option<FileState>,
        installed: Option<FileState>,
        release: Option<FileState>,
    }

    #[test]
    fn clean_cases_produce_no_rows() {
        let cases = [
            CleanCase {
                name: "unchanged",
                seeded: Some(FileState::regular("a")),
                installed: Some(FileState::regular("a")),
                release: Some(FileState::regular("a")),
            },
            CleanCase {
                name: "release-only addition",
                seeded: None,
                installed: None,
                release: Some(FileState::regular("a")),
            },
            CleanCase {
                name: "local-only addition",
                seeded: None,
                installed: Some(FileState::regular("b")),
                release: None,
            },
            CleanCase {
                name: "both removed",
                seeded: Some(FileState::regular("a")),
                installed: None,
                release: None,
            },
            CleanCase {
                name: "release removes untouched seed",
                seeded: Some(FileState::regular("a")),
                installed: Some(FileState::regular("a")),
                release: None,
            },
            CleanCase {
                name: "converged change",
                seeded: Some(FileState::regular("a")),
                installed: Some(FileState::regular("c")),
                release: Some(FileState::regular("c")),
            },
            CleanCase {
                name: "local addition already matches release",
                seeded: None,
                installed: Some(FileState::executable("a")),
                release: Some(FileState::executable("a")),
            },
            CleanCase {
                name: "player mode already matches release",
                seeded: Some(FileState::regular("a")),
                installed: Some(FileState::executable("a")),
                release: Some(FileState::executable("a")),
            },
        ];

        for case in cases {
            let report = one(case.seeded, case.installed, case.release);
            assert!(report.is_empty(), "{}", case.name);
            assert!(report.rows.is_empty(), "{}", case.name);
            assert!(!report.truncated, "{}", case.name);
            assert_eq!(report.overflow, 0, "{}", case.name);
        }
    }

    #[test]
    fn rows_are_sorted_by_path_regardless_of_input_order() {
        let seeded = tree(&[
            ("z.bin", FileState::regular("s-z")),
            ("a.bin", FileState::regular("s-a")),
            ("m/n.bin", FileState::regular("s-m")),
        ]);
        let installed = tree(&[
            ("z.bin", FileState::regular("p-z")),
            ("a.bin", FileState::regular("p-a")),
            ("m/n.bin", FileState::regular("p-m")),
        ]);
        let release = tree(&[
            ("m/n.bin", FileState::regular("r-m")),
            ("a.bin", FileState::regular("r-a")),
            ("z.bin", FileState::regular("r-z")),
        ]);

        let report = plan_conflicts(&seeded, &installed, &release);
        let paths: Vec<&str> = report.rows.iter().map(|row| row.path.as_str()).collect();
        assert_eq!(paths, ["a.bin", "m/n.bin", "z.bin"]);
        assert_eq!(report.total_conflicts, 3);
        assert!(!report.truncated);
    }

    #[test]
    fn report_is_bounded_at_256_rows_with_explicit_overflow() {
        let mut seeded = BTreeMap::new();
        let mut installed = BTreeMap::new();
        let mut release = BTreeMap::new();
        for index in 0..300 {
            let path = format!("assets/{index:03}.bin");
            seeded.insert(path.clone(), FileState::regular("seed"));
            installed.insert(path.clone(), FileState::regular("player"));
            release.insert(path, FileState::regular("release"));
        }

        let report = plan_conflicts(&seeded, &installed, &release);
        assert_eq!(CONFLICT_ROW_LIMIT, 256);
        assert_eq!(report.rows.len(), CONFLICT_ROW_LIMIT);
        assert_eq!(report.total_conflicts, 300);
        assert!(report.truncated);
        assert_eq!(report.overflow, 44);
        assert_eq!(report.rows[0].path, "assets/000.bin");
        assert_eq!(report.rows[255].path, "assets/255.bin");
        assert!(report
            .rows
            .iter()
            .all(|row| row.kind == ConflictKind::BothChanged));
    }

    #[test]
    fn unsafe_paths_are_refused_and_reported_without_consuming_rows() {
        let unsafe_paths = [
            "",
            "/absolute.bin",
            "../escape.bin",
            "nested/../escape.bin",
            "nested/./file.bin",
            "nested//file.bin",
            "nested/",
            "windows\\path.bin",
            "C:/drive.bin",
            "stream:name",
            "control\u{7}.bin",
            "trailing-space ",
            "trailing-dot.",
        ];

        let mut seeded = BTreeMap::new();
        let mut installed = BTreeMap::new();
        let mut release = BTreeMap::new();
        for path in unsafe_paths {
            seeded.insert(path.to_owned(), FileState::regular("seed"));
            installed.insert(path.to_owned(), FileState::regular("player"));
            release.insert(path.to_owned(), FileState::regular("release"));
        }
        seeded.insert("safe.bin".to_owned(), FileState::regular("seed"));
        installed.insert("safe.bin".to_owned(), FileState::regular("player"));
        release.insert("safe.bin".to_owned(), FileState::regular("release"));

        let report = plan_conflicts(&seeded, &installed, &release);
        assert_eq!(report.total_conflicts, 1);
        assert_eq!(report.rows.len(), 1);
        assert_eq!(report.rows[0].path, "safe.bin");
        assert_eq!(report.invalid_paths.len(), unsafe_paths.len());
        assert_eq!(report.invalid_overflow, 0);
        assert!(report
            .invalid_paths
            .windows(2)
            .all(|pair| pair[0] < pair[1]));
        assert!(report
            .invalid_paths
            .iter()
            .all(|path| !is_safe_relative_path(path)));
    }

    #[test]
    fn refused_paths_are_also_bounded() {
        let mut seeded = BTreeMap::new();
        for index in 0..300 {
            seeded.insert(format!("../bad-{index:03}"), FileState::regular("seed"));
        }

        let report = plan_conflicts(&seeded, &BTreeMap::new(), &BTreeMap::new());
        assert_eq!(report.invalid_paths.len(), CONFLICT_ROW_LIMIT);
        assert_eq!(report.invalid_overflow, 44);
        assert!(report.rows.is_empty());
        assert_eq!(report.total_conflicts, 0);
    }

    #[test]
    fn row_digests_reflect_each_view() {
        let report = one(
            Some(FileState::regular("seed-a")),
            Some(FileState::executable("player-b")),
            Some(FileState::regular("release-c")),
        );
        let row = &report.rows[0];
        assert_eq!(row.seeded_digest.as_deref(), Some("seed-a"));
        assert_eq!(row.player_digest.as_deref(), Some("player-b"));
        assert_eq!(row.release_digest.as_deref(), Some("release-c"));

        let deleted = one(
            Some(FileState::regular("seed-a")),
            None,
            Some(FileState::regular("release-a")),
        );
        assert_eq!(deleted.rows[0].seeded_digest.as_deref(), Some("seed-a"));
        assert!(deleted.rows[0].player_digest.is_none());
        assert_eq!(deleted.rows[0].release_digest.as_deref(), Some("release-a"));
    }

    #[test]
    fn safe_relative_path_accepts_normal_nested_paths() {
        for path in ["file.bin", "a/b/c.bin", "assets/mods/example.jar"] {
            assert!(is_safe_relative_path(path), "{path}");
        }
    }

    #[test]
    fn inputs_are_not_mutated() {
        let seeded = tree(&[("a.bin", FileState::regular("s"))]);
        let installed = tree(&[("a.bin", FileState::regular("p"))]);
        let release = tree(&[("a.bin", FileState::regular("r"))]);
        let expected = (seeded.clone(), installed.clone(), release.clone());

        let _ = plan_conflicts(&seeded, &installed, &release);
        assert_eq!((seeded, installed, release), expected);
    }
}
