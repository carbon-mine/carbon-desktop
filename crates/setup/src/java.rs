//! Inspect JDK/JRE metadata without executing a local or downloaded program.
use carbon_profiles::JavaChoice;
use serde::Serialize;
use std::{
    collections::HashSet,
    env, fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Serialize, Debug)]
pub struct RuntimeReport {
    pub state: &'static str,
    pub version: Option<String>,
    pub major: Option<u16>,
    pub architecture: Option<String>,
    pub source: Option<&'static str>,
}

impl RuntimeReport {
    pub(crate) fn missing(source: Option<&'static str>) -> Self {
        Self {
            state: "missing",
            version: None,
            major: None,
            architecture: None,
            source,
        }
    }
}

fn ordinary(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}

fn ordinary_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| ordinary(&meta) && meta.is_dir())
}

fn ordinary_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| ordinary(&meta) && meta.is_file())
}

fn field<'a>(release: &'a str, key: &str) -> Option<&'a str> {
    release
        .lines()
        .filter_map(|line| line.split_once('='))
        .find(|(name, _)| *name == key)
        .map(|(_, v)| v.trim().trim_matches('"'))
}

pub fn inspect_home(home: &Path, required: u16, source: &'static str) -> Option<RuntimeReport> {
    inspect_home_checked(home, required, source).ok()
}

/// Inspect a user-selected home without following links, special files or reparse points.
/// The static reason never contains a local path.
pub(crate) fn inspect_selected(home: &Path, required: u16) -> Result<RuntimeReport, &'static str> {
    inspect_home_checked(home, required, "Selected Java folder")
}

fn inspect_home_checked(
    home: &Path,
    required: u16,
    source: &'static str,
) -> Result<RuntimeReport, &'static str> {
    if !home.is_absolute() {
        return Err("The Java home is not an absolute path.");
    }
    if !ordinary_directory(home) {
        return Err("The Java home is missing, linked, special or unreadable.");
    }
    if !ordinary_directory(&home.join("bin")) {
        return Err("The Java home has no ordinary bin directory.");
    }
    let executable = if cfg!(windows) { "java.exe" } else { "java" };
    if !ordinary_file(&home.join("bin").join(executable)) {
        return Err("The Java home has no ordinary java executable.");
    }
    let release = home.join("release");
    let meta = fs::symlink_metadata(&release)
        .map_err(|_| "The Java home has no ordinary release metadata.")?;
    if !ordinary(&meta) || !meta.is_file() {
        return Err("The Java home release metadata is linked or special.");
    }
    if meta.len() > 65536 {
        return Err("The Java home release metadata is too large.");
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options
        .open(release)
        .map_err(|_| "The Java home release metadata could not be read.")?;
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err("The Java home release metadata could not be read.");
    }
    let mut text = String::new();
    file.take(65537)
        .read_to_string(&mut text)
        .map_err(|_| "The Java home release metadata could not be read.")?;
    if text.len() > 65536 {
        return Err("The Java home release metadata is too large.");
    }
    let version = field(&text, "JAVA_VERSION")
        .ok_or("The Java home release metadata has no supported JAVA_VERSION.")?;
    if version.len() > 64
        || !version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+-_".contains(&b))
    {
        return Err("The Java home declares an unsupported Java version.");
    }
    let major: u16 = version
        .strip_prefix("1.")
        .unwrap_or(version)
        .split(['.', '-', '+', '_'])
        .next()
        .and_then(|major| major.parse().ok())
        .ok_or("The Java home declares an unsupported Java version.")?;
    let architecture = field(&text, "OS_ARCH")
        .filter(|arch| {
            arch.len() <= 32
                && arch
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        })
        .map(str::to_owned);
    let arch_ok = match (env::consts::ARCH, architecture.as_deref()) {
        ("x86_64", Some("amd64" | "x86_64")) | ("aarch64", Some("aarch64" | "arm64")) => true,
        (native, Some(declared)) => native == declared,
        _ => false,
    };
    let os_ok = field(&text, "OS_NAME").is_some_and(|os| os.eq_ignore_ascii_case(env::consts::OS));
    Ok(RuntimeReport {
        state: if major == required && arch_ok && os_ok {
            "compatible"
        } else {
            "incompatible"
        },
        version: Some(version.to_owned()),
        major: Some(major),
        architecture,
        source: Some(source),
    })
}

