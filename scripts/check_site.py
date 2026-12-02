#!/usr/bin/env python3
"""Validate the built Carbon Desktop user documentation site.

Slice S5 of the documentation-site plan. ``scripts/build_site.py`` owns the
contract rule set; this module imports it instead of re-implementing it, so the
two entry points cannot drift.

Modes
-----
``python scripts/check_site.py``
    Run the unit suite, then validate ``.site-build/site/docs`` when it exists.
``python scripts/check_site.py --self-test``
    Run only the unit suite in this file.
``python scripts/check_site.py --check-source [--contract PATH]``
    Validate ``docs/site-source.json`` (or ``PATH``) without building.
``python scripts/check_site.py --print-tip``
    Print the content tip (newest commit that changed ``docs-site/``).
``python scripts/check_site.py [--site ROOT | --dist DIR] [--preview|--local]``
    Validate a built tree. ``--site`` accepts either the assemble-style site
    root (with ``docs/``) or the exported docs directory itself.
``python scripts/check_site.py --assemble-root DIR``
    Validate the assembled Pages artifact root.

Stdlib only. No Cargo, no rustc, no linker. PNG dimensions are read from the
IHDR chunk with :mod:`struct`, never an imaging library.

The checkers are the only way tests reach git behaviour: every test injects a
scripted ``git`` object, or (for the A04 isolated-repository proof) creates a
throwaway repository in ``tempfile.TemporaryDirectory``.
"""

from __future__ import annotations

import copy
import hashlib
import importlib.util
import io
import json
import re
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib
from contextlib import redirect_stderr, redirect_stdout
from dataclasses import dataclass, field
from html.parser import HTMLParser
from pathlib import Path
from typing import Any, Callable, Iterable, Sequence

SCRIPT_DIR = Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import build_site  # noqa: E402  (path is prepared above)

REPOSITORY = build_site.REPOSITORY
SITE_ORIGIN = build_site.SITE_ORIGIN
BASE_PATH = build_site.BASE_PATH
DOCS_BASE_PATH = build_site.DOCS_BASE_PATH
CONTRACT_REPO_PATH = build_site.CONTRACT_REPO_PATH
CONTRACT_SCHEMA_VERSION = build_site.SCHEMA_VERSION
SOCIAL_CARD_SIZE = build_site.SOCIAL_CARD_SIZE
PNG_SIGNATURE = build_site.PNG_SIGNATURE

# Published inputs. The extra design-system entries make the diff gate usable by
# the scripted test doubles, whose ``diff_quiet`` matches path prefixes exactly.
PUBLISHED_PATHS = (
    "docs-site",
    "design-system",
    "design-system/inherited",
    "design-system/tokens.css",
    "design-system/fonts.css",
    "design-system/verify_seed.py",
    "design-system/source-lock.json",
)

INTERNAL_DIRS = (
    "handoff",
    "owner-review",
    "discovery",
    "adr",
    "critical-review",
    "release-gates",
    "dev-notes",
    "implementation",
    "gpui-parity",
)

REQUIRED_META = (
    "description",
    "og:type",
    "og:site_name",
    "og:title",
    "og:description",
    "og:url",
    "og:image",
    "og:image:type",
    "og:image:width",
    "og:image:height",
    "og:image:alt",
    "twitter:card",
    "twitter:title",
    "twitter:image",
    "twitter:image:alt",
)

MAX_ASSET_BYTES = 25 * 1024 * 1024
TOTAL_ASSET_BYTES = 50 * 1024 * 1024
COMMIT_RE = re.compile(r"^[0-9a-f]{40}$")
LASTMOD_RE = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")

SOURCE_SCHEMA = "carbon-desktop-docs-source/v1"
MANIFEST_SCHEMA = "carbon-readme-screenshots-public/v1"
BUILD_MODES = ("publication", "preview", "local")

SECRET_PATTERNS: tuple[tuple[str, re.Pattern[str]], ...] = (
    ("GitHub personal access token", re.compile(r"ghp_[A-Za-z0-9]{20,}")),
    ("GitHub fine-grained token", re.compile(r"github_pat_[A-Za-z0-9_]{20,}")),
    ("bearer credential", re.compile(r"Bearer\s+[A-Za-z0-9._\-]+")),
    ("private key block", re.compile(r"-----BEGIN [A-Z ]*PRIVATE KEY-----")),
    ("OAuth client id", re.compile(r"client_id\s*=")),
    ("Windows user home", re.compile(r"C:\\Users\\")),
    ("Unix user home", re.compile(r"/home/")),
    ("Windows environment variable", re.compile(r"%APPDATA%")),
    ("Windows AppData path", re.compile(r"\\AppData\\")),
    (
        "device code",
        re.compile(
            r"(?i:code)[^.\n]{0,40}\b[A-Z0-9]{4,8}-[A-Z0-9]{4,8}\b"
        ),
    ),
    (
        "account UUID",
        re.compile(
            r"(?:[A-Z][a-z]+[^.\n]{0,60})?"
            r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}",
        ),
    ),
    (
        "email address",
        re.compile(r"[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}"),
    ),
)

SECRET_ALLOWLIST = (
    "example.invalid",
    "user@example.invalid",
    "YOUR_CLIENT_ID",
    "<client-id>",
    "(placeholder)",
)


# ---------------------------------------------------------------------------
# Result types
# ---------------------------------------------------------------------------
@dataclass(frozen=True)
class Finding:
    """One failed check. ``code`` is stable; ``message`` states the reason."""

    code: str
    message: str


@dataclass(frozen=True)
class Report:
    """A check result. Empty ``errors`` means the check passed."""

    errors: list = field(default_factory=list)

    def __bool__(self) -> bool:  # a passing report is truthy
        return not self.errors


def _fail(code: str, message: str) -> Finding:
    return Finding(code, message)


# ---------------------------------------------------------------------------
# Small helpers
# ---------------------------------------------------------------------------
def _read_json(path: Any) -> Any:
    try:
        return json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError):
        return None


def _sha256_file(path: Any) -> str:
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def _sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _posix(path: Path | str) -> str:
    return Path(path).as_posix()


def _norm_ws(text: str) -> str:
    return re.sub(r"\s+", " ", text).strip()


def _strip_origin(target: str) -> str:
    for prefix in (SITE_ORIGIN, SITE_ORIGIN.rstrip("/")):
        if target.startswith(prefix):
            return target[len(prefix) :] or "/"
    return target


def _split_target(href: str) -> tuple[str, str]:
    path, _, fragment = href.partition("#")
    path = path.split("?", 1)[0]
    return path, fragment


def _docs_relative(target: str) -> str | None:
    """Return a docs-base-relative path, or ``None`` when outside the docs base."""

    target = _strip_origin(target.strip())
    if target in ("", "/"):
        return None
    if target == DOCS_BASE_PATH.rstrip("/"):
        return ""
    if target.startswith(DOCS_BASE_PATH):
        return target[len(DOCS_BASE_PATH) :]
    return None


def _internal_prefix(rel: str) -> str | None:
    """Return the forbidden internal-docs prefix named by ``rel``, if any."""

    parts = [part for part in rel.replace("\\", "/").split("/") if part not in ("", ".")]
    if parts and parts[0] == "docs":
        parts = parts[1:]
    if not parts:
        return None
    first = parts[0]
    if first in INTERNAL_DIRS or first.startswith("dev-"):
        return first
    return None


def _has_artifacts(rel: str) -> bool:
    parts = [part for part in rel.replace("\\", "/").split("/") if part]
    return "artifacts" in parts or ".artifacts" in parts


def _permitted_repo_link(href: str, revision: str | None) -> bool:
    """True for the two permitted internal-document link forms."""

    match = re.match(
        rf"^{re.escape(REPOSITORY)}/(?:blob|tree)/([0-9a-f]{{40}})/(.+)$", href
    )
    if match is None:
        match = re.match(r"^/(?:blob|tree)/([0-9a-f]{40})/(.+)$", href)
    if match is None:
        return False
    return revision is not None and match.group(1) == revision


def _repo_link_path(href: str) -> str | None:
    match = re.match(
        rf"^{re.escape(REPOSITORY)}/(?:blob|tree)/[^/]+/(.+)$", href
    )
    if match is None:
        match = re.match(r"^/(?:blob|tree)/[^/]+/(.+)$", href)
    return match.group(1) if match else None


def _slug_for_file(docs_dir: Path, file: Path) -> str | None:
    try:
        rel = file.parent.relative_to(docs_dir).as_posix()
    except ValueError:
        return None
    return "index" if rel == "." else rel


def _resolve_docs_target(docs_dir: Path, rel: str) -> Path | None:
    rel = rel.lstrip("/")
    if rel == "":
        candidate = docs_dir / "index.html"
        return candidate if candidate.is_file() else None
    target = docs_dir / rel
    if target.is_dir():
        index = target / "index.html"
        return index if index.is_file() else None
    if target.is_file():
        return target
    if target.suffix == "":
        index = target / "index.html"
        if index.is_file():
            return index
        html = target.with_suffix(".html")
        if html.is_file():
            return html
    return None


# ---------------------------------------------------------------------------
# HTML parsing (stdlib only)
# ---------------------------------------------------------------------------
class _PageParser(HTMLParser):
    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.elements: list[tuple[str, dict]] = []
        self.anchors: list[dict] = []
        self.metas: list[tuple[str, str]] = []
        self.links: list[dict] = []
        self.srcs: list[tuple[str, str]] = []
        self.titles: list[str] = []
        self.ids: set[str] = set()
        self.navs: list[list[dict]] = []
        self._open_anchors: list[dict] = []
        self._nav_frames: list[list[dict]] = []
        self._title: list[str] | None = None

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        values = {key: (value if value is not None else "") for key, value in attrs}
        self.elements.append((tag, values))
        if values.get("id"):
            self.ids.add(values["id"])
        if tag == "title":
            self._title = []
        elif tag == "meta":
            key = values.get("property") or values.get("name")
            if key:
                self.metas.append((key, values.get("content", "")))
        elif tag == "link":
            self.links.append(values)
        elif tag == "a":
            record = {"href": values.get("href", ""), "attrs": values, "text": []}
            self.anchors.append(record)
            self._open_anchors.append(record)
            for frame in self._nav_frames:
                frame.append(record)
        elif tag == "nav":
            self._nav_frames.append([])
        elif tag in ("img", "script"):
            if values.get("src"):
                self.srcs.append((tag, values["src"]))

    def handle_startendtag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        self.handle_starttag(tag, attrs)
        self.handle_endtag(tag)

    def handle_endtag(self, tag: str) -> None:
        if tag == "title" and self._title is not None:
            self.titles.append("".join(self._title))
            self._title = None
        elif tag == "a" and self._open_anchors:
            self._open_anchors.pop()
        elif tag == "nav" and self._nav_frames:
            self.navs.append(self._nav_frames.pop())

    def handle_data(self, data: str) -> None:
        if self._title is not None:
            self._title.append(data)
        for record in self._open_anchors:
            record["text"].append(data)


def parse_page(html: str) -> dict:
    parser = _PageParser()
    parser.feed(html)
    parser.close()
    for anchor in parser.anchors:
        anchor["text"] = _norm_ws("".join(anchor["text"]))
    return {
        "elements": parser.elements,
        "anchors": parser.anchors,
        "metas": parser.metas,
        "links": parser.links,
        "srcs": parser.srcs,
        "titles": parser.titles,
        "ids": parser.ids,
        "navs": parser.navs,
    }


def _meta_values(parsed: dict, key: str) -> list[str]:
    return [value for name, value in parsed["metas"] if name == key]


def _canonical_values(parsed: dict) -> list[str]:
    return [
        link.get("href", "")
        for link in parsed["links"]
        if "canonical" in link.get("rel", "").split()
    ]


def _has_noindex(parsed: dict) -> bool:
    for name, value in parsed["metas"]:
        if name == "robots" and "noindex" in value.lower():
            return True
    return False


def _lifecycle(parsed: dict) -> str | None:
    for tag, attrs in parsed["elements"]:
        for key in ("data-lifecycle", "data-status"):
            if key in attrs:
                return attrs[key]
    return None


# ---------------------------------------------------------------------------
# Contract, source and index
# ---------------------------------------------------------------------------
def check_source(
    path: Any,
    *,
    git: Any = None,
    pin_tree: Any = None,
    require_pin: bool = True,
    require_on_main: bool = False,
) -> Report:
    """Validate a contract file. Returns findings instead of raising.

    ``require_pin=False`` is the explicit preview-only mode: the shape is still
    checked, but the pin object need not exist in a clean pull-request clone.
    ``require_on_main`` is only available with the strict pin check.
    """

    path = Path(path)
    try:
        if not require_pin:
            contract = build_site.load_and_validate_source(path, require_pin=False)
        elif git is not None:
            contract = build_site.load_and_validate_source(path, git=git)
        else:
            contract = build_site.load_and_validate_source(path, pin_tree=pin_tree)
        if require_on_main:
            if not require_pin or git is None:
                raise build_site.ContractError(
                    "site-source.json: --require-on-main requires a strict pin check",
                    code="CONTRACT_PIN_ON_MAIN_UNCHECKED",
                )
            pin = contract.channel["commit"]
            if not git.is_ancestor(pin, "origin/main"):
                raise build_site.ContractError(
                    f"site-source.json: pinned commit {pin} is not reachable from origin/main",
                    code="CONTRACT_PIN_NOT_ON_MAIN",
                )
    except build_site.ContractError as exc:
        return Report([Finding(exc.code, exc.message)])
    return Report()


def _load_contract(docs_dir: Path, repo_root: Any) -> tuple[dict | None, str, list[Finding]]:
    errors: list[Finding] = []
    path = docs_dir / "site-source.json"
    if not path.is_file():
        fallback = Path(repo_root) if repo_root else build_site.REPO_ROOT
        candidate = fallback / CONTRACT_REPO_PATH
        if candidate.is_file():
            path = candidate
        else:
            errors.append(
                Finding(
                    "CONTRACT_MISSING",
                    f"no docs/site-source.json in the checked tree or at {candidate}",
                )
            )
            return None, "", errors
    data = _read_json(path)
    if not isinstance(data, dict):
        errors.append(Finding("CONTRACT_SCHEMA_VERSION", f"unreadable contract: {path}"))
        return None, "", errors
    return data, _sha256_file(path), errors


def _check_version_index(
    docs_dir: Path,
    contract: dict | None,
    contract_sha: str,
    page_slugs: Iterable[str],
) -> list[Finding]:
    errors: list[Finding] = []
    path = docs_dir / "version-index.json"
    if not path.is_file():
        return [Finding("VERSION_INDEX_MISSING", "version-index.json is missing")]
    index = _read_json(path)
    if not isinstance(index, dict):
        return [Finding("VERSION_INDEX_SCHEMA", "version-index.json is not a JSON object")]

    expected_schema = (
        contract.get("schema_version") if isinstance(contract, dict) else CONTRACT_SCHEMA_VERSION
    )
    if index.get("schema_version") != expected_schema:
        errors.append(
            Finding(
                "VERSION_INDEX_SCHEMA",
                f"version-index.json schema_version must be {expected_schema!r} "
                f"(got {index.get('schema_version')!r})",
            )
        )

    generated = index.get("generated_from") or {}
    if not isinstance(generated, dict) or generated.get("sha256") != contract_sha:
        errors.append(
            Finding(
                "VERSION_INDEX_GENERATED_FROM",
                "version-index.json generated_from.sha256 does not match "
                "docs/site-source.json",
            )
        )

    channels = index.get("channels") or {}
    contract_channel = contract.get("channel") if isinstance(contract, dict) else None
    if not isinstance(channels, dict) or not isinstance(contract_channel, dict):
        errors.append(
            Finding(
                "VERSION_INDEX_CHANNEL",
                "version-index.json channels must repeat the contract channel "
                f"(expected display 'Current')",
            )
        )
    else:
        recorded = channels.get(contract_channel.get("name"))
        if recorded != contract_channel:
            errors.append(
                Finding(
                    "VERSION_INDEX_CHANNEL",
                    "version-index.json channels."
                    f"{contract_channel.get('name')} must equal the contract channel "
                    f"including display 'Current' (got {recorded!r})",
                )
            )

    versions = index.get("versions")
    if not isinstance(versions, list) or not versions:
        errors.append(
            Finding("VERSION_INDEX_VERSIONS", "version-index.json versions must be a non-empty list")
        )
        recorded_slugs: list[str] = []
    else:
        entry = versions[0]
        if not isinstance(entry, dict):
            errors.append(
                Finding("VERSION_INDEX_VERSIONS", "version-index.json versions[0] must be an object")
            )
            recorded_slugs = []
        else:
            commit = entry.get("commit")
            if not isinstance(commit, str) or not COMMIT_RE.match(commit):
                errors.append(
                    Finding(
                        "VERSION_INDEX_VERSIONS",
                        "version-index.json versions[0].commit must be a full "
                        f"40-character lowercase hex SHA (got {commit!r})",
                    )
                )
            elif isinstance(contract_channel, dict) and commit != contract_channel.get("commit"):
                errors.append(
                    Finding(
                        "VERSION_INDEX_VERSIONS",
                        "version-index.json versions[0].commit must equal the contract pin "
                        f"{contract_channel.get('commit')} (got {commit!r})",
                    )
                )
            if entry.get("route") != "/docs/":
                errors.append(
                    Finding(
                        "VERSION_INDEX_VERSIONS",
                        "version-index.json versions[0].route must be '/docs/' "
                        f"(got {entry.get('route')!r})",
                    )
                )
            recorded_slugs = entry.get("slugs") if isinstance(entry.get("slugs"), list) else []

    actual = set(page_slugs)
    recorded = set(recorded_slugs)
    missing = sorted(actual - recorded)
    extra = sorted(recorded - actual)
    if missing or extra:
        detail = []
        if missing:
            detail.append(f"missing {missing[0]!r}")
        if extra:
            detail.append(f"unexpected {extra[0]!r}")
        errors.append(
            Finding(
                "VERSION_INDEX_SLUGS",
                "version-index.json slugs must equal the built page set: " + ", ".join(detail),
            )
        )
    return errors


