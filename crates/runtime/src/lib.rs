// SPDX-License-Identifier: MPL-2.0
//! On-demand preparation of pinned Eclipse Temurin runtimes. This crate never launches Java.
mod archive;
mod artifact;
mod inventory;
mod storage;

#[cfg(test)]
mod tests;

pub use inventory::{inventory, verify, Generation, GenerationState};

use artifact::{artifact, Artifact};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    fmt, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

const MAX_ARCHIVE: u64 = 256 * 1024 * 1024;
type Progress<'a> = dyn FnMut(u64, u64) -> bool + 'a;

#[derive(Debug, Serialize)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RuntimeStatus {
    Unsupported {
        major: u16,
    },
    Available {
        major: u16,
        release: &'static str,
        download_bytes: u64,
    },
    RepairNeeded {
        major: u16,
        release: &'static str,
        download_bytes: u64,
    },
    Ready {
        major: u16,
        release: &'static str,
        download_bytes: u64,
        #[serde(skip)]
        java_home: PathBuf,
    },
}

impl RuntimeStatus {
    /// The private verified runtime directory. Keep this path on the trusted side of IPC.
    pub fn java_home(&self) -> Option<&Path> {
        match self {
            Self::Ready { java_home, .. } => Some(java_home),
            _ => None,
        }
    }
}

/// A deliberately cheap, incomplete observation of a managed runtime.
///
/// `PresentUnverified` means the pinned generation and expected files appear
/// present; it is not evidence that the archive or installed tree passed
/// integrity checks. Use [`inspect`] or [`lease_verified`] for the full
/// verification path before treating a runtime as ready.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimePresence {
    Unsupported,
    Missing,
    RepairNeeded,
    PresentUnverified,
}

#[derive(Debug)]
pub enum RuntimeError {
    Busy,
    Cancelled,
    UnsafeStorage,
    Storage(io::Error),
    Download(reqwest::Error),
    SourceRejected,
    Integrity,
    Unavailable,
    Archive(&'static str),
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Busy => "Another preparation is using this Java cache. Try again shortly.",
            Self::Cancelled => "Java preparation was cancelled. You can retry from the profile.",
            Self::UnsafeStorage => "Java storage is not a private, regular directory. Check its location and retry.",
            Self::Storage(_) => "Could not read or write the Java cache. Check free space and permissions, then retry.",
            Self::Download(_) => "Could not reach the approved Java download. Check your connection and retry.",
            Self::SourceRejected => "The Java download destination or response is unsupported. Retry when the approved source is available.",
            Self::Integrity => "The Java archive or cached files failed verification. Retry preparation.",
            Self::Unavailable => "Prepare an app-managed Java runtime for this version and platform.",
            Self::Archive(reason) => reason,
        })
    }
}

impl std::error::Error for RuntimeError {}

impl From<io::Error> for RuntimeError {
    fn from(error: io::Error) -> Self {
        Self::Storage(error)
    }
}

/// Holds a shared lease on an independently verified app-managed Java installation.
/// This value and its paths stay on the trusted launcher side.
pub struct RuntimeLease {
    _lease: fs::File,
    major: u16,
    spec: &'static Artifact,
    generation: PathBuf,
    executable: PathBuf,
}

impl RuntimeLease {
    pub fn major(&self) -> u16 {
        self.major
    }

    pub fn release(&self) -> &'static str {
        self.spec.release
    }

    pub fn archive_sha256(&self) -> &'static str {
        self.spec.sha256
    }

    pub fn java_executable(&self) -> &Path {
        &self.executable
    }

    pub fn belongs_to(&self, root: &Path) -> bool {
        self.generation.parent() == Some(root)
    }

    /// Read-only integrity check for a trusted admission boundary.
    pub fn verify_current(&self) -> Result<(), RuntimeError> {
        verify_cache(&self.generation, self.spec, &mut |_, _| true)
    }
}

/// Acquire existing verified Java files with a shared lease. No probing or downloading.
pub fn lease_verified(root: &Path, major: u16) -> Result<RuntimeLease, RuntimeError> {
    let spec = artifact(major).ok_or(RuntimeError::Unavailable)?;
    lease_pinned(root, major, spec)
}

