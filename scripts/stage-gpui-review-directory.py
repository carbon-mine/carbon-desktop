#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Stage or validate a local GPUI portable review directory.

This is local tooling for the CDESK-64 first local portable review-directory
slice. It copies one explicitly reviewed ``carbon-desktop-gpui`` executable
(plus named notice files) into a directory it creates, and writes a manifest
holding the target triple, detected native container and architecture, byte
count, SHA-256 and caller-supplied source revision.

It never builds, signs, installs, publishes, downloads, launches or updates
anything. It writes only inside the fresh ``--output`` directory and refuses to
follow symbolic links, unsupported native headers, ambiguous architectures,
digest mismatches or unsafe entry names. On POSIX it sets the output directory
and binary to ``0755`` and notices to ``0644`` so the exact staged binary has an
execute bit; Windows has no POSIX execute bit.

Usage::

    python scripts/stage-gpui-review-directory.py --self-test

    python scripts/stage-gpui-review-directory.py \
        --binary target/x86_64-unknown-linux-gnu/release/carbon-desktop-gpui \
        --target x86_64-unknown-linux-gnu \
        --sha256 <reviewed 64-character digest> \
        --source-revision <40-character commit SHA> \
        --notice LICENSE \
        --output .review/cdesk64-linux-x64

    python scripts/stage-gpui-review-directory.py --validate .review/cdesk64-linux-x64 \
        --expect-target x86_64-unknown-linux-gnu \
        --expect-revision <commit SHA> \
        --expect-sha256 <same reviewed 64-character digest>

Optional scenery is never copied. ``--scenery-package`` only checks that a
separate flat package directory exists outside the staging directory, contains
no symbolic links and is flat. It does not validate artwork or package
contents. Use ``scripts/stage-scenery-package.py --output <external-dir>`` to
stage scenery independently and pass ``<external-dir>/scenery`` to both this
tool and the launcher. The review directory must not contain a ``scenery/``
child.

The manifest records no timestamps, hostnames, user paths or other personal
data, and it is not release, signing or native-qualification evidence. Notice
names are preserved as staged basenames, so choose reviewed notice filenames
that do not disclose private local paths or identities.
"""
from __future__ import annotations

import contextlib
import hashlib
import io
import json
import os
import re
import shutil
import stat
import sys
import tempfile
import unicodedata
import unittest
from pathlib import Path
from unittest import mock

MANIFEST_NAME = "review-manifest.json"
MANIFEST_FORMAT = "carbon-gpui-review-directory"
MANIFEST_VERSION = 2

# Only reviewed 64-bit targets are accepted. macOS remains out of distribution
# scope for CDESK-64; Mach-O is recognised for artifact-format completeness.
TARGETS = {
    "x86_64-pc-windows-msvc": {
        "format": "PE", "arch": "x86_64", "entry": "carbon-desktop-gpui.exe",
    },
    "aarch64-pc-windows-msvc": {
        "format": "PE", "arch": "aarch64", "entry": "carbon-desktop-gpui.exe",
    },
    "x86_64-unknown-linux-gnu": {
        "format": "ELF", "arch": "x86_64", "entry": "carbon-desktop-gpui",
    },
    "aarch64-unknown-linux-gnu": {
        "format": "ELF", "arch": "aarch64", "entry": "carbon-desktop-gpui",
    },
    "x86_64-apple-darwin": {
        "format": "Mach-O", "arch": "x86_64", "entry": "carbon-desktop-gpui",
    },
    "aarch64-apple-darwin": {
        "format": "Mach-O", "arch": "aarch64", "entry": "carbon-desktop-gpui",
    },
}

SHA256_RE = re.compile(r"[0-9a-f]{64}\Z")
REVISION_RE = re.compile(r"[0-9a-f]{40}\Z")

MANIFEST_KEYS = {
    "format", "version", "source_revision", "target", "binary", "notices",
    "scenery",
}
BINARY_KEYS = {"name", "bytes", "sha256", "format", "arch"}
NOTICE_KEYS = {"name", "bytes", "sha256"}
SCENERY_KEYS = {"staged", "separate_package_checked", "entries"}

RESERVED_NAMES = {
    "CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$",
    *{f"COM{number}" for number in range(1, 10)},
    *{f"LPT{number}" for number in range(1, 10)},
}
UNSAFE_NAME_CHARS = set('<>:"/\\|?*')

HEADER_BYTES = 8192
BLOCK_BYTES = 1 << 20
MAX_MANIFEST_BYTES = 1 << 20
MAX_JSON_DEPTH = 32
MAX_NAME_LENGTH = 128

DIRECTORY_MODE = 0o755
BINARY_MODE = 0o755
NOTICE_MODE = 0o644

TARGET_LIST = ", ".join(sorted(TARGETS))

USAGE = f"""usage: python scripts/stage-gpui-review-directory.py MODE [OPTIONS]

MODES (mutually exclusive):
  --binary PATH ... --output DIR       stage the reviewed binary
  --validate DIR                       validate an existing review directory
  --self-test                          run this file's unittest suite
  --help                               print this usage and exit 0

STAGING OPTIONS:
  --binary PATH            reviewed carbon-desktop-gpui executable
  --target TRIPLE          one of: {TARGET_LIST}
  --sha256 HEX             reviewed SHA-256 (64 lowercase hex characters)
  --source-revision SHA    tested commit (40 lowercase hex characters)
  --output DIR             fresh directory to create; it must not exist
  --notice PATH            additional reviewed notice file (repeatable)
  --scenery-package DIR    independent external flat scenery package; never copied

VALIDATION OPTIONS:
  --validate DIR           review directory to verify
  --expect-target TRIPLE   require the recorded target triple to match
  --expect-revision SHA    require the recorded source revision to match
  --expect-sha256 HEX      require the staged binary to match this SHA-256