def _check_source_receipt(
    source: dict | None,
    contract: dict | None,
    *,
    expect: str | None,
) -> list[Finding]:
    errors: list[Finding] = []
    if not isinstance(source, dict):
        return [Finding("SOURCE_MISSING", "source.json is missing")]

    if source.get("schema") != SOURCE_SCHEMA:
        errors.append(
            Finding(
                "SOURCE_SCHEMA",
                f"source.json schema must be {SOURCE_SCHEMA!r} (got {source.get('schema')!r})",
            )
        )

    mode = source.get("build_mode")
    if mode not in BUILD_MODES:
        errors.append(
            Finding(
                "SOURCE_BUILD_MODE_INVALID",
                f"source.json build_mode is {mode!r}; expected one of {BUILD_MODES}",
            )
        )
        return errors

    if expect is not None and mode != expect:
        errors.append(
            Finding(
                "PREVIEW_REQUIRED" if expect == "preview" else "BUILD_MODE_MISMATCH",
                f"expected a {expect} build but source.json says {mode!r}",
            )
        )

    channel = contract.get("channel") if isinstance(contract, dict) else None
    revision = source.get("revision")
    deployment = source.get("deployment_revision")

    if mode == "preview":
        for key in ("revision", "deployment_revision", "pinned_url"):
            if key in source:
                errors.append(
                    Finding(
                        "SOURCE_PREVIEW_REVISIONS_PRESENT",
                        f"preview source.json must not carry {key!r} (found {source.get(key)!r})",
                    )
                )
        if source.get("inputs") != "working-tree":
            errors.append(
                Finding(
                    "SOURCE_PREVIEW_PROVENANCE",
                    "preview source.json must record inputs == 'working-tree'",
                )
            )
        if source.get("publishable") is not False:
            errors.append(
                Finding(
                    "SOURCE_PREVIEW_PROVENANCE",
                    "preview source.json must record publishable == false",
                )
            )
    elif mode == "local":
        if source.get("inputs") != "working-tree" or source.get("publishable") is not False:
            errors.append(
                Finding(
                    "SOURCE_LOCAL_PROVENANCE",
                    "local source.json must record working-tree inputs and publishable == false",
                )
            )
    else:
        if "inputs" in source or "publishable" in source:
            errors.append(
                Finding(
                    "SOURCE_PUBLICATION_PROVENANCE",
                    "publication source.json must not carry working-tree provenance",
                )
            )
        if not isinstance(revision, str) or not COMMIT_RE.match(revision):
            errors.append(
                Finding(
                    "SOURCE_REVISION_MISMATCH",
                    "source.json revision must be a full 40-character lowercase hex SHA "
                    f"(got {revision!r})",
                )
            )
        elif isinstance(channel, dict) and revision != channel.get("commit"):
            errors.append(
                Finding(
                    "SOURCE_REVISION_MISMATCH",
                    "source.json revision must equal the contract pin "
                    f"{channel.get('commit')} (got {revision!r})",
                )
            )
        if "pinned_url" in source or isinstance(channel, dict):
            expected_url = (
                f"{REPOSITORY}/commit/{revision}" if isinstance(revision, str) else None
            )
            if source.get("pinned_url") != expected_url:
                errors.append(
                    Finding(
                        "SOURCE_PINNED_URL_MISMATCH",
                        f"source.json pinned_url must be {expected_url!r} "
                        f"(the {REPOSITORY}/commit/ form; got {source.get('pinned_url')!r})",
                    )
                )
        if deployment is not None and (
            not isinstance(deployment, str) or not COMMIT_RE.match(deployment)
        ):
            errors.append(
                Finding(
                    "SOURCE_DEPLOYMENT_REVISION_MISMATCH",
                    "source.json deployment_revision must be a full 40-character lowercase "
                    f"hex SHA (got {deployment!r})",
                )
            )

    route = source.get("route")
    if route != "/docs/":
        errors.append(
            Finding(
                "SOURCE_ROUTE_MISMATCH",
                f"source.json route must be '/docs/' (got {route!r})",
            )
        )
    return errors


# ---------------------------------------------------------------------------
# Pages: links, fragments, metadata, sidebar
# ---------------------------------------------------------------------------
def _check_metadata(slug: str, parsed: dict) -> list[Finding]:
    errors: list[Finding] = []
    if len(parsed["titles"]) != 1:
        code = "META_MISSING" if not parsed["titles"] else "META_DUPLICATE"
        errors.append(Finding(code, f"{slug}: <title> must appear exactly once"))

    canonical = _canonical_values(parsed)
    if not canonical:
        errors.append(Finding("META_MISSING", f"{slug}: canonical is missing"))
    elif len(canonical) > 1:
        errors.append(Finding("META_DUPLICATE", f"{slug}: canonical appears more than once"))
    else:
        value = canonical[0]
        base_ok = value.startswith(DOCS_BASE_PATH) or value.startswith(
            SITE_ORIGIN + DOCS_BASE_PATH
        )
        if not base_ok or ".." in value:
            errors.append(
                Finding(
                    "META_CANONICAL_BASE",
                    f"{slug}: canonical must stay under {DOCS_BASE_PATH} (got {value!r})",
                )
            )

    for key in REQUIRED_META:
        values = _meta_values(parsed, key)
        if not values:
            errors.append(Finding("META_MISSING", f"{slug}: required meta tag {key!r} is missing"))
        elif len(values) > 1:
            errors.append(
                Finding("META_DUPLICATE", f"{slug}: required meta tag {key!r} appears more than once")
            )

    for key in ("og:image", "twitter:image"):
        for value in _meta_values(parsed, key):
            if "?v=" not in value:
                errors.append(
                    Finding(
                        "META_OG_IMAGE_QUERY",
                        f"{slug}: {key} must carry a ?v= cache token (got {value!r})",
                    )
                )
    return errors


def _check_links(
    pages: dict[str, str],
    parsed: dict[str, dict],
    docs_dir: Path,
    *,
    revision: str | None,
) -> list[Finding]:
    errors: list[Finding] = []

    for slug, document in parsed.items():
        page_dir = docs_dir / ("" if slug == "index" else slug)

        for anchor in document["anchors"]:
            href = anchor["href"].strip()
            if not href:
                continue
            lower = href.lower()
            if lower.startswith(("mailto:", "tel:", "javascript:", "data:")):
                continue

            repo_path = _repo_link_path(href)
            if repo_path is not None:
                if _permitted_repo_link(href, revision):
                    continue
                if _internal_prefix(repo_path):
                    errors.append(
                        Finding(
                            "LEAK_INTERNAL_HREF",
                            f"{slug}: link target {repo_path!r} names an internal "
                            f"documentation path ({_internal_prefix(repo_path)})",
                        )
                    )
                continue

            if href.startswith(SITE_ORIGIN):
                path, fragment = _split_target(href[len(SITE_ORIGIN) :])
            else:
                if href.startswith(("http://", "https://", "//")):
                    continue
                path, fragment = _split_target(href)

            if path == "":
                rel = ""
            else:
                if "//" in path and not path.startswith("//"):
                    errors.append(
                        Finding("LINK_DOUBLE_SLASH", f"{slug}: link target {href!r} contains '//'")
                    )
                    continue
                if path == DOCS_BASE_PATH.rstrip("/"):
                    rel = ""
                elif path.startswith(DOCS_BASE_PATH):
                    rel = path[len(DOCS_BASE_PATH) :]
                elif path.startswith(BASE_PATH):
                    outside = path[len(BASE_PATH) :]
                    if _internal_prefix(outside):
                        errors.append(
                            Finding(
                                "LINK_PATH_ESCAPE",
                                f"{slug}: link target {href!r} escapes the "
                                f"{DOCS_BASE_PATH} base into repository docs",
                            )
                        )
                    else:
                        errors.append(
                            Finding(
                                "LINK_SIBLING_SITE_PATH",
                                f"{slug}: link target {href!r} is a sibling site path outside "
                                f"{DOCS_BASE_PATH}",
                            )
                        )
                    continue
                elif path.startswith("/"):
                    if _has_artifacts(path):
                        errors.append(
                            Finding(
                                "LEAK_ARTIFACTS",
                                f"{slug}: link target {href!r} references .artifacts/",
                            )
                        )
                    errors.append(
                        Finding(
                            "LINK_SIBLING_SITE_PATH",
                            f"{slug}: link target {href!r} is a sibling site path outside "
                            f"{DOCS_BASE_PATH}",
                        )
                    )
                    continue
                else:
                    if ".." in path.split("/"):
                        errors.append(
                            Finding(
                                "LINK_PATH_ESCAPE",
                                f"{slug}: relative link target {href!r} escapes {DOCS_BASE_PATH}",
                            )
                        )
                        continue
                    rel = (Path(".") if slug == "index" else Path(slug)) / path
                    rel = rel.as_posix()

            if _has_artifacts(rel):
                errors.append(
                    Finding("LEAK_ARTIFACTS", f"{slug}: link target {href!r} references .artifacts/")
                )
            internal = _internal_prefix(rel)
            if internal:
                errors.append(
                    Finding(
                        "LEAK_INTERNAL_ROUTE",
                        f"{slug}: link target {href!r} resolves to internal route {internal!r}",
                    )
                )
                errors.append(
                    Finding(
                        "LEAK_INTERNAL_HREF",
                        f"{slug}: link target {href!r} names internal documentation ({internal})",
                    )
                )

            if path == "":
                current = docs_dir / ("" if slug == "index" else slug) / "index.html"
                target = current if current.is_file() else None
            else:
                target = _resolve_docs_target(docs_dir, rel)
            if target is None:
                errors.append(
                    Finding("LINK_TARGET_MISSING", f"{slug}: link target {href!r} does not exist")
                )
                continue

            if fragment:
                target_slug = _slug_for_file(docs_dir, target) or slug
                target_doc = parsed.get(target_slug)
                if target_doc is None or fragment not in target_doc["ids"]:
                    errors.append(
                        Finding(
                            "FRAGMENT_ANCHOR_MISSING",
                            f"{slug}: fragment #{fragment} has no matching id on "
                            f"{target_slug!r}",
                        )
                    )
                    if target_slug != slug:
                        errors.append(
                            Finding(
                                "FRAGMENT_CROSS_PAGE_MISSING",
                                f"{slug}: fragment #{fragment} has no matching id on "
                                f"{target_slug!r}",
                            )
                        )

        for _tag, src in document["srcs"]:
            src = src.strip()
            if not src or src.startswith(("data:", "http://", "https://", "//")):
                continue
            if src.startswith(SITE_ORIGIN):
                src = src[len(SITE_ORIGIN) :]
            path, _fragment = _split_target(src)
            if path == DOCS_BASE_PATH.rstrip("/"):
                rel = ""
            elif path.startswith(DOCS_BASE_PATH):
                rel = path[len(DOCS_BASE_PATH) :]
            elif path.startswith(BASE_PATH):
                errors.append(
                    Finding(
                        "LEAK_INTERNAL_SRC",
                        f"{slug}: asset target {src!r} escapes {DOCS_BASE_PATH}",
                    )
                )
                continue
            elif path.startswith("/"):
                continue
            else:
                if ".." in path.split("/"):
                    errors.append(
                        Finding(
                            "LINK_PATH_ESCAPE",
                            f"{slug}: asset target {src!r} escapes {DOCS_BASE_PATH}",
                        )
                    )
                    continue
                rel = (Path(".") if slug == "index" else Path(slug)) / path
                rel = rel.as_posix()
            if _has_artifacts(rel):
                errors.append(
                    Finding("LEAK_ARTIFACTS", f"{slug}: asset target {src!r} references .artifacts/")
                )
            internal = _internal_prefix(rel)
            if internal:
                errors.append(
                    Finding(
                        "LEAK_INTERNAL_SRC",
                        f"{slug}: asset target {src!r} references internal documentation ({internal})",
                    )
                )
            if _resolve_docs_target(docs_dir, rel) is None:
                errors.append(
                    Finding("LINK_TARGET_MISSING", f"{slug}: asset target {src!r} does not exist")
                )
    return errors


def _check_sidebar(
    parsed: dict[str, dict],
    page_slugs: Iterable[str],
) -> list[Finding]:
    errors: list[Finding] = []
    index = parsed.get("index")
    if index is None:
        return errors
    navs = [nav for nav in index["navs"] if nav]
    if not navs:
        return errors
    sidebar = max(navs, key=len)

    entries: dict[str, int] = {}
    for anchor in sidebar:
        rel = _docs_relative(anchor["href"].strip())
        if rel is None:
            continue
        key = rel.rstrip("/") or "index"
        entries[key] = entries.get(key, 0) + 1

    pages = set(page_slugs)
    for slug in sorted(pages):
        if entries.get(slug, 0) == 0:
            errors.append(
                Finding(
                    "SIDEBAR_ORPHAN_PAGE",
                    f"page {slug!r} has no entry in the sidebar",
                )
            )
    for key, count in sorted(entries.items()):
        if key not in pages:
            errors.append(
                Finding(
                    "SIDEBAR_ENTRY_WITHOUT_PAGE",
                    f"sidebar entry {key!r} has no built page",
                )
            )
        if count > 1:
            errors.append(
                Finding(
                    "SIDEBAR_DUPLICATE",
                    f"sidebar entry {key!r} appears {count} times",
                )
            )
    return errors


# ---------------------------------------------------------------------------
# Sitemap, 404 and scope
# ---------------------------------------------------------------------------
def _check_sitemap(    docs_dir: Path,
    parsed: dict[str, dict],
    page_slugs: Iterable[str],
) -> list[Finding]:
    errors: list[Finding] = []
    path = docs_dir / "sitemap.xml"
    if not path.is_file():
        return [Finding("SITEMAP_MISSING", "sitemap.xml is missing")]
    text = path.read_text(encoding="utf-8", errors="replace")

    duplicates = sorted(
        candidate.name
        for candidate in docs_dir.glob("sitemap*.xml")
        if candidate.name != "sitemap.xml"
    )
    if duplicates:
        errors.append(
            Finding(
                "SITEMAP_MULTIPLE",
                "only one sitemap may be published; unexpected "
                + ", ".join(repr(name) for name in duplicates),
            )
        )

    entries: list[tuple[str, str]] = []
    for block in re.findall(r"<url>(.*?)</url>", text, re.S):
        loc = re.search(r"<loc>(.*?)</loc>", block, re.S)
        lastmod = re.search(r"<lastmod>(.*?)</lastmod>", block, re.S)
        entries.append(
            (
                loc.group(1).strip() if loc else "",
                lastmod.group(1).strip() if lastmod else "",
            )
        )

    base_url = SITE_ORIGIN.rstrip("/") + DOCS_BASE_PATH
    expected: set[str] = set()
    noindex_locs: set[str] = set()
    for slug in page_slugs:
        document = parsed.get(slug) or {}
        loc = base_url if slug == "index" else f"{base_url}{slug}/"
        if _lifecycle(document) == "in-development" or _has_noindex(document):
            noindex_locs.add(loc)
        else:
            expected.add(loc)

    advertised = base_url + "sitemap.xml"
    for slug, document in parsed.items():
        links = [
            link.get("href", "")
            for link in document["links"]
            if "sitemap" in link.get("rel", "").split()
        ]
        if len(links) != 1:
            errors.append(
                Finding(
                    "SITEMAP_NOT_ADVERTISED",
                    f"{slug}: expected exactly one <link rel=\"sitemap\"> for {advertised!r} "
                    f"(found {len(links)})",
                )
            )
        elif _strip_origin(links[0]) != DOCS_BASE_PATH + "sitemap.xml":
            errors.append(
                Finding(
                    "SITEMAP_HREF_MISMATCH",
                    f"{slug}: <link rel=\"sitemap\"> must name {advertised!r} "
                    f"(got {links[0]!r})",
                )
            )

    seen: set[str] = set()
    for loc, lastmod in entries:
        if not loc.startswith(("https://", "http://")):
            errors.append(
                Finding(
                    "SITEMAP_LOC_NOT_ABSOLUTE",
                    f"sitemap.xml <loc> must be an absolute URL (got {loc!r})",
                )
            )
        if not LASTMOD_RE.match(lastmod):
            errors.append(
                Finding(
                    "SITEMAP_LASTMOD_INVALID",
                    f"sitemap.xml lastmod {lastmod!r} for {loc!r} is not ISO 8601 "
                    "(YYYY-MM-DDTHH:MM:SSZ)",
                )
            )
        if loc in seen:
            errors.append(Finding("SITEMAP_DUPLICATE", f"sitemap.xml contains duplicate {loc!r}"))
        seen.add(loc)
        if loc in noindex_locs:
            errors.append(
                Finding(
                    "SITEMAP_NOINDEX",
                    f"sitemap.xml lists noindex page {loc!r}; noindex pages must be excluded",
                )
            )

    missing = sorted(expected - seen)
    extra = sorted(seen - expected - noindex_locs)
    if missing or extra:
        detail = []
        if missing:
            detail.append("missing " + ", ".join(repr(loc) for loc in missing))
        if extra:
            detail.append("unexpected " + ", ".join(repr(loc) for loc in extra))
        errors.append(
            Finding(
                "SITEMAP_SET_MISMATCH",
                "sitemap.xml must list exactly the navigable pages: " + "; ".join(detail),
            )
        )
    return errors


