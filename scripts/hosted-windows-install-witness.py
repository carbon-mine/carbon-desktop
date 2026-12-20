#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Manual CDESK-64 hosted Windows x64 reinstall. Never ship or merge this branch."""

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


def exercise(work, roots, packages):
    # Siblings of app, never under the package or a real user profile.
    profile = work / "profile"
    local, roaming = profile / "local", profile / "roaming"
    for path in (profile, local, roaming):
        path.mkdir()
    library = local / "CarbonDesktopGpui/library-v1"
    sentinels = seed(library)
    parents = {p for path in sentinels for p in path.parents if p.is_relative_to(profile)}
    roots.update(directory_ids([*sorted(parents, key=lambda p: len(p.parts)), roaming]))
    original = {path: fingerprint(path) for path in sentinels}
    require(all(original[path][1]["sha256"] == hashlib.sha256(data).hexdigest()
                for path, data in sentinels.items()), "wrong initial canary bytes")

    def retained(boundary):
        require(directory_ids(roots) == roots, "scratch or data directory identity changed")
        require({path: fingerprint(path) for path in sentinels} == original, "canary mismatch")
        print(f"PASS {boundary}: synthetic profile, settings and save bytes and identities retained")

    for package in packages:
        print(f"BEGIN {package.label}: {SOURCES[package.label]} at the same app path")
        cycle(work, roots, package, local, roaming, retained)


def cycle(work, roots, package, local, roaming, retained):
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
    require(mode in ("inspect", "reinstall-retention"), "refusing unexpected mode")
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
    print("PASS hosted unsigned A removal and B reinstall with synthetic data retention. "
          "No stored library reopening, upgrade, standard-user, physical or release claim.")


if __name__ == "__main__":
    main()
