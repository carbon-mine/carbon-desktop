// SPDX-License-Identifier: MPL-2.0
//! The typed handoff between planning and a production runner.
//!
//! [`LaunchSpec`] is the executable, pre-tokenized argument vector, working
//! directory, closed environment and scoped grants a production runner needs.
//! It carries no account identity or UI text, and no field names a token
//! value; the argv is an opaque list of already-split tokens. Each token now
//! carries a [`TokenClass`] so a `Secret` slot is distinguishable from a flag
//! in redacted output; the class does not make a credential in argv invisible
//! to the operating system. `LaunchSpec`'s own `Debug` is redacted, but the
//! seam cannot stop a consumer from logging the raw token vector or the built
//! [`Command`] in `Debug`. The spec is never rebuilt from a command string.
//! Every field is validated here, before a run
//! is admitted, so a malformed launch is refused instead of repaired.
//!
//! This module is a seam, not a spawn: the crate consumes a value once into a
//! [`std::process::Command`] built from the stored tokens, but this crate does
//! not start a process until the Windows backend consumes it. The fixture path
//! remains the only path that currently launches anything.
//!
//! Off Windows the value still builds and validates, so planning and adapter
//! tests can construct and inspect it on every host.
//!
//! ## Sealed refusals and what remains open
//!
//! - An empty `--clientId`/`--xuid` value is refused explicitly, not only by
//!   the generic empty-token check, so a relaxed generic check cannot admit an
//!   empty identity. The planner must still omit those options or supply
//!   non-empty values; this seam does not carry the online/offline mode.
//! - An executable that does not have exactly one hard link is refused with
//!   the other link-shaped executable refusals.
//! - When `HOME` is unset or empty on a non-Windows host, the protected set
//!   cannot name the account home. A grant that is a home directory by platform
//!   convention — `/root`, a direct child of `/home`, `/var/home` or `/Users`,
//!   or those parent directories themselves — is then refused rather than
//!   silently omitted. `/var/home` is the resolved spelling of `/home` on
//!   image-based Fedora hosts, so a planner that hands over the resolved path
//!   is refused too. The seam still does not consult passwd, so this is a
//!   refusal, not a lookup.
//! - On Windows the lexical home parents are Unix conventions, so when both
//!   `USERPROFILE` and `HOME` are unset or empty, a grant of `C:\Users\<name>`
//!   is not refused by shape. Naming the Windows profile directory needs an
//!   account lookup (`SHGetKnownFolderPath`, or the process token) that this
//!   slice deliberately does not carry; the desktop environment normally always
//!   sets `USERPROFILE`, so the gap is a stated limit rather than a silent one.
//! - A grant that equals the instance root is refused once the working
//!   directory fixes that root as its parent. The seam still does not carry the
//!   instance UUID, so the refusal is structural rather than an identity check.
//! - [`LaunchArg`] carries a [`TokenClass`] so redaction can name a token's
//!   class without printing its value. The class is a label, not a resolver:
//!   a `Secret` token still holds only a slot name until the runner fills it.

use std::{
    collections::BTreeMap,
    env,
    ffi::{OsStr, OsString},
    fmt, fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

/// The only environment keys a launch may set. Execution starts from
/// `env_clear()` and sets exactly these; anything else is absent from the child.
const ENVIRONMENT_ALLOWLIST: [&str; 14] = [
    "SystemRoot",
    "windir",
    "SystemDrive",
    "ComSpec",
    "TEMP",
    "TMP",
    "PATH",
    "JAVA_HOME",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "HOME",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
];

/// Keys that must never reach a child, even if the allowlist grows later.
/// The allowlist already excludes them; naming them keeps the refusal explicit.
const DENIED_ENVIRONMENT_KEYS: [&str; 13] = [
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "CLASSPATH",
    "MODULE_PATH",
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "DYLD_INSERT_LIBRARIES",
    "DYLD_LIBRARY_PATH",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
];

/// Internal, loader and allocation markers are refused by family, so a new
/// marker cannot become a way to influence a child.
const DENIED_ENVIRONMENT_PREFIXES: [&str; 3] = ["CARBON_", "DYLD_", "MALLOC_"];

/// Allowlisted keys whose value is a host path and must therefore be absolute.
const ABSOLUTE_ENVIRONMENT_KEYS: [&str; 10] = [
    "SystemRoot",
    "windir",
    "ComSpec",
    "TEMP",
    "TMP",
    "JAVA_HOME",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "HOME",
];

/// Identity-bearing options the vanilla client consumes. An empty value makes
/// the client fall back to a placeholder identity, so an empty one is refused
/// here even though [`LaunchArg`] already refuses an empty token in general.
const IDENTITY_ARGUMENTS: [&str; 2] = ["--clientId", "--xuid"];

/// Why a launch was refused before admission. The variants are this module's
/// own refusals; [`LaunchSpecError::code`] is a reader-mapping for the earlier
/// `PreparedLaunch` draft, not a second taxonomy. The message is fixed and
/// never interpolates a path or an OS error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LaunchSpecError {
    /// The argument vector is empty, contains an empty or control-bearing
    /// token, or gives `--clientId`/`--xuid` an empty value.
    Token,
    /// The executable is not an absolute, regular file with one hard link.
    Executable,
    /// The executable is a batch, script or legacy launcher a shell would run.
    ShellLauncher,
    /// The Windows executable has no extension, so a `.exe` sibling could be resolved.
    UnexpectedExecutableExtension,
    /// The working directory is not an absolute, existing, non-linked directory.
    WorkingDirectory,
    /// The environment contains a key or value outside the allowlist.
    Environment,
    /// A grant root is missing, duplicated, overlapping across sides or the filesystem root.
    Grant,
    /// One grant root contains another root on the same side.
    NestedGrant,
}

impl LaunchSpecError {
    /// The earlier-draft `PREPARED-*` label for this refusal. The merged
    /// refusal surface is `PlayError`/`PlayBlocker` (`docs/launch-handoff.md`,
    /// "Refusal surface"); these strings exist only so a reader of the earlier
    /// draft can map a refusal, and are not a log key, a support-bundle code
    /// or a second taxonomy.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Token => "PREPARED-TOKEN-UNRESOLVED",
            Self::Executable => "PREPARED-EXECUTABLE-UNSAFE",
            Self::ShellLauncher => "PREPARED-EXECUTABLE-SHELL",
            Self::UnexpectedExecutableExtension => "PREPARED-EXECUTABLE-EXTENSION",
            Self::WorkingDirectory => "PREPARED-WORKDIR-UNSAFE",
            Self::Environment => "PREPARED-ENV-REJECTED",
            Self::Grant => "PREPARED-GRANT-REJECTED",
            Self::NestedGrant => "PREPARED-GRANT-NESTED",
        }
    }

    /// The fixed, redacted message shown to a caller.
    pub const fn message(self) -> &'static str {
        match self {
            Self::Token => "The launch is incomplete.",
            Self::Executable => "The Java runtime is not usable.",
            Self::ShellLauncher => "The Java runtime must be an executable file.",
            Self::UnexpectedExecutableExtension => "The Java runtime path must be an .exe file.",
            Self::WorkingDirectory => "The game directory is not usable.",
            Self::Environment => "The launch environment is not permitted.",
            Self::Grant => "The launch asked for access it does not have.",
            Self::NestedGrant => "The launch asked for access it does not have.",
        }
    }
}

impl fmt::Display for LaunchSpecError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message())
    }
}

impl std::error::Error for LaunchSpecError {}

/// What a token names, for redacted reporting only. The class never changes
/// how a token is passed: every token is still one argv element.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TokenClass {
    Plain,
    Path,
    Secret,
}

/// One already-split argument. A token is moved to the child as one argument;
/// it is never joined into a command string, quoted by us or split again.
///
/// Empty tokens and tokens containing control characters (including NUL) are
/// refused. Everything else, including spaces, quotes, `%VAR%`, `&` and
/// non-ASCII text, is preserved byte for byte.
pub struct LaunchArg {
    value: OsString,
    class: TokenClass,
}