def _sitemap_slugs(docs_dir: Path) -> set[str] | None:
    """Slugs the sitemap lists, or ``None`` when there is no sitemap."""

    path = docs_dir / "sitemap.xml"
    if not path.is_file():
        return None
    text = path.read_text(encoding="utf-8", errors="replace")
    slugs: set[str] = set()
    for loc in re.findall(r"<loc>(.*?)</loc>", text, re.S):
        rel = _docs_relative(loc.strip())
        if rel is None:
            continue
        slugs.add(rel.rstrip("/") or "index")
    return slugs


def _check_scope(root: Path, docs_dir: Path, mode: str) -> list[Finding]:
    errors: list[Finding] = []
    if mode == "dist" or root == docs_dir:
        return errors
    for candidate in sorted(root.glob("**/*.html")):
        try:
            candidate.relative_to(docs_dir)
            continue
        except ValueError:
            pass
        errors.append(
            Finding(
                "PAGE_OUTSIDE_DOCS",
                f"built page {candidate.relative_to(root).as_posix()!r} is outside the docs base",
            )
        )
    return errors


# ---------------------------------------------------------------------------
# Social card, banner, hashes
# ---------------------------------------------------------------------------
def _check_card(docs_dir: Path, parsed: dict[str, dict]) -> list[Finding]:
    index = parsed.get("index")
    if index is None:
        return []
    images = _meta_values(index, "og:image")
    if not images:
        return [Finding("CARD_MISSING", "og:image names no social card")]
    target = _docs_relative(images[0]) or _split_target(images[0])[0]
    target = target.split("?", 1)[0].lstrip("/")
    card = docs_dir / target
    name = Path(target).name or "og-docs.png"
    if not card.is_file():
        return [Finding("CARD_MISSING", f"social card {name} is missing")]
    data = card.read_bytes()
    if not data.startswith(PNG_SIGNATURE):
        return [Finding("CARD_NOT_PNG", f"social card {name} is not a PNG")]
    if len(data) < 24:
        return [Finding("CARD_IHDR_INVALID", f"social card {name} has no IHDR chunk")]
    width, height = struct.unpack(">II", data[16:24])
    if (width, height) != SOCIAL_CARD_SIZE:
        return [
            Finding(
                "CARD_IHDR_INVALID",
                f"social card {name} IHDR is {width}x{height}; expected 1200x630",
            )
        ]
    return []


def _check_banner(
    slug: str,
    html: str,
    parsed: dict,
    source: dict,
    *,
    revision: str | None,
) -> list[Finding]:
    errors: list[Finding] = []
    mode = source.get("build_mode")
    commits = re.findall(r'data-site-commit="([^"]*)"', html)
    pin_anchors = [a for a in parsed["anchors"] if "Pinned to " in a["text"]]

    if mode in ("publication", "local"):
        if len(commits) != 1:
            errors.append(
                Finding(
                    "BANNER_COMMIT_COUNT",
                    f"{slug}: publication banner must carry exactly one data-site-commit "
                    f"(found {len(commits)})",
                )
            )
        for value in commits:
            if not COMMIT_RE.match(value):
                errors.append(
                    Finding(
                        "BANNER_COMMIT_FORMAT",
                        f"{slug}: data-site-commit must be a full 40-character lowercase "
                        f"hex SHA (got {value!r})",
                    )
                )
        if len(pin_anchors) != 1:
            errors.append(
                Finding(
                    "BANNER_PIN_COUNT",
                    f"{slug}: banner must show exactly one 'Pinned to <sha7>' claim "
                    f"(found {len(pin_anchors)})",
                )
            )
        else:
            anchor = pin_anchors[0]
            expected_href = f"{REPOSITORY}/commit/{revision}" if revision else ""
            if anchor["href"] != expected_href:
                errors.append(
                    Finding(
                        "BANNER_PIN_HREF",
                        f"{slug}: pin anchor must link to {REPOSITORY}/commit/<FULL_SHA> "
                        f"(got {anchor['href']!r})",
                    )
                )
            expected_text = f"Pinned to {(revision or '')[:7]}"
            if not anchor["text"].startswith(expected_text):
                errors.append(
                    Finding(
                        "BANNER_PIN_COUNT",
                        f"{slug}: pin anchor text must be {expected_text!r} exactly once "
                        f"(got {anchor['text']!r})",
                    )
                )
        channel = re.search(r'class="([^"]*)"[^>]*>\s*Current\s*<', html)
        if channel is None or not any(
            token in ("Current", "version-label") for token in channel.group(1).split()
        ):
            errors.append(
                Finding(
                    "BANNER_CHANNEL_EXTRA",
                    f"{slug}: banner must label the single channel 'Current'",
                )
            )
    elif mode == "preview":
        if "Unpublished preview" not in html:
            errors.append(
                Finding(
                    "BANNER_PREVIEW_LABEL_MISSING",
                    f"{slug}: preview page is missing the 'Unpublished preview' label",
                )
            )
        if commits:
            errors.append(
                Finding(
                    "BANNER_PREVIEW_COMMIT_PRESENT",
                    f"{slug}: preview page must not carry data-site-commit (found {commits})",
                )
            )
        if pin_anchors:
            errors.append(
                Finding(
                    "BANNER_PREVIEW_PIN_CLAIM",
                    f"{slug}: preview page must not claim 'Pinned to' a commit",
                )
            )
        if f"{REPOSITORY}/commit/" in html:
            errors.append(
                Finding(
                    "BANNER_PREVIEW_PIN_CLAIM",
                    f"{slug}: preview page must not link to {REPOSITORY}/commit/",
                )
            )
    return errors


def _check_hashes(
    docs_dir: Path,
    source: dict,
    contract: dict | None,
    *,
    git: Any,
    mode: str,
    repo_root: Any,
) -> list[Finding]:
    errors: list[Finding] = []
    checks = (
        ("tokens", "assets/tokens.css", "tokens.css", "TOKEN_HASH_MISMATCH"),
        ("fonts", "assets/fonts.css", "fonts.css", "FONT_HASH_MISMATCH"),
    )
    revision = source.get("revision")

    for section, rel, name, code in checks:
        record = source.get(section)
        if not isinstance(record, dict):
            errors.append(Finding(code, f"source.json has no {section} receipt"))
            continue
        expected = record.get("sha256")
        served = docs_dir / rel
        if not served.is_file():
            errors.append(Finding(code, f"served {name} is missing"))
            continue
        served_hash = _sha256_file(served)
        if expected != served_hash:
            errors.append(
                Finding(
                    code,
                    f"served {name} hash {served_hash} does not match the receipt "
                    f"{expected!r}",
                )
            )

        if mode == "publication" and git is not None and hasattr(git, "show"):
            sources = (contract or {}).get("sources") or {}
            pinned_path = sources.get(
                "design_tokens" if section == "tokens" else "design_fonts"
            )
            if isinstance(pinned_path, str) and revision:
                pinned = git.show(revision, pinned_path)
                if pinned is not None:
                    pinned_bytes = pinned.encode("utf-8") if isinstance(pinned, str) else pinned
                    if _sha256_bytes(pinned_bytes) != expected:
                        errors.append(
                            Finding(
                                code,
                                f"receipt {name} hash does not match the pinned blob at "
                                f"{revision}:{pinned_path}",
                            )
                        )

        if mode in ("preview", "local") and repo_root is not None:
            sources = (contract or {}).get("sources") or {}
            working_path = sources.get(
                "design_tokens" if section == "tokens" else "design_fonts"
            )
            if isinstance(working_path, str):
                candidate = Path(repo_root) / working_path
                if candidate.is_file() and _sha256_file(candidate) != expected:
                    errors.append(
                        Finding(
                            code,
                            f"receipt {name} hash does not match the working-tree input "
                            f"{working_path}",
                        )
                    )

        if record.get("seed_verified") is not True:
            errors.append(
                Finding(
                    "SEED_NOT_VERIFIED",
                    f"source.json {section}.seed_verified must be true before publishing",
                )
            )
    return errors


# ---------------------------------------------------------------------------
# Lifecycle, leaks and secrets
# ---------------------------------------------------------------------------
def _check_lifecycle(
    slug: str,
    html: str,
    parsed: dict,
    *,
    sitemap_slugs: set[str] | None = None,
) -> list[Finding]:
    errors: list[Finding] = []
    lifecycle = _lifecycle(parsed)
    implied = lifecycle == "in-development" or (
        lifecycle is None
        and sitemap_slugs is not None
        and slug != "index"
        and slug not in sitemap_slugs
    )
    if implied:
        if "Not available yet" not in html and "Not shipped" not in html:
            errors.append(
                Finding(
                    "LIFECYCLE_NOTE_MISSING",
                    f"{slug}: in-development page is missing the 'Not shipped' notice",
                )
            )
        without_notices = re.sub(r"<aside[^>]*>.*?</aside>", "", html, flags=re.S)
        claim = re.search(
            r"\b(?:you can|can)\s+(?:copy|import|export|play|join|sign in|use)\b"
            r"[^.]{0,80}\btoday\b"
            r"|\b(?:is|are)\s+available\b"
            r"|\bnow available\b",
            without_notices,
            re.I,
        )
        if claim is not None:
            errors.append(
                Finding(
                    "LIFECYCLE_AVAILABLE_CLAIM",
                    f"{slug}: in-development page reads as available ({claim.group(0)!r})",
                )
            )
    elif lifecycle == "limited":
        if "data-lifecycle=\"limited\"" not in html and "data-status=\"limited\"" not in html:
            errors.append(
                Finding(
                    "LIFECYCLE_NOTE_MISSING",
                    f"{slug}: limited page is missing its bounds notice",
                )
            )
    return errors


def _check_leaks(
    docs_dir: Path,
    pages: dict[str, str],
    parsed: dict[str, dict],
) -> list[Finding]:
    errors: list[Finding] = []
    for slug in sorted(pages):
        internal = _internal_prefix(slug)
        if internal:
            errors.append(
                Finding(
                    "LEAK_INTERNAL_ROUTE",
                    f"built route {slug!r} publishes internal documentation ({internal})",
                )
            )
    for candidate in sorted(docs_dir.rglob("*")):
        if not candidate.is_file():
            continue
        rel = candidate.relative_to(docs_dir).as_posix()
        internal = _internal_prefix(rel)
        if internal:
            errors.append(
                Finding(
                    "LEAK_EXPORTED_FILE",
                    f"exported file {rel!r} publishes internal documentation ({internal})",
                )
            )
        if _has_artifacts(rel):
            errors.append(
                Finding("LEAK_ARTIFACTS", f"exported file {rel!r} references .artifacts/")
            )
    return errors


def _scan_text(source: str, text: str) -> list[Finding]:
    errors: list[Finding] = []
    for number, line in enumerate(text.splitlines(), 1):
        if any(marker in line for marker in SECRET_ALLOWLIST):
            continue
        for label, pattern in SECRET_PATTERNS:
            match = pattern.search(line)
            if match:
                start = max(0, match.start() - 80)
                end = min(len(line), match.end() + 80)
                context = _norm_ws(line[start:end])
                errors.append(
                    Finding(
                        "SECRET_PATTERN",
                        f"{source}:{number}: {label}: ...{context}...",
                    )
                )
                break
    return errors


def _check_secrets(docs_dir: Path, pages: dict[str, str]) -> list[Finding]:
    errors: list[Finding] = []
    for slug, html in pages.items():
        errors.extend(_scan_text(f"page {slug!r}", html))
    for rel in ("source.json", "version-index.json", "site-source.json", "manifest.json"):
        path = docs_dir / rel
        if path.is_file():
            errors.extend(_scan_text(rel, path.read_text(encoding="utf-8", errors="replace")))
    return errors


# ---------------------------------------------------------------------------
# Assembled artifact root
# ---------------------------------------------------------------------------
def _git_resolves(git: Any, sha: str) -> bool:
    try:
        return git.rev_parse(f"{sha}^{{commit}}") is not None
    except Exception:  # a scripted double may not implement rev_parse
        return False


