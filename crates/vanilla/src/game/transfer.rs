use super::{cache, GameFileProgress, Object, Plan, Store};
use carbon_compat::failure::{decide, Failure, RetryPolicy};
use reqwest::{blocking::Client, redirect::Policy};
use sha1::{Digest, Sha1};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    },
    time::Duration,
};

pub(super) fn client() -> Result<Client, String> {
    Client::builder()
        .https_only(true)
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(120))
        .pool_max_idle_per_host(8)
        .build()
        .map_err(|_| "Could not initialize the official game download HTTPS client.".into())
}
pub(super) fn fetch(client: &Client, object: &Object) -> Result<Box<dyn Read + Send>, String> {
    // Only exact approved object URLs constructed/checked by Plan enter this function.
    let sha1 = &object.sha1;
    let policy = RetryPolicy::single_retry();
    for attempt in 1..=policy.max_attempts() {
        let failure = match client.get(&object.url).send() {
            Ok(response) if response.status().as_u16() == 200 => {
                if response
                    .content_length()
                    .is_some_and(|len| len != object.size)
                {
                    return Err(format!(
                        "Mojang returned an unexpected size for {}. Retry preparation.",
                        object.sha1
                    ));
                }
                return Ok(Box::new(response));
            }
            Ok(response) => match response.status().as_u16() {
                404 => Failure::NotFound,
                410 => Failure::Withdrawn,
                status @ 500..=599 => Failure::ServerError { status },
                status => return Err(format!(
                    "Official game download returned HTTP {status} for {sha1}. Check access and retry."
                )),
            },
            Err(error) if error.is_timeout() => Failure::Timeout,
            Err(_) => Failure::Transport,
        };
        if decide(failure, attempt, policy).is_retry() {
            continue;
        }
        return Err(match failure {
            Failure::NotFound => format!("Mojang could not find game file {sha1} (HTTP 404)."),
            Failure::Withdrawn => format!("Mojang has withdrawn game file {sha1} (HTTP 410)."),
            Failure::ServerError { status } => format!(
                "Official game download returned HTTP {status} for {sha1}. Retry preparation later."
            ),
            Failure::Timeout => format!("The request for game file {sha1} timed out. Retry preparation later."),
            _ => format!("Could not reach the official game source for {sha1}. Check the connection and retry."),
        });
    }
    Err("Could not fetch the game object.".into())
}

pub(super) fn digest(
    reader: impl Read,
    writer: &mut impl Write,
    object: &Object,
    mut tick: impl FnMut() -> Result<(), String>,
) -> Result<bool, String> {
    let mut reader = reader.take(object.size + 1);
    let mut hash = Sha1::new();
    let mut bytes = 0;
    let mut buf = [0u8; 64 * 1024];
    let mut progress_at = 0;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|_| "Game object read failed. Retry preparation.")?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if bytes > object.size {
            return Ok(false);
        }
        writer
            .write_all(&buf[..n])
            .map_err(|_| "Could not stage game content. Check free disk space and retry.")?;
        hash.update(&buf[..n]);
        if bytes - progress_at >= 256 * 1024 {
            tick()?;
            progress_at = bytes;
        }
    }
    Ok(bytes == object.size && hex::encode(hash.finalize()) == object.sha1)
}

