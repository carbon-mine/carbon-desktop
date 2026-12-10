#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Compare Java and native file locks using disposable synthetic files only."""

import argparse
import contextlib
import errno
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


JAVA = """
import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;
import java.nio.channels.FileLock;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;

public class WorldLockFixture {
    public static void main(String[] args) throws Exception {
        Path file = Path.of(args[1]);
        try (FileChannel channel = FileChannel.open(file, StandardOpenOption.WRITE)) {
            if (args[0].equals("hold")) {
                channel.write(ByteBuffer.wrap(new byte[] {7, 8, 9}));
                channel.force(true);
            }
            try (FileLock lock = channel.tryLock()) {
                if (lock == null) {
                    System.out.println("busy");
                    return;
                }
                if (args[0].equals("hold")) {
                    Files.writeString(Path.of(args[2]), "ready");
                    System.in.read();
                } else {
                    System.out.println("acquired");
                }
            }
        }
    }
}
"""

RUST = """
use std::{env, fs, fs::{File, TryLockError}, io::{self, Read}, path::Path};

fn ordinary_file(path: &Path) -> bool {
    let Ok(metadata) = fs::symlink_metadata(path) else { return false; };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    metadata.is_file()
}

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let mode = args.next().expect("fixture mode");
    let filename = args.next().expect("fixture file");
    if !ordinary_file(Path::new(&filename)) {
        println!("unavailable");
        return Ok(());
    }
    let file = File::options().read(true).write(true).open(filename)?;
    match file.try_lock() {
        Ok(()) if mode == "hold" => {
            fs::write(args.next().expect("fixture ready file"), b"ready")?;
            io::stdin().read(&mut [0u8; 1])?;
        }
        Ok(()) => println!("acquired"),
        Err(TryLockError::WouldBlock) => println!("busy"),
        Err(TryLockError::Error(error)) => return Err(error),
    }
    Ok(())
}
"""


LINUX = """
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    int fd = open(argv[2], O_RDWR | O_CLOEXEC | O_NOFOLLOW);
    if (fd < 0) return 3;
    struct flock lock = {.l_type = F_WRLCK, .l_whence = SEEK_SET};
    if (fcntl(fd, F_OFD_SETLK, &lock) < 0) {
        if (errno != EAGAIN && errno != EACCES) {
            perror("F_OFD_SETLK");
            return 4;
        }
        puts("busy");
    } else if (strcmp(argv[1], "hold") == 0) {
        if (argc != 4) return 5;
        int other = open(argv[2], O_RDONLY | O_CLOEXEC | O_NOFOLLOW);
        if (other < 0 || close(other) < 0) return 6;
        FILE *ready = fopen(argv[3], "w");
        if (ready == NULL || fclose(ready) != 0) return 7;
        (void)getchar();
    } else {
        puts("acquired");
    }
    return close(fd) == 0 ? 0 : 8;
}
"""


def output(command):
    return subprocess.check_output(command, text=True, timeout=15).strip()


def expect(label, actual, expected):
    if actual != expected:
        raise RuntimeError(f"{label}: expected {expected}, observed {actual}")
    print(f"{label}: {actual}", flush=True)


@contextlib.contextmanager
def holder(command, lock_file, ready_file):
    with subprocess.Popen(
        [*command, "hold", str(lock_file), str(ready_file)], stdin=subprocess.PIPE
    ) as process:
        try:
            deadline = time.monotonic() + 15
            while not ready_file.is_file():
                if process.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError("The fixture process did not acquire its lock.")
                time.sleep(0.02)
            yield process
        finally:
            process.stdin.close()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)


