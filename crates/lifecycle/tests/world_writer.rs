// SPDX-License-Identifier: MPL-2.0
use cap_std::{ambient_authority, fs::Dir};
use carbon_lifecycle::world_writer::{WorldReadGuard, WorldWriterError};
use std::{fs, path::Path};

const MARKER: &str = "session.lock";

fn open_world(path: &Path) -> Dir {
    Dir::open_ambient_dir(path, ambient_authority()).unwrap()
}

#[test]
fn missing_marker_is_never_created() {
    let root = tempfile::tempdir().unwrap();
    let world = open_world(root.path());
    let result = WorldReadGuard::try_acquire(&world);
    #[cfg(any(windows, target_os = "linux"))]
    assert!(matches!(result, Err(WorldWriterError::Unavailable)));
    #[cfg(not(any(windows, target_os = "linux")))]
    assert!(matches!(result, Err(WorldWriterError::Unsupported)));
    assert!(!root.path().join(MARKER).exists());
}

#[cfg(any(windows, target_os = "linux"))]
mod platform_tests {
    use super::*;
    use std::{
        env,
        fs::{File, FileTimes},
        process::{Child, Command, Stdio},
        thread,
        time::{Duration, Instant, SystemTime},
    };

    fn fixture_supported(world: &Dir) -> bool {
        match WorldReadGuard::try_acquire(world) {
            Ok(_) => true,
            Err(WorldWriterError::Unsupported)
                if env::var_os("CARBON_WORLD_WRITER_REQUIRE_SUPPORTED").is_none() =>
            {
                eprintln!("Test temporary filesystem is outside the world-lock admission set.");
                false
            }
            Err(error) => panic!("Expected usable world fixture, got {error}"),
        }
    }

    #[test]
    fn directory_and_hard_link_markers_are_preserved() {
        let root = tempfile::tempdir().unwrap();
        let world = open_world(root.path());
        let marker = root.path().join(MARKER);
        fs::create_dir(&marker).unwrap();
        assert!(matches!(
            WorldReadGuard::try_acquire(&world),
            Err(WorldWriterError::Unavailable)
        ));
        assert!(marker.is_dir());
        fs::remove_dir(&marker).unwrap();

        let alias = root.path().join("marker-alias");
        fs::write(&alias, b"synthetic").unwrap();
        fs::hard_link(&alias, &marker).unwrap();
        assert!(matches!(
            WorldReadGuard::try_acquire(&world),
            Err(WorldWriterError::Unavailable)
        ));
        assert_eq!(fs::read(&alias).unwrap(), b"synthetic");
        assert_eq!(fs::read(&marker).unwrap(), b"synthetic");
    }

    #[test]
    fn shared_admission_and_recheck_preserve_timestamps_and_payload() {
        let root = tempfile::tempdir().unwrap();
        let world = open_world(root.path());
        let marker = root.path().join(MARKER);
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        fs::write(&marker, b"synthetic marker").unwrap();
        File::options()
            .write(true)
            .open(&marker)
            .unwrap()
            .set_times(FileTimes::new().set_accessed(old).set_modified(old))
            .unwrap();
        let before = fs::metadata(&marker).unwrap();
        if !fixture_supported(&world) {
            return;
        }
        let first = WorldReadGuard::try_acquire(&world).unwrap();
        let second = WorldReadGuard::try_acquire(&world).unwrap();
        first.verify().unwrap();
        second.verify().unwrap();
        drop((first, second));
        let after = fs::metadata(&marker).unwrap();
        assert_eq!(before.accessed().unwrap(), after.accessed().unwrap());
        assert_eq!(before.modified().unwrap(), after.modified().unwrap());
        assert_eq!(before.created().ok(), after.created().ok());
        assert_eq!(fs::read(&marker).unwrap(), b"synthetic marker");
    }