fn one(
    path: &Path,
    object: &Object,
    offline: bool,
    fetch: &impl Fn(&Object) -> Result<Box<dyn Read + Send>, String>,
    mut tick: impl FnMut(&'static str) -> Result<(), String>,
) -> Result<bool, String> {
    tick("verifying")?;
    if cache::regular(path)? {
        let f = File::open(path).map_err(|_| "Could not open a cached game file.")?;
        if f.metadata()
            .map_err(|_| "Could not inspect a cached game file.")?
            .len()
            == object.size
            && digest(f, &mut io::sink(), object, || tick("verifying"))?
        {
            return Ok(false);
        }
    }
    if offline {
        return Err(format!(
            "Missing or damaged game object {}. Prepare the game files online to repair it.",
            object.sha1
        ));
    }
    tick("downloading")?;
    let input = fetch(object)?;
    let parent = path
        .parent()
        .ok_or("Missing game file staging directory.")?;
    // The native game-preparation lock excludes another writer of this digest's scratch file.
    // A killed process can leave one partial object; the next acquisition discards it.
    let partial_name = format!(".{}.game-part", object.sha1);
    let partial = parent.join(&partial_name);
    if cache::regular(&partial)? {
        fs::remove_file(&partial).map_err(|_| "Could not replace an interrupted game download.")?;
    }
    let mut scratch = tempfile::Builder::new()
        .prefix(&partial_name)
        .rand_bytes(0)
        .tempfile_in(parent)
        .map_err(|_| "Could not stage game content. Check free disk space.")?;
    #[cfg(test)]
    crate::fault::check("transferTempWrite")
        .map_err(|_| "Could not stage game content. Check free disk space and retry.")?;
    if !digest(input, &mut scratch, object, || tick("downloading"))? {
        return Err(format!(
            "Game object {} failed its pinned size or SHA-1. Retry preparation.",
            object.sha1
        ));
    }
    tick("downloading")?;
    #[cfg(test)]
    crate::fault::check("transferTempSync")
        .map_err(|_| "Could not sync staged game content. Check storage and retry.")?;
    scratch
        .as_file()
        .sync_all()
        .map_err(|_| "Could not sync staged game content. Check storage and retry.")?;
    #[cfg(test)]
    crate::fault::check("transferPersist")
        .map_err(|_| "Could not publish verified game content. Check storage and retry.")?;
    scratch
        .persist(path)
        .map_err(|_| "Could not publish verified game content. Check storage and retry.")?;
    cache::sync_dir(parent)?;
    Ok(true)
}

pub(super) fn objects(
    store: &Store,
    plan: &Plan,
    offline: bool,
    notify: impl FnMut(GameFileProgress) -> bool + Send,
    fetch: impl Fn(&Object) -> Result<Box<dyn Read + Send>, String> + Sync,
) -> Result<(u64, u64), String> {
    struct Progress<F> {
        callback: F,
        files: usize,
        verified: u64,
        fetched: u64,
        reused: u64,
    }
    let progress = Mutex::new(Progress {
        callback: notify,
        files: 0,
        verified: 0,
        fetched: 0,
        reused: 0,
    });
    let stopped = AtomicBool::new(false);
    let first_error = Mutex::new(None);
    let next = AtomicUsize::new(0);
    let objects: Vec<_> = plan.objects.values().collect();
    let update = |phase, completed: Option<(u64, bool)>| -> Result<(), String> {
        if stopped.load(Ordering::Acquire) {
            return Err("Game file preparation was cancelled.".into());
        }
        let mut p = progress
            .lock()
            .map_err(|_| "Game file progress was interrupted.")?;
        if let Some((size, downloaded)) = completed {
            p.files += 1;
            p.verified += size;
            if downloaded {
                p.fetched += size;
            } else {
                p.reused += size;
            }
        }
        let event = GameFileProgress {
            phase,
            completed_files: p.files,
            total_files: objects.len(),
            verified_bytes: p.verified,
            total_bytes: plan.summary.total_bytes,
        };
        if !(p.callback)(event) {
            return Err(
                "Game file preparation was cancelled. Verified content can be reused on retry."
                    .into(),
            );
        }
        Ok(())
    };
    update("verifying", None)?;
    // Test-only: scoped workers do not inherit thread-local state, so copy the armed fault into
    // each worker. A production build compiles this capture and inherit to nothing.
    #[cfg(all(test, target_arch = "x86_64", any(windows, target_os = "linux")))]
    let inherited = crate::fault::capture();
    std::thread::scope(|scope| {
        for _ in 0..8.min(objects.len()) {
            scope.spawn(|| {
                #[cfg(all(test, target_arch = "x86_64", any(windows, target_os = "linux")))]
                crate::fault::inherit(inherited);
                while !stopped.load(Ordering::Acquire) {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(object) = objects.get(i) else { break };
                    let result = store
                        .object(object, &plan.client_sha1)
                        .and_then(|path| {
                            one(&path, object, offline, &fetch, |phase| update(phase, None))
                        })
                        .and_then(|downloaded| {
                            update("verifying", Some((object.size, downloaded)))
                        });
                    if let Err(error) = result {
                        let mut first = first_error.lock().expect("worker error mutex");
                        if first.is_none() {
                            *first = Some(error);
                        }
                        stopped.store(true, Ordering::Release);
                        break;
                    }
                }
            });
        }
    });
    if let Some(error) = first_error
        .into_inner()
        .map_err(|_| "Game file preparation was interrupted.")?
    {
        return Err(error);
    }
    update("activating", None)?;
    let p = progress
        .into_inner()
        .map_err(|_| "Game file progress was interrupted.")?;
    Ok((p.fetched, p.reused))
}

// Tests use synthetic files and a test-only loopback origin. They never contact
// the official source or open the real user cache.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::plan::Platform;
    use std::{
        io::Cursor,
        path::{Path, PathBuf},
        sync::Mutex,
    };

    fn hash(bytes: &[u8]) -> String {
        hex::encode(Sha1::digest(bytes))
    }

    fn object(bytes: &[u8]) -> Object {
        Object {
            sha1: hash(bytes),
            size: bytes.len() as u64,
            url: format!(
                "https://piston-data.mojang.com/v1/objects/{}/client.jar",
                hash(bytes)
            ),
        }
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn contents(path: &Path) -> Vec<u8> {
        fs::read(path).unwrap()
    }

    fn files(root: &Path) -> Vec<PathBuf> {
        let mut pending = vec![root.to_path_buf()];
        let mut found = Vec::new();
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(&dir).unwrap() {
                let entry = entry.unwrap();
                if entry.file_type().unwrap().is_dir() {
                    pending.push(entry.path());
                } else {
                    found.push(entry.path());
                }
            }
        }
        found.sort();
        found
    }

    #[test]
    fn provider_absence_preserves_local_files_and_server_errors_retry_once() {
        use carbon_test_origin::{Origin, Reply};

        let bytes = b"synthetic verified game object";
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .build()
            .unwrap();
        for (status, expected) in [(404, "could not find"), (410, "withdrawn"), (503, "503")] {
            let origin =
                Origin::start([Reply::new(status).body(b"private provider text".to_vec())])
                    .unwrap();
            let mut pinned = object(bytes);
            pinned.url = origin.url("/game-object");
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("object");
            fs::write(&path, bytes).unwrap();
            let acquire = || {
                one(
                    &path,
                    &pinned,
                    false,
                    &|object| fetch(&client, object),
                    |_| Ok(()),
                )
            };

            assert!(!acquire().unwrap());
            assert_eq!(origin.requests(), 0);
            fs::write(&path, b"previous unverified bytes").unwrap();
            let error = acquire().unwrap_err();
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains("private provider text"));
            assert_eq!(origin.requests(), if status == 503 { 2 } else { 1 });
            assert_eq!(fs::read(&path).unwrap(), b"previous unverified bytes");
            assert_eq!(names(temp.path()), vec!["object".to_string()]);
        }

        let origin =
            Origin::start([Reply::new(503), Reply::new(200).body(bytes.to_vec())]).unwrap();
        let mut pinned = object(bytes);
        pinned.url = origin.url("/game-object");
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("object");
        assert!(one(
            &path,
            &pinned,
            false,
            &|object| fetch(&client, object),
            |_| Ok(())
        )
        .unwrap());
        assert_eq!(origin.requests(), 2);
        assert_eq!(fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn digest_accepts_only_the_pinned_length_and_digest() {
        let bytes = b"synthetic pinned object content".to_vec();
        let pinned = object(&bytes);
        let mut staged = Vec::new();
        assert!(digest(Cursor::new(bytes.clone()), &mut staged, &pinned, || Ok(())).unwrap());
        assert_eq!(staged, bytes);

        let empty = object(b"");
        assert!(digest(io::empty(), &mut Vec::new(), &empty, || Ok(())).unwrap());

        let mut changed = bytes.clone();
        changed[0] ^= 0xff;
        assert!(!digest(Cursor::new(changed), &mut Vec::new(), &pinned, || Ok(())).unwrap());
        assert!(!digest(
            Cursor::new(bytes[..bytes.len() - 1].to_vec()),
            &mut Vec::new(),
            &pinned,
            || Ok(())
        )
        .unwrap());

        // A reader that yields more than the pin must be cut off before the extra
        // byte reaches the writer, so staged content never exceeds the pinned size.
        let mut long = bytes.clone();
        long.push(0);
        let mut staged = Vec::new();
        assert!(!digest(Cursor::new(long), &mut staged, &pinned, || Ok(())).unwrap());
        assert!(staged.is_empty(), "oversized input reached the writer");
    }

    #[test]
    fn digest_reports_reader_writer_and_cancellation_failures() {
        struct BrokenReader;
        impl Read for BrokenReader {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("stub read failure"))
            }
        }
        struct BrokenWriter;
        impl Write for BrokenWriter {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::other("stub write failure"))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let pinned = object(b"content");
        assert!(digest(BrokenReader, &mut io::sink(), &pinned, || Ok(()))
            .unwrap_err()
            .contains("read failed"));
        assert!(digest(
            Cursor::new(b"content".to_vec()),
            &mut BrokenWriter,
            &pinned,
            || Ok(())
        )
        .unwrap_err()
        .contains("free disk space"));

        let big = vec![7u8; 300 * 1024];
        let pinned = object(&big);
        let mut staged = Vec::new();
        let error = digest(Cursor::new(big), &mut staged, &pinned, || {
            Err("cancelled during download".into())
        })
        .unwrap_err();
        assert_eq!(error, "cancelled during download");
        assert_eq!(staged.len(), 256 * 1024);
    }

    #[test]
    fn one_stages_beside_the_object_and_publishes_only_after_verification() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path();
        let path = parent.join("verified-object");
        let bytes = vec![b'v'; 128 * 1024];
        let pinned = object(&bytes);
        let partial = format!(".{}.game-part", pinned.sha1);
        let mut phases = Vec::new();
        let mut downloading = 0;
        let downloaded = one(
            &path,
            &pinned,
            false,
            &|_| Ok(Box::new(Cursor::new(bytes.clone()))),
            |phase| {
                phases.push(phase);
                if phase == "downloading" {
                    downloading += 1;
                    if downloading == 1 {
                        assert!(names(parent).is_empty(), "staged before the object fetch");
                    } else {
                        assert_eq!(names(parent), vec![partial.clone()]);
                        assert!(!path.exists(), "object published before verification");
                    }
                }
                Ok(())
            },
        )
        .unwrap();
        assert!(downloaded);
        assert_eq!(contents(&path), bytes);
        assert_eq!(names(parent), vec!["verified-object".to_owned()]);
        assert_eq!(phases.first().copied(), Some("verifying"));
        assert!(phases.contains(&"downloading"));
    }

    #[test]
    fn one_refuses_corrupt_downloads_without_publishing_or_replacing_content() {
        let bytes = vec![b'g'; 4096];
        let pinned = object(&bytes);
        let mut changed = bytes.clone();
        changed[0] ^= 0xff;
        let mut long = bytes.clone();
        long.push(0);
        let existing = b"previously staged object".to_vec();
        let corrupt = vec![b'x'; bytes.len()];
        let cases = [
            (existing.clone(), changed.clone()),
            (existing.clone(), bytes[..bytes.len() - 1].to_vec()),
            (existing.clone(), long),
            (corrupt.clone(), changed),
        ];
        for (before, supplied) in cases {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("object");
            fs::write(&path, &before).unwrap();
            let error = one(
                &path,
                &pinned,
                false,
                &|_| Ok(Box::new(Cursor::new(supplied.clone()))),
                |_| Ok(()),
            )
            .unwrap_err();
            assert!(error.contains("size or SHA-1"), "{error}");
            assert_eq!(contents(&path), before);
            assert_eq!(names(temp.path()), vec!["object".to_owned()]);
        }
    }

    #[test]
    fn one_replaces_a_damaged_object_only_after_the_new_content_verifies() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("object");
        let bytes = vec![b'n'; 8192];
        let pinned = object(&bytes);
        fs::write(&path, b"damaged").unwrap();
        let mut downloading = 0;
        assert!(one(
            &path,
            &pinned,
            false,
            &|_| Ok(Box::new(Cursor::new(bytes.clone()))),
            |phase| {
                if phase == "downloading" {
                    downloading += 1;
                    if downloading == 2 {
                        assert_eq!(
                            contents(&path),
                            b"damaged",
                            "old content changed before publish"
                        );
                    }
                }
                Ok(())
            },
        )
        .unwrap());
        assert_eq!(contents(&path), bytes);
        assert_eq!(names(temp.path()), vec!["object".to_owned()]);
    }

    #[test]
    fn one_reuses_a_verified_object_without_fetching() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("object");
        let bytes = vec![b'c'; 1024];
        let pinned = object(&bytes);
        fs::write(&path, &bytes).unwrap();
        for offline in [true, false] {
            let mut phases = Vec::new();
            let downloaded = one(
                &path,
                &pinned,
                offline,
                &|_| panic!("a verified object must not be fetched"),
                |phase| {
                    phases.push(phase);
                    Ok(())
                },
            )
            .unwrap();
            assert!(!downloaded);
            assert_eq!(phases, vec!["verifying"]);
            assert_eq!(contents(&path), bytes);
            assert_eq!(names(temp.path()), vec!["object".to_owned()]);
        }

        fs::write(&path, b"damaged").unwrap();
        let error = one(
            &path,
            &pinned,
            true,
            &|_| panic!("offline preparation must not fetch"),
            |_| Ok(()),
        )
        .unwrap_err();
        assert!(error.contains("online"), "{error}");
        assert_eq!(contents(&path), b"damaged");
        assert_eq!(names(temp.path()), vec!["object".to_owned()]);
    }

    #[test]
    fn one_cancellation_preserves_existing_objects_and_publishes_nothing() {
        // Cancellation before verification leaves the verified object untouched.
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("object");
        let bytes = vec![b'p'; 512];
        let pinned = object(&bytes);
        fs::write(&path, &bytes).unwrap();
        let error = one(
            &path,
            &pinned,
            false,
            &|_| panic!("a verified object must not be fetched"),
            |_| Err("cancelled before verification".into()),
        )
        .unwrap_err();
        assert_eq!(error, "cancelled before verification");
        assert_eq!(contents(&path), bytes);
        assert_eq!(names(temp.path()), vec!["object".to_owned()]);

        // Cancellation at the fetch boundary and after the full digest both
        // discard staging and leave no object behind.
        for cancel_at in [2, 3] {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("object");
            let mut calls = 0;
            let error = one(
                &path,
                &pinned,
                false,
                &|_| Ok(Box::new(Cursor::new(bytes.clone()))),
                |_| {
                    calls += 1;
                    if calls == cancel_at {
                        Err("cancelled download".into())
                    } else {
                        Ok(())
                    }
                },
            )
            .unwrap_err();
            assert_eq!(error, "cancelled download");
            assert!(!path.exists(), "cancelled download published an object");
            assert!(
                names(temp.path()).is_empty(),
                "cancelled download left staging files"
            );
        }

        // Cancellation in the middle of a multi-chunk payload also cleans up.
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("object");
        let big = vec![9u8; 300 * 1024];
        let pinned = object(&big);
        let mut calls = 0;
        let error = one(
            &path,
            &pinned,
            false,
            &|_| Ok(Box::new(Cursor::new(big.clone()))),
            |_| {
                calls += 1;
                if calls == 3 {
                    Err("cancelled mid-download".into())
                } else {
                    Ok(())
                }
            },
        )
        .unwrap_err();
        assert_eq!(error, "cancelled mid-download");
        assert!(!path.exists());
        assert!(names(temp.path()).is_empty(), "partial object leaked");
    }

    #[test]
    fn one_refuses_directories_at_the_object_path() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("object");
        fs::create_dir(&path).unwrap();
        let pinned = object(b"content");
        let error = one(
            &path,
            &pinned,
            false,
            &|_| panic!("a special object path must not be fetched"),
            |_| Ok(()),
        )
        .unwrap_err();
        assert!(error.contains("Links and special files"), "{error}");
        assert!(path.is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn one_refuses_symbolic_links_at_object_and_staging_paths() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("outside");
        fs::write(&target, b"outside content").unwrap();
        let path = temp.path().join("object");
        symlink(&target, &path).unwrap();
        let pinned = object(b"content");
        let error = one(
            &path,
            &pinned,
            false,
            &|_| panic!("a linked object path must not be fetched"),
            |_| Ok(()),
        )
        .unwrap_err();
        assert!(error.contains("Links and special files"), "{error}");
        assert_eq!(contents(&target), b"outside content");
        assert!(fs::symlink_metadata(&path).unwrap().is_symlink());

        // A pre-existing staging link is refused, not followed or removed.
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("outside");
        fs::write(&target, b"outside content").unwrap();
        let path = temp.path().join("object");
        let pinned = object(b"content");
        let partial = temp.path().join(format!(".{}.game-part", pinned.sha1));
        symlink(&target, &partial).unwrap();
        let error = one(
            &path,
            &pinned,
            false,
            &|_| Ok(Box::new(Cursor::new(b"content".to_vec()))),
            |_| Ok(()),
        )
        .unwrap_err();
        assert!(error.contains("Links and special files"), "{error}");
        assert_eq!(contents(&target), b"outside content");
        assert!(!path.exists());
        assert!(fs::symlink_metadata(&partial).unwrap().is_symlink());
    }

    #[cfg(windows)]
    #[test]
    fn one_refuses_reparse_points_at_the_object_path() {
        use std::{
            os::windows::fs::MetadataExt,
            process::{Command, Stdio},
        };

        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("outside");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("sentinel"), b"outside content").unwrap();
        let path = temp.path().join("object");
        let status = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&path)
            .arg(&target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("run mklink");
        assert!(status.success(), "could not create a directory junction");

        let meta = fs::symlink_metadata(&path).unwrap();
        assert_ne!(
            meta.file_attributes() & 0x400,
            0,
            "expected a reparse point"
        );
        assert!(!cache::ordinary(&meta));

        let pinned = object(b"content");
        let error = one(
            &path,
            &pinned,
            false,
            &|_| panic!("a reparse object path must not be fetched"),
            |_| Ok(()),
        )
        .unwrap_err();
        assert!(error.contains("Links and special files"), "{error}");
        assert_eq!(contents(&target.join("sentinel")), b"outside content");
    }

    struct StorePlan {
        temp: tempfile::TempDir,
        store: Store,
        plan: Plan,
        client: Vec<u8>,
        index: Vec<u8>,
    }

    impl StorePlan {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            fs::create_dir(root.join("clients")).unwrap();
            let client = b"synthetic client jar content".to_vec();
            let index = b"synthetic asset index".to_vec();
            let client_sha = hash(&client);
            let index_sha = hash(&index);
            let doc = serde_json::json!({
                "id": "1.20.4",
                "type": "release",
                "downloads": {"client": {
                    "sha1": client_sha,
                    "size": client.len(),
                    "url": format!("https://piston-data.mojang.com/v1/objects/{client_sha}/client.jar"),
                }},
                "assetIndex": {
                    "id": "12",
                    "sha1": index_sha,
                    "size": index.len(),
                    "url": format!("https://piston-meta.mojang.com/v1/packages/{index_sha}/12.json"),
                },
                "libraries": [],
            });
            let info = crate::PreparedVersion {
                profile_id: uuid::Uuid::nil(),
                version: "1.20.4".into(),
                release_type: "release".into(),
                java_major: 17,
                client_bytes: client.len() as u64,
                client_sha1: client_sha,
                asset_index_bytes: index.len() as u64,
                library_count: 0,
                metadata_sha1: "0".repeat(40),
                origin: crate::Origin::Cache,
            };
            let plan = Plan::version(
                &info,
                &serde_json::to_vec(&doc).unwrap(),
                Platform::fixture(),
            )
            .unwrap();
            let store = Store::open(root, root.join("clients")).unwrap();
            Self {
                temp,
                store,
                plan,
                client,
                index,
            }
        }

        fn bytes(&self, object: &Object) -> &[u8] {
            if object.sha1 == self.plan.client_sha1 {
                &self.client
            } else {
                assert_eq!(object.sha1, hash(&self.index), "unexpected fixture object");
                &self.index
            }
        }

        fn path(&self, object: &Object) -> PathBuf {
            self.store.object(object, &self.plan.client_sha1).unwrap()
        }

        fn publish(&self, object: &Object) {
            let path = self.path(object);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, self.bytes(object)).unwrap();
        }

        fn publish_all(&self) {
            for object in self.plan.objects.values() {
                self.publish(object);
            }
        }

        fn files(&self) -> Vec<PathBuf> {
            files(self.temp.path())
        }

        fn pair(&self) -> (&Object, &Object) {
            let client = self
                .plan
                .objects
                .values()
                .find(|object| object.sha1 == self.plan.client_sha1)
                .unwrap();
            let index = self
                .plan
                .objects
                .values()
                .find(|object| object.sha1 != self.plan.client_sha1)
                .unwrap();
            (client, index)
        }
    }

    #[test]
    fn objects_reuse_verified_objects_without_fetching() {
        let fixture = StorePlan::new();
        fixture.publish_all();
        let before = fixture.files();
        let events = Mutex::new(Vec::new());
        let (fetched, reused) = objects(
            &fixture.store,
            &fixture.plan,
            true,
            |event| {
                events.lock().unwrap().push(event);
                true
            },
            |_| panic!("verified objects must not be fetched"),
        )
        .unwrap();

        assert_eq!(fetched, 0);
        assert_eq!(reused, fixture.plan.summary.total_bytes);
        assert_eq!(fixture.files(), before);

        let events = events.into_inner().unwrap();
        assert_eq!(events.first().map(|event| event.phase), Some("verifying"));
        assert_eq!(events.first().map(|event| event.completed_files), Some(0));
        let last = events.last().unwrap();
        assert_eq!(last.phase, "activating");
        assert_eq!(last.completed_files, fixture.plan.objects.len());
        assert_eq!(last.verified_bytes, fixture.plan.summary.total_bytes);
        assert!(events.iter().all(|event| {
            event.total_files == fixture.plan.objects.len()
                && event.total_bytes == fixture.plan.summary.total_bytes
        }));
    }

    #[test]
    fn objects_fetch_only_missing_objects_and_count_reuse() {
        let fixture = StorePlan::new();
        let (client, index) = fixture.pair();
        fixture.publish(index);
        let verified_index = contents(&fixture.path(index));

        let (fetched, reused) = objects(
            &fixture.store,
            &fixture.plan,
            false,
            |_| true,
            |object| {
                assert_eq!(
                    object.sha1, client.sha1,
                    "a verified object was fetched again"
                );
                Ok(Box::new(Cursor::new(fixture.client.clone())))
            },
        )
        .unwrap();

        assert_eq!(fetched, client.size);
        assert_eq!(reused, index.size);
        assert_eq!(fetched + reused, fixture.plan.summary.total_bytes);
        assert_eq!(contents(&fixture.path(client)), fixture.client);
        assert_eq!(contents(&fixture.path(index)), verified_index);
        assert!(fixture
            .files()
            .iter()
            .all(|path| !path.to_string_lossy().contains("game-part")));
    }

    #[test]
    fn objects_refuse_corrupt_downloads_without_replacing_verified_content() {
        let fixture = StorePlan::new();
        let (client, index) = fixture.pair();
        fixture.publish(index);
        let verified_index = contents(&fixture.path(index));

        let error = objects(
            &fixture.store,
            &fixture.plan,
            false,
            |_| true,
            |object| {
                assert_eq!(object.sha1, client.sha1);
                Ok(Box::new(Cursor::new(vec![b'!'; object.size as usize])))
            },
        )
        .unwrap_err();

        assert!(error.contains("size or SHA-1"), "{error}");
        assert!(!fixture.path(client).exists());
        assert_eq!(contents(&fixture.path(index)), verified_index);
        assert!(
            fixture
                .files()
                .iter()
                .all(|path| !path.to_string_lossy().contains("game-part")),
            "staging leaked"
        );
    }

    #[test]
    fn objects_offline_failure_preserves_verified_objects() {
        let fixture = StorePlan::new();
        let (client, index) = fixture.pair();
        fixture.publish(index);
        let before = fixture.files();

        let error = objects(
            &fixture.store,
            &fixture.plan,
            true,
            |_| true,
            |_| panic!("offline preparation must not fetch"),
        )
        .unwrap_err();

        assert!(error.contains("online"), "{error}");
        assert_eq!(fixture.files(), before);
        assert!(!fixture.path(client).exists());
    }

    #[test]
    fn objects_cancel_before_workers_publishes_nothing() {
        let fixture = StorePlan::new();
        let error = objects(
            &fixture.store,
            &fixture.plan,
            false,
            |_| false,
            |_| panic!("cancelled preparation must not fetch"),
        )
        .unwrap_err();

        assert!(error.contains("cancelled"), "{error}");
        assert!(
            fixture.files().is_empty(),
            "cancelled preparation left files behind"
        );
    }
}
