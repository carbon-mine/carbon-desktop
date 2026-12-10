// SPDX-License-Identifier: MPL-2.0
//! Exercises a candidate transaction order. Only the outer lifecycle guard is
//! production code. Lower slots are real OS locks on app-owned fixture files.

use carbon_lifecycle::{try_exclusive, try_shared, LifecycleError, LifecycleLock};
use std::{
    env,
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const A: &str = "08779021-86ea-42c8-a879-22a9af808b15";
const B: &str = "93a07d85-5ca1-4c9f-bc24-d620384825f9";
const ROOT_ENV: &str = "CARBON_TEST_LOCK_ORDER_ROOT";
const HOLDER_ENV: &str = "CARBON_TEST_LOCK_ORDER_HOLDER";
const INDEX: &str = "profile-index";

fn instance_slot(id: &str) -> String {
    format!("instance-{id}")
}

fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir_in(env::temp_dir().canonicalize().unwrap()).unwrap();
    drop(try_exclusive(root.path()).unwrap());
    for slot in [
        instance_slot(A),
        instance_slot(B),
        "view".into(),
        "run-fence".into(),
        INDEX.into(),
    ] {
        fs::write(root.path().join(slot), b"fixture lock").unwrap();
    }
    for canary in ["sibling-save", "shared-object", "profile-record"] {
        fs::write(root.path().join(canary), canary).unwrap();
    }
    root
}

fn assert_canaries(root: &Path) {
    for name in ["sibling-save", "shared-object", "profile-record"] {
        assert_eq!(fs::read(root.join(name)).unwrap(), name.as_bytes());
    }
}

struct Slot(File);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.unlock().expect("fixture owner releases its slot");
    }
}

fn try_slot(root: &Path, name: &str) -> Result<Slot, String> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(root.join(name))
        .unwrap();
    match file.try_lock() {
        Ok(()) => Ok(Slot(file)),
        Err(TryLockError::WouldBlock) => Err(name.to_string()),
        Err(TryLockError::Error(error)) => panic!("fixture lock I/O error: {error}"),
    }
}

struct Held {
    inner: Vec<Slot>,
    _outer: LifecycleLock,
}

impl Drop for Held {
    fn drop(&mut self) {
        while let Some(file) = self.inner.pop() {
            drop(file);
        }
        // The outer guard drops after all lower slots have been released.
    }
}

fn acquire(
    root: &Path,
    exclusive: bool,
    instances: &[&str],
    lower: &[&str],
) -> Result<Held, String> {
    let outer = if exclusive {
        try_exclusive(root)
    } else {
        try_shared(root)
    };
    let mut held = Held {
        _outer: outer.map_err(|error| match error {
            LifecycleError::Busy => "lifecycle".to_string(),
            other => panic!("fixture lifecycle error: {other}"),
        })?,
        inner: Vec::new(),
    };
    // Canonical UUID strings have numeric order for this fixed representation.
    let mut sorted = instances.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    for id in sorted {
        held.inner.push(try_slot(root, &instance_slot(id))?);
    }
    for slot in lower {
        held.inner.push(try_slot(root, slot)?);
    }
    Ok(held)
}

// A real child process signals readiness only after reaching its failpoint.
// Its stdin is the release barrier. The parent may also force its exit.
#[test]
fn fixture_holder_process() {
    let Some(root) = env::var_os(ROOT_ENV).map(PathBuf::from) else {
        return;
    };
    let mode = env::var(HOLDER_ENV).unwrap();
    let _held;
    let _file;
    match mode.as_str() {
        "run-a" => _held = acquire(&root, false, &[A], &[]).unwrap(),
        "hold-both" => _held = acquire(&root, false, &[A, B], &[]).unwrap(),
        "replace-fixture-intent" => {
            _held = acquire(&root, true, &[A], &[INDEX]).unwrap();
            fs::write(root.join("fixture-intent"), b"intent-two").unwrap();
        }
        "before-intent" | "after-intent" | "during-stage" => {
            _held = acquire(&root, true, &[B, A], &["view", "run-fence", INDEX]).unwrap();
            if mode != "before-intent" {
                let mut journal = File::create_new(root.join("fixture-intent")).unwrap();
                journal.write_all(b"planned:synthetic-clone").unwrap();
                journal.sync_all().unwrap();
            }
            if mode == "during-stage" {
                let mut stage = File::create_new(root.join("fixture-stage")).unwrap();
                stage.write_all(b"first unfinished block").unwrap();
                stage.sync_all().unwrap();
            }
        }
        name => _file = try_slot(&root, name).unwrap(),
    }
    fs::write(root.join("holder-ready"), b"ready").unwrap();
    let mut barrier = [0; 1];
    let _ = io::stdin().read(&mut barrier).unwrap();
}

struct Holder(Child);

