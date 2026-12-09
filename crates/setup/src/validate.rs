//! Runtime-aware, read-only validation of effective instance settings.
//!
//! This module reuses the passive Java metadata inspection used by `report`, `inspect` and
//! `select_java_home`. It never executes Java, never prepares a runtime and never writes state.
use super::java::{self, RuntimeReport};
use carbon_profiles::validation::{
    self, EffectiveProfile, SettingField, SettingIssue, Severity, ValidationState,
};
use carbon_profiles::{JavaChoice, Profile};
use carbon_runtime::RuntimeStatus;
use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;

/// The selected Java source and the values resolved without executing it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JavaEffective {
    pub required_major: u16,
    pub source: String,
    pub state: String,
    pub version: Option<String>,
    pub major: Option<u16>,
    pub architecture: Option<String>,
    pub managed_state: String,
}

/// One display-ready projection combining saved preferences and observed runtime state.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EffectiveSettings {
    pub profile: EffectiveProfile,
    pub java: JavaEffective,
}

/// Validation output for the Settings surface. The message never contains local paths.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ValidationReport {
    pub state: ValidationState,
    pub issues: Vec<SettingIssue>,
    /// Absent only when no saved instance could be observed.
    pub effective: Option<EffectiveSettings>,
    pub message: String,
}

/// Validate one saved profile without changing it.
///
/// Missing or unreadable state produces `CannotValidate`, never `Valid`.
pub fn validate_settings(root: &Path, profile_id: Uuid, required_major: u16) -> ValidationReport {
    let profile = match carbon_profiles::existing_profile(root, profile_id) {
        Ok(Some(profile)) => profile,
        Ok(None) => {
            return unavailable(
                "The saved instance is unavailable. Reload the instance list and retry.",
            )
        }
        Err(_) => {
            return unavailable(
                "The saved instance could not be read. Restore the profile library and retry.",
            )
        }
    };
    let choice = carbon_profiles::java_choice(root, profile_id);
    let managed = carbon_runtime::installed(root, required_major);
    let choice = choice
        .as_ref()
        .map(|(_, choice)| choice.as_ref())
        .map_err(Clone::clone);
    let managed = managed.as_ref().map_err(|error| error.to_string());
    observe(&profile, required_major, choice, managed)
}

/// Combine static checks with the already-observed Java state.
pub fn observe(
    profile: &Profile,
    required_major: u16,
    choice: Result<Option<&JavaChoice>, String>,
    managed: Result<&RuntimeStatus, String>,
) -> ValidationReport {
    let static_validation = validation::validate(profile);
    let selected_home = match &choice {
        Ok(Some(JavaChoice::Directory(home))) => Some(home.as_path()),
        _ => None,
    };
    let (runtime, home_error) = match selected_home {
        Some(home) => match java::inspect_selected(home, required_major) {
            Ok(runtime) => (runtime, None),
            Err(reason) => (
                RuntimeReport::missing(Some("Selected Java folder")),
                Some(reason),
            ),
        },
        None => {
            let managed_home = managed.as_ref().ok().and_then(|status| status.java_home());
            (
                java::inspect(
                    required_major,
                    choice.as_ref().ok().and_then(|choice| *choice),
                    managed_home,
                ),
                None,
            )
        }
    };

    let java = JavaEffective {
        required_major,
        source: java_source(&choice).into(),
        state: runtime.state.into(),
        version: runtime.version.clone(),
        major: runtime.major,
        architecture: runtime.architecture.clone(),
        managed_state: managed_state(&managed).into(),
    };
    let mut issues = static_validation.issues;
    issues.extend(java_issues(
        required_major,
        &choice,
        &managed,
        &runtime,
        home_error,
    ));
    let state = validation::state(&issues);
    let effective = EffectiveSettings {
        profile: static_validation.effective,
        java,
    };
    let message = message(state, &effective, &issues);
    ValidationReport {
        state,
        issues,
        effective: Some(effective),
        message,
    }
}