def check_assemble(root: Any, *, git: Any = None) -> Report:
    """Validate the Pages artifact root: manifest, PNGs and ``docs/`` only."""

    root = Path(root)
    errors: list[Finding] = []
    manifest_path = root / "manifest.json"
    if not manifest_path.is_file():
        errors.append(Finding("ASSEMBLE_MISSING_FILE", "assembled root is missing manifest.json"))
        return Report(errors)

    manifest = _read_json(manifest_path)
    if not isinstance(manifest, dict):
        errors.append(
            Finding("ASSEMBLE_MANIFEST_SCHEMA", "manifest.json is not a JSON object")
        )
        return Report(errors)

    if "schema" in manifest and manifest.get("schema") != MANIFEST_SCHEMA:
        errors.append(
            Finding(
                "ASSEMBLE_MANIFEST_SCHEMA",
                f"manifest.json schema must be {MANIFEST_SCHEMA!r}",
            )
        )

    shots = manifest.get("screenshots")
    expected_files: set[str] = {"manifest.json"}
    if not isinstance(shots, list) or not shots:
        errors.append(
            Finding("ASSEMBLE_MANIFEST_SCHEMA", "manifest.json screenshots must be a non-empty list")
        )
        shots = []

    total_bytes = 0
    for shot in shots:
        if not isinstance(shot, dict):
            errors.append(
                Finding("ASSEMBLE_MANIFEST_SCHEMA", "manifest.json screenshot entries must be objects")
            )
            continue
        for key in ("id", "file", "alt", "width", "height", "bytes", "sha256"):
            if key not in shot:
                errors.append(
                    Finding(
                        "ASSEMBLE_MANIFEST_SCHEMA",
                        f"manifest.json screenshot is missing {key}",
                    )
                )
        file_name = shot.get("file")
        if not isinstance(file_name, str) or not file_name or "/" in file_name or "\\" in file_name:
            errors.append(
                Finding(
                    "ASSEMBLE_MANIFEST_SCHEMA",
                    f"manifest.json screenshot file must be a bare file name (got {file_name!r})",
                )
            )
            continue
        expected_files.add(file_name)
        asset = root / file_name
        if not asset.is_file():
            errors.append(
                Finding("ASSEMBLE_MISSING_FILE", f"assembled root is missing {file_name}")
            )
            continue
        try:
            width = int(shot.get("width"))
            height = int(shot.get("height"))
            declared = int(shot.get("bytes"))
        except (TypeError, ValueError):
            errors.append(
                Finding(
                    "ASSEMBLE_MANIFEST_SCHEMA",
                    f"manifest.json {file_name} width/height/bytes must be integers",
                )
            )
            continue
        if shot.get("id") == "og-docs":
            if width != SOCIAL_CARD_SIZE[0]:
                errors.append(
                    Finding(
                        "ASSEMBLE_MANIFEST_SCHEMA",
                        f"manifest.json og-docs width must be {SOCIAL_CARD_SIZE[0]} (got {width})",
                    )
                )
            if height != SOCIAL_CARD_SIZE[1]:
                errors.append(
                    Finding(
                        "ASSEMBLE_MANIFEST_SCHEMA",
                        f"manifest.json og-docs height must be {SOCIAL_CARD_SIZE[1]} (got {height})",
                    )
                )
        else:
            if width < 100 or height < 100:
                errors.append(
                    Finding(
                        "ASSEMBLE_MANIFEST_SCHEMA",
                        f"manifest.json {file_name} width/height must be at least 100",
                    )
                )
        data = asset.read_bytes()
        total_bytes += len(data)
        if len(data) > MAX_ASSET_BYTES:
            errors.append(
                Finding(
                    "ASSEMBLE_OVERSIZED_FILE",
                    f"{file_name} is {len(data)} bytes, above the per-file cap",
                )
            )
        if len(data) != declared:
            errors.append(
                Finding(
                    "ASSEMBLE_OVERSIZED_FILE",
                    f"{file_name} is {len(data)} bytes but manifest.json declares {declared} bytes",
                )
            )
        if shot.get("sha256") != _sha256_bytes(data):
            errors.append(
                Finding(
                    "ASSEMBLE_MANIFEST_SCHEMA",
                    f"manifest.json {file_name} sha256 does not match the file",
                )
            )

    if total_bytes > TOTAL_ASSET_BYTES:
        errors.append(
            Finding(
                "ASSEMBLE_OVERSIZED_FILE",
                f"manifest assets total {total_bytes} bytes, above the total cap",
            )
        )

    entries = {entry.name for entry in root.iterdir()} if root.is_dir() else set()
    if "docs" not in entries:
        errors.append(Finding("ASSEMBLE_MISSING_FILE", "assembled root is missing the docs/ directory"))
    for name in sorted(entries - expected_files - {"docs"}):
        errors.append(
            Finding("ASSEMBLE_UNEXPECTED_FILE", f"assembled root has unexpected entry {name!r}")
        )
    if "index.html" in entries:
        errors.append(
            Finding(
                "ASSEMBLE_ROOT_INDEX_HTML",
                "assembled root must not serve an index.html redirect",
            )
        )

    commit = manifest.get("commit")
    source = _read_json(root / "docs" / "source.json")
    source = source if isinstance(source, dict) else {}
    deployment = source.get("deployment_revision")
    revision = source.get("revision")
    if not isinstance(commit, str) or not COMMIT_RE.match(commit):
        errors.append(
            Finding(
                "ASSEMBLE_MANIFEST_COMMIT_MISMATCH",
                "manifest.json commit must be a full 40-character hex SHA and equal "
                f"source.json deployment_revision (got {commit!r})",
            )
        )
    elif deployment is not None and commit != deployment:
        errors.append(
            Finding(
                "ASSEMBLE_MANIFEST_COMMIT_MISMATCH",
                "manifest.json commit must equal source.json deployment_revision "
                f"{deployment} (got {commit})",
            )
        )

    if (
        git is not None
        and isinstance(revision, str)
        and isinstance(deployment, str)
        and revision != deployment
        and _git_resolves(git, revision)
        and _git_resolves(git, deployment)
    ):
        if not git.diff_quiet(revision, deployment, ("docs-site", "design-system")):
            errors.append(
                Finding(
                    "ASSEMBLE_TREE_MISMATCH",
                    "pin-only lag is not proved: the docs-site/design-system trees differ "
                    f"between {revision} and {deployment}",
                )
            )
        else:
            commits: list[str] = []
            if hasattr(git, "commits_between"):
                commits = list(git.commits_between(revision, deployment))
            elif hasattr(git, "range_commits"):
                commits = list(git.range_commits(revision, deployment))
            if commits:
                checker_fn: Callable[[str], bool] | None = None
                if hasattr(git, "is_pin_only_commit"):
                    checker_fn = git.is_pin_only_commit
                elif isinstance(git, build_site.GitRunner):
                    checker_fn = lambda sha: build_site.is_pin_only_commit(git, sha)  # noqa: E731
                if checker_fn is not None:
                    offending = [sha for sha in commits if not checker_fn(sha)]
                    if offending:
                        errors.append(
                            Finding(
                                "ASSEMBLE_TREE_MISMATCH",
                                f"commit {offending[0]} between {revision} and {deployment} "
                                "is not pin-only",
                            )
                        )
    return Report(errors)


# ---------------------------------------------------------------------------
# Tree check
# ---------------------------------------------------------------------------
def _resolve_docs_dir(root: Path, mode: str) -> Path | None:
    if mode == "dist":
        return root if root.is_dir() else None
    docs = root / "docs"
    if docs.is_dir() and (
        (docs / "source.json").is_file()
        or (docs / "version-index.json").is_file()
        or (docs / "site-source.json").is_file()
    ):
        return docs
    if mode == "site" and (root / "source.json").is_file():
        return root
    return docs if docs.is_dir() else None


def check_tree(
    root: Any,
    *,
    mode: str = "site",
    git: Any = None,
    expect: str | None = None,
    repo_root: Any = None,
) -> Report:
    """Validate a built tree. ``mode`` is ``site``, ``dist`` or ``assemble``."""

    root = Path(root)
    errors: list[Finding] = []
    if mode == "assemble":
        errors.extend(check_assemble(root, git=git).errors)
        docs_dir = root / "docs"
        if not docs_dir.is_dir():
            return Report(errors)
    else:
        resolved = _resolve_docs_dir(root, mode)
        if resolved is None:
            return Report(errors + [Finding("SOURCE_MISSING", f"no documentation tree at {root}")])
        docs_dir = resolved

    contract, contract_sha, contract_errors = _load_contract(docs_dir, repo_root)
    errors.extend(contract_errors)

    source = _read_json(docs_dir / "source.json")
    errors.extend(_check_source_receipt(source, contract, expect=expect))
    if not isinstance(source, dict):
        source = {}

    pages_html: dict[str, str] = {}
    parsed: dict[str, dict] = {}
    for candidate in sorted(docs_dir.rglob("index.html")):
        slug = _slug_for_file(docs_dir, candidate)
        if slug is None:
            continue
        html = candidate.read_text(encoding="utf-8", errors="replace")
        pages_html[slug] = html
        parsed[slug] = parse_page(html)

    revision = source.get("revision")
    if not isinstance(revision, str) and isinstance(contract, dict):
        channel = contract.get("channel") or {}
        candidate_revision = channel.get("commit")
        revision = candidate_revision if isinstance(candidate_revision, str) else None

    errors.extend(_check_version_index(docs_dir, contract, contract_sha, pages_html))
    index = _read_json(docs_dir / "version-index.json")
    if isinstance(index, dict):
        versions = index.get("versions")
        if isinstance(versions, list) and versions and isinstance(versions[0], dict):
            recorded = versions[0].get("slugs")
            if isinstance(recorded, list):
                recorded_slugs = {slug for slug in recorded if isinstance(slug, str)}
                orphaned = sorted(set(pages_html) - recorded_slugs)
                missing_pages = sorted(recorded_slugs - set(pages_html))
                if orphaned or missing_pages:
                    detail = []
                    if orphaned:
                        detail.append(f"built page {orphaned[0]!r} is not in version-index.json")
                    if missing_pages:
                        detail.append(
                            f"version-index.json lists {missing_pages[0]!r} with no built page"
                        )
                    errors.append(
                        Finding(
                            "PAGE_SET_MISMATCH",
                            "built page set must equal the content file set: "
                            + "; ".join(detail),
                        )
                    )
    for slug in sorted(parsed):
        errors.extend(_check_metadata(slug, parsed[slug]))
    errors.extend(_check_links(pages_html, parsed, docs_dir, revision=revision))
    errors.extend(_check_sidebar(parsed, pages_html))
    errors.extend(_check_sitemap(docs_dir, parsed, pages_html))
    sitemap_page_slugs = _sitemap_slugs(docs_dir)
    errors.extend(_check_scope(root, docs_dir, mode))

    if not (docs_dir / "404.html").is_file():
        errors.append(Finding("MISSING_404", "404.html is missing from the built docs"))

    errors.extend(_check_card(docs_dir, parsed))

    build_mode = source.get("build_mode")
    if build_mode in ("publication", "preview", "local"):
        for slug in sorted(parsed):
            errors.extend(
                _check_banner(slug, pages_html[slug], parsed[slug], source, revision=revision)
            )

    errors.extend(
        _check_hashes(
            docs_dir,
            source,
            contract,
            git=git,
            mode=build_mode if isinstance(build_mode, str) else "",
            repo_root=repo_root if expect in ("preview", "local") else None,
        )
    )
    for slug in sorted(parsed):
        errors.extend(
            _check_lifecycle(
                slug,
                pages_html[slug],
                parsed[slug],
                sitemap_slugs=sitemap_page_slugs,
            )
        )
    errors.extend(_check_leaks(docs_dir, pages_html, parsed))
    errors.extend(_check_secrets(docs_dir, pages_html))
    unique: list[Finding] = []
    seen: set[tuple[str, str]] = set()
    for finding in errors:
        key = (finding.code, finding.message)
        if key in seen:
            continue
        seen.add(key)
        unique.append(finding)
    return Report(unique)


# ---------------------------------------------------------------------------
# Pin gate, export and seed
# ---------------------------------------------------------------------------
def check_pin_gate(
    pin: str,
    *,
    git: Any = None,
    require_on_main: bool = False,
    compared_ref: str = "origin/main",
) -> Report:
    """S2/S4 pin gate: commit object, reachability and published-tree diff."""

    git = git or build_site.GitRunner()
    errors: list[Finding] = []

    resolved = git.rev_parse(f"{pin}^{{commit}}")
    if resolved is None:
        errors.append(
            Finding(
                "PIN_NOT_A_COMMIT",
                f"pinned commit {pin} does not resolve to a commit object in this checkout",
            )
        )
        return Report(errors)

    if not git.is_ancestor(pin, compared_ref):
        if require_on_main:
            errors.append(
                Finding(
                    "PIN_NOT_ON_MAIN",
                    f"pinned commit {pin} is not reachable from origin/main "
                    "(--require-on-main)",
                )
            )
        else:
            errors.append(
                Finding(
                    "PIN_NOT_ON_MAIN",
                    f"pinned commit {pin} is not reachable from origin/main",
                )
            )
        return Report(errors)

    if not git.diff_quiet(pin, compared_ref, PUBLISHED_PATHS):
        errors.append(
            Finding(
                "REPIN_REQUIRED",
                f"published inputs changed after the pin; re-pin docs/site-source.json "
                f"to {compared_ref}",
            )
        )
    return Report(errors)


def export_tree(pin: str, *, git: Any = None) -> Path:
    """Export ``pin`` with ``git archive`` (never the working tree)."""

    git = git or build_site.GitRunner()
    if isinstance(git, build_site.GitRunner):
        destination = Path(tempfile.mkdtemp(prefix="check-site-export-"))
        return build_site.export_tree(pin, destination, git=git)
    result = git.archive(pin)
    return Path(result)


def check_seed(tree: Any, *, verifier: Callable | None = None) -> Report:
    """Run the seeded design-system verifier, or an injected stand-in."""

    tree = Path(tree)
    if verifier is None:
        try:
            build_site.verify_seed(tree)
        except build_site.BuildError as exc:
            return Report([Finding("SEED_VERIFY_FAILED", exc.message)])
        return Report()
    try:
        ok = bool(verifier(tree))
    except Exception as exc:  # pragma: no cover - injected failures are booleans
        return Report(
            [Finding("SEED_VERIFY_FAILED", f"design-system/verify_seed.py raised {exc}")]
        )
    if not ok:
        return Report(
            [
                Finding(
                    "SEED_VERIFY_FAILED",
                    f"design-system/verify_seed.py rejected {tree}",
                )
            ]
        )
    return Report()


# ---------------------------------------------------------------------------
# Receipt and banner builders (public surface used by the tests)
# ---------------------------------------------------------------------------
def make_source(
    contract: dict,
    *,
    mode: str = "publication",
    deployment_sha: str | None = None,
) -> dict:
    """Build the ``source.json`` receipt. A preview makes no pin claim."""

    channel = contract["channel"]
    receipt: dict = {
        "schema": SOURCE_SCHEMA,
        "channel": {
            "name": channel["name"],
            "display": channel["display"],
            "route": channel["route"],
        },
        "route": channel["route"],
        "build_mode": mode,
        "tokens": {"sha256": None, "seed_verified": True},
        "fonts": {"sha256": None, "seed_verified": True},
    }
    if mode != "preview":
        receipt["revision"] = channel["commit"]
        receipt["pinned_url"] = f"{contract['repository']}/commit/{channel['commit']}"
    if mode in ("preview", "local"):
        receipt["inputs"] = "working-tree"
        receipt["publishable"] = False
    if deployment_sha and mode == "publication":
        receipt["deployment_revision"] = deployment_sha
    return receipt


def make_banner(
    contract: dict,
    *,
    mode: str = "publication",
    revision: str | None = None,
) -> str:
    """Return the banner HTML fragment for the given build mode."""

    commit = revision or contract["channel"]["commit"]
    if mode == "preview":
        return (
            '<header class="site-banner"><span>Unpublished preview</span>'
            f'<span class="Current">{contract["channel"]["display"]}</span></header>'
        )
    return (
        '<header class="site-banner">'
        f'<span class="Current">{contract["channel"]["display"]}</span>'
        f'<span data-site-commit="{commit}">'
        f'<a href="{contract["repository"]}/commit/{commit}">Pinned to {commit[:7]}</a>'
        "</span></header>"
    )


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------
USAGE = """usage: python scripts/check_site.py [MODE] [OPTIONS]

MODES (mutually exclusive; at most one):
  (no mode)                 run the unit suite, then check .site-build/site/docs
                            when it exists
  --check-source            validate docs/site-source.json only (read-only)
  --check-preview-source    validate the contract shape for an unpublished preview;
                            the pin object need not be present in this checkout
  --print-tip               print the content tip (newest commit touching docs-site/)
  --assemble-root DIR       validate the assembled Pages artifact root
  --self-test               run this file's unittest suite

TREE OPTIONS:
  --site ROOT               built site root (contains docs/) or docs directory
  --dist DIR                exported docs directory (source.json lives here)
  --preview                 require source.json build_mode == "preview"
  --local                   require source.json build_mode == "local"

CHECK-SOURCE OPTIONS:
  --contract PATH           contract to read (default: docs/site-source.json)
  --require-on-main         the pin must be reachable from origin/main
                            (strict --check-source only; not preview validation)

  --help                    print this usage and exit 0
"""


class UsageError(Exception):
    """CLI misuse (exit code 2)."""


def _parse_args(argv: Sequence[str]) -> dict:
    opts: dict = {
        "root": None,
        "dist": None,
        "site": None,
        "assemble_root": None,
        "check_source": False,
        "check_preview_source": False,
        "print_tip": False,
        "self_test": False,
        "preview": False,
        "local": False,
        "contract": None,
        "require_on_main": False,
        "help": False,
    }
    modes: list[str] = []
    index = 0

    def take_value(flag: str) -> str:
        nonlocal index
        if index + 1 >= len(argv):
            raise UsageError(f"{flag} requires a value")
        index += 1
        return argv[index]

    while index < len(argv):
        argument = argv[index]
        if argument in (
            "--check-source",
            "--check-preview-source",
            "--print-tip",
            "--self-test",
        ):
            key = {
                "--check-source": "check_source",
                "--check-preview-source": "check_preview_source",
                "--print-tip": "print_tip",
                "--self-test": "self_test",
            }[argument]
            modes.append(key)
            opts[key] = True
        elif argument == "--assemble-root":
            modes.append("assemble_root")
            opts["assemble_root"] = take_value(argument)
        elif argument == "--site":
            opts["site"] = take_value(argument)
        elif argument == "--dist":
            opts["dist"] = take_value(argument)
        elif argument == "--preview":
            opts["preview"] = True
        elif argument == "--local":
            opts["local"] = True
        elif argument == "--contract":
            opts["contract"] = take_value(argument)
        elif argument == "--require-on-main":
            opts["require_on_main"] = True
        elif argument in ("--help", "-h"):
            opts["help"] = True
        elif argument.startswith("-"):
            raise UsageError(f"unknown flag: {argument}")
        elif opts["root"] is None:
            opts["root"] = argument
        else:
            raise UsageError(f"unexpected argument: {argument}")
        index += 1

    if len(modes) > 1:
        raise UsageError(f"modes are mutually exclusive: {', '.join(modes)}")
    if opts["preview"] and opts["local"]:
        raise UsageError("--preview and --local are mutually exclusive")
    if opts["check_preview_source"] and opts["require_on_main"]:
        raise UsageError("--require-on-main is not a preview assertion")
    if opts["site"] and opts["dist"]:
        raise UsageError("--site and --dist are mutually exclusive")
    return opts


