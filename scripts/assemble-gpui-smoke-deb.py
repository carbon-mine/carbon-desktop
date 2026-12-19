#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Assemble and inspect a disposable GPUI amd64 .deb. Never install or run it."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile


REPO = Path(__file__).resolve().parents[1]
TARGET = "x86_64-unknown-linux-gnu"
PACKAGE = "carbon-desktop-gpui-smoke"
EXE = "carbon-desktop-gpui"
DOC = f"usr/share/doc/{PACKAGE}"
# Use unique flat names for the portable stager. Copy bytes without conversion.
NOTICES = {
    "LICENSE": "LICENSE",
    "TERMS.md": "TERMS.md",
    "PRIVACY.md": "PRIVACY.md",
    "landscapes-NOTICE.md": "design-system/landscapes/NOTICE.md",
    "LICENSE.DiscoPanel-MIT": "design-system/inherited/LICENSE.DiscoPanel-MIT",
    "LICENSE.MPL-2.0": "design-system/inherited/LICENSE.MPL-2.0",
    "ibm-plex-mono-LICENSE": "design-system/inherited/fonts/ibm-plex-mono/LICENSE",
    "ibm-plex-sans-LICENSE": "design-system/inherited/fonts/ibm-plex-sans/LICENSE",
    "gpui-0.2.2.APACHE-2.0": "third_party/licenses/gpui-0.2.2.APACHE-2.0",
    "gpui-component-0.5.1.APACHE-2.0": "third_party/licenses/gpui-component-0.5.1.APACHE-2.0",
    "accesskit-LICENSE-APACHE": "third_party/accesskit/LICENSE-APACHE",
    "accesskit-LICENSE-MIT": "third_party/accesskit/LICENSE-MIT",
    "xattr-LICENSE-APACHE": "third_party/xattr-0.2.3/LICENSE-APACHE",
    "xattr-LICENSE-MIT": "third_party/xattr-0.2.3/LICENSE-MIT",
    "xattr-PATCH.md": "third_party/xattr-0.2.3/PATCH.md",
}


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def tool_env(work):
    # Derive dependencies from the host package database, without caller
    # overrides such as LD_LIBRARY_PATH, DPKG_ADMINDIR or a cross target.
    return {"LC_ALL": "C", "PATH": "/usr/bin:/bin", "TMPDIR": str(work)}


def run(work, *args):
    return subprocess.run(
        args, cwd=work, check=True, stdout=subprocess.PIPE, text=True, env=tool_env(work),
    ).stdout.strip()


def stage(work, args):
    aliases = work / "notices"
    aliases.mkdir()
    stage_dir = work / "stage"
    cmd = [sys.executable, REPO / "scripts/stage-gpui-review-directory.py",
           "--binary", args.binary.absolute(), "--target", args.expect_target,
           "--sha256", args.expect_sha256, "--source-revision", args.expect_revision,
           "--output", stage_dir]
    for name, relative in NOTICES.items():
        source = REPO / relative
        if source.is_symlink() or not source.is_file():
            raise ValueError(f"missing or linked notice: {relative}")
        (aliases / name).write_bytes(source.read_bytes())
        cmd.extend(["--notice", aliases / name])
    # Staging finishes with validate_review_directory against these external
    # expectations. Never derive the expected identity from review-manifest.json.
    run(work, *cmd)
    return stage_dir


def dependencies(work, binary):
    elf = run(work, "readelf", "-W", "-l", "-d", binary)
    if "Requesting program interpreter:" not in elf or "(NEEDED)" not in elf:
        raise ValueError("expected a dynamically linked Linux executable")
    # dpkg-shlibdeps requires a source package context. Never consult a
    # debian/shlibs.local or any substvars from the caller's checkout.
    (work / "debian").mkdir()
    (work / "debian/control").write_text(
        f"Source: {PACKAGE}\n\nPackage: {PACKAGE}\nArchitecture: amd64\n"
        "Description: Disposable Carbon Desktop smoke test\n"
    )
    result = run(work, "dpkg-shlibdeps", "-O", "-e" + str(binary))
    key, sep, value = result.partition("=")
    if key != "shlibs:Depends" or not sep or not value.strip() or len(result.splitlines()) != 1:
        raise ValueError("missing or unexpected dpkg-shlibdeps result")
    return value