    #[test]
    fn a_native_exclusive_holder_refuses_read_admission() {
        let root = tempfile::tempdir().unwrap();
        let world = open_world(root.path());
        let marker = root.path().join(MARKER);
        fs::write(&marker, b"lock fixture").unwrap();
        if !fixture_supported(&world) {
            return;
        }
        let writer = File::options()
            .read(true)
            .write(true)
            .open(&marker)
            .unwrap();
        #[cfg(windows)]
        writer.try_lock().unwrap();
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            // SAFETY: libc::flock supports zero initialization and the fd
            // and pointer are live throughout the nonblocking syscall.
            let mut lock: libc::flock = unsafe { std::mem::zeroed() };
            lock.l_type = libc::F_WRLCK as libc::c_short;
            lock.l_whence = libc::SEEK_SET as libc::c_short;
            assert_eq!(
                unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_OFD_SETLK, &lock) },
                0
            );
        }
        assert!(matches!(
            WorldReadGuard::try_acquire(&world),
            Err(WorldWriterError::Busy)
        ));
        drop(writer);
        WorldReadGuard::try_acquire(&world)
            .unwrap()
            .verify()
            .unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn symlinks_and_changed_named_identity_are_refused() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let world = open_world(root.path());
        let marker = root.path().join(MARKER);
        let other = root.path().join("retained");
        fs::write(&other, b"retained").unwrap();
        symlink(&other, &marker).unwrap();
        assert!(matches!(
            WorldReadGuard::try_acquire(&world),
            Err(WorldWriterError::Unavailable)
        ));
        fs::remove_file(&marker).unwrap();
        fs::write(&marker, b"original").unwrap();
        if !fixture_supported(&world) {
            return;
        }
        let guard = WorldReadGuard::try_acquire(&world).unwrap();
        fs::rename(&marker, &other).unwrap();
        fs::write(&marker, b"replacement").unwrap();
        assert_eq!(guard.verify(), Err(WorldWriterError::Unavailable));
        assert_eq!(fs::read(&marker).unwrap(), b"replacement");
        assert_eq!(fs::read(&other).unwrap(), b"original");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn tmpfs_is_not_an_admitted_world_filesystem() {
        let Ok(root) = tempfile::tempdir_in("/dev/shm") else {
            return;
        };
        let marker = root.path().join(MARKER);
        fs::write(&marker, b"unqualified fs").unwrap();
        assert!(matches!(
            WorldReadGuard::try_acquire(&open_world(root.path())),
            Err(WorldWriterError::Unsupported)
        ));
        assert_eq!(fs::read(marker).unwrap(), b"unqualified fs");
    }

    #[cfg(windows)]
    #[test]
    fn a_live_guard_disallows_renaming_the_marker() {
        let root = tempfile::tempdir().unwrap();
        let world = open_world(root.path());
        let marker = root.path().join(MARKER);
        fs::write(&marker, b"original").unwrap();
        if !fixture_supported(&world) {
            return;
        }
        let guard = WorldReadGuard::try_acquire(&world).unwrap();
        let other = root.path().join("retained");
        assert!(fs::rename(&marker, &other).is_err());
        guard.verify().unwrap();
        drop(guard);
        fs::rename(&marker, &other).unwrap();
        assert_eq!(fs::read(other).unwrap(), b"original");
    }

    struct FixtureChild(Child);

    impl Drop for FixtureChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    #[ignore = "requires a trusted Java executable and the compiled synthetic fixture"]
    fn a_java_filechannel_writer_conflicts_with_read_admission_in_both_directions() {
        let root = tempfile::tempdir().unwrap();
        let world = open_world(root.path());
        let marker = root.path().join(MARKER);
        let ready = root.path().join("writer-ready");
        fs::write(&marker, b"synthetic Java fixture").unwrap();
        assert!(fixture_supported(&world));
        let java = env::var_os("CARBON_WORLD_WRITER_TEST_JAVA").expect("Java executable");
        let classes = env::var_os("CARBON_WORLD_WRITER_TEST_CLASSES").expect("fixture class dir");
        let command = || {
            let mut command = Command::new(&java);
            command.arg("-cp").arg(&classes).arg("WorldLockFixture");
            command
        };

        let guard = WorldReadGuard::try_acquire(&world).unwrap();
        let reverse = command().arg("probe").arg(&marker).output().unwrap();
        assert!(reverse.status.success());
        assert_eq!(String::from_utf8_lossy(&reverse.stdout).trim(), "busy");
        drop(guard);

        let mut holder = FixtureChild(
            command()
                .arg("hold")
                .arg(&marker)
                .arg(&ready)
                .stdin(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let start = Instant::now();
        while !ready.is_file() {
            assert!(holder.0.try_wait().unwrap().is_none(), "fixture exited");
            assert!(start.elapsed() < Duration::from_secs(10), "fixture timeout");
            thread::sleep(Duration::from_millis(20));
        }
        assert!(matches!(
            WorldReadGuard::try_acquire(&world),
            Err(WorldWriterError::Busy)
        ));
        drop(holder);
        WorldReadGuard::try_acquire(&world)
            .unwrap()
            .verify()
            .unwrap();
    }
}
