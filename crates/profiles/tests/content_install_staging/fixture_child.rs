// SPDX-License-Identifier: MPL-2.0
//! Bounded execution of an exact test in this integration test binary.

use std::io::{self, Read, Seek};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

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
                "fixture child timed out",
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

pub(super) fn run(
    test_name: &str,
    cwd: &std::path::Path,
    expected_code: i32,
    receipt: &str,
    configure: impl FnOnce(&mut Command),
) -> String {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", test_name, "--nocapture"])
        .current_dir(cwd);
    configure(&mut command);
    // Capture outside the fixture cwd. Regular files cannot fill a pipe while
    // the parent polls for exit. Only read a bounded prefix from each stream.
    let stdout = tempfile::tempfile().unwrap();
    let stderr = tempfile::tempfile().unwrap();
    let mut child = command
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
        status.code() == Some(expected_code) && stdout.contains(receipt),
        "expected {receipt} with exit {expected_code}, got {status}, stdout={stdout:?}, stderr={:?}",
        diagnostic(stderr)
    );
    stdout
}
