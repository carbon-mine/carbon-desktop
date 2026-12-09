use carbon_profiles::validation::{SettingIssue, Severity, ValidationState};
use carbon_setup::ValidationReport;

pub struct ValidationSection {
    pub state_label: &'static str,
    pub state_note: String,
    pub effective_java: Option<String>,
    pub issues: Vec<ValidationIssueRow>,
}

pub struct ValidationIssueRow {
    pub field: &'static str,
    pub severity: &'static str,
    pub detail: String,
    pub remediation: String,
}

impl ValidationSection {
    /// The state row names its field so UIA reports the value without the
    /// visual label beside it.
    pub fn state_text(&self) -> String {
        format!("Validation: {}", self.state_label)
    }

    /// Effective Java is optional; expose it as one value row when observed.
    pub fn effective_java_text(&self) -> Option<String> {
        self.effective_java
            .as_ref()
            .map(|value| format!("Effective Java: {value}"))
    }
}

impl ValidationIssueRow {
    /// Each issue row is a list item labelled with its field and severity.
    pub fn heading_text(&self) -> String {
        format!("{}: {}", self.field, self.severity)
    }

    /// The remediation reads as an action, matching the visible copy.
    pub fn action_text(&self) -> String {
        format!("Action: {}", self.remediation)
    }
}

pub fn section(report: &ValidationReport) -> ValidationSection {
    let effective_java = report.effective.as_ref().map(|effective| {
        let java = &effective.java;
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
        format!(
            "Java {} from {}. Resolved: {}. Managed Java: {}.",
            java.required_major, java.source, resolved, java.managed_state
        )
    });

    let issues = report
        .issues
        .iter()
        .map(|issue| ValidationIssueRow {
            field: issue.field.label(),
            severity: severity_label(issue.severity),
            detail: issue_detail(issue),
            remediation: issue.remediation.clone(),
        })
        .collect();

    ValidationSection {
        state_label: state_label(report.state),
        state_note: state_note(report),
        effective_java,
        issues,
    }
}

fn state_label(state: ValidationState) -> &'static str {
    match state {
        ValidationState::Valid => "Valid",
        ValidationState::Invalid => "Invalid",
        ValidationState::Blocked => "Blocked",
        ValidationState::CannotValidate => "Cannot validate",
    }
}

fn severity_label(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "Error",
        Severity::Warning => "Warning",
        Severity::Unavailable => "Unavailable",
    }
}

fn state_note(report: &ValidationReport) -> String {
    match report.state {
        ValidationState::Valid => {
            "Saved settings and the observed Java state match this instance's requirements.".into()
        }
        ValidationState::Invalid => {
            "A saved setting or Java selection needs attention before launch.".into()
        }
        ValidationState::Blocked => {
            "Settings are valid, but this build cannot launch this instance yet.".into()
        }
        ValidationState::CannotValidate => {
            if report.effective.is_none() {
                "Effective settings could not be observed. No raw paths are shown.".into()
            } else {
                "Some checks could not be observed. The result is not reported as valid.".into()
            }
        }
    }
}

fn issue_detail(issue: &SettingIssue) -> String {
    // No raw paths; SettingIssue fields are already sanitized by the model.
    format!("{} {}", issue.reason, issue.selected_detail())
}

trait SelectedDetail {
    fn selected_detail(&self) -> String;
}

