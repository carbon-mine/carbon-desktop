/* SPDX-License-Identifier: MPL-2.0 */
use crate::progress::{Transfer, Update};
use anyhow::{Context as _, Result};

use carbon_runtime::RuntimeStatus;
pub use carbon_setup::{SetupReport as Inspection, inspect};
use carbon_vanilla::{ClientState, GameFilePlan, GameFilesPrepared};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

pub struct DataRoot {
    pub path: PathBuf,
    _temporary: Option<tempfile::TempDir>,
    #[cfg(feature = "dev-catalog-review")]
    comparison: bool,
}

impl DataRoot {
    /// Open an explicitly selected development fixture root. The command layer
    /// has already refused a normal per-user library and seeded this directory.
    pub fn at(path: PathBuf) -> Self {
        Self {
            path,
            _temporary: None,
            #[cfg(feature = "dev-catalog-review")]
            comparison: false,
        }
    }

    pub fn open(temporary: bool, seed: bool, comparison: bool) -> Result<Self> {
        let session = temporary
            .then(|| {
                tempfile::Builder::new()
                    .prefix("carbon-gpui-review-")
                    .tempdir()
            })
            .transpose()
            .context("Create the disposable review directory")?;
        let path = match &session {
            Some(session) => session.path().join("library"),
            None if cfg!(windows) => std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .context("LOCALAPPDATA is unavailable")?
                .join("CarbonDesktopGpui")
                .join("library-v1"),
            None => std::env::var_os("XDG_DATA_HOME")
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| {
                    std::env::var_os("HOME")
                        .map(PathBuf::from)
                        .map(|p| p.join(".local/share"))
                })
                .context("A local application data directory is unavailable")?
                .join("carbon-desktop-gpui")
                .join("library-v1"),
        };
        if seed {
            carbon_profiles::seed_review_library(&path, comparison).map_err(anyhow::Error::msg)?;
            if carbon_store::snapshot(&path)
                .map_err(anyhow::Error::msg)?
                .instances
                .is_empty()
            {
                carbon_store::apply(&path, carbon_store::Action::CreateSample)
                    .map_err(anyhow::Error::msg)?;
            }
        }
        Ok(Self {
            path,
            _temporary: session,
            #[cfg(feature = "dev-catalog-review")]
            comparison: comparison && seed,
        })
    }

    #[cfg(feature = "dev-catalog-review")]
    pub(super) fn owns_comparison_library(&self) -> bool {
        self.comparison
            && self
                ._temporary
                .as_ref()
                .is_some_and(|session| self.path == session.path().join("library"))
    }
}

pub fn client_verified(inspection: &Inspection) -> bool {
    inspection.client_file.status == ClientState::Verified
}

#[derive(Clone, Default)]
pub struct Activity {
    pub cancel: Arc<AtomicBool>,
    line: Arc<Mutex<Option<Update>>>,
    prepared_jdk: Arc<Mutex<Option<(String, RuntimeStatus)>>>,
}

impl Activity {
    pub fn latest(&self) -> Update {
        self.line
            .lock()
            .ok()
            .and_then(|line| *line)
            .unwrap_or(Update::Busy("Starting…"))
    }

    pub fn java_progress(&self, received: u64, total: u64) -> bool {
        let update = if total == 0 || received >= total {
            Update::Busy("Verifying and preparing Java…")
        } else {
            Update::Transfer(Transfer {
                phase: "Downloading managed JDK",
                files: None,
                bytes: (received, total),
            })
        };
        self.progress(update)
    }

    pub fn prepared_jdk_release(&self, metadata_sha1: &str) -> Option<&'static str> {
        let prepared = self.prepared_jdk.lock().ok()?;
        match prepared.as_ref()? {
            (digest, RuntimeStatus::Ready { release, .. }) if digest == metadata_sha1 => {
                Some(release)
            }
            _ => None,
        }
    }

    pub fn take_prepared_jdk(&self, metadata_sha1: &str) -> Option<RuntimeStatus> {
        let mut prepared = self.prepared_jdk.lock().ok()?;
        if prepared.as_ref()?.0 == metadata_sha1 {
            return prepared.take().map(|(_, status)| status);
        }
        None
    }

    pub fn progress(&self, update: Update) -> bool {
        if let Ok(mut line) = self.line.lock() {
            line.replace(update);
        }
        !self.cancel.load(Ordering::Acquire)
    }
}