/// A fail-closed report for state that could not be observed at all.
pub fn unavailable(reason: impl Into<String>) -> ValidationReport {
    let reason = reason.into();
    let issue = SettingIssue::new(
        Severity::Unavailable,
        SettingField::Instance,
        "No effective settings",
        "Unavailable",
        reason.clone(),
        "Reload the instance list and retry.",
    );
    ValidationReport {
        state: ValidationState::CannotValidate,
        issues: vec![issue],
        effective: None,
        message: truncate(format!(
            "Settings cannot be validated. {reason} Effective settings are unavailable."
        )),
    }
}

fn java_source(choice: &Result<Option<&JavaChoice>, String>) -> &'static str {
    match choice {
        Ok(Some(JavaChoice::Directory(_))) => "Selected Java folder",
        Ok(Some(JavaChoice::Managed)) => "Carbon-managed Temurin",
        Ok(None) => "Automatic (JAVA_HOME or PATH)",
        Err(_) => "Unavailable",
    }
}

fn managed_state(managed: &Result<&RuntimeStatus, String>) -> &'static str {
    match managed {
        Ok(RuntimeStatus::Unsupported { .. }) => "unsupported",
        Ok(RuntimeStatus::Available { .. }) => "available",
        Ok(RuntimeStatus::RepairNeeded { .. }) => "repairNeeded",
        Ok(RuntimeStatus::Ready { .. }) => "ready",
        Err(_) => "unobservable",
    }
}

fn selected_java(runtime: &RuntimeReport) -> String {
    let version = runtime.version.as_deref().unwrap_or("unknown version");
    match (runtime.major, runtime.architecture.as_deref()) {
        (Some(major), Some(architecture)) => {
            format!("{version} (Java {major}, {architecture})")
        }
        (Some(major), None) => format!("{version} (Java {major})"),
        (None, _) => version.to_owned(),
    }
}