def _emit(report: Report, *, stream: Any = None) -> int:
    stream = stream or sys.stdout
    for finding in report.errors:
        print(f"CHECK FAILED {finding.code}: {finding.message}", file=stream)
    return 0 if not report.errors else 1


def _run_self_test(stream: Any = None) -> int:
    global _SELF_TEST_RUNNING
    stream = stream or sys.stdout
    if _SELF_TEST_RUNNING:
        print("check_site.py: self-test already running: OK", file=stream)
        return 0
    _SELF_TEST_RUNNING = True
    try:
        module = sys.modules.get(__name__)
        if module is None:
            print("check_site.py: self-test module is not importable", file=sys.stderr)
            return 1
        suite = unittest.defaultTestLoader.loadTestsFromModule(module)
        result = unittest.TextTestRunner(verbosity=1, stream=stream).run(suite)
        return 0 if result.wasSuccessful() else 1
    finally:
        _SELF_TEST_RUNNING = False


_SELF_TEST_RUNNING = False


def main(argv: Sequence[str] | None = None, *, git: Any = None) -> int:
    arguments = list(sys.argv[1:] if argv is None else argv)
    try:
        opts = _parse_args(arguments)
    except UsageError as exc:
        print(f"check_site.py: USAGE_ERROR: {exc}", file=sys.stderr)
        return 2

    if opts["help"]:
        print(USAGE, end="")
        return 0

    if opts["self_test"]:
        return _run_self_test()

    git = git or build_site.GitRunner()

    if opts["check_source"]:
        contract_path = (
            Path(opts["contract"])
            if opts["contract"]
            else build_site.REPO_ROOT / CONTRACT_REPO_PATH
        )
        if opts["contract"]:
            # An alternate contract cannot be probed against this checkout's pin.
            report = check_source(contract_path)
        else:
            report = check_source(
                contract_path,
                git=git,
                require_on_main=opts["require_on_main"],
            )
        rc = _emit(report)
        if rc == 0:
            print(f"check_site.py: OK (check-source: {contract_path.as_posix()})")
        return rc

    if opts["check_preview_source"]:
        contract_path = (
            Path(opts["contract"])
            if opts["contract"]
            else build_site.REPO_ROOT / CONTRACT_REPO_PATH
        )
        report = check_source(contract_path, require_pin=False)
        rc = _emit(report)
        if rc == 0:
            print(
                "check_site.py: OK (check-preview-source: "
                f"{contract_path.as_posix()}; pin not asserted)"
            )
        return rc

    if opts["print_tip"]:
        tip = git.content_tip()
        if not tip or not COMMIT_RE.match(tip):
            print("check_site.py: TIP_NOT_FOUND: no docs-site content tip", file=sys.stderr)
            return 1
        print(tip)
        return 0

    expect = "preview" if opts["preview"] else "local" if opts["local"] else None

    if opts["assemble_root"]:
        root = Path(opts["assemble_root"])
        report = check_tree(root, mode="assemble", git=git, expect=expect)
        rc = _emit(report)
        if rc == 0:
            print(f"check_site.py: OK (assemble-root: {root.as_posix()})")
        return rc

    if opts["dist"]:
        root = Path(opts["dist"])
        mode = "dist"
    elif opts["site"] or opts["root"]:
        root = Path(opts["site"] or opts["root"])
        mode = "site"
    else:
        # Default: run the suite first; validate the built site when it exists.
        rc = _run_self_test()
        built = build_site.DEFAULT_BUILD_ROOT / "site" / "docs"
        if built.is_dir():
            report = check_tree(built, mode="dist", git=git, expect=expect)
            rc = _emit(report) or rc
            if not report.errors:
                print(f"check_site.py: OK (built site: {built.as_posix()})")
        else:
            print("built-site check skipped (no .site-build/site/docs)")
        return rc

    report = check_tree(root, mode=mode, git=git, expect=expect)
    rc = _emit(report)
    if rc == 0:
        print(f"check_site.py: OK ({mode}: {root.as_posix()})")
    return rc


# ---------------------------------------------------------------------------
# Self-test (stdlib unittest; synthetic trees, no network, no npm, no Cargo)
# ---------------------------------------------------------------------------
REPO_FILE = Path(__file__).resolve()
if __name__ == "check_site_under_test":
    # This copy was loaded by the harness below; never load another copy.
    checker = sys.modules[__name__]
else:
    SPEC = importlib.util.spec_from_file_location("check_site_under_test", REPO_FILE)
    checker = importlib.util.module_from_spec(SPEC)
    sys.modules.setdefault("check_site_under_test", checker)
    SPEC.loader.exec_module(checker)

REPO = "https://github.com/carbon-mine/carbon-desktop"
ORIGIN = "https://carbon-mine.github.io"
BASE = "/carbon-desktop/"
DOCS_BASE = "/carbon-desktop/docs/"
PIN = "a" * 40
TIP = "b" * 40
SHORT = "a" * 7
DELETE = object()

DEFAULT_SLUGS = [
    "index",
    "getting-started/install",
    "getting-started/first-launch",
    "instances/create-and-edit",
    "instances/library",
    "instances/import-mrpack",
    "instances/appearance",
    "play/prepare",
    "play/launch-status",
    "accounts/microsoft-sign-in",
    "accounts/manage-accounts",
    "worlds/browse",
    "worlds/transfer",
    "multiplyer/join",
    "troubleshooting/install-and-startup",
    "troubleshooting/setup-and-downloads",
    "troubleshooting/accounts-and-play",
    "troubleshooting/report-a-problem",
    "reference/design-tokens",
]
SECRET_SAMPLES = [
    "ghp_1234567890abcdefghijklmnopqrstuvwxyz",
    "github_pat_11ABCDEFG0abcdefghijklmnopqrstuvwxyz_abcdefghijklmnopqrstuvwxyz",
    "Authorization: Bearer eyJhbGciOiJIUzI1NiJ9",
    "-----BEGIN PRIVATE KEY-----",
    "https://login.microsoftonline.com/common/oauth2?client_id=00000000-0000-0000-0000-000000000000",
    r"C:\Users\Alice\AppData\Local\Minecraft",
    "/home/alice/.minecraft",
    "%APPDATA%\\.minecraft",
    r"\AppData\Local\Temp\token",
    "device code ABCD-EFGH enter this at https://microsoft.com/devicelogin",
    "Account 3f2504e0-4f89-41d3-9a0c-0305e82c3301 is ready",
    "alice@example.com",
]

# ---- tiny file helpers ----
def write(path, text):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    if isinstance(text, bytes):
        path.write_bytes(text)
    else:
        path.write_text(text, encoding="utf-8")
    return path


def write_json(path, data):
    return write(path, json.dumps(data, indent=2, sort_keys=True) + "\n")


def sha256_file(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def png_bytes(width=1200, height=630):
    """Minimal valid PNG; IHDR carries width/height, read back with struct."""

    def chunk(tag, data):
        return (
            struct.pack(">I", len(data))
            + tag
            + data
            + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
        )

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    rows = b"".join(b"\x00" + b"\x00\x00\x00" * width for _ in range(height))
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", zlib.compress(rows))
        + chunk(b"IEND", b"")
    )


# ---- contract / receipt builders ----
def contract(**overrides):
    data = {
        "schema_version": 1,
        "repository": REPO,
        "channel": {
            "name": "current",
            "display": "Current",
            "commit": PIN,
            "route": "/docs/",
        },
        "site": {
            "origin": ORIGIN,
            "base_path": BASE,
            "docs_base_path": DOCS_BASE,
        },
        "sources": {
            "shell": "docs-site",
            "content": "docs-site/src/content/docs",
            "design_tokens": "design-system/inherited/tokens.css",
            "design_fonts": "design-system/fonts.css",
            "design_verifier": "design-system/verify_seed.py",
        },
    }
    for dotted, value in overrides.items():
        node = data
        *parts, last = dotted.split(".")
        for part in parts:
            node = node[part]
        if value is DELETE:
            del node[last]
        else:
            node[last] = value
    return data


def pin_tree_files():
    return list(contract()["sources"].values())


def make_fake_git(*, tip=PIN, on_main=True, diff_paths=(), files_at_pin=None, archive_fn=None):
    class G:
        def rev_parse(self, ref):
            return tip

        def content_tip(self, path="docs-site/"):
            return tip

        def is_ancestor(self, commit, ref="origin/main"):
            return on_main

        def diff_quiet(self, a, b, paths):
            changed = set(diff_paths)
            return not any(
                path == prefix or path.startswith(prefix.rstrip("/") + "/")
                for path in changed
                for prefix in paths
            )

        def ls_tree(self, commit, path):
            return path in (files_at_pin if files_at_pin is not None else pin_tree_files())

        def archive(self, commit):
            return archive_fn(commit) if archive_fn else Path(".")

    return G()


# ---- the synthetic site fixture ----
class Fixture:
    """One valid publication tree; individual tests mutate it and call build()."""

    def __init__(
        self,
        root,
        *,
        mode="publication",
        revision=PIN,
        deployment=TIP,
        contract_data=None,
    ):
        self.root = Path(root)
        self.mode = mode
        self.revision = revision
        self.deployment = deployment
        self.contract_data = contract_data or contract()
        self.pages = {
            slug: {
                "lifecycle": "shipped",
                "body": "<p>Stable guidance.</p>",
                "links": [],
                "srcs": [],
                "ids": ["top"],
                "raw_head": [],
                "meta": {},
                "drop_meta": set(),
            }
            for slug in DEFAULT_SLUGS
        }
        self.slugs = list(DEFAULT_SLUGS)
        self.card_name = "assets/social/og-docs.png"
        self.card_bytes = None
        self.sitemap_entries = None
        self.assemble = False

    def add_page(self, slug, **kw):
        spec_ = {
            "lifecycle": "shipped",
            "body": "<p>Stable guidance.</p>",
            "links": [],
            "srcs": [],
            "ids": ["top"],
            "raw_head": [],
            "meta": {},
            "drop_meta": set(),
        }
        spec_.update(kw)
        self.pages[slug] = spec_
        if slug not in self.slugs:
            self.slugs.append(slug)
        return self

    def drop_page(self, slug):
        self.pages.pop(slug, None)
        if slug in self.slugs:
            self.slugs.remove(slug)
        return self

    def build(self):
        self._write_contract()
        self._write_assets()
        self._write_source()
        self._write_index()
        self._write_pages()
        self._write_sitemap()
        write(
            self.root / "docs" / "404.html",
            self._page_html(
                "404",
                {
                    "lifecycle": "shipped",
                    "body": "Not found.",
                    "links": [],
                    "srcs": [],
                    "ids": ["top"],
                    "raw_head": [],
                    "meta": {},
                    "drop_meta": set(),
                },
                include_in_sidebar=False,
            ),
        )
        card = self.root / "docs" / self.card_name
        card.parent.mkdir(parents=True, exist_ok=True)
        card.write_bytes(self.card_bytes if self.card_bytes is not None else png_bytes())
        if self.assemble:
            self._write_manifest()
        return self

    def _write_contract(self):
        write_json(self.root / "docs" / "site-source.json", self.contract_data)

    def _write_assets(self):
        write(self.root / "docs" / "assets" / "tokens.css", ":root{--a:#fff}\n")
        write(self.root / "docs" / "assets" / "fonts.css", "@font-face{}\n")

    def _write_source(self):
        data = {
            "schema": "carbon-desktop-docs-source/v1",
            "revision": self.revision,
            "channel": {"name": "current", "display": "Current", "route": "/docs/"},
            "route": "/docs/",
            "pinned_url": f"{REPO}/commit/{self.revision}",
            "build_mode": self.mode,
            "tokens": {
                "sha256": sha256_file(self.root / "docs" / "assets" / "tokens.css"),
                "seed_verified": True,
            },
            "fonts": {
                "sha256": sha256_file(self.root / "docs" / "assets" / "fonts.css"),
                "seed_verified": True,
            },
            "screenshots": {
                "commit": self.deployment,
                "manifest_name": f"readme-screenshots-{self.deployment[:7]}",
            },
        }
        if self.mode == "publication":
            data["deployment_revision"] = self.deployment
        else:
            data.pop("revision", None)
            data.pop("deployment_revision", None)
            data.pop("pinned_url", None)
            data["inputs"] = "working-tree"
            data["publishable"] = False
        write_json(self.root / "docs" / "source.json", data)

    def _write_index(self):
        data = {
            "schema_version": self.contract_data["schema_version"],
            "repository": self.contract_data["repository"],
            "generated_from": {
                "path": "docs/site-source.json",
                "sha256": sha256_file(self.root / "docs" / "site-source.json"),
            },
            "channels": {"current": copy.deepcopy(self.contract_data["channel"])},
            "versions": [
                {
                    "channel": "current",
                    "display": "Current",
                    "commit": PIN,
                    "route": "/docs/",
                    "default": True,
                    "slugs": list(self.slugs),
                }
            ],
        }
        write_json(self.root / "docs" / "version-index.json", data)

    def _page_html(self, slug, spec_, *, include_in_sidebar=True):
        canonical = DOCS_BASE + ("" if slug == "index" else slug + "/")

        def meta(kind, key, value):
            if key in spec_["drop_meta"]:
                return ""
            val = spec_["meta"].get(key, value)
            if kind == "name":
                return f'<meta name="{key}" content="{val}">\n'
            if kind == "property":
                return f'<meta property="{key}" content="{val}">\n'
            return ""

        head = [
            '<!doctype html><html lang="en"><head><meta charset="utf-8">',
            f"<title>{spec_['meta'].get('title', 'Carbon Desktop docs')}</title>",
            meta("name", "description", "User documentation for Carbon Desktop."),
            f'<link rel="canonical" href="{spec_["meta"].get("canonical", canonical)}">',
            f'<link rel="sitemap" href="{ORIGIN}{DOCS_BASE}sitemap.xml">',
            meta("property", "og:type", "website"),
            meta("property", "og:site_name", "Carbon Desktop"),
            meta("property", "og:title", "Carbon Desktop docs"),
            meta("property", "og:description", "User documentation for Carbon Desktop."),
            meta("property", "og:url", canonical),
            meta("property", "og:image", DOCS_BASE + self.card_name + "?v=1"),
            meta("property", "og:image:type", "image/png"),
            meta("property", "og:image:width", "1200"),
            meta("property", "og:image:height", "630"),
            meta("property", "og:image:alt", "Carbon Desktop documentation card"),
            meta("name", "twitter:card", "summary_large_image"),
            meta("name", "twitter:title", "Carbon Desktop docs"),
            meta("name", "twitter:image", DOCS_BASE + self.card_name + "?v=1"),
            meta("name", "twitter:image:alt", "Carbon Desktop documentation card"),
        ]
        head.extend(spec_["raw_head"])
        head.append("</head><body>")
        if self.mode == "publication":
            head.append(
                f'<header class="site-banner"><span class="Current">Current</span>'
                f'<span data-site-commit="{PIN}">'
                f'<a href="{REPO}/commit/{PIN}">Pinned to {PIN[:7]}</a></span></header>'
            )
        else:
            head.append(
                '<header class="site-banner"><span>Unpublished preview</span>'
                '<span class="Current">Current</span></header>'
            )
        if include_in_sidebar:
            head.append("<nav data-sidebar>")
            for s in self.slugs:
                href = DOCS_BASE if s == "index" else DOCS_BASE + s + "/"
                head.append(f'<a href="{href}">{s}</a>')
            head.append("</nav>")
        head.append('<main id="main"><h1 id="top">Docs</h1>')
        head.append(spec_["body"])
        for href in spec_["links"]:
            head.append(f'<a href="{href}">link</a>')
        for src in spec_["srcs"]:
            head.append(f'<img src="{src}" alt="sample">')
        for ident in spec_["ids"]:
            head.append(f'<section id="{ident}">section</section>')
        if spec_["lifecycle"] == "limited":
            head.append('<aside data-status="limited">This feature has stated bounds.</aside>')
        if spec_["lifecycle"] == "in-development":
            head.append(
                '<aside data-status="in-development">Not shipped: this feature is '
                "not available yet.</aside>"
            )
        head.append("</main></body></html>")
        return "".join(head)

    def _write_pages(self):
        for slug, spec_ in self.pages.items():
            path = self.root / "docs" / ("" if slug == "index" else slug) / "index.html"
            write(path, self._page_html(slug, spec_))

    def _write_sitemap(self):
        entries = self.sitemap_entries
        if entries is None:
            entries = [
                (ORIGIN + DOCS_BASE + ("" if s == "index" else s + "/"), "2026-01-02T00:00:00Z")
                for s in self.slugs
                if self.pages[s]["lifecycle"] != "in-development"
            ]
        lines = [
            '<?xml version="1.0" encoding="UTF-8"?>',
            '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">',
        ]
        for loc, lastmod in entries:
            lines.append(f"<url><loc>{loc}</loc><lastmod>{lastmod}</lastmod></url>")
        lines.append("</urlset>")
        write(self.root / "docs" / "sitemap.xml", "\n".join(lines))

    def _write_manifest(self):
        write_json(
            self.root / "manifest.json",
            {
                "commit": self.deployment,
                "screenshots": [
                    {
                        "id": "og-docs",
                        "file": "og-docs.png",
                        "alt": "Carbon Desktop documentation card",
                        "width": 1200,
                        "height": 630,
                        "bytes": len(png_bytes()),
                        "sha256": hashlib.sha256(png_bytes()).hexdigest(),
                    }
                ],
            },
        )
        (self.root / "og-docs.png").write_bytes(
            self.card_bytes if self.card_bytes is not None else png_bytes()
        )


