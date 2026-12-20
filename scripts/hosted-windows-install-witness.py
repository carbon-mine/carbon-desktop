#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Manual CDESK-64 Windows x64 overwrite rehearsal. Never ship or merge this branch."""

from contextlib import contextmanager, nullcontext
import ctypes
from ctypes import wintypes
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import shutil
import stat
import subprocess
import tempfile
import time
import uuid
from typing import NamedTuple


SCRIPTS = Path(__file__).resolve().parent
PREFLIGHT = runpy.run_path(str(SCRIPTS / "inspect-windows-setup.py"))
PAYLOAD = PREFLIGHT["PAYLOAD"]
HELPER = PREFLIGHT["HELPER"]
EXE = PAYLOAD["EXE"]
require = PAYLOAD["require"]
SOURCES = {
    "A": "a156bdaf920b94aa35bc9647d1ab7958068e2db4",
    "B": "d1f8f4d403a219977ae0050490392afcbdb4d45c",
}


class Package(NamedTuple):
    label: str
    expected: dict
    nonce: str
    digest: str
    setup_id: tuple
    replacement: bool


def identity(path, *, directory=False):
    info = path.lstat()
    require(not info.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT and info.st_ino,
            "linked or unidentified path in scratch")
    if directory:
        require(stat.S_ISDIR(info.st_mode), "expected scratch directory")
    else:
        require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1
                and 0 < info.st_size <= PAYLOAD["MAX_BYTES"], "unexpected file in scratch")
    return info.st_dev, info.st_ino


def fingerprint(path):
    before = identity(path)
    with path.open("rb") as stream:
        size = os.fstat(stream.fileno()).st_size
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    require(before == identity(path), "file changed while measuring")
    return before, {"size": size, "sha256": digest}


def absent(path):
    try:
        path.lstat()
    except FileNotFoundError:
        return
    raise RuntimeError("expected an absent witness destination")


def directory_ids(paths):
    # In parent-first order, never descend through a reparse point.
    return {p: identity(p, directory=True) for p in paths}


def inventory(app, expected):
    directory = identity(app, directory=True)
    PAYLOAD["verify_names"]([entry.name for entry in app.iterdir()], expected)
    files = {name: fingerprint(app / name) for name in expected}
    PAYLOAD["verify_inventory"]("installed inventory differs", expected,
                                {name: data for name, (_, data) in files.items()})
    return directory, {name: key for name, (key, _) in files.items()}


@contextmanager
def open_install_entry(path, *, directory):
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    create = kernel.CreateFileW
    create.argtypes = (wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, wintypes.LPVOID,
                       wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE)
    create.restype = wintypes.HANDLE
    info = kernel.GetFileInformationByHandleEx
    info.argtypes = (wintypes.HANDLE, ctypes.c_int, wintypes.LPVOID, wintypes.DWORD)
    info.restype = wintypes.BOOL
    close = kernel.CloseHandle
    close.argtypes = (wintypes.HANDLE,)
    close.restype = wintypes.BOOL

    # OPEN_EXISTING with OPEN_REPARSE_POINT, and BACKUP_SEMANTICS for a directory.
    # The directory handle withholds share-delete through setup. A predecessor file
    # must first open for read/write with no sharing to screen for locks, but must
    # be released for NSIS. Only our bounded children write this private VM tree.
    access, sharing = (0x80, 0x3) if directory else (0xC0000000, 0)
    flags = 0x00200000 | (0x02000000 if directory else 0)
    handle = create(str(path), access, sharing, None, 3, flags, None)
    require(handle != ctypes.c_void_p(-1).value, f"predecessor entry unavailable, Win32 {ctypes.get_last_error()}")
    try:
        attributes = (wintypes.DWORD * 2)()
        require(info(handle, 9, ctypes.byref(attributes), ctypes.sizeof(attributes))
                and not attributes[0] & stat.FILE_ATTRIBUTE_REPARSE_POINT
                and bool(attributes[0] & stat.FILE_ATTRIBUTE_DIRECTORY) == directory,
                "unexpected open predecessor entry type")
        yield
    finally:
        require(close(handle), "could not close predecessor entry handle")


