#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Evidence branch only. Inspect three text files, never run an installer."""

import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import tempfile
import zipfile


# SourceForge publishes the ZIP hash at
# https://sourceforge.net/projects/nsis/files/NSIS%203/3.13/nsis-3.13.zip/download
# Tool and zlib stub terms: https://nsis.sourceforge.io/License
NSIS_URL = "https://downloads.sourceforge.net/project/nsis/NSIS%203/3.13/nsis-3.13.zip"
NSIS_SHA = "ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8"
# https://github.com/ip7z/7zip/releases/expanded_assets/26.06
# The inspector stays in scratch. See https://www.7-zip.org/license.txt
SEVEN = "https://github.com/ip7z/7zip/releases/download/26.06/"
REDUCED_SHA = "e80db2dad715a6c5adabe292d31ed54e11f4e9b99ca349827b50573b175891bc"
FULL_SHA = "9b697f65ecc2d9b0152f5ee96d72dde522a7827690349d9307935dacf40f42ec"

FIXTURE = {
    "fixture.txt": b"CDESK-64 synthetic text only\n",
    "notice-a.txt": b"duplicate synthetic notice\n",
    "notice-b.txt": b"duplicate synthetic notice\n",
}
# File directives give the inspector real data blocks. Abort before the section
# and again before any file instruction. No installer actions are exercised.
SCRIPT = r"""
Unicode true
Name "Carbon Desktop archive inspection fixture"
OutFile "fixture.nsis"
RequestExecutionLevel user
SetCompressor /FINAL zlib
SetDatablockOptimize off
SetDateSave off
Function .onInit
  Abort
FunctionEnd
Section
  Abort
  File "fixture.txt"
  File "notice-a.txt"
  File "notice-b.txt"
SectionEnd
"""


def digest(data):
    return hashlib.sha256(data).hexdigest()


def require(condition, detail):
    if not condition:
        raise RuntimeError(detail)


def command(work, program, *args, timeout=45):
    system = Path(os.environ["SystemRoot"])
    env = {"SystemRoot": str(system), "PATH": str(system / "System32"),
           "TEMP": str(work), "TMP": str(work)}
    return subprocess.check_output(
        [program, *args], cwd=work, env=env, stdin=subprocess.DEVNULL,
        text=True, encoding="utf-8", timeout=timeout,
    )


def fetch(work, url, name, expected):
    dest = work / name
    curl = Path(os.environ["SystemRoot"]) / "System32/curl.exe"
    command(work, curl, "-q", "--fail", "--silent", "--show-error", "--location",
            "--proto", "=https", "--proto-redir", "=https", "--max-redirs", "6",
            "--max-filesize", "6000000", "--connect-timeout", "15", "--max-time", "50",
            "--retry", "1", "--output", dest, url, timeout=120)
    actual = digest(dest.read_bytes())
    require(actual == expected, f"{name} SHA-256 mismatch: {actual}")
    print(f"Verified {url} sha256={actual}")
    return dest


def tools(work):
    archive = fetch(work, NSIS_URL, "nsis.zip", NSIS_SHA)
    bootstrap = fetch(work, SEVEN + "7zr.exe", "7zr.exe", REDUCED_SHA)
    # The vendor self-extractor is input data for 7zr, never a command.
    vendor = fetch(work, SEVEN + "7z2606-x64.exe", "vendor.bin", FULL_SHA)
    with zipfile.ZipFile(archive) as source:
        source.extractall(work / "compiler")
    compiler = work / "compiler/nsis-3.13/makensis.exe"
    version = command(work, compiler, "/VERSION").strip()
    require(re.match(r"^v?3\.13\b", version), f"unexpected NSIS compiler version: {version!r}")
    print(f"NSIS {version} compiler sha256={digest(compiler.read_bytes())}")

    directory = work / "inspector"
    directory.mkdir()
    command(work, bootstrap, "x", "-t7z", "-y", f"-o{directory}", vendor,
            "7z.exe", "7z.dll", "License.txt")
    inspector = directory / "7z.exe"
    library = directory / "7z.dll"
    require(inspector.is_file() and library.is_file(), "missing full inspector")
    info = command(work, inspector, "i", "-sccUTF-8")
    require("7-Zip 26.06 (x64)" in info and re.search(r"\bNsis\b", info, re.I),
            "expected full x64 7-Zip 26.06 with NSIS support")
    print(f"7-Zip 26.06 x64 sha256={digest(inspector.read_bytes())} "
          f"7z.dll sha256={digest(library.read_bytes())}")
    return compiler, inspector


def verify_names(names):
    # Compare lists to retain duplicates. The pinned NSIS reader removes the
    # standard $INSTDIR prefix, leaving only the three exact flat names.
    if sorted(names) != sorted(FIXTURE):
        raise ValueError(f"unexpected fixture inventory: {names!r}")


def verify_bytes(actual):
    verify_names(actual)
    for name, data in FIXTURE.items():
        if actual[name] != digest(data):
            raise ValueError(f"fixture digest mismatch: {name}")


def expect_refusal(check, invalid):
    try:
        check(invalid)
    except ValueError as error:
        print(f"PASS rejection: {error}")
        return
    raise RuntimeError("negative fixture was accepted")


def inspect(work, compiler, inspector):
    stage = work / "stage"
    stage.mkdir()
    for name, data in FIXTURE.items():
        (stage / name).write_bytes(data)
    (stage / "fixture.nsi").write_text(SCRIPT, encoding="ascii")
    command(stage, compiler, "/NOCONFIG", "/WX", "/V2", "fixture.nsi")
    archive = stage / "fixture.nsis"
    require(0 < archive.stat().st_size <= 1024 * 1024, "unexpected fixture size")
    listing = command(work, inspector, "l", "-tNsis", "-slt", "-ba", "-sccUTF-8", archive)
    names = [line[7:] for line in listing.splitlines() if line.startswith("Path = ")]
    verify_names(names)
    extracted = work / "extracted"
    extracted.mkdir()
    command(work, inspector, "x", "-tNsis", "-y", f"-o{extracted}", archive)
    verify_names([path.name for path in extracted.iterdir()])
    actual = {}
    for path in extracted.iterdir():
        meta = path.lstat()
        require(stat.S_ISREG(meta.st_mode)
                and not (meta.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT)
                and meta.st_size == len(FIXTURE[path.name]), "unexpected fixture entry type or size")
        actual[path.name] = digest(path.read_bytes())
    verify_bytes(actual)
    expect_refusal(verify_names, names + ["unexpected.txt"])
    expect_refusal(verify_names, names + [names[0]])
    expect_refusal(verify_bytes, {**actual, "notice-b.txt": digest(b"changed\n")})
    print(json.dumps({"fixture_sha256": digest(archive.read_bytes()), "entries": actual}, sort_keys=True))


if __name__ == "__main__":
    for key, expected in {
        "GITHUB_ACTIONS": "true", "GITHUB_EVENT_NAME": "workflow_dispatch",
        "GITHUB_REPOSITORY": "carbon-mine/carbon-desktop",
        "GITHUB_REF": "refs/heads/codex/cdesk64-windows-nsis-evidence",
        "HOST_ENVIRONMENT": "github-hosted", "RUNNER_OS": "Windows", "RUNNER_ARCH": "X64",
    }.items():
        require(os.environ.get(key) == expected, f"refuse unexpected {key}")
    with tempfile.TemporaryDirectory(dir=os.environ["RUNNER_TEMP"]) as scratch:
        root = Path(scratch)
        inspect(root, *tools(root))
    print("PASS synthetic archive inspection only. No GPUI payload or installation tested.")
