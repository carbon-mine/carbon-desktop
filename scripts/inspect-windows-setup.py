#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Hosted CDESK-64 evidence only. Compile and inspect, never run the outputs."""

import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import secrets
import tempfile


SCRIPTS = Path(__file__).resolve().parent
PAYLOAD = runpy.run_path(str(SCRIPTS / "qualify-windows-gpui-payload.py"))
command = PAYLOAD["command"]
require = PAYLOAD["require"]
BRANCH = "refs/heads/codex/cdesk64-windows-overwrite-witness"
HELPER = "Uninstall.exe"

# This script never executes a generated binary. The separate runtime witness
# checks ownership, paths, hashes and process exit. The helper
# expects an in-place silent uninstall and leaves its own file for the harness.
RECIPE = r"""
Unicode true
Name "Carbon Desktop disposable preflight"
OutFile "setup.nsis"
RequestExecutionLevel user
CRCCheck force
SetCompressor /FINAL zlib
SetDatablockOptimize off
SetDateSave off{allow_skip}
InstallDir "$EXEDIR\app"

Function .onInit
  IfSilent 0 refuse
  ReadEnvStr $0 "CARBON_DISPOSABLE_INSTALL_ID"
  StrCmpS $0 "{nonce}" 0 refuse
  ReadEnvStr $0 "RUNNER_TEMP"
  StrCmpS $0 "" refuse
  StrCmpS "$EXEDIR" "$0\{scratch}" 0 refuse
  StrCmpS "$INSTDIR" "$EXEDIR\app" 0 refuse
{destination_guard}
  Return
refuse:
  SetErrorLevel 1
  Abort
FunctionEnd

Section
  SetOverwrite {overwrite}
  ClearErrors
  SetOutPath "$INSTDIR"
  IfErrors failed
{files}
  IfErrors failed
  WriteUninstaller "$INSTDIR\{helper}"
  IfErrors failed done
failed:
  SetErrorLevel 1
  Abort
done:
SectionEnd

Function un.onInit
  IfSilent 0 refuse
  ReadEnvStr $0 "CARBON_DISPOSABLE_INSTALL_ID"
  StrCmpS $0 "{nonce}" 0 refuse
  ReadEnvStr $0 "RUNNER_TEMP"
  StrCmpS $0 "" refuse
  StrCmpS "$EXEDIR" "$0\{scratch}\app" 0 refuse
  StrCmpS "$INSTDIR" "$EXEDIR" 0 refuse
  Return
refuse:
  SetErrorLevel 1
  Abort
FunctionEnd

Section "Uninstall"
  ClearErrors
{deletes}
  IfErrors 0 done
  SetErrorLevel 1
  Abort
done:
SectionEnd
"""


def recipe(scratch, inventory, nonce, *, replace=False):
    names = sorted(inventory)
    require(re.fullmatch(r"[0-9a-f]{32}", nonce), "unexpected witness ID")
    require(re.fullmatch(r"carbon-preflight-[a-z0-9_]+", scratch), "unexpected scratch name")
    require(len(names) == 17 and HELPER not in inventory
            and all(re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]*", name) for name in names),
            "unexpected payload names")
    destination_guard = '  IfFileExists "$INSTDIR" refuse'
    if replace:
        destination_guard = '\n'.join((
            '  ReadEnvStr $0 "CARBON_DISPOSABLE_REPLACEMENT_ID"',
            f'  StrCmpS $0 "{nonce}" 0 refuse',
            f'  IfFileExists "$INSTDIR\\{HELPER}" 0 refuse',
        ))
    return RECIPE.format(
        scratch=scratch, nonce=nonce, helper=HELPER,
        allow_skip="\nAllowSkipFiles off" if replace else "",
        destination_guard=destination_guard, overwrite="on" if replace else "off",
        files="\n".join(f'  File "stage\\{name}"' for name in names),
        deletes="\n".join(f'  Delete "$INSTDIR\\{name}"' for name in names),
    )


def verify_stub(path):
    # NSIS ships a PE32 stub, separate from the staged x64 GPUI executable.
    with path.open("rb") as stream:
        data = stream.read(4096)
    offset = int.from_bytes(data[60:64], "little")
    require(data[:2] == b"MZ" and 64 <= offset <= len(data) - 26
            and data[offset:offset + 6] == b"PE\0\0\x4c\x01"
            and data[offset + 24:offset + 26] == b"\x0b\x01",
            f"{path.name}: expected an x86 PE32 stub")
    flags = int.from_bytes(data[offset + 22:offset + 24], "little")
    require(flags & 2 and not flags & 0x2000, f"{path.name}: expected executable, non-DLL")


