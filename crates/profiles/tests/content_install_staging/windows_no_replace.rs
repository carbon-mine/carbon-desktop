// SPDX-License-Identifier: MPL-2.0
//! Same-volume Windows qualification only. The test owns every directory and
//! file. It exercises neither a production lease nor power-loss durability.

use super::*;
use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, File, OpenOptions, OpenOptionsExt};
use std::io::{self, Read, Seek, Write};
use std::mem::{align_of, offset_of, size_of, size_of_val};
use std::os::windows::io::AsRawHandle;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use windows_sys::Wdk::Storage::FileSystem::{
    FileRenameInformation, NtSetInformationFile, FILE_RENAME_INFORMATION,
};
use windows_sys::Win32::Foundation::{
    NTSTATUS, STATUS_OBJECT_NAME_COLLISION, STATUS_PENDING, STATUS_SUCCESS,
};
use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_GENERIC_READ};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

fn move_stage(stage: &File, target: &Dir, leaf: &str) -> Result<(), NTSTATUS> {
    // FileRenameInformation accepts a simple leaf relative to RootDirectory.
    // The Win32 FileRenameInfo wrapper returned ERROR_INVALID_PARAMETER on
    // both hosted architectures. Never retry with a process-relative name.
    assert_eq!(leaf, "Forest.zip");
    let name: Vec<u16> = leaf.encode_utf16().collect();
    let name_bytes = size_of_val(name.as_slice());
    let bytes = size_of::<FILE_RENAME_INFORMATION>() + name_bytes;
    const { assert!(align_of::<usize>() >= align_of::<FILE_RENAME_INFORMATION>()) };
    let mut buffer = vec![0usize; bytes.div_ceil(size_of::<usize>())];
    let base = buffer.as_mut_ptr().cast::<u8>();
    let info = base.cast::<FILE_RENAME_INFORMATION>();
    let mut completion = IO_STATUS_BLOCK::default();
    // SAFETY: the zeroed, aligned allocation holds the header, the entire
    // UTF-16 leaf at the flexible array offset and a trailing NUL. Both
    // owned handles, the buffer and writable status block live through the
    // synchronous call. The source is opened without FILE_FLAG_OVERLAPPED.
    let status = unsafe {
        (*info).Anonymous.ReplaceIfExists = false;
        (*info).RootDirectory = target.as_raw_handle();
        (*info).FileNameLength = u32::try_from(name_bytes).unwrap();
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            base.add(offset_of!(FILE_RENAME_INFORMATION, FileName))
                .cast::<u16>(),
            name.len(),
        );
        NtSetInformationFile(
            stage.as_raw_handle(),
            &mut completion,
            info.cast(),
            u32::try_from(bytes).unwrap(),
            FileRenameInformation,
        )
    };
    // For a synchronous completion the return status is authoritative.
    // A pending request violates this fixture's handle contract. Stop only
    // the disposable child without unwinding potentially outstanding I/O.
    match status {
        STATUS_SUCCESS => Ok(()),
        STATUS_PENDING => {
            let _ = writeln!(
                io::stderr(),
                "unexpected STATUS_PENDING for synchronous FileRenameInformation"
            );
            std::process::exit(1);
        }
        other => Err(other),
    }
}

fn identity_of(file: &File) -> (u64, u64) {
    let meta = file.metadata().unwrap();
    assert!(meta.is_file());
    assert_eq!(meta.nlink(), 1);
    assert_ne!(meta.ino(), 0);
    (meta.dev(), meta.ino())
}

fn seed(dir: &Dir, name: &str, bytes: &[u8]) -> (u64, u64) {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true).follow(FollowSymlinks::No);
    let mut file = dir.open_with(name, &opts).unwrap();
    file.write_all(bytes).unwrap();
    file.sync_all().unwrap();
    identity_of(&file)
}

