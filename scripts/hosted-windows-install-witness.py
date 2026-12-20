#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Manual CDESK-64 ordinary Windows x64 reopen. Never ship or merge this branch."""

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


def profile_helper(work, local, profile_id):
    # This example belongs only to the evidence checkout. A and B have
    # already been packaged from their own clean sources and inspected.
    target = work / "target"
    subprocess.run(["cargo", "build", "--locked", "-p", "carbon-profiles",
                    "--example", "reopen_witness", "--target-dir", str(target)],
                   cwd=SCRIPTS.parent, check=True, timeout=600)
    helper = target / PAYLOAD["TARGET"] / "debug/examples/reopen_witness.exe"
    require(helper.is_file() and not helper.is_symlink(), "missing evidence helper")
    env = {key: os.environ[key] for key in ("SystemRoot", "WITNESS_MODE", "HOST_ENVIRONMENT")}
    env.update(LOCALAPPDATA=str(local), RUNNER_TEMP=str(work.parent),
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
                            WITNESS_MODE=os.environ["WITNESS_MODE"])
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

    for package in packages:
        print(f"BEGIN {package.label}: {SOURCES[package.label]} at the same app path")
        cycle(work, roots, package, local, roaming, retained, tag)


def cycle(work, roots, package, local, roaming, retained, tag):
    label, expected, nonce, setup_digest, setup_id = package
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
    # Only our two NSIS children receive the recipe's matching per-run opt-in.
    nsis_env = dict(env, RUNNER_TEMP=str(work.parent), CARBON_DISPOSABLE_INSTALL_ID=nonce)
    app = work / "app"
    source, setup = work / label / "setup.nsis", work / f"setup-{label}.exe"
    retained("before setup")
    absent(setup)
    current, measured = fingerprint(source)
    require(current == setup_id and measured["sha256"] == setup_digest, "setup changed after inspection")
    source.rename(setup)  # Windows refuses an existing destination.
    require(fingerprint(setup) == (setup_id, measured), "setup changed before start")
    absent(app)
    print("BEGIN silent setup with verified archive")
    subprocess.run([setup, "/S"], check=True, cwd=cwd, env=nsis_env,
                   stdin=subprocess.DEVNULL, timeout=180)
    retained("after setup (exit 0)")
    app_id, files = inventory(app, expected)
    print("PASS installed 17 exact staged files and exact preflight helper")

    env["GPUI_DISABLE_DIRECT_COMPOSITION"] = "1"
    observe_installed(app / EXE, cwd, launch, env, tag)
    retained("after ordinary installed launch and bounded process shutdown")
    require(inventory(app, expected) == (app_id, files), "installed identity changed before uninstall")

    # NSIS _?= must be last and unquoted. It disables the temporary self-copy;
    # wait for this exact helper, then remove only the verified helper itself.
    helper = app / HELPER
    print("BEGIN in-place silent uninstall")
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


def prepare(work, roots, tools, label, revision):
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
    nonce, digest, helper = PREFLIGHT["inspect"](folder, *tools, stage, entries, runtime=work)
    require(directory_ids(roots) == roots, "scratch changed during inspection")
    return Package(label, {**entries, HELPER: helper}, nonce, digest, identity(folder / "setup.nsis"))


def verify_pair(packages):
    a, b = packages
    require((a.label, b.label) == ("A", "B") and a.nonce != b.nonce and a.digest != b.digest
            and all(a.expected[name]["sha256"] != b.expected[name]["sha256"]
                    for name in (EXE, PAYLOAD["MANIFEST"], HELPER)),
            "expected distinct A and B binaries, manifests, setups, nonces and helpers")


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
    require(mode in ("inspect", "reopen-library"), "refusing unexpected mode")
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
    packages = [prepare(work, roots, tools, label, sha) for label, sha in SOURCES.items()]
    verify_pair(packages)
    if mode == "inspect":
        print("PASS both package inspections only. No setup, GPUI or uninstaller ran.")
        return
    require(shutil.disk_usage(work).free > max(sum(e["size"] for e in p.expected.values())
                                              for p in packages), "insufficient install scratch")
    exercise(work, roots, packages)
    print("PASS ordinary synthetic library reopened in both installed builds. "
          "No Minecraft load, upgrade, standard-user, physical or release claim.")


if __name__ == "__main__":
    main()