# ---- base TestCase ----
class CheckerTestCase(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)

    def report(self, fx=None, *, mode="site", root=None):
        return checker.check_tree(root or (fx or self.fx).root, mode=mode)

    def codes(self, report):
        return [f.code for f in report.errors]

    def assertFinds(self, report, code, substring=None):
        hits = [f for f in report.errors if f.code == code]
        self.assertTrue(hits, f"expected {code!r}; got {self.codes(report)}")
        if substring:
            self.assertTrue(
                any(substring in f.message for f in hits),
                f"{code!r} messages lacked {substring!r}: {[f.message for f in hits]}",
            )

    def assertClean(self, report):
        self.assertEqual([(f.code, f.message) for f in report.errors], [])

    def build_valid(self, **fx_kw):
        self.fx = Fixture(self.root, **fx_kw).build()
        return self.fx



class TestCheckSourceContracts(CheckerTestCase):
    """S2 contract plus its negative matrix; S5 re-hosts these as checker tests."""

    def _check(self, data, *, files_at_pin=None):
        write_json(self.root / "contract.json", data)
        git = make_fake_git(files_at_pin=files_at_pin)
        return checker.check_source(
            self.root / "contract.json", git=git, pin_tree=self.root / "pin"
        )

    def _make_pin_tree(self):
        for rel in pin_tree_files():
            target = self.root / "pin" / rel
            if any(other.startswith(rel + "/") for other in pin_tree_files()):
                target.mkdir(parents=True, exist_ok=True)
            else:
                write(target, "x\n")

    def test_accepts_checked_in_contract(self):
        self._make_pin_tree()
        self.assertClean(self._check(contract()))

    def test_check_source_cli_passes_valid_contract(self):
        self._make_pin_tree()
        write_json(self.root / "contract.json", contract())
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            rc = checker.main(["--check-source", "--contract", str(self.root / "contract.json")])
        self.assertEqual(rc, 0)

    def test_preview_source_check_accepts_missing_pin_object(self):
        write_json(self.root / "contract.json", contract())
        report = checker.check_source(self.root / "contract.json", require_pin=False)
        self.assertClean(report)

    def test_preview_source_check_cli_passes_without_pin_object(self):
        write_json(self.root / "contract.json", contract())
        with redirect_stdout(io.StringIO()) as out, redirect_stderr(io.StringIO()):
            rc = checker.main(
                ["--check-preview-source", "--contract", str(self.root / "contract.json")]
            )
        self.assertEqual(rc, 0)
        self.assertIn("pin not asserted", out.getvalue())

    def test_preview_source_check_still_rejects_invalid_shape(self):
        write_json(self.root / "contract.json", contract(**{"channel.route": "/guide/"}))
        report = checker.check_source(self.root / "contract.json", require_pin=False)
        self.assertFinds(report, "CONTRACT_ROUTE", "/docs/")

    def test_require_on_main_rejects_unreachable_pin(self):
        self._make_pin_tree()
        write_json(self.root / "contract.json", contract())
        report = checker.check_source(
            self.root / "contract.json",
            git=make_fake_git(on_main=False),
            require_on_main=True,
        )
        self.assertFinds(report, "CONTRACT_PIN_NOT_ON_MAIN", "origin/main")

    def test_rejects_short_sha(self):
        self.assertFinds(
            self._check(contract(**{"channel.commit": SHORT})), "CONTRACT_COMMIT_FORMAT", "40"
        )

    def test_rejects_uppercase_sha(self):
        self.assertFinds(
            self._check(contract(**{"channel.commit": "A" * 40})),
            "CONTRACT_COMMIT_FORMAT",
            "hex",
        )

    def test_rejects_non_hex_sha(self):
        self.assertFinds(
            self._check(contract(**{"channel.commit": "g" * 40})),
            "CONTRACT_COMMIT_FORMAT",
            "hex",
        )

    def test_rejects_wrong_route(self):
        self.assertFinds(
            self._check(contract(**{"channel.route": "/guide/"})), "CONTRACT_ROUTE", "/docs/"
        )

    def test_rejects_wrong_display(self):
        self.assertFinds(
            self._check(contract(**{"channel.display": "Stable"})), "CONTRACT_DISPLAY", "Current"
        )

    def test_rejects_wrong_channel_name(self):
        self.assertFinds(
            self._check(contract(**{"channel.name": "next"})),
            "CONTRACT_CHANNEL_NAME",
            "current",
        )

    def test_rejects_second_channel(self):
        self.assertFinds(
            self._check(contract(channels=[contract()["channel"], contract()["channel"]])),
            "CONTRACT_CHANNEL_COUNT",
            "one channel",
        )

    def test_rejects_unknown_top_level_key(self):
        self.assertFinds(
            self._check(contract(mystery=True)), "CONTRACT_UNKNOWN_KEY", "unknown"
        )

    def test_rejects_extra_key_at_channel_level(self):
        self.assertFinds(
            self._check(contract(**{"channel.draft": {"commit": SHORT}})),
            "CONTRACT_CHANNEL_EXTRA_KEY",
            "channel",
        )

    def test_rejects_schema_version_other_than_one(self):
        self.assertFinds(
            self._check(contract(schema_version=2)), "CONTRACT_SCHEMA_VERSION", "1"
        )

    def test_rejects_repository_not_matching_pages_site(self):
        self.assertFinds(
            self._check(contract(repository=REPO + "-fork")),
            "CONTRACT_REPOSITORY_MISMATCH",
            REPO,
        )

    def test_rejects_origin_not_matching_pages_site(self):
        self.assertFinds(
            self._check(contract(**{"site.origin": "https://example.com"})),
            "CONTRACT_ORIGIN_MISMATCH",
            ORIGIN,
        )

    def test_rejects_source_path_missing_at_pin(self):
        self._make_pin_tree()
        missing = pin_tree_files()[2]
        self.assertFinds(
            self._check(
                contract(),
                files_at_pin=[p for p in pin_tree_files() if p != missing],
            ),
            "CONTRACT_SOURCE_PATH_MISSING",
            missing,
        )

    def test_print_tip_emits_single_40_hex_sha(self):
        out = io.StringIO()
        with redirect_stdout(out):
            rc = checker.main(["--print-tip"], git=make_fake_git(tip=PIN))
        self.assertEqual(rc, 0)
        self.assertEqual(out.getvalue().strip(), PIN)
        self.assertRegex(out.getvalue().strip(), r"^[0-9a-f]{40}$")


class TestContractDerivedMetadata(CheckerTestCase):
    def test_valid_tree_passes(self):
        self.assertClean(self.report(self.build_valid()))

    def test_version_index_channel_matches_contract(self):
        fx = self.build_valid()
        idx = json.loads((fx.root / "docs" / "version-index.json").read_text())
        idx["channels"]["current"]["display"] = "Stable"
        write_json(fx.root / "docs" / "version-index.json", idx)
        self.assertFinds(self.report(fx), "VERSION_INDEX_CHANNEL", "Current")

    def test_version_index_uses_full_commit_not_short_sha(self):
        fx = self.build_valid()
        idx = json.loads((fx.root / "docs" / "version-index.json").read_text())
        idx["versions"][0]["commit"] = PIN[:7]
        write_json(fx.root / "docs" / "version-index.json", idx)
        self.assertFinds(self.report(fx), "VERSION_INDEX_VERSIONS", "40")

    def test_version_index_slugs_equal_page_set(self):
        fx = self.build_valid()
        fx.add_page("extra/page")
        fx.add_page("another/page")
        fx.build()
        idx = json.loads((fx.root / "docs" / "version-index.json").read_text())
        idx["versions"][0]["slugs"].remove("extra/page")
        write_json(fx.root / "docs" / "version-index.json", idx)
        self.assertFinds(self.report(fx), "VERSION_INDEX_SLUGS", "extra/page")

    def test_version_index_generated_from_matches_contract_sha256(self):
        fx = self.build_valid()
        idx = json.loads((fx.root / "docs" / "version-index.json").read_text())
        idx["generated_from"]["sha256"] = "0" * 64
        write_json(fx.root / "docs" / "version-index.json", idx)
        self.assertFinds(self.report(fx), "VERSION_INDEX_GENERATED_FROM", "sha256")

    def test_version_index_schema_version(self):
        fx = self.build_valid()
        idx = json.loads((fx.root / "docs" / "version-index.json").read_text())
        idx["schema_version"] = 2
        write_json(fx.root / "docs" / "version-index.json", idx)
        self.assertFinds(self.report(fx), "VERSION_INDEX_SCHEMA", "1")

    def test_version_index_missing(self):
        fx = self.build_valid()
        (fx.root / "docs" / "version-index.json").unlink()
        self.assertFinds(self.report(fx), "VERSION_INDEX_MISSING", "version-index.json")

    def test_source_revision_agrees_with_contract_pin(self):
        fx = self.build_valid()
        src = json.loads((fx.root / "docs" / "source.json").read_text())
        src["revision"] = TIP
        write_json(fx.root / "docs" / "source.json", src)
        self.assertFinds(self.report(fx), "SOURCE_REVISION_MISMATCH", PIN)

    def test_source_pinned_url_agrees_with_contract(self):
        fx = self.build_valid()
        src = json.loads((fx.root / "docs" / "source.json").read_text())
        src["pinned_url"] = f"{REPO}/commit/{SHORT}"
        write_json(fx.root / "docs" / "source.json", src)
        self.assertFinds(self.report(fx), "SOURCE_PINNED_URL_MISMATCH", REPO + "/commit/")

    def test_source_route_agrees_with_contract(self):
        fx = self.build_valid()
        src = json.loads((fx.root / "docs" / "source.json").read_text())
        src["route"] = "/guide/"
        write_json(fx.root / "docs" / "source.json", src)
        self.assertFinds(self.report(fx), "SOURCE_ROUTE_MISMATCH", "/docs/")

    def test_source_missing_fails(self):
        fx = self.build_valid()
        (fx.root / "docs" / "source.json").unlink()
        self.assertFinds(self.report(fx), "SOURCE_MISSING", "source.json")

    def test_source_schema_fails(self):
        fx = self.build_valid()
        src = json.loads((fx.root / "docs" / "source.json").read_text())
        src["schema"] = "carbon-desktop-docs-source/v2"
        write_json(fx.root / "docs" / "source.json", src)
        self.assertFinds(self.report(fx), "SOURCE_SCHEMA", "v1")


class TestPinAndReceipt(CheckerTestCase):
    def test_pin_must_resolve_to_commit_object(self):
        report = checker.check_pin_gate(PIN, git=make_fake_git(tip=None))
        self.assertFinds(report, "PIN_NOT_A_COMMIT", "commit")

    def test_pin_must_be_reachable_from_origin_main(self):
        report = checker.check_pin_gate(PIN, git=make_fake_git(on_main=False))
        self.assertFinds(report, "PIN_NOT_ON_MAIN", "origin/main")

    def test_require_on_main_makes_reachability_mandatory(self):
        report = checker.check_pin_gate(
            PIN, git=make_fake_git(on_main=False), require_on_main=True
        )
        self.assertFinds(report, "PIN_NOT_ON_MAIN", "--require-on-main")

    def test_nonzero_diff_on_published_paths_requires_repin(self):
        report = checker.check_pin_gate(PIN, git=make_fake_git(diff_paths=["docs-site"]))
        self.assertFinds(report, "REPIN_REQUIRED", "re-pin")

    def test_diff_on_design_system_requires_repin(self):
        report = checker.check_pin_gate(
            PIN, git=make_fake_git(diff_paths=["design-system/tokens.css"])
        )
        self.assertFinds(report, "REPIN_REQUIRED", "re-pin")

    def test_pin_may_lag_in_non_published_files(self):
        self.assertClean(
            checker.check_pin_gate(
                PIN, git=make_fake_git(diff_paths=["README.md", "crates/foo/src/lib.rs"])
            )
        )

    def test_export_uses_git_archive_not_working_tree(self):
        snap = self.root / "snapshot"
        write(snap / "docs-site" / "src" / "content" / "docs" / "index.mdx", "pinned")
        write(
            self.root / "docs-site" / "src" / "content" / "docs" / "index.mdx",
            "working edit",
        )
        tree = checker.export_tree(PIN, git=make_fake_git(archive_fn=lambda c: snap))
        self.assertIn(
            "pinned",
            (tree / "docs-site" / "src" / "content" / "docs" / "index.mdx").read_text(),
        )
        self.assertNotIn(
            "working edit",
            (tree / "docs-site" / "src" / "content" / "docs" / "index.mdx").read_text(),
        )

    def test_seed_verification_failure_aborts(self):
        self.assertFinds(
            checker.check_seed(self.root, verifier=lambda tree: False),
            "SEED_VERIFY_FAILED",
            "verify_seed",
        )

    def test_seed_verification_success(self):
        self.assertClean(checker.check_seed(self.root, verifier=lambda tree: True))

    def test_publication_receipt_records_both_revisions(self):
        src = checker.make_source(contract(), mode="publication", deployment_sha=TIP)
        self.assertEqual(src["revision"], PIN)
        self.assertEqual(src["deployment_revision"], TIP)
        self.assertEqual(src["build_mode"], "publication")

    def test_publication_receipt_without_capture_has_no_deployment_revision(self):
        src = checker.make_source(contract(), mode="publication", deployment_sha=None)
        self.assertNotIn("deployment_revision", src)
        self.assertEqual(src["revision"], PIN)

    def test_preview_receipt_omits_both_revisions_and_sets_mode(self):
        src = checker.make_source(contract(), mode="preview")
        self.assertEqual(src["build_mode"], "preview")
        self.assertNotIn("revision", src)
        self.assertNotIn("deployment_revision", src)
        self.assertEqual(src["inputs"], "working-tree")
        self.assertIs(src["publishable"], False)

    def test_banner_names_revision_not_deployment_tip(self):
        banner = checker.make_banner(contract(), mode="publication", revision=PIN)
        self.assertIn(f"Pinned to {PIN[:7]}", banner)
        self.assertNotIn(f"Pinned to {TIP[:7]}", banner)
        self.assertIn(f"{REPO}/commit/{PIN}", banner)

    def test_preview_banner_has_no_pin_claim(self):
        banner = checker.make_banner(contract(), mode="preview")
        self.assertIn("Unpublished preview", banner)
        self.assertNotIn("Pinned to", banner)

    def test_receipt_is_deterministic_for_same_inputs(self):
        a = checker.make_source(contract(), mode="publication", deployment_sha=TIP)
        b = checker.make_source(contract(), mode="publication", deployment_sha=TIP)
        self.assertEqual(json.dumps(a, sort_keys=True), json.dumps(b, sort_keys=True))


class TestInternalLinkResolution(CheckerTestCase):
    def test_valid_internal_links_pass(self):
        self.assertClean(self.report(self.build_valid()))

    def test_missing_target_file_fails(self):
        fx = self.build_valid()
        fx.pages["index"]["links"].append(DOCS_BASE + "not-here/")
        fx.build()
        self.assertFinds(self.report(fx), "LINK_TARGET_MISSING", "not-here")

    def test_path_escaping_docs_base_fails(self):
        fx = self.build_valid()
        fx.pages["index"]["links"].append(BASE + "adr/")
        fx.build()
        self.assertFinds(self.report(fx), "LINK_PATH_ESCAPE", "docs")

    def test_double_slash_in_route_fails(self):
        fx = self.build_valid()
        fx.pages["index"]["links"].append(DOCS_BASE + "worlds//browse/")
        fx.build()
        self.assertFinds(self.report(fx), "LINK_DOUBLE_SLASH", "//")

    def test_link_to_sibling_site_path_fails(self):
        fx = self.build_valid()
        fx.pages["index"]["links"].append("/carbon-desktop/other-site/")
        fx.build()
        self.assertFinds(self.report(fx), "LINK_SIBLING_SITE_PATH", "sibling")

    def test_missing_image_src_fails(self):
        fx = self.build_valid()
        fx.pages["index"]["srcs"].append(DOCS_BASE + "missing.png")
        fx.build()
        self.assertFinds(self.report(fx), "LINK_TARGET_MISSING", "missing.png")

    def test_canonical_outside_docs_base_fails(self):
        fx = self.build_valid()
        fx.pages["index"]["meta"]["canonical"] = BASE + "docs/../outside"
        fx.build()
        self.assertFinds(self.report(fx), "META_CANONICAL_BASE", DOCS_BASE)