"""


class ReviewError(Exception):
    """A distinct, fail-closed review-directory error."""

    def __init__(self, code: str, detail: str = "") -> None:
        self.code = code
        self.detail = detail
        super().__init__(f"{code}: {detail}" if detail else code)


# ---------------------------------------------------------------------------
# Entry-name and path safety
# ---------------------------------------------------------------------------
def safe_entry_name(name: str) -> str:
    """Return ``name`` when it is a safe single path component."""

    if not isinstance(name, str) or not name:
        raise ReviewError("UNSAFE_ENTRY_NAME", "empty entry name")
    if len(name) > MAX_NAME_LENGTH:
        raise ReviewError("UNSAFE_ENTRY_NAME", "entry name is too long")
    if name in (".", ".."):
        raise ReviewError("UNSAFE_ENTRY_NAME", f"reserved entry name: {name}")
    if any(character in UNSAFE_NAME_CHARS for character in name):
        raise ReviewError("UNSAFE_ENTRY_NAME", f"entry name has a separator: {name}")
    if any(ord(character) < 0x20 or ord(character) == 0x7F for character in name):
        raise ReviewError("UNSAFE_ENTRY_NAME", "entry name has a control character")
    if any(unicodedata.category(character) == "Cf" for character in name):
        raise ReviewError("UNSAFE_ENTRY_NAME", "entry name has a formatting character")
    if name[0] in " ." or name[-1] in " .":
        raise ReviewError("UNSAFE_ENTRY_NAME", f"entry name has a leading or trailing dot/space: {name}")
    stem = name.split(".", 1)[0].upper()
    normalized = unicodedata.normalize("NFKC", stem).upper()
    if stem in RESERVED_NAMES or normalized in RESERVED_NAMES:
        raise ReviewError("UNSAFE_ENTRY_NAME", f"reserved device name: {name}")
    return name


def _is_symlink(path: Path) -> bool:
    try:
        return stat.S_ISLNK(os.lstat(path).st_mode)
    except FileNotFoundError:
        return False


def _within(root: Path, target: Path) -> bool:
    try:
        target.resolve().relative_to(root.resolve())
        return True
    except ValueError:
        return False


def _require_regular_file(path: Path, label: str) -> None:
    try:
        mode = os.lstat(path).st_mode
    except FileNotFoundError:
        raise ReviewError("MISSING_INPUT", f"{label} does not exist: {path.name}")
    except OSError as exc:
        raise ReviewError("UNSAFE_PATH", f"{label} cannot be inspected: {exc}")
    if stat.S_ISLNK(mode):
        raise ReviewError("UNSAFE_PATH", f"{label} is a symbolic link: {path.name}")
    if not stat.S_ISREG(mode):
        raise ReviewError("UNSAFE_PATH", f"{label} is not a regular file: {path.name}")


def _require_independent_directory(path: Path, output: Path) -> int:
    try:
        mode = os.lstat(path).st_mode
    except FileNotFoundError:
        raise ReviewError("SCENERY_MISSING", "scenery package does not exist")
    except OSError as exc:
        raise ReviewError("UNSAFE_PATH", f"scenery package cannot be inspected: {exc}")
    if stat.S_ISLNK(mode):
        raise ReviewError("UNSAFE_PATH", "scenery package is a symbolic link")
    if not stat.S_ISDIR(mode):
        raise ReviewError("UNSAFE_PATH", "scenery package is not a directory")
    if _within(output, path) or _within(path, output):
        raise ReviewError(
            "SCENERY_NOT_SEPARATE",
            "scenery package must stay outside the review directory",
        )
    entries = 0
    try:
        with os.scandir(path) as found:
            for entry in found:
                if entry.is_symlink():
                    raise ReviewError(
                        "UNSAFE_ENTRY",
                        f"scenery entry is a symbolic link: {entry.name}",
                    )
                if not entry.is_file(follow_symlinks=False):
                    raise ReviewError(
                        "UNSAFE_ENTRY",
                        f"scenery entry is not a regular file: {entry.name}",
                    )
                entries += 1
    except ReviewError:
        raise
    except OSError as exc:
        raise ReviewError("UNSAFE_PATH", f"scenery package cannot be read: {exc}")
    return entries


# ---------------------------------------------------------------------------
# Digests and native-header detection
# ---------------------------------------------------------------------------
def digest_file(path: Path) -> tuple[str, int]:
    flags = os.O_RDONLY | getattr(os, "O_BINARY", 0) | getattr(os, "O_NOFOLLOW", 0)
    try:
        descriptor = os.open(path, flags)
    except OSError as exc:
        raise ReviewError("UNSAFE_PATH", f"cannot open {path.name}: {exc}")
    sha = hashlib.sha256()
    size = 0
    try:
        if not stat.S_ISREG(os.fstat(descriptor).st_mode):
            raise ReviewError("UNSAFE_PATH", f"not a regular file: {path.name}")
        while True:
            block = os.read(descriptor, BLOCK_BYTES)
            if not block:
                break
            sha.update(block)
            size += len(block)
    finally:
        os.close(descriptor)
    return sha.hexdigest(), size


def _read_fd(descriptor: int, limit: int) -> bytes:
    chunks = []
    remaining = limit
    while remaining > 0:
        block = os.read(descriptor, min(BLOCK_BYTES, remaining))
        if not block:
            break
        chunks.append(block)
        remaining -= len(block)
    return b"".join(chunks)


def _read_binary_record(path: Path) -> tuple[dict, str, int, int]:
    """Return (detected, sha256, size, st_mode) from one open."""
    flags = os.O_RDONLY | getattr(os, "O_BINARY", 0) | getattr(os, "O_NOFOLLOW", 0)
    try:
        descriptor = os.open(path, flags)
    except OSError as exc:
        raise ReviewError("UNSAFE_PATH", f"cannot open {path.name}: {exc}")
    sha = hashlib.sha256()
    size = 0
    try:
        st_mode = os.fstat(descriptor).st_mode
        if not stat.S_ISREG(st_mode):
            raise ReviewError("UNSAFE_PATH", f"not a regular file: {path.name}")
        header = _read_fd(descriptor, HEADER_BYTES)
        sha.update(header)
        size += len(header)
        detected = detect_native_format(header)
        while True:
            block = os.read(descriptor, BLOCK_BYTES)
            if not block:
                break
            sha.update(block)
            size += len(block)
    finally:
        os.close(descriptor)
    return detected, sha.hexdigest(), size, st_mode


def _detect_pe(header: bytes) -> dict:
    if len(header) < 64:
        raise ReviewError("NATIVE_HEADER_UNSUPPORTED", "truncated PE header")
    e_lfanew = int.from_bytes(header[0x3C:0x40], "little")
    if e_lfanew < 0x40 or e_lfanew + 26 > len(header):
        raise ReviewError("NATIVE_HEADER_UNSUPPORTED", "PE header offset is out of range")
    if header[e_lfanew:e_lfanew + 4] != b"PE\0\0":
        raise ReviewError("NATIVE_HEADER_UNSUPPORTED", "missing PE signature")
    machine = int.from_bytes(header[e_lfanew + 4:e_lfanew + 6], "little")
    characteristics = int.from_bytes(header[e_lfanew + 22:e_lfanew + 24], "little")
    optional_magic = int.from_bytes(header[e_lfanew + 24:e_lfanew + 26], "little")
    if characteristics & 0x2000:
        raise ReviewError("NATIVE_HEADER_UNSUPPORTED", "PE DLL is not a reviewed executable")
    if optional_magic != 0x20B:
        raise ReviewError("NATIVE_HEADER_UNSUPPORTED", "only PE32+ is supported")
    architectures = {0x8664: "x86_64", 0xAA64: "aarch64"}
    if machine not in architectures:
        raise ReviewError("NATIVE_ARCH_UNSUPPORTED", f"unsupported PE machine 0x{machine:04x}")
    return {"format": "PE", "arch": architectures[machine], "bits": 64}


def _detect_elf(header: bytes) -> dict:
    if len(header) < 64:
        raise ReviewError("NATIVE_HEADER_UNSUPPORTED", "truncated ELF header")
    if header[4] != 2:
        raise ReviewError("NATIVE_HEADER_UNSUPPORTED", "only 64-bit ELF is supported")
    if header[5] != 1:
        raise ReviewError("NATIVE_HEADER_UNSUPPORTED", "only little-endian ELF is supported")
    if header[6] != 1:
        raise ReviewError("NATIVE_HEADER_UNSUPPORTED", "unsupported ELF version")
    e_type = int.from_bytes(header[16:18], "little")
    if e_type not in (2, 3):
        raise ReviewError("NATIVE_HEADER_UNSUPPORTED", "ELF is not an executable or PIE")
    machine = int.from_bytes(header[18:20], "little")
    architectures = {0x3E: "x86_64", 0xB7: "aarch64"}
    if machine not in architectures:
        raise ReviewError("NATIVE_ARCH_UNSUPPORTED", f"unsupported ELF machine 0x{machine:04x}")
    return {"format": "ELF", "arch": architectures[machine], "bits": 64}


def _detect_macho(header: bytes) -> dict:
    if len(header) < 32:
        raise ReviewError("NATIVE_HEADER_UNSUPPORTED", "truncated Mach-O header")
    cpu_type = int.from_bytes(header[4:8], "little")
    file_type = int.from_bytes(header[12:16], "little")
    if file_type != 2:
        raise ReviewError("NATIVE_HEADER_UNSUPPORTED", "Mach-O is not an executable")
    architectures = {0x01000007: "x86_64", 0x0100000C: "aarch64"}
    if cpu_type not in architectures:
        raise ReviewError("NATIVE_ARCH_UNSUPPORTED", f"unsupported Mach-O cpu 0x{cpu_type:08x}")
    return {"format": "Mach-O", "arch": architectures[cpu_type], "bits": 64}


def detect_native_format(header: bytes) -> dict:
    """Identify a reviewed 64-bit PE, ELF or Mach-O executable header."""

    if header[:2] == b"MZ":
        return _detect_pe(header)
    if header[:4] == b"\x7fELF":
        return _detect_elf(header)
    if header[:4] == b"\xcf\xfa\xed\xfe":
        return _detect_macho(header)
    if header[:4] in (b"\xca\xfe\xba\xbe", b"\xbe\xba\xfe\xca"):
        raise ReviewError("NATIVE_HEADER_UNSUPPORTED", "universal Mach-O is not supported")
    if header[:4] in (b"\xce\xfa\xed\xfe", b"\xfe\xed\xfa\xce"):
        raise ReviewError("NATIVE_HEADER_UNSUPPORTED", "32-bit Mach-O is not supported")
    raise ReviewError("NATIVE_HEADER_UNSUPPORTED", "unrecognised native executable header")


def _match_target(detected: dict, target: str) -> None:
    spec = TARGETS[target]
    if detected["format"] != spec["format"]:
        raise ReviewError(
            "NATIVE_FORMAT_MISMATCH",
            f"{target} requires {spec['format']}, found {detected['format']}",
        )
    if detected["arch"] != spec["arch"]:
        raise ReviewError(
            "NATIVE_ARCH_MISMATCH",
            f"{target} requires {spec['arch']}, found {detected['arch']}",
        )


def _require_target(target: str) -> dict:
    if not isinstance(target, str) or target not in TARGETS:
        detail = target if isinstance(target, str) else type(target).__name__
        raise ReviewError("UNSUPPORTED_TARGET", f"not a reviewed target: {detail}")
    return TARGETS[target]


def _require_sha256(value: str, label: str) -> str:
    if not isinstance(value, str) or SHA256_RE.fullmatch(value) is None:
        raise ReviewError("DIGEST_INVALID", f"{label} must be 64 lowercase hex characters")
    return value


def _require_revision(value: str) -> str:
    if not isinstance(value, str) or REVISION_RE.fullmatch(value) is None:
        raise ReviewError("REVISION_INVALID", "source revision must be 40 lowercase hex characters")
    return value


# ---------------------------------------------------------------------------
# Manifest helpers
# ---------------------------------------------------------------------------
def _require_keys(mapping: object, keys: set[str], label: str) -> None:
    if not isinstance(mapping, dict):
        raise ReviewError("MANIFEST_INVALID", f"{label} is not an object")
    if set(mapping) != keys:
        raise ReviewError("MANIFEST_INVALID", f"{label} has unexpected or missing keys")


def _require_count(value: object, label: str) -> int:
    if type(value) is not int or value < 0:
        raise ReviewError("MANIFEST_INVALID", f"{label} is not a non-negative integer")
    return value


def _reject_duplicate_keys(pairs: list[tuple[str, object]]) -> dict:
    mapping: dict[str, object] = {}
    for key, value in pairs:
        if key in mapping:
            raise ReviewError("MANIFEST_INVALID", f"duplicate manifest key: {key}")
        mapping[key] = value
    return mapping


def _json_depth(value: object, *, _depth: int = 0) -> int:
    if _depth > MAX_JSON_DEPTH:
        return _depth
    if isinstance(value, dict):
        if not value:
            return _depth + 1
        return max(_json_depth(item, _depth=_depth + 1) for item in value.values())
    if isinstance(value, list):
        if not value:
            return _depth + 1
        return max(_json_depth(item, _depth=_depth + 1) for item in value)
    return _depth


def _parse_manifest(data: bytes) -> dict:
    if len(data) > MAX_MANIFEST_BYTES:
        raise ReviewError("MANIFEST_INVALID", "manifest is too large")
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError:
        raise ReviewError("MANIFEST_INVALID", "manifest is not UTF-8")
    try:
        manifest = json.loads(text, object_pairs_hook=_reject_duplicate_keys)
    except ReviewError:
        raise
    except RecursionError:
        raise ReviewError("MANIFEST_INVALID", "manifest JSON nesting is too deep")
    except json.JSONDecodeError as exc:
        raise ReviewError("MANIFEST_INVALID", f"manifest is not valid JSON: {exc.msg}")
    if _json_depth(manifest) > MAX_JSON_DEPTH:
        raise ReviewError("MANIFEST_INVALID", "manifest JSON nesting is too deep")
    _require_keys(manifest, MANIFEST_KEYS, "manifest")
    if manifest["format"] != MANIFEST_FORMAT:
        raise ReviewError("MANIFEST_INVALID", "unknown manifest format")
    version = manifest["version"]
    if type(version) is not int or version != MANIFEST_VERSION:
        raise ReviewError("MANIFEST_INVALID", "unsupported manifest version")
    _require_revision(manifest["source_revision"])
    spec = _require_target(manifest["target"])

    binary = manifest["binary"]
    _require_keys(binary, BINARY_KEYS, "binary")
    if binary["name"] != spec["entry"]:
        raise ReviewError("MANIFEST_INVALID", "binary name does not match the target")
    safe_entry_name(binary["name"])
    _require_count(binary["bytes"], "binary bytes")
    _require_sha256(binary["sha256"], "binary sha256")
    if binary["format"] != spec["format"]:
        raise ReviewError("MANIFEST_INVALID", "binary format does not match the target")
    if binary["arch"] != spec["arch"]:
        raise ReviewError("MANIFEST_INVALID", "binary architecture does not match the target")

    notices = manifest["notices"]
    if not isinstance(notices, list):
        raise ReviewError("MANIFEST_INVALID", "notices is not a list")
    seen = {MANIFEST_NAME, binary["name"]}
    folded = {name.casefold() for name in seen}
    for notice in notices:
        _require_keys(notice, NOTICE_KEYS, "notice")
        name = safe_entry_name(notice["name"])
        if name in seen or name.casefold() in folded:
            raise ReviewError("DUPLICATE_ENTRY", f"duplicate entry: {name}")
        seen.add(name)
        folded.add(name.casefold())
        _require_count(notice["bytes"], f"{name} bytes")
        _require_sha256(notice["sha256"], f"{name} sha256")

    scenery = manifest["scenery"]
    _require_keys(scenery, SCENERY_KEYS, "scenery")
    if scenery["staged"] is not False:
        raise ReviewError("MANIFEST_INVALID", "scenery must not be staged")
    if type(scenery["separate_package_checked"]) is not bool:
        raise ReviewError("MANIFEST_INVALID", "scenery marker is not a boolean")
    entries = _require_count(scenery["entries"], "scenery entries")
    if not scenery["separate_package_checked"] and entries:
        raise ReviewError(
            "MANIFEST_INVALID",
            "scenery entries were recorded without a checked package",
        )
    return manifest


# ---------------------------------------------------------------------------
# Staging
# ---------------------------------------------------------------------------
def _prepare_staging_root(output: Path) -> Path:
    if os.path.lexists(output):
        raise ReviewError("STAGING_NOT_FRESH", "output directory already exists")
    if not output.parent.is_dir():
        raise ReviewError("STAGING_PARENT_MISSING", "output parent directory does not exist")
    try:
        os.mkdir(output, 0o700)
    except FileExistsError:
        raise ReviewError("STAGING_NOT_FRESH", "output directory already exists")
    except OSError as exc:
        raise ReviewError("STAGING_UNWRITABLE", f"cannot create output directory: {exc}")
    try:
        if os.name == "posix":
            os.chmod(output, DIRECTORY_MODE)
        if _is_symlink(output):
            raise ReviewError("UNSAFE_PATH", "output directory became a symbolic link")
    except BaseException as exc:
        _discard_empty_staging_root(output)
        if isinstance(exc, OSError) and not isinstance(exc, ReviewError):
            raise ReviewError("UNSAFE_PATH", f"cannot secure output directory: {exc}")
        raise
    return output


def _discard_empty_staging_root(root: Path) -> None:
    try:
        mode = os.lstat(root).st_mode
    except OSError:
        return
    try:
        if stat.S_ISLNK(mode) or not stat.S_ISDIR(mode):
            return
        root.rmdir()
    except OSError:
        # Leave non-empty or contested directories for operator inspection.
        pass


def _discard_staging_root(root: Path) -> None:
    try:
        if root.is_dir() and not _is_symlink(root):
            shutil.rmtree(root)
    except OSError:
        pass


def _copy_verified(
    source: Path,
    destination: Path,
    expected_sha256: str,
    *,
    executable: bool = False,
) -> int:
    if os.path.lexists(destination):
        raise ReviewError("DUPLICATE_ENTRY", f"entry already exists: {destination.name}")
    read_flags = os.O_RDONLY | getattr(os, "O_BINARY", 0) | getattr(os, "O_NOFOLLOW", 0)
    write_flags = (
        os.O_WRONLY | os.O_CREAT | os.O_EXCL
        | getattr(os, "O_BINARY", 0) | getattr(os, "O_NOFOLLOW", 0)
    )
    try:
        source_fd = os.open(source, read_flags)
    except OSError as exc:
        raise ReviewError("UNSAFE_PATH", f"cannot open {source.name}: {exc}")
    try:
        if not stat.S_ISREG(os.fstat(source_fd).st_mode):
            raise ReviewError("UNSAFE_PATH", f"not a regular file: {source.name}")
        try:
            destination_fd = os.open(destination, write_flags, 0o600)
        except FileExistsError:
            raise ReviewError("DUPLICATE_ENTRY", f"entry already exists: {destination.name}")
        except OSError as exc:
            raise ReviewError("STAGING_UNWRITABLE", f"cannot write {destination.name}: {exc}")
        sha = hashlib.sha256()
        size = 0
        with os.fdopen(destination_fd, "wb") as handle:
            while True:
                block = os.read(source_fd, BLOCK_BYTES)
                if not block:
                    break
                sha.update(block)
                handle.write(block)
                size += len(block)
            if os.name == "posix":
                try:
                    os.fchmod(handle.fileno(), BINARY_MODE if executable else NOTICE_MODE)
                except OSError as exc:
                    raise ReviewError(
                        "STAGING_UNWRITABLE",
                        f"cannot set mode on {destination.name}: {exc}",
                    )
    finally:
        os.close(source_fd)
    digest = sha.hexdigest()
    if digest != expected_sha256:
        raise ReviewError("DIGEST_MISMATCH", f"{destination.name} digest changed while staging")
    if size != os.lstat(destination).st_size:
        raise ReviewError("SIZE_MISMATCH", f"{destination.name} size changed while staging")
    return size


def _write_bytes(path: Path, data: bytes, mode: int = NOTICE_MODE) -> None:
    flags = (
        os.O_WRONLY | os.O_CREAT | os.O_EXCL
        | getattr(os, "O_BINARY", 0) | getattr(os, "O_NOFOLLOW", 0)
    )
    try:
        descriptor = os.open(path, flags, 0o600)
    except OSError as exc:
        raise ReviewError("STAGING_UNWRITABLE", f"cannot write {path.name}: {exc}")
    with os.fdopen(descriptor, "wb") as handle:
        handle.write(data)
        if os.name == "posix":
            try:
                os.fchmod(handle.fileno(), mode)
            except OSError as exc:
                raise ReviewError(
                    "STAGING_UNWRITABLE",
                    f"cannot set mode on {path.name}: {exc}",
                )


def stage_review_directory(
    *,
    binary: Path,
    target: str,
    sha256: str,
    revision: str,
    output: Path,
    notices: tuple[Path, ...] | list[Path] = (),
    scenery_package: Path | None = None,
) -> dict:
    """Stage one reviewed binary and its metadata into a fresh directory."""

    binary = Path(binary)
    output = Path(output)
    spec = _require_target(target)
    _require_sha256(sha256, "--sha256")
    _require_revision(revision)

    _require_regular_file(binary, "binary")
    if binary.name != spec["entry"]:
        raise ReviewError(
            "SOURCE_NAME_MISMATCH",
            f"binary must be named {spec['entry']}, found {binary.name}",
        )
    detected, actual_digest, _, _ = _read_binary_record(binary)
    _match_target(detected, target)
    if actual_digest != sha256:
        raise ReviewError("DIGEST_MISMATCH", "binary does not match the reviewed SHA-256")

    prepared_notices: list[tuple[Path, str, str]] = []
    seen = {MANIFEST_NAME, spec["entry"]}
    folded = {name.casefold() for name in seen}
    for notice in notices:
        notice = Path(notice)
        _require_regular_file(notice, "notice")
        name = safe_entry_name(notice.name)
        if name in seen or name.casefold() in folded:
            raise ReviewError("DUPLICATE_ENTRY", f"duplicate entry: {name}")
        seen.add(name)
        folded.add(name.casefold())
        notice_digest, _ = digest_file(notice)
        prepared_notices.append((notice, name, notice_digest))

    scenery_checked = False
    scenery_entries = 0
    if scenery_package is not None:
        scenery_package = Path(scenery_package)
        scenery_entries = _require_independent_directory(scenery_package, output)
        scenery_checked = True

    # Nothing has been written before this point.
    root = _prepare_staging_root(output)
    try:
        binary_bytes = _copy_verified(
            binary, root / spec["entry"], sha256, executable=True
        )
        notices_manifest = []
        for notice, name, notice_digest in prepared_notices:
            notice_bytes = _copy_verified(notice, root / name, notice_digest)
            notices_manifest.append(
                {"name": name, "bytes": notice_bytes, "sha256": notice_digest}
            )
        manifest = {
            "format": MANIFEST_FORMAT,
            "version": MANIFEST_VERSION,
            "source_revision": revision,
            "target": target,
            "binary": {
                "name": spec["entry"],
                "bytes": binary_bytes,
                "sha256": sha256,
                "format": spec["format"],
                "arch": detected["arch"],
            },
            "notices": notices_manifest,
            "scenery": {
                "staged": False,
                "separate_package_checked": scenery_checked,
                "entries": scenery_entries,
            },
        }
        payload = json.dumps(manifest, indent=2) + "\n"
        _write_bytes(root / MANIFEST_NAME, payload.encode("utf-8"))
        return validate_review_directory(
            root,
            expect_target=target,
            expect_revision=revision,
            expect_sha256=sha256,
        )
    except KeyboardInterrupt:
        _discard_empty_staging_root(root)
        raise
    except BaseException:
        _discard_staging_root(root)
        raise


# ---------------------------------------------------------------------------
# Validation
# ---------------------------------------------------------------------------
def _read_manifest(root: Path) -> dict:
    path = root / MANIFEST_NAME
    if _is_symlink(path):
        raise ReviewError("UNSAFE_ENTRY", "manifest is a symbolic link")
    flags = os.O_RDONLY | getattr(os, "O_BINARY", 0) | getattr(os, "O_NOFOLLOW", 0)
    try:
        descriptor = os.open(path, flags)
    except FileNotFoundError:
        raise ReviewError("MISSING_ARTIFACT", f"missing {MANIFEST_NAME}")
    except OSError as exc:
        raise ReviewError("UNSAFE_PATH", f"cannot open manifest: {exc}")
    try:
        if not stat.S_ISREG(os.fstat(descriptor).st_mode):
            raise ReviewError("UNSAFE_ENTRY", "manifest is not a regular file")
        data = _read_fd(descriptor, MAX_MANIFEST_BYTES + 1)
    finally:
        os.close(descriptor)
    return _parse_manifest(data)


def _require_posix_executable_mode(mode: int, target: str) -> None:
    if os.name != "posix" or TARGETS[target]["format"] not in ("ELF", "Mach-O"):
        return
    if not mode & 0o111:
        raise ReviewError(
            "BINARY_NOT_EXECUTABLE",
            "binary has no POSIX execute bit; stage on POSIX or chmod +x it first",
        )


def validate_review_directory(
    directory: Path,
    *,
    expect_target: str | None = None,
    expect_revision: str | None = None,
    expect_sha256: str | None = None,
) -> dict:
    """Verify an existing review directory and return its identity record."""

    root = Path(directory)
    try:
        mode = os.lstat(root).st_mode
    except FileNotFoundError:
        raise ReviewError("MISSING_ARTIFACT", "review directory does not exist")
    except OSError as exc:
        raise ReviewError("UNSAFE_PATH", f"review directory cannot be inspected: {exc}")
    if stat.S_ISLNK(mode):
        raise ReviewError("UNSAFE_PATH", "review directory is a symbolic link")
    if not stat.S_ISDIR(mode):
        raise ReviewError("MISSING_ARTIFACT", "review directory is not a directory")
    if expect_target is not None:
        _require_target(expect_target)
    if expect_revision is not None:
        _require_revision(expect_revision)
    if expect_sha256 is not None:
        _require_sha256(expect_sha256, "--expect-sha256")

    found: dict[str, Path] = {}
    try:
        with os.scandir(root) as entries:
            for entry in entries:
                safe_entry_name(entry.name)
                if entry.is_symlink():
                    raise ReviewError(
                        "UNSAFE_ENTRY", f"entry is a symbolic link: {entry.name}"
                    )
                if not entry.is_file(follow_symlinks=False):
                    raise ReviewError(
                        "UNEXPECTED_ENTRY", f"entry is not a regular file: {entry.name}"
                    )
                if entry.name in found:
                    raise ReviewError("DUPLICATE_ENTRY", f"duplicate entry: {entry.name}")
                found[entry.name] = Path(entry.path)
    except OSError as exc:
        raise ReviewError("UNSAFE_PATH", f"review directory cannot be read: {exc}")

    if MANIFEST_NAME not in found:
        raise ReviewError("MISSING_MANIFEST", f"missing {MANIFEST_NAME}")
    manifest = _read_manifest(root)

    target = manifest["target"]
    spec = TARGETS[target]
    if expect_target is not None and target != expect_target:
        raise ReviewError(
            "TARGET_MISMATCH", f"expected {expect_target}, recorded {target}"
        )
    if expect_revision is not None and manifest["source_revision"] != expect_revision:
        raise ReviewError(
            "REVISION_MISMATCH", "recorded source revision does not match"
        )

    expected_names = {MANIFEST_NAME, spec["entry"]}
    expected_names.update(notice["name"] for notice in manifest["notices"])
    missing = sorted(expected_names - set(found))
    if missing:
        raise ReviewError("MISSING_ARTIFACT", f"missing entry: {missing[0]}")
    extra = sorted(set(found) - expected_names)
    if extra:
        raise ReviewError("UNEXPECTED_ENTRY", f"unexpected entry: {extra[0]}")

    binary = manifest["binary"]
    detected, binary_digest, binary_size, binary_mode = _read_binary_record(
        found[spec["entry"]]
    )
    if binary_size != binary["bytes"]:
        raise ReviewError("SIZE_MISMATCH", "binary size does not match the manifest")
    if binary_digest != binary["sha256"]:
        raise ReviewError("DIGEST_MISMATCH", "binary does not match the manifest")
    if expect_sha256 is not None and binary_digest != expect_sha256:
        raise ReviewError("DIGEST_MISMATCH", "binary does not match --expect-sha256")
    _match_target(detected, target)
    _require_posix_executable_mode(binary_mode, target)

    for notice in manifest["notices"]:
        notice_digest, notice_size = digest_file(found[notice["name"]])
        if notice_size != notice["bytes"]:
            raise ReviewError(
                "SIZE_MISMATCH", f"{notice['name']} size does not match the manifest"
            )
        if notice_digest != notice["sha256"]:
            raise ReviewError(
                "DIGEST_MISMATCH", f"{notice['name']} does not match the manifest"
            )

    return {
        "target": target,
        "revision": manifest["source_revision"],
        "format": detected["format"],
        "arch": detected["arch"],
        "sha256": binary_digest,
        "bytes": binary_size,
        "entries": len(found),
        "notices": len(manifest["notices"]),
    }


# ---------------------------------------------------------------------------
# Command line
# ---------------------------------------------------------------------------
def _parse_args(argv: list[str]) -> dict:
    opts = {
        "help": False,
        "self_test": False,
        "validate": None,
        "binary": None,
        "target": None,
        "sha256": None,
        "source_revision": None,
        "output": None,
        "notices": [],
        "scenery_package": None,
        "expect_target": None,
        "expect_revision": None,
        "expect_sha256": None,
    }
    modes: list[str] = []
    seen: set[str] = set()
    value_flags = {
        "--binary": "binary",
        "--target": "target",
        "--sha256": "sha256",
        "--source-revision": "source_revision",
        "--output": "output",
        "--scenery-package": "scenery_package",
        "--validate": "validate",
        "--expect-target": "expect_target",
        "--expect-revision": "expect_revision",
        "--expect-sha256": "expect_sha256",
    }
    index = 0
    while index < len(argv):
        argument = argv[index]
        if argument == "--help" or argument == "-h":
            opts["help"] = True
        elif argument == "--self-test":
            modes.append("self-test")
            opts["self_test"] = True
        elif argument == "--notice":
            if index + 1 >= len(argv):
                raise ValueError("--notice requires a value")
            index += 1
            value = argv[index]
            if not value.strip():
                raise ValueError("--notice requires a non-empty value")
            opts["notices"].append(value)
        elif argument in value_flags:
            key = value_flags[argument]
            if key in seen:
                raise ValueError(f"duplicate flag: {argument}")
            seen.add(key)
            if index + 1 >= len(argv):
                raise ValueError(f"{argument} requires a value")
            index += 1
            value = argv[index]
            if not value.strip():
                raise ValueError(f"{argument} requires a non-empty value")
            opts[key] = value
            if key == "validate":
                modes.append("validate")
        else:
            raise ValueError(f"unknown flag: {argument}")
        index += 1

    if len(modes) > 1:
        raise ValueError(f"modes are mutually exclusive: {', '.join(modes)}")
    if opts["help"]:
        return opts
    if opts["self_test"]:
        others = {
            key: value for key, value in opts.items()
            if key not in ("self_test", "help") and value not in (False, None, [])
        }
        if others:
            raise ValueError("--self-test cannot be combined with other options")
        return opts
    if opts["validate"] is not None:
        staging = [
            name for name in (
                "binary", "target", "sha256", "source_revision", "output",
                "scenery_package",
            ) if opts[name]
        ]
        if opts["notices"]:
            staging.append("notices")
        if staging:
            raise ValueError("--validate does not accept staging options")
        return opts
    if opts["binary"] is None:
        raise ValueError("specify --binary staging options or --validate DIR")
    for key, flag in (
        ("target", "--target"),
        ("sha256", "--sha256"),
        ("source_revision", "--source-revision"),
        ("output", "--output"),
    ):
        if not opts[key]:
            raise ValueError(f"{flag} is required when staging")
    for key, flag in (
        ("expect_target", "--expect-target"),
        ("expect_revision", "--expect-revision"),
        ("expect_sha256", "--expect-sha256"),
    ):
        if opts[key]:
            raise ValueError(f"{flag} requires --validate")
    return opts


def main(argv: list[str] | None = None) -> int:
    arguments = list(sys.argv[1:] if argv is None else argv)
    try:
        opts = _parse_args(arguments)
    except ValueError as exc:
        print(f"stage-gpui-review-directory.py: USAGE_ERROR: {exc}", file=sys.stderr)
        return 2

    if opts["help"]:
        print(USAGE, end="")
        return 0
    if opts["self_test"]:
        return _run_self_test()

    try:
        if opts["validate"] is not None:
            report = validate_review_directory(
                Path(opts["validate"]),
                expect_target=opts["expect_target"],
                expect_revision=opts["expect_revision"],
                expect_sha256=opts["expect_sha256"],
            )
            mode = "validated"
        else:
            report = stage_review_directory(
                binary=Path(opts["binary"]),
                target=opts["target"],
                sha256=opts["sha256"],
                revision=opts["source_revision"],
                output=Path(opts["output"]),
                notices=[Path(path) for path in opts["notices"]],
                scenery_package=(
                    Path(opts["scenery_package"])
                    if opts["scenery_package"] else None
                ),
            )
            mode = "staged"
    except ReviewError as exc:
        print(f"stage-gpui-review-directory.py: {exc}", file=sys.stderr)
        return 1

    print(
        f"stage-gpui-review-directory.py: OK ({mode} {report['target']} "
        f"{report['format']}/{report['arch']}, entries={report['entries']}, "
        f"revision={report['revision'][:12]}, sha256={report['sha256'][:12]})"
    )
    return 0


# ---------------------------------------------------------------------------
# Self-test (stdlib unittest; synthetic bytes, temp dirs, no Cargo, no network)
# ---------------------------------------------------------------------------
REVISION = "0123456789abcdef0123456789abcdef01234567"
NOTICE_BYTES = b"Carbon Desktop synthetic notice\n"


def _pe(machine: int = 0x8664) -> bytes:
    data = bytearray(0x200)
    data[0:2] = b"MZ"
    e_lfanew = 0x80
    data[0x3C:0x40] = e_lfanew.to_bytes(4, "little")
    data[e_lfanew:e_lfanew + 4] = b"PE\0\0"
    data[e_lfanew + 4:e_lfanew + 6] = machine.to_bytes(2, "little")
    data[e_lfanew + 24:e_lfanew + 26] = (0x20B).to_bytes(2, "little")
    return bytes(data) + b"synthetic-pe"


def _elf(machine: int = 0x3E) -> bytes:
    data = bytearray(64)
    data[0:4] = b"\x7fELF"
    data[4] = 2
    data[5] = 1
    data[6] = 1
    data[16:18] = (3).to_bytes(2, "little")
    data[18:20] = machine.to_bytes(2, "little")
    return bytes(data) + b"synthetic-elf"


def _macho(cpu_type: int = 0x0100000C) -> bytes:
    data = bytearray(32)
    data[0:4] = b"\xcf\xfa\xed\xfe"
    data[4:8] = cpu_type.to_bytes(4, "little")
    data[12:16] = (2).to_bytes(4, "little")
    return bytes(data) + b"synthetic-macho"


def _try_symlink(target: Path, link: Path) -> bool:
    try:
        os.symlink(target, link)
        return True
    except (OSError, NotImplementedError):
        return False


class ReviewCase(unittest.TestCase):
    def setUp(self) -> None:
        temporary = tempfile.TemporaryDirectory(prefix="carbon-review-")
        self.addCleanup(temporary.cleanup)
        self.tmp = Path(temporary.name)

    def source(self, name: str, data: bytes) -> Path:
        path = self.tmp / "src" / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def stage(
        self,
        target: str,
        data: bytes,
        *,
        output: Path | None = None,
        digest: str | None = None,
        revision: str = REVISION,
        name: str | None = None,
        notices: tuple[Path, ...] = (),
        scenery_package: Path | None = None,
    ) -> tuple[dict, Path]:
        entry = name or TARGETS[target]["entry"]
        binary = self.source(entry, data)
        output = output or (self.tmp / "review")
        report = stage_review_directory(
            binary=binary,
            target=target,
            sha256=digest or hashlib.sha256(data).hexdigest(),
            revision=revision,
            output=output,
            notices=notices,
            scenery_package=scenery_package,
        )
        return report, output


class TestSafeNames(unittest.TestCase):
    def test_safe_names_are_accepted(self):
        for name in ("LICENSE", "NOTICE.md", "third-party-notices.txt", "a.b.c"):
            self.assertEqual(safe_entry_name(name), name)

    def test_unsafe_names_fail_closed(self):
        for name in (
            "", ".", "..", "a/b", "a\\b", "../x", "C:\\x", "a:b", "a*b",
            "a|b", "a\x00b", "a\nb", " name", "name.", "x" * 129, "CON",
            "con.txt", "LPT9.log", "CONIN$", "conout$.txt", "a\u202Eb",
            "a\u2066b", "COM\u00B9", "COM\u00B2", "COM\u00B3", "LPT\u00B9.txt",
            "lpt\u00B3", "com\u2074",
        ):
            with self.subTest(name=name):
                with self.assertRaises(ReviewError) as caught:
                    safe_entry_name(name)
                self.assertEqual(caught.exception.code, "UNSAFE_ENTRY_NAME")


class TestNativeDetection(unittest.TestCase):
    def test_pe_x86_64(self):
        self.assertEqual(detect_native_format(_pe())["arch"], "x86_64")

    def test_elf_aarch64(self):
        detected = detect_native_format(_elf(0xB7))
        self.assertEqual((detected["format"], detected["arch"]), ("ELF", "aarch64"))

    def test_macho_x86_64(self):
        detected = detect_native_format(_macho(0x01000007))
        self.assertEqual((detected["format"], detected["arch"]), ("Mach-O", "x86_64"))

    def test_unknown_header_fails(self):
        with self.assertRaises(ReviewError) as caught:
            detect_native_format(b"not an executable")
        self.assertEqual(caught.exception.code, "NATIVE_HEADER_UNSUPPORTED")

    def test_32_bit_elf_fails(self):
        header = bytearray(_elf())
        header[4] = 1
        with self.assertRaises(ReviewError) as caught:
            detect_native_format(bytes(header))
        self.assertEqual(caught.exception.code, "NATIVE_HEADER_UNSUPPORTED")

    def test_unsupported_elf_machine_fails(self):
        with self.assertRaises(ReviewError) as caught:
            detect_native_format(_elf(0x03))
        self.assertEqual(caught.exception.code, "NATIVE_ARCH_UNSUPPORTED")

    def test_universal_macho_fails(self):
        with self.assertRaises(ReviewError) as caught:
            detect_native_format(b"\xca\xfe\xba\xbe" + b"\0" * 32)
        self.assertEqual(caught.exception.code, "NATIVE_HEADER_UNSUPPORTED")

    def test_pe_bad_signature_fails(self):
        header = bytearray(_pe())
        header[0x80:0x84] = b"XX\0\0"
        with self.assertRaises(ReviewError) as caught:
            detect_native_format(bytes(header))
        self.assertEqual(caught.exception.code, "NATIVE_HEADER_UNSUPPORTED")

    def test_pe_offset_out_of_range_fails(self):
        header = bytearray(_pe())
        header[0x3C:0x40] = (0x100000).to_bytes(4, "little")
        with self.assertRaises(ReviewError) as caught:
            detect_native_format(bytes(header))
        self.assertEqual(caught.exception.code, "NATIVE_HEADER_UNSUPPORTED")

    def test_pe_dll_characteristic_fails(self):
        header = bytearray(_pe())
        header[0x96:0x98] = (0x2002).to_bytes(2, "little")  # EXECUTABLE_IMAGE | DLL
        with self.assertRaises(ReviewError) as caught:
            detect_native_format(bytes(header))
        self.assertEqual(caught.exception.code, "NATIVE_HEADER_UNSUPPORTED")

    def test_big_endian_elf_fails(self):
        header = bytearray(_elf())
        header[5] = 2
        with self.assertRaises(ReviewError) as caught:
            detect_native_format(bytes(header))
        self.assertEqual(caught.exception.code, "NATIVE_HEADER_UNSUPPORTED")

    def test_32_bit_macho_fails(self):
        with self.assertRaises(ReviewError) as caught:
            detect_native_format(b"\xce\xfa\xed\xfe" + b"\0" * 32)
        self.assertEqual(caught.exception.code, "NATIVE_HEADER_UNSUPPORTED")


class TestStage(ReviewCase):
    def test_stage_windows_pe(self):
        report, output = self.stage("x86_64-pc-windows-msvc", _pe())
        self.assertEqual(report["format"], "PE")
        self.assertTrue((output / "carbon-desktop-gpui.exe").is_file())
        self.assertTrue((output / MANIFEST_NAME).is_file())

    def test_stage_linux_elf_and_manifest_identity(self):
        data = _elf(0xB7)
        report, output = self.stage("aarch64-unknown-linux-gnu", data)
        manifest = json.loads((output / MANIFEST_NAME).read_text(encoding="utf-8"))
        self.assertEqual(manifest["source_revision"], REVISION)
        self.assertEqual(manifest["target"], "aarch64-unknown-linux-gnu")
        self.assertEqual(manifest["binary"]["sha256"], hashlib.sha256(data).hexdigest())
        self.assertEqual(manifest["binary"]["bytes"], len(data))
        self.assertEqual(manifest["binary"]["format"], "ELF")
        self.assertEqual(manifest["binary"]["arch"], "aarch64")
        self.assertFalse(manifest["scenery"]["staged"])
        self.assertEqual(manifest["scenery"]["entries"], 0)
        self.assertEqual(report["arch"], "aarch64")

    def test_stage_macos_macho(self):
        report, output = self.stage("aarch64-apple-darwin", _macho())
        self.assertEqual(report["format"], "Mach-O")
        self.assertTrue((output / "carbon-desktop-gpui").is_file())

    def test_stage_aarch64_windows_pe(self):
        report, _ = self.stage("aarch64-pc-windows-msvc", _pe(0xAA64))
        self.assertEqual((report["format"], report["arch"]), ("PE", "aarch64"))

    def test_stage_x86_64_macos_macho(self):
        report, _ = self.stage("x86_64-apple-darwin", _macho(0x01000007))
        self.assertEqual((report["format"], report["arch"]), ("Mach-O", "x86_64"))

    @unittest.skipUnless(os.name == "posix", "POSIX execute bits only")
    def test_posix_binary_is_executable_and_notices_are_not(self):
        notice = self.source("LICENSE", NOTICE_BYTES)
        _, output = self.stage(
            "x86_64-unknown-linux-gnu", _elf(), notices=(notice,)
        )
        self.assertTrue(
            os.stat(output / "carbon-desktop-gpui").st_mode & 0o111
        )
        self.assertFalse(os.stat(output / "LICENSE").st_mode & 0o111)
        self.assertTrue(os.stat(output / "LICENSE").st_mode & 0o444)

    def test_manifest_records_arch_and_scenery_entries(self):
        scenery = self.tmp / "scenery"
        scenery.mkdir()
        (scenery / "manifest.json").write_text("{}", encoding="utf-8")
        (scenery / "home.mp4").write_bytes(b"movie")
        _, output = self.stage(
            "x86_64-unknown-linux-gnu", _elf(), scenery_package=scenery
        )
        manifest = json.loads((output / MANIFEST_NAME).read_text(encoding="utf-8"))
        self.assertEqual(manifest["binary"]["arch"], "x86_64")
        self.assertEqual(manifest["scenery"]["entries"], 2)

    def test_root_check_failure_removes_created_directory(self):
        output = self.tmp / "review"
        module = sys.modules[__name__]
        with mock.patch.object(module, "_is_symlink", side_effect=[True, False]):
            with self.assertRaises(ReviewError) as caught:
                _prepare_staging_root(output)
        self.assertEqual(caught.exception.code, "UNSAFE_PATH")
        self.assertFalse(os.path.lexists(output))

    def test_handled_interruption_removes_empty_just_created_dir(self):
        output = self.tmp / "review"
        module = sys.modules[__name__]
        with mock.patch.object(module, "_is_symlink", side_effect=KeyboardInterrupt):
            with self.assertRaises(KeyboardInterrupt):
                _prepare_staging_root(output)
        self.assertFalse(os.path.lexists(output))

    def test_manifest_contains_no_absolute_path_or_time(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        text = (output / MANIFEST_NAME).read_text(encoding="utf-8")
        for marker in ("C:\\", "/home/", "AppData", "timestamp", "created_at"):
            self.assertNotIn(marker, text)

    def test_wrong_digest_writes_nothing(self):
        with self.assertRaises(ReviewError) as caught:
            self.stage(
                "x86_64-unknown-linux-gnu",
                _elf(),
                digest="0" * 64,
            )
        self.assertEqual(caught.exception.code, "DIGEST_MISMATCH")
        self.assertFalse((self.tmp / "review").exists())

    def test_unsupported_header_writes_nothing(self):
        with self.assertRaises(ReviewError) as caught:
            self.stage("x86_64-unknown-linux-gnu", b"plain text")
        self.assertEqual(caught.exception.code, "NATIVE_HEADER_UNSUPPORTED")
        self.assertFalse((self.tmp / "review").exists())

    def test_wrong_format_for_target_fails(self):
        with self.assertRaises(ReviewError) as caught:
            self.stage("x86_64-pc-windows-msvc", _elf())
        self.assertEqual(caught.exception.code, "NATIVE_FORMAT_MISMATCH")

    def test_wrong_arch_for_target_fails(self):
        with self.assertRaises(ReviewError) as caught:
            self.stage("aarch64-unknown-linux-gnu", _elf(0x3E))
        self.assertEqual(caught.exception.code, "NATIVE_ARCH_MISMATCH")

    def test_source_name_mismatch_fails(self):
        with self.assertRaises(ReviewError) as caught:
            self.stage(
                "x86_64-unknown-linux-gnu",
                _elf(),
                name="something-else",
            )
        self.assertEqual(caught.exception.code, "SOURCE_NAME_MISMATCH")

    def test_existing_output_is_not_overwritten(self):
        output = self.tmp / "existing"
        output.mkdir()
        keeper = output / "keep.txt"
        keeper.write_text("keep", encoding="utf-8")
        with self.assertRaises(ReviewError) as caught:
            self.stage("x86_64-unknown-linux-gnu", _elf(), output=output)
        self.assertEqual(caught.exception.code, "STAGING_NOT_FRESH")
        self.assertEqual(keeper.read_text(encoding="utf-8"), "keep")

    def test_missing_parent_is_rejected(self):
        with self.assertRaises(ReviewError) as caught:
            self.stage(
                "x86_64-unknown-linux-gnu",
                _elf(),
                output=self.tmp / "missing" / "review",
            )
        self.assertEqual(caught.exception.code, "STAGING_PARENT_MISSING")

    def test_notices_are_copied_and_digested(self):
        notice = self.source("LICENSE", NOTICE_BYTES)
        report, output = self.stage(
            "x86_64-unknown-linux-gnu", _elf(), notices=(notice,)
        )
        manifest = json.loads((output / MANIFEST_NAME).read_text(encoding="utf-8"))
        self.assertEqual(manifest["notices"], [{
            "name": "LICENSE",
            "bytes": len(NOTICE_BYTES),
            "sha256": hashlib.sha256(NOTICE_BYTES).hexdigest(),
        }])
        self.assertEqual((output / "LICENSE").read_bytes(), NOTICE_BYTES)
        self.assertEqual(report["notices"], 1)

    def test_duplicate_notice_names_fail(self):
        first = self.source("LICENSE", NOTICE_BYTES)
        second_dir = self.tmp / "other"
        second_dir.mkdir()
        second = second_dir / "LICENSE"
        second.write_bytes(b"other")
        with self.assertRaises(ReviewError) as caught:
            self.stage(
                "x86_64-unknown-linux-gnu",
                _elf(),
                notices=(first, second),
            )
        self.assertEqual(caught.exception.code, "DUPLICATE_ENTRY")

    def test_case_insensitive_duplicate_notice_names_fail(self):
        first = self.source("LICENSE", NOTICE_BYTES)
        other = self.tmp / "other"
        other.mkdir()
        second = other / "license"
        second.write_bytes(b"other")
        with self.assertRaises(ReviewError) as caught:
            self.stage(
                "x86_64-unknown-linux-gnu",
                _elf(),
                notices=(first, second),
            )
        self.assertEqual(caught.exception.code, "DUPLICATE_ENTRY")

    def test_unsafe_notice_name_fails_before_writing(self):
        long_name = "n" * 129
        notice = self.source(long_name, NOTICE_BYTES)
        with self.assertRaises(ReviewError) as caught:
            self.stage(
                "x86_64-unknown-linux-gnu",
                _elf(),
                notices=(notice,),
            )
        self.assertEqual(caught.exception.code, "UNSAFE_ENTRY_NAME")
        self.assertFalse((self.tmp / "review").exists())

    def test_notice_name_collision_fails(self):
        for name in ("carbon-desktop-gpui", MANIFEST_NAME):
            with self.subTest(name=name):
                notice = self.source(name, NOTICE_BYTES)
                with self.assertRaises(ReviewError) as caught:
                    self.stage(
                        "x86_64-unknown-linux-gnu",
                        _elf(),
                        notices=(notice,),
                    )
                self.assertEqual(caught.exception.code, "DUPLICATE_ENTRY")
                self.assertFalse((self.tmp / "review").exists())

    def test_unsupported_target_fails(self):
        data = _elf()
        binary = self.source("carbon-desktop-gpui", data)
        with self.assertRaises(ReviewError) as caught:
            stage_review_directory(
                binary=binary,
                target="x86_64-unknown-freebsd",
                sha256=hashlib.sha256(data).hexdigest(),
                revision=REVISION,
                output=self.tmp / "review",
            )
        self.assertEqual(caught.exception.code, "UNSUPPORTED_TARGET")

    def test_symlinked_binary_is_rejected(self):
        real = self.source("carbon-desktop-gpui", _elf())
        link = self.tmp / "src" / "carbon-desktop-gpui-link"
        if not _try_symlink(real, link):
            self.skipTest("symbolic links are not available")
        with self.assertRaises(ReviewError) as caught:
            stage_review_directory(
                binary=link,
                target="x86_64-unknown-linux-gnu",
                sha256=hashlib.sha256(_elf()).hexdigest(),
                revision=REVISION,
                output=self.tmp / "review",
            )
        self.assertEqual(caught.exception.code, "UNSAFE_PATH")

    def test_optional_scenery_stays_separate(self):
        scenery = self.tmp / "scenery"
        scenery.mkdir()
        (scenery / "manifest.json").write_text("{}", encoding="utf-8")
        (scenery / "home.mp4").write_bytes(b"movie")

        report, output = self.stage(
            "x86_64-unknown-linux-gnu", _elf(), scenery_package=scenery
        )
        self.assertFalse((output / "scenery").exists())
        self.assertFalse((output / "home.mp4").exists())
        manifest = json.loads((output / MANIFEST_NAME).read_text(encoding="utf-8"))
        self.assertTrue(manifest["scenery"]["separate_package_checked"])
        self.assertFalse(manifest["scenery"]["staged"])
        self.assertEqual(manifest["scenery"]["entries"], 2)
        self.assertEqual((scenery / "home.mp4").read_bytes(), b"movie")
        self.assertEqual(report["entries"], 2)

    def test_scenery_subdirectory_is_rejected(self):
        scenery = self.tmp / "scenery"
        (scenery / "nested").mkdir(parents=True)
        with self.assertRaises(ReviewError) as caught:
            self.stage(
                "x86_64-unknown-linux-gnu", _elf(), scenery_package=scenery
            )
        self.assertEqual(caught.exception.code, "UNSAFE_ENTRY")

    def test_scenery_symlink_is_rejected(self):
        scenery = self.tmp / "scenery"
        scenery.mkdir()
        outside = self.tmp / "outside.mp4"
        outside.write_bytes(b"movie")
        if not _try_symlink(outside, scenery / "home.mp4"):
            self.skipTest("symbolic links are not available")
        with self.assertRaises(ReviewError) as caught:
            self.stage(
                "x86_64-unknown-linux-gnu", _elf(), scenery_package=scenery
            )
        self.assertEqual(caught.exception.code, "UNSAFE_ENTRY")

    def test_scenery_overlapping_output_is_rejected(self):
        scenery = self.tmp / "scenery"
        (scenery / "nested").mkdir(parents=True)
        with self.assertRaises(ReviewError) as caught:
            self.stage(
                "x86_64-unknown-linux-gnu",
                _elf(),
                output=scenery / "nested",
                scenery_package=scenery,
            )
        self.assertEqual(caught.exception.code, "SCENERY_NOT_SEPARATE")

    def test_staging_without_scenery_is_fine(self):
        report, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        manifest = json.loads((output / MANIFEST_NAME).read_text(encoding="utf-8"))
        self.assertFalse(manifest["scenery"]["separate_package_checked"])
        self.assertEqual(manifest["scenery"]["entries"], 0)
        self.assertEqual(report["entries"], 2)

    def test_stage_binds_final_validation_to_reviewed_sha(self):
        data = _elf()
        binary = self.source("carbon-desktop-gpui", data)
        output = self.tmp / "review"
        digest = hashlib.sha256(data).hexdigest()
        module = sys.modules[__name__]
        original = module.validate_review_directory
        seen: dict[str, object] = {}

        def spy(*args, **kwargs):
            seen.update(kwargs)
            return original(*args, **kwargs)

        with mock.patch.object(module, "validate_review_directory", side_effect=spy):
            stage_review_directory(
                binary=binary,
                target="x86_64-unknown-linux-gnu",
                sha256=digest,
                revision=REVISION,
                output=output,
            )
        self.assertEqual(seen.get("expect_sha256"), digest)


class TestValidate(ReviewCase):
    def test_round_trip_passes(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        report = validate_review_directory(
            output,
            expect_target="x86_64-unknown-linux-gnu",
            expect_revision=REVISION,
        )
        self.assertEqual(report["format"], "ELF")

    def test_tampered_binary_fails(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        binary = output / "carbon-desktop-gpui"
        data = bytearray(binary.read_bytes())
        data[-1] ^= 0xFF
        binary.write_bytes(bytes(data))
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(output)
        self.assertEqual(caught.exception.code, "DIGEST_MISMATCH")

    def test_tampered_manifest_revision_fails_expectation(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        manifest_path = output / MANIFEST_NAME
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        manifest["source_revision"] = "0" * 40
        manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(output, expect_revision=REVISION)
        self.assertEqual(caught.exception.code, "REVISION_MISMATCH")

    def test_target_expectation_fails(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(
                output, expect_target="x86_64-pc-windows-msvc"
            )
        self.assertEqual(caught.exception.code, "TARGET_MISMATCH")

    def test_extra_entry_fails(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        (output / "extra.txt").write_text("extra", encoding="utf-8")
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(output)
        self.assertEqual(caught.exception.code, "UNEXPECTED_ENTRY")

    def test_missing_binary_fails(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        (output / "carbon-desktop-gpui").unlink()
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(output)
        self.assertEqual(caught.exception.code, "MISSING_ARTIFACT")

    def test_unknown_manifest_key_fails(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        manifest_path = output / MANIFEST_NAME
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        manifest["absolute_path"] = "C:\\Users\\example"
        manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(output)
        self.assertEqual(caught.exception.code, "MANIFEST_INVALID")

    def test_non_regular_entry_fails(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        (output / "directory-entry").mkdir()
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(output)
        self.assertEqual(caught.exception.code, "UNEXPECTED_ENTRY")

    def test_symlinked_entry_fails(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        target = self.tmp / "outside.bin"
        target.write_bytes(b"outside")
        if not _try_symlink(target, output / "linked"):
            self.skipTest("symbolic links are not available")
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(output)
        self.assertEqual(caught.exception.code, "UNSAFE_ENTRY")

    def test_symlinked_review_directory_fails(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        link = self.tmp / "review-link"
        if not _try_symlink(output, link):
            self.skipTest("symbolic links are not available")
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(link)
        self.assertEqual(caught.exception.code, "UNSAFE_PATH")

    def test_expect_sha256_binds_validation(self):
        data = _elf()
        _, output = self.stage("x86_64-unknown-linux-gnu", data)
        report = validate_review_directory(
            output, expect_sha256=hashlib.sha256(data).hexdigest()
        )
        self.assertEqual(report["sha256"], hashlib.sha256(data).hexdigest())
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(output, expect_sha256="0" * 64)
        self.assertEqual(caught.exception.code, "DIGEST_MISMATCH")

    def test_duplicate_manifest_keys_fail(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        manifest_path = output / MANIFEST_NAME
        text = manifest_path.read_text(encoding="utf-8")
        target = '"target": "x86_64-unknown-linux-gnu"'
        manifest_path.write_text(
            text.replace(target, target + ", " + target, 1), encoding="utf-8"
        )
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(output)
        self.assertEqual(caught.exception.code, "MANIFEST_INVALID")

    def test_manifest_arch_mismatch_fails(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        manifest_path = output / MANIFEST_NAME
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        manifest["binary"]["arch"] = "aarch64"
        manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(output)
        self.assertEqual(caught.exception.code, "MANIFEST_INVALID")

    def test_manifest_version_mismatch_fails(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        manifest_path = output / MANIFEST_NAME
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        manifest["version"] = 1
        manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(output)
        self.assertEqual(caught.exception.code, "MANIFEST_INVALID")

    def test_manifest_non_string_target_fails(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        manifest_path = output / MANIFEST_NAME
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        manifest["target"] = ["x86_64-unknown-linux-gnu"]
        manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(output)
        self.assertEqual(caught.exception.code, "UNSUPPORTED_TARGET")

    def test_manifest_non_integer_version_fails(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        manifest_path = output / MANIFEST_NAME
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        manifest["version"] = "2"
        manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(output)
        self.assertEqual(caught.exception.code, "MANIFEST_INVALID")

    def test_manifest_excessive_nesting_fails(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        manifest_path = output / MANIFEST_NAME
        nested = "x"
        for _ in range(40):
            nested = [nested]
        manifest_path.write_bytes(json.dumps(nested).encode("utf-8"))
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(output)
        self.assertEqual(caught.exception.code, "MANIFEST_INVALID")

    def test_scenery_entries_without_checked_package_fail(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        manifest_path = output / MANIFEST_NAME
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        manifest["scenery"]["entries"] = 1
        manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(output)
        self.assertEqual(caught.exception.code, "MANIFEST_INVALID")

    @unittest.skipUnless(os.name == "posix", "POSIX execute bits only")
    def test_missing_execute_bit_fails_on_posix(self):
        _, output = self.stage("x86_64-unknown-linux-gnu", _elf())
        os.chmod(output / "carbon-desktop-gpui", 0o644)
        with self.assertRaises(ReviewError) as caught:
            validate_review_directory(output)
        self.assertEqual(caught.exception.code, "BINARY_NOT_EXECUTABLE")


class TestPayloadContractMatrix(ReviewCase):
    """Six-target payload contract matrix for the review directory.

    Every table row is driven by ``TARGETS`` so a newly reviewed target joins
    each group instead of silently missing coverage. Synthetic native headers
    only; no real executable, installer, archive or packaging tool is used.
    """

    _MACHINES = {
        ("PE", "x86_64"): 0x8664,
        ("PE", "aarch64"): 0xAA64,
        ("ELF", "x86_64"): 0x3E,
        ("ELF", "aarch64"): 0xB7,
        ("Mach-O", "x86_64"): 0x01000007,
        ("Mach-O", "aarch64"): 0x0100000C,
    }

    def native(self, target: str) -> bytes:
        spec = TARGETS[target]
        machine = self._MACHINES[(spec["format"], spec["arch"])]
        if spec["format"] == "PE":
            return _pe(machine)
        if spec["format"] == "ELF":
            return _elf(machine)
        return _macho(machine)

    def test_matrix_covers_every_reviewed_target(self):
        self.assertEqual(
            {(spec["format"], spec["arch"]) for spec in TARGETS.values()},
            set(self._MACHINES),
        )

    def test_positive_round_trip_per_target(self):
        rows = 0
        for target in TARGETS:
            with self.subTest(target=target):
                data = self.native(target)
                digest = hashlib.sha256(data).hexdigest()
                notice = self.source("LICENSE", NOTICE_BYTES)
                report, output = self.stage(
                    target,
                    data,
                    output=self.tmp / f"positive-{target}",
                    notices=(notice,),
                )
                manifest = json.loads(
                    (output / MANIFEST_NAME).read_text(encoding="utf-8")
                )
                self.assertEqual(manifest["target"], target)
                self.assertEqual(manifest["source_revision"], REVISION)
                self.assertEqual(
                    manifest["binary"]["name"], TARGETS[target]["entry"]
                )
                self.assertEqual(
                    manifest["binary"]["format"], TARGETS[target]["format"]
                )
                self.assertEqual(
                    manifest["binary"]["arch"], TARGETS[target]["arch"]
                )
                self.assertEqual(manifest["binary"]["bytes"], len(data))
                self.assertEqual(manifest["binary"]["sha256"], digest)
                self.assertEqual(manifest["notices"], [{
                    "name": "LICENSE",
                    "bytes": len(NOTICE_BYTES),
                    "sha256": hashlib.sha256(NOTICE_BYTES).hexdigest(),
                }])
                self.assertFalse(manifest["scenery"]["staged"])
                self.assertEqual(manifest["scenery"]["entries"], 0)
                identity = validate_review_directory(
                    output,
                    expect_target=target,
                    expect_revision=REVISION,
                    expect_sha256=digest,
                )
                self.assertEqual(identity, {
                    "target": target,
                    "revision": REVISION,
                    "format": TARGETS[target]["format"],
                    "arch": TARGETS[target]["arch"],
                    "sha256": digest,
                    "bytes": len(data),
                    "entries": 3,
                    "notices": 1,
                })
                self.assertEqual(report, identity)
                if os.name == "posix":
                    entry = output / TARGETS[target]["entry"]
                    self.assertEqual(os.stat(entry).st_mode & 0o777, 0o755)
                    self.assertEqual(
                        os.stat(output / "LICENSE").st_mode & 0o777, 0o644
                    )
                    self.assertEqual(
                        os.stat(output / MANIFEST_NAME).st_mode & 0o777, 0o644
                    )
                rows += 1
        self.assertEqual(rows, len(TARGETS))

    def test_cross_target_staging_refusal(self):
        rows = 0
        arch_refusals = 0
        format_refusals = 0
        for target in TARGETS:
            for other in TARGETS:
                if other == target:
                    continue
                with self.subTest(target=target, other=other):
                    output = self.tmp / f"cross-{target}-{other}"
                    with self.assertRaises(ReviewError) as caught:
                        self.stage(target, self.native(other), output=output)
                    error = caught.exception
                    self.assertFalse(os.path.lexists(output))
                    if TARGETS[other]["format"] == TARGETS[target]["format"]:
                        self.assertEqual(error.code, "NATIVE_ARCH_MISMATCH")
                        self.assertTrue(
                            error.detail.startswith(
                                f"{target} requires {TARGETS[target]['arch']}"
                            ),
                            error.detail,
                        )
                        arch_refusals += 1
                    else:
                        self.assertEqual(error.code, "NATIVE_FORMAT_MISMATCH")
                        self.assertTrue(
                            error.detail.startswith(
                                f"{target} requires {TARGETS[target]['format']}"
                            ),
                            error.detail,
                        )
                        format_refusals += 1
                    rows += 1
        self.assertEqual(rows, len(TARGETS) * (len(TARGETS) - 1))
        self.assertEqual(arch_refusals, len(TARGETS))
        self.assertEqual(format_refusals, len(TARGETS) * (len(TARGETS) - 2))

    def test_relabelled_container_refusal(self):
        rows = 0
        for target in TARGETS:
            for other in TARGETS:
                if other == target:
                    continue
                with self.subTest(target=target, other=other):
                    output = self.tmp / f"relabel-{target}-{other}"
                    self.stage(target, self.native(target), output=output)
                    path = output / MANIFEST_NAME
                    manifest = json.loads(path.read_text(encoding="utf-8"))
                    # Keep the relabelled manifest self-consistent so parsing
                    # succeeds; the requested target is compared later.
                    manifest["target"] = other
                    manifest["binary"].update({
                        "name": TARGETS[other]["entry"],
                        "format": TARGETS[other]["format"],
                        "arch": TARGETS[other]["arch"],
                    })
                    path.write_text(json.dumps(manifest), encoding="utf-8")
                    with self.assertRaises(ReviewError) as caught:
                        validate_review_directory(output, expect_target=target)
                    self.assertEqual(caught.exception.code, "TARGET_MISMATCH")
                    self.assertEqual(
                        caught.exception.detail,
                        f"expected {target}, recorded {other}",
                    )
                    # Without --expect-target the manifest still claims
                    # ``other`` while the payload is ``target``'s native
                    # binary, so validation must reach the payload check.
                    if TARGETS[other]["entry"] != TARGETS[target]["entry"]:
                        (output / TARGETS[target]["entry"]).rename(
                            output / TARGETS[other]["entry"]
                        )
                    with self.assertRaises(ReviewError) as caught:
                        validate_review_directory(output)
                    if TARGETS[other]["format"] != TARGETS[target]["format"]:
                        expected_code = "NATIVE_FORMAT_MISMATCH"
                        expected_detail = (
                            f"{other} requires {TARGETS[other]['format']}, "
                            f"found {TARGETS[target]['format']}"
                        )
                    else:
                        expected_code = "NATIVE_ARCH_MISMATCH"
                        expected_detail = (
                            f"{other} requires {TARGETS[other]['arch']}, "
                            f"found {TARGETS[target]['arch']}"
                        )
                    self.assertEqual(caught.exception.code, expected_code)
                    self.assertEqual(caught.exception.detail, expected_detail)
                    rows += 1
        self.assertEqual(rows, len(TARGETS) * (len(TARGETS) - 1))

    def test_scenery_smuggling_refusal(self):
        rows = 0
        for target in TARGETS:
            with self.subTest(target=target):
                _, output = self.stage(
                    target,
                    self.native(target),
                    output=self.tmp / f"scenery-dir-{target}",
                )
                (output / "scenery").mkdir()
                (output / "scenery" / "home.mp4").write_bytes(b"movie")
                with self.assertRaises(ReviewError) as caught:
                    validate_review_directory(output)
                self.assertEqual(caught.exception.code, "UNEXPECTED_ENTRY")
                self.assertEqual(
                    caught.exception.detail, "entry is not a regular file: scenery"
                )

                _, output = self.stage(
                    target,
                    self.native(target),
                    output=self.tmp / f"scenery-file-{target}",
                )
                (output / "scenery").write_bytes(b"not a directory")
                with self.assertRaises(ReviewError) as caught:
                    validate_review_directory(output)
                self.assertEqual(caught.exception.code, "UNEXPECTED_ENTRY")
                self.assertEqual(
                    caught.exception.detail, "unexpected entry: scenery"
                )
                rows += 1
        self.assertEqual(rows, len(TARGETS))

    @staticmethod
    def _manifest_strings(value):
        if isinstance(value, dict):
            for key, item in value.items():
                yield key
                yield from TestPayloadContractMatrix._manifest_strings(item)
        elif isinstance(value, list):
            for item in value:
                yield from TestPayloadContractMatrix._manifest_strings(item)
        elif isinstance(value, str):
            yield value

    def test_manifest_privacy_per_target(self):
        rows = 0
        markers = ("timestamp", "created_at", "hostname", "username", "path")
        for target in TARGETS:
            with self.subTest(target=target):
                notice = self.source("LICENSE", NOTICE_BYTES)
                _, output = self.stage(
                    target,
                    self.native(target),
                    output=self.tmp / f"privacy-{target}",
                    notices=(notice,),
                )
                text = (output / MANIFEST_NAME).read_text(encoding="utf-8")
                manifest = json.loads(text)
                self.assertEqual(set(manifest), MANIFEST_KEYS)
                self.assertEqual(set(manifest["binary"]), BINARY_KEYS)
                self.assertEqual(set(manifest["scenery"]), SCENERY_KEYS)
                for entry in manifest["notices"]:
                    self.assertEqual(set(entry), NOTICE_KEYS)
                for value in self._manifest_strings(manifest):
                    self.assertNotIn("/", value)
                    self.assertNotIn("\\", value)
                    self.assertNotIn(str(self.tmp), value)
                    for marker in markers:
                        self.assertNotIn(marker, value.lower())
                rows += 1
        self.assertEqual(rows, len(TARGETS))


class TestCli(ReviewCase):
    def run_cli(self, argv: list[str]) -> int:
        with (
            contextlib.redirect_stdout(io.StringIO()),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            return main(argv)

    def test_unknown_flag_is_usage_error(self):
        self.assertEqual(self.run_cli(["--nope"]), 2)

    def test_no_mode_is_usage_error(self):
        self.assertEqual(self.run_cli([]), 2)

    def test_help_exits_zero(self):
        self.assertEqual(self.run_cli(["--help"]), 0)

    def test_self_test_cannot_be_combined(self):
        self.assertEqual(self.run_cli(["--self-test", "--binary", "x"]), 2)

    def test_stage_and_validate_together_is_usage_error(self):
        self.assertEqual(
            self.run_cli(["--binary", "x", "--validate", "y"]),
            2,
        )

    def test_missing_staging_option_is_usage_error(self):
        self.assertEqual(
            self.run_cli([
                "--binary", "x",
                "--target", "x86_64-unknown-linux-gnu",
            ]),
            2,
        )

    def test_expect_sha256_without_validate_is_usage_error(self):
        self.assertEqual(
            self.run_cli(["--expect-sha256", "0" * 64]),
            2,
        )

    def test_blank_cli_values_are_rejected(self):
        self.assertEqual(self.run_cli(["--validate", ""]), 2)
        self.assertEqual(self.run_cli(["--validate", "   "]), 2)
        self.assertEqual(self.run_cli(["--binary", ""]), 2)

    def test_explicit_dot_validate_is_not_blank_usage_error(self):
        with tempfile.TemporaryDirectory(prefix="carbon-dot-") as temp:
            old = os.getcwd()
            os.chdir(temp)
            try:
                code = self.run_cli(["--validate", "."])
            finally:
                os.chdir(old)
        self.assertNotEqual(code, 2)

    def test_cli_stage_then_validate(self):
        data = _elf()
        binary = self.source("carbon-desktop-gpui", data)
        output = self.tmp / "review"
        digest = hashlib.sha256(data).hexdigest()
        args = [
            "--binary", str(binary),
            "--target", "x86_64-unknown-linux-gnu",
            "--sha256", digest,
            "--source-revision", REVISION,
            "--output", str(output),
        ]
        self.assertEqual(self.run_cli(args), 0)
        self.assertEqual(
            self.run_cli([
                "--validate", str(output),
                "--expect-target", "x86_64-unknown-linux-gnu",
                "--expect-revision", REVISION,
                "--expect-sha256", digest,
            ]),
            0,
        )

    def test_malformed_digest_fails_closed(self):
        data = _elf()
        binary = self.source("carbon-desktop-gpui", data)
        self.assertEqual(
            self.run_cli([
                "--binary", str(binary),
                "--target", "x86_64-unknown-linux-gnu",
                "--sha256", "ABC",
                "--source-revision", REVISION,
                "--output", str(self.tmp / "review"),
            ]),
            1,
        )
        self.assertFalse((self.tmp / "review").exists())


def _run_self_test() -> int:
    module = sys.modules.get(__name__)
    if module is None:
        print(
            "stage-gpui-review-directory.py: self-test module is not importable",
            file=sys.stderr,
        )
        return 1
    suite = unittest.defaultTestLoader.loadTestsFromModule(module)
    result = unittest.TextTestRunner(verbosity=1).run(suite)
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    raise SystemExit(main())