pub fn inspect(
    required: u16,
    choice: Option<&JavaChoice>,
    managed_home: Option<&Path>,
) -> RuntimeReport {
    if let Some(JavaChoice::Directory(home)) = choice {
        return inspect_home(home, required, "Selected Java folder")
            .unwrap_or_else(|| RuntimeReport::missing(Some("Selected Java folder")));
    }
    if let Some(home) = managed_home {
        if let Some(report) = inspect_home(home, required, "Carbon-managed Temurin") {
            return report;
        }
    }
    if matches!(choice, Some(JavaChoice::Managed)) {
        return RuntimeReport::missing(Some("Carbon-managed Temurin"));
    }
    let mut candidates: Vec<(PathBuf, &'static str)> = Vec::new();
    if let Some(home) = env::var_os("JAVA_HOME") {
        candidates.push((home.into(), "JAVA_HOME"));
    }
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    if let Some(path) = env::var_os("PATH") {
        for dir in env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .take(256)
        {
            if let Ok(binary) = dir.join(exe).canonicalize() {
                if let Some(home) = binary.parent().and_then(Path::parent) {
                    candidates.push((home.to_owned(), "System path"));
                }
            }
        }
    }
    let mut seen = HashSet::new();
    let mut fallback = RuntimeReport::missing(None);
    for (home, source) in candidates {
        if seen.insert(home.clone()) {
            if let Some(report) = inspect_home(&home, required, source) {
                if report.state == "compatible" {
                    return report;
                }
                if fallback.version.is_none() {
                    fallback = report;
                }
            }
        }
    }
    fallback
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release_text(version: &str, architecture: &str, os: &str) -> String {
        format!("JAVA_VERSION=\"{version}\"\nOS_ARCH=\"{architecture}\"\nOS_NAME=\"{os}\"\n")
    }

    fn write_home(parent: &Path, name: &str, release: &str) -> PathBuf {
        let home = parent.join(name);
        fs::create_dir_all(home.join("bin")).unwrap();
        fs::write(
            home.join("bin")
                .join(if cfg!(windows) { "java.exe" } else { "java" }),
            b"inert fixture",
        )
        .unwrap();
        fs::write(home.join("release"), release).unwrap();
        home
    }

    #[test]
    fn release_version_boundaries_resolve_legacy_and_build_suffixes() {
        let temp = tempfile::tempdir().unwrap();
        let arch = env::consts::ARCH;
        let os = env::consts::OS;
        for (index, (version, major)) in [
            ("1.8.0_392", 8u16),
            ("1.7.0_80", 7),
            ("21.0.1+12", 21),
            ("25-ea", 25),
            ("21", 21),
            ("17_35", 17),
        ]
        .into_iter()
        .enumerate()
        {
            let home = write_home(
                temp.path(),
                &format!("legacy-{index}"),
                &release_text(version, arch, os),
            );
            let report = inspect_home(&home, major, "test").unwrap();
            assert_eq!(report.major, Some(major), "{version}");
            assert_eq!(report.state, "compatible", "{version}");
            assert_eq!(report.version.as_deref(), Some(version));
            assert_eq!(
                inspect_home(&home, major + 1, "test").unwrap().state,
                "incompatible",
                "{version}"
            );
        }

        for (index, version) in ["", "+21", ".21", "21 beta", "2!1"].into_iter().enumerate() {
            let home = write_home(
                temp.path(),
                &format!("unsupported-{index}"),
                &release_text(version, arch, os),
            );
            assert!(inspect_home(&home, 21, "test").is_none(), "{version:?}");
        }

        let longest = format!("21{}0", ".".repeat(61));
        assert_eq!(longest.len(), 64);
        let home = write_home(
            temp.path(),
            "longest-supported-version",
            &release_text(&longest, arch, os),
        );
        assert_eq!(inspect_home(&home, 21, "test").unwrap().major, Some(21));

        let mut padded = release_text("21.0.1", arch, os);
        padded.push_str(&"#".repeat(65_536 - padded.len()));
        assert_eq!(padded.len(), 65_536);
        let home = write_home(temp.path(), "largest-release", &padded);
        assert!(inspect_home(&home, 21, "test").is_some());

        padded.push('#');
        let home = write_home(temp.path(), "oversized-release", &padded);
        assert!(inspect_home(&home, 21, "test").is_none());
    }

    #[test]
    fn host_compatibility_requires_declared_os_and_matching_architecture_alias() {
        let temp = tempfile::tempdir().unwrap();
        let os = env::consts::OS;
        let aliases: &[&str] = match env::consts::ARCH {
            "x86_64" => &["amd64", "x86_64"],
            "aarch64" => &["aarch64", "arm64"],
            _ => &[env::consts::ARCH],
        };
        for arch in aliases {
            let home = write_home(
                temp.path(),
                &format!("host-{arch}"),
                &release_text("21.0.1", arch, os),
            );
            assert_eq!(
                inspect_home(&home, 21, "test").unwrap().state,
                "compatible",
                "{arch}"
            );
        }

        let upper_os = os.to_ascii_uppercase();
        let home = write_home(
            temp.path(),
            "uppercase-os",
            &release_text("21.0.1", aliases[0], &upper_os),
        );
        assert_eq!(inspect_home(&home, 21, "test").unwrap().state, "compatible");

        let foreign_os = if os == "solaris" { "plan9" } else { "solaris" };
        let home = write_home(
            temp.path(),
            "foreign-os",
            &release_text("21.0.1", aliases[0], foreign_os),
        );
        assert_eq!(
            inspect_home(&home, 21, "test").unwrap().state,
            "incompatible"
        );

        let foreign_arch = if env::consts::ARCH == "mips64" {
            "sparcv9"
        } else {
            "mips64"
        };
        let home = write_home(
            temp.path(),
            "foreign-arch",
            &release_text("21.0.1", foreign_arch, os),
        );
        let report = inspect_home(&home, 21, "test").unwrap();
        assert_eq!(report.state, "incompatible");
        assert_eq!(report.architecture.as_deref(), Some(foreign_arch));

        let home = write_home(
            temp.path(),
            "unfiltered-arch",
            &release_text("21.0.1", "amd64 (x64)", os),
        );
        let report = inspect_home(&home, 21, "test").unwrap();
        assert_eq!(report.state, "incompatible");
        assert_eq!(report.architecture, None);

        let home = write_home(
            temp.path(),
            "undeclared-arch",
            &format!("JAVA_VERSION=\"21.0.1\"\nOS_NAME=\"{os}\"\n"),
        );
        let report = inspect_home(&home, 21, "test").unwrap();
        assert_eq!(report.state, "incompatible");
        assert_eq!(report.architecture, None);

        let home = write_home(
            temp.path(),
            "undeclared-os",
            &format!("JAVA_VERSION=\"21.0.1\"\nOS_ARCH=\"{}\"\n", aliases[0]),
        );
        assert_eq!(
            inspect_home(&home, 21, "test").unwrap().state,
            "incompatible"
        );
    }

    #[test]
    fn inspection_refuses_incomplete_homes_without_repeating_the_path() {
        let temp = tempfile::tempdir().unwrap();

        let relative = inspect_selected(Path::new("relative-jdk"), 21).unwrap_err();
        assert!(relative.contains("absolute"));

        let missing = temp.path().join("absent-jdk");
        let error = inspect_selected(&missing, 21).unwrap_err();
        assert!(error.contains("missing, linked"));
        assert!(!error.contains("absent-jdk"));

        let no_bin = temp.path().join("no-bin");
        fs::create_dir_all(&no_bin).unwrap();
        assert_eq!(
            inspect_selected(&no_bin, 21).unwrap_err(),
            "The Java home has no ordinary bin directory."
        );

        let no_executable = temp.path().join("no-executable");
        fs::create_dir_all(no_executable.join("bin")).unwrap();
        assert_eq!(
            inspect_selected(&no_executable, 21).unwrap_err(),
            "The Java home has no ordinary java executable."
        );

        let directory_executable = temp.path().join("directory-executable");
        fs::create_dir_all(directory_executable.join("bin").join(if cfg!(windows) {
            "java.exe"
        } else {
            "java"
        }))
        .unwrap();
        assert_eq!(
            inspect_selected(&directory_executable, 21).unwrap_err(),
            "The Java home has no ordinary java executable."
        );

        let no_release = write_home(
            temp.path(),
            "no-release",
            &release_text("21.0.1", env::consts::ARCH, env::consts::OS),
        );
        fs::remove_file(no_release.join("release")).unwrap();
        assert_eq!(
            inspect_selected(&no_release, 21).unwrap_err(),
            "The Java home has no ordinary release metadata."
        );

        let directory_release = write_home(
            temp.path(),
            "directory-release",
            &release_text("21.0.1", env::consts::ARCH, env::consts::OS),
        );
        fs::remove_file(directory_release.join("release")).unwrap();
        fs::create_dir(directory_release.join("release")).unwrap();
        assert_eq!(
            inspect_selected(&directory_release, 21).unwrap_err(),
            "The Java home release metadata is linked or special."
        );

        let file_home = temp.path().join("file-home");
        fs::write(&file_home, b"not a directory").unwrap();
        assert_eq!(
            inspect_selected(&file_home, 21).unwrap_err(),
            "The Java home is missing, linked, special or unreadable."
        );
    }

    #[test]
    fn inspection_uses_the_selected_directory_without_falling_back_to_managed() {
        let temp = tempfile::tempdir().unwrap();
        let arch = env::consts::ARCH;
        let os = env::consts::OS;
        let selected = write_home(temp.path(), "selected", &release_text("21.0.1", arch, os));
        let managed = write_home(temp.path(), "managed", &release_text("21.0.1", arch, os));
        let choice = JavaChoice::Directory(selected);
        let report = inspect(21, Some(&choice), Some(&managed));
        assert_eq!(report.state, "compatible");
        assert_eq!(report.source, Some("Selected Java folder"));

        let broken = JavaChoice::Directory(temp.path().join("broken"));
        let report = inspect(21, Some(&broken), Some(&managed));
        assert_eq!(report.state, "missing");
        assert_eq!(report.source, Some("Selected Java folder"));
        assert_eq!(report.version, None);

        let report = inspect(21, Some(&JavaChoice::Managed), Some(&managed));
        assert_eq!(report.state, "compatible");
        assert_eq!(report.source, Some("Carbon-managed Temurin"));

        let report = inspect(21, Some(&JavaChoice::Managed), None);
        assert_eq!(report.state, "missing");
        assert_eq!(report.source, Some("Carbon-managed Temurin"));

        let report = inspect(21, None, Some(&managed));
        assert_eq!(report.state, "compatible");
        assert_eq!(report.source, Some("Carbon-managed Temurin"));
    }

    #[cfg(unix)]
    #[test]
    fn inspection_refuses_linked_bin_and_release_entries() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let arch = env::consts::ARCH;
        let os = env::consts::OS;

        let linked_release = write_home(
            temp.path(),
            "linked-release",
            &release_text("21.0.1", arch, os),
        );
        let real_release = temp.path().join("real-release");
        fs::rename(linked_release.join("release"), &real_release).unwrap();
        symlink(&real_release, linked_release.join("release")).unwrap();
        assert_eq!(
            inspect_selected(&linked_release, 21).unwrap_err(),
            "The Java home release metadata is linked or special."
        );

        let linked_binary = write_home(
            temp.path(),
            "linked-binary",
            &release_text("21.0.1", arch, os),
        );
        let executable =
            linked_binary
                .join("bin")
                .join(if cfg!(windows) { "java.exe" } else { "java" });
        let real_binary = temp.path().join("real-java");
        fs::rename(&executable, &real_binary).unwrap();
        symlink(&real_binary, &executable).unwrap();
        assert_eq!(
            inspect_selected(&linked_binary, 21).unwrap_err(),
            "The Java home has no ordinary java executable."
        );
    }

    #[test]
    fn passive_check_requires_matching_declared_os_major_and_architecture() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        fs::create_dir(home.join("bin")).unwrap();
        fs::write(
            home.join("bin")
                .join(if cfg!(windows) { "java.exe" } else { "java" }),
            b"inert fixture",
        )
        .unwrap();
        for (os, major, arch, expected) in [
            (env::consts::OS, "25", env::consts::ARCH, "compatible"),
            (env::consts::OS, "21", env::consts::ARCH, "incompatible"),
            ("unknown", "25", env::consts::ARCH, "incompatible"),
            (env::consts::OS, "25", "unknown", "incompatible"),
        ] {
            fs::write(
                home.join("release"),
                format!("JAVA_VERSION=\"{major}.0.1\"\nOS_ARCH=\"{arch}\"\nOS_NAME=\"{os}\"\n"),
            )
            .unwrap();
            assert_eq!(inspect_home(home, 25, "test").unwrap().state, expected);
        }
        fs::write(home.join("release"), vec![b'x'; 65537]).unwrap();
        assert!(inspect_home(home, 25, "test").is_none());
    }
}
