#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""CDESK-75 evidence branch only. Run on the disposable hosted VM, never locally."""

import hashlib
import json
import os
from pathlib import Path
import signal
import stat
import subprocess
import sys
import tempfile


PACKAGE = "carbon-desktop-gpui-smoke"
TARGET = "x86_64-unknown-linux-gnu"
EXE = Path("/usr/bin/carbon-desktop-gpui")
DOC = Path("/usr/share/doc") / PACKAGE


def require(ok, detail):
    if not ok:
        raise RuntimeError(detail)


def read(*command):
    return subprocess.check_output(command, text=True).strip()


def sha(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def assemble(private, revision, expected):
    version = "0.0.0+smoke." + revision[:12]
    binary = Path("target") / TARGET / "debug" / EXE.name
    require(sha(binary) == expected, "build digest changed")
    receipt = json.loads(read(
        sys.executable, "scripts/assemble-gpui-smoke-deb.py", "--binary", binary,
        "--expect-target", TARGET, "--expect-sha256", expected,
        "--expect-revision", revision, "--output-dir", private,
    ))
    deb = private / f"{PACKAGE}_{version}_amd64.deb"
    require(stat.S_ISREG(deb.lstat().st_mode), "expected a regular archive")
    require((receipt["filename"], receipt["revision"], receipt["target"], receipt["binary_sha256"])
            == (deb.name, revision, TARGET, expected), "assembler identity mismatch")
    fields = [read("dpkg-deb", "-f", deb, field)
              for field in ("Package", "Version", "Architecture", "Depends")]
    require(fields == [PACKAGE, version, "amd64", receipt["depends"]] and fields[-1],
            "unexpected package control metadata")
    require(sha(deb) == receipt["sha256"], "package digest differs from assembly receipt")
    # Keep the exact pre-install manifest for comparison without extracting a
    # second copy of the debug ELF. The assembler already checked both archives.
    with subprocess.Popen(["dpkg-deb", "--fsys-tarfile", deb], stdout=subprocess.PIPE) as archive:
        manifest = subprocess.check_output(
            ["tar", "-xOf", "-", f".{DOC}/review-manifest.json"], stdin=archive.stdout,
        )
        while archive.stdout.read(65536):  # Drain any trailing padding before waiting.
            pass
        require(archive.wait() == 0, "failed to read archived manifest")
    print("Checked assembly receipt", json.dumps(receipt))
    return deb, version, receipt["sha256"], manifest


def installed_status(version):
    # An absent package is different from a failed query. Reject other versions,
    # architectures and ambiguous database entries before attempting any removal.
    rows = read("dpkg-query", "-W", "--showformat=${Package}\t${Version}\t${Architecture}\t${Status}\n")
    matches = [row.split("\t") for row in rows.splitlines() if row.startswith(PACKAGE + "\t")]
    if not matches:
        return None
    require(len(matches) == 1 and matches[0][1:3] == [version, "amd64"],
            "refuse a different or ambiguous package identity")
    return matches[0][3]


def check_absent(version):
    require(installed_status(version) is None, "smoke package present")
    require(not os.path.lexists(EXE) and not os.path.lexists(DOC), "package paths occupied")
    owners = subprocess.run(["dpkg-query", "-S", EXE, DOC, f"{DOC}/*"], capture_output=True)
    require(owners.returncode == 1 and not owners.stdout, "package paths already claimed")


def verify_installed(version, expected, revision, archived_manifest):
    require(installed_status(version) == "install ok installed", "installation incomplete")
    manifest = DOC / "review-manifest.json"
    record = json.loads(archived_manifest)
    require((record["target"], record["source_revision"], record["binary"]["sha256"])
            == (TARGET, revision, expected), "installed manifest mismatch")
    files = {EXE: expected, manifest: hashlib.sha256(archived_manifest).hexdigest()}
    for notice in record["notices"]:
        name = notice["name"]
        require(Path(name).name == name, "expected flat notice name")
        files[DOC / "notices" / name] = notice["sha256"]
    require(DOC / "notices/landscapes-NOTICE.md" in files, "missing landscape notice")
    owned = {Path(line) for line in read("dpkg-query", "-L", PACKAGE).splitlines()}
    dirs = {parent for path in files for parent in path.parents}
    require(owned == files.keys() | dirs, "installed package inventory mismatch")
    for path, digest in files.items():
        info = path.lstat()
        mode = 0o755 if path == EXE else 0o644
        require(stat.S_ISREG(info.st_mode) and stat.S_IMODE(info.st_mode) == mode
                and info.st_uid == info.st_gid == 0 and sha(path) == digest,
                f"installed file mismatch: {path.name}")
    print(f"PASS installed {EXE} SHA-256 {expected}, {len(files)-2} notices and manifest")


def seed(private):
    # These are preservation sentinels, not a playable library. The harness
    # opens its own temporary comparison library under TMPDIR.
    library = private / "data/carbon-desktop-gpui/library-v1"
    game = library / "instances-v1/11111111-1111-4111-8111-111111111111/game"
    for path, value in (
        (library / "personal/profiles.json", b'{"profiles":[],"fixture":"CDESK-75"}'),
        (game / "options.txt", b"music:0.25\n"),
        (game / "saves/Fixture/level.dat", b"disposable CDESK-75 save sentinel"),
    ):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(value)
    return library


def snapshot(library):
    result = {}
    for path in [library, *library.rglob("*")]:
        info = path.lstat()
        require(stat.S_ISREG(info.st_mode) or stat.S_ISDIR(info.st_mode), "unexpected canary type")
        result[path] = (info.st_dev, info.st_ino, info.st_mode, info.st_uid, info.st_gid,
                        sha(path) if stat.S_ISREG(info.st_mode) else None)
    return result


def exercise(private):
    for name in ("home", "runtime", "tmp", "config", "cache", "evidence"):
        (private / name).mkdir(mode=0o700)
    service = private / "session-share/dbus-1/services/org.a11y.Bus.service"
    service.parent.mkdir(parents=True)
    service.write_text("[D-BUS Service]\nName=org.a11y.Bus\n"
                       "Exec=/usr/libexec/at-spi-bus-launcher --a11y=1 --screen-reader=1\n")
    icd = next(Path("/usr/share/vulkan/icd.d").glob("lvp_icd*.json"))
    env = dict(
        PATH="/usr/bin:/bin", LANG="C.UTF-8", HOME=private / "home", TMPDIR=private / "tmp",
        XDG_CONFIG_HOME=private / "config", XDG_CACHE_HOME=private / "cache",
        XDG_DATA_HOME=private / "data", XDG_RUNTIME_DIR=private / "runtime",
        XDG_DATA_DIRS=f"{private}/session-share:/usr/local/share:/usr/share",
        XDG_CURRENT_DESKTOP="XFCE", GDK_BACKEND="x11", GSETTINGS_BACKEND="memory",
        GTK_A11Y="atspi", VK_ICD_FILENAMES=icd, VK_DRIVER_FILES=icd,
        LIBGL_ALWAYS_SOFTWARE="1", GALLIUM_DRIVER="llvmpipe", MESA_LOADER_DRIVER_OVERRIDE="llvmpipe",
    )
    # Mirror Desktop CI's private X11 session. Only fixed harness milestones
    # leave this directory. Raw logs and accessibility trees stay disposable.
    log = private / "session.log"
    with log.open("wb") as output:
        completed = subprocess.run([
            "timeout", "--signal=TERM", "--kill-after=10", "300",
            "xvfb-run", "-a", "-s", "-screen 0 1280x900x24 -nolisten tcp -noreset",
            "dbus-run-session", "--", "bash", "-c", """
                set -euo pipefail
                openbox --sm-disable >/dev/null 2>&1 &
                wm=$!
                trap 'kill "$wm" 2>/dev/null || true' EXIT
                sleep 1
                kill -0 "$wm"
                python3 scripts/check-gpui-atspi.py "$1" "$2" --activate-x11
            """, "bash", EXE, private / "evidence",
        ], env=env, stdout=output, stderr=subprocess.STDOUT)
    with log.open("rb") as stream:
        stream.seek(max(0, log.stat().st_size - 65536))
        tail = stream.read()
    print(f"Virtual display AT-SPI exit {completed.returncode}")
    completed.check_returncode()
    require(b"PASS AT-SPI search and version-choice focus." in tail, "missing harness receipt")
    print("PASS installed GPUI virtual AT-SPI search, selection, creation, persistence and focus")


def witness(private):
    revision = os.environ["GITHUB_SHA"]
    require(read("git", "rev-parse", "HEAD") == revision, "wrong checkout")
    build = Path(os.environ["RUNNER_TEMP"]) / "cdesk75-build.sha256"
    expected = build.read_text().split()[0]
    deb, version, digest, manifest = assemble(private, revision, expected)
    library = seed(private)
    original = snapshot(library)
    print("Independent XDG canaries check file preservation only. "
          "AT-SPI uses a separate temporary library and does not reopen saved worlds.")

    def canaries(phase):
        require(snapshot(library) == original, f"library canaries changed {phase}")
        print(f"PASS profile, options and save canaries {phase}")

    check_absent(version)
    canaries("before installation")
    require(sha(deb) == digest, "package digest changed before installation")
    try:
        try:
            subprocess.run(["sudo", "-n", "/usr/bin/dpkg", "--install", deb], check=True)
        finally:
            canaries("after installation attempt")
        verify_installed(version, expected, revision, manifest)
        try:
            exercise(private)
        finally:
            canaries("after virtual session")
    finally:
        # The preflight proved absence. Include a failed configure or unpack
        # for this exact private identity. Never force removal or repair apt.
        try:
            state = installed_status(version)
            if state is not None:
                print(f"Removing owned {PACKAGE} {version} from state {state}")
                subprocess.run(["sudo", "-n", "/usr/bin/dpkg", "--purge", PACKAGE], check=True)
            check_absent(version)
            print("PASS package, executable and documentation absent")
        finally:
            canaries("after removal attempt")


if __name__ == "__main__":
    for key, expected_value in {
        "GITHUB_ACTIONS": "true", "GITHUB_EVENT_NAME": "workflow_dispatch",
        "GITHUB_REPOSITORY": "carbon-mine/carbon-desktop",
        "GITHUB_REF": "refs/heads/codex/cdesk75-hosted-package-evidence",
        "HOST_ENVIRONMENT": "github-hosted", "RUNNER_OS": "Linux", "RUNNER_ARCH": "X64",
        "CARGO_BUILD_TARGET": TARGET,
    }.items():
        require(os.environ.get(key) == expected_value, f"refuse unexpected {key}")
    require(os.geteuid() != 0 and read("dpkg", "--print-architecture") == "amd64",
            "requires an unprivileged hosted amd64 runner")
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    with tempfile.TemporaryDirectory(dir=os.environ["RUNNER_TEMP"]) as directory:
        witness(Path(directory))
    print("Hosted disposable evidence only. No speech, physical, clean-host, upgrade or release claim.")
