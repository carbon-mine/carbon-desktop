"""Validate the documentation source contract and build the user documentation site.

The rule set for ``docs/site-source.json`` lives here once. ``scripts/check_site.py``
(slice S5) imports :func:`load_and_validate_source` from this module instead of
re-implementing it, so a divergence between the two entry points cannot happen.

Slice S2 owns:

* contract loading and fail-closed validation, ``--check-source``, ``--print-tip``
  and ``--print-origin-tip``;
* a working-tree build (``--preview`` and ``--local``) that generates the metadata
  the site imports and runs the Astro build;
* the pinned build (no mode flag): ``git archive <pin>`` export, seed gate,
  generated metadata, Astro build, sitemap and the ``source.json`` receipt.

``--check-preview-source`` validates the same contract but deliberately does not
probe the pinned object. A clean pull-request clone usually contains only the
branch commit and its base, so the reviewed pin may not be fetched yet; an
unpublished preview makes no pin claim and records working-tree provenance
instead. ``--check-source`` and the pinned publication build keep the strict
pin-presence, reachability and published-tree checks.

Slice S4 adds:

* the per-palette design-token maps that ``reference/design-tokens.mdx`` renders
  (the flat list keeps the first occurrence of a role, so the dark overrides need
  their own map);
* the fail-closed check that the committed 1200x630 social card reached the built
  output before the metadata URL can point at it.

``--check-source`` is read-only: no writes, no ``git archive``, no npm, no network,
and no environment read for the pin. The only git calls are local object lookups
that prove the pin exists and that every ``sources.*`` path exists at it.

``--local`` is a slice-S2 affordance, recorded as an addition to the S4 specification:
a commit cannot contain its own hash, so the S2 pin cannot contain the S2 banner and
generated wiring. ``--local`` builds the working tree, labels it with the contract pin
for local verification, and writes a receipt that is explicitly not publishable.
The pinned build (S4) stays the only publishable path.

Stdlib only. No Cargo, no rustc, no linker, and no Rust source is read or written.
"""

from __future__ import annotations

import hashlib
import io
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zlib
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path, PurePosixPath
from typing import Any, Callable, Iterable, Sequence

REPO_ROOT = Path(__file__).resolve().parent.parent
CONTRACT_REPO_PATH = "docs/site-source.json"
PUBLICATION_TOOLCHAIN = frozenset({
    ".github/workflows/docs-site.yml",
    "scripts/assemble_pages.py",
    "scripts/build_site.py",
    "scripts/check_site.py",
    "scripts/generate_social_cards.py",
    "scripts/verify_published_site.py",
})
DEFAULT_BUILD_ROOT = REPO_ROOT / ".site-build"
DEFAULT_ASSEMBLE_ROOT = DEFAULT_BUILD_ROOT / "pages"

REPOSITORY = "https://github.com/carbon-mine/carbon-desktop"
SITE_ORIGIN = "https://carbon-mine.github.io"
BASE_PATH = "/carbon-desktop/"
DOCS_BASE_PATH = "/carbon-desktop/docs/"
CHANNEL_NAME = "current"
CHANNEL_DISPLAY = "Current"
CHANNEL_ROUTE = "/docs/"
SCHEMA_VERSION = 1

SOURCES = {
    "shell": "docs-site",
    "content": "docs-site/src/content/docs",
    "design_tokens": "design-system/inherited/tokens.css",
    "design_fonts": "design-system/fonts.css",
    "design_verifier": "design-system/verify_seed.py",
}

COMMIT_RE = re.compile(r"^[0-9a-f]{40}$")
EPOCH_LASTMOD = "1970-01-01T00:00:00Z"
CHANNEL_KEYS = ("name", "display", "commit", "route")
SITE_KEYS = ("origin", "base_path", "docs_base_path")
TOP_LEVEL_KEYS = ("schema_version", "repository", "channel", "channels", "site", "sources")
LIFECYCLES = ("shipped", "limited", "in-development")
PIN_ENV_NAMES = ("DOCS_SITE_SMOKE_COMMIT", "CARBON_DOCS_COMMIT")

# The committed 1200x630 social card. Both build modes fail closed when it is
# absent or is not the reviewed size, so a metadata URL can never 404 or point
# at the wrong crop.
SOCIAL_CARD_REPO_PATH = "docs-site/public/social/og-docs.png"
SOCIAL_CARD_SITE_PATH = "social/og-docs.png"
SOCIAL_CARD_SIZE = (1200, 630)
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"

CONTRACT_PREFIX = "site-source.json: "


# ---------------------------------------------------------------------------
# Errors
# ---------------------------------------------------------------------------
class BuildError(Exception):
    """Base class for a fail-closed finding. ``.code`` is stable, ``.message`` is text."""

    default_code = "BUILD_ERROR"

    def __init__(self, message: str, *, code: str | None = None) -> None:
        super().__init__(message)
        self.message = message
        self.code = code or self.default_code


class ContractError(BuildError):
    """A contract rejection. ``.message`` is the exact blueprint string."""

    default_code = "CONTRACT_ERROR"


class UsageError(Exception):
    """CLI misuse (exit code 2)."""


# ---------------------------------------------------------------------------
# Contract
# ---------------------------------------------------------------------------
@dataclass(frozen=True)
class Contract:
    path: Path
    repo_path: str
    sha256: str
    schema_version: int
    repository: str
    channel: dict
    site: dict
    sources: dict


def _render(value: Any) -> str:
    if isinstance(value, str):
        return repr(value)
    if isinstance(value, bool):
        return "true" if value else "false"
    if value is None:
        return "null"
    return str(value)


def _json_type(value: Any) -> str:
    if isinstance(value, bool):
        return "boolean"
    if isinstance(value, list):
        return "array"
    if isinstance(value, str):
        return "string"
    if isinstance(value, (int, float)):
        return "number"
    if value is None:
        return "null"
    return "object"


def _fail(code: str, message: str) -> ContractError:
    return ContractError(CONTRACT_PREFIX + message, code=code)


def _require(mapping: dict, key: str, prefix: str = "") -> Any:
    if key not in mapping:
        raise _fail("CONTRACT_MISSING_KEY", f"missing key: {prefix}{key}")
    return mapping[key]


def load_and_validate_source(
    path: Any,
    *,
    git: Any = None,
    pin_tree: Any = None,
    require_pin: bool = True,
) -> Contract:
    """Load and validate the contract. Raises :class:`ContractError` on the first rejection.

    ``git`` is a :class:`GitRunner` (or a test double) used only for the read-only
    pin-presence and source-existence probes. ``pin_tree`` is an optional directory
    standing in for the pinned tree; when given, existence is probed on disk.

    ``require_pin=False`` is the explicit preview-only mode: the contract shape is
    still validated, but the pinned object is not looked up or probed. Callers
    must label the result as an unpublished preview; publication and local builds
    keep ``require_pin=True``.
    """
    path = Path(path)
    try:
        raw = path.read_bytes()
    except OSError as exc:
        raise _fail("CONTRACT_UNREADABLE", f"unreadable contract: {exc.strerror or exc}")
    digest = hashlib.sha256(raw).hexdigest()

    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise _fail("CONTRACT_INVALID_JSON", f"invalid JSON: {exc}")
    try:
        data = json.loads(text)
    except json.JSONDecodeError as exc:
        raise _fail(
            "CONTRACT_INVALID_JSON",
            f"invalid JSON: {exc.msg} at line {exc.lineno} column {exc.colno}",
        )

    if not isinstance(data, dict):
        raise _fail(
            "CONTRACT_TOP_LEVEL_TYPE",
            f"top level must be a JSON object (got {_json_type(data)})",
        )

    version = _require(data, "schema_version")
    if not (isinstance(version, int) and not isinstance(version, bool) and version == SCHEMA_VERSION):
        raise _fail("CONTRACT_SCHEMA_VERSION", f"schema_version must be 1 (got {_render(version)})")

    repository = _require(data, "repository")
    if repository != REPOSITORY:
        raise _fail(
            "CONTRACT_REPOSITORY_MISMATCH",
            f"repository must be '{REPOSITORY}' (got {_render(repository)})",
        )

    site = _require(data, "site")
    if not isinstance(site, dict):
        raise _fail("CONTRACT_TOP_LEVEL_TYPE", f"site must be a JSON object (got {_json_type(site)})")
    site_checks = (
        ("origin", SITE_ORIGIN, "CONTRACT_ORIGIN_MISMATCH"),
        ("base_path", BASE_PATH, "CONTRACT_BASE_PATH"),
        ("docs_base_path", DOCS_BASE_PATH, "CONTRACT_DOCS_BASE_PATH"),
    )
    for key, expected, code in site_checks:
        value = _require(site, key, "site.")
        if value != expected:
            raise _fail(code, f"site.{key} must be '{expected}' (got {_render(value)})")
    extra = sorted(set(site) - set(SITE_KEYS))
    if extra:
        raise _fail("CONTRACT_UNKNOWN_KEY", f"unknown key in site: '{extra[0]}'")

    sources = _require(data, "sources")
    if not isinstance(sources, dict):
        raise _fail("CONTRACT_TOP_LEVEL_TYPE", f"sources must be a JSON object (got {_json_type(sources)})")
    for key, expected in SOURCES.items():
        value = _require(sources, key, "sources.")
        if value != expected:
            raise _fail(
                "CONTRACT_SOURCE_PATH_VALUE",
                f"sources.{key} must be '{expected}' (got {_render(value)})",
            )
    extra = sorted(set(sources) - set(SOURCES))
    if extra:
        raise _fail("CONTRACT_UNKNOWN_KEY", f"unknown key in sources: '{extra[0]}'")

    channel = _require(data, "channel")
    if not isinstance(channel, dict):
        raise _fail(
            "CONTRACT_TOP_LEVEL_TYPE",
            f"channel must be a JSON object (got {_json_type(channel)})",
        )

    # A second channel is rejected even when it is named stable or nightly.
    count = 1
    channels = data.get("channels")
    if isinstance(channels, list):
        count += len(channels)
    elif channels is not None:
        count += 1
    if count != 1:
        raise _fail("CONTRACT_CHANNEL_COUNT", f"only one channel is permitted; found {count}")

    name = _require(channel, "name", "channel.")
    if name != CHANNEL_NAME:
        raise _fail("CONTRACT_CHANNEL_NAME", f"channel.name must be 'current' (got {_render(name)})")
    display = _require(channel, "display", "channel.")
    if display != CHANNEL_DISPLAY:
        raise _fail("CONTRACT_DISPLAY", f"channel.display must be 'Current' (got {_render(display)})")
    commit = _require(channel, "commit", "channel.")
    if not isinstance(commit, str) or not COMMIT_RE.match(commit):
        raise _fail(
            "CONTRACT_COMMIT_FORMAT",
            f"channel.commit must be 40 lowercase hex characters (got {_render(commit)})",
        )
    route = _require(channel, "route", "channel.")
    if route != CHANNEL_ROUTE:
        raise _fail("CONTRACT_ROUTE", f"channel.route must be '/docs/' (got {_render(route)})")
    extra = sorted(set(channel) - set(CHANNEL_KEYS))
    if extra:
        raise _fail("CONTRACT_CHANNEL_EXTRA_KEY", f"unknown key in channel: '{extra[0]}'")

    extra = sorted(set(data) - set(TOP_LEVEL_KEYS))
    if extra:
        raise _fail("CONTRACT_UNKNOWN_KEY", f"unknown key: '{extra[0]}'")

    # Only the two probes below touch git; both are read-only local object lookups.
    # A preview-only contract check skips them deliberately: no pin is claimed.
    if not require_pin:
        pass
    elif pin_tree is not None:
        root = Path(pin_tree)
        for source_path in SOURCES.values():
            if not (root / source_path).exists():
                raise _fail(
                    "CONTRACT_SOURCE_PATH_MISSING",
                    f"source path '{source_path}' does not exist at pin {commit}",
                )
    elif git is not None:
        if git.rev_parse(f"{commit}^{{commit}}") is None:
            raise _fail(
                "CONTRACT_PIN_NOT_LOCAL",
                f"pinned commit {commit} is not present in this checkout",
            )
        for source_path in SOURCES.values():
            if not git.ls_tree(commit, source_path):
                raise _fail(
                    "CONTRACT_SOURCE_PATH_MISSING",
                    f"source path '{source_path}' does not exist at pin {commit}",
                )

    return Contract(
        path=path,
        repo_path=CONTRACT_REPO_PATH,
        sha256=digest,
        schema_version=SCHEMA_VERSION,
        repository=REPOSITORY,
        channel={key: channel[key] for key in CHANNEL_KEYS},
        site={key: site[key] for key in SITE_KEYS},
        sources=dict(SOURCES),
    )


