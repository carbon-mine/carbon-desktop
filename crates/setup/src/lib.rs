//! Framework-neutral instance inspection and selection of verified Java runtimes.
mod forge_family_plan;
mod java;
mod loader_metadata;
mod loader_profile;
mod validate;
use carbon_diagnostics::{DiagnosticCode, DiagnosticsBuffer};
use carbon_profiles::{JavaChoice, VanillaVersion};
use carbon_vanilla::launch::{preview_launch_inputs, LaunchMode, LaunchSummary, PlanError};
pub use forge_family_plan::{
    plan_install, AllowedHosts, DataEntry, ForgeFileIdentity, ForgeInstallProfile, ForgePlanError,
    ForgeVersionDescriptor, InstallPlan, MavenCoordinate, VerifiedArtifact, VerifiedForgeFile,
};
pub use java::RuntimeReport;
pub use loader_metadata::{
    LoaderMetadataDescriptor, LoaderMetadataError, PinnedLoaderMetadata, VerifiedLoaderMetadata,
};
pub use loader_profile::{LoaderLibrary, LoaderProfileError, LoaderProfilePlan};
use serde::Serialize;
use std::path::{Path, PathBuf};
use uuid::Uuid;
pub use validate::{validate_settings, EffectiveSettings, JavaEffective, ValidationReport};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupReport {
    #[serde(flatten)]
    pub metadata: carbon_vanilla::PreparedVersion,
    pub runtime: java::RuntimeReport,
    pub managed_java: carbon_runtime::RuntimeStatus,
    pub client_file: carbon_vanilla::ClientStatus,
    pub game_files_cached: bool,
    pub game_files_prepared: bool,
    pub session_supported: bool,
    pub blocked_reasons: Vec<&'static str>,
    pub validation: ValidationReport,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchInputReview {
    pub summary: Option<LaunchSummary>,
    pub message: String,
}

fn launch_input_unavailable(message: impl Into<String>) -> LaunchInputReview {
    LaunchInputReview {
        summary: None,
        message: message.into(),
    }
}

/// Read and reverify existing app-managed inputs. Both shells call this on explicit review.
pub fn review_installed_launch_inputs(root: &Path, profile_id: Uuid) -> LaunchInputReview {
    if !cfg!(all(
        any(windows, target_os = "linux"),
        target_arch = "x86_64"
    )) {
        return launch_input_unavailable(
            "Vanilla launch input review is unavailable on this platform.",
        );
    }
    let Ok(Some(profile)) = carbon_profiles::existing_profile(root, profile_id) else {
        return launch_input_unavailable(
            "This instance is unavailable. Reload your instance list and retry.",
        );
    };
    if profile.imported_pack.is_some() {
        return launch_input_unavailable("Imported packs require their own launch preparation.");
    }
    let Ok(view) = carbon_vanilla::lease_installed_view(root, &profile) else {
        return launch_input_unavailable(
            "Prepare or verify this instance's private game files before reviewing launch inputs.",
        );
    };
    let summary = match preview_launch_inputs(&profile, &view, LaunchMode::OfflineSinglePlayer) {
        Ok(summary) => summary,
        Err(PlanError::GenerationChanged) => {
            return launch_input_unavailable(
                "The instance or its installed files changed during review. Check the launch inputs again.",
            );
        }
        Err(error) => return launch_input_unavailable(error.to_string()),
    };
    let message = format!(
        "Review found verified inputs for Minecraft {} with managed Java {}.",
        summary.version, summary.java_major
    );
    LaunchInputReview {
        summary: Some(summary),
        message,
    }
}

pub fn expected_choice(
    root: &Path,
    meta: &carbon_vanilla::PreparedVersion,
) -> Result<(VanillaVersion, Option<JavaChoice>), String> {
    let (version, choice) = carbon_profiles::java_choice(root, meta.profile_id)?;
    if version.id() != meta.version {
        return Err("The profile version changed. Reopen the instance and check again.".into());
    }
    Ok((version, choice))
}

pub fn required_java(meta: &carbon_vanilla::PreparedVersion) -> Result<u16, String> {
    u16::try_from(meta.java_major)
        .map_err(|_| "Unsupported Java requirement in the version metadata.".into())
}

pub fn report(root: &Path, meta: carbon_vanilla::PreparedVersion) -> Result<SetupReport, String> {
    let major = required_java(&meta)?;
    let managed_java = carbon_runtime::installed(root, major).map_err(|e| e.to_string())?;
    let (_, choice) = expected_choice(root, &meta)?;
    let runtime = java::inspect(major, choice.as_ref(), managed_java.java_home());
    let client_file = carbon_vanilla::client_status(root, meta.profile_id)?;
    if client_file.version != meta.version {
        return Err("The selected version changed. Recheck setup.".into());
    }
    let blocked_reasons = vec!["Protected Minecraft launch is unavailable in this build."];
    let game_files_cached = carbon_vanilla::has_game_install(root, meta.profile_id)?;
    let game_files_prepared =
        game_files_cached && carbon_vanilla::has_instance_view(root, meta.profile_id)?;
    let validation = match carbon_profiles::existing_profile(root, meta.profile_id) {
        Ok(Some(profile)) => {
            validate::observe(&profile, major, Ok(choice.as_ref()), Ok(&managed_java))
        }
        Ok(None) => validate::unavailable(
            "The saved instance is unavailable. Reload the instance list and retry.",
        ),
        Err(_) => validate::unavailable(
            "The saved instance could not be read. Restore the profile library and retry.",
        ),
    };
    Ok(SetupReport {
        game_files_cached,
        game_files_prepared,
        session_supported: carbon_session::supported(),
        metadata: meta,
        runtime,
        managed_java,
        client_file,
        blocked_reasons,
        validation,
    })
}

pub fn inspect(root: &Path, profile_id: Uuid, offline: bool) -> Result<SetupReport, String> {
    report(root, carbon_vanilla::prepare(root, profile_id, offline)?)
}

pub fn select_java_home(
    root: &Path,
    meta: carbon_vanilla::PreparedVersion,
    home: PathBuf,
) -> Result<SetupReport, String> {
    let (version, _) = expected_choice(root, &meta)?;
    let major = required_java(&meta)?;
    let actual = java::inspect_selected(&home, major).map_err(|reason| {
        format!("{reason} Choose a Java home containing its release metadata and bin directory.")
    })?;
    if actual.state != "compatible" {
        if let Some(selected_major) = actual.major.filter(|selected| *selected != major) {
            return Err(format!(
                "The selected folder declares Java {selected_major}. Choose a Java {major} folder for this operating system and CPU."
            ));
        }
        let architecture = actual
            .architecture
            .as_deref()
            .filter(|architecture| !architecture.is_empty())
            .unwrap_or("unknown");
        return Err(format!(
            "The selected folder does not match this operating system or CPU. Reported architecture: {architecture}. Choose Java {major} for {} ({}).",
            std::env::consts::OS,
            std::env::consts::ARCH,
        ));
    }
    carbon_profiles::select_java(root, meta.profile_id, version, JavaChoice::Directory(home))?;
    report(root, meta).map_err(|reason| {
        format!("Java selection saved. Recheck setup to refresh this view. {reason}")
    })
}

pub fn prepare_managed_java(
    root: &Path,
    profile_id: Uuid,
    metadata_sha1: &str,
    on_progress: impl FnMut(u64, u64) -> bool,
) -> Result<SetupReport, String> {
    prepare_managed_java_with(root, profile_id, metadata_sha1, on_progress, None)
}

/// Managed-Java preparation that also records typed failures for a session
/// diagnostics ring.
///
/// Only the typed `RuntimeError::Download` boundary is reported, before it is
/// stringified for callers. The error payload is never forwarded: one
/// [`DiagnosticCode::DownloadFailed`] event is recorded per terminal failed
/// invocation, and retries are recorded again rather than deduplicated.
/// Cancellation and every other typed failure record nothing.
///
/// Both the primary Install action and manual JDK preparation call this
/// function with the launcher's one session buffer.
///
/// [`prepare_managed_java`] shares this implementation and keeps its signature
/// and messages, recording nothing.
pub fn prepare_managed_java_observed(
    root: &Path,
    profile_id: Uuid,
    metadata_sha1: &str,
    on_progress: impl FnMut(u64, u64) -> bool,
    diagnostics: &DiagnosticsBuffer,
) -> Result<SetupReport, String> {
    prepare_managed_java_with(
        root,
        profile_id,
        metadata_sha1,
        on_progress,
        Some(diagnostics),
    )
}

fn prepare_managed_java_with(
    root: &Path,
    profile_id: Uuid,
    metadata_sha1: &str,
    on_progress: impl FnMut(u64, u64) -> bool,
    diagnostics: Option<&DiagnosticsBuffer>,
) -> Result<SetupReport, String> {
    prepare_managed_java_using(
        root,
        profile_id,
        metadata_sha1,
        on_progress,
        diagnostics,
        |major, on_progress| {
            carbon_runtime::prepare_with(root, major, on_progress).map_err(ManagedJavaError::from)
        },
    )
}

/// The preparation contract with the runtime step supplied by the caller.
///
/// Production always passes [`carbon_runtime::prepare_with`]. Unit tests use
/// this seam to exercise the observable preparation function with a synthetic
/// terminal error, because the pinned download endpoint cannot be failed on
/// demand without network access.
fn prepare_managed_java_using(
    root: &Path,
    profile_id: Uuid,
    metadata_sha1: &str,
    on_progress: impl FnMut(u64, u64) -> bool,
    diagnostics: Option<&DiagnosticsBuffer>,
    prepare: impl FnOnce(
        u16,
        &mut dyn FnMut(u64, u64) -> bool,
    ) -> Result<carbon_runtime::RuntimeStatus, ManagedJavaError>,
) -> Result<SetupReport, String> {
    let meta = carbon_vanilla::prepare(root, profile_id, true)?;
    if meta.metadata_sha1 != metadata_sha1 {
        return Err("The reviewed Minecraft version has changed. Review the installation again before downloading a JDK.".into());
    }
    let (version, _) = expected_choice(root, &meta)?;
    let major = required_java(&meta)?;
    let mut on_progress = on_progress;
    let prepared = match prepare(major, &mut on_progress) {
        Ok(prepared) => prepared,
        Err(error) => {
            record_managed_java_failure(diagnostics, error.failure);
            return Err(error.message);
        }
    };
    if prepared.java_home().is_none() {
        return Err("A managed runtime is unavailable for this Java version and platform.".into());
    }
    carbon_profiles::select_java(root, profile_id, version, JavaChoice::Managed).map_err(
        |reason| {
            format!("Managed Java is prepared. The instance selection could not be saved. {reason}")
        },
    )?;
    report(root, meta).map_err(|reason| {
        format!(
            "Managed Java is prepared and selected. Recheck setup to refresh this view. {reason}"
        )
    })
}

/// A terminal runtime failure split into the closed classification and the
/// unchanged caller-facing message. The message never reaches the ring.
struct ManagedJavaError {
    failure: ManagedJavaFailure,
    message: String,
}

impl From<carbon_runtime::RuntimeError> for ManagedJavaError {
    fn from(error: carbon_runtime::RuntimeError) -> Self {
        Self {
            failure: ManagedJavaFailure::classify(&error),
            message: error.to_string(),
        }
    }
}

/// The managed-Java terminal failures this slice can report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ManagedJavaFailure {
    /// The approved runtime download could not be reached or read.
    Download,
    /// Any other typed runtime failure. It has no truthful code in this slice
    /// and must not be reported as a download.
    Other,
}