pub fn review(path: &Path, profile: uuid::Uuid) -> Result<(Inspection, GameFilePlan), String> {
    let inspection = inspect(path, profile, false)?;
    let plan = carbon_vanilla::game_file_plan(path, profile, false)?;
    if plan.metadata_sha1 != inspection.metadata.metadata_sha1 {
        return Err("Minecraft metadata changed. Review setup again.".into());
    }
    Ok((inspection, plan))
}

pub fn prepare(
    path: &Path,
    profile: uuid::Uuid,
    metadata_sha1: &str,
    offline: bool,
    activity: &Activity,
    diagnostics: &carbon_diagnostics::DiagnosticsBuffer,
) -> Result<(GameFilesPrepared, Result<Inspection, String>), String> {
    prepare_with(
        path,
        profile,
        metadata_sha1,
        offline,
        activity,
        diagnostics,
        |path, profile, metadata_sha1, activity, diagnostics| {
            carbon_setup::prepare_managed_java_observed(
                path,
                profile,
                metadata_sha1,
                |received, total| activity.java_progress(received, total),
                diagnostics,
            )
        },
    )
}

fn prepare_with(
    path: &Path,
    profile: uuid::Uuid,
    metadata_sha1: &str,
    offline: bool,
    activity: &Activity,
    diagnostics: &carbon_diagnostics::DiagnosticsBuffer,
    prepare_managed_java: impl FnOnce(
        &Path,
        uuid::Uuid,
        &str,
        &Activity,
        &carbon_diagnostics::DiagnosticsBuffer,
    ) -> Result<Inspection, String>,
) -> Result<(GameFilesPrepared, Result<Inspection, String>), String> {
    if !offline {
        let inspection = inspect(path, profile, true)?;
        if inspection.metadata.metadata_sha1 != metadata_sha1 {
            return Err("Minecraft metadata changed. Review setup again.".into());
        }
        if matches!(
            inspection.managed_java,
            RuntimeStatus::Available { .. } | RuntimeStatus::RepairNeeded { .. }
        ) {
            let verified =
                prepare_managed_java(path, profile, metadata_sha1, activity, diagnostics)?;
            let status = verified.managed_java;
            if status.java_home().is_some()
                && let Ok(mut prepared) = activity.prepared_jdk.lock()
            {
                prepared.replace((metadata_sha1.to_owned(), status));
            }
            activity.progress(Update::Busy("Checking Minecraft files…"));
            if activity.cancel.load(Ordering::Acquire) {
                return Err("Preparation cancelled after saving the JDK.".into());
            }
        }
    }
    let receipt =
        carbon_vanilla::prepare_reviewed_instance(path, profile, offline, metadata_sha1, |p| {
            let phase = match p.phase {
                "downloading" => "Downloading game files",
                "verifyingView" => "Verifying the game folder",
                "copyingView" => "Preparing the game folder",
                "activatingView" => "Activating the game folder",
                _ => "Verifying game files",
            };
            activity.progress(Update::Transfer(Transfer {
                phase,
                files: Some((p.completed_files as u64, p.total_files as u64)),
                bytes: (p.verified_bytes, p.total_bytes),
            }))
        })?;
    let refresh = inspect(path, profile, true).and_then(|report| {
        if report.metadata.metadata_sha1 == receipt.metadata_sha1 {
            Ok(report)
        } else {
            Err("Minecraft metadata changed. Review setup again.".into())
        }
    });
    Ok((receipt, refresh))
}