def profile_helper(work, local, profile_id):
    # This example belongs only to the evidence checkout. A and B have
    # already been packaged from their own clean sources and inspected.
    target = work / "target"
    subprocess.run(["cargo", "build", "--locked", "-p", "carbon-profiles",
                    "--example", "reopen_witness", "--target-dir", str(target)],
                   cwd=SCRIPTS.parent, check=True, timeout=600)
    helper = target / PAYLOAD["TARGET"] / "debug/examples/reopen_witness.exe"
    require(helper.is_file() and not helper.is_symlink(), "missing evidence helper")
    env = {key: os.environ[key] for key in ("SystemRoot", "HOST_ENVIRONMENT")}
    # Reuse the existing guarded synthetic profile helper, with its narrower mode.
    env.update(WITNESS_MODE="reopen-library", LOCALAPPDATA=str(local), RUNNER_TEMP=str(work.parent),
               TEMP=str(work), TMP=str(work), PATH=str(Path(env["SystemRoot"]) / "System32"))

    def run(action):
        result = subprocess.run([helper, action, profile_id], cwd=work, env=env,
                                stdin=subprocess.DEVNULL, capture_output=True, timeout=20)
        require(result.returncode == 0 and result.stdout.strip() == f"PASS {action} {profile_id}".encode(),
                f"stored profile {action} failed")

    return run


def empty_marker(path):
    # Only the initialized marker and cooperative lock are legitimately empty.
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode) and info.st_size == 0 and info.st_nlink == 1
            and info.st_ino and not info.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT,
            "unexpected profile marker or lock")
    return info.st_dev, info.st_ino