impl Holder {
    fn start(root: &Path, mode: &str) -> Self {
        let ready = root.join("holder-ready");
        let mut child = Self(
            Command::new(env::current_exe().unwrap())
                .args(["--exact", "fixture_holder_process", "--nocapture"])
                .env(ROOT_ENV, root)
                .env(HOLDER_ENV, mode)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(15);
        while !ready.try_exists().unwrap() {
            assert!(
                child.0.try_wait().unwrap().is_none(),
                "holder stopped early"
            );
            assert!(Instant::now() < deadline, "holder timed out");
            thread::sleep(Duration::from_millis(10));
        }
        fs::remove_file(ready).unwrap();
        child
    }

    fn release(mut self) {
        self.0.stdin.take();
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                assert!(status.success(), "holder failed during release");
                return;
            }
            assert!(Instant::now() < deadline, "holder did not release");
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn interrupt(mut self) {
        self.0.kill().unwrap();
        assert!(!self.0.wait().unwrap().success());
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[test]
fn every_busy_lower_slot_releases_the_prefix_and_preserves_existing_bytes() {
    let root = fixture();
    let root = root.path();
    let expected = [
        instance_slot(A),
        instance_slot(B),
        "view".into(),
        "run-fence".into(),
        INDEX.into(),
    ];
    for (position, blocked) in expected.iter().enumerate() {
        let holder = Holder::start(root, blocked);
        let result = acquire(root, true, &[B, A], &["view", "run-fence", INDEX]);
        assert_eq!(result.err().as_deref(), Some(blocked.as_str()));
        let global = try_exclusive(root).unwrap();
        for released in &expected[..position] {
            drop(try_slot(root, released).unwrap());
        }
        drop(global);
        assert!(!root.join("fixture-intent").exists());
        assert_canaries(root);
        holder.release();
        drop(acquire(root, true, &[A, B], &["view", "run-fence", INDEX]).unwrap());
    }
}

#[test]
fn disjoint_instances_distinguish_global_and_per_instance_admission() {
    let root = fixture();
    let root = root.path();
    let run = Holder::start(root, "run-a");
    assert_eq!(
        acquire(root, true, &[B], &[]).err().as_deref(),
        Some("lifecycle")
    );
    drop(acquire(root, false, &[B], &[]).unwrap());
    assert_eq!(
        acquire(root, false, &[B, A], &[]).err(),
        Some(instance_slot(A))
    );
    drop(try_slot(root, &instance_slot(B)).unwrap());
    run.release();
    let both = Holder::start(root, "hold-both");
    for caller_order in [[A, B], [B, A]] {
        assert_eq!(
            acquire(root, false, &caller_order, &[]).err(),
            Some(instance_slot(A))
        );
    }
    both.release();
    drop(acquire(root, true, &[B, A], &[]).unwrap());
    assert_canaries(root);
}

#[test]
fn interruption_releases_os_locks_but_preserves_the_recovery_fence() {
    for phase in ["before-intent", "after-intent", "during-stage"] {
        let root = fixture();
        let root = root.path();
        let child = Holder::start(root, phase);
        assert!(matches!(try_shared(root), Err(LifecycleError::Busy)));
        for slot in [
            instance_slot(A),
            instance_slot(B),
            "view".into(),
            "run-fence".into(),
            INDEX.into(),
        ] {
            assert!(try_slot(root, &slot).is_err());
        }
        child.interrupt();
        let _new_owner = acquire(root, true, &[A, B], &["view", "run-fence", INDEX]).unwrap();
        let journal = root.join("fixture-intent");
        let stage = root.join("fixture-stage");
        if phase == "before-intent" {
            assert!(!journal.try_exists().unwrap());
        } else {
            assert_eq!(fs::read(&journal).unwrap(), b"planned:synthetic-clone");
        }
        if phase == "during-stage" {
            assert_eq!(fs::read(&stage).unwrap(), b"first unfinished block");
        } else {
            assert!(!stage.try_exists().unwrap());
        }
        assert_canaries(root);
    }
}

#[test]
fn an_index_reader_drops_its_lock_then_rereads_intent_under_the_outer_guard() {
    let root = fixture();
    let root = root.path();
    let journal = root.join("fixture-intent");
    fs::write(&journal, b"intent-one").unwrap();
    let index = try_slot(root, INDEX).unwrap();
    let before = fs::read(&journal).unwrap();
    drop(index);
    // Another process acquires in order and changes the intent in the retry gap.
    let writer = Holder::start(root, "replace-fixture-intent");
    assert_eq!(
        acquire(root, true, &[A], &[INDEX]).err().as_deref(),
        Some("lifecycle")
    );
    writer.release();
    let _recovery = acquire(root, true, &[A], &[INDEX]).unwrap();
    let current = fs::read(&journal).unwrap();
    assert_ne!(current, before);
    assert_eq!(current, b"intent-two");
    assert_canaries(root);
}