def record_probe(path):
    import fcntl

    with path.open("r+b") as file:
        try:
            fcntl.lockf(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as error:
            if error.errno in (errno.EAGAIN, errno.EACCES):
                return "busy"
            raise
        return "acquired"


def run(args, directory):
    if args.class_dir:
        classes = args.class_dir.resolve()
    else:
        classes = directory
        source = directory / "WorldLockFixture.java"
        source.write_text(JAVA, encoding="utf-8")
        subprocess.run(
            [args.javac, "--release", "17", "-d", str(classes), str(source)],
            check=True,
            timeout=20,
        )

    native_source = directory / "native_probe.rs"
    native_binary = directory / ("native_probe.exe" if os.name == "nt" else "native_probe")
    native_source.write_text(RUST, encoding="utf-8")
    subprocess.run([args.rustc, str(native_source), "-o", str(native_binary)], check=True, timeout=25)
    java = [args.java, "-cp", str(classes), "WorldLockFixture"]
    native = [str(native_binary)]
    world = directory / "synthetic-world"
    world.mkdir()
    lock_file = world / "session.lock"
    companion = world / "level.dat"
    companion.write_bytes(b"synthetic before")
    ready = directory / "java-ready"

    if sys.platform == "linux":
        ofd_source = directory / "ofd_probe.c"
        ofd_binary = directory / "ofd_probe"
        ofd_source.write_text(LINUX, encoding="utf-8")
        subprocess.run(
            [args.cc, "-Wall", "-Wextra", "-Werror", str(ofd_source), "-o", str(ofd_binary)],
            check=True,
            timeout=20,
        )
        ofd = [str(ofd_binary)]

    def probe(command, path=lock_file):
        return output([*command, "probe", str(path)])

    expect("missing lock file", probe(native), "unavailable")
    expect("missing check did not create a file", lock_file.exists(), False)
    lock_file.mkdir()
    expect("directory occupying the lock path", probe(native), "unavailable")
    lock_file.rmdir()
    lock_file.write_bytes(b"synthetic lock")
    if os.name == "posix":
        alias = world / "untrusted-link"
        alias.symlink_to(lock_file)
        expect("symlink fixture", probe(native, alias), "unavailable")
    expect("existing idle file, native", probe(native), "acquired")
    expect("existing idle file, Java", probe(java), "acquired")

    with holder(java, lock_file, ready) as process:
        expect("Java holder versus second Java", probe(java), "busy")
        expect("Java holder versus Rust standard lock", probe(native),
               "busy" if os.name == "nt" else "acquired")
        if os.name == "posix":
            expect("Java holder versus POSIX record lock", record_probe(lock_file), "busy")
            expect("Java holder versus Linux OFD record lock", probe(ofd), "busy")
        companion.write_bytes(b"synthetic after")
        expect("an independent file still changed during lock", companion.read_bytes(),
               b"synthetic after")
        process.kill()
        process.wait(timeout=5)
    expect("lock marker still exists after forced exit", lock_file.is_file(), True)
    expect("after forced exit, Java", probe(java), "acquired")
    expect("after forced exit, native", probe(native), "acquired")

    with holder(native, lock_file, directory / "native-ready"):
        expect("Rust holder versus Java", probe(java),
               "busy" if os.name == "nt" else "acquired")

    if sys.platform == "linux":
        import fcntl

        with lock_file.open("r+b") as file:
            fcntl.lockf(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
            expect("POSIX record holder versus Java", probe(java), "busy")
            with lock_file.open("rb"):
                pass
            expect("POSIX process record holder after independent close", probe(java), "acquired")
        with holder(ofd, lock_file, directory / "ofd-ready"):
            expect("Linux OFD holder after independent close", probe(java), "busy")
        expect("after OFD holder closes, Java", probe(java), "acquired")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--java", default="java", help="trusted Java 17 or later executable")
    parser.add_argument("--javac", default="javac", help="trusted Java 17 or later compiler")
    parser.add_argument("--cc", default="cc", help="C compiler for Linux OFD control")
    parser.add_argument("--rustc", default="rustc", help="Rust 1.89 or later compiler")
    parser.add_argument("--class-dir", type=Path, help="directory with the compiled fixture class")
    parser.add_argument("--compile-java", type=Path, help="write only the fixture class here")
    args = parser.parse_args()
    if args.compile_java:
        with tempfile.TemporaryDirectory(prefix="carbon-world-locks-java-") as scratch:
            source = Path(scratch) / "WorldLockFixture.java"
            source.write_text(JAVA, encoding="utf-8")
            args.compile_java.mkdir(parents=True, exist_ok=True)
            subprocess.run(
                [args.javac, "--release", "17", "-d", str(args.compile_java), str(source)],
                check=True,
                timeout=20,
            )
        return
    if os.name != "nt" and sys.platform != "linux":
        parser.error("The qualification matrix currently covers only Windows and Linux.")
    with tempfile.TemporaryDirectory(prefix="carbon-world-locks-") as scratch:
        run(args, Path(scratch))


if __name__ == "__main__":
    main()
