#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Inspect an inert archive of the locked native GPUI build. Evidence only."""

import hashlib
import json
import mmap
import os
from pathlib import Path
import re
import runpy
import stat
import sys
import tempfile


SCRIPTS = Path(__file__).resolve().parent
REPO = SCRIPTS.parent
EVIDENCE_BRANCH = "refs/heads/codex/cdesk64-windows-gpui-payload-evidence"
TARGET = "x86_64-pc-windows-msvc"
EXE = "carbon-desktop-gpui.exe"
MANIFEST = "review-manifest.json"
MAX_BYTES = 1024**3

# Reuse the qualified pins and the established development notice inventory.
NSIS = runpy.run_path(str(SCRIPTS / "qualify-windows-nsis.py"))
NOTICES = runpy.run_path(str(SCRIPTS / "assemble-gpui-smoke-deb.py"))["NOTICES"]
command = NSIS["command"]
require = NSIS["require"]

# Non-solid, uncompressed control for the compressed GPUI extraction mismatch.
# https://nsis.sourceforge.io/Reference/SetCompress
ARCHIVE_SCRIPT = """
Unicode true
Name "Carbon Desktop GPUI archive evidence"
OutFile "payload.nsis"
RequestExecutionLevel user
SetCompressor /FINAL zlib
SetCompress off
SetDatablockOptimize off
SetDateSave off
Function .onInit
  Abort
FunctionEnd
Section
  Abort
{files}
SectionEnd
"""


def entries(folder):
    inventory = {}
    for path in folder.iterdir():
        meta = path.lstat()
        require(stat.S_ISREG(meta.st_mode)
                and not (meta.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT)
                and 0 < meta.st_size <= MAX_BYTES, f"invalid entry: {path.name!r}")
        with path.open("rb") as stream:
            inventory[path.name] = {"size": meta.st_size,
                                    "sha256": hashlib.file_digest(stream, "sha256").hexdigest()}
    return inventory


def verify_names(names, expected):
    # Keeping the list catches duplicate entries before extraction overwrites anything.
    require(sorted(names) == sorted(expected), "archive entry inventory differs from stage")


def verify_inventory(label, expected, observed):
    mismatches = {
        name: {"expected": expected.get(name), "observed": observed.get(name)}
        for name in sorted(expected.keys() | observed.keys())
        if expected.get(name) != observed.get(name)
    }
    require(not mismatches, f"{label}: {json.dumps(mismatches, sort_keys=True, ensure_ascii=True)}")


def stage_payload(work, binary, revision):
    with binary.open("rb") as stream:
        binary_digest = hashlib.file_digest(stream, "sha256").hexdigest()
    aliases = work / "notices"
    aliases.mkdir()
    stage = work / "stage"
    args = [sys.executable, "-I", "-B", SCRIPTS / "stage-gpui-review-directory.py",
            "--binary", binary, "--target", TARGET, "--sha256", binary_digest,
            "--source-revision", revision, "--output", stage]
    for name, relative in NOTICES.items():
        source = REPO / relative
        require(source.is_file() and not source.is_symlink(), f"invalid notice: {relative}")
        alias = aliases / name
        alias.write_bytes(source.read_bytes())
        args.extend(["--notice", alias])
    command(work, *args, timeout=180)
    inventory = entries(stage)
    verify_names(list(inventory), [EXE, MANIFEST, *NOTICES])
    require(inventory[EXE]["sha256"] == binary_digest, "staged GPUI executable digest differs")
    require(sum(entry["size"] for entry in inventory.values()) <= MAX_BYTES,
            "staged payload exceeds 1 GiB")
    return stage, inventory


def inspect_archive(work, compiler, inspector, stage, expected):
    # Control files stay outside the staged payload directory.
    recipe = work / "payload.nsi"
    files = "\n".join(f'  File "stage\\{name}"' for name in sorted(expected))
    recipe.write_text(ARCHIVE_SCRIPT.format(files=files), encoding="ascii")
    command(work, compiler, "/NOCONFIG", "/WX", "/V2", recipe.name, timeout=240)
    archive = work / "payload.nsis"
    require(0 < archive.stat().st_size <= MAX_BYTES, "unexpected archive size")
    listing = command(work, inspector, "l", "-tNsis", "-slt", "-ba", "-sccUTF-8", archive, timeout=120)
    names = [line[7:] for line in listing.splitlines() if line.startswith("Path = ")]
    verify_names(names, expected)
    extracted = work / "extracted"
    extracted.mkdir()
    command(work, inspector, "x", "-tNsis", "-y", f"-o{extracted}", archive, timeout=240)
    actual = entries(extracted)
    verify_inventory("extracted payload differs from verified stage", expected, actual)
    verify_inventory("verified stage changed during archive inspection", expected, entries(stage))
    with archive.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def verify_embedded_shaders(binary):
    bindings = list((binary.parent / "build").glob("gpui-*/out/shaders_bytes.rs"))
    require(len(bindings) == 1, "expected one emitted GPUI shader binding")
    source = bindings[0].read_text(encoding="utf-8")
    definitions = re.findall(r"^const ([A-Z_]+_(?:VERTEX|FRAGMENT)_BYTES): &\[u8\] = &\[(.*?)\];",
                             source, re.MULTILINE | re.DOTALL)
    require(len(definitions) == 16 and len({name for name, _ in definitions}) == 16,
            "expected sixteen named GPUI shader definitions")
    with binary.open("rb") as stream, mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as image:
        for name, numbers in definitions:
            bytecode = bytes(int(value) for value in numbers.split(",") if value.strip())
            require(bytecode.startswith(b"DXBC") and image.find(bytecode) >= 0,
                    f"compiled shader missing from the GPUI PE: {name}")
    return len(definitions)


def main():
    for key, expected in {
        "GITHUB_ACTIONS": "true", "GITHUB_EVENT_NAME": "workflow_dispatch",
        "GITHUB_REPOSITORY": "carbon-mine/carbon-desktop",
        "GITHUB_REF": EVIDENCE_BRANCH, "HOST_ENVIRONMENT": "github-hosted",
        "RUNNER_OS": "Windows", "RUNNER_ARCH": "X64",
    }.items():
        require(os.environ.get(key) == expected, f"refuse unexpected {key}")
    revision = os.environ["GITHUB_SHA"]
    binary = REPO / "target" / TARGET / "debug" / EXE
    require(binary.is_file() and not binary.is_symlink() and 0 < binary.stat().st_size <= MAX_BYTES,
            "missing or invalid locked GPUI executable")
    shaders = verify_embedded_shaders(binary)
    with tempfile.TemporaryDirectory(dir=os.environ["RUNNER_TEMP"]) as scratch:
        work = Path(scratch)
        stage, inventory = stage_payload(work, binary, revision)
        archive_digest = inspect_archive(work, *NSIS["tools"](work), stage, inventory)
    print(json.dumps({"revision": revision, "target": TARGET,
                      "archive_sha256": archive_digest, "archive_compression": "none",
                      "embedded_shader_count": shaders,
                      "entries": inventory}, sort_keys=True))
    print("PASS locked GPUI payload uncompressed archive inspection. No installer or game was executed.")


if __name__ == "__main__":
    main()