# ---------------------------------------------------------------------------
# Git surface
# ---------------------------------------------------------------------------
class GitRunner:
    """Read-only git plumbing. Every method returns data; none writes."""

    def __init__(self, repo_root: Any = REPO_ROOT) -> None:
        self.repo_root = Path(repo_root)

    def _run(self, args: Sequence[str], *, binary: bool = False) -> subprocess.CompletedProcess:
        return subprocess.run(
            ["git", *args],
            cwd=str(self.repo_root),
            capture_output=True,
            text=not binary,
            encoding=None if binary else "utf-8",
            errors=None if binary else "replace",
        )

    def rev_parse(self, ref: str) -> str | None:
        proc = self._run(["rev-parse", "--verify", "--quiet", ref])
        if proc.returncode != 0:
            return None
        value = (proc.stdout or "").strip()
        return value or None

    def content_tip(self, path: str = "docs-site/", ref: str = "origin/main") -> str | None:
        proc = self._run(["rev-list", "-n", "1", ref, "--", path])
        if proc.returncode != 0:
            return None
        value = (proc.stdout or "").strip()
        return value or None

    def is_ancestor(self, commit: str, ref: str = "origin/main") -> bool:
        return self._run(["merge-base", "--is-ancestor", commit, ref]).returncode == 0

    def diff_quiet(self, a: str, b: str, paths: Sequence[str]) -> bool:
        return self._run(["diff", "--quiet", a, b, "--", *paths]).returncode == 0

    def ls_tree(self, commit: str, path: str) -> bool:
        return self._run(["cat-file", "-e", f"{commit}:{path}"]).returncode == 0

    def paths_at(self, commit: str, prefixes: Sequence[str]) -> list[str]:
        proc = self._run(["ls-tree", "-r", "--name-only", commit, "--", *prefixes])
        if proc.returncode != 0:
            return []
        return [line for line in (proc.stdout or "").splitlines() if line]

    def export_ignored(self, commit: str, paths: Sequence[str]) -> set[str]:
        proc = self._run(["check-attr", "export-ignore", "--", *paths])
        if proc.returncode != 0:
            return set()
        ignored = set()
        for line in (proc.stdout or "").splitlines():
            parts = line.rsplit(": ", 2)
            if len(parts) != 3:
                continue
            path, _attribute, value = parts
            if value.strip() == "set":
                ignored.add(path)
        return ignored

    def archive(self, commit: str, paths: Sequence[str], dest: Any) -> Path:
        dest = Path(dest)
        dest.mkdir(parents=True, exist_ok=True)
        proc = self._run(["archive", "--format=tar", commit, "--", *paths], binary=True)
        if proc.returncode != 0:
            detail = (proc.stderr or b"").decode("utf-8", "replace").strip()
            raise BuildError(
                f"build_site.py: EXPORT_NOT_FROM_ARCHIVE: git archive failed for {commit}: {detail}",
                code="EXPORT_NOT_FROM_ARCHIVE",
            )
        _extract_tar(proc.stdout or b"", dest)
        return dest

    def commit_timestamp(self, commit: str) -> str:
        proc = self._run(["show", "-s", "--format=%ct", commit])
        try:
            stamp = int((proc.stdout or "").strip())
        except ValueError:
            return EPOCH_LASTMOD
        return datetime.fromtimestamp(stamp, tz=timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")

    def commits_between(self, a: str, b: str) -> list[str] | None:
        proc = self._run(["rev-list", f"{a}..{b}"])
        if proc.returncode != 0:
            return None
        return [line for line in (proc.stdout or "").splitlines() if line]

    def commit_paths(self, sha: str) -> list[str] | None:
        proc = self._run(["diff", "--name-only", "--no-renames", f"{sha}^", sha])
        if proc.returncode != 0:
            return None
        return [line for line in (proc.stdout or "").splitlines() if line]

    def show(self, ref: str, path: str) -> str | None:
        proc = self._run(["show", f"{ref}:{path}"])
        if proc.returncode != 0:
            return None
        return proc.stdout


def is_pin_only_commit(git: Any, sha: str, paths: Sequence[str]) -> bool:
    """True when ``sha`` changes only ``channel.commit`` in ``docs/site-source.json``.

    A merge commit is judged by its net diff from the first parent. A pin-only
    commit cannot name itself: the value must differ from the parent's.
    """
    if list(paths) != [CONTRACT_REPO_PATH]:
        return False
    before_text = git.show(f"{sha}^", CONTRACT_REPO_PATH)
    after_text = git.show(sha, CONTRACT_REPO_PATH)
    if before_text is None or after_text is None:
        return False
    try:
        before = json.loads(before_text)
        after = json.loads(after_text)
    except json.JSONDecodeError:
        return False
    if not isinstance(before, dict) or not isinstance(after, dict):
        return False
    before_channel = before.get("channel")
    after_channel = after.get("channel")
    if not isinstance(before_channel, dict) or not isinstance(after_channel, dict):
        return False
    target = after_channel.get("commit")
    if not isinstance(target, str) or not COMMIT_RE.fullmatch(target):
        return False
    if not git.is_ancestor(target, f"{sha}^"):
        return False
    if before_channel.get("commit") == target:
        return False

    def strip(payload: dict) -> dict:
        clone = json.loads(json.dumps(payload))
        if isinstance(clone.get("channel"), dict):
            clone["channel"].pop("commit", None)
        return clone

    return strip(before) == strip(after)


def publication_range_error(git: Any, pin: str, capture: str) -> str | None:
    """Validate pinned source trees and the tools executed from the capture."""
    if not git.diff_quiet(pin, capture, ("docs-site", "design-system")):
        return f"published trees differ (docs-site/design-system) between {pin} and {capture}"
    commits = git.commits_between(pin, capture)
    if commits is None:
        return f"could not inspect commits between {pin} and {capture}"
    for sha in commits:
        paths = git.commit_paths(sha)
        if paths is None:
            return f"could not inspect changed paths for {sha}"
        tools = PUBLICATION_TOOLCHAIN.intersection(paths)
        if tools:
            return f"commit {sha} changed publication tool {min(tools)}"
        if CONTRACT_REPO_PATH in paths and not is_pin_only_commit(git, sha, paths):
            return f"contract change in {sha} is not pin-only"
    return None


# ---------------------------------------------------------------------------
# Generated metadata
# ---------------------------------------------------------------------------
@dataclass(frozen=True)
class ContentPage:
    slug: str
    path: Path
    lifecycle: str
    noindex: bool


def _write_json(path: Path, data: Any) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(data, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
        newline="\n",
    )
    return path


def make_version_index(contract: Contract, *, slugs: Iterable[str], build_mode: str = "publication") -> dict:
    """The banner's only input. Never carries an environment- or CLI-supplied pin."""
    channel = dict(contract.channel)
    ordered_slugs = sorted(slugs)
    return {
        "schema_version": contract.schema_version,
        "repository": contract.repository,
        "generated_from": {"path": contract.repo_path, "sha256": contract.sha256},
        "build_mode": build_mode,
        "channels": {channel["name"]: channel},
        "versions": [
            {
                "channel": channel["name"],
                "display": channel["display"],
                "commit": channel["commit"],
                "route": channel["route"],
                "default": True,
                "slugs": ordered_slugs,
            }
        ],
    }


def _parse_declarations(css: str) -> list[dict]:
    """Every ``--name: value;`` declaration, in file order, with its selector."""
    text = re.sub(r"/\*.*?\*/", "", css, flags=re.S)
    declarations: list[dict] = []
    selector_parts: list[str] = []
    selector = ""
    declaration: list[str] = []
    depth = 0

    def record(chunk: str) -> None:
        match = re.match(r"^(--[A-Za-z0-9_-]+)\s*:\s*(.*)$", chunk.strip(), re.S)
        if not match:
            return
        declarations.append(
            {"name": match.group(1), "value": match.group(2).strip(), "selector": selector}
        )

    for char in text:
        if char == "{":
            if depth == 0:
                selector = re.sub(r"\s+", " ", "".join(selector_parts)).strip()
                selector_parts = []
            depth += 1
            declaration = []
        elif char == "}":
            depth = max(0, depth - 1)
            declaration = []
        elif char == ";":
            if depth > 0:
                record("".join(declaration))
            declaration = []
        elif depth == 0:
            selector_parts.append(char)
        else:
            declaration.append(char)
    return declarations


def parse_design_tokens(css: str) -> list[dict]:
    """Parse ``--name: value;`` declarations from the seeded stylesheet.

    First occurrence wins, later duplicates are dropped, output is sorted by name.
    Deliberately narrow: no third-party CSS parser.
    """
    tokens: dict[str, dict] = {}
    for item in _parse_declarations(css):
        tokens.setdefault(item["name"], item)
    return [tokens[name] for name in sorted(tokens)]


def _theme_of(selector: str) -> str | None:
    """Map a block selector to a palette name; theme-independent blocks map to None."""
    if "data-carbon-theme='dark'" in selector or selector.startswith(".dark"):
        return "dark"
    if "data-carbon-theme='light'" in selector or selector.startswith(":root,"):
        return "light"
    return None


def parse_theme_tokens(css: str) -> dict[str, dict[str, str]]:
    """Per-palette ``name -> value`` maps, so overrides survive the flat dedupe.

    The flat ``tokens`` list keeps the first occurrence of a role; that drops the
    dark overrides of shared roles. The page needs both palettes, so this records
    each theme block separately. Values are sorted by name for byte stability.
    """
    themes: dict[str, dict[str, str]] = {"light": {}, "dark": {}}
    for item in _parse_declarations(css):
        theme = _theme_of(item["selector"])
        if theme is not None:
            themes[theme].setdefault(item["name"], item["value"])
    return {theme: {name: values[name] for name in sorted(values)} for theme, values in themes.items()}


def make_design_tokens(tokens_css: str, *, source_path: str, sha256: str, panel_commit: str) -> dict:
    tokens = parse_design_tokens(tokens_css)
    return {
        "schema": "carbon-desktop-docs-design-tokens/v1",
        "source": {"path": source_path, "sha256": sha256, "panel_commit": panel_commit},
        "count": len(tokens),
        "themes": parse_theme_tokens(tokens_css),
        "tokens": tokens,
    }


def make_source(
    contract: Contract,
    *,
    mode: str,
    deployment_sha: str | None = None,
    tokens_sha256: str | None = None,
    fonts_sha256: str | None = None,
    verified_files: int | None = None,
    panel_commit: str | None = None,
    screenshots: dict | None = None,
) -> dict:
    """Build the ``source.json`` receipt. A preview makes no pin claim."""
    channel = contract.channel
    receipt: dict = {
        "schema": "carbon-desktop-docs-source/v1",
        "channel": {"name": channel["name"], "display": channel["display"], "route": channel["route"]},
        "route": channel["route"],
        "build_mode": mode,
        "tokens": {
            "sha256": tokens_sha256,
            "seed_verified": True,
            "source_path": SOURCES["design_tokens"],
        },
        "fonts": {
            "sha256": fonts_sha256,
            "seed_verified": True,
            "source_path": SOURCES["design_fonts"],
        },
        "seed": {
            "panel_commit": panel_commit,
            "verifier": SOURCES["design_verifier"],
            "verified_files": verified_files,
        },
    }
    if mode != "preview":
        receipt["revision"] = channel["commit"]
        receipt["pinned_url"] = f"{contract.repository}/commit/{channel['commit']}"
    if mode in ("preview", "local"):
        # Both working-tree modes are explicit about their provenance. A preview
        # additionally makes no revision claim, so a publication checker can
        # never mistake it for a pinned build.
        receipt["inputs"] = "working-tree"
        receipt["publishable"] = False
    if deployment_sha and mode == "publication":
        receipt["deployment_revision"] = deployment_sha
    if screenshots:
        receipt["screenshots"] = screenshots
    return receipt


def make_banner_context(contract: Contract, *, mode: str, revision: str | None = None) -> dict:
    commit = revision or contract.channel["commit"]
    if mode == "preview":
        return {
            "build_mode": "preview",
            "channel_label": contract.channel["display"],
            "preview_label": "Unpublished preview",
        }
    return {
        "build_mode": mode,
        "channel_label": contract.channel["display"],
        "pin_short": commit[:7],
        "pin_href": f"{contract.repository}/commit/{commit}",
    }


def _xml_escape(value: str) -> str:
    return (
        value.replace("&", "&amp;")
        .replace("<", "&lt;")
        .replace(">", "&gt;")
        .replace('"', "&quot;")
    )


def build_sitemap(
    pages: Sequence[ContentPage],
    *,
    site_origin: str,
    docs_base_path: str,
    lastmod: str,
) -> str:
    """Return the one published sitemap with absolute canonical URLs.

    The sitemap protocol requires absolute ``<loc>`` values, and the docs base is
    the canonical scope. ``noindex`` pages are excluded: they are deliberately
    unshipped and must not be advertised to crawlers.
    """

    origin = site_origin.rstrip("/")
    base = "/" + docs_base_path.strip("/") + "/"
    locs = set()
    for page in pages:
        if page.noindex:
            continue
        loc = f"{origin}{base}" if page.slug == "index" else f"{origin}{base}{page.slug}/"
        locs.add(loc)
    lines = [
        '<?xml version="1.0" encoding="UTF-8"?>',
        '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">',
    ]
    for loc in sorted(locs):
        lines.append(f"  <url><loc>{_xml_escape(loc)}</loc><lastmod>{lastmod}</lastmod></url>")
    lines.append("</urlset>")
    return "\n".join(lines) + "\n"


# ---------------------------------------------------------------------------
# Content frontmatter
# ---------------------------------------------------------------------------
FRONTMATTER_RE = re.compile(r"\A---\r?\n(.*?)\r?\n---\r?\n", re.S)


def _parse_frontmatter_scalars(block: str) -> dict[str, str]:
    fields: dict[str, str] = {}
    for line in block.splitlines():
        if not line or line[0] in " \t-#":
            continue
        key, sep, value = line.partition(":")
        if not sep:
            continue
        value = value.strip()
        if len(value) >= 2 and value[0] == value[-1] and value[0] in "'\"":
            value = value[1:-1]
        fields[key.strip()] = value
    return fields


def _page_error(slug: str, detail: str) -> BuildError:
    return BuildError(
        f"build_site.py: PAGE_FRONTMATTER_INVALID: {slug}: {detail}",
        code="PAGE_FRONTMATTER_INVALID",
    )


def scan_content_pages(content_dir: Any) -> list[ContentPage]:
    content_dir = Path(content_dir)
    if not content_dir.is_dir():
        raise _page_error(content_dir.name or "docs", "content directory is missing")
    pages: list[ContentPage] = []
    for path in sorted(content_dir.rglob("*")):
        if not path.is_file() or path.suffix not in (".md", ".mdx"):
            continue
        relative = path.relative_to(content_dir)
        if any(part.startswith("_") for part in relative.parts):
            continue
        slug = relative.with_suffix("").as_posix()
        match = FRONTMATTER_RE.match(path.read_text(encoding="utf-8"))
        if match is None:
            raise _page_error(slug, "missing frontmatter block")
        block = match.group(1)
        fields = _parse_frontmatter_scalars(block)
        for key in ("title", "description", "lifecycle"):
            if not fields.get(key):
                raise _page_error(slug, f"missing required frontmatter field '{key}'")
        lifecycle = fields["lifecycle"]
        if lifecycle not in LIFECYCLES:
            raise _page_error(
                slug,
                f"lifecycle must be one of {', '.join(LIFECYCLES)} (got '{lifecycle}')",
            )
        noindex = bool(re.search(r"^\s*pagefind:\s*false\s*$", block, re.M)) or (
            bool(re.search(r"^\s*name:\s*robots\s*$", block, re.M))
            and bool(re.search(r"^\s*content:\s*noindex\s*$", block, re.M))
        )
        pages.append(ContentPage(slug=slug, path=path, lifecycle=lifecycle, noindex=noindex))
    if not pages:
        raise _page_error(content_dir.name or "docs", "no content pages found")
    return pages


# ---------------------------------------------------------------------------
# Export, seed gate, npm
# ---------------------------------------------------------------------------
def _extract_tar(data: bytes, dest: Path) -> None:
    """Extract a git archive stream, refusing anything that could escape ``dest``."""
    dest = Path(dest)
    root = dest.resolve()
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as tar:
        for member in tar:
            if not member.isdir() and not member.isfile():
                raise BuildError(
                    f"build_site.py: EXPORT_NOT_FROM_ARCHIVE: archive member '{member.name}' is not a regular file or directory",
                    code="EXPORT_NOT_FROM_ARCHIVE",
                )
            name = member.name
            pure = PurePosixPath(name)
            parts = pure.parts
            if pure.is_absolute() or "\\" in name or not parts or any(part == ".." for part in parts):
                raise BuildError(
                    f"build_site.py: EXPORT_NOT_FROM_ARCHIVE: archive member '{name}' is not a safe relative path",
                    code="EXPORT_NOT_FROM_ARCHIVE",
                )
            if len(parts[0]) >= 2 and parts[0][1] == ":":
                raise BuildError(
                    f"build_site.py: EXPORT_NOT_FROM_ARCHIVE: archive member '{name}' names a drive",
                    code="EXPORT_NOT_FROM_ARCHIVE",
                )
            target = dest.joinpath(*parts)
            resolved = target.resolve()
            if resolved != root and root not in resolved.parents:
                raise BuildError(
                    f"build_site.py: EXPORT_NOT_FROM_ARCHIVE: archive member '{name}' escapes the export root",
                    code="EXPORT_NOT_FROM_ARCHIVE",
                )
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                payload = tar.extractfile(member)
                if payload is None:
                    raise BuildError(
                        f"build_site.py: EXPORT_NOT_FROM_ARCHIVE: archive member '{name}' has no content",
                        code="EXPORT_NOT_FROM_ARCHIVE",
                    )
                target.write_bytes(payload.read())


def export_tree(pin: str, dest: Any, *, git: Any = None, paths: Sequence[str] = ("docs-site", "design-system")) -> Path:
    """Materialise the pinned tree and prove it came from the pin, not the working tree."""
    git = git or GitRunner()
    dest = Path(dest)
    git.archive(pin, paths, dest)

    exported = {
        path.relative_to(dest).as_posix()
        for path in dest.rglob("*")
        if path.is_file()
    }
    at_pin = set(git.paths_at(pin, paths))
    ignored = set(git.export_ignored(pin, sorted(at_pin)))

    leaked = sorted(exported - at_pin)
    if leaked:
        raise BuildError(
            "build_site.py: EXPORT_NOT_FROM_ARCHIVE: exported tree does not match the pin "
            f"{pin}: working-tree-only paths {', '.join(leaked[:5])}",
            code="EXPORT_NOT_FROM_ARCHIVE",
        )
    missing = sorted((at_pin - ignored) - exported)
    if missing:
        raise BuildError(
            "build_site.py: EXPORT_NOT_FROM_ARCHIVE: exported tree does not match the pin "
            f"{pin}: missing pinned paths {', '.join(missing[:5])}",
            code="EXPORT_NOT_FROM_ARCHIVE",
        )
    return dest


def _run_verifier(tree: Path) -> tuple[int, str, str]:
    script = Path(tree) / "design-system" / "verify_seed.py"
    proc = subprocess.run(
        [sys.executable, str(script)],
        cwd=str(tree),
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    return proc.returncode, proc.stdout or "", proc.stderr or ""


def verify_seed(tree: Any, *, verifier: Callable | None = None) -> str:
    verifier = verifier or _run_verifier
    code, out, err = verifier(Path(tree))
    output = f"{out or ''}{err or ''}".strip()
    if code != 0:
        raise BuildError(
            "build_site.py: SEED_VERIFY_FAILED: design-system/verify_seed.py failed in the "
            f"exported tree: {output}",
            code="SEED_VERIFY_FAILED",
        )
    return output


def _verified_file_count(output: str, tree: Path) -> int | None:
    match = re.search(r"Verified (\d+) inherited files", output)
    if match:
        return int(match.group(1))
    lock_path = Path(tree) / "design-system" / "source-lock.json"
    try:
        lock = json.loads(lock_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return None
    groups = [lock.get("panel", {}).get("files", {})]
    groups.extend(package.get("files", {}) for package in lock.get("fontsource", {}).values())
    return sum(len(group) for group in groups)


def npm_env(contract: Contract) -> dict:
    env = {key: value for key, value in os.environ.items() if key not in PIN_ENV_NAMES}
    env.update(
        {
            "DOCS_BASE_PATH": contract.site["docs_base_path"],
            "WEBSITE_BASE_PATH": contract.site["base_path"],
            "WEBSITE_ORIGIN": contract.site["origin"],
            "ASTRO_TELEMETRY_DISABLED": "1",
            "CI": "1",
        }
    )
    return env


def _tail(text: str, limit: int = 1200) -> str:
    text = (text or "").strip()
    if len(text) <= limit:
        return text
    return "…" + text[-limit:]


def _run_npm(project_dir: Any, env: dict) -> tuple[int, str]:
    executable = shutil.which("npm")
    if executable is None:
        return 1, "npm was not found on PATH"
    outputs: list[str] = []
    for args in (("ci", "--no-audit", "--no-fund"), ("run", "build")):
        proc = subprocess.run(
            [executable, *args],
            cwd=str(project_dir),
            env=env,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        outputs.append(f"$ npm {' '.join(args)}\n{proc.stdout or ''}{proc.stderr or ''}")
        if proc.returncode != 0:
            return proc.returncode, "\n".join(outputs)
    return 0, "\n".join(outputs)


# ---------------------------------------------------------------------------
# Build
# ---------------------------------------------------------------------------
@dataclass(frozen=True)
class BuildResult:
    mode: str
    revision: str | None
    deployment_revision: str | None
    build_root: Path
    site_root: Path
    version_index: Path
    source: Path
    sitemap: Path
    page_slugs: tuple[str, ...]
    pages_built: int


COPY_IGNORE = shutil.ignore_patterns(
    "node_modules", "dist", ".astro", "__pycache__", "generated"
)


def _reset_dir(path: Path) -> None:
    if path.exists():
        shutil.rmtree(path)
    path.mkdir(parents=True, exist_ok=True)


def _copy_tree(source: Path, dest: Path) -> None:
    if not source.is_dir():
        raise BuildError(
            f"build_site.py: MISSING_INPUT: {source.name} is missing from the working tree",
            code="MISSING_INPUT",
        )
    shutil.copytree(source, dest, ignore=COPY_IGNORE, dirs_exist_ok=True)


def png_dimensions(head: bytes) -> tuple[int, int] | None:
    """Return the IHDR width/height of a PNG header, or None if it is not one."""
    if len(head) < 24 or not head.startswith(PNG_SIGNATURE) or head[12:16] != b"IHDR":
        return None
    return struct.unpack(">II", head[16:24])


def check_social_card(path: Any) -> tuple[int, int]:
    """Fail closed unless the built card is a PNG with the reviewed 1200x630 frame."""
    path = Path(path)
    if not path.is_file():
        raise BuildError(
            f"build_site.py: SOCIAL_CARD_MISSING: {SOCIAL_CARD_REPO_PATH} was not copied to "
            f"{SOCIAL_CARD_SITE_PATH} in the built site",
            code="SOCIAL_CARD_MISSING",
        )
    with path.open("rb") as handle:
        head = handle.read(24)
    if not head.startswith(PNG_SIGNATURE):
        raise BuildError(
            f"build_site.py: SOCIAL_CARD_NOT_PNG: {SOCIAL_CARD_REPO_PATH} is not a PNG",
            code="SOCIAL_CARD_NOT_PNG",
        )
    dimensions = png_dimensions(head)
    if dimensions != SOCIAL_CARD_SIZE:
        width, height = SOCIAL_CARD_SIZE
        found = "unreadable" if dimensions is None else f"{dimensions[0]}x{dimensions[1]}"
        raise BuildError(
            f"build_site.py: SOCIAL_CARD_IHDR_INVALID: {SOCIAL_CARD_REPO_PATH} is {found}; "
            f"the social card must be {width}x{height}",
            code="SOCIAL_CARD_IHDR_INVALID",
        )
    return dimensions


def build(
    *,
    contract_path: Any = None,
    build_root: Any = DEFAULT_BUILD_ROOT,
    mode: str = "publication",
    deployment_sha: str | None = None,
    require_on_main: bool = False,
    git: Any = None,
    npm_runner: Callable | None = None,
    verifier_runner: Callable | None = None,
    repo_root: Any = REPO_ROOT,
    compared_ref: str | None = None,
) -> BuildResult:
    repo_root = Path(repo_root)
    git = git or GitRunner(repo_root)
    contract_file = Path(contract_path) if contract_path else repo_root / CONTRACT_REPO_PATH
    build_root = Path(build_root)
    if not build_root.is_absolute():
        build_root = repo_root / build_root
    work = build_root / "work"
    site_root = build_root / "site" / "docs"

    preview = mode == "preview"
    contract = load_and_validate_source(
        contract_file,
        git=None if preview else git,
        require_pin=not preview,
    )
    pin = contract.channel["commit"]

    _reset_dir(work)
    _reset_dir(site_root)

    deployment_revision: str | None = None
    if mode == "publication":
        resolved = git.rev_parse(f"{pin}^{{commit}}")
        if resolved is None or resolved != pin:
            raise BuildError(
                f"build_site.py: PIN_NOT_A_COMMIT: pinned commit {pin} does not resolve to a "
                "commit object in this checkout",
                code="PIN_NOT_A_COMMIT",
            )
        if require_on_main:
            if not git.is_ancestor(pin, "origin/main"):
                raise BuildError(
                    f"build_site.py: PIN_NOT_ON_MAIN: pinned commit {pin} is not reachable from "
                    "origin/main (--require-on-main)",
                    code="PIN_NOT_ON_MAIN",
                )
            reference = "origin/main"
        else:
            on_main = git.is_ancestor(pin, "origin/main")
            on_head = git.is_ancestor(pin, "HEAD")
            if not (on_main or on_head):
                raise BuildError(
                    f"build_site.py: PIN_NOT_ON_MAIN: pinned commit {pin} is not reachable from "
                    "origin/main or HEAD",
                    code="PIN_NOT_ON_MAIN",
                )
            reference = compared_ref or ("origin/main" if on_main else "HEAD")
        if not git.diff_quiet(pin, reference, ("docs-site", "design-system")):
            tip = git.rev_parse(reference) or reference
            raise BuildError(
                "build_site.py: REPIN_REQUIRED: published inputs changed after the pin; re-pin "
                f"docs/site-source.json to {tip}",
                code="REPIN_REQUIRED",
            )
        export_tree(pin, work, git=git)
    else:
        # Working-tree build: preview makes no pin claim, local labels the pin for
        # verification because a commit cannot contain its own documentation slice.
        _copy_tree(repo_root / "docs-site", work / "docs-site")
        _copy_tree(repo_root / "design-system", work / "design-system")

    seed_output = verify_seed(work, verifier=verifier_runner)
    verified_files = _verified_file_count(seed_output, work)

    pages = scan_content_pages(work / "docs-site" / "src" / "content" / "docs")

    generated_dir = work / "docs-site" / "src" / "generated"
    _reset_dir(generated_dir)
    version_index = make_version_index(
        contract, slugs=[page.slug for page in pages], build_mode=mode
    )
    _write_json(generated_dir / "version-index.json", version_index)

    tokens_path = work / "design-system" / "inherited" / "tokens.css"
    fonts_path = work / "design-system" / "fonts.css"
    tokens_bytes = tokens_path.read_bytes()
    fonts_bytes = fonts_path.read_bytes()
    lock = json.loads((work / "design-system" / "source-lock.json").read_text(encoding="utf-8"))
    panel_commit = lock.get("panel", {}).get("commit")
    tokens_json = make_design_tokens(
        tokens_bytes.decode("utf-8"),
        source_path=SOURCES["design_tokens"],
        sha256=hashlib.sha256(tokens_bytes).hexdigest(),
        panel_commit=panel_commit,
    )
    _write_json(generated_dir / "design-tokens.json", tokens_json)

    # Publish the seeded stylesheets and the font asset graph byte-identically.
    assets = work / "docs-site" / "public" / "assets"
    _reset_dir(assets)
    (assets / "tokens.css").write_bytes(tokens_bytes)
    (assets / "fonts.css").write_bytes(fonts_bytes)
    fonts_assets = work / "design-system" / "inherited" / "fonts"
    if fonts_assets.is_dir():
        shutil.copytree(fonts_assets, assets / "inherited" / "fonts", dirs_exist_ok=True)

    project = work / "docs-site"
    runner = npm_runner or _run_npm
    code, output = runner(project, npm_env(contract))
    if code != 0:
        raise BuildError(
            f"build_site.py: NPM_FAILED: npm ci / npm run build failed in {project}: {_tail(output)}",
            code="NPM_FAILED",
        )
    dist = project / "dist"
    if not dist.is_dir():
        raise BuildError(
            f"build_site.py: NPM_FAILED: npm run build produced no dist/ in {project}: {_tail(output)}",
            code="NPM_FAILED",
        )

    shutil.copytree(dist, site_root, dirs_exist_ok=True)

    # Exactly one sitemap is published: the validated sitemap.xml written below.
    # A generator that also emits sitemap-index.xml or sitemap-*.xml would
    # advertise pages the checker has not validated, so fail closed instead.
    duplicate_sitemaps = sorted(
        path.name for path in site_root.glob("sitemap*.xml") if path.name != "sitemap.xml"
    )
    if duplicate_sitemaps:
        raise BuildError(
            "build_site.py: SITEMAP_DUPLICATE_OUTPUT: the build produced extra sitemap "
            f"files ({', '.join(duplicate_sitemaps)}); only the validated sitemap.xml may "
            "be published",
            code="SITEMAP_DUPLICATE_OUTPUT",
        )

    _write_json(site_root / "version-index.json", version_index)
    check_social_card(site_root / SOCIAL_CARD_SITE_PATH)

    if mode == "preview":
        lastmod = EPOCH_LASTMOD
    else:
        lastmod = git.commit_timestamp(pin)
    sitemap_text = build_sitemap(
        pages,
        site_origin=contract.site["origin"],
        docs_base_path=contract.site["docs_base_path"],
        lastmod=lastmod,
    )
    sitemap_path = site_root / "sitemap.xml"
    sitemap_path.write_text(sitemap_text, encoding="utf-8", newline="\n")

    if deployment_sha:
        if mode != "publication":
            raise UsageError("--deployment-sha is only valid for a pinned publication build")
        reason = publication_range_error(git, pin, deployment_sha)
        if reason:
            raise BuildError(
                f"build_site.py: BUILD_TREE_MISMATCH: {reason}; re-pin required",
                code="BUILD_TREE_MISMATCH",
            )
        deployment_revision = deployment_sha

    screenshots = None
    if deployment_revision:
        # The receipt names both revisions: `revision` is the reviewed content pin
        # and `deployment_revision` is the main tip the capture was taken from.
        screenshots = {
            "commit": deployment_revision,
            "manifest": "manifest.json",
            "artifact": f"readme-screenshots-{deployment_revision}",
        }

    served_tokens = site_root / "assets" / "tokens.css"
    served_fonts = site_root / "assets" / "fonts.css"
    tokens_served_bytes = served_tokens.read_bytes() if served_tokens.is_file() else tokens_bytes
    fonts_served_bytes = served_fonts.read_bytes() if served_fonts.is_file() else fonts_bytes
    receipt = make_source(
        contract,
        mode=mode,
        deployment_sha=deployment_revision,
        tokens_sha256=hashlib.sha256(tokens_served_bytes).hexdigest(),
        fonts_sha256=hashlib.sha256(fonts_served_bytes).hexdigest(),
        verified_files=verified_files,
        panel_commit=panel_commit,
        screenshots=screenshots,
    )
    source_path = _write_json(site_root / "source.json", receipt)

    return BuildResult(
        mode=mode,
        revision=pin if mode != "preview" else None,
        deployment_revision=deployment_revision,
        build_root=build_root,
        site_root=site_root,
        version_index=site_root / "version-index.json",
        source=source_path,
        sitemap=sitemap_path,
        page_slugs=tuple(page.slug for page in pages),
        pages_built=len(pages),
    )


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------
USAGE = """usage: python scripts/build_site.py [MODE] [OPTIONS]

MODES (mutually exclusive; exactly one):
  --check-source            validate docs/site-source.json (read-only), print a verdict
  --check-preview-source    validate the contract shape for an unpublished preview;
                            the pin object need not be present in this checkout
  --print-tip               print the content tip (newest commit that changed docs-site/)
  --print-pin               print the validated contract pin (40-hex)
  --preview                 build the working tree, labelled "Unpublished preview"
  --local                   build the working tree labelled with the contract pin
                            (local verification only; never publishable)
  --self-test               run this file's unittest suite
  (no mode)                 pinned publication build: git archive <pin>

OPTIONS:
  --contract PATH           contract to read (default: docs/site-source.json)
  --build-root PATH         build output root (default: .site-build)
  --require-on-main         the pin must be reachable from origin/main
  --deployment-sha SHA      the captured deployment tip for the receipt and lag gate
  --tip-ref REF             base ref for --print-tip (default: origin/main)
  --print-origin-tip        print the raw --tip-ref tip instead of the content tip
  --help                    print this usage and exit 0
"""

MODE_FLAGS = {
    "--check-source": "check-source",
    "--check-preview-source": "check-preview-source",
    "--print-tip": "print-tip",
    "--print-pin": "print-pin",
    "--preview": "preview",
    "--local": "local",
    "--self-test": "self-test",
}


def _parse_args(argv: Sequence[str]) -> dict:
    opts: dict = {
        "mode": None,
        "help": False,
        "print_origin_tip": False,
        "require_on_main": False,
        "contract": None,
        "build_root": None,
        "deployment_sha": None,
        "tip_ref": "origin/main",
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
        if argument in MODE_FLAGS:
            modes.append(MODE_FLAGS[argument])
        elif argument in ("--help", "-h"):
            opts["help"] = True
        elif argument == "--print-origin-tip":
            opts["print_origin_tip"] = True
        elif argument == "--require-on-main":
            opts["require_on_main"] = True
        elif argument == "--contract":
            opts["contract"] = take_value(argument)
        elif argument == "--build-root":
            opts["build_root"] = take_value(argument)
        elif argument == "--deployment-sha":
            opts["deployment_sha"] = take_value(argument)
        elif argument == "--tip-ref":
            opts["tip_ref"] = take_value(argument)
        else:
            raise UsageError(f"unknown flag: {argument}")
        index += 1

    if len(modes) > 1:
        raise UsageError(f"modes are mutually exclusive: {', '.join(modes)}")
    opts["mode"] = modes[0] if modes else None
    mode = opts["mode"]

    if mode in ("check-source", "check-preview-source") and (
        opts["require_on_main"] or opts["deployment_sha"] or opts["print_origin_tip"]
    ):
        raise UsageError(f"--{mode} asserts a different set of facts than a build")
    if mode == "print-pin" and (
        opts["require_on_main"] or opts["deployment_sha"] or opts["print_origin_tip"]
    ):
        raise UsageError("--print-pin asserts a different set of facts than a build")
    if mode == "print-tip" and (opts["require_on_main"] or opts["deployment_sha"]):
        raise UsageError("--print-tip does not accept build flags")
    if opts["print_origin_tip"] and mode != "print-tip":
        raise UsageError("--print-origin-tip requires --print-tip")
    if mode == "preview" and opts["deployment_sha"]:
        raise UsageError("a preview makes no deployment claim")
    if mode == "local" and (opts["require_on_main"] or opts["deployment_sha"]):
        raise UsageError("a local build cannot claim main reachability or a deployment")
    if opts["deployment_sha"] and not COMMIT_RE.match(opts["deployment_sha"]):
        raise UsageError("--deployment-sha must be 40 lowercase hex characters")
    return opts


def main(
    argv: Sequence[str] | None = None,
    *,
    git: Any = None,
    npm_runner: Callable | None = None,
    verifier_runner: Callable | None = None,
) -> int:
    arguments = list(sys.argv[1:] if argv is None else argv)
    try:
        opts = _parse_args(arguments)
    except UsageError as exc:
        print(f"build_site.py: USAGE_ERROR: {exc}", file=sys.stderr)
        return 2

    if opts["help"]:
        print(USAGE, end="")
        return 0

    mode = opts["mode"] or "publication"
    if mode == "self-test":
        return _run_self_test()

    git = git or GitRunner()
    contract_path = Path(opts["contract"]) if opts["contract"] else REPO_ROOT / CONTRACT_REPO_PATH

    if mode == "check-source":
        try:
            contract = load_and_validate_source(contract_path, git=git)
        except ContractError as exc:
            print(exc.message, file=sys.stderr)
            return 1
        print(
            f"site-source.json: OK (channel={contract.channel['name']}, "
            f"pin={contract.channel['commit']})"
        )
        return 0

    if mode == "check-preview-source":
        try:
            contract = load_and_validate_source(contract_path, require_pin=False)
        except ContractError as exc:
            print(exc.message, file=sys.stderr)
            return 1
        print(
            f"site-source.json: OK (preview contract; channel={contract.channel['name']}, "
            f"pin={contract.channel['commit']} not asserted)"
        )
        return 0

    if mode == "print-pin":
        try:
            contract = load_and_validate_source(contract_path, git=git)
        except ContractError as exc:
            print(exc.message, file=sys.stderr)
            return 1
        print(contract.channel["commit"])
        return 0

    if mode == "print-tip":
        tip = (
            git.rev_parse(opts["tip_ref"])
            if opts["print_origin_tip"]
            else git.content_tip(ref=opts["tip_ref"])
        )
        if not tip and not opts["print_origin_tip"] and opts["tip_ref"] == "origin/main":
            # Before the documentation slice is merged, origin/main has no docs-site
            # history; fall back to HEAD so a re-pin can still be prepared locally.
            tip = git.content_tip(ref="HEAD")
            if tip:
                print(
                    "build_site.py: origin/main has no docs-site history yet; using the HEAD content tip",
                    file=sys.stderr,
                )
        if not tip or not COMMIT_RE.match(tip):
            print(
                f"build_site.py: TIP_NOT_FOUND: no commit found for {opts['tip_ref']}",
                file=sys.stderr,
            )
            return 1
        print(tip)
        return 0

    if mode == "preview" and opts["require_on_main"]:
        print("build_site.py: --require-on-main has no effect in preview mode", file=sys.stderr)

    try:
        result = build(
            contract_path=contract_path,
            build_root=opts["build_root"] or DEFAULT_BUILD_ROOT,
            mode=mode,
            deployment_sha=opts["deployment_sha"],
            require_on_main=opts["require_on_main"],
            git=git,
            npm_runner=npm_runner,
            verifier_runner=verifier_runner,
        )
    except UsageError as exc:
        print(f"build_site.py: USAGE_ERROR: {exc}", file=sys.stderr)
        return 2
    except BuildError as exc:
        print(exc.message, file=sys.stderr)
        return 1

    print(
        f"build_site.py: OK (mode={result.mode}, pages={result.pages_built}, "
        f"site={_display_path(result.site_root)})"
    )
    return 0


def _display_path(path: Path) -> str:
    try:
        return path.resolve().relative_to(REPO_ROOT).as_posix()
    except ValueError:
        return path.as_posix()


# ---------------------------------------------------------------------------
# Self-test (stdlib unittest; no git, no npm, no network, temp dirs only)
# ---------------------------------------------------------------------------
PIN = "a" * 40
TIP = "b" * 40
LASTMOD = "2026-01-02T00:00:00Z"
PANEL_COMMIT = "38cfd2263d20ac97bc9051be461201598ca932ad"
DELETE = object()


def _contract(**overrides: Any) -> dict:
    data = {
        "schema_version": 1,
        "repository": REPOSITORY,
        "channel": {"name": "current", "display": "Current", "commit": PIN, "route": "/docs/"},
        "site": {"origin": SITE_ORIGIN, "base_path": BASE_PATH, "docs_base_path": DOCS_BASE_PATH},
        "sources": dict(SOURCES),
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


class _FakeGit:
    def __init__(
        self,
        *,
        tip: str = PIN,
        on_main: bool = True,
        on_head: bool = True,
        diff_paths: Sequence[str] = (),
        files_at_pin: Sequence[str] | None = None,
        paths_at_pin: Sequence[str] | None = None,
        pin_present: bool = True,
        archive_tree: Any = None,
        commit_time: str = LASTMOD,
    ) -> None:
        self.tip = tip
        self.on_main = on_main
        self.on_head = on_head
        self.diff_paths = set(diff_paths)
        self.files_at_pin = list(files_at_pin if files_at_pin is not None else SOURCES.values())
        self.paths_at_pin = list(
            paths_at_pin if paths_at_pin is not None else self.files_at_pin
        )
        self.pin_present = pin_present
        self.archive_tree = Path(archive_tree) if archive_tree else None
        self.changed_commits: dict[str, list[str]] = {}
        self.commit_time = commit_time
        self.calls: list[tuple] = []

    def rev_parse(self, ref: str) -> str | None:
        self.calls.append(("rev_parse", ref))
        if ref in (PIN, f"{PIN}^{{commit}}"):
            return PIN if self.pin_present else None
        if ref in ("origin/main", "HEAD"):
            return self.tip
        return None

    def content_tip(self, path: str = "docs-site/", ref: str = "origin/main") -> str | None:
        self.calls.append(("content_tip", path, ref))
        return self.tip

    def is_ancestor(self, commit: str, ref: str = "origin/main") -> bool:
        self.calls.append(("is_ancestor", commit, ref))
        return self.on_main if ref == "origin/main" else self.on_head

    def diff_quiet(self, a: str, b: str, paths: Sequence[str]) -> bool:
        self.calls.append(("diff_quiet", a, b, tuple(paths)))
        return not any(
            path.startswith(("docs-site", "design-system")) for path in self.diff_paths
        )

    def ls_tree(self, commit: str, path: str) -> bool:
        self.calls.append(("ls_tree", commit, path))
        return path in self.files_at_pin

    def paths_at(self, commit: str, prefixes: Sequence[str]) -> list[str]:
        self.calls.append(("paths_at", commit, tuple(prefixes)))
        return list(self.paths_at_pin)

    def export_ignored(self, commit: str, paths: Sequence[str]) -> set[str]:
        self.calls.append(("export_ignored", commit, tuple(paths)))
        return set()

    def archive(self, commit: str, paths: Sequence[str], dest: Any) -> Path:
        self.calls.append(("archive", commit, tuple(paths), str(dest)))
        dest = Path(dest)
        dest.mkdir(parents=True, exist_ok=True)
        if self.archive_tree is not None:
            shutil.copytree(self.archive_tree, dest, dirs_exist_ok=True)
        return dest

    def commit_timestamp(self, commit: str) -> str:
        self.calls.append(("commit_timestamp", commit))
        return self.commit_time

    def commits_between(self, a: str, b: str) -> list[str]:
        self.calls.append(("commits_between", a, b))
        return list(self.changed_commits)

    def commit_paths(self, sha: str) -> list[str]:
        self.calls.append(("commit_paths", sha))
        return self.changed_commits[sha]

    def show(self, ref: str, path: str) -> str | None:
        self.calls.append(("show", ref, path))
        return None


PAGE_INDEX = "---\ntitle: Home\ndescription: Home page.\nlifecycle: shipped\n---\n\nHome.\n"
PAGE_LIMITED = (
    "---\ntitle: Prepare\ndescription: Prepare files.\nlifecycle: limited\n---\n\nLimited.\n"
)
PAGE_HIDDEN = (
    "---\ntitle: Play status\ndescription: Play is unavailable.\nlifecycle: in-development\n"
    "pagefind: false\nhead:\n  - tag: meta\n    attrs:\n      name: robots\n"
    "      content: noindex\n---\n\nNot shipped.\n"
)
TOKENS_CSS = (
    ":root,\n[data-carbon-theme='light'] {\n"
    "\t--background: #ffffff;\n\t--foreground: #161616;\n}\n"
    "[data-carbon-theme='dark'] {\n\t--background: #000000;\n}\n"
)
FONTS_CSS = '@import "./inherited/fonts/ibm-plex-sans/wght.css";\n'


def _write(path: Path, text: str) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8", newline="\n")
    return path


def _png_bytes(width: int = 1200, height: int = 630) -> bytes:
    """A minimal valid RGB PNG; dimension-driven, so IHDR tests stay cheap."""

    def chunk(kind: bytes, data: bytes) -> bytes:
        return (
            struct.pack(">I", len(data))
            + kind
            + data
            + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
        )

    raw = (b"\x00" + b"\x00\x00\x00" * width) * height
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (
        PNG_SIGNATURE
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def _materialise_pin_tree(root: Path) -> Path:
    root = Path(root)
    _write(root / "docs-site" / "package.json", '{"name":"@carbon-desktop/docs"}\n')
    _write(root / "docs-site" / "astro.config.mjs", "export default {};\n")
    _write(root / "docs-site" / "src" / "content" / "docs" / "index.mdx", PAGE_INDEX)
    _write(
        root / "docs-site" / "src" / "content" / "docs" / "play" / "prepare.mdx",
        PAGE_LIMITED,
    )
    _write(
        root / "docs-site" / "src" / "content" / "docs" / "play" / "launch-status.mdx",
        PAGE_HIDDEN,
    )
    _write(root / "design-system" / "verify_seed.py", "print('stub')\n")
    _write_json(
        root / "design-system" / "source-lock.json",
        {
            "panel": {"repository": "https://github.com/athNdev/carbon-panel",
                      "commit": PANEL_COMMIT, "files": {}},
            "fontsource": {},
        },
    )
    _write(root / "design-system" / "inherited" / "tokens.css", TOKENS_CSS)
    _write(root / "design-system" / "fonts.css", FONTS_CSS)
    _write(
        root / "design-system" / "inherited" / "fonts" / "ibm-plex-sans" / "wght.css",
        "@font-face{font-family:plex;src:url(./files/plex.woff2)}\n",
    )
    card = root / SOCIAL_CARD_REPO_PATH
    card.parent.mkdir(parents=True, exist_ok=True)
    card.write_bytes(_png_bytes())
    return root


def _fake_verifier(tree: Path) -> tuple[int, str, str]:
    return 0, f"Verified 2 inherited files from Panel {PANEL_COMMIT}.\n", ""


def _fake_npm(project_dir: Path, env: dict) -> tuple[int, str]:
    dist = Path(project_dir) / "dist"
    dist.mkdir(parents=True, exist_ok=True)
    (dist / "index.html").write_text("<html>home</html>", encoding="utf-8")
    (dist / "404.html").write_text("<html>not found</html>", encoding="utf-8")
    public = Path(project_dir) / "public"
    if public.is_dir():
        shutil.copytree(public, dist, dirs_exist_ok=True)
    return 0, ""


class _ContractTestCase(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.git = _FakeGit()

    def write_contract(self, data: dict | None = None, name: str = "site-source.json") -> Path:
        return _write_json(self.root / name, data if data is not None else _contract())

    def assertRejects(self, path: Path, code: str, substring: str | None = None):
        with self.assertRaises(ContractError) as ctx:
            load_and_validate_source(path, git=self.git)
        self.assertEqual(ctx.exception.code, code)
        if substring:
            self.assertIn(substring, ctx.exception.message)
        return ctx.exception


class TestContractValidation(_ContractTestCase):
    def test_accepts_the_canonical_contract(self) -> None:
        contract = load_and_validate_source(self.write_contract(), git=self.git)
        self.assertEqual(contract.channel["commit"], PIN)
        self.assertEqual(contract.sources, SOURCES)
        self.assertEqual(contract.schema_version, 1)

    def test_rejects_short_sha(self) -> None:
        error = self.assertRejects(
            self.write_contract(_contract(**{"channel.commit": PIN[:7]})),
            "CONTRACT_COMMIT_FORMAT",
            "40 lowercase hex",
        )
        self.assertIn(PIN[:7], error.message)

    def test_rejects_uppercase_sha(self) -> None:
        self.assertRejects(
            self.write_contract(_contract(**{"channel.commit": "A" * 40})),
            "CONTRACT_COMMIT_FORMAT",
            "40 lowercase hex",
        )

    def test_rejects_wrong_route(self) -> None:
        self.assertRejects(
            self.write_contract(_contract(**{"channel.route": "/guide/"})),
            "CONTRACT_ROUTE",
            "'/docs/'",
        )

    def test_rejects_wrong_display(self) -> None:
        self.assertRejects(
            self.write_contract(_contract(**{"channel.display": "Stable"})),
            "CONTRACT_DISPLAY",
            "'Current'",
        )

    def test_rejects_wrong_channel_name(self) -> None:
        self.assertRejects(
            self.write_contract(_contract(**{"channel.name": "next"})),
            "CONTRACT_CHANNEL_NAME",
            "'current'",
        )

    def test_rejects_second_channel(self) -> None:
        data = _contract()
        data["channels"] = [dict(data["channel"])]
        error = self.assertRejects(
            self.write_contract(data), "CONTRACT_CHANNEL_COUNT", "only one channel is permitted"
        )
        self.assertIn("found 2", error.message)

    def test_rejects_unknown_channel_key(self) -> None:
        self.assertRejects(
            self.write_contract(_contract(**{"channel.draft": {"commit": PIN[:7]}})),
            "CONTRACT_CHANNEL_EXTRA_KEY",
            "unknown key in channel: 'draft'",
        )

    def test_rejects_unknown_top_level_key(self) -> None:
        self.assertRejects(
            self.write_contract(_contract(mystery=True)),
            "CONTRACT_UNKNOWN_KEY",
            "unknown key: 'mystery'",
        )

    def test_rejects_unknown_site_key(self) -> None:
        self.assertRejects(
            self.write_contract(_contract(**{"site.extra": 1})),
            "CONTRACT_UNKNOWN_KEY",
            "unknown key in site",
        )

    def test_rejects_unknown_sources_key(self) -> None:
        self.assertRejects(
            self.write_contract(_contract(**{"sources.extra": "x"})),
            "CONTRACT_UNKNOWN_KEY",
            "unknown key in sources",
        )

    def test_rejects_schema_version_two(self) -> None:
        self.assertRejects(
            self.write_contract(_contract(schema_version=2)),
            "CONTRACT_SCHEMA_VERSION",
            "must be 1",
        )

    def test_rejects_schema_version_as_string(self) -> None:
        self.assertRejects(
            self.write_contract(_contract(schema_version="1")), "CONTRACT_SCHEMA_VERSION"
        )

    def test_rejects_wrong_repository(self) -> None:
        self.assertRejects(
            self.write_contract(_contract(repository=REPOSITORY + "-fork")),
            "CONTRACT_REPOSITORY_MISMATCH",
            REPOSITORY,
        )

    def test_rejects_wrong_origin(self) -> None:
        self.assertRejects(
            self.write_contract(_contract(**{"site.origin": "https://example.com"})),
            "CONTRACT_ORIGIN_MISMATCH",
            SITE_ORIGIN,
        )

    def test_rejects_wrong_base_path(self) -> None:
        self.assertRejects(
            self.write_contract(_contract(**{"site.base_path": "/"})),
            "CONTRACT_BASE_PATH",
            BASE_PATH,
        )

    def test_rejects_wrong_docs_base_path(self) -> None:
        self.assertRejects(
            self.write_contract(_contract(**{"site.docs_base_path": "/docs/"})),
            "CONTRACT_DOCS_BASE_PATH",
            DOCS_BASE_PATH,
        )

    def test_rejects_missing_key(self) -> None:
        self.assertRejects(
            self.write_contract(_contract(channel=DELETE)),
            "CONTRACT_MISSING_KEY",
            "missing key: channel",
        )

    def test_rejects_malformed_json(self) -> None:
        self.assertRejects(
            _write(self.root / "site-source.json", "{ not json "),
            "CONTRACT_INVALID_JSON",
            "invalid JSON:",
        )

    def test_rejects_top_level_not_an_object(self) -> None:
        self.assertRejects(
            _write_json(self.root / "site-source.json", [1, 2, 3]),
            "CONTRACT_TOP_LEVEL_TYPE",
        )

    def test_rejects_changed_source_path_value(self) -> None:
        self.assertRejects(
            self.write_contract(_contract(**{"sources.design_fonts": "design-system/other.css"})),
            "CONTRACT_SOURCE_PATH_VALUE",
            SOURCES["design_fonts"],
        )

    def test_rejects_source_path_missing_at_pin(self) -> None:
        self.git.files_at_pin = [
            path for path in SOURCES.values() if path != SOURCES["design_fonts"]
        ]
        error = self.assertRejects(
            self.write_contract(), "CONTRACT_SOURCE_PATH_MISSING", "does not exist at pin"
        )
        self.assertIn(SOURCES["design_fonts"], error.message)

    def test_rejects_pin_not_present_in_checkout(self) -> None:
        self.git.pin_present = False
        self.assertRejects(self.write_contract(), "CONTRACT_PIN_NOT_LOCAL")

    def test_preview_validation_does_not_require_the_pin_object(self) -> None:
        self.git.pin_present = False
        contract = load_and_validate_source(
            self.write_contract(), git=self.git, require_pin=False
        )
        self.assertEqual(contract.channel["commit"], PIN)
        self.assertFalse(any(call[0] in ("rev_parse", "ls_tree") for call in self.git.calls))

    def test_message_does_not_name_the_contract_path(self) -> None:
        first = self.assertRejects(
            self.write_contract(_contract(**{"channel.route": "/guide/"}), name="site-source.json"),
            "CONTRACT_ROUTE",
        )
        second = self.assertRejects(
            self.write_contract(_contract(**{"channel.route": "/guide/"}), name="other.json"),
            "CONTRACT_ROUTE",
        )
        self.assertEqual(first.message, second.message)

    def test_contract_sha256_is_the_file_digest(self) -> None:
        path = self.write_contract()
        contract = load_and_validate_source(path, git=self.git)
        self.assertEqual(contract.sha256, hashlib.sha256(path.read_bytes()).hexdigest())


class TestCheckSourceCli(_ContractTestCase):
    def test_passes_for_a_valid_contract(self) -> None:
        path = self.write_contract()
        out = io.StringIO()
        previous = sys.stdout
        sys.stdout = out
        try:
            code = main(["--check-source", "--contract", str(path)], git=self.git)
        finally:
            sys.stdout = previous
        self.assertEqual(code, 0)
        self.assertEqual(out.getvalue(), f"site-source.json: OK (channel=current, pin={PIN})\n")

    def test_usage_error_for_a_build_flag(self) -> None:
        path = self.write_contract()
        err = io.StringIO()
        previous = sys.stderr
        sys.stderr = err
        try:
            code = main(["--check-source", "--preview", "--contract", str(path)], git=self.git)
        finally:
            sys.stderr = previous
        self.assertEqual(code, 2)
        self.assertIn("USAGE_ERROR", err.getvalue())

    def test_preview_source_check_passes_without_the_pin_object(self) -> None:
        self.git.pin_present = False
        path = self.write_contract()
        out = io.StringIO()
        previous = sys.stdout
        sys.stdout = out
        try:
            code = main(["--check-preview-source", "--contract", str(path)], git=self.git)
        finally:
            sys.stdout = previous
        self.assertEqual(code, 0)
        self.assertIn("not asserted", out.getvalue())
        self.assertFalse(any(call[0] in ("rev_parse", "ls_tree") for call in self.git.calls))

    def test_preview_source_check_still_rejects_invalid_shape(self) -> None:
        path = self.write_contract(_contract(**{"channel.route": "/guide/"}))
        err = io.StringIO()
        previous = sys.stderr
        sys.stderr = err
        try:
            code = main(["--check-preview-source", "--contract", str(path)], git=self.git)
        finally:
            sys.stderr = previous
        self.assertEqual(code, 1)
        self.assertIn("channel.route must be '/docs/'", err.getvalue())

    def test_never_archives_or_builds(self) -> None:
        path = self.write_contract()
        previous = sys.stdout
        sys.stdout = io.StringIO()
        try:
            main(["--check-source", "--contract", str(path)], git=self.git)
        finally:
            sys.stdout = previous
        self.assertFalse(any(call[0] == "archive" for call in self.git.calls))
        self.assertFalse((self.root / ".site-build").exists())


class TestPrintTip(_ContractTestCase):
    def test_prints_the_content_tip(self) -> None:
        out = io.StringIO()
        previous = sys.stdout
        sys.stdout = out
        try:
            code = main(["--print-tip"], git=self.git)
        finally:
            sys.stdout = previous
        self.assertEqual(code, 0)
        self.assertEqual(out.getvalue(), f"{PIN}\n")

    def test_prints_the_raw_origin_tip(self) -> None:
        self.git.tip = TIP
        out = io.StringIO()
        previous = sys.stdout
        sys.stdout = out
        try:
            code = main(["--print-tip", "--print-origin-tip"], git=self.git)
        finally:
            sys.stdout = previous
        self.assertEqual(code, 0)
        self.assertEqual(out.getvalue(), f"{TIP}\n")


class TestPrintPin(_ContractTestCase):
    def test_prints_the_contract_pin(self) -> None:
        path = self.write_contract()
        out = io.StringIO()
        previous = sys.stdout
        sys.stdout = out
        try:
            code = main(["--print-pin", "--contract", str(path)], git=self.git)
        finally:
            sys.stdout = previous
        self.assertEqual(code, 0)
        self.assertEqual(out.getvalue(), f"{PIN}\n")

    def test_rejects_build_flags(self) -> None:
        path = self.write_contract()
        err = io.StringIO()
        previous = sys.stderr
        sys.stderr = err
        try:
            code = main(
                ["--print-pin", "--deployment-sha", TIP, "--contract", str(path)],
                git=self.git,
            )
        finally:
            sys.stderr = previous
        self.assertEqual(code, 2)
        self.assertIn("USAGE_ERROR", err.getvalue())

    def test_rejects_an_invalid_contract(self) -> None:
        path = self.write_contract(_contract(**{"channel.commit": PIN[:7]}))
        err = io.StringIO()
        previous = sys.stderr
        sys.stderr = err
        try:
            code = main(["--print-pin", "--contract", str(path)], git=self.git)
        finally:
            sys.stderr = previous
        self.assertEqual(code, 1)
        self.assertIn("40 lowercase hex", err.getvalue())


class TestGeneratedMetadata(_ContractTestCase):
    def contract(self) -> Contract:
        return load_and_validate_source(self.write_contract(), git=self.git)

    def test_version_index_carries_the_required_keys(self) -> None:
        index = make_version_index(self.contract(), slugs=["index", "play/prepare"])
        self.assertEqual(index["schema_version"], 1)
        self.assertEqual(index["repository"], REPOSITORY)
        self.assertEqual(index["generated_from"]["path"], CONTRACT_REPO_PATH)
        self.assertEqual(index["channels"]["current"]["commit"], PIN)
        self.assertEqual(index["versions"][0]["commit"], PIN)
        self.assertTrue(index["versions"][0]["default"])
        self.assertEqual(index["versions"][0]["slugs"], ["index", "play/prepare"])

    def test_version_index_bytes_are_deterministic(self) -> None:
        first = json.dumps(make_version_index(self.contract(), slugs=["index"]), sort_keys=True)
        second = json.dumps(make_version_index(self.contract(), slugs=["index"]), sort_keys=True)
        self.assertEqual(first, second)

    def test_design_tokens_are_parsed_sorted_and_deduplicated(self) -> None:
        tokens = parse_design_tokens(TOKENS_CSS)
        names = [token["name"] for token in tokens]
        self.assertEqual(names, sorted(names))
        self.assertEqual(names, ["--background", "--foreground"])
        background = next(token for token in tokens if token["name"] == "--background")
        self.assertEqual(background["value"], "#ffffff")
        self.assertEqual(background["selector"], ":root, [data-carbon-theme='light']")

    def test_design_token_record_names_the_source_and_digest(self) -> None:
        payload = make_design_tokens(
            TOKENS_CSS,
            source_path=SOURCES["design_tokens"],
            sha256=hashlib.sha256(TOKENS_CSS.encode()).hexdigest(),
            panel_commit=PANEL_COMMIT,
        )
        self.assertEqual(payload["count"], 2)
        self.assertEqual(payload["source"]["panel_commit"], PANEL_COMMIT)
        self.assertEqual(payload["themes"]["light"]["--background"], "#ffffff")
        self.assertEqual(payload["themes"]["dark"]["--background"], "#000000")

    def test_sitemap_excludes_noindex_pages_and_uses_absolute_urls(self) -> None:
        pages = [
            ContentPage("index", Path("index.mdx"), "shipped", False),
            ContentPage("play/prepare", Path("play/prepare.mdx"), "limited", False),
            ContentPage("play/launch-status", Path("play/launch-status.mdx"), "in-development", True),
        ]
        xml = build_sitemap(
            pages,
            site_origin=SITE_ORIGIN,
            docs_base_path=DOCS_BASE_PATH,
            lastmod=LASTMOD,
        )
        self.assertIn(f"<loc>{SITE_ORIGIN}{DOCS_BASE_PATH}</loc>", xml)
        self.assertIn(f"<loc>{SITE_ORIGIN}{DOCS_BASE_PATH}play/prepare/</loc>", xml)
        self.assertNotIn("launch-status", xml)
        self.assertNotIn("404", xml)
        self.assertIn(f"<lastmod>{LASTMOD}</lastmod>", xml)
        for loc in re.findall(r"<loc>(.*?)</loc>", xml):
            self.assertTrue(loc.startswith(f"{SITE_ORIGIN}{DOCS_BASE_PATH}"), loc)
            self.assertTrue(loc.startswith("https://"), loc)

    def test_preview_receipt_makes_no_pin_claim_and_records_worktree_provenance(self) -> None:
        receipt = make_source(self.contract(), mode="preview")
        for key in ("revision", "deployment_revision", "pinned_url", "screenshots"):
            self.assertNotIn(key, receipt)
        self.assertEqual(receipt["build_mode"], "preview")
        self.assertEqual(receipt["inputs"], "working-tree")
        self.assertFalse(receipt["publishable"])

    def test_local_receipt_is_marked_unpublishable(self) -> None:
        receipt = make_source(self.contract(), mode="local")
        self.assertEqual(receipt["revision"], PIN)
        self.assertEqual(receipt["inputs"], "working-tree")
        self.assertFalse(receipt["publishable"])

    def test_banner_context_branches_on_mode(self) -> None:
        contract = self.contract()
        publication = make_banner_context(contract, mode="publication")
        self.assertEqual(publication["pin_short"], PIN[:7])
        self.assertEqual(publication["pin_href"], f"{REPOSITORY}/commit/{PIN}")
        preview = make_banner_context(contract, mode="preview")
        self.assertNotIn("pin_short", preview)
        self.assertNotIn("pin_href", preview)
        self.assertEqual(preview["preview_label"], "Unpublished preview")


class TestPublicationBuild(_ContractTestCase):
    def test_publication_build_writes_site_and_receipt(self) -> None:
        pin_tree = _materialise_pin_tree(self.root / "pin")
        self.git.archive_tree = pin_tree
        pinned_files = [
            "docs-site/package.json",
            "docs-site/astro.config.mjs",
            "docs-site/public/social/og-docs.png",
            "docs-site/src/content/docs/index.mdx",
            "docs-site/src/content/docs/play/prepare.mdx",
            "docs-site/src/content/docs/play/launch-status.mdx",
            "design-system/verify_seed.py",
            "design-system/source-lock.json",
            "design-system/inherited/tokens.css",
            "design-system/fonts.css",
            "design-system/inherited/fonts/ibm-plex-sans/wght.css",
        ]
        # `ls_tree` answers the contract probe; `paths_at` answers the export audit.
        self.git.files_at_pin = list(SOURCES.values())
        self.git.paths_at_pin = pinned_files
        result = build(
            contract_path=self.write_contract(),
            build_root=self.root / "out",
            repo_root=self.root,
            git=self.git,
            npm_runner=_fake_npm,
            verifier_runner=_fake_verifier,
        )
        self.assertEqual(result.mode, "publication")
        self.assertEqual(result.revision, PIN)
        self.assertEqual(result.pages_built, 3)
        self.assertTrue((result.site_root / "index.html").is_file())
        self.assertTrue((result.site_root / "version-index.json").is_file())
        self.assertTrue((result.site_root / "sitemap.xml").is_file())
        receipt = json.loads(result.source.read_text(encoding="utf-8"))
        self.assertEqual(receipt["revision"], PIN)
        self.assertEqual(receipt["pinned_url"], f"{REPOSITORY}/commit/{PIN}")
        self.assertEqual(receipt["seed"]["verified_files"], 2)
        sitemap = result.sitemap.read_text(encoding="utf-8")
        self.assertNotIn("launch-status", sitemap)
        self.assertIn(f"<loc>{SITE_ORIGIN}{DOCS_BASE_PATH}</loc>", sitemap)

    def test_publication_receipt_names_both_revisions(self) -> None:
        self.git.changed_commits[TIP] = ["README.md", "crates/vanilla/src/lib.rs"]
        pin_tree = _materialise_pin_tree(self.root / "pin")
        self.git.archive_tree = pin_tree
        self.git.files_at_pin = list(SOURCES.values())
        self.git.paths_at_pin = [
            "docs-site/package.json",
            "docs-site/astro.config.mjs",
            "docs-site/public/social/og-docs.png",
            "docs-site/src/content/docs/index.mdx",
            "docs-site/src/content/docs/play/prepare.mdx",
            "docs-site/src/content/docs/play/launch-status.mdx",
            "design-system/verify_seed.py",
            "design-system/source-lock.json",
            "design-system/inherited/tokens.css",
            "design-system/fonts.css",
            "design-system/inherited/fonts/ibm-plex-sans/wght.css",
        ]
        result = build(
            contract_path=self.write_contract(),
            build_root=self.root / "out",
            repo_root=self.root,
            deployment_sha=TIP,
            require_on_main=True,
            git=self.git,
            npm_runner=_fake_npm,
            verifier_runner=_fake_verifier,
        )
        receipt = json.loads(result.source.read_text(encoding="utf-8"))
        self.assertEqual(receipt["revision"], PIN)
        self.assertEqual(receipt["deployment_revision"], TIP)
        self.assertEqual(
            receipt["screenshots"],
            {
                "commit": TIP,
                "manifest": "manifest.json",
                "artifact": f"readme-screenshots-{TIP}",
            },
        )
        self.assertEqual(result.deployment_revision, TIP)

    def test_preview_build_omits_the_revision(self) -> None:
        # A working tree is enough for preview; the pin is never exported or probed.
        self.git.pin_present = False
        working = _materialise_pin_tree(self.root / "working")
        result = build(
            contract_path=self.write_contract(),
            build_root=self.root / "out",
            repo_root=working,
            mode="preview",
            git=self.git,
            npm_runner=_fake_npm,
            verifier_runner=_fake_verifier,
        )
        self.assertEqual(result.mode, "preview")
        self.assertIsNone(result.revision)
        receipt = json.loads(result.source.read_text(encoding="utf-8"))
        self.assertNotIn("revision", receipt)
        self.assertEqual(receipt["build_mode"], "preview")
        self.assertEqual(receipt["inputs"], "working-tree")
        self.assertFalse(receipt["publishable"])

    def test_repin_required_when_a_published_input_changed(self) -> None:
        self.git.diff_paths = ["docs-site/src/content/docs/index.mdx"]
        with self.assertRaises(BuildError) as ctx:
            build(
                contract_path=self.write_contract(),
                build_root=self.root / "out",
                repo_root=self.root,
                git=self.git,
                npm_runner=_fake_npm,
                verifier_runner=_fake_verifier,
            )
        self.assertEqual(ctx.exception.code, "REPIN_REQUIRED")
        self.assertIn("re-pin", ctx.exception.message)

    def test_build_rejects_a_missing_social_card(self) -> None:
        working = _materialise_pin_tree(self.root / "working")
        (working / SOCIAL_CARD_REPO_PATH).unlink()
        with self.assertRaises(BuildError) as ctx:
            build(
                contract_path=self.write_contract(),
                build_root=self.root / "out",
                repo_root=working,
                mode="preview",
                git=self.git,
                npm_runner=_fake_npm,
                verifier_runner=_fake_verifier,
            )
        self.assertEqual(ctx.exception.code, "SOCIAL_CARD_MISSING")
        self.assertIn(SOCIAL_CARD_REPO_PATH, ctx.exception.message)

    def test_build_rejects_a_social_card_with_the_wrong_frame(self) -> None:
        working = _materialise_pin_tree(self.root / "working")
        (working / SOCIAL_CARD_REPO_PATH).write_bytes(_png_bytes(600, 315))
        with self.assertRaises(BuildError) as ctx:
            build(
                contract_path=self.write_contract(),
                build_root=self.root / "out",
                repo_root=working,
                mode="preview",
                git=self.git,
                npm_runner=_fake_npm,
                verifier_runner=_fake_verifier,
            )
        self.assertEqual(ctx.exception.code, "SOCIAL_CARD_IHDR_INVALID")
        self.assertIn("1200x630", ctx.exception.message)


def _run_self_test() -> int:
    suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    result = unittest.TextTestRunner(verbosity=1, stream=sys.stderr).run(suite)
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    raise SystemExit(main())
