#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Assemble one GitHub Pages artifact: README screenshots plus ``/docs/`` (S8).

The workflow downloads the ``readme-screenshots-<sha>`` capture artifact,
builds the documentation site from the contract pin, and calls this script to
produce the single deployable root::

    .site-build/pages/
      library-wide.png
      library-compact.png
      instance-compact.png
      manifest.json
      docs/

The capture manifest is the path-free public projection of the capture
artifact's manifest. The capture artifact's internal schema is not republished:
the public manifest keeps ``carbon-readme-screenshots-public/v1`` for existing
consumers, and runner and fixture paths never reach the published root. Nothing
is written unless every check passes.

Usage::

    python scripts/assemble_pages.py
    python scripts/assemble_pages.py --check-capture
    python scripts/assemble_pages.py --capture DIR --site DIR --output DIR
    python scripts/assemble_pages.py --self-test
"""

from __future__ import annotations

import hashlib
import json
import re
import shutil
import struct
import sys
import tempfile
import unittest
from datetime import datetime
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent

CAPTURE_SCHEMA = "carbon-readme-screenshots/v1"
MANIFEST_SCHEMA = "carbon-readme-screenshots-public/v1"
DOCS_SOURCE_SCHEMA = "carbon-desktop-docs-source/v1"
REQUIRED_IDS = ("library-wide", "library-compact", "instance-compact")
REQUIRED_KEYS = ("id", "file", "alt", "width", "height", "bytes", "sha256")
README_REPO_PATH = "docs/readme-screenshots/README.md"

MAX_ASSET_BYTES = 25 * 1024 * 1024
TOTAL_ASSET_BYTES = 50 * 1024 * 1024

COMMIT_RE = re.compile(r"^[0-9a-f]{40}$")
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
PATH_LEAKS = ("C:\\Users", "/home/", "%APPDATA%", "\\AppData\\")

USAGE = """usage: python scripts/assemble_pages.py [MODE] [OPTIONS]

MODES (mutually exclusive):
  (no mode)                 validate the capture and assemble the Pages root
  --check-capture           validate the downloaded capture only
  --self-test               run this file's unittest suite
  --help                    print this usage and exit 0

OPTIONS:
  --capture PATH            downloaded screenshot capture
                            (default: .site-build/capture)
  --site PATH               built documentation directory
                            (default: .site-build/site/docs)
  --output PATH             assembled Pages root (default: .site-build/pages)