fn lease_pinned(
    root: &Path,
    major: u16,
    spec: &'static Artifact,
) -> Result<RuntimeLease, RuntimeError> {
    let generation = root.join(cache_name(major, spec));
    if !storage::check_root(root)? || !exists(&generation)? {
        return Err(RuntimeError::Unavailable);
    }
    let lease = RuntimeLease {
        _lease: storage::lock(root, major, false)?,
        major,
        spec,
        executable: generation.join("home").join(spec.executable()),
        generation,
    };
    lease.verify_current()?;
    Ok(lease)
}

/// Inspect the pinned cache. This call is read-only and never accesses the network.
pub fn inspect(root: &Path, java_major: u16) -> Result<RuntimeStatus, RuntimeError> {
    let Some(spec) = artifact(java_major) else {
        return Ok(RuntimeStatus::Unsupported { major: java_major });
    };
    inspect_supported(root, java_major, spec)
}

/// Legacy fast presence check for existing callers.
///
/// A returned [`RuntimeStatus::Ready`] only establishes that the pinned files
/// are present; it is not an integrity result. New callers should use
/// [`observe_presence`], and [`inspect`] or [`lease_verified`] for the full
/// verification path.
pub fn installed(root: &Path, major: u16) -> Result<RuntimeStatus, RuntimeError> {
    let Some(spec) = artifact(major) else {
        return Ok(RuntimeStatus::Unsupported { major });
    };
    installed_pinned(root, major, spec)
}

/// Cheap, read-only presence observation for a pinned managed runtime.
///
/// This checks only that the generation, archive length, and required files
/// are present. It never hashes the archive or reads its contents, so
/// [`RuntimePresence::PresentUnverified`] must not be treated as proof that
/// the runtime is usable. Call [`inspect`] or [`lease_verified`] for complete
/// verification. A concurrent preparation returns [`RuntimeError::Busy`].
pub fn observe_presence(root: &Path, major: u16) -> Result<RuntimePresence, RuntimeError> {
    let Some(spec) = artifact(major) else {
        return Ok(RuntimePresence::Unsupported);
    };
    presence_pinned(root, major, spec)
}

/// Map the existing installed checks onto an explicitly unverified presence
/// result. This preserves current caller behavior while making migration away
/// from the legacy `Ready` shortcut deliberate.
fn presence_pinned(
    root: &Path,
    major: u16,
    spec: &Artifact,
) -> Result<RuntimePresence, RuntimeError> {
    Ok(match installed_pinned(root, major, spec)? {
        RuntimeStatus::Unsupported { .. } => RuntimePresence::Unsupported,
        RuntimeStatus::Available { .. } => RuntimePresence::Missing,
        RuntimeStatus::RepairNeeded { .. } => RuntimePresence::RepairNeeded,
        RuntimeStatus::Ready { .. } => RuntimePresence::PresentUnverified,
    })
}

/// Fast presence check against an explicit pin, separated from host lookup so
/// the offline tests can exercise it with a synthetic archive.
fn installed_pinned(
    root: &Path,
    major: u16,
    spec: &Artifact,
) -> Result<RuntimeStatus, RuntimeError> {
    let generation = root.join(cache_name(major, spec));
    if !storage::check_root(root)? || !exists(&generation)? {
        return Ok(RuntimeStatus::Available {
            major,
            release: spec.release,
            download_bytes: spec.archive_bytes,
        });
    }
    let _guard = storage::lock(root, major, false)?;
    let home = generation.join("home");
    if storage::check_root(&home)?
        && storage::open_regular(&generation.join("source.archive"), false)
            .and_then(|f| f.metadata().map_err(RuntimeError::from))
            .is_ok_and(|m| m.len() == spec.archive_bytes)
        && ["release", spec.executable(), spec.compiler()]
            .iter()
            .all(|file| storage::open_regular(&home.join(file), false).is_ok())
    {
        Ok(ready(major, spec, &generation))
    } else {
        Ok(RuntimeStatus::RepairNeeded {
            major,
            release: spec.release,
            download_bytes: spec.archive_bytes,
        })
    }
}

