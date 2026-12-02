#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Verify the deployed documentation site and screenshot root (slice S8).

The deploy job runs this after `actions/deploy-pages` to prove that the live
Pages site serves the assembled artifact it just uploaded:

- the banner and ``docs/source.json`` name the reviewed contract pin;
- ``docs/source.json`` ``deployment_revision`` and ``manifest.json`` ``commit``
  name the captured tip;
- every published PNG matches its manifest hash and byte count;
- the public manifest keeps the public schema and carries no runner paths;
- the site root stays 404 with no ``index.html``.

Usage::

    python scripts/verify_published_site.py --pin <40-hex> --capture <40-hex>
    python scripts/verify_published_site.py --self-test
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import time
import unittest
import urllib.error
import urllib.request

DEFAULT_BASE_URL = "https://carbon-mine.github.io/carbon-desktop"
MANIFEST_SCHEMA = "carbon-readme-screenshots-public/v1"
SOURCE_SCHEMA = "carbon-desktop-docs-source/v1"
REQUIRED_IDS = ("library-wide", "library-compact", "instance-compact")
COMMIT_RE = re.compile(r"^[0-9a-f]{40}$")
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"

USAGE = """usage: python scripts/verify_published_site.py --pin SHA --capture SHA [OPTIONS]
       python scripts/verify_published_site.py --self-test

OPTIONS:
  --base-url URL            published site base (default: %s)
  --pin SHA                 reviewed content pin (40 lowercase hex)
  --capture SHA             captured deployment tip (40 lowercase hex)
  --retries N               read attempts before failing (default: 10)
  --delay SECONDS           delay between attempts (default: 15)
  --self-test               run this file's unittest suite
  --help                    print this usage and exit 0
""" % DEFAULT_BASE_URL


class FetchError(Exception):
    """A network read failed; retry is meaningful."""


def default_fetch(url: str) -> tuple[int, bytes]:
    request = urllib.request.Request(url, headers={"User-Agent": "carbon-desktop-docs-site/1"})
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            return int(response.status), response.read()
    except urllib.error.HTTPError as exc:
        return int(exc.code), exc.read()
    except urllib.error.URLError as exc:
        raise FetchError(f"{url}: {exc.reason}") from exc