impl LaunchArg {
    /// Accept one already-split token, refusing an empty or control-bearing one.
    pub fn new(value: impl Into<OsString>) -> Result<Self, LaunchSpecError> {
        Self::classified(value, TokenClass::Plain)
    }

    /// Accept one already-split path token. The class changes redaction only.
    pub fn path(value: impl Into<OsString>) -> Result<Self, LaunchSpecError> {
        Self::classified(value, TokenClass::Path)
    }

    /// Accept an identity slot name. The value is a slot, never a credential;
    /// the runner resolves it at spawn.
    pub fn secret(value: impl Into<OsString>) -> Result<Self, LaunchSpecError> {
        Self::classified(value, TokenClass::Secret)
    }

    fn classified(value: impl Into<OsString>, class: TokenClass) -> Result<Self, LaunchSpecError> {
        let value = value.into();
        if value.is_empty() || value.to_string_lossy().chars().any(char::is_control) {
            return Err(LaunchSpecError::Token);
        }
        Ok(Self { value, class })
    }

    /// The token exactly as it will be passed to the child.
    pub(crate) fn as_os_str(&self) -> &OsStr {
        &self.value
    }

    /// The token's redaction class.
    pub(crate) fn class(&self) -> TokenClass {
        self.class
    }
}

impl fmt::Debug for LaunchArg {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "LaunchArg({:?})", self.class())
    }
}

/// Whether the token vector carries an identity option with an empty value.
/// The empty token refusal in [`LaunchArg::new`] already covers the split
/// `--clientId ""` form, but this check stays explicit and inspects both the
/// split form and the inline `--clientId=` form, so relaxing the generic check
/// cannot silently admit an empty identity.
fn argv_has_empty_identity_value(argv: &[LaunchArg]) -> bool {
    for (index, argument) in argv.iter().enumerate() {
        let Some(token) = argument.as_os_str().to_str() else {
            // A non-UTF-8 token cannot spell an ASCII identity option.
            continue;
        };
        let (name, inline_value) = match token.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (token, None),
        };
        if !IDENTITY_ARGUMENTS.contains(&name) {
            continue;
        }
        let value_is_empty = match inline_value {
            Some(value) => value.is_empty(),
            // The value is the next token; a missing one is refused as well.
            None => !argv
                .get(index + 1)
                .is_some_and(|next| !next.as_os_str().is_empty()),
        };
        if value_is_empty {
            return true;
        }
    }
    false
}

/// The closed environment for one launch. Keys are canonical allowlist names,
/// unique without regard to ASCII case, and sorted. Values are held only to be
/// handed to the child: [`fmt::Debug`] prints keys, never values.
pub struct LaunchEnvironment {
    entries: BTreeMap<&'static str, OsString>,
}

impl LaunchEnvironment {
    /// Accept only allowlisted keys, one entry per key, with safe values.
    pub fn new<I, K, V>(variables: I) -> Result<Self, LaunchSpecError>
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<OsString>,
        V: Into<OsString>,
    {
        let mut entries = BTreeMap::new();
        for (key, value) in variables {
            let key = canonical_environment_key(&key.into())?;
            let value = value.into();
            if !environment_value_is_safe(&value) {
                return Err(LaunchSpecError::Environment);
            }
            if key == "PATH" {
                validate_path_value(&value)?;
            }
            if ABSOLUTE_ENVIRONMENT_KEYS.contains(&key) && !Path::new(&value).is_absolute() {
                return Err(LaunchSpecError::Environment);
            }
            if entries.insert(key, value).is_some() {
                return Err(LaunchSpecError::Environment);
            }
        }
        Ok(Self { entries })
    }

    /// The canonical allowlist keys this launch will set, sorted.
    pub fn keys(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.entries.keys().copied()
    }

    /// One value by allowlist key, matched without regard to ASCII case.
    pub fn get(&self, key: &str) -> Option<&OsStr> {
        let key = canonical_environment_key(OsStr::new(key)).ok()?;
        self.entries.get(key).map(OsString::as_os_str)
    }
}

impl fmt::Debug for LaunchEnvironment {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let keys: Vec<&str> = self.keys().collect();
        formatter
            .debug_struct("LaunchEnvironment")
            .field("keys", &keys)
            .finish()
    }
}

/// Enumerated read and write roots for one launch. Every root is canonical,
/// disjoint from the other side, never the filesystem root and never the user
/// home or a platform app-config directory. A grant is a root, not a glob: a
/// root that contains another root on the same side is refused, and a root
/// that equals or overlaps the other side is refused.
///
/// The instance root is refused structurally: once the working directory is
/// known, its parent is the instance root, and no grant may equal it. The seam
/// still does not carry the instance UUID, so this is not an identity check.
pub struct LaunchGrants {
    read: Vec<PathBuf>,
    write: Vec<PathBuf>,
}

impl LaunchGrants {
    /// Canonicalize and reject duplicate or nested roots on each side, then
    /// make the two sides disjoint. At least one root is required on each side.
    pub fn new(
        read: impl IntoIterator<Item = PathBuf>,
        write: impl IntoIterator<Item = PathBuf>,
    ) -> Result<Self, LaunchSpecError> {
        Self::with_host_policy(
            read,
            write,
            &protected_grant_roots(),
            account_home_is_unresolved(),
        )
    }

    /// The same checks with the host policy injected, so the unresolved-home
    /// branch can be tested without reading or mutating the environment.
    fn with_host_policy(
        read: impl IntoIterator<Item = PathBuf>,
        write: impl IntoIterator<Item = PathBuf>,
        protected: &[PathBuf],
        home_is_unresolved: bool,
    ) -> Result<Self, LaunchSpecError> {
        let read = canonical_grant_roots(read, protected, home_is_unresolved)?;
        let write = canonical_grant_roots(write, protected, home_is_unresolved)?;
        for readable in &read {
            for writable in &write {
                if readable.starts_with(writable) || writable.starts_with(readable) {
                    return Err(LaunchSpecError::Grant);
                }
            }
        }
        Ok(Self { read, write })
    }

    /// The canonical read roots, in input order.
    pub fn read(&self) -> &[PathBuf] {
        &self.read
    }

    /// The canonical write roots, in input order.
    pub fn write(&self) -> &[PathBuf] {
        &self.write
    }
}

impl fmt::Debug for LaunchGrants {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LaunchGrants")
            .field("read", &self.read.len())
            .field("write", &self.write.len())
            .finish()
    }
}

/// A validated launch handoff. Construction is the only way to build one; a
/// value that exists has already passed every check below. It is not `Clone`,
/// not serializable and has no `Default`.
pub struct LaunchSpec {
    executable: PathBuf,
    argv: Vec<LaunchArg>,
    working_directory: PathBuf,
    environment: LaunchEnvironment,
    grants: LaunchGrants,
}

impl LaunchSpec {
    /// Validate and assemble one launch.
    ///
    /// The executable must be an absolute regular file with one hard link
    /// inside a read grant and outside every write grant. The working directory
    /// must be an absolute existing directory inside a write grant. The
    /// argument vector must be non-empty, every token already split, and no
    /// `--clientId`/`--xuid` value may be empty. A grant equal to the working
    /// directory's parent is refused as the instance root.
    pub fn new(
        executable: PathBuf,
        argv: Vec<LaunchArg>,
        working_directory: PathBuf,
        environment: LaunchEnvironment,
        grants: LaunchGrants,
    ) -> Result<Self, LaunchSpecError> {
        if argv.is_empty() || argv_has_empty_identity_value(&argv) {
            return Err(LaunchSpecError::Token);
        }
        let executable = canonical_file(&executable)?;
        if !grants.read.iter().any(|root| executable.starts_with(root))
            || grants.write.iter().any(|root| executable.starts_with(root))
        {
            return Err(LaunchSpecError::Executable);
        }
        let working_directory =
            canonical_directory(&working_directory, LaunchSpecError::WorkingDirectory)?;
        // `<instance>/game` fixes the instance root as its parent. A grant for
        // that parent would admit the whole instance, so refuse it even though
        // the seam has no instance UUID to compare.
        if working_directory.parent().is_some_and(|instance_root| {
            grants
                .read
                .iter()
                .chain(grants.write.iter())
                .any(|root| root == instance_root)
        }) {
            return Err(LaunchSpecError::Grant);
        }
        if !grants
            .write
            .iter()
            .any(|root| working_directory.starts_with(root))
        {
            return Err(LaunchSpecError::WorkingDirectory);
        }
        Ok(Self {
            executable,
            argv,
            working_directory,
            environment,
            grants,
        })
    }