fn java_issues(
    required_major: u16,
    choice: &Result<Option<&JavaChoice>, String>,
    managed: &Result<&RuntimeStatus, String>,
    runtime: &RuntimeReport,
    home_error: Option<&'static str>,
) -> Vec<SettingIssue> {
    let mut issues = Vec::new();
    if required_major == 0 {
        issues.push(SettingIssue::new(
            Severity::Unavailable,
            SettingField::JavaVersion,
            "A supported Java requirement from the version metadata",
            "Unknown",
            "The version metadata does not declare a supported Java requirement.",
            "Reopen the instance online so its verified metadata can be checked again.",
        ));
        return issues;
    }
    let required = format!("Java {required_major} for this operating system and CPU");
    let selected = selected_java(runtime);

    if managed.is_err() {
        issues.push(SettingIssue::new(
            Severity::Unavailable,
            SettingField::ManagedJava,
            "A readable Carbon-managed Java store",
            "Unobservable",
            "The Carbon-managed Java store could not be observed.",
            "Check the Java storage location and permissions, then retry validation.",
        ));
    }

    match choice {
        Err(_) => issues.push(SettingIssue::new(
            Severity::Unavailable,
            SettingField::JavaSource,
            "A saved Java selection or automatic system Java",
            "Unreadable",
            "The saved Java choice could not be read.",
            "Reopen the instance and choose a Java home or managed Java again.",
        )),
        Ok(None) => match runtime.state {
            "compatible" => {}
            "incompatible" => issues.push(SettingIssue::new(
                Severity::Error,
                SettingField::JavaVersion,
                required,
                selected,
                "No Java selection was saved and the detected system Java does not satisfy the version requirement.",
                "Choose a matching Java home or prepare managed Java in Settings.",
            )),
            _ => issues.push(SettingIssue::new(
                Severity::Unavailable,
                SettingField::JavaSource,
                "A saved Java selection or automatic system Java",
                selected,
                "No Java selection was saved and no compatible system Java could be detected.",
                "Choose an installed Java home or prepare managed Java in Settings.",
            )),
        },
        Ok(Some(JavaChoice::Managed)) => match managed {
            Err(_) => {}
            Ok(RuntimeStatus::Unsupported { .. }) => issues.push(SettingIssue::new(
                Severity::Unavailable,
                SettingField::ManagedJava,
                required,
                "No managed build published",
                format!(
                    "No Carbon-managed Java build is published for Java {required_major} on this platform."
                ),
                "Choose an installed Java home instead.",
            )),
            Ok(RuntimeStatus::Available { .. }) => issues.push(SettingIssue::new(
                Severity::Unavailable,
                SettingField::ManagedJava,
                required,
                "Not prepared",
                "Managed Java is selected but has not been prepared.",
                "Prepare managed Java from the Settings command, then validate again.",
            )),
            Ok(RuntimeStatus::RepairNeeded { .. }) => issues.push(SettingIssue::new(
                Severity::Unavailable,
                SettingField::ManagedJava,
                required,
                "Repair needed",
                "The prepared managed Java files failed their integrity check and need repair.",
                "Repair managed Java from Settings, then validate again.",
            )),
            Ok(RuntimeStatus::Ready { .. }) => match runtime.state {
                "compatible" => {}
                "incompatible" => issues.push(SettingIssue::new(
                    Severity::Error,
                    SettingField::JavaVersion,
                    required,
                    selected,
                    "The prepared managed Java does not satisfy the version requirement.",
                    "Repair the managed Java runtime, then validate again.",
                )),
                _ => issues.push(SettingIssue::new(
                    Severity::Unavailable,
                    SettingField::JavaHome,
                    required,
                    selected,
                    "The prepared managed Java files could not be read.",
                    "Repair the managed Java runtime, then validate again.",
                )),
            },
        },
        Ok(Some(JavaChoice::Directory(_))) => match home_error {
            Some(reason) => issues.push(SettingIssue::new(
                Severity::Unavailable,
                SettingField::JavaHome,
                required,
                "Unreadable selected folder",
                reason,
                "Choose an ordinary Java home directory containing release metadata and bin/java.",
            )),
            None => match runtime.state {
                "compatible" => {}
                "incompatible" if runtime.major == Some(required_major) => {
                    issues.push(SettingIssue::new(
                        Severity::Error,
                        SettingField::JavaArchitecture,
                        required,
                        selected,
                        "The selected Java home declares a different operating system or CPU architecture.",
                        "Choose a Java home that matches this operating system and CPU architecture.",
                    ));
                }
                "incompatible" => issues.push(SettingIssue::new(
                    Severity::Error,
                    SettingField::JavaVersion,
                    required,
                    selected,
                    format!(
                        "This instance requires Java {required_major}, but the selected Java home declares a different major version."
                    ),
                    "Choose a Java home with the required major version.",
                )),
                _ => issues.push(SettingIssue::new(
                    Severity::Unavailable,
                    SettingField::JavaHome,
                    required,
                    selected,
                    "The selected Java home could not be read.",
                    "Choose an ordinary Java home directory containing release metadata and bin/java.",
                )),
            },
        },
    }
    issues
}