def observe_installed(executable, cwd, launch, env, tag):
    ready = launch / "ready"
    absent(ready)
    pwsh = shutil.which("pwsh.exe")
    require(pwsh and Path(pwsh).is_absolute(), "missing PowerShell observer")
    child = subprocess.Popen([executable, "--ready-file", ready], env=env, cwd=cwd,
                             stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        deadline = time.monotonic() + 60
        while time.monotonic() < deadline:
            require(child.poll() is None, "installed launcher exited before readiness")
            if ready.exists() and ready.lstat().st_size:
                identity(ready)
                require(ready.stat().st_size < 100, "oversize readiness marker")
                if re.fullmatch(rb"CARBON_LIBRARY_READY [0-9]+\s*", ready.read_bytes()):
                    break
            time.sleep(0.1)
        else:
            raise TimeoutError("no ordinary populated frame")
        observer_env = dict(env, HOST_ENVIRONMENT=os.environ["HOST_ENVIRONMENT"],
                            WITNESS_MODE="reopen-library")
        probe = subprocess.run(
            [pwsh, "-NoLogo", "-NoProfile", "-NonInteractive", "-File",
             SCRIPTS / "check-installed-library.ps1", "-LauncherId", str(child.pid), "-Tag", tag],
            cwd=cwd, env=observer_env, stdin=subprocess.DEVNULL, capture_output=True, timeout=85)
        receipt = probe.stdout.strip()
        if receipt in (b"FAIL window", b"FAIL home", b"FAIL library", b"FAIL world", b"FAIL settings"):
            print(receipt.decode("ascii"))
        require(probe.returncode == 0 and receipt == b"PASS stored library" and child.poll() is None,
                "ordinary installed UIA observation failed")
        print("PASS populated Home, selected Library instance, discovered save and persisted settings")
    finally:
        if child.poll() is None:
            child.terminate()
        child.wait(timeout=10)


def exercise(work, roots, packages):
    # Siblings of app, never under the package or a real user profile.
    profile = work / "profile"
    local, roaming = profile / "local", profile / "roaming"
    for path in (profile, local, roaming):
        path.mkdir()
    roots.update(directory_ids([profile, local, roaming]))
    library = local / "CarbonDesktopGpui/library-v1"
    profile_id = str(uuid.uuid4())
    tag = profile_id[:8]
    profile_operation = profile_helper(work, local, profile_id)
    require(directory_ids(roots) == roots, "scratch changed during helper build")
    absent(library.parent)
    profile_operation("seed")
    personal = library / "personal"
    game = library / "instances-v1" / profile_id / "game"
    files = {
        "index": personal / "profiles.json",
        "mode": personal / "library-mode.json",
        "options": game / "options.txt",
        "save": game / "saves" / f"Valley {tag}" / "level.dat",
    }
    parents = {p for path in files.values() for p in path.parents if p.is_relative_to(library.parent)}
    roots.update(directory_ids(sorted(parents, key=lambda p: len(p.parts))))
    markers = [personal / "initialized", personal / "profiles.lock"]
    marker_ids = [empty_marker(p) for p in markers]
    original = {name: fingerprint(path) for name, path in files.items()}
    require(files["save"].read_bytes() == b"synthetic world inventory only"
            and files["options"].read_bytes() == b"music:0.25\n", "wrong initial canary bytes")
    print(json.dumps({"synthetic_id": profile_id, "files": original}, sort_keys=True))

    def retained(boundary):
        require(directory_ids(roots) == roots, "scratch or data directory identity changed")
        absent(library / "account-client.json")
        for pending in ("profiles.next", "library-mode.next", "pack-import.json", "pack-import.next"):
            absent(personal / pending)
        require([empty_marker(p) for p in markers] == marker_ids, "profile marker identity changed")
        require({name: fingerprint(path) for name, path in files.items()} == original, "canary mismatch")
        profile_operation("verify")
        print(f"PASS {boundary}: stored profile, settings and save bytes and identities retained")

    a, b = packages
    with open_install_entry(work, directory=True):
        retained("with private scratch directory pinned")
        print(f"BEGIN A: {SOURCES['A']} at the private app path")
        a_state = cycle(work, roots, a, local, roaming, retained, tag, keep_installed=True)
        require(a_state is not None, "A install and shutdown receipt missing")
        print(f"BEGIN B: {SOURCES['B']} over installed A with its launcher stopped")
        cycle(work, roots, b, local, roaming, retained, tag, predecessor=(a.expected, a_state))


def cycle(work, roots, package, local, roaming, retained, tag, *, keep_installed=False, predecessor=None):
    label, expected, nonce, setup_digest, setup_id, replacement = package
    require((label == "A" and not replacement and keep_installed and predecessor is None)
            or (label == "B" and replacement and not keep_installed and predecessor is not None), "unexpected install phase")
    temp, launch, cwd = (work / f"{name}-{label}" for name in ("tmp", "launch", "cwd"))
    for path in (temp, launch, cwd):
        path.mkdir()
    roots.update(directory_ids([temp, launch, cwd]))
    system = Path(os.environ["SystemRoot"])
    env = {
        "SystemRoot": str(system), "WINDIR": str(system), "PATH": str(system / "System32"),
        "USERPROFILE": str(local.parent), "LOCALAPPDATA": str(local), "APPDATA": str(roaming),
        "TMP": str(temp), "TEMP": str(temp), "TMPDIR": str(temp),
    }
    # Only the NSIS children receive the recipe's matching per-run opt-in.
    nsis_env = dict(env, RUNNER_TEMP=str(work.parent), CARBON_DISPOSABLE_INSTALL_ID=nonce)
    app = work / "app"
    source, setup = work / label / "setup.nsis", work / f"setup-{label}.exe"
    retained("before setup")
    absent(setup)
    current, measured = fingerprint(source)
    require(current == setup_id and measured["sha256"] == setup_digest, "setup changed after inspection")
    source.rename(setup)  # Windows refuses an existing destination.
    require(fingerprint(setup) == (setup_id, measured), "setup changed before start")
    if predecessor is None:
        absent(app)
    with open_install_entry(app, directory=True) if predecessor else nullcontext():
        setup_env = dict(nsis_env)
        if predecessor is not None:
            a_expected, a_state = predecessor
            require(expected.keys() == a_expected.keys(), "replacement entry sets differ")
            require(inventory(app, a_expected) == a_state, "exact stopped A predecessor required")
            for name in a_expected:
                with open_install_entry(app / name, directory=False):
                    pass  # An exclusive read/write open must succeed for every A file.
            retained("before replacing the pinned A installation")
            require(inventory(app, a_expected) == a_state, "predecessor changed before B setup")
            setup_env["CARBON_DISPOSABLE_REPLACEMENT_ID"] = nonce
        require(fingerprint(setup) == (setup_id, measured), "setup changed before process creation")
        print("BEGIN silent setup with verified archive")
        subprocess.run([setup, "/S"], check=True, cwd=cwd, env=setup_env,
                       stdin=subprocess.DEVNULL, timeout=180)
        retained("after setup (exit 0)")
        app_id, files = inventory(app, expected)
        if predecessor is not None:
            require(app_id == a_state[0], "B must retain the exact A application directory")
            print("PASS B replaced A in the same directory without uninstalling A")
        print("PASS installed 17 exact staged files and exact preflight helper")
        env["GPUI_DISABLE_DIRECT_COMPOSITION"] = "1"
        observe_installed(app / EXE, cwd, launch, env, tag)
        retained("after ordinary installed launch and bounded process shutdown")
        require(inventory(app, expected) == (app_id, files), "installed identity changed after launch")
    if keep_installed:
        return app_id, files

    # NSIS _?= must be last and unquoted. It disables the temporary self-copy;
    # wait for this exact helper, then remove only the verified helper itself.
    helper = app / HELPER
    with open_install_entry(app, directory=True):
        require(inventory(app, expected) == (app_id, files), "B changed before uninstall")
        print("BEGIN in-place silent B-only uninstall")
        subprocess.run([helper, "/S", f"_?={app}"], check=True, cwd=cwd, env=nsis_env,
                       stdin=subprocess.DEVNULL, timeout=90)
        retained("after uninstall (exit 0)")
        require(inventory(app, {HELPER: expected[HELPER]}) == (app_id, {HELPER: files[HELPER]}),
                "unexpected survivor identity after uninstall")
        helper.unlink()
    require(identity(app, directory=True) == app_id, "application directory changed")
    app.rmdir()
    absent(app)
    retained("after removal of helper and empty app directory")


def verify_source(source, revision):
    def git(*args):
        return subprocess.check_output(["git", *args], cwd=source, timeout=60, text=True).strip()

    require(Path(git("rev-parse", "--show-toplevel")) == source
            and git("rev-parse", "HEAD") == revision
            and not git("status", "--porcelain"), "wrong or dirty source checkout")


def build(work, source, revision):
    # Share dependencies only. Require a fresh launcher build from this
    # checkout and stage its bytes before the next build can overwrite them.
    verify_source(source, revision)
    target = work / "target"
    binary = target / PAYLOAD["TARGET"] / "debug" / EXE
    manifest = source / "crates/gpui-launcher/Cargo.toml"
    print(f"BEGIN locked {revision}, free bytes={shutil.disk_usage(work).free}")
    args = ["cargo", "--config", "profile.dev.package.gpui.debug-assertions=false",
            "--config", "profile.dev.package.gpui-component.debug-assertions=false",
            "build", "--locked", "-p", "carbon-desktop-gpui", "--target-dir", str(target),
            "--message-format=json-render-diagnostics"]
    result = subprocess.run(args, cwd=source, check=True, stdout=subprocess.PIPE, timeout=1800)
    records = [json.loads(line) for line in result.stdout.splitlines()]
    matches = [record for record in records if record.get("reason") == "compiler-artifact"
               and record.get("executable") and Path(record["executable"]) == binary]
    require(len(matches) == 1 and matches[0]["fresh"] is False
            and Path(matches[0]["manifest_path"]) == manifest,
            "expected a fresh executable from this GPUI source")
    verify_source(source, revision)
    require(binary.is_file() and not binary.is_symlink()
            and 0 < binary.stat().st_size <= PAYLOAD["MAX_BYTES"], "unexpected GPUI executable")
    require(shutil.disk_usage(work).free > 3 * binary.stat().st_size,
            "insufficient scratch for stage, archive and extraction")
    return binary


def prepare(work, roots, tools, label, revision, *, replace=False):
    source = SCRIPTS.parent / f"source-{label}"
    binary = build(work, source, revision)
    shaders = PAYLOAD["verify_embedded_shaders"](binary)
    folder = work / label
    folder.mkdir()
    roots[folder] = identity(folder, directory=True)
    stage, entries = PAYLOAD["stage_payload"](folder, binary, revision)
    # The pinned stager reads witness-tree notices. Bind every alias to its
    # actual historical source too, even though both inventories are identical.
    for name, relative in PAYLOAD["NOTICES"].items():
        require(fingerprint(source / relative)[1] == entries[name], "source notice mismatch")
    print(json.dumps({"build": label, "source": revision, "witness": os.environ["GITHUB_SHA"],
                      "target": PAYLOAD["TARGET"], "embedded_shader_count": shaders,
                      "entries": entries}, sort_keys=True))
    nonce, digest, helper = PREFLIGHT["inspect"](folder, *tools, stage, entries, runtime=work, replace=replace)
    require(directory_ids(roots) == roots, "scratch changed during inspection")
    return Package(label, {**entries, HELPER: helper}, nonce, digest, identity(folder / "setup.nsis"), replace)


def verify_pair(packages):
    a, b = packages
    require((a.label, b.label) == ("A", "B") and a.nonce != b.nonce and a.digest != b.digest
            and a.expected.keys() == b.expected.keys()
            and all(a.expected[name]["sha256"] != b.expected[name]["sha256"]
                    for name in (EXE, PAYLOAD["MANIFEST"], HELPER)),
            "expected equal entry names and distinct A/B binaries, manifests, setups, nonces and helpers")


def main():
    for name, expected in {
        "GITHUB_ACTIONS": "true", "GITHUB_REPOSITORY": "carbon-mine/carbon-desktop",
        "GITHUB_EVENT_NAME": "workflow_dispatch", "GITHUB_REF": PREFLIGHT["BRANCH"],
        "HOST_ENVIRONMENT": "github-hosted", "RUNNER_OS": "Windows", "RUNNER_ARCH": "X64",
        "CARGO_BUILD_TARGET": PAYLOAD["TARGET"],
        "SOURCE_A": SOURCES["A"], "SOURCE_B": SOURCES["B"],
    }.items():
        require(os.environ.get(name) == expected, f"refusing unexpected {name}")
    mode = os.environ["WITNESS_MODE"]
    require(mode in ("inspect", "overwrite-closed-app"), "refusing unexpected mode")
    require("CARBON_MICROSOFT_CLIENT_ID" not in os.environ, "registration must be absent at build")
    revision = os.environ["GITHUB_SHA"]
    root = Path(os.environ["RUNNER_TEMP"])
    require(os.name == "nt" and re.fullmatch(r"[0-9a-f]{40}", revision)
            and root.is_absolute() and root.parent != root and ".." not in root.parts
            and re.fullmatch(r"[A-Za-z]:\\[A-Za-z0-9_.\\-]+", str(root)),
            "expected hosted Windows checkout and unquoted local scratch path")
    roots = directory_ids([*reversed(root.parents), root])
    require(root.resolve(strict=True) == root, "unexpected runner temp location")
    # No recursive teardown. On failure stop immediately and leave all
    # ambiguous state to hosted VM disposal. Nothing is uploaded.
    work = Path(tempfile.mkdtemp(prefix="carbon-preflight-", dir=root))
    require(work.parent == root, "unexpected scratch location")
    roots[work] = identity(work, directory=True)
    tools = PAYLOAD["NSIS"]["tools"](work)
    packages = [prepare(work, roots, tools, label, sha, replace=(label == "B" and mode == "overwrite-closed-app"))
                for label, sha in SOURCES.items()]
    verify_pair(packages)
    if mode == "inspect":
        print("PASS both package inspections only. No setup, GPUI or uninstaller ran.")
        return
    require(shutil.disk_usage(work).free > sum(e["size"] for p in packages for e in p.expected.values()),
            "insufficient overwrite scratch")
    exercise(work, roots, packages)
    print("PASS hosted unsigned closed-app overwrite, ordinary A/B library reopening and B-only removal. "
          "No stale-file, locked-write recovery, interruption, rollback, standard-user, physical or release claim.")


if __name__ == "__main__":
    main()