class TestFragmentResolution(CheckerTestCase):
    def test_same_page_fragment_resolves(self):
        fx = self.build_valid()
        fx.pages["index"]["links"].append(DOCS_BASE + "#top")
        fx.build()
        self.assertClean(self.report(fx))

    def test_cross_page_fragment_resolves(self):
        fx = self.build_valid()
        fx.pages["index"]["links"].append(DOCS_BASE + "worlds/browse/#library-layout")
        fx.pages["worlds/browse"]["ids"].append("library-layout")
        fx.build()
        self.assertClean(self.report(fx))

    def test_missing_anchor_fails(self):
        fx = self.build_valid()
        fx.pages["index"]["links"].append(DOCS_BASE + "worlds/browse/#no-such-id")
        fx.build()
        self.assertFinds(self.report(fx), "FRAGMENT_ANCHOR_MISSING", "no-such-id")

    def test_missing_cross_page_anchor_fails(self):
        fx = self.build_valid()
        fx.pages["index"]["links"].append(DOCS_BASE + "play/prepare/#checklist")
        fx.build()
        self.assertFinds(self.report(fx), "FRAGMENT_CROSS_PAGE_MISSING", "checklist")


class TestPageMetadata(CheckerTestCase):
    TAGS = [
        "title",
        "description",
        "canonical",
        "og:type",
        "og:site_name",
        "og:title",
        "og:description",
        "og:url",
        "og:image",
        "og:image:type",
        "og:image:width",
        "og:image:height",
        "og:image:alt",
        "twitter:card",
        "twitter:title",
        "twitter:image",
        "twitter:image:alt",
    ]

    def test_all_metadata_present_on_every_page(self):
        self.assertClean(self.report(self.build_valid()))

    def test_each_required_tag_missing_fails_individually(self):
        for tag in self.TAGS:
            with self.subTest(tag=tag):
                fx = Fixture(self.root).build()
                page = fx.root / "docs" / "index.html"
                html = page.read_text()
                if tag == "title":
                    html = html.replace("<title>Carbon Desktop docs</title>", "")
                elif tag == "canonical":
                    html = re.sub(r'<link rel="canonical"[^>]*>', "", html)
                else:
                    html = re.sub(
                        r'<meta (?:name|property)="' + re.escape(tag) + r'"[^>]*>', "", html
                    )
                write(page, html)
                self.assertFinds(self.report(fx), "META_MISSING", tag)

    def test_duplicate_tag_fails(self):
        fx = self.build_valid()
        fx.pages["index"]["raw_head"].append('<meta property="og:title" content="again">')
        fx.build()
        self.assertFinds(self.report(fx), "META_DUPLICATE", "og:title")

    def test_og_image_requires_cache_query(self):
        fx = self.build_valid()
        fx.pages["index"]["meta"]["og:image"] = DOCS_BASE + self.fx.card_name
        fx.build()
        self.assertFinds(self.report(fx), "META_OG_IMAGE_QUERY", "?v=")

    def test_twitter_image_requires_cache_query(self):
        fx = self.build_valid()
        fx.pages["index"]["meta"]["twitter:image"] = DOCS_BASE + self.fx.card_name
        fx.build()
        self.assertFinds(self.report(fx), "META_OG_IMAGE_QUERY", "?v=")


class TestSidebarAndPageSet(CheckerTestCase):
    def test_every_page_in_sidebar_once(self):
        self.assertClean(self.report(self.build_valid()))

    def test_orphan_page_fails(self):
        fx = self.build_valid()
        fx.drop_page("worlds/transfer")
        fx.build()
        html = (fx.root / "docs" / "index.html").read_text()
        write(
            fx.root / "docs" / "index.html",
            html.replace(
                '<a href="/carbon-desktop/docs/instances/library/">instances/library</a>', ""
            ),
        )
        self.assertFinds(self.report(fx), "SIDEBAR_ORPHAN_PAGE", "instances/library")

    def test_sidebar_entry_without_page_fails(self):
        fx = self.build_valid()
        html = (fx.root / "docs" / "index.html").read_text()
        write(
            fx.root / "docs" / "index.html",
            html.replace("</nav>", '<a href="/carbon-desktop/docs/ghost/">ghost</a></nav>'),
        )
        self.assertFinds(self.report(fx), "SIDEBAR_ENTRY_WITHOUT_PAGE", "ghost")

    def test_duplicate_sidebar_entry_fails(self):
        fx = self.build_valid()
        html = (fx.root / "docs" / "index.html").read_text()
        extra = '<a href="/carbon-desktop/docs/worlds/browse/">worlds/browse</a>'
        write(fx.root / "docs" / "index.html", html.replace("</nav>", extra + "</nav>"))
        self.assertFinds(self.report(fx), "SIDEBAR_DUPLICATE", "worlds/browse")

    def test_built_page_set_equals_content_file_set(self):
        fx = self.build_valid()
        write(fx.root / "docs" / "orphan" / "index.html", "<html>not authored</html>")
        self.assertFinds(self.report(fx), "PAGE_SET_MISMATCH", "orphan")


class TestSocialCard(CheckerTestCase):
    def test_valid_card_passes(self):
        self.assertClean(self.report(self.build_valid()))

    def test_missing_card_fails(self):
        fx = self.build_valid()
        (fx.root / "docs" / fx.card_name).unlink()
        self.assertFinds(self.report(fx), "CARD_MISSING", "og-docs.png")

    def test_card_must_be_png(self):
        fx = self.build_valid()
        (fx.root / "docs" / fx.card_name).write_bytes(b"not a png")
        self.assertFinds(self.report(fx), "CARD_NOT_PNG", "PNG")

    def test_card_ihdr_must_be_1200x630(self):
        fx = self.build_valid()
        (fx.root / "docs" / fx.card_name).write_bytes(png_bytes(600, 315))
        self.assertFinds(self.report(fx), "CARD_IHDR_INVALID", "1200x630")


class TestSitemapAndScope(CheckerTestCase):
    def test_valid_sitemap_passes(self):
        self.assertClean(self.report(self.build_valid()))

    def test_sitemap_missing_fails(self):
        fx = self.build_valid()
        (fx.root / "docs" / "sitemap.xml").unlink()
        self.assertFinds(self.report(fx), "SITEMAP_MISSING", "sitemap.xml")

    def test_sitemap_extra_page_fails(self):
        fx = self.build_valid()
        fx.sitemap_entries = [
            (ORIGIN + DOCS_BASE, "2026-01-02T00:00:00Z"),
            (ORIGIN + DOCS_BASE + "ghost/", "2026-01-02T00:00:00Z"),
        ]
        fx.build()
        self.assertFinds(self.report(fx), "SITEMAP_SET_MISMATCH", "ghost")

    def test_sitemap_missing_page_fails(self):
        fx = self.build_valid()
        fx.sitemap_entries = [(ORIGIN + DOCS_BASE, "2026-01-02T00:00:00Z")]
        fx.build()
        self.assertFinds(self.report(fx), "SITEMAP_SET_MISMATCH", "install")

    def test_sitemap_bad_lastmod_fails(self):
        fx = self.build_valid()
        fx.sitemap_entries = [(ORIGIN + DOCS_BASE, "yesterday")]
        fx.build()
        self.assertFinds(self.report(fx), "SITEMAP_LASTMOD_INVALID", "lastmod")

    def test_sitemap_duplicate_fails(self):
        fx = self.build_valid()
        fx.sitemap_entries = [(ORIGIN + DOCS_BASE, "2026-01-02T00:00:00Z")] * 2
        fx.build()
        self.assertFinds(self.report(fx), "SITEMAP_DUPLICATE", "duplicate")

    def test_sitemap_relative_loc_fails(self):
        fx = self.build_valid()
        fx.sitemap_entries = [(DOCS_BASE, "2026-01-02T00:00:00Z")]
        fx.build()
        self.assertFinds(self.report(fx), "SITEMAP_LOC_NOT_ABSOLUTE", "absolute")

    def test_second_sitemap_file_fails(self):
        fx = self.build_valid()
        fx.build()
        write(fx.root / "docs" / "sitemap-index.xml", "<sitemapindex/>")
        self.assertFinds(self.report(fx), "SITEMAP_MULTIPLE", "sitemap-index.xml")

    def test_sitemap_must_be_advertised(self):
        fx = self.build_valid()
        fx.build()
        page = fx.root / "docs" / "index.html"
        page.write_text(
            page.read_text(encoding="utf-8").replace('rel="sitemap"', 'rel="alternate"'),
            encoding="utf-8",
        )
        self.assertFinds(self.report(fx), "SITEMAP_NOT_ADVERTISED", "rel=\"sitemap\"")

    def test_sitemap_excludes_noindex_pages(self):
        fx = self.build_valid()
        fx.add_page("in-development/transfer", lifecycle="in-development")
        fx.build()
        xml = (fx.root / "docs" / "sitemap.xml").read_text()
        self.assertNotIn("in-development/transfer", xml)
        self.assertClean(self.report(fx))

    def test_sitemap_contains_noindex_page_fails(self):
        fx = self.build_valid()
        fx.add_page("in-development/transfer", lifecycle="in-development")
        fx.sitemap_entries = [
            (ORIGIN + DOCS_BASE + "in-development/transfer/", "2026-01-02T00:00:00Z")
        ]
        fx.build()
        self.assertFinds(self.report(fx), "SITEMAP_NOINDEX", "noindex")

    def test_404_exists(self):
        fx = self.build_valid()
        (fx.root / "docs" / "404.html").unlink()
        self.assertFinds(self.report(fx), "MISSING_404", "404.html")

    def test_no_page_outside_docs_base(self):
        fx = self.build_valid()
        write(fx.root / "guide" / "index.html", "<html>outside</html>")
        self.assertFinds(self.report(fx), "PAGE_OUTSIDE_DOCS", "docs")


class TestBannerByBuildMode(CheckerTestCase):
    def test_publication_banner_passes(self):
        self.assertClean(self.report(self.build_valid(mode="publication")))

    def test_publication_requires_exactly_one_data_site_commit(self):
        fx = self.build_valid(mode="publication")
        page = fx.root / "docs" / "index.html"
        write(
            page,
            page.read_text().replace(
                f'data-site-commit="{PIN}"',
                f'data-site-commit="{PIN}" data-site-commit="{TIP}"',
            ),
        )
        self.assertFinds(self.report(fx), "BANNER_COMMIT_COUNT", "exactly one")

    def test_publication_commit_must_be_full_40_hex(self):
        fx = self.build_valid(mode="publication")
        page = fx.root / "docs" / "index.html"
        write(page, page.read_text().replace(PIN, SHORT))
        self.assertFinds(self.report(fx), "BANNER_COMMIT_FORMAT", "40")

    def test_publication_pin_anchor_href_uses_repository_commit_full_sha(self):
        fx = self.build_valid(mode="publication")
        page = fx.root / "docs" / "index.html"
        write(page, page.read_text().replace(f"{REPO}/commit/{PIN}", f"{REPO}/blob/{PIN}"))
        self.assertFinds(self.report(fx), "BANNER_PIN_HREF", "/commit/")

    def test_publication_has_exactly_one_pin_claim(self):
        fx = self.build_valid(mode="publication")
        page = fx.root / "docs" / "index.html"
        write(
            page,
            page.read_text().replace("</header>", f"<a>Pinned to {PIN[:7]}</a></header>"),
        )
        self.assertFinds(self.report(fx), "BANNER_PIN_COUNT", "exactly one")

    def test_publication_has_no_channel_other_than_current(self):
        fx = self.build_valid(mode="publication")
        page = fx.root / "docs" / "index.html"
        write(page, page.read_text().replace('class="Current"', 'class="Next"'))
        self.assertFinds(self.report(fx), "BANNER_CHANNEL_EXTRA", "Current")

    def test_preview_banner_passes_when_source_says_preview(self):
        self.assertClean(self.report(self.build_valid(mode="preview")))

    def test_preview_must_show_unpublished_preview(self):
        fx = self.build_valid(mode="preview")
        page = fx.root / "docs" / "index.html"
        write(page, page.read_text().replace("Unpublished preview", "Published build"))
        self.assertFinds(self.report(fx), "BANNER_PREVIEW_LABEL_MISSING", "Unpublished preview")

    def test_preview_must_not_have_data_site_commit(self):
        fx = self.build_valid(mode="preview")
        page = fx.root / "docs" / "index.html"
        write(
            page,
            page.read_text().replace(
                "</header>", f'<span data-site-commit="{PIN}"></span></header>'
            ),
        )
        self.assertFinds(self.report(fx), "BANNER_PREVIEW_COMMIT_PRESENT", "data-site-commit")

    def test_preview_must_not_claim_a_pin(self):
        fx = self.build_valid(mode="preview")
        page = fx.root / "docs" / "index.html"
        write(
            page,
            page.read_text().replace("</header>", f"<a>Pinned to {PIN[:7]}</a></header>"),
        )
        self.assertFinds(self.report(fx), "BANNER_PREVIEW_PIN_CLAIM", "Pinned to")

    def test_preview_source_must_not_carry_revisions(self):
        fx = self.build_valid(mode="preview")
        src = json.loads((fx.root / "docs" / "source.json").read_text())
        src["revision"] = PIN
        write_json(fx.root / "docs" / "source.json", src)
        self.assertFinds(self.report(fx), "SOURCE_PREVIEW_REVISIONS_PRESENT", "revision")

    def test_preview_source_must_record_working_tree_provenance(self):
        fx = self.build_valid(mode="preview")
        src = json.loads((fx.root / "docs" / "source.json").read_text())
        src.pop("inputs")
        src.pop("publishable")
        write_json(fx.root / "docs" / "source.json", src)
        self.assertFinds(self.report(fx), "SOURCE_PREVIEW_PROVENANCE", "working-tree")

    def test_publication_source_must_not_record_working_tree_provenance(self):
        fx = self.build_valid(mode="publication")
        src = json.loads((fx.root / "docs" / "source.json").read_text())
        src["inputs"] = "working-tree"
        src["publishable"] = False
        write_json(fx.root / "docs" / "source.json", src)
        self.assertFinds(self.report(fx), "SOURCE_PUBLICATION_PROVENANCE", "working-tree")

    def test_invalid_build_mode_fails(self):
        fx = self.build_valid(mode="publication")
        src = json.loads((fx.root / "docs" / "source.json").read_text())
        src["build_mode"] = "staging"
        write_json(fx.root / "docs" / "source.json", src)
        self.assertFinds(self.report(fx), "SOURCE_BUILD_MODE_INVALID", "staging")

    def test_preview_can_never_satisfy_publication_check(self):
        fx = self.build_valid(mode="publication")
        src = json.loads((fx.root / "docs" / "source.json").read_text())
        src["build_mode"] = "preview"
        write_json(fx.root / "docs" / "source.json", src)
        report = self.report(fx)
        self.assertTrue(
            {"SOURCE_PREVIEW_REVISIONS_PRESENT", "BANNER_PREVIEW_LABEL_MISSING"}
            & set(self.codes(report)),
            self.codes(report),
        )


class TestSavedHashes(CheckerTestCase):
    def test_hashes_match_receipt_and_pinned_blobs(self):
        self.assertClean(self.report(self.build_valid()))

    def test_tokens_hash_mismatch_fails(self):
        fx = self.build_valid()
        src = json.loads((fx.root / "docs" / "source.json").read_text())
        src["tokens"]["sha256"] = "0" * 64
        write_json(fx.root / "docs" / "source.json", src)
        self.assertFinds(self.report(fx), "TOKEN_HASH_MISMATCH", "tokens.css")

    def test_fonts_hash_mismatch_fails(self):
        fx = self.build_valid()
        src = json.loads((fx.root / "docs" / "source.json").read_text())
        src["fonts"]["sha256"] = "0" * 64
        write_json(fx.root / "docs" / "source.json", src)
        self.assertFinds(self.report(fx), "FONT_HASH_MISMATCH", "fonts.css")

    def test_seed_not_verified_fails(self):
        fx = self.build_valid()
        src = json.loads((fx.root / "docs" / "source.json").read_text())
        src["tokens"]["seed_verified"] = False
        write_json(fx.root / "docs" / "source.json", src)
        self.assertFinds(self.report(fx), "SEED_NOT_VERIFIED", "seed_verified")