impl SelectedDetail for SettingIssue {
    fn selected_detail(&self) -> String {
        if self.selected.is_empty() || self.selected == "Unavailable" {
            format!("Expected: {}.", self.effective)
        } else {
            format!("Selected: {}. Expected: {}.", self.selected, self.effective)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use carbon_profiles::validation::EffectiveProfile;
    use carbon_profiles::validation::{SettingField, SettingIssue, Severity, ValidationState};
    use carbon_setup::{EffectiveSettings, JavaEffective, ValidationReport};

    fn effective() -> EffectiveSettings {
        EffectiveSettings {
            profile: EffectiveProfile {
                name: "Demo".into(),
                version: "1.21.5".into(),
                memory_mib: 2048,
                memory_bounds: "512 to 16384 MiB".into(),
                window_width: 1280,
                window_height: 720,
                window_bounds: "width 320 to 7680, height 240 to 4320 pixels".into(),
                launch_mode: "Offline single player".into(),
                pack: None,
                server_bound: false,
            },
            java: JavaEffective {
                required_major: 21,
                source: "Automatic (JAVA_HOME or PATH)".into(),
                state: "incompatible".into(),
                version: Some("17.0.1".into()),
                major: Some(17),
                architecture: Some("x64".into()),
                managed_state: "ready".into(),
            },
        }
    }

    #[test]
    fn section_reports_actionable_java_issue_without_paths() {
        let report = ValidationReport {
            state: ValidationState::Invalid,
            issues: vec![SettingIssue::new(
                Severity::Error,
                SettingField::JavaVersion,
                "Java 21 for this operating system and CPU",
                "17.0.1 (Java 17, x64)",
                "The detected system Java does not satisfy the version requirement.",
                "Choose a matching Java home or prepare managed Java in Settings.",
            )],
            effective: Some(effective()),
            message: "ignored by renderer".into(),
        };

        let section = section(&report);
        assert_eq!(section.state_label, "Invalid");
        assert!(section.state_note.contains("needs attention"));
        let java = section.effective_java.as_deref().unwrap();
        assert!(java.contains("Java 21"));
        assert!(java.contains("Automatic (JAVA_HOME or PATH)"));
        assert!(java.contains("17.0.1 (Java 17, x64)"));
        assert!(!java.contains('\\'));
        assert!(!java.contains("/Users"));
        assert_eq!(section.issues.len(), 1);
        assert_eq!(section.issues[0].field, "Java version");
        assert_eq!(section.issues[0].severity, "Error");
        assert!(section.issues[0].detail.contains("does not satisfy"));
        assert!(
            section.issues[0]
                .remediation
                .contains("prepare managed Java")
        );
    }

    #[test]
    fn accessible_rows_name_state_java_and_each_action() {
        let report = ValidationReport {
            state: ValidationState::Invalid,
            issues: vec![
                SettingIssue::new(
                    Severity::Error,
                    SettingField::JavaVersion,
                    "Java 21 for this operating system and CPU",
                    "17.0.1 (Java 17, x64)",
                    "The detected system Java does not satisfy the version requirement.",
                    "Choose a matching Java home or prepare managed Java in Settings.",
                ),
                SettingIssue::new(
                    Severity::Warning,
                    SettingField::MemoryMib,
                    "512 to 4096 MiB",
                    "8192 MiB",
                    "The selected memory exceeds the recommended range.",
                    "Lower the memory in instance settings.",
                ),
            ],
            effective: Some(effective()),
            message: "ignored by renderer".into(),
        };

        let section = section(&report);
        assert_eq!(section.state_text(), "Validation: Invalid");
        assert_eq!(
            section.effective_java_text().as_deref(),
            Some(
                "Effective Java: Java 21 from Automatic (JAVA_HOME or PATH). \
                 Resolved: 17.0.1 (Java 17, x64). Managed Java: ready."
            )
        );
        assert_eq!(section.issues[0].heading_text(), "Java version: Error");
        assert_eq!(
            section.issues[0].action_text(),
            "Action: Choose a matching Java home or prepare managed Java in Settings."
        );
        assert_eq!(section.issues[1].heading_text(), "Memory: Warning");
        assert_eq!(
            section.issues[1].action_text(),
            "Action: Lower the memory in instance settings."
        );
        assert!(section.issues[0].detail.contains("does not satisfy"));
        // Every issue exposes its own detail, so none are collapsed together.
        assert_ne!(section.issues[0].detail, section.issues[1].detail);
    }

    #[test]
    fn section_marks_unavailable_checks_honestly() {
        let report = ValidationReport {
            state: ValidationState::CannotValidate,
            issues: vec![SettingIssue::new(
                Severity::Unavailable,
                SettingField::JavaSource,
                "A saved Java selection or automatic system Java",
                "not resolved",
                "No Java selection was saved and no compatible system Java could be detected.",
                "Choose an installed Java home or prepare managed Java in Settings.",
            )],
            effective: Some(EffectiveSettings {
                java: JavaEffective {
                    required_major: 21,
                    source: "Automatic (JAVA_HOME or PATH)".into(),
                    state: "missing".into(),
                    version: None,
                    major: None,
                    architecture: None,
                    managed_state: "unobservable".into(),
                },
                ..effective()
            }),
            message: "ignored".into(),
        };

        let section = section(&report);
        assert_eq!(section.state_label, "Cannot validate");
        assert!(section.state_note.contains("could not be observed"));
        assert!(section.state_note.contains("not reported as valid"));
        assert_eq!(section.issues[0].severity, "Unavailable");
        assert!(
            section.issues[0]
                .detail
                .contains("No Java selection was saved")
        );
    }

    #[test]
    fn section_handles_absent_effective_settings() {
        let report = ValidationReport {
            state: ValidationState::CannotValidate,
            issues: vec![SettingIssue::new(
                Severity::Unavailable,
                SettingField::Instance,
                "No effective settings",
                "Unavailable",
                "The saved instance is unavailable. Reload the instance list and retry.",
                "Reload the instance list and retry.",
            )],
            effective: None,
            message: "ignored".into(),
        };

        let section = section(&report);
        assert_eq!(section.state_label, "Cannot validate");
        assert!(section.effective_java.is_none());
        assert!(
            section
                .state_note
                .contains("Effective settings could not be observed")
        );
        assert_eq!(section.issues.len(), 1);
    }
}