fn message(
    state: ValidationState,
    effective: &EffectiveSettings,
    issues: &[SettingIssue],
) -> String {
    let java = &effective.java;
    let profile = &effective.profile;
    let resolved = match (&java.version, java.major, java.architecture.as_deref()) {
        (Some(version), Some(major), Some(architecture)) => {
            format!("{version} (Java {major}, {architecture})")
        }
        (Some(version), Some(major), None) => format!("{version} (Java {major})"),
        (Some(version), None, _) => version.clone(),
        (None, Some(major), Some(architecture)) => format!("Java {major}, {architecture}"),
        (None, Some(major), None) => format!("Java {major}"),
        (None, None, _) => "not resolved".into(),
    };
    let values = format!(
        "Effective settings: Minecraft {}, {} MiB, {}x{}, Java {} from {}, required Java {}.",
        profile.version,
        profile.memory_mib,
        profile.window_width,
        profile.window_height,
        resolved,
        java.source,
        java.required_major
    );
    let prefix = match state {
        ValidationState::Valid => "Settings are valid.",
        ValidationState::Invalid => "Settings are invalid.",
        ValidationState::Blocked => "Settings are valid, but this instance is blocked.",
        ValidationState::CannotValidate => "Settings cannot be validated.",
    };
    let severity = match state {
        ValidationState::Valid => None,
        ValidationState::Invalid => Some(Severity::Error),
        ValidationState::Blocked => Some(Severity::Warning),
        ValidationState::CannotValidate => Some(Severity::Unavailable),
    };
    let reason = severity
        .and_then(|severity| issues.iter().find(|issue| issue.severity == severity))
        .map(|issue| issue.reason.as_str());
    truncate(match reason {
        Some(reason) => format!("{prefix} {values} {reason}"),
        None => format!("{prefix} {values}"),
    })
}