fn inspect_supported(
    root: &Path,
    major: u16,
    spec: &Artifact,
) -> Result<RuntimeStatus, RuntimeError> {
    let generation = root.join(cache_name(major, spec));
    if !storage::check_root(root)? || !exists(&generation)? {
        return Ok(RuntimeStatus::Available {
            major,
            release: spec.release,
            download_bytes: spec.archive_bytes,
        });
    }
    let _guard = storage::lock(root, major, false)?;
    match verify_cache(&generation, spec, &mut |_, _| true) {
        Ok(()) => Ok(ready(major, spec, &generation)),
        Err(_) => Ok(RuntimeStatus::RepairNeeded {
            major,
            release: spec.release,
            download_bytes: spec.archive_bytes,
        }),
    }
}

/// Prepare the pinned native runtime without launching it.
pub fn prepare(root: &Path, java_major: u16) -> Result<RuntimeStatus, RuntimeError> {
    prepare_with(root, java_major, |_, _| true)
}

/// Report downloaded and total bytes. Returning false cancels before publication.
/// After transfer keeps reporting the total while verifying and staging files.
pub fn prepare_with(
    root: &Path,
    java_major: u16,
    mut on_progress: impl FnMut(u64, u64) -> bool,
) -> Result<RuntimeStatus, RuntimeError> {
    let Some(spec) = artifact(java_major) else {
        return Ok(RuntimeStatus::Unsupported { major: java_major });
    };
    prepare_supported(root, java_major, spec, &mut on_progress, download)
}

fn prepare_supported(
    root: &Path,
    major: u16,
    spec: &Artifact,
    progress: &mut Progress<'_>,
    fetch: impl FnOnce(&Artifact, &mut Progress<'_>) -> Result<Vec<u8>, RuntimeError>,
) -> Result<RuntimeStatus, RuntimeError> {
    checkpoint(progress, 0, spec.archive_bytes)?;
    storage::ensure_root(root)?;
    let _guard = storage::lock(root, major, true)?;
    let stage_prefix = format!(".stage-java-{major}-");
    let generation = root.join(cache_name(major, spec));
    let old = exists(&generation)?;
    if old {
        if !storage::check_root(&generation)? {
            return Err(RuntimeError::UnsafeStorage);
        }
        match verify_cache(&generation, spec, progress) {
            Ok(()) => {
                checkpoint(progress, spec.archive_bytes, spec.archive_bytes)?;
                return Ok(ready(major, spec, &generation));
            }
            Err(RuntimeError::Cancelled) => return Err(RuntimeError::Cancelled),
            Err(_) => checkpoint(progress, 0, spec.archive_bytes)?,
        }
    }
    storage::remove_stale_stages(root, &stage_prefix)?;

    let stage = tempfile::Builder::new()
        .prefix(&stage_prefix)
        .rand_bytes(12)
        .tempdir_in(root)?;
    let staged_generation = stage.path().join("candidate");
    fs::create_dir(&staged_generation)?;
    let home = staged_generation.join("home");
    fs::create_dir(&home)?;

    let bytes = fetch(spec, progress)?;
    verify_pin(spec, &bytes, progress)?;
    let archive_path = staged_generation.join("source.archive");
    let mut saved = fs::File::create_new(archive_path)?;
    saved.write_all(&bytes)?;
    saved.sync_all()?;
    drop(saved);
    let mut through_stage = || checkpoint(progress, spec.archive_bytes, spec.archive_bytes);
    archive::check_or_extract(spec, &bytes, &home, true, &mut through_stage)?;
    storage::sync_dir(&staged_generation)?;
    storage::sync_dir(stage.path())?;
    through_stage()?;

    let retired = stage.path().join("retired");
    if old {
        fs::rename(&generation, &retired)?;
    }
    if let Err(error) = fs::rename(&staged_generation, &generation) {
        if old && fs::rename(&retired, &generation).is_err() {
            // Preserve the unverified old copy for diagnosis if filesystem recovery failed.
            let _ = stage.keep();
        }
        return Err(error.into());
    }
    storage::sync_dir(root)?;
    Ok(ready(major, spec, &generation))
}

fn verify_cache(
    generation: &Path,
    spec: &Artifact,
    progress: &mut Progress<'_>,
) -> Result<(), RuntimeError> {
    if !storage::check_root(generation)? {
        return Err(RuntimeError::Integrity);
    }
    let archived = storage::open_regular(&generation.join("source.archive"), false)?;
    if archived.metadata()?.len() != spec.archive_bytes {
        return Err(RuntimeError::Integrity);
    }
    let bytes = read_archive(archived, spec.archive_bytes, &mut |_, total| {
        progress(total, total)
    })?;
    verify_pin(spec, &bytes, progress)?;
    archive::check_or_extract(spec, &bytes, &generation.join("home"), false, &mut || {
        checkpoint(progress, spec.archive_bytes, spec.archive_bytes)
    })
}

fn verify_pin(
    spec: &Artifact,
    bytes: &[u8],
    progress: &mut Progress<'_>,
) -> Result<(), RuntimeError> {
    if bytes.len() as u64 != spec.archive_bytes {
        return Err(RuntimeError::Integrity);
    }
    let mut digest = Sha256::new();
    for chunk in bytes.chunks(512 * 1024) {
        checkpoint(progress, spec.archive_bytes, spec.archive_bytes)?;
        digest.update(chunk);
    }
    if hex::encode(digest.finalize()) != spec.sha256 {
        return Err(RuntimeError::Integrity);
    }
    Ok(())
}

fn download(spec: &Artifact, progress: &mut Progress<'_>) -> Result<Vec<u8>, RuntimeError> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() <= 4 && approved_url(attempt.url()) {
            attempt.follow()
        } else {
            attempt.stop()
        }
    });
    let client = reqwest::blocking::Client::builder()
        .https_only(true)
        .redirect(policy)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .user_agent("Carbon-Desktop-runtime-preparation")
        .no_proxy()
        .build()
        .map_err(download_error)?;
    let response = client.get(spec.url).send().map_err(download_error)?;
    if !approved_url(response.url())
        || !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|len| len != spec.archive_bytes)
    {
        return Err(RuntimeError::SourceRejected);
    }
    read_archive(response, spec.archive_bytes, progress).map_err(|e| match e {
        RuntimeError::Storage(_) => RuntimeError::SourceRejected,
        e => e,
    })
}