def verify_helper_listing(listing, size):
    # 7-Zip 26.06 NsisHandler.cpp:116-126 marks the reconstructed archive
    # (Uninstall) separately. This delete-only helper has no embedded files.
    fields = {}
    for line in listing.splitlines():
        key, delim, value = line.partition(" = ")
        if delim:
            key = re.sub(r"[- ]", "", key.lower())
            if key in ("path", "type", "subtype", "physicalsize"):
                require(key not in fields, "unexpected nested uninstaller inventory")
                fields[key] = value.strip()
    print(json.dumps({"helper_type": fields.get("type"), "helper_subtype": fields.get("subtype"),
                      "helper_physical_size": fields.get("physicalsize")}))
    require(Path(fields.get("path", "")).name == HELPER
            and fields.get("physicalsize") == str(size) and fields.get("type") == "Nsis"
            and fields.get("subtype") == "NSIS-3 Unicode (Uninstall)",
            "expected a separately recognizable NSIS 3 Unicode uninstaller")


def inspect(work, compiler, inspector, stage, expected, *, runtime=None, replace=False):
    source = work / "preflight.nsi"
    nonce = secrets.token_hex(16)
    # Compile separately, bind both setups to the same private runtime parent.
    require(not replace or runtime is not None, "replacement needs a separate owned runtime root")
    source.write_text(recipe((runtime or work).name, expected, nonce, replace=replace), encoding="ascii")
    command(work, compiler, "/NOCONFIG", "/WX", "/V2", source.name, timeout=240)
    setup = work / "setup.nsis"
    require(0 < setup.stat().st_size <= PAYLOAD["MAX_BYTES"], "unexpected setup size")
    verify_stub(setup)
    with setup.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    print(json.dumps({"setup_sha256": digest, "setup_size": setup.stat().st_size,
                      "replacement_recipe": replace}))

    def listing(path):
        return command(work, inspector, "l", "-tNsis", "-slt", "-sccUTF-8", path, timeout=120)

    names = [*expected, HELPER]
    outer = listing(setup)
    items = outer.partition("----------")[2]
    print(json.dumps({"listed_entries": [s[7:] for s in items.splitlines() if s.startswith("Path = ")]}))
    details = PAYLOAD["listing_details"](outer, names)
    print(json.dumps(details))
    require(details["type"] == "Nsis" and details["subtype"] == "NSIS-3 Unicode"
            and details["archive_method"] == details["pe_method"] == "Deflate",
            "unexpected setup subtype or compression")
    extracted = work / "extracted"
    extracted.mkdir()
    command(work, inspector, "x", "-tNsis", "-y", f"-o{extracted}", setup, timeout=240)
    actual = PAYLOAD["entries"](extracted)
    PAYLOAD["verify_names"](list(actual), names)
    helper = actual.pop(HELPER)
    PAYLOAD["verify_inventory"]("extracted payload differs", expected, actual)
    PAYLOAD["verify_inventory"]("verified input changed", expected, PAYLOAD["entries"](stage))
    require(helper not in expected.values(), "helper duplicates a staged entry")
    print(json.dumps({"reconstructed_uninstaller": helper}))
    verify_stub(extracted / HELPER)
    verify_helper_listing(listing(extracted / HELPER), helper["size"])
    return nonce, digest, helper


def main():
    for key, value in {
        "GITHUB_ACTIONS": "true", "GITHUB_EVENT_NAME": "workflow_dispatch",
        "GITHUB_REPOSITORY": "carbon-mine/carbon-desktop", "GITHUB_REF": BRANCH,
        "HOST_ENVIRONMENT": "github-hosted", "RUNNER_OS": "Windows", "RUNNER_ARCH": "X64",
    }.items():
        require(os.environ.get(key) == value, f"refuse unexpected {key}")
    revision = os.environ["GITHUB_SHA"]
    target = PAYLOAD["TARGET"]
    binary = SCRIPTS.parent / "target" / target / "debug" / PAYLOAD["EXE"]
    require(binary.is_file() and not binary.is_symlink()
            and 0 < binary.stat().st_size <= PAYLOAD["MAX_BYTES"], "unexpected GPUI executable")
    shaders = PAYLOAD["verify_embedded_shaders"](binary)
    with tempfile.TemporaryDirectory(prefix="carbon-preflight-", dir=os.environ["RUNNER_TEMP"]) as scratch:
        work = Path(scratch)
        stage, inventory = PAYLOAD["stage_payload"](work, binary, revision)
        print(json.dumps({"revision": revision, "target": target,
                          "embedded_shader_count": shaders, "entries": inventory}, sort_keys=True))
        inspect(work, *PAYLOAD["NSIS"]["tools"](work), stage, inventory)
    print("PASS preflight only: 17 exact entries and one reconstructed uninstaller. "
          "Setup, GPUI and uninstaller were not executed.")


if __name__ == "__main__":
    main()
