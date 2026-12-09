//! Read-only validation of saved launch preferences.
//!
//! These checks are pure over a profile snapshot: they never write, normalize or publish an
//! edit. Runtime-aware checks live in `carbon-setup` and reuse the issue and projection types
//! defined here.
use crate::{normalized_name, Profile};
use serde::{Deserialize, Serialize};
use uuid::Version;

pub const MIN_MEMORY_MIB: u32 = 512;
pub const MAX_MEMORY_MIB: u32 = 16_384;
pub const MIN_WINDOW_WIDTH: u32 = 320;
pub const MAX_WINDOW_WIDTH: u32 = 7_680;
pub const MIN_WINDOW_HEIGHT: u32 = 240;
pub const MAX_WINDOW_HEIGHT: u32 = 4_320;

/// The overall result of combining every observed check.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ValidationState {
    /// Every observed check passed and no launch constraint applies.
    Valid,
    /// An observed value is definitely invalid.
    Invalid,
    /// The values are valid but the instance is not launchable in this build.
    Blocked,
    /// At least one check could not be observed. Never reported as valid.
    CannotValidate,
}

/// How strongly an issue affects the instance.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    /// The selected value is invalid.
    Error,
    /// The value is valid but a documented constraint blocks launch.
    Warning,
    /// The check could not observe the runtime or filesystem state.
    Unavailable,
}

/// The setting an issue refers to. Display labels never contain local paths.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingField {
    Instance,
    Name,
    Version,
    MemoryMib,
    WindowWidth,
    WindowHeight,
    ImportedPack,
    ServerBinding,
    JavaSource,
    JavaHome,
    JavaVersion,
    JavaArchitecture,
    ManagedJava,
}

impl SettingField {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Instance => "Instance",
            Self::Name => "Profile name",
            Self::Version => "Minecraft version",
            Self::MemoryMib => "Memory",
            Self::WindowWidth => "Window width",
            Self::WindowHeight => "Window height",
            Self::ImportedPack => "Imported pack",
            Self::ServerBinding => "Server binding",
            Self::JavaSource => "Java source",
            Self::JavaHome => "Java home",
            Self::JavaVersion => "Java version",
            Self::JavaArchitecture => "Java architecture",
            Self::ManagedJava => "Managed Java",
        }
    }
}

/// An actionable explanation of one invalid, blocked or unobservable setting.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingIssue {
    pub severity: Severity,
    pub field: SettingField,
    /// The value that actually applies, or the accepted range when the value is invalid.
    pub effective: String,
    /// The value that was selected. Paths, account identifiers and tokens are omitted.
    pub selected: String,
    pub reason: String,
    pub remediation: String,
}

impl SettingIssue {
    pub fn new(
        severity: Severity,
        field: SettingField,
        effective: impl Into<String>,
        selected: impl Into<String>,
        reason: impl Into<String>,
        remediation: impl Into<String>,
    ) -> Self {
        Self {
            severity,
            field,
            effective: effective.into(),
            selected: selected.into(),
            reason: reason.into(),
            remediation: remediation.into(),
        }
    }
}

/// Display-ready values that apply to a saved profile before runtime observation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EffectiveProfile {
    pub name: String,
    pub version: String,
    pub memory_mib: u32,
    pub memory_bounds: String,
    pub window_width: u32,
    pub window_height: u32,
    pub window_bounds: String,
    pub launch_mode: String,
    pub pack: Option<String>,
    pub server_bound: bool,
}

/// Static validation for one saved profile snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StaticValidation {
    pub state: ValidationState,
    pub issues: Vec<SettingIssue>,
    pub effective: EffectiveProfile,
}

/// Fold observed issues into the single state a caller may display.
pub fn state(issues: &[SettingIssue]) -> ValidationState {
    if issues
        .iter()
        .any(|issue| issue.severity == Severity::Unavailable)
    {
        ValidationState::CannotValidate
    } else if issues.iter().any(|issue| issue.severity == Severity::Error) {
        ValidationState::Invalid
    } else if issues
        .iter()
        .any(|issue| issue.severity == Severity::Warning)
    {
        ValidationState::Blocked
    } else {
        ValidationState::Valid
    }
}

/// Replace control and directional formatting characters before display.
pub fn display_text(value: &str, limit: usize) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(character,
                    '\u{061c}'
                        | '\u{200e}'
                        | '\u{200f}'
                        | '\u{2028}'..='\u{202e}'
                        | '\u{2066}'..='\u{2069}')
            {
                '\u{FFFD}'
            } else {
                character
            }
        })
        .take(limit)
        .collect()
}

fn memory_bounds() -> String {
    format!("{MIN_MEMORY_MIB} to {MAX_MEMORY_MIB} MiB")
}

fn window_bounds() -> String {
    format!("width {MIN_WINDOW_WIDTH} to {MAX_WINDOW_WIDTH}, height {MIN_WINDOW_HEIGHT} to {MAX_WINDOW_HEIGHT} pixels")
}