fn approved_url(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some(
                "github.com"
                    | "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
            )
        )
}

fn download_error(error: reqwest::Error) -> RuntimeError {
    RuntimeError::Download(error.without_url())
}

fn read_archive(
    mut reader: impl Read,
    size: u64,
    progress: &mut Progress<'_>,
) -> Result<Vec<u8>, RuntimeError> {
    if size == 0 || size > MAX_ARCHIVE {
        return Err(RuntimeError::Integrity);
    }
    let mut data = Vec::new();
    data.try_reserve_exact(size as usize)
        .map_err(|_| io::Error::other("archive allocation"))?;
    let mut buf = [0; 64 * 1024];
    loop {
        checkpoint(progress, data.len() as u64, size)?;
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if data.len() as u64 + n as u64 > size {
            return Err(RuntimeError::Integrity);
        }
        data.extend_from_slice(&buf[..n]);
    }
    if data.len() as u64 != size {
        return Err(RuntimeError::Integrity);
    }
    Ok(data)
}

fn checkpoint(progress: &mut Progress<'_>, done: u64, total: u64) -> Result<(), RuntimeError> {
    if progress(done, total) {
        Ok(())
    } else {
        Err(RuntimeError::Cancelled)
    }
}

fn cache_name(major: u16, spec: &Artifact) -> String {
    format!("java-{major}-{}", spec.sha256)
}

fn ready(major: u16, spec: &Artifact, generation: &Path) -> RuntimeStatus {
    RuntimeStatus::Ready {
        major,
        release: spec.release,
        download_bytes: spec.archive_bytes,
        java_home: generation.join("home"),
    }
}

fn exists(path: &Path) -> Result<bool, RuntimeError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

// Offline invariants for the managed JDK boundary. Every fixture lives in a
// disposable temp directory, uses synthetic witnesses, and never downloads or
// launches Java.
#[cfg(test)]
mod invariants {
    use super::*;
    use artifact::Format;