fn exercise(competitor: Option<&[u8]>) {
    let fixture = Fixture::new();
    let root = Dir::open_ambient_dir(&fixture.root, cap_std::ambient_authority()).unwrap();
    root.create_dir("personal").unwrap();
    let personal = root.open_dir_nofollow("personal").unwrap();
    let bytes = journal_for(PACK_BYTES).encode().unwrap();
    let journal_id = seed(&personal, CONTENT_INSTALL_INDEX, &bytes);
    let inspect = || {
        assert_eq!(
            identity_of(&personal.open(CONTENT_INSTALL_INDEX).unwrap()),
            journal_id
        );
        assert_eq!(personal.read(CONTENT_INSTALL_INDEX).unwrap(), bytes);
        let ContentInstallJournalInspection::Validated(record) =
            inspect_content_install_journal(&personal)
        else {
            panic!("expected the original pending journal");
        };
        record
    };
    let journal = inspect();
    let stages = &fixture.stage_dir;
    let stage = journal.stage_name();
    let stage_id = seed(stages, &stage, PACK_BYTES);
    let destination = journal.target().unwrap();
    let carbon_profiles::InstallTarget::Instance { profile, .. } = &destination else {
        panic!("expected the fixture's instance target");
    };
    let relative = format!("{profile}/game/{}", destination.folder());
    stages.create_dir_all(&relative).unwrap();
    let target = stages.open_dir_nofollow(&relative).unwrap();
    assert_eq!(target.dir_metadata().unwrap().dev(), stage_id.0);

    let decision = |record: &ContentInstallJournal| {
        let observe = |dir: &Dir, leaf: &str| {
            record.recovery_presence(&observe_content_file(dir, leaf, &record.identity))
        };
        classify_content_install_recovery(
            record,
            TargetPresence::Present,
            observe(&target, &record.file_name),
            observe(stages, &record.stage_name()),
        )
    };
    assert_eq!(decision(&journal), RecoveryDecision::ReadyToCommit);
    let name = journal.file_name.as_str();
    let conflict = competitor.map(|existing| (existing, seed(&target, name, existing)));
    let moved = {
        let mut opts = OpenOptions::new();
        // FILE_GENERIC_READ includes SYNCHRONIZE. cap-std opens this handle
        // synchronously by default, and the rename also requires DELETE.
        opts.read(true)
            .follow(FollowSymlinks::No)
            .access_mode(FILE_GENERIC_READ | DELETE);
        let source = stages.open_with(&stage, &opts).unwrap();
        assert_eq!(identity_of(&source), stage_id);
        move_stage(&source, &target, name)
    };
    let reopened = inspect();
    if moved.is_err() {
        assert_eq!(identity_of(&stages.open(&stage).unwrap()), stage_id);
        assert_eq!(stages.read(&stage).unwrap(), PACK_BYTES);
    }
    if let Some((existing, id)) = conflict {
        assert_eq!(identity_of(&target.open(name).unwrap()), id);
        assert_eq!(target.read(name).unwrap(), existing);
        assert_eq!(
            moved,
            Err(STATUS_OBJECT_NAME_COLLISION),
            "unexpected rename result {moved:#x?}"
        );
        assert_eq!(
            decision(&reopened),
            RecoveryDecision::NeedsAttention(RecoveryReason::DifferentDestination)
        );
    } else {
        if moved.is_err() {
            assert_eq!(decision(&reopened), RecoveryDecision::ReadyToCommit);
        }
        assert_eq!(
            moved,
            Ok(()),
            "handle-relative no-replace rename failed: {moved:#x?}"
        );
        assert_eq!(identity_of(&target.open(name).unwrap()), stage_id);
        assert_eq!(target.read(name).unwrap(), PACK_BYTES);
        assert_eq!(
            decision(&reopened),
            RecoveryDecision::Completed {
                remove_stage: false
            }
        );
    }
}

fn wait_for_child(child: &mut Child, budget: Duration) -> io::Result<ExitStatus> {
    let deadline = Instant::now() + budget;
    loop {
        // A successful try_wait also reaps the child.
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Windows move test timed out",
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn diagnostic(mut file: std::fs::File) -> String {
    file.rewind().unwrap();
    let mut bytes = Vec::new();
    file.take(4096).read_to_end(&mut bytes).unwrap();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[test]
fn publishes_and_refuses_a_late_collision() {
    const CHILD: &str = "CARBON_PROFILES_RENAME_TEST_CWD";
    const DONE: &str = "both Windows move checks completed";
    if let Some(expected) = std::env::var_os(CHILD) {
        assert!(
            std::fs::canonicalize(".").unwrap().as_os_str() == expected.as_os_str(),
            "child did not start in the disposable working directory"
        );
        assert!(std::fs::read_dir(".").unwrap().next().is_none());
        exercise(None);
        exercise(Some(b"another pack"));
        println!("{DONE}");
        return;
    }

    // Isolate the process cwd without changing other tests' working directory.
    // Require the child receipt as an exact test filter can match zero tests.
    let cwd = tempfile::tempdir().unwrap();
    // Capture outside the empty cwd. Regular files cannot fill a pipe while
    // the parent polls for exit. Only read a bounded prefix from each stream.
    let stdout = tempfile::tempfile().unwrap();
    let stderr = tempfile::tempfile().unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "windows_no_replace::publishes_and_refuses_a_late_collision",
            "--nocapture",
        ])
        .current_dir(cwd.path())
        .env(CHILD, cwd.path().canonicalize().unwrap())
        .stdin(Stdio::null())
        .stdout(stdout.try_clone().unwrap())
        .stderr(stderr.try_clone().unwrap())
        .spawn()
        .unwrap();
    let status = match wait_for_child(&mut child, Duration::from_secs(30)) {
        Ok(status) => status,
        Err(error) => {
            let kill = child.kill();
            // Exit can race the kill. Attempt a bounded reap in either case.
            let reap = wait_for_child(&mut child, Duration::from_secs(5));
            panic!(
                "{error}, kill={kill:?}, reap={reap:?}, stdout={:?}, stderr={:?}",
                diagnostic(stdout),
                diagnostic(stderr)
            );
        }
    };
    let stdout = diagnostic(stdout);
    assert!(
        status.success() && stdout.contains(DONE),
        "{status}, stdout={stdout:?}, stderr={:?}",
        diagnostic(stderr)
    );
    assert!(std::fs::read_dir(cwd.path()).unwrap().next().is_none());
}