    /// The canonical executable inside the read grants. Crate-internal
    /// inspection only; the handoff surface does not expose it.
    #[cfg_attr(not(test), allow(dead_code))] // consumed by the S23-2b runner
    pub(crate) fn executable(&self) -> &Path {
        &self.executable
    }

    /// The token vector, in order. The program is not included. Crate-internal
    /// inspection only; the handoff surface does not expose it.
    #[cfg_attr(not(test), allow(dead_code))] // consumed by the S23-2b runner
    pub(crate) fn argv(&self) -> &[LaunchArg] {
        &self.argv
    }

    /// The canonical working directory inside the write grants. Crate-internal
    /// inspection only; the handoff surface does not expose it.
    #[cfg_attr(not(test), allow(dead_code))] // consumed by the S23-2b runner
    pub(crate) fn working_directory(&self) -> &Path {
        &self.working_directory
    }

    /// The closed environment, values included. Crate-internal inspection
    /// only; the handoff surface does not expose it.
    #[cfg_attr(not(test), allow(dead_code))] // consumed by the S23-2b runner
    pub(crate) fn environment(&self) -> &LaunchEnvironment {
        &self.environment
    }

    /// Consume the handoff into the command it describes.
    ///
    /// This value is move-only and single-use: call this once, immediately
    /// before spawning, and do not retain the resulting [`Command`] for a
    /// second run. The program is the validated executable, each [`LaunchArg`]
    /// is appended as its own argument, and the child starts from a cleared
    /// environment containing exactly the allowlisted keys. No shell is
    /// involved and the arguments are never joined into one string.
    #[cfg_attr(not(test), allow(dead_code))] // consumed by the S23-2b runner
    pub(crate) fn into_command(self) -> Command {
        debug_assert!(
            !self
                .argv
                .iter()
                .any(|argument| argument.class == TokenClass::Secret),
            "a secret token is a slot; the runner resolves it before spawn"
        );
        let mut command = Command::new(&self.executable);
        command.args(self.argv.iter().map(LaunchArg::as_os_str));
        command.current_dir(&self.working_directory);
        command.env_clear();
        for (key, value) in &self.environment.entries {
            command.env(*key, value);
        }
        command
    }
}

impl fmt::Debug for LaunchSpec {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LaunchSpec")
            .field("executable", &"<redacted>")
            .field("argv", &self.argv.len())
            .field("working_directory", &"<redacted>")
            .field("environment", &self.environment)
            .field("grants", &self.grants)
            .finish()
    }
}

fn canonical_environment_key(key: &OsStr) -> Result<&'static str, LaunchSpecError> {
    let key = key.to_str().ok_or(LaunchSpecError::Environment)?;
    if !key_is_identifier(key) || denied_environment_key(key) {
        return Err(LaunchSpecError::Environment);
    }
    ENVIRONMENT_ALLOWLIST
        .iter()
        .copied()
        .find(|allowed| allowed.eq_ignore_ascii_case(key))
        .ok_or(LaunchSpecError::Environment)
}

fn key_is_identifier(key: &str) -> bool {
    if key.is_empty() || key.len() > 64 || !key.is_ascii() {
        return false;
    }
    let mut bytes = key.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn denied_environment_key(key: &str) -> bool {
    DENIED_ENVIRONMENT_KEYS
        .iter()
        .any(|denied| denied.eq_ignore_ascii_case(key))
        || DENIED_ENVIRONMENT_PREFIXES.iter().any(|prefix| {
            key.get(..prefix.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
        })
}

fn environment_value_is_safe(value: &OsStr) -> bool {
    !value.is_empty() && !value.to_string_lossy().chars().any(char::is_control)
}

/// A `PATH` value is checked lexically: a non-empty list of absolute
/// directories, each without a `.` or `..` component and not a filesystem root.
/// An empty or relative entry would add the working directory, or an
/// attacker-chosen one, to the child's search path, so both are refused.
///
/// This does not prove that a directory exists, that it is the runtime's own
/// Java directory, or that a later symlink or junction cannot redirect it. The
/// runner rechecks containment at every gate that touches the filesystem.
fn validate_path_value(value: &OsStr) -> Result<(), LaunchSpecError> {
    let mut entries = 0usize;
    for entry in env::split_paths(value) {
        entries += 1;
        if !entry.is_absolute() || has_traversal(&entry) || is_filesystem_root(&entry) {
            return Err(LaunchSpecError::Environment);
        }
    }
    if entries == 0 {
        return Err(LaunchSpecError::Environment);
    }
    Ok(())
}

fn canonical_file(path: &Path) -> Result<PathBuf, LaunchSpecError> {
    if !path.is_absolute() || has_traversal(path) {
        return Err(LaunchSpecError::Executable);
    }
    let metadata = fs::symlink_metadata(path).map_err(|_| LaunchSpecError::Executable)?;
    if !metadata.is_file() || is_link_like(&metadata) || has_multiple_hard_links(path, &metadata) {
        return Err(LaunchSpecError::Executable);
    }
    // Name-shape checks come after the file check so a directory or a missing
    // path keeps the general executable refusal. Both run before the path is
    // canonicalized, and again after it, because Win32 can normalize a trailing
    // dot or space onto a batch file and `CreateProcess` appends `.exe` to a
    // program name that is not already an executable image.
    #[cfg(windows)]
    {
        if windows_shell_launcher_extension(path) {
            return Err(LaunchSpecError::ShellLauncher);
        }
        // Win32 drops a trailing dot or space from the final component, so a
        // name such as `java.bat.` does not describe the file the filesystem
        // will resolve. Leave those spellings to the recheck below instead of
        // judging the raw name.
        if !win32_trims_trailing_dot_or_space(path) && unexpected_executable_extension(path) {
            return Err(LaunchSpecError::UnexpectedExecutableExtension);
        }
    }
    let canonical = fs::canonicalize(path).map_err(|_| LaunchSpecError::Executable)?;
    // Win32 normalizes a trailing dot or space, so a name such as `java.bat.`
    // can reach the batch file after the first check. Recheck the path the
    // filesystem actually resolved.
    #[cfg(windows)]
    {
        if windows_shell_launcher_extension(&canonical) {
            return Err(LaunchSpecError::ShellLauncher);
        }
        if unexpected_executable_extension(&canonical) {
            return Err(LaunchSpecError::UnexpectedExecutableExtension);
        }
    }
    Ok(canonical)
}

/// Windows `CreateProcess` appends `.exe` to a name that already has an
/// unreviewed extension (`java.bak` probes `java.bak.exe`), so only an `.exe`
/// path names the file that was validated. The Java runtime is always an
/// executable image in this contract.
#[cfg(any(windows, test))]
fn unexpected_executable_extension(path: &Path) -> bool {
    !path
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
}

/// Windows `Command` can route a batch or script launcher through a command
/// interpreter. `.com` is a legacy DOS program rather than the reviewed Java
/// runtime, so it is refused with the same group. The helper is available to
/// tests on every host; only the Windows validation path acts on it.
#[cfg(any(windows, test))]
fn windows_shell_launcher_extension(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(OsStr::to_str) else {
        return false;
    };
    ["cmd", "bat", "ps1", "com"]
        .iter()
        .any(|blocked| extension.eq_ignore_ascii_case(blocked))
}

/// Win32 strips trailing dots and spaces from the final component, so such a
/// name does not describe the file the filesystem resolves. The canonicalized
/// path is rechecked instead.
#[cfg(windows)]
fn win32_trims_trailing_dot_or_space(path: &Path) -> bool {
    path.file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|name| name.ends_with('.') || name.ends_with(' '))
}

/// A directory path is inspected only after trailing separators are removed.
/// On Unix, `symlink_metadata("link/")` follows the link because the trailing
/// separator forces directory resolution; without this, a symlinked grant with
/// a trailing `/` would pass the link check. A filesystem root keeps its
/// separator because it has no final component to retain.
fn canonical_directory(path: &Path, error: LaunchSpecError) -> Result<PathBuf, LaunchSpecError> {
    if !path.is_absolute() || has_traversal(path) {
        return Err(error);
    }
    let path = trim_trailing_separators(path);
    let metadata = fs::symlink_metadata(&path).map_err(|_| error)?;
    if !metadata.is_dir() || is_link_like(&metadata) {
        return Err(error);
    }
    let canonical = fs::canonicalize(&path).map_err(|_| error)?;
    if is_filesystem_root(&canonical) {
        return Err(error);
    }
    Ok(canonical)
}

/// Remove trailing separators without touching the final component. A path that
/// is already a filesystem root has no final component and is returned as-is.
fn trim_trailing_separators(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => parent.join(name),
        _ => path.to_path_buf(),
    }
}