impl ManagedJavaFailure {
    fn classify(error: &carbon_runtime::RuntimeError) -> Self {
        match error {
            carbon_runtime::RuntimeError::Download(_) => Self::Download,
            _ => Self::Other,
        }
    }

    const fn code(self) -> Option<DiagnosticCode> {
        match self {
            Self::Download => Some(DiagnosticCode::DownloadFailed),
            Self::Other => None,
        }
    }
}

/// Record one classified terminal failure against the session ring.
///
/// The typed error is deliberately not accepted here. Only the closed
/// classification crosses the boundary, so a URL, path or transport detail
/// cannot reach the buffer.
fn record_managed_java_failure(
    diagnostics: Option<&DiagnosticsBuffer>,
    failure: ManagedJavaFailure,
) {
    let (Some(diagnostics), Some(code)) = (diagnostics, failure.code()) else {
        return;
    };
    diagnostics.record_code(unix_ms(), code);
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod launch_tests {
    use super::*;
    use std::{fs, path::PathBuf};

    fn tree(root: &Path) -> Vec<PathBuf> {
        fn walk(directory: &Path, paths: &mut Vec<PathBuf>) {
            let Ok(entries) = fs::read_dir(directory) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                paths.push(path.clone());
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    walk(&path, paths);
                }
            }
        }
        let mut paths = Vec::new();
        walk(root, &mut paths);
        paths.sort();
        paths
    }

    fn supported_launch_platform() -> bool {
        cfg!(all(
            any(windows, target_os = "linux"),
            target_arch = "x86_64"
        ))
    }

    #[test]
    fn shared_launch_review_leaves_unprepared_storage_as_it_found_it() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let missing = review_installed_launch_inputs(&root, Uuid::nil());
        assert!(missing.summary.is_none());
        assert!(!root.exists());

        carbon_profiles::seed_review_library(&root, false).unwrap();
        let id = carbon_profiles::list(&root).unwrap()[0].id;
        let count_before = fs::read_dir(&root).unwrap().count();
        let unprepared = review_installed_launch_inputs(&root, id);
        assert!(unprepared.summary.is_none());
        assert_eq!(count_before, fs::read_dir(&root).unwrap().count());
        assert!(!root.join("vanilla-metadata-v1").exists());
        assert!(!root.join("instances-v1").exists());
    }

    #[test]
    fn review_refuses_imported_packs_before_touching_install_state() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        fs::create_dir_all(&root).unwrap();
        let pack = carbon_profiles::ImportedPack {
            name: "Synthetic pack".into(),
            loader: Some(
                carbon_profiles::LoaderSpec::from_pack_dependency("fabric-loader", "0.16.10")
                    .unwrap(),
            ),
            pending_files: 2,
        };
        let profile = carbon_profiles::import_instance(
            &root,
            Uuid::new_v4(),
            carbon_profiles::VanillaVersion::Release26_3,
            pack.clone(),
            |stage| {
                fs::write(stage.join("pack.mrpack"), b"synthetic pack")
                    .map_err(|error| error.to_string())
            },
        )
        .unwrap();
        assert_eq!(profile.imported_pack.as_ref(), Some(&pack));
        let before = tree(&root);
        let review = review_installed_launch_inputs(&root, profile.id);
        assert!(review.summary.is_none());
        if supported_launch_platform() {
            assert_eq!(
                review.message,
                "Imported packs require their own launch preparation."
            );
        }
        assert_eq!(before, tree(&root));
        assert!(!root.join("game-files-v1").exists());
    }

    #[test]
    fn review_refuses_an_unknown_instance_without_creating_storage() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        carbon_profiles::seed_review_library(&root, false).unwrap();
        let before = tree(&root);
        let review = review_installed_launch_inputs(&root, Uuid::new_v4());
        assert!(review.summary.is_none());
        if supported_launch_platform() {
            assert_eq!(
                review.message,
                "This instance is unavailable. Reload your instance list and retry."
            );
        }
        assert_eq!(before, tree(&root));
    }

    #[test]
    fn review_refuses_an_unprepared_instance_without_repairing_receipts() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        carbon_profiles::seed_review_library(&root, false).unwrap();
        let id = carbon_profiles::list(&root).unwrap()[0].id;
        let receipt_dir = root.join("game-files-v1/active");
        fs::create_dir_all(&receipt_dir).unwrap();
        let receipt = receipt_dir.join(format!("{id}.json"));
        fs::write(&receipt, br#"{"forged":true}"#).unwrap();
        let before = tree(&root);
        let first = review_installed_launch_inputs(&root, id);
        assert!(first.summary.is_none());
        if supported_launch_platform() {
            assert_eq!(
                first.message,
                "Prepare or verify this instance's private game files before reviewing launch inputs."
            );
        }
        assert_eq!(before, tree(&root));
        assert_eq!(fs::read(&receipt).unwrap(), br#"{"forged":true}"#);

        let second = review_installed_launch_inputs(&root, id);
        assert_eq!(first.message, second.message);
        assert_eq!(before, tree(&root));
        assert!(!root.join("instances-v1").exists());
    }

    #[test]
    fn review_refuses_an_incomplete_private_view_without_adding_lease_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        carbon_profiles::seed_review_library(&root, false).unwrap();
        let id = carbon_profiles::list(&root).unwrap()[0].id;
        let owner = root.join("instances-v1").join(id.to_string());
        fs::create_dir_all(&owner).unwrap();
        let before = tree(&root);
        let review = review_installed_launch_inputs(&root, id);
        assert!(review.summary.is_none());
        if supported_launch_platform() {
            assert_eq!(
                review.message,
                "Prepare or verify this instance's private game files before reviewing launch inputs."
            );
        }
        assert_eq!(before, tree(&root));
        assert!(!owner.join("view.lock").exists());
        assert!(!owner.join("game").exists());
    }

    #[test]
    fn review_of_a_non_directory_root_is_refused_without_changing_it() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        fs::write(&root, b"not a profile library").unwrap();
        let review = review_installed_launch_inputs(&root, Uuid::new_v4());
        assert!(review.summary.is_none());
        assert!(!review.message.is_empty());
        assert_eq!(fs::read(&root).unwrap(), b"not a profile library");
    }

    #[cfg(unix)]
    #[test]
    fn review_does_not_follow_a_linked_install_directory() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        carbon_profiles::seed_review_library(&root, false).unwrap();
        let id = carbon_profiles::list(&root).unwrap()[0].id;
        let outside = tmp.path().join("outside");
        fs::create_dir_all(outside.join("content")).unwrap();
        let canary = outside.join("content/canary");
        fs::write(&canary, b"canary").unwrap();
        symlink(&outside, root.join("instances-v1")).unwrap();
        let before = tree(&outside);
        let review = review_installed_launch_inputs(&root, id);
        assert!(review.summary.is_none());
        assert_eq!(fs::read(&canary).unwrap(), b"canary");
        assert_eq!(before, tree(&outside));
    }

    #[test]
    #[ignore = "requires an isolated copy of the verified 26.3 installation and managed Java"]
    fn shared_launch_review_uses_the_installed_release_and_managed_java_leases() {
        let root = PathBuf::from(
            std::env::var_os("CARBON_LAUNCH_INPUT_REVIEW_ROOT")
                .expect("Set the disposable verified review root"),
        );
        let id: Uuid = std::env::var("CARBON_LAUNCH_INPUT_REVIEW_PROFILE")
            .expect("Set the disposable installed profile ID")
            .parse()
            .unwrap();
        if std::env::var("CARBON_LAUNCH_INPUT_PREPARE_JAVA").as_deref() == Ok("1") {
            let metadata =
                carbon_vanilla::prepare(&root, id, true).expect("Read the installed version pin");
            assert_eq!(metadata.version, "26.3");
            prepare_managed_java(&root, id, &metadata.metadata_sha1, |_, _| true)
                .expect("Prepare the app-managed Java kit in the disposable fixture");
        }
        let owner = root.join("instances-v1").join(id.to_string());
        let save = owner.join("game/saves/preview-canary.dat");
        let receipt = root.join("game-files-v1/active").join(format!("{id}.json"));
        let saved = fs::read(&save).expect("seed the isolated save canary");
        let installed = fs::read(&receipt).expect("copy the verified active receipt");
        let before = std::time::Instant::now();
        let report = review_installed_launch_inputs(&root, id);
        let summary = report
            .summary
            .unwrap_or_else(|| panic!("{}", report.message));
        assert_eq!(summary.version, "26.3");
        assert_eq!(summary.java_major, 25);
        assert_eq!(summary.identity_slots, 5);
        assert_eq!(
            summary.classpath_entries,
            if cfg!(windows) { 75 } else { 67 }
        );
        assert_eq!(fs::read(&save).unwrap(), saved);
        assert_eq!(fs::read(&receipt).unwrap(), installed);
        assert!(!owner.join(".content-stage").exists());
        println!(
            "{} Read-only review completed in {:.2}s.",
            report.message,
            before.elapsed().as_secs_f64()
        );
    }
}

