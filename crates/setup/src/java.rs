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