class TestLeakScan(CheckerTestCase):
    def test_valid_tree_has_no_internal_paths(self):
        self.assertClean(self.report(self.build_valid()))

    def test_internal_route_in_page_body_fails(self):
        for rel in INTERNAL_DIRS:
            with self.subTest(rel=rel):
                fx = Fixture(self.root).build()
                page = fx.root / "docs" / "index.html"
                write(
                    page,
                    page.read_text().replace(
                        "<main", f'<a href="{DOCS_BASE}{rel}/">x</a><main'
                    ),
                )
                self.assertFinds(self.report(fx), "LEAK_INTERNAL_ROUTE", rel)

    def test_artifacts_path_in_page_body_fails(self):
        fx = self.build_valid()
        page = fx.root / "docs" / "index.html"
        write(page, page.read_text().replace("<main", '<a href="/artifacts/sample">x</a><main'))
        self.assertFinds(self.report(fx), "LEAK_ARTIFACTS", ".artifacts")

    def test_exported_file_with_internal_docs_fails(self):
        fx = self.build_valid()
        write(fx.root / "docs" / "handoff" / "index.html", "<html>internal</html>")
        self.assertFinds(self.report(fx), "LEAK_EXPORTED_FILE", "handoff")

    def test_internal_href_target_fails_even_when_not_a_route(self):
        fx = self.build_valid()
        fx.pages["index"]["links"].append("/carbon-desktop/docs/owner-review/notes.md")
        fx.build()
        self.assertFinds(self.report(fx), "LEAK_INTERNAL_HREF", "owner-review")

    def test_internal_src_target_fails(self):
        fx = self.build_valid()
        fx.pages["index"]["srcs"].append(DOCS_BASE + "adr/0001.png")
        fx.build()
        self.assertFinds(self.report(fx), "LEAK_INTERNAL_SRC", "adr")

    def test_permitted_absolute_blob_link_to_internal_document_passes(self):
        fx = self.build_valid()
        fx.pages["index"]["links"].append(
            f"{REPO}/blob/{PIN}/docs/adr/0004-user-docs-site.md"
        )
        fx.build()
        self.assertClean(self.report(fx))

    def test_permitted_tree_link_to_internal_document_passes(self):
        fx = self.build_valid()
        fx.pages["index"]["links"].append(f"/tree/{PIN}/docs/handoff/notes.md")
        fx.build()
        self.assertClean(self.report(fx))

    def test_same_internal_path_as_site_route_still_fails(self):
        fx = self.build_valid()
        write(fx.root / "docs" / "adr" / "index.html", "<html>internal</html>")
        fx.pages["index"]["links"].append(f"{REPO}/blob/{PIN}/docs/adr/0004-user-docs-site.md")
        fx.build()
        self.assertFinds(self.report(fx), "LEAK_EXPORTED_FILE", "adr")

    def test_permitted_link_with_wrong_pin_is_not_whitelisted(self):
        fx = self.build_valid()
        fx.pages["index"]["links"].append(f"{REPO}/blob/{SHORT}/docs/adr/0004.md")
        fx.build()
        codes_ = self.codes(self.report(fx))
        self.assertIn("LEAK_INTERNAL_HREF", codes_)

    def test_scan_sources_are_independent(self):
        fx = self.build_valid()
        fx.pages["index"]["links"].append(f"{REPO}/blob/{PIN}/docs/adr/0004.md")
        fx.pages["index"]["links"].append(DOCS_BASE + "discovery/")
        write(fx.root / "docs" / "release-gates" / "index.html", "<html>internal</html>")
        fx.build()
        codes_ = set(self.codes(self.report(fx)))
        self.assertIn("LEAK_INTERNAL_HREF", codes_)
        self.assertIn("LEAK_EXPORTED_FILE", codes_)


class TestSecretScan(CheckerTestCase):
    def test_no_secret_pattern_in_valid_tree(self):
        self.assertClean(self.report(self.build_valid()))

    def test_each_secret_pattern_fails(self):
        for sample in SECRET_SAMPLES:
            with self.subTest(sample=sample[:24]):
                fx = Fixture(self.root).build()
                page = fx.root / "docs" / "index.html"
                write(page, page.read_text().replace("<main", f"<p>{sample}</p><main"))
                self.assertFinds(self.report(fx), "SECRET_PATTERN", sample[:8])

    def test_documented_example_is_allowlisted(self):
        fx = self.build_valid()
        page = fx.root / "docs" / "index.html"
        write(
            page,
            page.read_text().replace(
                "<main",
                "<p>Example: client_id=00000000-0000-0000-0000-000000000000 "
                "(placeholder)</p><main",
            ),
        )
        self.assertClean(self.report(fx))


class TestLifecyclePages(CheckerTestCase):
    def test_limited_page_has_status_note(self):
        fx = self.build_valid()
        fx.pages["instances/import-mrpack"]["lifecycle"] = "limited"
        fx.build()
        self.assertClean(self.report(fx))

    def test_in_development_page_passes_with_note(self):
        fx = self.build_valid()
        fx.add_page("play/launch-status", lifecycle="in-development")
        fx.build()
        self.assertClean(self.report(fx))

    def test_in_development_page_without_note_fails(self):
        fx = self.build_valid()
        fx.add_page("play/launch-status", lifecycle="in-development")
        fx.build()
        page = fx.root / "docs" / "play" / "launch-status" / "index.html"
        html = re.sub(r'<aside data-status="in-development">.*?</aside>', "", page.read_text())
        write(page, html)
        self.assertFinds(self.report(fx), "LIFECYCLE_NOTE_MISSING", "Not shipped")

    def test_in_development_page_cannot_claim_availability(self):
        fx = self.build_valid()
        fx.add_page("worlds/transfer", lifecycle="in-development")
        fx.build()
        page = fx.root / "docs" / "worlds" / "transfer" / "index.html"
        write(
            page,
            page.read_text().replace(
                "<main", "<p>You can copy and export worlds today.</p><main"
            ),
        )
        self.assertFinds(self.report(fx), "LIFECYCLE_AVAILABLE_CLAIM", "available")


class TestAssembleRoot(CheckerTestCase):
    def _assemble(self, **kw):
        fx = Fixture(self.root, **kw)
        fx.assemble = True
        return fx.build()

    def test_valid_assembled_artifact_passes(self):
        fx = self._assemble()
        self.assertClean(checker.check_tree(fx.root, mode="assemble"))
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            self.assertEqual(checker.main(["--assemble-root", str(fx.root)]), 0)

    def test_manifest_commit_equals_deployment_revision(self):
        fx = self._assemble(deployment=TIP)
        manifest = json.loads((fx.root / "manifest.json").read_text())
        src = json.loads((fx.root / "docs" / "source.json").read_text())
        self.assertEqual(manifest["commit"], src["deployment_revision"])
        self.assertNotEqual(manifest["commit"], src["revision"])
        self.assertClean(checker.check_tree(fx.root, mode="assemble"))

    def test_manifest_commit_mismatch_fails(self):
        fx = self._assemble()
        write_json(
            fx.root / "manifest.json",
            {
                "commit": SHORT,
                "screenshots": json.loads(
                    (fx.root / "manifest.json").read_text()
                )["screenshots"],
            },
        )
        self.assertFinds(
            checker.check_tree(fx.root, mode="assemble"),
            "ASSEMBLE_MANIFEST_COMMIT_MISMATCH",
            "deployment_revision",
        )

    def test_pin_only_lag_with_identical_trees_is_accepted(self):
        fx = self._assemble(revision=PIN, deployment=TIP)
        git = make_fake_git(diff_paths=[])
        report = checker.check_tree(fx.root, mode="assemble", git=git)
        self.assertClean(report)

    def test_pin_only_lag_with_divergent_trees_fails(self):
        fx = self._assemble(revision=PIN, deployment=TIP)
        git = make_fake_git(diff_paths=["docs-site/src/content/docs/index.mdx"])
        report = checker.check_tree(fx.root, mode="assemble", git=git)
        self.assertFinds(report, "ASSEMBLE_TREE_MISMATCH", "docs-site")

    def test_missing_png_fails(self):
        fx = self._assemble()
        (fx.root / "og-docs.png").unlink()
        self.assertFinds(
            checker.check_tree(fx.root, mode="assemble"),
            "ASSEMBLE_MISSING_FILE",
            "og-docs.png",
        )

    def test_renamed_png_fails(self):
        fx = self._assemble()
        (fx.root / "og-docs.png").rename(fx.root / "og-docs-renamed.png")
        report = checker.check_tree(fx.root, mode="assemble")
        self.assertIn("ASSEMBLE_MISSING_FILE", self.codes(report))
        self.assertIn("ASSEMBLE_UNEXPECTED_FILE", self.codes(report))

    def test_extra_file_at_root_fails(self):
        fx = self._assemble()
        write(fx.root / "surprise.txt", "x")
        self.assertFinds(
            checker.check_tree(fx.root, mode="assemble"),
            "ASSEMBLE_UNEXPECTED_FILE",
            "surprise.txt",
        )

    def test_oversized_png_fails(self):
        fx = self._assemble()
        (fx.root / "og-docs.png").write_bytes(png_bytes() + b"\x00" * 64)
        self.assertFinds(
            checker.check_tree(fx.root, mode="assemble"),
            "ASSEMBLE_OVERSIZED_FILE",
            "bytes",
        )

    def test_manifest_schema_change_fails(self):
        fx = self._assemble()
        manifest = json.loads((fx.root / "manifest.json").read_text())
        manifest["screenshots"][0]["width"] = 640
        write_json(fx.root / "manifest.json", manifest)
        self.assertFinds(
            checker.check_tree(fx.root, mode="assemble"),
            "ASSEMBLE_MANIFEST_SCHEMA",
            "width",
        )

    def test_root_has_no_index_html(self):
        fx = self._assemble()
        write(fx.root / "index.html", "<html>redirect</html>")
        self.assertFinds(
            checker.check_tree(fx.root, mode="assemble"),
            "ASSEMBLE_ROOT_INDEX_HTML",
            "index.html",
        )

    def test_docs_are_present_and_reachable(self):
        fx = self._assemble()
        self.assertTrue((fx.root / "docs" / "source.json").is_file())
        self.assertTrue((fx.root / "docs" / "version-index.json").is_file())
        self.assertTrue((fx.root / "docs" / "index.html").is_file())
        self.assertClean(checker.check_tree(fx.root, mode="assemble"))


class TestPinOnlyRange(CheckerTestCase):
    """A17: identical trees are not sufficient; the commit range must be pin-only."""

    @staticmethod
    def _range_git(*offending):
        bad = set(offending)

        class G:
            def rev_parse(self, ref):
                return PIN

            def is_ancestor(self, commit, ref="origin/main"):
                return True

            def diff_quiet(self, a, b, paths):
                return True

            def commits_between(self, a, b):
                return ["c" * 40, "d" * 40]

            def is_pin_only_commit(self, sha):
                return sha not in bad

        return G()

    def _assemble(self):
        fx = Fixture(self.root, revision=PIN, deployment=TIP)
        fx.assemble = True
        return fx.build()

    def test_all_pin_only_range_is_accepted(self):
        fx = self._assemble()
        self.assertClean(checker.check_tree(fx.root, mode="assemble", git=self._range_git()))

    def test_non_pin_only_intervening_commit_fails_despite_identical_trees(self):
        fx = self._assemble()
        report = checker.check_tree(
            fx.root, mode="assemble", git=self._range_git("d" * 40)
        )
        self.assertFinds(report, "ASSEMBLE_TREE_MISMATCH", "pin-only")


class TestPreviewHashMode(CheckerTestCase):
    """A14: preview hashes match the receipt/working tree; publication adds the pin."""

    def test_preview_hashes_match_served_assets(self):
        self.assertClean(self.report(self.build_valid(mode="preview")))

    def test_preview_tokens_hash_mismatch_stays_distinct(self):
        fx = self.build_valid(mode="preview")
        src = json.loads((fx.root / "docs" / "source.json").read_text())
        src["tokens"]["sha256"] = "0" * 64
        write_json(fx.root / "docs" / "source.json", src)
        report = self.report(fx)
        self.assertFinds(report, "TOKEN_HASH_MISMATCH", "tokens.css")
        self.assertNotIn("FONT_HASH_MISMATCH", self.codes(report))


class TestCliModes(CheckerTestCase):
    def test_default_cli_passes_on_built_site(self):
        fx = self.build_valid()
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            self.assertEqual(checker.main([str(fx.root)]), 0)

    def test_dist_cli_passes_on_exported_directory(self):
        fx = self.build_valid()
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            self.assertEqual(checker.main(["--dist", str(fx.root / "docs")]), 0)

    def test_dist_cli_fails_on_broken_export(self):
        fx = self.build_valid()
        (fx.root / "docs" / "404.html").unlink()
        with redirect_stdout(io.StringIO()) as out, redirect_stderr(io.StringIO()):
            rc = checker.main(["--dist", str(fx.root / "docs")])
        self.assertEqual(rc, 1)
        self.assertIn("404", out.getvalue())

    def test_assemble_cli_fails_with_stated_reason(self):
        fx = Fixture(self.root)
        fx.assemble = True
        fx.build()
        write(fx.root / "unexpected.bin", b"x")
        with redirect_stdout(io.StringIO()) as out, redirect_stderr(io.StringIO()):
            rc = checker.main(["--assemble-root", str(fx.root)])
        self.assertEqual(rc, 1)
        self.assertIn("unexpected.bin", out.getvalue())

    def test_self_test_flag_runs_unittest_suite(self):
        with redirect_stdout(io.StringIO()) as out:
            rc = checker.main(["--self-test"])
        self.assertEqual(rc, 0)
        self.assertIn("OK", out.getvalue())

    def test_usage_error_returns_two(self):
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            self.assertEqual(checker.main(["--no-such-flag"]), 2)


class TestDiffGateIsolatedRepo(unittest.TestCase):
    """A04: uncommitted edits cannot leak; a committed post-pin change fails the gate.

    The test runs in a throwaway repository so the compared ref can move without
    touching this checkout.
    """

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = Path(self.tmp.name) / "repo"
        self.repo.mkdir()
        self._git("init", "-q")
        self._git("config", "user.email", "fixture@example.invalid")
        self._git("config", "user.name", "Fixture")
        self._git("config", "core.autocrlf", "false")
        self._write("docs/site-source.json", '{\n  "schema_version": 1\n}\n')
        self._write(
            "docs-site/src/content/docs/index.mdx",
            "---\ntitle: Home\n---\n\nCommitted baseline.\n",
        )
        self._git("add", "-A")
        self._git("commit", "-q", "-m", "baseline")
        self.pin = self._git("rev-parse", "HEAD").strip()

    def _git(self, *args):
        return subprocess.run(
            ["git", *args],
            cwd=str(self.repo),
            capture_output=True,
            text=True,
            check=True,
        ).stdout

    def _write(self, rel, text):
        path = self.repo / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8", newline="\n")

    def test_uncommitted_edit_does_not_move_the_diff_gate_or_the_export(self):
        self._write(
            "docs-site/src/content/docs/index.mdx",
            "---\ntitle: Home\n---\n\nUncommitted working edit.\n",
        )
        git = build_site.GitRunner(self.repo)
        self.assertClean = self.assertTrue  # keep the assertion intent obvious
        report = checker.check_pin_gate(self.pin, git=git, compared_ref="HEAD")
        self.assertEqual(report.errors, [])
        with tempfile.TemporaryDirectory() as export_dir:
            exported = build_site.export_tree(
                self.pin, Path(export_dir) / "tree", git=git, paths=("docs-site",)
            )
            text = (
                exported / "docs-site" / "src" / "content" / "docs" / "index.mdx"
            ).read_text()
        self.assertIn("Committed baseline.", text)
        self.assertNotIn("Uncommitted working edit.", text)

    def test_committed_post_pin_change_fails_the_diff_gate(self):
        self._write(
            "docs-site/src/content/docs/index.mdx",
            "---\ntitle: Home\n---\n\nCommitted post-pin edit.\n",
        )
        self._git("add", "-A")
        self._git("commit", "-q", "-m", "post-pin published-input change")
        git = build_site.GitRunner(self.repo)
        report = checker.check_pin_gate(self.pin, git=git, compared_ref="HEAD")
        self.assertTrue(any(f.code == "REPIN_REQUIRED" for f in report.errors), report.errors)
        self.assertTrue(any("re-pin" in f.message for f in report.errors), report.errors)


if __name__ == "__main__":
    raise SystemExit(main())