/// Setup preparation and preview boundaries, exercised only against temporary libraries.
#[cfg(test)]
mod setup_invariants {
    use super::*;
    use std::{
        cell::RefCell,
        fs,
        path::{Path, PathBuf},
    };

    const METADATA_VERSION: &str = "26.3";
    const METADATA_SHA1: &str = "df3dbd323b97f1a3f66981145e00e4df55adad37";
    const METADATA: &[u8] = br#"{"id":"26.3","type":"release","javaVersion":{"majorVersion":25},"downloads":{"client":{"size":7,"sha1":"0000000000000000000000000000000000000000"}},"assetIndex":{"id":"26","size":2,"sha1":"1111111111111111111111111111111111111111"},"libraries":[]}"#;
    const OFFLINE_REFUSAL: &str = "Verified version metadata is missing or damaged. Prepare this profile online once, then retry offline.";

    fn seeded_profile(root: &Path) -> Uuid {
        carbon_profiles::seed_review_library(root, false).unwrap();
        carbon_profiles::list(root).unwrap()[0].id
    }

    /// Publish a synthetic provider response exactly where the offline cache reads it.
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

    fn tree(root: &Path) -> Vec<PathBuf> {
        fn walk(directory: &Path, paths: &mut Vec<PathBuf>) {
            let Ok(entries) = fs::read_dir(directory) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                paths.push(path.clone());
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    walk(&path, paths);
                }
            }
        }
        let mut paths = Vec::new();
        walk(root, &mut paths);
        paths.sort();
        paths
    }

    fn has_runtime_generation(root: &Path) -> bool {
        let Ok(entries) = fs::read_dir(root) else {
            return false;
        };
        entries
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().starts_with("java-"))
    }

    #[test]
    fn rejected_java_homes_explain_the_mismatch_and_preserve_the_saved_choice() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let id = seeded_profile(&root);
        seed_cached_metadata(&root);
        let version = VanillaVersion::Release26_3;
        carbon_profiles::select_java(&root, id, version, JavaChoice::Managed).unwrap();
        let choices = root.join("personal/java.json");
        let saved = fs::read(&choices).unwrap();
        let home = tmp.path().join("private-java-directory");
        fs::create_dir_all(home.join("bin")).unwrap();
        let java = if cfg!(windows) { "java.exe" } else { "java" };
        fs::write(home.join("bin").join(java), b"inert test fixture").unwrap();

        let other_arch = if std::env::consts::ARCH == "aarch64" {
            "x86_64"
        } else {
            "aarch64"
        };
        for (major, arch, expected) in [
            (17, std::env::consts::ARCH, "declares Java 17"),
            (
                25,
                other_arch,
                "does not match this operating system or CPU",
            ),
            (25, "", "Reported architecture: unknown."),
        ] {
            fs::write(
                home.join("release"),
                format!(
                    "JAVA_VERSION={major}.0.2\nOS_ARCH={arch}\nOS_NAME={}\n",
                    std::env::consts::OS,
                ),
            )
            .unwrap();
            let metadata = carbon_vanilla::prepare(&root, id, true).unwrap();
            let error = select_java_home(&root, metadata, home.clone())
                .err()
                .expect("an incompatible Java home must be rejected");
            assert!(error.contains(expected), "{error}");
            assert!(error.contains("Choose Java 25") || error.contains("Choose a Java 25"));
            assert!(!error.contains("private-java-directory"), "{error}");
            assert_eq!(fs::read(&choices).unwrap(), saved);
        }
    }

    #[test]
    fn unknown_instance_is_refused_before_preparation_creates_cache_storage() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        seeded_profile(&root);
        let error = inspect(&root, Uuid::new_v4(), true)
            .err()
            .expect("an unknown instance must be refused");
        assert_eq!(error, "Select an existing personal instance first.");
        assert!(!root.join("vanilla-metadata-v1").exists());
        assert!(!root.join("game-files-v1").exists());
        assert!(!has_runtime_generation(&root));
    }

    #[test]
    fn incomplete_import_is_refused_before_cache_or_game_storage() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        fs::create_dir_all(&root).unwrap();
        let pack = carbon_profiles::ImportedPack {
            name: "Synthetic loader pack".into(),
            loader: Some(
                carbon_profiles::LoaderSpec::from_pack_dependency("fabric-loader", "0.16.10")
                    .unwrap(),
            ),
            pending_files: 1,
        };
        let profile = carbon_profiles::import_instance(
            &root,
            Uuid::new_v4(),
            carbon_profiles::VanillaVersion::Release26_3,
            pack,
            |stage| {
                fs::write(stage.join("pack.mrpack"), b"synthetic pack")
                    .map_err(|error| error.to_string())
            },
        )
        .unwrap();
        let error = inspect(&root, profile.id, true)
            .err()
            .expect("an incomplete import must be refused");
        assert_eq!(
            error,
            "This pack still needs its loader or listed client files. Vanilla preparation cannot complete this instance."
        );
        assert!(!root.join("vanilla-metadata-v1").exists());
        assert!(!root.join("game-files-v1").exists());
        assert!(!has_runtime_generation(&root));
    }

    #[test]
    fn cold_offline_preparation_refuses_without_publishing_cache_or_runtime() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let id = seeded_profile(&root);
        let error = inspect(&root, id, true)
            .err()
            .expect("a cold offline inspection must be refused");
        assert_eq!(error, OFFLINE_REFUSAL);
        assert!(!root
            .join("vanilla-metadata-v1/versions")
            .join(format!("{METADATA_VERSION}.json"))
            .exists());
        assert_eq!(
            fs::read_dir(root.join("vanilla-metadata-v1/objects"))
                .unwrap()
                .count(),
            0
        );
        assert!(!root.join("game-files-v1").exists());
        assert!(!root.join("instances-v1").exists());
        assert!(!has_runtime_generation(&root));
    }

    #[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
    #[test]
    fn cached_metadata_drives_report_without_claiming_game_files_are_prepared() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let id = seeded_profile(&root);
        seed_cached_metadata(&root);
        let report = inspect(&root, id, true).unwrap();
        assert_eq!(report.metadata.profile_id, id);
        assert_eq!(report.metadata.version, METADATA_VERSION);
        assert_eq!(report.metadata.java_major, 25);
        assert_eq!(report.metadata.metadata_sha1, METADATA_SHA1);
        assert_eq!(report.metadata.origin, carbon_vanilla::Origin::Cache);
        assert_eq!(
            report.client_file.status,
            carbon_vanilla::ClientState::Missing
        );
        assert_eq!(
            report.client_file.expected_sha1,
            "0000000000000000000000000000000000000000"
        );
        assert!(!report.game_files_cached);
        assert!(!report.game_files_prepared);
        assert_eq!(
            report.blocked_reasons,
            vec!["Protected Minecraft launch is unavailable in this build."]
        );
        // Only a Windows x86_64 build can include the protected session fixture.
        if !cfg!(all(windows, target_arch = "x86_64")) {
            assert!(!report.session_supported);
        }
        assert_eq!(
            fs::read(root.join("vanilla-metadata-v1/objects").join(METADATA_SHA1)).unwrap(),
            METADATA
        );
    }

    /// The cached provider metadata is platform neutral, but observing the
    /// private game files is not. A host without native preparation support
    /// must refuse instead of reporting the metadata cache as prepared game
    /// files.
    #[cfg(not(all(any(windows, target_os = "linux"), target_arch = "x86_64")))]
    #[test]
    fn cached_metadata_never_claims_game_files_without_native_preparation_support() {
        const UNSUPPORTED: &str = "Game file preparation is unsupported on this platform.";
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let id = seeded_profile(&root);
        seed_cached_metadata(&root);
        let prepared = carbon_vanilla::prepare(&root, id, true).unwrap();
        assert_eq!(prepared.origin, carbon_vanilla::Origin::Cache);
        let observed = report(&root, prepared);
        if cfg!(any(windows, target_os = "linux")) {
            // ARM and 32-bit Windows and Linux hosts still plan game files, so
            // only the metadata cache may be observed here.
            let report = observed.expect("game file planning is supported on this host");
            assert!(!report.game_files_cached);
            assert!(!report.game_files_prepared);
        } else {
            let error = observed
                .err()
                .expect("game file preparation is unsupported on this host");
            assert_eq!(error, UNSUPPORTED);
        }
        // Observation may create the empty game-file directories, but it must
        // never publish a receipt, object or instance view.
        assert!(
            tree(&root.join("game-files-v1"))
                .iter()
                .all(|path| path.is_dir()),
            "observation must not write game files"
        );
        assert!(!root.join("instances-v1").exists());
    }

    #[test]
    fn profile_version_change_is_refused_before_client_state_and_install_observations() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let id = seeded_profile(&root);
        seed_cached_metadata(&root);
        let meta = carbon_vanilla::prepare(&root, id, true).unwrap();
        let mut profile = carbon_profiles::list(&root).unwrap().remove(0);
        profile.version = carbon_profiles::VanillaVersion::Release1_21_1;
        carbon_profiles::change(&root, carbon_profiles::ProfileAction::Edit(profile)).unwrap();
        let error = report(&root, meta)
            .err()
            .expect("a changed profile version must be refused");
        assert_eq!(
            error,
            "The profile version changed. Reopen the instance and check again."
        );
        assert!(!root.join("vanilla-metadata-v1/clients").exists());
        assert!(!root.join("game-files-v1").exists());
    }

    #[test]
    fn stale_reviewed_pin_is_refused_before_managed_java_transfer() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let id = seeded_profile(&root);
        seed_cached_metadata(&root);
        let stale = "0".repeat(40);
        let calls = RefCell::new(Vec::new());
        let error = prepare_managed_java(&root, id, &stale, |done, total| {
            calls.borrow_mut().push((done, total));
            true
        })
        .err()
        .expect("a stale reviewed pin must be refused");
        assert_eq!(
            error,
            "The reviewed Minecraft version has changed. Review the installation again before downloading a JDK."
        );
        assert!(calls.borrow().is_empty());
        assert!(!has_runtime_generation(&root));
        assert!(carbon_profiles::java_choice(&root, id).unwrap().1.is_none());
    }

    #[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
    #[test]
    fn cancelled_managed_java_preparation_publishes_no_runtime_or_choice() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let id = seeded_profile(&root);
        seed_cached_metadata(&root);
        let meta = carbon_vanilla::prepare(&root, id, true).unwrap();
        let calls = RefCell::new(Vec::new());
        let error = prepare_managed_java(&root, id, &meta.metadata_sha1, |done, total| {
            calls.borrow_mut().push((done, total));
            false
        })
        .err()
        .expect("a cancelled preparation must be reported");
        assert_eq!(
            error,
            "Java preparation was cancelled. You can retry from the profile."
        );
        let calls = calls.into_inner();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, 0);
        assert!(calls[0].1 > 0);
        assert!(!has_runtime_generation(&root));
        assert!(carbon_profiles::java_choice(&root, id).unwrap().1.is_none());
    }

    #[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
    #[test]
    fn observed_managed_java_real_cancellation_records_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let id = seeded_profile(&root);
        seed_cached_metadata(&root);
        let meta = carbon_vanilla::prepare(&root, id, true).unwrap();
        let diagnostics = DiagnosticsBuffer::default();
        let error = prepare_managed_java_observed(
            &root,
            id,
            &meta.metadata_sha1,
            |_, _| false,
            &diagnostics,
        )
        .err()
        .expect("a cancelled preparation must be reported");
        assert_eq!(
            error,
            "Java preparation was cancelled. You can retry from the profile."
        );
        assert!(diagnostics.is_empty());
    }

    #[test]
    fn observed_managed_java_download_failure_records_one_event_per_retry() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let id = seeded_profile(&root);
        seed_cached_metadata(&root);
        let meta = carbon_vanilla::prepare(&root, id, true).unwrap();
        let diagnostics = DiagnosticsBuffer::default();
        // A payload-bearing message proves the caller still receives the
        // unchanged text while no URL or path crosses into the ring.
        let canary = r"https://canary.invalid/C:\Users\canary\jdk.zip";

        // Two separate terminal invocations must produce two events. There is
        // no deduplication by code, timestamp or session.
        for _ in 0..2 {
            let error = prepare_managed_java_using(
                &root,
                id,
                &meta.metadata_sha1,
                |_, _| true,
                Some(&diagnostics),
                |_, _| {
                    Err(ManagedJavaError {
                        failure: ManagedJavaFailure::Download,
                        message: canary.to_owned(),
                    })
                },
            )
            .err()
            .expect("a failed download must be reported");
            assert_eq!(error, canary);
        }

        let snapshot = diagnostics.snapshot();
        assert_eq!(snapshot.accepted(), 2);
        assert_eq!(snapshot.events().len(), 2);
        assert_eq!(snapshot.dropped_oldest(), 0);
        assert_eq!(snapshot.rejected_oversize(), 0);
        assert!(!snapshot.has_loss());
        for event in snapshot.events() {
            assert_eq!(event.code(), DiagnosticCode::DownloadFailed);
            assert_eq!(event.phase(), carbon_diagnostics::DiagnosticPhase::Download);
            assert_eq!(event.level(), carbon_diagnostics::DiagnosticLevel::Error);
            assert_eq!(event.detail(), carbon_diagnostics::DiagnosticDetail::None);
            assert!(event.estimated_bytes() <= carbon_diagnostics::DEFAULT_MAX_EVENT_BYTES);
            assert!(!format!("{event:?}").contains("canary"));
        }
        assert!(
            carbon_profiles::java_choice(&root, id).unwrap().1.is_none(),
            "a failed attempt must not publish a Java choice"
        );
    }

    #[test]
    fn observed_managed_java_cancellation_records_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let id = seeded_profile(&root);
        seed_cached_metadata(&root);
        let meta = carbon_vanilla::prepare(&root, id, true).unwrap();
        let diagnostics = DiagnosticsBuffer::default();
        let cancelled = carbon_runtime::RuntimeError::Cancelled;
        let message = cancelled.to_string();

        let error = prepare_managed_java_using(
            &root,
            id,
            &meta.metadata_sha1,
            |_, _| true,
            Some(&diagnostics),
            |_, _| Err(ManagedJavaError::from(cancelled)),
        )
        .err()
        .expect("a cancelled preparation must be reported");

        assert_eq!(error, message);
        assert!(diagnostics.is_empty());
        assert_eq!(diagnostics.snapshot().accepted(), 0);
    }

    #[test]
    fn non_download_managed_java_failures_never_reach_the_ring() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let id = seeded_profile(&root);
        seed_cached_metadata(&root);
        let meta = carbon_vanilla::prepare(&root, id, true).unwrap();
        let diagnostics = DiagnosticsBuffer::default();

        // Payload-bearing variants carry values that must never be forwarded.
        let errors = [
            carbon_runtime::RuntimeError::Busy,
            carbon_runtime::RuntimeError::UnsafeStorage,
            carbon_runtime::RuntimeError::Storage(std::io::Error::other(
                r"C:\Users\canary\jdk.zip",
            )),
            carbon_runtime::RuntimeError::SourceRejected,
            carbon_runtime::RuntimeError::Integrity,
            carbon_runtime::RuntimeError::Unavailable,
            carbon_runtime::RuntimeError::Archive("https://canary.invalid/jdk.tar.gz"),
        ];
        for error in errors {
            let message = error.to_string();
            let error = prepare_managed_java_using(
                &root,
                id,
                &meta.metadata_sha1,
                |_, _| true,
                Some(&diagnostics),
                |_, _| Err(ManagedJavaError::from(error)),
            )
            .err()
            .expect("a terminal runtime failure must be reported");
            // The existing caller still receives the unchanged message.
            assert_eq!(error, message);
        }
        assert!(diagnostics.is_empty());
        assert_eq!(diagnostics.snapshot().accepted(), 0);
    }

    /// Platforms without a pinned runtime must refuse the same call instead of
    /// returning early without publishing a runtime or a Java choice.
    #[cfg(not(all(any(windows, target_os = "linux"), target_arch = "x86_64")))]
    #[test]
    fn managed_java_preparation_refuses_without_a_platform_runtime() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let id = seeded_profile(&root);
        seed_cached_metadata(&root);
        let meta = carbon_vanilla::prepare(&root, id, true).unwrap();
        let calls = RefCell::new(Vec::new());
        let error = prepare_managed_java(&root, id, &meta.metadata_sha1, |done, total| {
            calls.borrow_mut().push((done, total));
            true
        })
        .err()
        .expect("an unavailable platform runtime must be refused");
        assert_eq!(
            error,
            "A managed runtime is unavailable for this Java version and platform."
        );
        assert!(calls.borrow().is_empty());
        assert!(!has_runtime_generation(&root));
        assert!(carbon_profiles::java_choice(&root, id).unwrap().1.is_none());
    }

    #[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
    #[test]
    fn launch_preview_refuses_unavailable_imported_and_unleased_instances() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let id = seeded_profile(&root);
        seed_cached_metadata(&root);

        let unknown = review_installed_launch_inputs(&root, Uuid::new_v4());
        assert!(unknown.summary.is_none());
        assert_eq!(
            unknown.message,
            "This instance is unavailable. Reload your instance list and retry."
        );

        let pack_root = tmp.path().join("pack-library");
        fs::create_dir_all(&pack_root).unwrap();
        let pack = carbon_profiles::ImportedPack {
            name: "Synthetic loader pack".into(),
            loader: Some(
                carbon_profiles::LoaderSpec::from_pack_dependency("fabric-loader", "0.16.10")
                    .unwrap(),
            ),
            pending_files: 1,
        };
        let imported = carbon_profiles::import_instance(
            &pack_root,
            Uuid::new_v4(),
            carbon_profiles::VanillaVersion::Release26_3,
            pack,
            |stage| {
                fs::write(stage.join("pack.mrpack"), b"synthetic pack")
                    .map_err(|error| error.to_string())
            },
        )
        .unwrap();
        let imported_review = review_installed_launch_inputs(&pack_root, imported.id);
        assert!(imported_review.summary.is_none());
        assert_eq!(
            imported_review.message,
            "Imported packs require their own launch preparation."
        );

        // Review refuses before leasing a view and must not create or alter storage.
        let before = tree(&root);
        let review = review_installed_launch_inputs(&root, id);
        assert!(review.summary.is_none());
        assert_eq!(
            review.message,
            "Prepare or verify this instance's private game files before reviewing launch inputs."
        );
        assert_eq!(before, tree(&root));
        assert!(!root.join("instances-v1").exists());
    }

    /// The same review must report platform unavailability rather than a
    /// vacuous pass when the host cannot plan launches.
    #[cfg(not(all(any(windows, target_os = "linux"), target_arch = "x86_64")))]
    #[test]
    fn launch_preview_reports_platform_unavailability_without_touching_storage() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let id = seeded_profile(&root);
        seed_cached_metadata(&root);
        let before = tree(&root);
        let review = review_installed_launch_inputs(&root, id);
        assert!(review.summary.is_none());
        assert_eq!(
            review.message,
            "Vanilla launch input review is unavailable on this platform."
        );
        assert_eq!(before, tree(&root));
        assert!(!root.join("instances-v1").exists());
    }

    #[test]
    fn setup_refusals_do_not_reveal_the_library_path() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let id = seeded_profile(&root);
        let messages = vec![
            inspect(&root, Uuid::new_v4(), true)
                .err()
                .expect("an unknown instance must be refused"),
            inspect(&root, id, true)
                .err()
                .expect("a cold offline inspection must be refused"),
            prepare_managed_java(&root, id, &"0".repeat(40), |_, _| true)
                .err()
                .expect("a stale reviewed pin must be refused"),
            review_installed_launch_inputs(&root, Uuid::new_v4()).message,
        ];

        let root_text = root.to_string_lossy().into_owned();
        let temp_text = tmp.path().to_string_lossy().into_owned();
        for message in messages {
            assert!(!message.contains(&root_text), "{message}");
            assert!(!message.contains(&temp_text), "{message}");
            assert!(!message.is_empty());
        }
    }
}