fn canonical_grant_roots(
    roots: impl IntoIterator<Item = PathBuf>,
    protected: &[PathBuf],
    home_is_unresolved: bool,
) -> Result<Vec<PathBuf>, LaunchSpecError> {
    let mut canonical: Vec<PathBuf> = Vec::new();
    for root in roots {
        let resolved = canonical_directory(&root, LaunchSpecError::Grant)?;
        if let Some(error) =
            canonical_grant_refusal(&root, &resolved, protected, home_is_unresolved)
        {
            return Err(error);
        }
        if canonical.iter().any(|existing| existing == &resolved) {
            return Err(LaunchSpecError::Grant);
        }
        // A duplicate stays the general grant refusal; a strict subset on the
        // same side is the dedicated nested-root refusal.
        if canonical
            .iter()
            .any(|existing| existing.starts_with(&resolved) || resolved.starts_with(existing))
        {
            return Err(LaunchSpecError::NestedGrant);
        }
        canonical.push(resolved);
    }
    if canonical.is_empty() {
        return Err(LaunchSpecError::Grant);
    }
    Ok(canonical)
}

/// The host home and app-config directories a grant must never name. They come
/// from the environment because the seam does not carry a path service; an
/// unset, empty or non-existent value cannot be a canonical grant either. On a
/// non-Windows host with `HOME` unset or empty this list cannot include the
/// account home, so [`account_home_is_unresolved`] makes the caller refuse
/// home-shaped roots instead of leaving the home unprotected.
fn protected_grant_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for key in [
        "USERPROFILE",
        "HOME",
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_CONFIG_HOME",
    ] {
        if let Some(root) = env::var_os(key).and_then(|value| fs::canonicalize(value).ok()) {
            roots.push(root);
        }
    }
    if let Some(root) =
        env::var_os("HOME").and_then(|home| fs::canonicalize(Path::new(&home).join(".config")).ok())
    {
        roots.push(root);
    }
    roots
}

/// Whether this seam cannot name the account home. Windows reads it from
/// `USERPROFILE` (or `HOME` as a fallback), so it is unresolved only when both
/// are missing; elsewhere `HOME` is the only source and a missing value leaves
/// the home unknown. An empty value is treated exactly like a missing one: a
/// service manager can pass `HOME=` and `fs::canonicalize("")` cannot recover a
/// path, so the protected set would silently lose the home while this check
/// still claimed it was known. Passwd is never consulted, so this is a refusal
/// condition, not a lookup.
fn account_home_is_unresolved() -> bool {
    home_is_unresolved(
        env::var_os("USERPROFILE").as_deref(),
        env::var_os("HOME").as_deref(),
    )
}

/// The unresolved-home rule with the environment values supplied by the caller.
#[cfg(windows)]
fn home_is_unresolved(user_profile: Option<&OsStr>, home: Option<&OsStr>) -> bool {
    is_absent_or_empty(user_profile) && is_absent_or_empty(home)
}

/// The unresolved-home rule with the environment values supplied by the caller.
#[cfg(not(windows))]
fn home_is_unresolved(_user_profile: Option<&OsStr>, home: Option<&OsStr>) -> bool {
    is_absent_or_empty(home)
}

fn is_absent_or_empty(value: Option<&OsStr>) -> bool {
    value.is_none_or(OsStr::is_empty)
}

/// The conventional parent directories of a per-account home directory. When
/// `HOME` is unset every direct child — and the parent itself, which reaches
/// every child — is refused, because the seam cannot tell which one is the
/// account's own home and will not guess.
const HOME_DIRECTORY_PARENTS: [&str; 3] = ["/home", "/var/home", "/Users"];

/// Home directories that are not a child of a conventional parent.
const HOME_DIRECTORY_ROOTS: [&str; 1] = ["/root"];

/// Whether `root` is a home directory by platform convention. Purely lexical:
/// it never consults passwd or the filesystem, so it cannot invent a lookup.
fn names_a_home_directory(root: &Path) -> bool {
    let is_a_home_parent = HOME_DIRECTORY_PARENTS
        .iter()
        .any(|known| Path::new(known) == root);
    let parent_is_a_home_parent = root.parent().is_some_and(|parent| {
        HOME_DIRECTORY_PARENTS
            .iter()
            .any(|known| Path::new(known) == parent)
    });
    is_a_home_parent
        || parent_is_a_home_parent
        || HOME_DIRECTORY_ROOTS
            .iter()
            .any(|known| Path::new(known) == root)
}

/// The policy for one grant root. `requested` is the path as the caller gave it
/// and `canonical` is the same root after resolution. The canonical path is
/// what the protected set contains, but the home-shape test also runs on the
/// requested path: on Fedora Silverblue `/home` is itself a symlink to
/// `/var/home`, so `/home/alice` canonicalizes to `/var/home/alice` and the
/// lexical parents would miss it precisely on the host that needs the guard.
/// Testing the requested path covers any symlinked home parent instead of
/// hard-coding one distro's target (`/var/home`), which would only move the gap
/// to the next distribution.
fn canonical_grant_refusal(
    requested: &Path,
    canonical: &Path,
    protected: &[PathBuf],
    home_is_unresolved: bool,
) -> Option<LaunchSpecError> {
    let requested = trim_trailing_separators(requested);
    let protected = protected
        .iter()
        .any(|refused| refused == canonical || refused.as_path() == requested);
    let unresolved_home = home_is_unresolved
        && (names_a_home_directory(&requested) || names_a_home_directory(canonical));
    (protected || unresolved_home).then_some(LaunchSpecError::Grant)
}

fn has_traversal(path: &Path) -> bool {
    path.components()
        .any(|component| matches!(component, Component::CurDir | Component::ParentDir))
}

fn is_filesystem_root(path: &Path) -> bool {
    path.parent().is_none()
}