fn launch_mode(profile: &Profile) -> String {
    match (
        profile.imported_pack.is_some(),
        profile.server_address.is_some(),
    ) {
        (true, true) => "Imported pack and server-bound (launch and join unavailable)".into(),
        (true, false) => "Imported pack (launch unavailable)".into(),
        (false, true) => "Server-bound (join unavailable)".into(),
        (false, false) => "Offline single player".into(),
    }
}

/// Run the static checks for one profile. No state is read, written or normalized.
pub fn validate(profile: &Profile) -> StaticValidation {
    let mut issues = Vec::new();

    if profile.id.get_version() != Some(Version::Random) {
        issues.push(SettingIssue::new(
            Severity::Error,
            SettingField::Instance,
            "A version 4 instance identifier",
            display_text(&profile.id.to_string(), 36),
            "The saved instance identifier is not a version 4 UUID.",
            "Restore a backup of the personal profile library and reopen the instance.",
        ));
    }

    match normalized_name(&profile.name) {
        Err(reason) => issues.push(SettingIssue::new(
            Severity::Error,
            SettingField::Name,
            "1 to 80 characters without control or directional formatting characters",
            display_text(&profile.name, 80),
            reason,
            "Choose a name of 1 to 80 characters without control or directional formatting characters.",
        )),
        Ok(name) if name != profile.name => issues.push(SettingIssue::new(
            Severity::Error,
            SettingField::Name,
            "1 to 80 characters with no leading or trailing whitespace",
            display_text(&profile.name, 80),
            "The saved name has leading or trailing whitespace.",
            "Remove the leading and trailing whitespace from the name.",
        )),
        Ok(_) => {}
    }

    if !(MIN_MEMORY_MIB..=MAX_MEMORY_MIB).contains(&profile.memory_mib) {
        issues.push(SettingIssue::new(
            Severity::Error,
            SettingField::MemoryMib,
            memory_bounds(),
            format!("{} MiB", profile.memory_mib),
            format!(
                "The selected memory is outside the accepted range of {}.",
                memory_bounds()
            ),
            "Choose a memory value inside the accepted range.",
        ));
    }

    if !(MIN_WINDOW_WIDTH..=MAX_WINDOW_WIDTH).contains(&profile.window_width) {
        issues.push(SettingIssue::new(
            Severity::Error,
            SettingField::WindowWidth,
            format!("{MIN_WINDOW_WIDTH} to {MAX_WINDOW_WIDTH} pixels"),
            format!("{} pixels", profile.window_width),
            format!(
                "The selected window width is outside the accepted range of {MIN_WINDOW_WIDTH} to {MAX_WINDOW_WIDTH} pixels."
            ),
            "Choose a window width inside the accepted range.",
        ));
    }

    if !(MIN_WINDOW_HEIGHT..=MAX_WINDOW_HEIGHT).contains(&profile.window_height) {
        issues.push(SettingIssue::new(
            Severity::Error,
            SettingField::WindowHeight,
            format!("{MIN_WINDOW_HEIGHT} to {MAX_WINDOW_HEIGHT} pixels"),
            format!("{} pixels", profile.window_height),
            format!(
                "The selected window height is outside the accepted range of {MIN_WINDOW_HEIGHT} to {MAX_WINDOW_HEIGHT} pixels."
            ),
            "Choose a window height inside the accepted range.",
        ));
    }

    let mut pack = None;
    if let Some(imported) = &profile.imported_pack {
        let label = display_text(&imported.name, 80);
        pack = Some(label.clone());
        let detail = match (&imported.loader, imported.pending_files) {
            (Some(loader), pending) => format!(
                "Imported pack {label} still needs a qualified {} loader and {pending} listed client files.",
                display_text(&loader.to_string(), 64)
            ),
            (None, pending) if pending > 0 => format!(
                "Imported pack {label} still needs {pending} listed client files."
            ),
            (None, _) => format!(
                "Imported pack {label} defines its own Minecraft version and launch preparation."
            ),
        };
        issues.push(SettingIssue::new(
            Severity::Warning,
            SettingField::ImportedPack,
            "Pack-supplied instance; launch preparation is unavailable in this build",
            "Imported pack",
            detail,
            "Keep using a local vanilla instance for launch until imported-pack launch is qualified.",
        ));
    }

    if profile.server_address.is_some() {
        issues.push(SettingIssue::new(
            Severity::Warning,
            SettingField::ServerBinding,
            "Server-bound instance; join is unavailable in this build",
            "Server address saved",
            profile.server_join_readiness().message(),
            "Use a local instance until protected launch and server join are available.",
        ));
    }

    let state = state(&issues);
    let effective = EffectiveProfile {
        name: display_text(&profile.name, 80),
        version: profile.version.id().to_owned(),
        memory_mib: profile.memory_mib,
        memory_bounds: memory_bounds(),
        window_width: profile.window_width,
        window_height: profile.window_height,
        window_bounds: window_bounds(),
        launch_mode: launch_mode(profile),
        pack,
        server_bound: profile.server_address.is_some(),
    };
    StaticValidation {
        state,
        issues,
        effective,
    }
}