    const RELEASE: &str = "17.0.invariant+1";

    fn fixture_root() -> tempfile::TempDir {
        // Match the test fixtures in `tests.rs`: start below the canonical temp
        // directory without relaxing the private-root checks.
        let parent = std::env::temp_dir().canonicalize().unwrap();
        tempfile::tempdir_in(parent).unwrap()
    }

    fn pinned(bytes: &[u8], format: Format) -> Artifact {
        Artifact {
            release: RELEASE,
            format,
            url: "https://github.com/adoptium/temurin17-binaries/releases/download/invariant",
            archive_bytes: bytes.len() as u64,
            sha256: Box::leak(hex::encode(Sha256::digest(bytes)).into_boxed_str()),
        }
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    /// Build a generation directory named for the pin with the minimum files
    /// the fast presence check inspects. No real archive is parsed.
    fn fabricate(root: &Path, major: u16, spec: &Artifact, archive: &[u8]) -> (PathBuf, PathBuf) {
        let generation = root.join(cache_name(major, spec));
        let home = generation.join("home");
        // Preparation creates this lock before publishing; read-only inspection
        // opens it without creating anything.
        write_file(&root.join(format!("java-{major}.lock")), b"");
        write_file(&generation.join("source.archive"), archive);
        write_file(&home.join("release"), b"JAVA_VERSION=\"17.0.invariant\"\n");
        write_file(&home.join(spec.executable()), b"inert java witness");
        write_file(&home.join(spec.compiler()), b"inert javac witness");
        (generation, home)
    }

    #[test]
    fn managed_home_reports_ready_only_with_release_and_jdk_executables() {
        let tmp = fixture_root();
        let root = tmp.path().join("runtime");
        fs::create_dir_all(&root).unwrap();
        let archive = b"pinned archive witness".as_slice();
        let spec = pinned(archive, Format::Zip);

        let absent = installed_pinned(&tmp.path().join("absent"), 17, &spec).unwrap();
        assert!(matches!(&absent, RuntimeStatus::Available { .. }));
        assert!(absent.java_home().is_none());

        let (generation, home) = fabricate(&root, 17, &spec, archive);
        let ready = installed_pinned(&root, 17, &spec).unwrap();
        assert_eq!(ready.java_home(), Some(home.as_path()));
        assert_eq!(ready.java_home(), Some(generation.join("home").as_path()));

        for missing in ["release", "bin/java.exe", "bin/javac.exe"] {
            fs::remove_file(home.join(missing)).unwrap();
            let status = installed_pinned(&root, 17, &spec).unwrap();
            assert!(
                matches!(&status, RuntimeStatus::RepairNeeded { major: 17, .. }),
                "missing {missing} was not reported for repair"
            );
            assert!(status.java_home().is_none());
            write_file(&home.join(missing), b"restored witness");
        }
        assert_eq!(
            installed_pinned(&root, 17, &spec).unwrap().java_home(),
            Some(home.as_path())
        );
    }

    #[test]
    fn non_regular_executables_are_refused_by_the_managed_home() {
        let tmp = fixture_root();
        let root = tmp.path().join("runtime");
        fs::create_dir_all(&root).unwrap();
        let archive = b"pinned archive witness".as_slice();
        let spec = pinned(archive, Format::Zip);
        let (_generation, home) = fabricate(&root, 17, &spec, archive);
        let java = home.join(spec.executable());

        fs::remove_file(&java).unwrap();
        fs::create_dir(&java).unwrap();
        assert!(matches!(
            &installed_pinned(&root, 17, &spec).unwrap(),
            RuntimeStatus::RepairNeeded { .. }
        ));
        fs::remove_dir(&java).unwrap();
        write_file(&java, b"restored witness");

        // A hard link would give the executable a second name; the checker
        // requires a single-link regular file.
        fs::remove_file(&java).unwrap();
        fs::hard_link(home.join("release"), &java).unwrap();
        assert!(
            !matches!(
                &installed_pinned(&root, 17, &spec).unwrap(),
                RuntimeStatus::Ready { .. }
            ),
            "hardlinked executable was accepted"
        );
        fs::remove_file(&java).unwrap();
        write_file(&java, b"restored witness");

        assert!(matches!(
            &installed_pinned(&root, 17, &spec).unwrap(),
            RuntimeStatus::Ready { .. }
        ));
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_home_and_executable_are_refused() {
        let tmp = fixture_root();
        let root = tmp.path().join("runtime");
        fs::create_dir_all(&root).unwrap();
        let archive = b"pinned archive witness".as_slice();
        let spec = pinned(archive, Format::Zip);
        let (_generation, home) = fabricate(&root, 17, &spec, archive);

        let java = home.join(spec.executable());
        fs::remove_file(&java).unwrap();
        std::os::unix::fs::symlink(home.join("release"), &java).unwrap();
        assert!(
            !matches!(
                &installed_pinned(&root, 17, &spec).unwrap(),
                RuntimeStatus::Ready { .. }
            ),
            "symlinked executable was accepted"
        );

        let physical = tmp.path().join("physical-home");
        fs::rename(&home, &physical).unwrap();
        std::os::unix::fs::symlink(&physical, &home).unwrap();
        assert!(matches!(
            installed_pinned(&root, 17, &spec),
            Err(RuntimeError::UnsafeStorage)
        ));
    }

    #[test]
    fn pin_length_and_digest_mismatches_are_refused() {
        let tmp = fixture_root();
        let root = tmp.path().join("runtime");
        fs::create_dir_all(&root).unwrap();
        let archive = b"pinned archive witness".as_slice();
        let spec = pinned(archive, Format::Zip);

        // A generation named for the pin but holding a different archive
        // length is repair state, not a ready runtime.
        let (generation, _home) = fabricate(&root, 17, &spec, b"short");
        assert!(matches!(
            &installed_pinned(&root, 17, &spec).unwrap(),
            RuntimeStatus::RepairNeeded { .. }
        ));

        // Same length, different bytes: the digest check refuses the cache
        // before any archive parsing.
        let mut altered = archive.to_vec();
        let last = altered.len() - 1;
        altered[last] ^= 0x01;
        fs::write(generation.join("source.archive"), &altered).unwrap();
        assert!(matches!(
            &inspect_supported(&root, 17, &spec).unwrap(),
            RuntimeStatus::RepairNeeded { .. }
        ));

        assert!(matches!(
            verify_pin(&spec, &altered, &mut |_, _| true),
            Err(RuntimeError::Integrity)
        ));
        assert!(matches!(
            verify_pin(&spec, b"short", &mut |_, _| true),
            Err(RuntimeError::Integrity)
        ));
        verify_pin(&spec, archive, &mut |_, _| true).unwrap();
    }

    #[test]
    fn errors_keep_temp_paths_out_of_user_facing_text() {
        let tmp = fixture_root();
        let secret = tmp.path().join("private-account-name");
        let secret_text = secret.display().to_string();

        let leaked =
            RuntimeError::Storage(io::Error::other(format!("open failed for {secret_text}")));
        assert_eq!(
            leaked.to_string(),
            "Could not read or write the Java cache. Check free space and permissions, then retry."
        );

        for error in [
            RuntimeError::Busy,
            RuntimeError::Cancelled,
            RuntimeError::UnsafeStorage,
            RuntimeError::Storage(io::Error::other(secret_text.clone())),
            RuntimeError::SourceRejected,
            RuntimeError::Integrity,
            RuntimeError::Unavailable,
            RuntimeError::Archive("archive layout is not supported"),
        ] {
            let message = error.to_string();
            assert!(!message.is_empty());
            assert!(!message.contains("private-account-name"));
            assert!(!message.contains(&secret_text));
        }

        // A real refusal raised from a temp-only root must not echo that root.
        let blocked = tmp.path().join("blocked-root");
        fs::write(&blocked, b"not a directory").unwrap();
        let error = installed_pinned(&blocked, 17, &pinned(b"archive", Format::Zip)).unwrap_err();
        assert!(matches!(error, RuntimeError::UnsafeStorage));
        assert!(!error.to_string().contains(&blocked.display().to_string()));
    }
}