def verify_archive(work, deb, flag, files):
    """Check each tar inventory without extracting files or buffering the ELF."""
    dirs = {parent.as_posix() for name in files for parent in Path(name).parents}
    remaining = dict(files)
    with subprocess.Popen(
        ["dpkg-deb", flag, deb], cwd=work, stdout=subprocess.PIPE, env=tool_env(work),
    ) as proc:
        with proc.stdout as stream, tarfile.open(fileobj=stream, mode="r|") as archive:
            for entry in archive:
                name = entry.name.removeprefix("./")
                if entry.uid != 0 or entry.gid != 0:
                    raise ValueError(f"non-root archive owner: {name}")
                if entry.isdir() and name in dirs and entry.mode == 0o755:
                    dirs.remove(name)
                elif entry.isfile() and name in remaining:
                    mode, sha = remaining.pop(name)
                    data = archive.extractfile(entry)
                    if entry.mode != mode or hashlib.file_digest(data, "sha256").hexdigest() != sha:
                        raise ValueError(f"wrong archive mode or bytes: {name}")
                else:
                    raise ValueError(f"unexpected archive entry or directory mode: {name}")
            # Drain padding before waiting for dpkg-deb.
            while stream.read(65536):
                pass
        if proc.wait() or dirs or remaining:
            raise ValueError(f"incomplete dpkg-deb inventory: {flag}")


def assemble(work, args):
    if run(work, "dpkg", "--print-architecture") != "amd64":
        raise ValueError("requires a native Debian amd64 package database")
    payload = stage(work, args)
    version = "0.0.0+smoke." + args.expect_revision[:12]
    filename = f"{PACKAGE}_{version}_amd64.deb"
    output = work.parent / filename
    if os.path.lexists(output):
        raise FileExistsError(f"output already exists: {filename}")

    root = work / "payload"
    for directory in (".", "DEBIAN", "usr", "usr/bin", "usr/share", "usr/share/doc",
                      DOC, f"{DOC}/notices"):
        (root / directory).mkdir()
        (root / directory).chmod(0o755)
    exe = f"usr/bin/{EXE}"
    manifest = "review-manifest.json"
    files = {exe: (0o755, args.expect_sha256),
             f"{DOC}/{manifest}": (0o644, digest(payload / manifest))}
    (payload / EXE).rename(root / exe)
    (payload / manifest).rename(root / DOC / manifest)
    for name, relative in NOTICES.items():
        path = f"{DOC}/notices/{name}"
        (payload / name).rename(root / path)
        files[path] = (0o644, digest(REPO / relative))
    payload.rmdir()  # No unaccounted staged entries.

    depends = dependencies(work, root / exe)
    control = root / "DEBIAN/control"
    control.write_text(
        f"Package: {PACKAGE}\nVersion: {version}\nArchitecture: amd64\n"
        "Maintainer: Carbon Desktop Smoke <smoke@example.invalid>\n"
        f"Depends: {depends}\nDescription: Disposable GPUI smoke fixture (unsigned)\n"
    )
    control.chmod(0o644)
    deb = work / filename
    run(work, "dpkg-deb", "--root-owner-group", "-Zgzip", "-z1", "--build", root, deb)
    verify_archive(work, deb, "--ctrl-tarfile", {"control": (0o644, digest(control))})
    verify_archive(work, deb, "--fsys-tarfile", files)
    receipt = {"filename": filename, "sha256": digest(deb), "depends": depends,
               "revision": args.expect_revision, "target": TARGET, "binary_sha256": args.expect_sha256}
    os.link(deb, output)  # Expose only a complete, checked archive. Never overwrite.
    return receipt


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--expect-sha256", required=True)
    parser.add_argument("--expect-revision", required=True)
    parser.add_argument("--expect-target", required=True, choices=[TARGET])
    parser.add_argument("--output-dir", required=True)
    args = parser.parse_args()
    if sys.platform != "linux" or os.geteuid() == 0:
        parser.error("run on Linux as an unprivileged user")
    parent = Path(args.output_dir).absolute()
    if not args.output_dir.strip() or not parent.is_dir() or parent != parent.resolve():
        parser.error("use an existing trusted output directory without links or '..'")
    try:
        with tempfile.TemporaryDirectory(dir=parent) as scratch:
            print(json.dumps(assemble(Path(scratch), args)))
    except (ValueError, OSError, subprocess.CalledProcessError, tarfile.TarError) as error:
        sys.exit(f"assembly failed: {error}")


if __name__ == "__main__":
    main()