def _read_json(body: bytes, label: str, findings: list[str]) -> dict | None:
    try:
        payload = json.loads(body.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        findings.append(f"CHECK FAILED PUBLISHED_JSON_INVALID: {label} is not valid JSON: {exc}")
        return None
    if not isinstance(payload, dict):
        findings.append(f"CHECK FAILED PUBLISHED_JSON_INVALID: {label} must be a JSON object")
        return None
    return payload


def check_published_site(
    fetch,
    *,
    base_url: str = DEFAULT_BASE_URL,
    pin: str,
    capture: str,
) -> list[str]:
    """Return every failed claim about the deployed site. Empty means green."""

    findings: list[str] = []
    base = base_url.rstrip("/")

    def read(path: str, label: str) -> tuple[int, bytes]:
        try:
            return fetch(base + path)
        except FetchError as exc:
            findings.append(f"CHECK FAILED PUBLISHED_UNREACHABLE: {label}: {exc}")
            return 0, b""
        except Exception as exc:  # pragma: no cover - injected transports vary
            findings.append(f"CHECK FAILED PUBLISHED_UNREACHABLE: {label}: {exc}")
            return 0, b""

    status, body = read("/docs/", "docs index")
    if status != 200:
        findings.append(f"CHECK FAILED PUBLISHED_DOCS_STATUS: /docs/ returned HTTP {status}")
    else:
        text = body.decode("utf-8", errors="replace")
        if f'data-site-commit="{pin}"' not in text:
            findings.append(
                "CHECK FAILED PUBLISHED_BANNER_MISSING: the banner does not carry the full pin"
            )
        if f"Pinned to {pin[:7]}" not in text:
            findings.append(
                "CHECK FAILED PUBLISHED_BANNER_MISSING: the banner does not show the short pin"
            )
        if "Unpublished preview" in text:
            findings.append(
                "CHECK FAILED PUBLISHED_BANNER_MODE: a preview label reached the published site"
            )

    status, body = read("/docs/source.json", "docs/source.json")
    source = _read_json(body, "docs/source.json", findings) if status == 200 else None
    if status != 200:
        findings.append(f"CHECK FAILED PUBLISHED_SOURCE_STATUS: /docs/source.json returned HTTP {status}")
    elif source is not None:
        if source.get("schema") != SOURCE_SCHEMA:
            findings.append("CHECK FAILED PUBLISHED_SOURCE_SCHEMA: unexpected source.json schema")
        if source.get("build_mode") != "publication":
            findings.append("CHECK FAILED PUBLISHED_SOURCE_MODE: source.json is not a publication")
        if source.get("revision") != pin:
            findings.append(
                "CHECK FAILED PUBLISHED_REVISION_MISMATCH: source.json revision does not name the pin"
            )
        if source.get("deployment_revision") != capture:
            findings.append(
                "CHECK FAILED PUBLISHED_DEPLOYMENT_MISMATCH: source.json deployment_revision "
                "does not name the capture"
            )
        expected_url = f"https://github.com/carbon-mine/carbon-desktop/commit/{pin}"
        if source.get("pinned_url") != expected_url:
            findings.append(
                "CHECK FAILED PUBLISHED_PINNED_URL: source.json pinned_url does not name the pin"
            )

    status, body = read("/docs/version-index.json", "docs/version-index.json")
    index = _read_json(body, "docs/version-index.json", findings) if status == 200 else None
    if status != 200:
        findings.append(
            f"CHECK FAILED PUBLISHED_VERSION_INDEX_STATUS: /docs/version-index.json returned HTTP {status}"
        )
    elif index is not None:
        channel = index.get("channels", {}).get("current", {}) if isinstance(index.get("channels"), dict) else {}
        if channel.get("commit") != pin:
            findings.append(
                "CHECK FAILED PUBLISHED_VERSION_INDEX: the current channel does not name the pin"
            )
        versions = index.get("versions")
        if not isinstance(versions, list) or len(versions) != 1:
            findings.append(
                "CHECK FAILED PUBLISHED_VERSION_INDEX: exactly one version entry is required"
            )
        elif not isinstance(versions[0], dict) or versions[0].get("commit") != pin:
            findings.append(
                "CHECK FAILED PUBLISHED_VERSION_INDEX: the version entry does not name the pin"
            )

    status, body = read("/manifest.json", "manifest.json")
    manifest = _read_json(body, "manifest.json", findings) if status == 200 else None
    if status != 200:
        findings.append(f"CHECK FAILED PUBLISHED_MANIFEST_STATUS: /manifest.json returned HTTP {status}")
    elif manifest is not None:
        if manifest.get("schema") != MANIFEST_SCHEMA:
            findings.append("CHECK FAILED PUBLISHED_MANIFEST_SCHEMA: unexpected manifest schema")
        if manifest.get("commit") != capture:
            findings.append(
                "CHECK FAILED PUBLISHED_MANIFEST_COMMIT: manifest.json commit does not name the capture"
            )
        if "executable" in manifest or "seed" in manifest:
            findings.append(
                "CHECK FAILED PUBLISHED_MANIFEST_PATHS: manifest.json publishes runner paths"
            )
        shots = manifest.get("screenshots")
        if not isinstance(shots, list) or not shots:
            findings.append("CHECK FAILED PUBLISHED_MANIFEST_SCHEMA: screenshots must be a non-empty list")
            shots = []
        ids = {shot.get("id") for shot in shots if isinstance(shot, dict)}
        for required in REQUIRED_IDS:
            if required not in ids:
                findings.append(
                    f"CHECK FAILED PUBLISHED_MANIFEST_SCHEMA: manifest.json is missing {required!r}"
                )
        for shot in shots:
            if not isinstance(shot, dict):
                continue
            file_name = shot.get("file")
            if not isinstance(file_name, str) or not file_name or "/" in file_name or "\\" in file_name:
                findings.append(
                    "CHECK FAILED PUBLISHED_MANIFEST_SCHEMA: screenshot file must be a bare name"
                )
                continue
            shot_status, shot_body = read(f"/{file_name}", file_name)
            if shot_status != 200:
                findings.append(f"CHECK FAILED PUBLISHED_ASSET_STATUS: /{file_name} returned HTTP {shot_status}")
                continue
            if not shot_body.startswith(PNG_SIGNATURE):
                findings.append(f"CHECK FAILED PUBLISHED_ASSET_TYPE: {file_name} is not a PNG")
            if len(shot_body) != shot.get("bytes"):
                findings.append(
                    f"CHECK FAILED PUBLISHED_ASSET_BYTES: {file_name} is {len(shot_body)} bytes, "
                    f"manifest declares {shot.get('bytes')}"
                )
            if hashlib.sha256(shot_body).hexdigest() != shot.get("sha256"):
                findings.append(
                    f"CHECK FAILED PUBLISHED_ASSET_HASH: {file_name} sha256 does not match manifest.json"
                )

    status, _ = read("/", "site root")
    if status != 404:
        findings.append(
            f"CHECK FAILED PUBLISHED_ROOT_STATUS: the site root must stay 404, got HTTP {status}"
        )
    return findings


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(usage=USAGE, add_help=False)
    parser.add_argument("--base-url", default=DEFAULT_BASE_URL)
    parser.add_argument("--pin", default=None)
    parser.add_argument("--capture", default=None)
    parser.add_argument("--retries", type=int, default=10)
    parser.add_argument("--delay", type=float, default=15.0)
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--help", "-h", action="store_true")
    try:
        args, unknown = parser.parse_known_args(list(sys.argv[1:] if argv is None else argv))
    except SystemExit:
        print("verify_published_site.py: USAGE_ERROR: invalid arguments", file=sys.stderr)
        return 2
    if unknown:
        print(f"verify_published_site.py: USAGE_ERROR: unknown flag: {unknown[0]}", file=sys.stderr)
        return 2
    if args.help:
        print(USAGE, end="")
        return 0
    if args.self_test:
        return _run_self_test()
    if not args.pin or not COMMIT_RE.match(args.pin):
        print("verify_published_site.py: USAGE_ERROR: --pin must be 40 lowercase hex characters", file=sys.stderr)
        return 2
    if not args.capture or not COMMIT_RE.match(args.capture):
        print(
            "verify_published_site.py: USAGE_ERROR: --capture must be 40 lowercase hex characters",
            file=sys.stderr,
        )
        return 2

    attempts = max(1, args.retries)
    findings: list[str] = []
    for attempt in range(1, attempts + 1):
        findings = check_published_site(
            default_fetch, base_url=args.base_url, pin=args.pin, capture=args.capture
        )
        if not findings:
            print(
                f"verify_published_site.py: OK (published site: {args.base_url}, "
                f"pin={args.pin}, capture={args.capture})"
            )
            return 0
        if attempt < attempts:
            time.sleep(max(0.0, args.delay))
    for finding in findings:
        print(finding, file=sys.stderr)
    return 1


# ---------------------------------------------------------------------------
# Self-test (stdlib unittest; no network)
# ---------------------------------------------------------------------------
PIN = "a" * 40
CAPTURE = "b" * 40
BASE = "https://example.invalid/carbon-desktop"


def _png_bytes() -> bytes:
    return PNG_SIGNATURE + b"\x00\x00\x00\rIHDR" + b"\x00\x00\x04\xb0\x00\x00\x02\x76" + b"\x00" * 8


def _site() -> dict[str, tuple[int, bytes]]:
    pages = {}

    def add(path: str, body: bytes, status: int = 200) -> None:
        pages[BASE + path] = (status, body)

    png = _png_bytes()
    shots = []
    for index, shot_id in enumerate(REQUIRED_IDS):
        data = png + bytes([index])
        add(f"/{shot_id}.png", data)
        shots.append(
            {
                "id": shot_id,
                "file": f"{shot_id}.png",
                "alt": f"{shot_id} view",
                "width": 1200,
                "height": 700,
                "bytes": len(data),
                "sha256": hashlib.sha256(data).hexdigest(),
            }
        )
    manifest = {
        "schema": MANIFEST_SCHEMA,
        "commit": CAPTURE,
        "screenshots": shots,
    }
    source = {
        "schema": SOURCE_SCHEMA,
        "revision": PIN,
        "deployment_revision": CAPTURE,
        "pinned_url": f"https://github.com/carbon-mine/carbon-desktop/commit/{PIN}",
        "build_mode": "publication",
    }
    index = {
        "channels": {"current": {"commit": PIN}},
        "versions": [{"commit": PIN, "default": True}],
    }
    html = (
        f'<a data-site-commit="{PIN}" href="https://github.com/carbon-mine/carbon-desktop/commit/{PIN}">'
        f"Pinned to {PIN[:7]}</a>"
    )
    add("/docs/", html.encode("utf-8"))
    add("/docs/source.json", json.dumps(source).encode("utf-8"))
    add("/docs/version-index.json", json.dumps(index).encode("utf-8"))
    add("/manifest.json", json.dumps(manifest).encode("utf-8"))
    add("/", b"not found", 404)
    return pages


def _fetch_from(pages: dict[str, tuple[int, bytes]]):
    def fetch(url: str) -> tuple[int, bytes]:
        if url not in pages:
            raise FetchError(f"{url}: 404")
        return pages[url]

    return fetch


def _rewrite(pages: dict[str, tuple[int, bytes]], path: str, key: str, value) -> None:
    status, body = pages[BASE + path]
    payload = json.loads(body)
    payload[key] = value
    pages[BASE + path] = (status, json.dumps(payload).encode("utf-8"))


class TestPublishedSite(unittest.TestCase):
    def check(self, pages=None) -> list[str]:
        return check_published_site(_fetch_from(pages or _site()), base_url=BASE, pin=PIN, capture=CAPTURE)

    def test_valid_site_passes(self):
        self.assertEqual(self.check(), [])

    def test_banner_pin_mismatch_fails(self):
        pages = _site()
        pages[BASE + "/docs/"] = (200, b"<html>Unpublished preview</html>")
        findings = self.check(pages)
        self.assertTrue(any("PUBLISHED_BANNER" in f for f in findings), findings)

    def test_source_revision_mismatch_fails(self):
        pages = _site()
        _rewrite(pages, "/docs/source.json", "revision", "c" * 40)
        self.assertTrue(any("PUBLISHED_REVISION_MISMATCH" in f for f in self.check(pages)))

    def test_deployment_mismatch_fails(self):
        pages = _site()
        _rewrite(pages, "/docs/source.json", "deployment_revision", "c" * 40)
        self.assertTrue(any("PUBLISHED_DEPLOYMENT_MISMATCH" in f for f in self.check(pages)))

    def test_manifest_commit_mismatch_fails(self):
        pages = _site()
        _rewrite(pages, "/manifest.json", "commit", "c" * 40)
        self.assertTrue(any("PUBLISHED_MANIFEST_COMMIT" in f for f in self.check(pages)))

    def test_manifest_schema_change_fails(self):
        pages = _site()
        _rewrite(pages, "/manifest.json", "schema", "carbon-readme-screenshots/v1")
        self.assertTrue(any("PUBLISHED_MANIFEST_SCHEMA" in f for f in self.check(pages)))

    def test_manifest_runner_paths_fail(self):
        pages = _site()
        _rewrite(pages, "/manifest.json", "executable", "C:\\Users\\runner\\app.exe")
        self.assertTrue(any("PUBLISHED_MANIFEST_PATHS" in f for f in self.check(pages)))

    def test_missing_required_id_fails(self):
        pages = _site()
        status, body = pages[BASE + "/manifest.json"]
        manifest = json.loads(body)
        manifest["screenshots"] = manifest["screenshots"][:2]
        pages[BASE + "/manifest.json"] = (status, json.dumps(manifest).encode("utf-8"))
        self.assertTrue(any("missing" in f for f in self.check(pages)))

    def test_asset_hash_mismatch_fails(self):
        pages = _site()
        url = BASE + "/library-wide.png"
        status, body = pages[url]
        pages[url] = (status, body + b"x")
        self.assertTrue(any("PUBLISHED_ASSET_BYTES" in f or "PUBLISHED_ASSET_HASH" in f for f in self.check(pages)))

    def test_missing_asset_fails(self):
        pages = _site()
        del pages[BASE + "/instance-compact.png"]
        self.assertTrue(any("PUBLISHED_ASSET_STATUS" in f for f in self.check(pages)))

    def test_root_must_stay_404(self):
        pages = _site()
        pages[BASE + "/"] = (200, b"<html>index</html>")
        self.assertTrue(any("PUBLISHED_ROOT_STATUS" in f for f in self.check(pages)))

    def test_version_index_mismatch_fails(self):
        pages = _site()
        _rewrite(pages, "/docs/version-index.json", "versions", [{"commit": "c" * 40}])
        self.assertTrue(any("PUBLISHED_VERSION_INDEX" in f for f in self.check(pages)))

    def test_unreachable_docs_fails_without_raising(self):
        def fetch(url: str):
            raise FetchError("offline")

        findings = check_published_site(fetch, base_url=BASE, pin=PIN, capture=CAPTURE)
        self.assertTrue(any("PUBLISHED_UNREACHABLE" in f for f in findings), findings)


class TestCli(unittest.TestCase):
    def test_invalid_pin_is_usage_error(self):
        self.assertEqual(main(["--pin", "abc", "--capture", CAPTURE]), 2)

    def test_invalid_capture_is_usage_error(self):
        self.assertEqual(main(["--pin", PIN, "--capture", "abc"]), 2)

    def test_unknown_flag_is_usage_error(self):
        self.assertEqual(main(["--nope"]), 2)


def _run_self_test() -> int:
    module = sys.modules.get(__name__)
    if module is None:
        print("verify_published_site.py: self-test module is not importable", file=sys.stderr)
        return 1
    suite = unittest.defaultTestLoader.loadTestsFromModule(module)
    result = unittest.TextTestRunner(verbosity=1).run(suite)
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    raise SystemExit(main())