/// A symlink or another reparse point can redirect a grant or an executable
/// after validation, so neither is accepted as a root or as the executable.
fn is_link_like(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        metadata.file_type().is_symlink()
            || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

/// A hard link is a second name for the same file, not a link object the
/// metadata check above can see, so it needs the link count instead. The count
/// is the same fact on every host; an unreadable count cannot certify a single
/// link and is refused with it.
fn has_multiple_hard_links(_path: &Path, _metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        // `std::os::windows::fs::MetadataExt::number_of_links` is still
        // unstable (rust-lang/rust#63010), so the count comes from the same
        // handle query the runtime storage gate uses.
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        };
        let opened = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(_path);
        let Ok(file) = opened else {
            return true;
        };
        let mut information = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the live file handle and the initialized writable structure
        // outlive the call.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut information) } == 0 {
            return true;
        }
        information.nNumberOfLinks != 1
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::MetadataExt;
        _metadata.nlink() != 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> tempfile::TempDir {
        // A host temp path can enter through an alias, such as `/var` on macOS.
        let parent = env::temp_dir().canonicalize().unwrap();
        let root = tempfile::tempdir_in(parent).unwrap();
        fs::create_dir_all(root.path().join("runtime").join("bin")).unwrap();
        fs::create_dir_all(root.path().join("instance").join("game")).unwrap();
        fs::write(
            root.path().join("runtime").join("bin").join("java.exe"),
            b"fixture",
        )
        .unwrap();
        root
    }

    /// `fixture` canonicalizes its parent, which makes every Windows path
    /// verbatim (`\\?\`). Win32 does not strip a trailing dot or space from a
    /// verbatim path, so canonicalization would not rewrite the name. This
    /// fixture keeps a non-verbatim root so the recheck sees the rewritten name.
    #[cfg(windows)]
    fn unverbatim_fixture() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("runtime").join("bin")).unwrap();
        fs::create_dir_all(root.path().join("instance").join("game")).unwrap();
        root
    }

    fn executable(root: &Path) -> PathBuf {
        root.join("runtime").join("bin").join("java.exe")
    }

    fn working_directory(root: &Path) -> PathBuf {
        root.join("instance").join("game")
    }

    fn environment(root: &Path) -> LaunchEnvironment {
        let path = env::join_paths([
            root.join("runtime").join("bin"),
            root.join("windows").join("System32"),
        ])
        .unwrap();
        LaunchEnvironment::new(vec![
            (
                OsString::from("SystemRoot"),
                root.join("windows").into_os_string(),
            ),
            (OsString::from("PATH"), path),
            (OsString::from("NUMBER_OF_PROCESSORS"), OsString::from("4")),
        ])
        .unwrap()
    }

    fn grants(root: &Path) -> LaunchGrants {
        LaunchGrants::new([root.join("runtime")], [working_directory(root)]).unwrap()
    }

    fn spec(root: &Path) -> LaunchSpec {
        LaunchSpec::new(
            executable(root),
            vec![
                LaunchArg::new("-Xmx1G").unwrap(),
                LaunchArg::new("net.minecraft.client.main.Main").unwrap(),
                LaunchArg::new("a & calc.exe").unwrap(),
            ],
            working_directory(root),
            environment(root),
            grants(root),
        )
        .unwrap()
    }

    #[test]
    fn a_valid_spec_preserves_tokens_and_builds_a_shell_free_command() {
        let root = fixture();
        let spec = spec(root.path());
        assert_eq!(spec.argv().len(), 3);
        assert_eq!(
            spec.argv()[2].as_os_str(),
            OsStr::new("a & calc.exe"),
            "a token with a shell metacharacter must stay one token"
        );

        let executable = spec.executable().to_path_buf();
        let working_directory = spec.working_directory().to_path_buf();
        let environment_keys: Vec<&'static str> = spec.environment().keys().collect();

        let command = spec.into_command();
        assert_eq!(command.get_program(), executable.as_os_str());
        assert_eq!(
            command.get_current_dir(),
            Some(working_directory.as_path()),
            "the child starts in the validated working directory"
        );
        let args: Vec<&OsStr> = command.get_args().collect();
        assert_eq!(args.len(), 3);
        assert_eq!(args[0], OsStr::new("-Xmx1G"));
        assert_eq!(args[1], OsStr::new("net.minecraft.client.main.Main"));
        assert_eq!(args[2], OsStr::new("a & calc.exe"));

        let entries: Vec<_> = command.get_envs().collect();
        assert_eq!(entries.len(), environment_keys.len());
        for (key, value) in entries {
            let key = key.to_str().unwrap();
            assert!(
                environment_keys
                    .iter()
                    .any(|allowed| allowed.eq_ignore_ascii_case(key)),
                "the command sets only allowlisted keys"
            );
            assert!(value.is_some());
        }
        assert!(command.get_envs().all(|(key, _)| !key
            .to_string_lossy()
            .eq_ignore_ascii_case("JAVA_TOOL_OPTIONS")));
    }

    #[test]
    fn spaces_quotes_percent_and_non_ascii_survive_as_one_token() {
        for token in [
            "-Dname=two words",
            "-Dvalue=\"quoted\"",
            "-Dliteral=%PATH%",
            "-Dunicode=\u{00e9}\u{4e16}",
        ] {
            let arg = LaunchArg::new(token).unwrap();
            assert_eq!(arg.as_os_str(), OsStr::new(token));
        }
    }

    #[test]
    fn the_debug_view_never_reveals_tokens_values_or_paths() {
        let root = fixture();
        let secret = "s3cret-token-value";
        let spec = LaunchSpec::new(
            executable(root.path()),
            vec![
                LaunchArg::new("--accessToken").unwrap(),
                LaunchArg::new(secret).unwrap(),
            ],
            working_directory(root.path()),
            environment(root.path()),
            grants(root.path()),
        )
        .unwrap();

        let debug = format!("{spec:?}");
        assert!(!debug.contains(secret));
        assert!(!debug.contains("java.exe"));
        let root_text = root.path().to_string_lossy().into_owned();
        assert!(!debug.contains(&root_text));
        assert!(!format!("{:?}", spec.argv()[1]).contains(secret));
    }

    #[test]
    fn a_secret_token_is_classified_and_redacted() {
        let secret = "s3cret-slot-material";
        let argument = LaunchArg::secret(secret).unwrap();
        assert_eq!(argument.class(), TokenClass::Secret);
        assert_eq!(argument.as_os_str(), OsStr::new(secret));
        let debug = format!("{argument:?}");
        assert!(!debug.contains(secret));
        assert!(debug.contains("Secret"));

        let plain = LaunchArg::new("--accessToken").unwrap();
        assert_eq!(plain.class(), TokenClass::Plain);
        assert!(format!("{plain:?}").contains("Plain"));
        let path = LaunchArg::path("/runtime/bin").unwrap();
        assert_eq!(path.class(), TokenClass::Path);
        assert!(format!("{path:?}").contains("Path"));
    }

    #[test]
    fn error_codes_match_the_earlier_draft_mapping() {
        assert_eq!(LaunchSpecError::Token.code(), "PREPARED-TOKEN-UNRESOLVED");
        assert_eq!(
            LaunchSpecError::Executable.code(),
            "PREPARED-EXECUTABLE-UNSAFE"
        );
        assert_eq!(
            LaunchSpecError::ShellLauncher.code(),
            "PREPARED-EXECUTABLE-SHELL"
        );
        assert_eq!(
            LaunchSpecError::UnexpectedExecutableExtension.code(),
            "PREPARED-EXECUTABLE-EXTENSION"
        );
        assert_eq!(
            LaunchSpecError::WorkingDirectory.code(),
            "PREPARED-WORKDIR-UNSAFE"
        );
        assert_eq!(LaunchSpecError::Environment.code(), "PREPARED-ENV-REJECTED");
        assert_eq!(LaunchSpecError::Grant.code(), "PREPARED-GRANT-REJECTED");
        assert_eq!(LaunchSpecError::NestedGrant.code(), "PREPARED-GRANT-NESTED");
        assert_eq!(
            LaunchSpecError::Token.to_string(),
            "The launch is incomplete."
        );
    }

    #[test]
    fn empty_argument_vectors_are_refused() {
        let root = fixture();
        assert_eq!(
            LaunchSpec::new(
                executable(root.path()),
                Vec::new(),
                working_directory(root.path()),
                environment(root.path()),
                grants(root.path()),
            )
            .unwrap_err(),
            LaunchSpecError::Token
        );
    }

    #[test]
    fn empty_and_control_bearing_tokens_are_refused() {
        assert_eq!(LaunchArg::new("").unwrap_err(), LaunchSpecError::Token);
        assert_eq!(LaunchArg::new("a\0b").unwrap_err(), LaunchSpecError::Token);
        assert_eq!(
            LaunchArg::new("line\nbreak").unwrap_err(),
            LaunchSpecError::Token
        );
        assert_eq!(
            LaunchArg::new("bell\u{7}").unwrap_err(),
            LaunchSpecError::Token
        );
    }

    #[test]
    fn empty_identity_argument_values_are_refused() {
        let root = fixture();
        let build = |argv: Vec<LaunchArg>| {
            LaunchSpec::new(
                executable(root.path()),
                argv,
                working_directory(root.path()),
                environment(root.path()),
                grants(root.path()),
            )
        };

        for argv in [
            vec![
                LaunchArg::new("--clientId").unwrap(),
                LaunchArg {
                    value: OsString::new(),
                    class: TokenClass::Plain,
                },
            ],
            vec![
                LaunchArg::new("--xuid").unwrap(),
                LaunchArg {
                    value: OsString::new(),
                    class: TokenClass::Plain,
                },
            ],
            vec![LaunchArg::new("--clientId=").unwrap()],
            vec![LaunchArg::new("--xuid=").unwrap()],
            // A flag with no following token is the same empty identity.
            vec![LaunchArg::new("--clientId").unwrap()],
        ] {
            assert_eq!(
                build(argv).unwrap_err(),
                LaunchSpecError::Token,
                "an empty identity value must be refused"
            );
        }

        for argv in [
            vec![LaunchArg::new("--clientId=abc").unwrap()],
            vec![
                LaunchArg::new("--xuid").unwrap(),
                LaunchArg::new("2535400000000000").unwrap(),
            ],
            // A token that merely starts with the option name is not it.
            vec![LaunchArg::new("--clientIdx=").unwrap()],
        ] {
            assert!(
                build(argv).is_ok(),
                "a non-empty and an unrelated argument must be admitted"
            );
        }
    }

    #[test]
    fn relative_missing_and_traversing_executables_are_refused() {
        let root = fixture();
        let build = |path: PathBuf| {
            LaunchSpec::new(
                path,
                vec![LaunchArg::new("-version").unwrap()],
                working_directory(root.path()),
                environment(root.path()),
                grants(root.path()),
            )
            .unwrap_err()
        };
        assert_eq!(
            build(PathBuf::from("runtime/bin/java.exe")),
            LaunchSpecError::Executable
        );
        assert_eq!(
            build(root.path().join("runtime").join("missing.exe")),
            LaunchSpecError::Executable
        );
        assert_eq!(
            build(root.path().join("runtime")),
            LaunchSpecError::Executable
        );
        // Build the traversal from text: `PathBuf::push("..")` normalizes a
        // verbatim Windows path in memory, which would hide the `..` entirely.
        let traversal = PathBuf::from(format!(
            "{}{sep}runtime{sep}..{sep}runtime{sep}bin{sep}java.exe",
            root.path().display(),
            sep = std::path::MAIN_SEPARATOR
        ));
        assert_eq!(build(traversal), LaunchSpecError::Executable);
    }

    #[test]
    fn windows_shell_launcher_extensions_are_refused() {
        for path in [
            Path::new("java.cmd"),
            Path::new("java.CMD"),
            Path::new("java.bat"),
            Path::new("java.BAT"),
            Path::new("java.ps1"),
            Path::new("java.com"),
        ] {
            assert!(
                windows_shell_launcher_extension(path),
                "{} must be treated as a shell launcher",
                path.display()
            );
        }
        for path in [
            Path::new("java.exe"),
            Path::new("java.EXE"),
            Path::new("java"),
            Path::new("java.exe.bak"),
        ] {
            assert!(
                !windows_shell_launcher_extension(path),
                "{} must not be treated as a shell launcher",
                path.display()
            );
        }
    }

    #[test]
    fn unexpected_executable_extensions_are_detected() {
        assert!(unexpected_executable_extension(Path::new("java")));
        assert!(unexpected_executable_extension(Path::new("java.bak")));
        assert!(!unexpected_executable_extension(Path::new("java.exe")));
        assert!(!unexpected_executable_extension(Path::new("java.EXE")));
    }

    #[cfg(windows)]
    #[test]
    fn windows_refuses_shell_and_unexpected_launchers() {
        let root = fixture();
        let bin = root.path().join("runtime").join("bin");
        let build = |name: &str| {
            LaunchSpec::new(
                bin.join(name),
                vec![LaunchArg::new("-version").unwrap()],
                working_directory(root.path()),
                environment(root.path()),
                grants(root.path()),
            )
            .unwrap_err()
        };

        fs::write(bin.join("java.cmd"), b"fixture").unwrap();
        assert_eq!(build("java.cmd"), LaunchSpecError::ShellLauncher);
        fs::write(bin.join("java.bat"), b"fixture").unwrap();
        assert_eq!(build("java.bat"), LaunchSpecError::ShellLauncher);
        fs::write(bin.join("java.ps1"), b"fixture").unwrap();
        assert_eq!(build("java.ps1"), LaunchSpecError::ShellLauncher);
        fs::write(bin.join("java.com"), b"fixture").unwrap();
        assert_eq!(build("java.com"), LaunchSpecError::ShellLauncher);

        fs::write(bin.join("java"), b"fixture").unwrap();
        assert_eq!(
            build("java"),
            LaunchSpecError::UnexpectedExecutableExtension
        );

        assert!(LaunchSpec::new(
            bin.join("java.exe"),
            vec![LaunchArg::new("-version").unwrap()],
            working_directory(root.path()),
            environment(root.path()),
            grants(root.path()),
        )
        .is_ok());
    }

    /// Win32 drops a trailing dot or space from the final component, so
    /// `java.bat.` and `java.bat ` both resolve to the batch file. The
    /// canonicalized path must be rechecked or those names slip past the
    /// pre-canonicalize test.
    #[cfg(windows)]
    #[test]
    fn windows_refuses_canonicalized_shell_and_unexpected_launchers() {
        let root = unverbatim_fixture();
        let bin = root.path().join("runtime").join("bin");
        let build = |name: &str| {
            LaunchSpec::new(
                bin.join(name),
                vec![LaunchArg::new("-version").unwrap()],
                working_directory(root.path()),
                environment(root.path()),
                grants(root.path()),
            )
            .unwrap_err()
        };

        fs::write(bin.join("java.bat."), b"fixture").unwrap();
        assert_eq!(build("java.bat."), LaunchSpecError::ShellLauncher);
        fs::write(bin.join("java.bat "), b"fixture").unwrap();
        assert_eq!(build("java.bat "), LaunchSpecError::ShellLauncher);
        fs::write(bin.join("java."), b"fixture").unwrap();
        assert_eq!(
            build("java."),
            LaunchSpecError::UnexpectedExecutableExtension
        );
    }

    #[test]
    fn hard_linked_executables_are_refused() {
        let root = fixture();
        let linked = root
            .path()
            .join("runtime")
            .join("bin")
            .join("java-linked.exe");
        fs::hard_link(executable(root.path()), &linked).unwrap();
        let build = |path: PathBuf| {
            LaunchSpec::new(
                path,
                vec![LaunchArg::new("-version").unwrap()],
                working_directory(root.path()),
                environment(root.path()),
                grants(root.path()),
            )
            .unwrap_err()
        };
        assert_eq!(build(linked), LaunchSpecError::Executable);
        assert_eq!(
            build(executable(root.path())),
            LaunchSpecError::Executable,
            "the original name now shares the file and is refused too"
        );
    }

    #[test]
    fn an_executable_outside_the_read_grants_is_refused() {
        let root = fixture();
        fs::create_dir_all(root.path().join("other")).unwrap();
        let other = LaunchGrants::new(
            [root.path().join("other")],
            [working_directory(root.path())],
        )
        .unwrap();
        assert_eq!(
            LaunchSpec::new(
                executable(root.path()),
                vec![LaunchArg::new("-version").unwrap()],
                working_directory(root.path()),
                environment(root.path()),
                other,
            )
            .unwrap_err(),
            LaunchSpecError::Executable
        );
    }

    #[test]
    fn working_directory_rules_are_enforced() {
        let root = fixture();
        let build = |path: PathBuf| {
            LaunchSpec::new(
                executable(root.path()),
                vec![LaunchArg::new("-version").unwrap()],
                path,
                environment(root.path()),
                grants(root.path()),
            )
            .unwrap_err()
        };
        assert_eq!(
            build(PathBuf::from("instance/game")),
            LaunchSpecError::WorkingDirectory
        );
        assert_eq!(
            build(root.path().join("instance")),
            LaunchSpecError::WorkingDirectory
        );
        assert_eq!(
            build(executable(root.path())),
            LaunchSpecError::WorkingDirectory
        );

        // A directory outside every write grant cannot host the child.
        fs::create_dir_all(root.path().join("scratch")).unwrap();
        let narrow =
            LaunchGrants::new([root.path().join("runtime")], [root.path().join("scratch")])
                .unwrap();
        assert_eq!(
            LaunchSpec::new(
                executable(root.path()),
                vec![LaunchArg::new("-version").unwrap()],
                working_directory(root.path()),
                environment(root.path()),
                narrow,
            )
            .unwrap_err(),
            LaunchSpecError::WorkingDirectory
        );
    }

    #[test]
    fn the_instance_root_cannot_be_a_grant() {
        let root = fixture();
        let instance_root = root.path().join("instance");
        // The write grant is the instance root itself, not merely a parent of
        // the working directory; the seam must refuse it without needing the
        // instance UUID.
        let grants =
            LaunchGrants::new([root.path().join("runtime")], [instance_root.clone()]).unwrap();
        assert_eq!(
            LaunchSpec::new(
                executable(root.path()),
                vec![LaunchArg::new("-version").unwrap()],
                working_directory(root.path()),
                environment(root.path()),
                grants,
            )
            .unwrap_err(),
            LaunchSpecError::Grant,
            "a grant equal to the working directory's parent is the instance root"
        );
    }

    #[test]
    fn secret_proxy_loader_and_internal_environment_keys_are_refused() {
        for key in [
            "AWS_SECRET_ACCESS_KEY",
            "JAVA_TOOL_OPTIONS",
            "java_tool_options",
            "_JAVA_OPTIONS",
            "JDK_JAVA_OPTIONS",
            "CLASSPATH",
            "MODULE_PATH",
            "LD_PRELOAD",
            "LD_LIBRARY_PATH",
            "DYLD_INSERT_LIBRARIES",
            "HTTP_PROXY",
            "http_proxy",
            "HTTPS_PROXY",
            "NO_PROXY",
            "ALL_PROXY",
            "CARBON_SESSION_TOKEN",
            "MALLOC_CONF",
        ] {
            assert_eq!(
                LaunchEnvironment::new([(key, "value")]).unwrap_err(),
                LaunchSpecError::Environment,
                "{key} must not reach a child"
            );
        }
    }

    #[test]
    fn environment_keys_are_unique_without_regard_to_case() {
        // A non-path value keeps this test meaningful even when `TMPDIR` makes
        // `env::temp_dir()` relative and therefore unusable for `SystemRoot`.
        assert_eq!(
            LaunchEnvironment::new([("NUMBER_OF_PROCESSORS", "1"), ("number_of_processors", "2"),])
                .unwrap_err(),
            LaunchSpecError::Environment
        );
    }

    #[test]
    fn environment_keys_are_matched_without_regard_to_case() {
        // `SystemRoot` must be absolute, but `env::temp_dir()` can be relative
        // when `TMPDIR` is relative. Canonicalize it when possible; otherwise
        // skip rather than assert against a host-dependent value.
        let Some(temp) = env::temp_dir().canonicalize().ok() else {
            return;
        };
        let environment = LaunchEnvironment::new([("systemroot", temp)]).unwrap();
        assert!(environment.get("SYSTEMROOT").is_some());
        assert_eq!(environment.keys().collect::<Vec<_>>(), vec!["SystemRoot"]);
    }

    #[test]
    fn environment_values_must_be_non_empty_and_control_free() {
        assert_eq!(
            LaunchEnvironment::new([("TEMP", "")]).unwrap_err(),
            LaunchSpecError::Environment
        );
        assert_eq!(
            LaunchEnvironment::new([("TEMP", "a\0b")]).unwrap_err(),
            LaunchSpecError::Environment
        );
        assert_eq!(
            LaunchEnvironment::new([("NUMBER_OF_PROCESSORS", "4\n")]).unwrap_err(),
            LaunchSpecError::Environment
        );
    }

    #[test]
    fn host_path_values_must_be_absolute() {
        assert_eq!(
            LaunchEnvironment::new([("JAVA_HOME", "relative/java")]).unwrap_err(),
            LaunchSpecError::Environment
        );
        // `SystemDrive` is the one allowlisted path-like key whose normal value
        // (`C:`) is not absolute, so it is not held to this rule.
        assert!(LaunchEnvironment::new([("SystemDrive", "C:")]).is_ok());
    }

    #[test]
    fn path_values_reject_relative_empty_and_root_entries() {
        let root = fixture();
        assert_eq!(
            LaunchEnvironment::new([("PATH", "relative/bin")]).unwrap_err(),
            LaunchSpecError::Environment
        );

        let separator = if cfg!(windows) { ';' } else { ':' };
        let empty_entry = format!("{}{separator}", root.path().display());
        assert_eq!(
            LaunchEnvironment::new([("PATH", empty_entry)]).unwrap_err(),
            LaunchSpecError::Environment
        );

        assert_eq!(
            LaunchEnvironment::new([("PATH", filesystem_root())]).unwrap_err(),
            LaunchSpecError::Environment
        );

        let traversal = format!(
            "{}{sep}..",
            root.path().display(),
            sep = std::path::MAIN_SEPARATOR
        );
        assert_eq!(
            LaunchEnvironment::new([("PATH", traversal)]).unwrap_err(),
            LaunchSpecError::Environment
        );

        let accepted = env::join_paths([root.path().join("runtime").join("bin")]).unwrap();
        assert!(LaunchEnvironment::new([("PATH", accepted)]).is_ok());
    }

    #[test]
    fn grant_roots_must_be_absolute_existing_directories() {
        let root = fixture();
        assert_eq!(
            LaunchGrants::new([PathBuf::from("runtime")], [working_directory(root.path())])
                .unwrap_err(),
            LaunchSpecError::Grant
        );
        assert_eq!(
            LaunchGrants::new(
                [root.path().join("missing")],
                [working_directory(root.path())]
            )
            .unwrap_err(),
            LaunchSpecError::Grant
        );
        assert_eq!(
            LaunchGrants::new([executable(root.path())], [working_directory(root.path())])
                .unwrap_err(),
            LaunchSpecError::Grant
        );
        assert_eq!(
            LaunchGrants::new(Vec::new(), [working_directory(root.path())]).unwrap_err(),
            LaunchSpecError::Grant
        );
    }

    #[test]
    fn grants_cannot_duplicate_or_overlap() {
        let root = fixture();
        let runtime = root.path().join("runtime");
        assert_eq!(
            LaunchGrants::new(
                [runtime.clone(), runtime.clone()],
                [working_directory(root.path())]
            )
            .unwrap_err(),
            LaunchSpecError::Grant
        );
        assert_eq!(
            LaunchGrants::new(
                [root.path().to_path_buf()],
                [working_directory(root.path())]
            )
            .unwrap_err(),
            LaunchSpecError::Grant,
            "a grant that contains the write root is a recursive grant"
        );
        assert_eq!(
            LaunchGrants::new([runtime.clone()], [runtime]).unwrap_err(),
            LaunchSpecError::Grant
        );
    }

    #[test]
    fn grants_cannot_nest_on_the_same_side() {
        let root = fixture();
        let runtime = root.path().join("runtime");
        let bin = runtime.join("bin");

        assert_eq!(
            LaunchGrants::new(
                [runtime.clone(), bin.clone()],
                [working_directory(root.path())]
            )
            .unwrap_err(),
            LaunchSpecError::NestedGrant
        );
        assert_eq!(
            LaunchGrants::new(
                [bin.clone(), runtime.clone()],
                [working_directory(root.path())]
            )
            .unwrap_err(),
            LaunchSpecError::NestedGrant
        );

        let game = working_directory(root.path());
        let scratch = game.join("scratch");
        fs::create_dir_all(&scratch).unwrap();
        assert_eq!(
            LaunchGrants::new([runtime.clone()], [game.clone(), scratch.clone()]).unwrap_err(),
            LaunchSpecError::NestedGrant
        );
        assert_eq!(
            LaunchGrants::new([runtime.clone()], [scratch, game]).unwrap_err(),
            LaunchSpecError::NestedGrant
        );

        // Cross-side equality and nesting keep the general grant refusal.
        assert_eq!(
            LaunchGrants::new([runtime.clone()], [bin]).unwrap_err(),
            LaunchSpecError::Grant
        );
        assert_eq!(
            LaunchGrants::new([runtime.clone()], [runtime]).unwrap_err(),
            LaunchSpecError::Grant
        );
    }

    #[test]
    fn the_user_home_and_app_config_directories_cannot_be_grants() {
        for key in [
            "USERPROFILE",
            "HOME",
            "APPDATA",
            "LOCALAPPDATA",
            "XDG_CONFIG_HOME",
        ] {
            let Some(value) = env::var_os(key) else {
                continue;
            };
            let Ok(root) = fs::canonicalize(value) else {
                continue;
            };
            assert_eq!(
                canonical_grant_roots(
                    [root],
                    &protected_grant_roots(),
                    account_home_is_unresolved()
                ),
                Err(LaunchSpecError::Grant),
                "{key} must not be a grant root"
            );
        }
    }

    #[test]
    fn a_home_directory_cannot_be_a_grant_when_home_is_unknown() {
        let home = Path::new("/home/someone");
        assert!(names_a_home_directory(home));
        assert!(names_a_home_directory(Path::new("/root")));
        assert!(names_a_home_directory(Path::new("/Users/someone")));
        // The parent itself reaches every account home below it, so it is a
        // home directory by convention too.
        assert!(names_a_home_directory(Path::new("/home")));
        assert!(names_a_home_directory(Path::new("/Users")));
        assert!(!names_a_home_directory(Path::new("/home/someone/game")));
        assert!(!names_a_home_directory(Path::new(r"C:\Users\someone")));

        assert_eq!(
            canonical_grant_refusal(home, home, &[], true),
            Some(LaunchSpecError::Grant),
            "a home-shaped root must be refused when HOME is unset"
        );
        assert_eq!(
            canonical_grant_refusal(home, home, &[], false),
            None,
            "a resolved host does not refuse a home-shaped path by shape alone"
        );
        assert_eq!(
            canonical_grant_refusal(home, home, &[home.to_path_buf()], false),
            Some(LaunchSpecError::Grant),
            "the resolved home is still refused through the protected set"
        );
        assert_eq!(
            canonical_grant_refusal(
                Path::new("/home/someone/game"),
                Path::new("/home/someone/game"),
                &[],
                true
            ),
            None,
            "a grant below the home directory is not the home itself"
        );
        assert_eq!(
            canonical_grant_refusal(Path::new("/home"), Path::new("/home"), &[], true),
            Some(LaunchSpecError::Grant),
            "the unresolved home parent is refused as well"
        );
    }

    #[test]
    fn a_symlinked_home_parent_is_still_refused_lexically() {
        // Fedora Silverblue and Kinoite: /home -> /var/home.
        let requested = Path::new("/home/alice");
        let canonical = Path::new("/var/home/alice");
        assert!(
            names_a_home_directory(canonical),
            "the resolved spelling is a conventional home child as well"
        );
        assert_eq!(
            canonical_grant_refusal(requested, canonical, &[], true),
            Some(LaunchSpecError::Grant),
            "the requested path names the home even when its parent is a symlink"
        );
    }

    #[test]
    fn the_resolved_var_home_spelling_is_refused_without_home() {
        // A planner may hand over the already-resolved spelling instead of the
        // symlinked one; both the child and the parent must still refuse.
        let child = Path::new("/var/home/alice");
        let parent = Path::new("/var/home");
        assert!(names_a_home_directory(child));
        assert!(names_a_home_directory(parent));
        assert_eq!(
            canonical_grant_refusal(child, child, &[], true),
            Some(LaunchSpecError::Grant),
            "a resolved home child is refused when HOME is unset"
        );
        assert_eq!(
            canonical_grant_refusal(parent, parent, &[], true),
            Some(LaunchSpecError::Grant),
            "the resolved home parent is refused when HOME is unset"
        );
        assert_eq!(
            canonical_grant_refusal(child, child, &[], false),
            None,
            "a resolved host does not refuse by shape alone"
        );
    }

    #[test]
    fn an_empty_home_value_counts_as_unresolved() {
        assert!(home_is_unresolved(None, None));
        assert!(home_is_unresolved(None, Some(OsStr::new(""))));
        assert!(!home_is_unresolved(None, Some(OsStr::new("/home/someone"))));
        #[cfg(windows)]
        {
            assert!(home_is_unresolved(Some(OsStr::new("")), None));
            assert!(home_is_unresolved(
                Some(OsStr::new("")),
                Some(OsStr::new(""))
            ));
            assert!(!home_is_unresolved(
                Some(OsStr::new(r"C:\Users\someone")),
                Some(OsStr::new(""))
            ));
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_unresolved_home_refuses_a_home_parent_as_a_grant_end_to_end() {
        let parent = HOME_DIRECTORY_PARENTS
            .iter()
            .map(PathBuf::from)
            .find(|candidate| {
                fs::symlink_metadata(candidate)
                    .map(|metadata| metadata.is_dir() && !is_link_like(&metadata))
                    .unwrap_or(false)
            });

        let Some(parent) = parent else {
            // No conventional home parent on this host; the shape rule is
            // still covered by the unit tests above.
            return;
        };

        let write = fs::canonicalize("/tmp").expect("a unix host has a temporary directory");
        assert_eq!(
            LaunchGrants::with_host_policy([parent.clone()], [write.clone()], &[], true)
                .unwrap_err(),
            LaunchSpecError::Grant,
            "the unresolved flag must reach the Grant refusal end to end"
        );
        LaunchGrants::with_host_policy([parent], [write], &[], false)
            .expect("a resolved host admits the same parent");
    }

    #[test]
    fn the_filesystem_root_cannot_be_a_grant_or_working_directory() {
        let root = fixture();
        assert_eq!(
            LaunchGrants::new([filesystem_root()], [working_directory(root.path())]).unwrap_err(),
            LaunchSpecError::Grant
        );
        assert_eq!(
            LaunchSpec::new(
                executable(root.path()),
                vec![LaunchArg::new("-version").unwrap()],
                filesystem_root(),
                environment(root.path()),
                grants(root.path()),
            )
            .unwrap_err(),
            LaunchSpecError::WorkingDirectory
        );
    }

    #[cfg(unix)]
    #[test]
    fn linked_grants_and_executables_are_refused() {
        use std::os::unix::fs::symlink;

        let root = fixture();
        let alias = root.path().join("runtime-alias");
        symlink(root.path().join("runtime"), &alias).unwrap();
        assert_eq!(
            LaunchGrants::new([alias.clone()], [working_directory(root.path())]).unwrap_err(),
            LaunchSpecError::Grant
        );
        // A trailing separator must not make the metadata check follow the link
        // to its target before the link itself is refused.
        let alias_with_separator =
            PathBuf::from(format!("{}{}", alias.display(), std::path::MAIN_SEPARATOR));
        assert_eq!(
            LaunchGrants::new([alias_with_separator], [working_directory(root.path())])
                .unwrap_err(),
            LaunchSpecError::Grant
        );

        let java_alias = root.path().join("runtime").join("bin").join("java-alias");
        symlink(executable(root.path()), &java_alias).unwrap();
        assert_eq!(
            LaunchSpec::new(
                java_alias,
                vec![LaunchArg::new("-version").unwrap()],
                working_directory(root.path()),
                environment(root.path()),
                grants(root.path()),
            )
            .unwrap_err(),
            LaunchSpecError::Executable
        );
    }

    #[cfg(windows)]
    fn filesystem_root() -> PathBuf {
        let drive = env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned());
        PathBuf::from(format!("{drive}\\"))
    }

    #[cfg(not(windows))]
    fn filesystem_root() -> PathBuf {
        PathBuf::from("/")
    }
}