"""


class AssemblyError(Exception):
    """A distinct, user-facing assembly failure."""


def _sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _display_path(path: Path) -> str:
    try:
        return path.resolve().relative_to(REPO_ROOT).as_posix()
    except ValueError:
        return path.as_posix()


def _display_target(path: Path) -> str:
    """A success message never prints an absolute user path."""

    try:
        return path.resolve().relative_to(REPO_ROOT).as_posix()
    except ValueError:
        return f"<external>/{path.name}"


def _fail(code: str, message: str) -> AssemblyError:
    return AssemblyError(f"assemble_pages.py: {code}: {message}")


def _read_json(path: Path) -> object:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except OSError as exc:
        raise _fail("CAPTURE_MISSING", f"{_display_path(path)} is unreadable ({exc.strerror or exc})")
    except json.JSONDecodeError as exc:
        raise _fail("CAPTURE_MANIFEST_INVALID", f"{_display_path(path)} is not valid JSON: {exc}")


def _parse_timestamp(value: object) -> None:
    if not isinstance(value, str) or not value.strip():
        raise _fail("CAPTURE_MANIFEST_INVALID", "manifest.json generatedAt must be a string")
    try:
        datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        raise _fail(
            "CAPTURE_MANIFEST_INVALID",
            f"manifest.json generatedAt {value!r} is not ISO 8601",
        )


def validate_capture(capture_dir: Path) -> dict:
    """Validate the capture manifest and every PNG; return the curated manifest."""

    capture_dir = Path(capture_dir)
    manifest_path = capture_dir / "manifest.json"
    if not manifest_path.is_file():
        raise _fail(
            "CAPTURE_MISSING",
            f"{_display_path(manifest_path)} is missing; download the readme-screenshots artifact first",
        )
    manifest = _read_json(manifest_path)
    if not isinstance(manifest, dict):
        raise _fail("CAPTURE_MANIFEST_INVALID", "manifest.json must be a JSON object")

    schema = manifest.get("schema")
    if schema != CAPTURE_SCHEMA:
        raise _fail(
            "CAPTURE_SCHEMA_UNSUPPORTED",
            f"manifest.json schema must be {CAPTURE_SCHEMA!r} (got {schema!r}); "
            "refuse an unversioned schema change",
        )

    commit = manifest.get("commit")
    if not isinstance(commit, str) or not COMMIT_RE.match(commit):
        raise _fail(
            "CAPTURE_MANIFEST_INVALID",
            f"manifest.json commit must be a full 40-character lowercase hex SHA (got {commit!r})",
        )
    _parse_timestamp(manifest.get("generatedAt"))
    appearance = manifest.get("appearance")
    if not isinstance(appearance, str) or not appearance.strip():
        raise _fail("CAPTURE_MANIFEST_INVALID", "manifest.json appearance must be a non-empty string")
    repository = manifest.get("repository")
    if not isinstance(repository, str) or not repository.strip():
        raise _fail("CAPTURE_MANIFEST_INVALID", "manifest.json repository must be a non-empty string")

    shots = manifest.get("screenshots")
    if not isinstance(shots, list) or not shots:
        raise _fail("CAPTURE_MANIFEST_INVALID", "manifest.json screenshots must be a non-empty list")

    curated: list[dict] = []
    seen_ids: set[str] = set()
    seen_files: set[str] = set()
    total_bytes = 0
    for shot in shots:
        if not isinstance(shot, dict):
            raise _fail("CAPTURE_SCREENSHOT_INVALID", "manifest.json screenshot entries must be objects")
        missing = [key for key in REQUIRED_KEYS if key not in shot]
        if missing:
            raise _fail(
                "CAPTURE_SCREENSHOT_INVALID",
                f"manifest.json screenshot is missing {missing[0]!r}",
            )
        shot_id = shot.get("id")
        file_name = shot.get("file")
        alt = shot.get("alt")
        if not isinstance(shot_id, str) or not shot_id:
            raise _fail("CAPTURE_SCREENSHOT_INVALID", "manifest.json screenshot id must be a non-empty string")
        if not isinstance(alt, str) or not alt.strip():
            raise _fail("CAPTURE_SCREENSHOT_INVALID", f"manifest.json {shot_id} alt must be non-empty")
        if (
            not isinstance(file_name, str)
            or not file_name
            or "/" in file_name
            or "\\" in file_name
            or file_name in (".", "..")
            or not file_name.lower().endswith(".png")
        ):
            raise _fail(
                "CAPTURE_UNSAFE_FILE",
                f"manifest.json {shot_id} file must be a bare .png name (got {file_name!r})",
            )
        if file_name.endswith(".first.png") or file_name.endswith(".second.png"):
            raise _fail(
                "CAPTURE_UNSAFE_FILE",
                f"manifest.json {shot_id} names an intermediate capture {file_name!r}",
            )
        if shot_id in seen_ids:
            raise _fail("CAPTURE_SCREENSHOT_INVALID", f"manifest.json id {shot_id!r} is duplicated")
        if file_name in seen_files:
            raise _fail("CAPTURE_SCREENSHOT_INVALID", f"manifest.json file {file_name!r} is duplicated")
        seen_ids.add(shot_id)
        seen_files.add(file_name)

        try:
            width = int(shot.get("width"))
            height = int(shot.get("height"))
            declared_bytes = int(shot.get("bytes"))
        except (TypeError, ValueError):
            raise _fail(
                "CAPTURE_SCREENSHOT_INVALID",
                f"manifest.json {file_name} width/height/bytes must be integers",
            )
        if width < 100 or height < 100:
            raise _fail(
                "CAPTURE_SCREENSHOT_INVALID",
                f"manifest.json {file_name} width/height must be at least 100 (got {width}x{height})",
            )
        sha256 = shot.get("sha256")
        if not isinstance(sha256, str) or not SHA256_RE.match(sha256):
            raise _fail(
                "CAPTURE_SCREENSHOT_INVALID",
                f"manifest.json {file_name} sha256 must be 64 lowercase hex characters",
            )

        asset = capture_dir / file_name
        if not asset.is_file():
            raise _fail("CAPTURE_FILE_MISSING", f"{_display_path(asset)} is missing")
        data = asset.read_bytes()
        total_bytes += len(data)
        if len(data) != declared_bytes:
            raise _fail(
                "CAPTURE_BYTES_MISMATCH",
                f"{file_name} is {len(data)} bytes but manifest.json declares {declared_bytes}",
            )
        if len(data) > MAX_ASSET_BYTES:
            raise _fail("CAPTURE_OVERSIZED", f"{file_name} is above the 25 MiB per-file cap")
        if hashlib.sha256(data).hexdigest() != sha256:
            raise _fail("CAPTURE_HASH_MISMATCH", f"{file_name} sha256 does not match manifest.json")
        if not data.startswith(PNG_SIGNATURE):
            raise _fail("CAPTURE_SCREENSHOT_INVALID", f"{file_name} is not a PNG")
        curated.append(
            {
                "id": shot_id,
                "file": file_name,
                "alt": alt,
                "width": width,
                "height": height,
                "bytes": len(data),
                "sha256": sha256,
            }
        )

    if total_bytes > TOTAL_ASSET_BYTES:
        raise _fail("CAPTURE_OVERSIZED", "capture assets exceed the 50 MiB total cap")
    missing_ids = [required for required in REQUIRED_IDS if required not in seen_ids]
    if missing_ids:
        raise _fail(
            "CAPTURE_MISSING_ID",
            f"manifest.json is missing required screenshot id {missing_ids[0]!r}",
        )

    curated.sort(key=lambda shot: shot["id"])
    public = {
        "schema": MANIFEST_SCHEMA,
        "repository": repository,
        "commit": commit,
        "sourceRef": manifest.get("sourceRef"),
        "generatedAt": manifest["generatedAt"],
        "appearance": appearance,
        "screenshots": curated,
    }
    serialized = json.dumps(public, indent=2, sort_keys=True, ensure_ascii=False)
    for marker in PATH_LEAKS:
        if marker in serialized:
            raise _fail(
                "CAPTURE_PATH_LEAK",
                f"the public manifest would publish the path marker {marker!r}",
            )
    return public


def check_docs_receipt(site_dir: Path, manifest: dict) -> None:
    """The built docs receipt must name the same deployment revision as the capture."""

    site_dir = Path(site_dir)
    source_path = site_dir / "source.json"
    if not source_path.is_file():
        raise _fail(
            "DOCS_SOURCE_MISSING",
            f"{_display_path(source_path)} is missing; build the documentation site first",
        )
    source = _read_json(source_path)
    if not isinstance(source, dict):
        raise _fail("DOCS_SOURCE_INVALID", "source.json must be a JSON object")
    if source.get("schema") != DOCS_SOURCE_SCHEMA:
        raise _fail(
            "DOCS_SOURCE_INVALID",
            f"source.json schema must be {DOCS_SOURCE_SCHEMA!r} (got {source.get('schema')!r})",
        )
    if source.get("build_mode") != "publication":
        raise _fail(
            "DOCS_BUILD_MODE",
            "source.json build_mode must be 'publication' to assemble a deployable root "
            f"(got {source.get('build_mode')!r})",
        )
    revision = source.get("revision")
    if not isinstance(revision, str) or not COMMIT_RE.match(revision):
        raise _fail(
            "DOCS_SOURCE_INVALID",
            f"source.json revision must be a full 40-character lowercase hex SHA (got {revision!r})",
        )
    deployment = source.get("deployment_revision")
    if not isinstance(deployment, str) or not COMMIT_RE.match(deployment):
        raise _fail(
            "DOCS_SOURCE_INVALID",
            "source.json deployment_revision must be a full 40-character lowercase hex SHA "
            f"(got {deployment!r})",
        )
    if deployment != manifest["commit"]:
        raise _fail(
            "DOCS_REVISION_MISMATCH",
            "source.json deployment_revision must equal the capture manifest commit "
            f"{manifest['commit']} (got {deployment})",
        )
    screenshots = source.get("screenshots")
    if isinstance(screenshots, dict) and screenshots.get("commit") not in (None, manifest["commit"]):
        raise _fail(
            "DOCS_REVISION_MISMATCH",
            "source.json screenshots.commit must equal the capture manifest commit",
        )


def check_readme_schema(readme: Path = REPO_ROOT / README_REPO_PATH) -> None:
    """The published layout documentation must name the public manifest schema."""

    try:
        text = Path(readme).read_text(encoding="utf-8")
    except OSError as exc:
        raise _fail("README_MISSING", f"{_display_path(Path(readme))} is unreadable ({exc.strerror or exc})")
    if MANIFEST_SCHEMA not in text:
        raise _fail(
            "README_SCHEMA_DRIFT",
            f"{README_REPO_PATH} must document the public manifest schema {MANIFEST_SCHEMA!r}",
        )
    if CAPTURE_SCHEMA in text:
        raise _fail(
            "README_SCHEMA_DRIFT",
            f"{README_REPO_PATH} names the internal capture schema {CAPTURE_SCHEMA!r} "
            "as the public manifest schema",
        )


def assemble(
    capture_dir: Path = REPO_ROOT / ".site-build" / "capture",
    site_dir: Path = REPO_ROOT / ".site-build" / "site" / "docs",
    output: Path = REPO_ROOT / ".site-build" / "pages",
    *,
    check_readme: bool = True,
) -> dict:
    """Validate, then atomically replace the assembled root. Nothing is written on failure."""

    capture_dir = Path(capture_dir)
    site_dir = Path(site_dir)
    output = Path(output)
    manifest = validate_capture(capture_dir)
    check_docs_receipt(site_dir, manifest)
    if check_readme:
        check_readme_schema()

    staging = output.parent / f".{output.name}.staging"
    if staging.exists():
        shutil.rmtree(staging)
    try:
        (staging / "docs").mkdir(parents=True)
        for shot in manifest["screenshots"]:
            shutil.copyfile(capture_dir / shot["file"], staging / shot["file"])
        shutil.copytree(site_dir, staging / "docs", dirs_exist_ok=True)
        (staging / "manifest.json").write_bytes(
            (json.dumps(manifest, indent=2, sort_keys=True, ensure_ascii=False) + "\n").encode(
                "utf-8"
            )
        )
        expected = {shot["file"] for shot in manifest["screenshots"]} | {"manifest.json", "docs"}
        entries = {entry.name for entry in staging.iterdir()}
        unexpected = sorted(entries - expected)
        if unexpected:
            raise _fail("ASSEMBLE_UNEXPECTED_FILE", f"staged root has unexpected entry {unexpected[0]!r}")
        if not (staging / "docs" / "index.html").is_file():
            raise _fail("DOCS_MISSING_INDEX", "the built docs directory has no index.html")
        if output.exists():
            shutil.rmtree(output)
        staging.rename(output)
    finally:
        if staging.exists():
            shutil.rmtree(staging, ignore_errors=True)

    docs_files = sum(1 for entry in (output / "docs").rglob("*") if entry.is_file())
    return {
        "screenshots": len(manifest["screenshots"]),
        "docs_files": docs_files,
        "commit": manifest["commit"],
        "output": output,
    }


def _parse_args(argv: list[str]) -> dict:
    opts = {
        "help": False,
        "self_test": False,
        "check_capture": False,
        "capture": REPO_ROOT / ".site-build" / "capture",
        "site": REPO_ROOT / ".site-build" / "site" / "docs",
        "output": REPO_ROOT / ".site-build" / "pages",
    }
    modes: list[str] = []
    index = 0
    while index < len(argv):
        argument = argv[index]
        if argument == "--help" or argument == "-h":
            opts["help"] = True
        elif argument == "--self-test":
            modes.append("self-test")
            opts["self_test"] = True
        elif argument == "--check-capture":
            modes.append("check-capture")
            opts["check_capture"] = True
        elif argument in ("--capture", "--site", "--output"):
            if index + 1 >= len(argv):
                raise ValueError(f"{argument} requires a value")
            index += 1
            opts[argument.lstrip("-")] = Path(argv[index])
        else:
            raise ValueError(f"unknown flag: {argument}")
        index += 1
    if len(modes) > 1:
        raise ValueError(f"modes are mutually exclusive: {', '.join(modes)}")
    return opts


def main(argv: list[str] | None = None) -> int:
    arguments = list(sys.argv[1:] if argv is None else argv)
    try:
        opts = _parse_args(arguments)
    except ValueError as exc:
        print(f"assemble_pages.py: USAGE_ERROR: {exc}", file=sys.stderr)
        return 2
    if opts["help"]:
        print(USAGE, end="")
        return 0
    if opts["self_test"]:
        return _run_self_test()

    try:
        if opts["check_capture"]:
            manifest = validate_capture(opts["capture"])
            print(
                f"assemble_pages.py: OK (mode=check-capture, screenshots={len(manifest['screenshots'])}, "
                f"commit={manifest['commit']})"
            )
            return 0
        result = assemble(opts["capture"], opts["site"], opts["output"])
    except AssemblyError as exc:
        print(exc, file=sys.stderr)
        return 1

    print(
        f"assemble_pages.py: OK (mode=assemble, screenshots={result['screenshots']}, "
        f"docs_files={result['docs_files']}, commit={result['commit']}, "
        f"output={_display_target(result['output'])})"
    )
    return 0


# ---------------------------------------------------------------------------
# Self-test (stdlib unittest; synthetic trees, no network, no git)
# ---------------------------------------------------------------------------
CAPTURE_SHA = "b" * 40
PIN_SHA = "a" * 40
README_TEXT = (
    "# README screenshots\n\n"
    "Schema `carbon-readme-screenshots-public/v1`, published by the documentation workflow.\n"
)


def _png_bytes(width: int = 800, height: int = 600) -> bytes:
    return (
        PNG_SIGNATURE
        + struct.pack(">I", 13)
        + b"IHDR"
        + struct.pack(">II", width, height)
        + b"\x08\x06\x00\x00\x00"
        + b"\x00\x00\x00\x00"
    )


class Fixture:
    def __init__(self, root: Path, *, commit: str = CAPTURE_SHA) -> None:
        self.root = root
        self.capture = root / "capture"
        self.site = root / "site"
        self.output = root / "pages"
        self.readme = root / "README.md"
        self.commit = commit
        self.shots = []
        self.capture.mkdir(parents=True)
        self.site.mkdir(parents=True)
        for index, shot_id in enumerate(REQUIRED_IDS):
            file_name = f"{shot_id}.png"
            data = _png_bytes(1200 + index, 700 + index)
            (self.capture / file_name).write_bytes(data)
            self.shots.append(
                {
                    "id": shot_id,
                    "file": file_name,
                    "alt": f"{shot_id} capture",
                    "width": 1200 + index,
                    "height": 700 + index,
                    "bytes": len(data),
                    "sha256": hashlib.sha256(data).hexdigest(),
                    "windowRect": {"left": 0, "top": 0, "right": 1, "bottom": 1},
                    "stats": {"uniform": False},
                    "stableTwoGrab": True,
                }
            )
        self.manifest = {
            "schema": CAPTURE_SCHEMA,
            "generatedAt": "2026-12-02T00:00:00Z",
            "commit": commit,
            "sourceRef": "refs/heads/main",
            "repository": "carbon-mine/carbon-desktop",
            "appearance": "dark",
            "executable": "C:\\Users\\runner\\carbon-desktop-gpui.exe",
            "seed": {"fixture_root": "C:\\Users\\runner\\fixtures"},
            "screenshots": self.shots,
        }
        (self.capture / "manifest.json").write_text(
            json.dumps(self.manifest), encoding="utf-8", newline="\n"
        )
        self.source = {
            "schema": DOCS_SOURCE_SCHEMA,
            "revision": PIN_SHA,
            "deployment_revision": commit,
            "route": "/docs/",
            "build_mode": "publication",
            "screenshots": {"commit": commit, "manifest": "manifest.json"},
        }
        (self.site / "source.json").write_text(
            json.dumps(self.source), encoding="utf-8", newline="\n"
        )
        (self.site / "index.html").write_text("<html>docs</html>\n", encoding="utf-8", newline="\n")
        self.readme.write_text(README_TEXT, encoding="utf-8", newline="\n")

    def write_manifest(self, manifest: dict | None = None) -> None:
        (self.capture / "manifest.json").write_text(
            json.dumps(manifest if manifest is not None else self.manifest),
            encoding="utf-8",
            newline="\n",
        )

    def build(self) -> "Fixture":
        assemble(self.capture, self.site, self.output, check_readme=False)
        return self


class AssemblyTestCase(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)

    def fixture(self, **kw) -> Fixture:
        return Fixture(self.root, **kw)

    def fails(self, fixture: Fixture, code: str, **kw):
        with self.assertRaises(AssemblyError) as caught:
            assemble(
                kw.get("capture", fixture.capture),
                kw.get("site", fixture.site),
                kw.get("output", fixture.output),
                check_readme=kw.get("check_readme", False),
            )
        self.assertIn(code, str(caught.exception))
        self.assertFalse(fixture.output.exists(), "a failed assembly must write nothing")
        return caught.exception


class TestValidAssembly(AssemblyTestCase):
    def test_layout_is_exact(self):
        fx = self.fixture().build()
        entries = {entry.name for entry in fx.output.iterdir()}
        self.assertEqual(
            entries,
            {"library-wide.png", "library-compact.png", "instance-compact.png", "manifest.json", "docs"},
        )
        self.assertFalse((fx.output / "index.html").exists())
        self.assertTrue((fx.output / "docs" / "index.html").is_file())

    def test_public_manifest_is_path_free_and_sorted(self):
        fx = self.fixture().build()
        manifest = json.loads((fx.output / "manifest.json").read_text(encoding="utf-8"))
        text = (fx.output / "manifest.json").read_text(encoding="utf-8")
        self.assertEqual(manifest["schema"], MANIFEST_SCHEMA)
        self.assertNotIn("executable", manifest)
        self.assertNotIn("seed", manifest)
        self.assertEqual([shot["id"] for shot in manifest["screenshots"]], sorted(REQUIRED_IDS))
        for marker in PATH_LEAKS:
            self.assertNotIn(marker, text)
        for shot in manifest["screenshots"]:
            self.assertEqual(
                set(shot), {"id", "file", "alt", "width", "height", "bytes", "sha256"}
            )

    def test_manifest_is_deterministic(self):
        fx = self.fixture().build()
        first = (fx.output / "manifest.json").read_bytes()
        second_fixture = Fixture(self.root / "second")
        second_fixture.build()
        self.assertEqual(first, (second_fixture.output / "manifest.json").read_bytes())

    def test_rebuild_replaces_stale_entries(self):
        fx = self.fixture().build()
        (fx.output / "index.html").write_text("stale", encoding="utf-8")
        assemble(fx.capture, fx.site, fx.output, check_readme=False)
        self.assertFalse((fx.output / "index.html").exists())


class TestCaptureValidation(AssemblyTestCase):
    def test_schema_mismatch_fails(self):
        fx = self.fixture()
        fx.manifest["schema"] = MANIFEST_SCHEMA
        fx.write_manifest()
        self.fails(fx, "CAPTURE_SCHEMA_UNSUPPORTED")

    def test_missing_required_id_fails(self):
        fx = self.fixture()
        fx.manifest["screenshots"] = fx.shots[:2]
        fx.write_manifest()
        self.fails(fx, "CAPTURE_MISSING_ID")

    def test_hash_mismatch_fails(self):
        fx = self.fixture()
        (fx.capture / "library-wide.png").write_bytes(_png_bytes(10, 10))
        self.fails(fx, "CAPTURE_HASH_MISMATCH")

    def test_bytes_mismatch_fails(self):
        fx = self.fixture()
        fx.shots[0]["bytes"] = fx.shots[0]["bytes"] + 1
        fx.write_manifest()
        self.fails(fx, "CAPTURE_BYTES_MISMATCH")

    def test_path_traversal_file_fails(self):
        fx = self.fixture()
        fx.shots[0]["file"] = "../escape.png"
        fx.write_manifest()
        self.fails(fx, "CAPTURE_UNSAFE_FILE")

    def test_intermediate_capture_fails(self):
        fx = self.fixture()
        fx.shots[0]["file"] = "library-wide.first.png"
        fx.write_manifest()
        self.fails(fx, "CAPTURE_UNSAFE_FILE")

    def test_bad_timestamp_fails(self):
        fx = self.fixture()
        fx.manifest["generatedAt"] = "yesterday"
        fx.write_manifest()
        self.fails(fx, "CAPTURE_MANIFEST_INVALID")

    def test_bad_commit_fails(self):
        fx = self.fixture()
        fx.manifest["commit"] = "abc"
        fx.write_manifest()
        self.fails(fx, "CAPTURE_MANIFEST_INVALID")

    def test_duplicate_id_fails(self):
        fx = self.fixture()
        fx.shots[1]["id"] = fx.shots[0]["id"]
        fx.write_manifest()
        self.fails(fx, "CAPTURE_SCREENSHOT_INVALID")

    def test_oversized_asset_fails(self):
        fx = self.fixture()
        data = _png_bytes(1, 1) + b"\x00" * (MAX_ASSET_BYTES + 1)
        (fx.capture / fx.shots[0]["file"]).write_bytes(data)
        fx.shots[0]["bytes"] = len(data)
        fx.shots[0]["sha256"] = hashlib.sha256(data).hexdigest()
        fx.write_manifest()
        self.fails(fx, "CAPTURE_OVERSIZED")


class TestDocsReceipt(AssemblyTestCase):
    def test_preview_receipt_fails(self):
        fx = self.fixture()
        fx.source["build_mode"] = "preview"
        (fx.site / "source.json").write_text(json.dumps(fx.source), encoding="utf-8")
        self.fails(fx, "DOCS_BUILD_MODE")

    def test_deployment_mismatch_fails(self):
        fx = self.fixture()
        fx.source["deployment_revision"] = PIN_SHA
        (fx.site / "source.json").write_text(json.dumps(fx.source), encoding="utf-8")
        self.fails(fx, "DOCS_REVISION_MISMATCH")

    def test_missing_source_fails(self):
        fx = self.fixture()
        (fx.site / "source.json").unlink()
        self.fails(fx, "DOCS_SOURCE_MISSING")

    def test_missing_docs_index_fails(self):
        fx = self.fixture()
        (fx.site / "index.html").unlink()
        self.fails(fx, "DOCS_MISSING_INDEX")


class TestReadmeSchema(unittest.TestCase):
    def _write(self, text: str) -> Path:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        path = Path(tmp.name) / "README.md"
        path.write_text(text, encoding="utf-8", newline="\n")
        return path

    def test_repository_readme_matches_the_emitted_schema(self):
        check_readme_schema()

    def test_capture_schema_drift_fails(self):
        with self.assertRaises(AssemblyError) as caught:
            check_readme_schema(self._write("`carbon-readme-screenshots/v1`\n"))
        self.assertIn("README_SCHEMA_DRIFT", str(caught.exception))

    def test_missing_schema_fails(self):
        with self.assertRaises(AssemblyError) as caught:
            check_readme_schema(self._write("nothing here\n"))
        self.assertIn("README_SCHEMA_DRIFT", str(caught.exception))


class TestCli(AssemblyTestCase):
    def test_unknown_flag_is_usage_error(self):
        self.assertEqual(main(["--nope"]), 2)

    def test_check_capture_mode(self):
        fx = self.fixture()
        self.assertEqual(main(["--check-capture", "--capture", str(fx.capture)]), 0)

    def test_full_cli_assembly(self):
        fx = self.fixture()
        code = main(
            [
                "--capture",
                str(fx.capture),
                "--site",
                str(fx.site),
                "--output",
                str(fx.output),
            ]
        )
        # The repository README is checked by default and is valid.
        self.assertEqual(code, 0)
        self.assertTrue((fx.output / "manifest.json").is_file())


def _run_self_test() -> int:
    module = sys.modules.get(__name__)
    if module is None:
        print("assemble_pages.py: self-test module is not importable", file=sys.stderr)
        return 1
    suite = unittest.defaultTestLoader.loadTestsFromModule(module)
    result = unittest.TextTestRunner(verbosity=1).run(suite)
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    raise SystemExit(main())