fn truncate(message: String) -> String {
    const LIMIT: usize = 400;
    if message.chars().count() <= LIMIT {
        return message;
    }
    let mut truncated: String = message.chars().take(LIMIT).collect();
    truncated.push_str("...");
    truncated
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_profiles::VanillaVersion;
    use std::fs;
    use std::path::PathBuf;

    fn test_profile() -> Profile {
        Profile {
            icon_id: None,
            imported_pack: None,
            server_address: None,
            id: Uuid::new_v4(),
            name: "Synthetic instance".into(),
            version: VanillaVersion::Release26_3,
            memory_mib: 2048,
            window_width: 1280,
            window_height: 720,
        }
    }

    fn java_home(root: &Path, major: &str, architecture: &str) -> PathBuf {
        let home = root.join(format!("jdk-{major}-{architecture}"));
        fs::create_dir_all(home.join("bin")).unwrap();
        fs::write(
            home.join("bin")
                .join(if cfg!(windows) { "java.exe" } else { "java" }),
            b"inert fixture",
        )
        .unwrap();
        fs::write(
            home.join("release"),
            format!(
                "JAVA_VERSION=\"{major}.0.1\"\nOS_ARCH=\"{architecture}\"\nOS_NAME=\"{}\"\n",
                std::env::consts::OS
            ),
        )
        .unwrap();
        home
    }

    fn available(major: u16) -> RuntimeStatus {
        RuntimeStatus::Available {
            major,
            release: "test",
            download_bytes: 1,
        }
    }

    fn ready(major: u16, home: &Path) -> RuntimeStatus {
        RuntimeStatus::Ready {
            major,
            release: "test",
            download_bytes: 1,
            java_home: home.to_path_buf(),
        }
    }

    fn issue(report: &ValidationReport, field: SettingField) -> &SettingIssue {
        report
            .issues
            .iter()
            .find(|issue| issue.field == field)
            .unwrap_or_else(|| panic!("missing {field:?} issue: {:?}", report.issues))
    }

    #[test]
    fn selected_java_major_mismatch_is_an_invalid_override() {
        let temp = tempfile::tempdir().unwrap();
        let home = java_home(temp.path(), "17", std::env::consts::ARCH);
        let choice = JavaChoice::Directory(home);
        let managed = available(21);
        let profile = test_profile();
        let report = observe(&profile, 21, Ok(Some(&choice)), Ok(&managed));
        assert_eq!(report.state, ValidationState::Invalid);
        let issue = issue(&report, SettingField::JavaVersion);
        assert_eq!(issue.severity, Severity::Error);
        assert!(issue.reason.contains("21"));
        let effective = report.effective.as_ref().unwrap();
        assert_eq!(effective.java.required_major, 21);
        assert_eq!(effective.java.major, Some(17));
        assert_eq!(effective.java.source, "Selected Java folder");
        assert!(report.message.contains("required Java 21"));
        assert!(report.message.contains("17.0.1"));
        assert!(!report
            .message
            .contains(temp.path().to_string_lossy().as_ref()));
    }

    #[test]
    fn unreadable_selected_home_cannot_be_validated() {
        let temp = tempfile::tempdir().unwrap();
        let choice = JavaChoice::Directory(temp.path().join("absent"));
        let managed = available(21);
        let report = observe(&test_profile(), 21, Ok(Some(&choice)), Ok(&managed));
        assert_eq!(report.state, ValidationState::CannotValidate);
        assert_eq!(
            issue(&report, SettingField::JavaHome).severity,
            Severity::Unavailable
        );
        let effective = report.effective.as_ref().unwrap();
        assert_eq!(effective.java.state, "missing");
        assert!(!report.message.contains("absent"));
    }

    #[test]
    fn wrong_architecture_is_reported_without_execution() {
        let temp = tempfile::tempdir().unwrap();
        let home = java_home(temp.path(), "21", "definitely-not-this-cpu");
        let choice = JavaChoice::Directory(home);
        let managed = available(21);
        let report = observe(&test_profile(), 21, Ok(Some(&choice)), Ok(&managed));
        assert_eq!(report.state, ValidationState::Invalid);
        let issue = issue(&report, SettingField::JavaArchitecture);
        assert!(issue.reason.contains("architecture"));
        let effective = report.effective.as_ref().unwrap();
        assert_eq!(
            effective.java.architecture.as_deref(),
            Some("definitely-not-this-cpu")
        );
    }

    #[test]
    fn managed_java_absent_is_not_reported_valid() {
        let managed = available(21);
        let report = observe(
            &test_profile(),
            21,
            Ok(Some(&JavaChoice::Managed)),
            Ok(&managed),
        );
        assert_eq!(report.state, ValidationState::CannotValidate);
        assert_eq!(
            issue(&report, SettingField::ManagedJava).severity,
            Severity::Unavailable
        );
        let effective = report.effective.as_ref().unwrap();
        assert_eq!(effective.java.source, "Carbon-managed Temurin");
        assert_eq!(effective.java.managed_state, "available");
        assert_ne!(report.state, ValidationState::Valid);
    }

    #[test]
    fn managed_java_prepared_with_a_compatible_home_is_valid() {
        let temp = tempfile::tempdir().unwrap();
        let home = java_home(temp.path(), "21", std::env::consts::ARCH);
        let managed = ready(21, &home);
        let report = observe(
            &test_profile(),
            21,
            Ok(Some(&JavaChoice::Managed)),
            Ok(&managed),
        );
        assert_eq!(report.state, ValidationState::Valid);
        assert!(report.issues.is_empty());
        let effective = report.effective.as_ref().unwrap();
        assert_eq!(effective.java.source, "Carbon-managed Temurin");
        assert_eq!(effective.java.managed_state, "ready");
        assert_eq!(effective.java.major, Some(21));
    }

    #[test]
    fn unobservable_runtime_store_cannot_validate_even_with_a_selected_home() {
        let temp = tempfile::tempdir().unwrap();
        let home = java_home(temp.path(), "21", std::env::consts::ARCH);
        let choice = JavaChoice::Directory(home);
        let report = observe(
            &test_profile(),
            21,
            Ok(Some(&choice)),
            Err("unsafe storage".into()),
        );
        assert_eq!(report.state, ValidationState::CannotValidate);
        assert_eq!(
            issue(&report, SettingField::ManagedJava).severity,
            Severity::Unavailable
        );
        let effective = report.effective.as_ref().unwrap();
        assert_eq!(effective.java.managed_state, "unobservable");
    }

    #[cfg(unix)]
    #[test]
    fn linked_java_home_is_refused_without_following_it() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let real = java_home(temp.path(), "21", std::env::consts::ARCH);
        let link = temp.path().join("linked-java");
        symlink(&real, &link).unwrap();
        let choice = JavaChoice::Directory(link);
        let managed = available(21);
        let report = observe(&test_profile(), 21, Ok(Some(&choice)), Ok(&managed));
        assert_eq!(report.state, ValidationState::CannotValidate);
        let issue = issue(&report, SettingField::JavaHome);
        assert!(issue.reason.contains("linked"));
        assert!(!report
            .message
            .contains(temp.path().to_string_lossy().as_ref()));
    }

    #[test]
    fn imported_pack_and_server_binding_are_blocked_without_a_launch_claim() {
        let temp = tempfile::tempdir().unwrap();
        let home = java_home(temp.path(), "21", std::env::consts::ARCH);
        let choice = JavaChoice::Directory(home);
        let managed = available(21);

        let mut packed = test_profile();
        packed.imported_pack = Some(carbon_profiles::ImportedPack {
            name: "Synthetic pack".into(),
            loader: Some(
                carbon_profiles::LoaderSpec::from_pack_dependency("fabric-loader", "0.16.10")
                    .unwrap(),
            ),
            pending_files: 2,
        });
        let report = observe(&packed, 21, Ok(Some(&choice)), Ok(&managed));
        assert_eq!(report.state, ValidationState::Blocked);
        assert_eq!(
            issue(&report, SettingField::ImportedPack).severity,
            Severity::Warning
        );
        let effective = report.effective.as_ref().unwrap();
        assert!(effective.profile.launch_mode.contains("Imported pack"));
        assert!(report.message.contains("blocked"));

        let mut bound = test_profile();
        bound.server_address =
            Some(carbon_profiles::ServerAddress::parse("play.example.org:25565").unwrap());
        let report = observe(&bound, 21, Ok(Some(&choice)), Ok(&managed));
        assert_eq!(report.state, ValidationState::Blocked);
        assert_eq!(
            issue(&report, SettingField::ServerBinding).severity,
            Severity::Warning
        );
        assert!(!report.message.contains("play.example.org"));
    }

    #[test]
    fn missing_instance_does_not_create_storage() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        let report = validate_settings(&root, Uuid::new_v4(), 21);
        assert_eq!(report.state, ValidationState::CannotValidate);
        assert!(report.effective.is_none());
        assert!(!root.exists());
    }

    #[test]
    fn validation_of_an_existing_library_does_not_write() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("library");
        carbon_profiles::seed_review_library(&root, false).unwrap();
        let id = carbon_profiles::list(&root).unwrap()[0].id;
        let before = fs::read_dir(&root).unwrap().count();
        let personal_before = fs::read_dir(root.join("personal")).unwrap().count();
        let _ = validate_settings(&root, id, 21);
        assert_eq!(before, fs::read_dir(&root).unwrap().count());
        assert_eq!(
            personal_before,
            fs::read_dir(root.join("personal")).unwrap().count()
        );
    }

    #[test]
    fn settings_value_boundaries_are_field_specific_errors() {
        let temp = tempfile::tempdir().unwrap();
        let home = java_home(temp.path(), "21", std::env::consts::ARCH);
        let choice = JavaChoice::Directory(home);
        let managed = available(21);
        let cases = [
            (512, 320, 240, None),
            (16_384, 7_680, 4_320, None),
            (511, 320, 240, Some(SettingField::MemoryMib)),
            (16_385, 320, 240, Some(SettingField::MemoryMib)),
            (2_048, 319, 240, Some(SettingField::WindowWidth)),
            (2_048, 7_681, 240, Some(SettingField::WindowWidth)),
            (2_048, 320, 239, Some(SettingField::WindowHeight)),
            (2_048, 320, 4_321, Some(SettingField::WindowHeight)),
        ];
        for (memory_mib, window_width, window_height, expected) in cases {
            let mut profile = test_profile();
            profile.memory_mib = memory_mib;
            profile.window_width = window_width;
            profile.window_height = window_height;
            let report = observe(&profile, 21, Ok(Some(&choice)), Ok(&managed));
            match expected {
                None => {
                    assert_eq!(report.state, ValidationState::Valid);
                    assert!(report.issues.is_empty());
                }
                Some(field) => {
                    assert_eq!(report.state, ValidationState::Invalid);
                    assert_eq!(report.issues.len(), 1);
                    let issue = issue(&report, field);
                    assert_eq!(issue.severity, Severity::Error);
                    assert!(!issue.effective.is_empty());
                    assert!(!issue.selected.is_empty());
                    assert!(!issue.remediation.is_empty());
                    let bounds = match field {
                        SettingField::MemoryMib => "512 to 16384 MiB",
                        SettingField::WindowWidth => "320 to 7680 pixels",
                        SettingField::WindowHeight => "240 to 4320 pixels",
                        _ => unreachable!(),
                    };
                    assert!(issue.effective.contains(bounds));
                    let effective = report.effective.as_ref().unwrap();
                    assert_eq!(effective.profile.memory_mib, memory_mib);
                    assert_eq!(effective.profile.window_width, window_width);
                    assert_eq!(effective.profile.window_height, window_height);
                }
            }
        }
    }

    #[test]
    fn invalid_names_and_identifiers_are_explained_as_errors() {
        let temp = tempfile::tempdir().unwrap();
        let home = java_home(temp.path(), "21", std::env::consts::ARCH);
        let choice = JavaChoice::Directory(home);
        let managed = available(21);
        for (name, id, field) in [
            (" padded ", Uuid::new_v4(), SettingField::Name),
            ("bad\u{202e}name", Uuid::new_v4(), SettingField::Name),
            ("", Uuid::new_v4(), SettingField::Name),
            ("Synthetic instance", Uuid::nil(), SettingField::Instance),
        ] {
            let mut profile = test_profile();
            profile.name = name.into();
            profile.id = id;
            let report = observe(&profile, 21, Ok(Some(&choice)), Ok(&managed));
            assert_eq!(report.state, ValidationState::Invalid, "{name:?}");
            let issue = issue(&report, field);
            assert_eq!(issue.severity, Severity::Error, "{name:?}");
            assert!(!issue.reason.is_empty(), "{name:?}");
            assert!(!issue.remediation.is_empty(), "{name:?}");
        }
    }

    #[test]
    fn missing_version_java_requirement_cannot_be_validated() {
        let managed = available(21);
        let report = observe(
            &test_profile(),
            0,
            Ok(Some(&JavaChoice::Managed)),
            Ok(&managed),
        );
        assert_eq!(report.state, ValidationState::CannotValidate);
        let issue = issue(&report, SettingField::JavaVersion);
        assert_eq!(issue.severity, Severity::Unavailable);
        assert!(issue
            .reason
            .contains("does not declare a supported Java requirement"));
        assert_eq!(report.effective.as_ref().unwrap().java.required_major, 0);
        assert!(report.message.contains("cannot be validated"));
    }

    #[test]
    fn unsupported_and_repair_needed_managed_states_are_unavailable() {
        for (managed, managed_state, needle) in [
            (
                RuntimeStatus::Unsupported { major: 21 },
                "unsupported",
                "No Carbon-managed Java build is published",
            ),
            (
                RuntimeStatus::RepairNeeded {
                    major: 21,
                    release: "test",
                    download_bytes: 1,
                },
                "repairNeeded",
                "integrity check",
            ),
        ] {
            let report = observe(
                &test_profile(),
                21,
                Ok(Some(&JavaChoice::Managed)),
                Ok(&managed),
            );
            assert_eq!(report.state, ValidationState::CannotValidate);
            let issue = issue(&report, SettingField::ManagedJava);
            assert_eq!(issue.severity, Severity::Unavailable);
            assert!(issue.reason.contains(needle));
            let effective = report.effective.as_ref().unwrap();
            assert_eq!(effective.java.managed_state, managed_state);
            assert_ne!(effective.java.state, "compatible");
        }
    }

    #[test]
    fn prepared_managed_runtime_that_no_longer_matches_cannot_validate() {
        let temp = tempfile::tempdir().unwrap();
        let wrong_major = java_home(temp.path(), "17", std::env::consts::ARCH);
        let managed = ready(21, &wrong_major);
        let report = observe(
            &test_profile(),
            21,
            Ok(Some(&JavaChoice::Managed)),
            Ok(&managed),
        );
        assert_eq!(report.state, ValidationState::Invalid);
        let version_issue = issue(&report, SettingField::JavaVersion);
        assert!(version_issue.reason.contains("does not satisfy"));
        let effective = report.effective.as_ref().unwrap();
        assert_eq!(effective.java.major, Some(17));
        assert_eq!(effective.java.managed_state, "ready");

        let missing_home = temp.path().join("managed-home-removed");
        let managed = ready(21, &missing_home);
        let report = observe(
            &test_profile(),
            21,
            Ok(Some(&JavaChoice::Managed)),
            Ok(&managed),
        );
        assert_eq!(report.state, ValidationState::CannotValidate);
        assert_eq!(
            issue(&report, SettingField::JavaHome).severity,
            Severity::Unavailable
        );
        assert_ne!(report.state, ValidationState::Valid);
    }

    #[test]
    fn automatic_java_is_judged_from_the_observed_runtime() {
        let temp = tempfile::tempdir().unwrap();
        let compatible = java_home(temp.path(), "21", std::env::consts::ARCH);
        let managed = ready(21, &compatible);
        let report = observe(&test_profile(), 21, Ok(None), Ok(&managed));
        assert_eq!(report.state, ValidationState::Valid);
        assert_eq!(
            report.effective.as_ref().unwrap().java.source,
            "Automatic (JAVA_HOME or PATH)"
        );

        let wrong = java_home(temp.path(), "17", std::env::consts::ARCH);
        let managed = ready(21, &wrong);
        let report = observe(&test_profile(), 21, Ok(None), Ok(&managed));
        assert_eq!(report.state, ValidationState::Invalid);
        let issue = issue(&report, SettingField::JavaVersion);
        assert!(issue.reason.contains("No Java selection was saved"));
    }

    #[test]
    fn unreadable_java_choice_is_unavailable_not_valid() {
        let managed = available(21);
        let report = observe(
            &test_profile(),
            21,
            Err("storage fault".into()),
            Ok(&managed),
        );
        assert_eq!(report.state, ValidationState::CannotValidate);
        let issue = issue(&report, SettingField::JavaSource);
        assert_eq!(issue.severity, Severity::Unavailable);
        let effective = report.effective.as_ref().unwrap();
        assert_eq!(effective.java.source, "Unavailable");
        assert!(!report.message.contains("storage fault"));
    }

    #[test]
    fn validation_output_never_repeats_the_selected_absolute_path() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("private-jdk-name");
        let choice = JavaChoice::Directory(home);
        let managed = available(21);
        let report = observe(&test_profile(), 21, Ok(Some(&choice)), Ok(&managed));
        assert_eq!(report.state, ValidationState::CannotValidate);
        let path = temp.path().to_string_lossy();
        assert!(!report.message.contains(path.as_ref()));
        for issue in &report.issues {
            for value in [
                &issue.effective,
                &issue.selected,
                &issue.reason,
                &issue.remediation,
            ] {
                assert!(!value.contains(path.as_ref()));
            }
        }
        let effective = report.effective.as_ref().unwrap();
        assert_eq!(effective.java.source, "Selected Java folder");
        assert_eq!(effective.java.state, "missing");
    }

    #[test]
    fn unavailable_reason_is_fail_closed_and_truncated() {
        let report = unavailable("x".repeat(500));
        assert_eq!(report.state, ValidationState::CannotValidate);
        assert!(report.effective.is_none());
        assert_eq!(report.issues.len(), 1);
        assert_eq!(report.issues[0].severity, Severity::Unavailable);
        assert_eq!(report.issues[0].field, SettingField::Instance);
        assert_eq!(report.message.chars().count(), 403);
        assert!(report.message.ends_with("..."));
    }
}
