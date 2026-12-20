#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Manual CDESK-64 hosted Windows x64 smoke. Never ship or merge this branch."""

import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import stat
import subprocess
import tempfile


SCRIPTS = Path(__file__).resolve().parent
PREFLIGHT = runpy.run_path(str(SCRIPTS / "inspect-windows-setup.py"))
PAYLOAD = PREFLIGHT["PAYLOAD"]
HELPER = PREFLIGHT["HELPER"]
EXE = PAYLOAD["EXE"]
require = PAYLOAD["require"]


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


def seed(library):
    # The startup probe opens a separate temporary comparison library.
    # Only byte and identity retention of these synthetic files is measured.
    game = library / "instances-v1/11111111-1111-4111-8111-111111111111/game"
    sentinels = {
        library / "personal/profiles.json": b'{"profiles":[],"fixture":"CDESK-64"}',
        game / "options.txt": b"music:0.25\n",
        game / "saves/Fixture/level.dat": b"CDESK-64 disposable save sentinel",
    }
    for path, data in sentinels.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("xb") as stream:
            stream.write(data)
    return sentinels


def exercise(work, roots, expected, nonce, setup_digest):
    # Siblings of app, never under the package or a real user profile.
    profile = work / "profile"
    local, roaming = profile / "local", profile / "roaming"
    temp, launch, cwd = work / "tmp", work / "launch", work / "cwd"
    for path in (profile, local, roaming, temp, launch, cwd):
        path.mkdir()
    library = local / "CarbonDesktopGpui/library-v1"
    sentinels = seed(library)
    parents = {p for path in sentinels for p in path.parents if p.is_relative_to(profile)}
    roots.update(directory_ids([*sorted(parents, key=lambda p: len(p.parts)), roaming, temp, launch, cwd]))
    original = {path: fingerprint(path) for path in sentinels}
    require(all(original[path][1]["sha256"] == hashlib.sha256(data).hexdigest()
                for path, data in sentinels.items()), "wrong initial canary bytes")

    def retained(boundary):
        require(directory_ids(roots) == roots, "scratch or data directory identity changed")
        require({path: fingerprint(path) for path in sentinels} == original, "canary mismatch")
        print(f"PASS {boundary}: synthetic profile, settings and save bytes and identities retained")

    system = Path(os.environ["SystemRoot"])
    env = {
        "SystemRoot": str(system), "WINDIR": str(system), "PATH": str(system / "System32"),
        "USERPROFILE": str(profile), "LOCALAPPDATA": str(local), "APPDATA": str(roaming),
        "TMP": str(temp), "TEMP": str(temp), "TMPDIR": str(temp),
    }
    # Only our two NSIS children receive the recipe's matching per-run opt-in.
    nsis_env = dict(env, RUNNER_TEMP=str(work.parent), CARBON_DISPOSABLE_INSTALL_ID=nonce)
    app = work / "app"
    source, setup = work / "setup.nsis", work / "setup.exe"
    retained("before setup")
    absent(setup)
    setup_id, measured = fingerprint(source)
    require(measured["sha256"] == setup_digest, "setup changed after inspection")
    source.rename(setup)  # Windows refuses an existing destination.
    require(fingerprint(setup) == (setup_id, measured), "setup changed before start")
    absent(app)
    print("BEGIN silent setup with verified archive")
    subprocess.run([setup, "/S"], check=True, cwd=cwd, env=nsis_env,
                   stdin=subprocess.DEVNULL, timeout=180)
    retained("after setup (exit 0)")
    app_id, files = inventory(app, expected)
    print("PASS installed 17 exact staged files and exact preflight helper")

    startup = runpy.run_path(str(SCRIPTS / "check-gpui-startup.py"))
    absent(launch / "ready")
    startup["observe"](str(app / EXE), str(launch), env, cwd=cwd)
    retained("after installed comparison launch and bounded process shutdown")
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


def main():
    for name, expected in {
        "GITHUB_ACTIONS": "true", "GITHUB_REPOSITORY": "carbon-mine/carbon-desktop",
        "GITHUB_EVENT_NAME": "workflow_dispatch", "GITHUB_REF": PREFLIGHT["BRANCH"],
        "HOST_ENVIRONMENT": "github-hosted", "RUNNER_OS": "Windows", "RUNNER_ARCH": "X64",
        "WITNESS_MODE": "install-launch-remove", "CARGO_BUILD_TARGET": PAYLOAD["TARGET"],
    }.items():
        require(os.environ.get(name) == expected, f"refusing unexpected {name}")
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
    binary = SCRIPTS.parent / "target" / PAYLOAD["TARGET"] / "debug" / EXE
    # Cargo may hard-link its own build output. Require single-link files in
    # the private installation, independently checked against the staged PE.
    require(binary.is_file() and not binary.is_symlink()
            and 0 < binary.stat().st_size <= PAYLOAD["MAX_BYTES"], "unexpected GPUI executable")
    shaders = PAYLOAD["verify_embedded_shaders"](binary)
    stage, inventory = PAYLOAD["stage_payload"](work, binary, revision)
    print(json.dumps({"revision": revision, "target": PAYLOAD["TARGET"],
                      "embedded_shader_count": shaders, "entries": inventory}, sort_keys=True))
    nonce, digest, helper = PREFLIGHT["inspect"](work, *PAYLOAD["NSIS"]["tools"](work), stage, inventory)
    require(directory_ids(roots) == roots, "scratch changed during inspection")
    exercise(work, roots, {**inventory, HELPER: helper}, nonce, digest)
    print("PASS hosted x64 unsigned install, disposable library launch and removal only. "
          "Standard-user, clean-machine, physical, upgrade and release checks remain open.")


if __name__ == "__main__":
    main()