pub fn size_label(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / 1024.0 / 1024.0)
    } else {
        format!("{:.0} KiB", bytes as f64 / 1024.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
    use carbon_diagnostics::DiagnosticCode;
    use std::fs;

    #[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
    const METADATA_VERSION: &str = "26.3";
    #[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
    const METADATA_SHA1: &str = "df3dbd323b97f1a3f66981145e00e4df55adad37";
    #[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
    const METADATA: &[u8] = br#"{"id":"26.3","type":"release","javaVersion":{"majorVersion":25},"downloads":{"client":{"size":7,"sha1":"0000000000000000000000000000000000000000"}},"assetIndex":{"id":"26","size":2,"sha1":"1111111111111111111111111111111111111111"},"libraries":[]}"#;

    #[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
    fn seed_cached_metadata(root: &Path) {
        let cache = root.join("vanilla-metadata-v1");
        fs::create_dir_all(cache.join("objects")).unwrap();
        fs::create_dir_all(cache.join("versions")).unwrap();
        fs::write(cache.join("objects").join(METADATA_SHA1), METADATA).unwrap();
        let pin = format!(
            r#"{{"id":"{METADATA_VERSION}","type":"release","sha1":"{METADATA_SHA1}","url":"https://piston-meta.mojang.com/v1/packages/{METADATA_SHA1}/{METADATA_VERSION}.json"}}"#
        );
        fs::write(
            cache
                .join("versions")
                .join(format!("{METADATA_VERSION}.json")),
            pin,
        )
        .unwrap();
    }

    #[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
    #[test]
    fn primary_install_preparation_uses_the_session_diagnostics_seam() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        carbon_profiles::seed_review_library(&root, false).unwrap();
        let id = carbon_profiles::list(&root).unwrap()[0].id;
        seed_cached_metadata(&root);
        let meta = carbon_vanilla::prepare(&root, id, true).unwrap();
        let activity = Activity::default();
        let diagnostics = carbon_diagnostics::DiagnosticsBuffer::default();
        // The primary Install action must hand its failure to the same closed
        // session buffer, while the caller still receives the unchanged text.
        let canary = r"https://canary.invalid/C:\Users\canary\jdk.zip";

        let error = prepare_with(
            &root,
            id,
            &meta.metadata_sha1,
            false,
            &activity,
            &diagnostics,
            |_, _, _, _, diagnostics| {
                diagnostics.record_code(0, DiagnosticCode::DownloadFailed);
                Err(canary.to_owned())
            },
        )
        .err()
        .expect("a failed primary preparation must be reported");

        assert_eq!(error, canary);
        let snapshot = diagnostics.snapshot();
        assert_eq!(snapshot.accepted(), 1);
        assert_eq!(snapshot.events()[0].code(), DiagnosticCode::DownloadFailed);
        assert!(!format!("{:?}", snapshot.events()).contains("canary"));
    }

    fn seeded_review_root() -> DataRoot {
        DataRoot::open(true, true, false).unwrap()
    }

    #[cfg(feature = "dev-catalog-review")]
    #[test]
    fn catalog_review_requires_the_owned_comparison_library() {
        let mut root = DataRoot::open(true, true, true).unwrap();
        assert!(root.owns_comparison_library());
        assert!(!DataRoot::at(root.path.clone()).owns_comparison_library());
        assert!(!seeded_review_root().owns_comparison_library());
        root.path.push("another-library");
        assert!(!root.owns_comparison_library());
    }

    #[test]
    fn seeded_snapshot_load_is_stable_and_does_not_duplicate_instances() {
        let root = seeded_review_root();

        let first = carbon_store::snapshot(&root.path).unwrap();
        assert_eq!(first.message, "Local fixture library.");
        assert_eq!(first.instances.len(), 1);
        let instance = &first.instances[0];
        assert_eq!(instance.id, carbon_store::InstanceId::Sample);
        assert_eq!(instance.name, "Forest sample");
        assert_eq!(instance.phase, carbon_store::Phase::Idle);
        assert_eq!(instance.generation, carbon_store::Generation::A);
        assert!(instance.healthy);
        assert_eq!(instance.save_revision, 0);
        assert!(instance.review.is_none());

        let second = carbon_store::snapshot(&root.path).unwrap();
        assert_eq!(second.instances.len(), first.instances.len());
        assert_eq!(second.instances[0].id, instance.id);

        let profiles = carbon_profiles::list(&root.path).unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].name, "Vanilla survival");
        assert_eq!(profiles[0].version.id(), "26.3");
    }

    #[test]
    fn unseeded_snapshot_load_does_not_fabricate_library_content() {
        let root = DataRoot::open(true, false, false).unwrap();

        assert!(carbon_profiles::list(&root.path).unwrap().is_empty());
        let snapshot = carbon_store::snapshot(&root.path).unwrap();
        assert!(snapshot.instances.is_empty());
        assert_eq!(snapshot.metrics.object_count, 0);
        assert_eq!(snapshot.metrics.active_logical_bytes, 0);
    }

    #[test]
    fn missing_fixture_index_is_not_recreated_beside_existing_content() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        fs::create_dir_all(root.join("objects")).unwrap();
        let content = root.join("objects").join("existing-object");
        fs::write(&content, b"preserve me").unwrap();

        let error = carbon_store::snapshot(&root).unwrap_err();
        assert!(error.contains("index is missing"), "{error}");
        assert!(!root.join("library.json").exists());
        assert_eq!(fs::read(&content).unwrap(), b"preserve me");
    }

    #[test]
    fn malformed_fixture_index_is_preserved_verbatim() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        fs::create_dir_all(&root).unwrap();
        let index = root.join("library.json");
        let malformed = b"{ this is not a fixture index";
        fs::write(&index, malformed).unwrap();

        let error = carbon_store::snapshot(&root).unwrap_err();
        assert!(!error.is_empty());
        assert_eq!(fs::read(&index).unwrap(), malformed);
        assert!(!root.join(".fixture-write.tmp").exists());
    }

    #[test]
    fn malformed_profile_index_is_preserved_without_reseeding() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        carbon_profiles::seed_review_library(&root, false).unwrap();
        let index = root.join("personal").join("profiles.json");
        let malformed = b"{\"version\":1,\"profiles\":[";
        fs::write(&index, malformed).unwrap();

        let error = carbon_profiles::list(&root).unwrap_err();
        assert!(error.contains("unreadable"), "{error}");
        assert_eq!(fs::read(&index).unwrap(), malformed);
    }

    #[test]
    fn missing_profile_index_beside_initialized_data_is_not_recreated() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        carbon_profiles::seed_review_library(&root, false).unwrap();
        let index = root.join("personal").join("profiles.json");
        fs::remove_file(&index).unwrap();

        let error = carbon_profiles::list(&root).unwrap_err();
        assert!(error.contains("index is missing"), "{error}");
        assert!(!index.exists());
    }

    #[test]
    fn read_only_profile_probe_does_not_create_a_missing_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");

        assert!(
            carbon_profiles::existing_profile(&root, uuid::Uuid::nil())
                .unwrap()
                .is_none()
        );
        assert!(!root.exists());
    }

    #[test]
    fn offline_prepare_without_cached_metadata_fails_before_writing_game_files() {
        let root = seeded_review_root();
        let profile = carbon_profiles::list(&root.path).unwrap()[0].id;
        let activity = Activity::default();
        let digest = "0".repeat(40);

        let diagnostics = carbon_diagnostics::DiagnosticsBuffer::default();
        let error = match prepare(&root.path, profile, &digest, true, &activity, &diagnostics) {
            Ok(_) => panic!("offline preparation without cached metadata unexpectedly succeeded"),
            Err(error) => error,
        };
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        assert!(error.contains("metadata is missing or damaged"), "{error}");
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        assert_eq!(
            error,
            "Game file preparation is unsupported on this platform."
        );
        assert!(!root.path.join("game-files-v1").exists());
        assert_eq!(carbon_profiles::list(&root.path).unwrap().len(), 1);
        assert_eq!(
            carbon_store::snapshot(&root.path).unwrap().instances.len(),
            1
        );
        assert_eq!(activity.latest(), Update::Busy("Starting…"));
    }

    #[test]
    fn unknown_profile_is_rejected_before_review_or_prepare_touches_a_destination() {
        let root = seeded_review_root();
        let unknown = uuid::Uuid::nil();
        let activity = Activity::default();
        let digest = "0".repeat(40);
        let diagnostics = carbon_diagnostics::DiagnosticsBuffer::default();

        let review_error = match review(&root.path, unknown) {
            Ok(_) => panic!("review of an unknown profile unexpectedly succeeded"),
            Err(error) => error,
        };
        assert!(
            review_error.contains("Select an existing personal instance first."),
            "{review_error}"
        );
        let prepare_error =
            match prepare(&root.path, unknown, &digest, true, &activity, &diagnostics) {
                Ok(_) => panic!("preparation of an unknown profile unexpectedly succeeded"),
                Err(error) => error,
            };
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        assert!(
            prepare_error.contains("Select an existing personal instance first."),
            "{prepare_error}"
        );
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        assert_eq!(
            prepare_error,
            "Game file preparation is unsupported on this platform."
        );
        assert!(!root.path.join("game-files-v1").exists());
        assert_eq!(carbon_profiles::list(&root.path).unwrap().len(), 1);
        assert_eq!(
            carbon_store::snapshot(&root.path).unwrap().instances.len(),
            1
        );
    }

    #[test]
    fn fixture_mutations_stay_within_their_disposable_root() {
        let first = seeded_review_root();
        let second = seeded_review_root();
        assert_ne!(first.path, second.path);

        carbon_store::apply(&first.path, carbon_store::Action::CreateRepeat).unwrap();
        assert_eq!(
            carbon_store::snapshot(&first.path).unwrap().instances.len(),
            2
        );
        let second_snapshot = carbon_store::snapshot(&second.path).unwrap();
        assert_eq!(second_snapshot.instances.len(), 1);
        assert!(
            second_snapshot
                .instances
                .iter()
                .all(|instance| instance.id == carbon_store::InstanceId::Sample)
        );
        assert_eq!(carbon_profiles::list(&first.path).unwrap().len(), 1);
        assert_eq!(carbon_profiles::list(&second.path).unwrap().len(), 1);
    }

    #[test]
    fn activity_reports_cancellation_without_hiding_the_last_update() {
        let activity = Activity::default();
        assert_eq!(activity.latest(), Update::Busy("Starting…"));
        assert!(activity.progress(Update::Busy("Reviewing install")));
        assert_eq!(activity.latest(), Update::Busy("Reviewing install"));

        assert!(activity.java_progress(0, 0));
        assert_eq!(
            activity.latest(),
            Update::Busy("Verifying and preparing Java…")
        );
        assert!(activity.java_progress(64, 128));
        assert_eq!(
            activity.latest(),
            Update::Transfer(Transfer {
                phase: "Downloading managed JDK",
                files: None,
                bytes: (64, 128),
            })
        );
        assert!(activity.java_progress(128, 128));
        assert_eq!(
            activity.latest(),
            Update::Busy("Verifying and preparing Java…")
        );

        activity.cancel.store(true, Ordering::Release);
        assert!(!activity.progress(Update::Busy("Stopping")));
        assert_eq!(activity.latest(), Update::Busy("Stopping"));
    }

    #[test]
    fn size_labels_switch_units_at_the_documented_boundaries() {
        assert_eq!(size_label(0), "0 KiB");
        assert_eq!(size_label(1023), "1 KiB");
        assert_eq!(size_label(1024), "1 KiB");
        assert_eq!(size_label(1024 * 1024 - 1), "1024 KiB");
        assert_eq!(size_label(1024 * 1024), "1.0 MiB");
        assert_eq!(size_label(1024 * 1024 * 3 / 2), "1.5 MiB");
    }

    #[test]
    fn committed_jdk_can_be_recovered_only_for_the_reviewed_metadata() {
        let activity = Activity::default();
        activity.prepared_jdk.lock().unwrap().replace((
            "reviewed".into(),
            RuntimeStatus::Ready {
                major: 25,
                release: "test-release",
                download_bytes: 0,
                java_home: PathBuf::from("verified"),
            },
        ));
        activity.cancel.store(true, Ordering::Release);

        assert_eq!(
            activity.prepared_jdk_release("reviewed"),
            Some("test-release")
        );
        assert_eq!(activity.prepared_jdk_release("different"), None);
        assert!(activity.take_prepared_jdk("different").is_none());
        assert!(
            activity
                .take_prepared_jdk("reviewed")
                .is_some_and(|status| status.java_home().is_some())
        );
        assert!(activity.take_prepared_jdk("reviewed").is_none());
    }

    #[test]
    fn disposable_comparison_seed_keeps_personal_and_fixture_roots_together() {
        let first = DataRoot::open(true, true, false).unwrap();
        let second = DataRoot::open(true, false, false).unwrap();
        assert_ne!(first.path, second.path);
        let profiles = carbon_profiles::list(&first.path).unwrap();
        assert_eq!(profiles[0].name, "Vanilla survival");
        assert_eq!(profiles[0].version.id(), "26.3");
        assert_eq!(
            carbon_store::snapshot(&first.path).unwrap().instances.len(),
            1
        );
        assert!(carbon_profiles::list(&second.path).unwrap().is_empty());
        let path = first.path.clone();
        drop(first);
        assert!(!path.exists());
    }
}
