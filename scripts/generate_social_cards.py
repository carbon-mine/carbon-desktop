#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Generate the Carbon Desktop documentation social card HTML (slice S6).

The committed 1200x630 PNG at ``docs-site/public/social/og-docs.png`` is the
reviewed artwork. This script does not render a browser and does not regenerate
the PNG. It produces the deterministic, self-contained HTML that the artwork is
authored from, inlines the seeded brand mark and the self-hosted IBM Plex font
files as data URIs, and fails closed when the committed PNG no longer matches
the recorded hash or when the site head and the template disagree.

Usage::

    python scripts/generate_social_cards.py
    python scripts/generate_social_cards.py --html-only --html-dir .site-build/social-cards
    python scripts/generate_social_cards.py --self-test

Every path is repository-relative; no absolute user path, timestamp or personal
data is written into the card.
"""

from __future__ import annotations

import base64
import hashlib
import re
import struct
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent

TEMPLATE_REPO_PATH = "docs-site/social/social-card.html"
CARD_REPO_PATH = "docs-site/public/social/og-docs.png"
SOCIAL_HEAD_REPO_PATH = "docs-site/src/components/SocialHead.astro"
BRAND_MARK_REPO_PATH = "design-system/inherited/brand/mark-light.svg"
FONT_SANS_REPO_PATH = (
    "design-system/inherited/fonts/ibm-plex-sans/files/"
    "ibm-plex-sans-latin-wght-normal.woff2"
)
FONT_MONO_REPO_PATH = (
    "design-system/inherited/fonts/ibm-plex-mono/files/"
    "ibm-plex-mono-latin-500-normal.woff2"
)

TEMPLATE = REPO_ROOT / TEMPLATE_REPO_PATH
CARD_PNG = REPO_ROOT / CARD_REPO_PATH
SOCIAL_HEAD = REPO_ROOT / SOCIAL_HEAD_REPO_PATH
BRAND_MARK = REPO_ROOT / BRAND_MARK_REPO_PATH
FONT_SANS = REPO_ROOT / FONT_SANS_REPO_PATH
FONT_MONO = REPO_ROOT / FONT_MONO_REPO_PATH

# Both the committed card and every built page use this single fixed token.
CARD_VERSION = "1"
CARD_SIZE = (1200, 630)

# Reviewed render of this template. Change deliberately with the artwork.
CARD_SHA256 = "6f480d93b1f967f3097f8701d52a7f3a13156c986741a43e3da94c3d633b69f8"

TITLE = "Carbon Desktop"
SUBTITLE = "User documentation: install, instances, play, accounts, and worlds"
CHANNEL = "Current"
REPOSITORY_DISPLAY = "github.com/carbon-mine/carbon-desktop"
DOCS_DISPLAY = "carbon-mine.github.io/carbon-desktop/docs"

PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
PLACEHOLDER_RE = re.compile(r"\{\{[A-Z0-9_]+\}\}")

USAGE = """usage: python scripts/generate_social_cards.py [MODE] [OPTIONS]

MODES (mutually exclusive):
  (no mode)                 verify the committed PNG and write the card HTML
  --html-only               write the card HTML without a browser or PNG check
  --self-test               run this file's unittest suite
  --help                    print this usage and exit 0

OPTIONS:
  --html-dir PATH           directory for social-card.html
                            (default: .site-build/social-cards)
"""


class CardError(Exception):
    """A distinct, user-facing social card failure."""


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


def _data_uri(mime: str, data: bytes) -> str:
    return f"data:{mime};base64,{base64.b64encode(data).decode('ascii')}"


def _read_asset(path: Path) -> bytes:
    try:
        return path.read_bytes()
    except OSError as exc:
        raise CardError(
            f"generate_social_cards.py: ASSET_MISSING: {_display_path(path)} is unreadable "
            f"({exc.strerror or exc})"
        )


def render_card(
    template_text: str,
    *,
    brand_mark: bytes,
    font_sans: bytes,
    font_mono: bytes,
    title: str = TITLE,
    subtitle: str = SUBTITLE,
    channel: str = CHANNEL,
    repository: str = REPOSITORY_DISPLAY,
    docs_url: str = DOCS_DISPLAY,
    card_version: str = CARD_VERSION,
) -> str:
    """Substitute every template placeholder with a fixed string or data URI."""

    replacements = {
        "{{TITLE}}": title,
        "{{SUBTITLE}}": subtitle,
        "{{CHANNEL}}": channel,
        "{{REPOSITORY}}": repository,
        "{{DOCS_URL}}": docs_url,
        "{{CARD_VERSION}}": card_version,
        "{{BRAND_MARK_DATA_URI}}": _data_uri("image/svg+xml", brand_mark),
        "{{FONT_SANS_DATA_URI}}": _data_uri("font/woff2", font_sans),
        "{{FONT_MONO_DATA_URI}}": _data_uri("font/woff2", font_mono),
    }
    rendered = template_text
    for placeholder, value in replacements.items():
        rendered = rendered.replace(placeholder, value)
    leftover = sorted(set(PLACEHOLDER_RE.findall(rendered)))
    if leftover:
        raise CardError(
            "generate_social_cards.py: PLACEHOLDER_UNRESOLVED: template placeholder(s) "
            f"not substituted: {', '.join(leftover)}"
        )
    return rendered


def build_card_html(
    *,
    template_path: Path = TEMPLATE,
    brand_mark_path: Path = BRAND_MARK,
    font_sans_path: Path = FONT_SANS,
    font_mono_path: Path = FONT_MONO,
    **overrides: object,
) -> str:
    template = _read_asset(template_path).decode("utf-8")
    return render_card(
        template,
        brand_mark=_read_asset(brand_mark_path),
        font_sans=_read_asset(font_sans_path),
        font_mono=_read_asset(font_mono_path),
        **overrides,
    )


def write_card_html(directory: Path = REPO_ROOT / ".site-build" / "social-cards", **kw: object) -> Path:
    """Write the rendered card HTML with LF endings and print no absolute path."""

    rendered = build_card_html(**kw)
    directory = Path(directory)
    directory.mkdir(parents=True, exist_ok=True)
    target = directory / "social-card.html"
    target.write_bytes(rendered.encode("utf-8"))
    return target


def verify_png(path: Path = CARD_PNG, *, expected_sha256: str = CARD_SHA256) -> tuple[int, int]:
    """Fail unless the committed card is a PNG of the reviewed frame and bytes."""

    path = Path(path)
    try:
        data = path.read_bytes()
    except OSError as exc:
        raise CardError(
            f"generate_social_cards.py: CARD_MISSING: {_display_path(path)} is unreadable "
            f"({exc.strerror or exc})"
        )
    if not data.startswith(PNG_SIGNATURE) or len(data) < 24 or data[12:16] != b"IHDR":
        raise CardError(
            f"generate_social_cards.py: CARD_NOT_PNG: {_display_path(path)} is not a PNG"
        )
    width, height = struct.unpack(">II", data[16:24])
    if (width, height) != CARD_SIZE:
        raise CardError(
            f"generate_social_cards.py: CARD_IHDR_INVALID: {_display_path(path)} is "
            f"{width}x{height}; the social card must be {CARD_SIZE[0]}x{CARD_SIZE[1]}"
        )
    digest = hashlib.sha256(data).hexdigest()
    if digest != expected_sha256:
        raise CardError(
            f"generate_social_cards.py: CARD_HASH_MISMATCH: {_display_path(path)} is sha256 "
            f"{digest}, not the recorded {expected_sha256}; update the PNG deliberately and "
            "record the new hash"
        )
    return width, height


def check_social_head(
    path: Path = SOCIAL_HEAD,
    *,
    expected_version: str = CARD_VERSION,
    expected_card_path: str = "social/og-docs.png",
) -> dict[str, str]:
    """Keep the template, the committed card and the Astro head on one contract."""

    text = _read_asset(Path(path)).decode("utf-8")

    def constant(name: str) -> str | None:
        match = re.search(rf"const {name} = '([^']*)';", text)
        return match.group(1) if match else None

    card_path = constant("SOCIAL_CARD_PATH")
    version = constant("SOCIAL_CARD_VERSION")
    alt = constant("SOCIAL_CARD_ALT")
    if card_path != expected_card_path:
        raise CardError(
            "generate_social_cards.py: SOCIAL_HEAD_PATH_MISMATCH: "
            f"{SOCIAL_HEAD_REPO_PATH} declares {card_path!r}; expected {expected_card_path!r}"
        )
    if version != expected_version:
        raise CardError(
            "generate_social_cards.py: SOCIAL_HEAD_VERSION_MISMATCH: "
            f"{SOCIAL_HEAD_REPO_PATH} declares ?v={version!r}; the template uses "
            f"?v={expected_version!r}"
        )
    if not alt or not alt.strip():
        raise CardError(
            "generate_social_cards.py: SOCIAL_HEAD_ALT_MISSING: "
            f"{SOCIAL_HEAD_REPO_PATH} must declare a non-empty SOCIAL_CARD_ALT"
        )
    return {"path": card_path, "version": version or "", "alt": alt or ""}


def _parse_args(argv: list[str]) -> dict:
    opts = {"html_only": False, "self_test": False, "help": False, "html_dir": None}
    modes = []
    index = 0
    while index < len(argv):
        argument = argv[index]
        if argument == "--html-only":
            modes.append("html-only")
            opts["html_only"] = True
        elif argument == "--self-test":
            modes.append("self-test")
            opts["self_test"] = True
        elif argument == "--html-dir":
            if index + 1 >= len(argv):
                raise ValueError("--html-dir requires a value")
            index += 1
            opts["html_dir"] = argv[index]
        elif argument in ("--help", "-h"):
            opts["help"] = True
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
        print(f"generate_social_cards.py: USAGE_ERROR: {exc}", file=sys.stderr)
        return 2

    if opts["help"]:
        print(USAGE, end="")
        return 0
    if opts["self_test"]:
        return _run_self_test()

    html_dir = Path(opts["html_dir"]) if opts["html_dir"] else REPO_ROOT / ".site-build" / "social-cards"
    try:
        if not opts["html_only"]:
            width, height = verify_png()
            check_social_head()
        target = write_card_html(html_dir)
    except CardError as exc:
        print(exc, file=sys.stderr)
        return 1

    mode = "html-only" if opts["html_only"] else "verify"
    target_display = _display_target(target)
    if opts["html_only"]:
        print(f"generate_social_cards.py: OK (mode={mode}, html={target_display})")
    else:
        print(
            f"generate_social_cards.py: OK (mode={mode}, card={width}x{height}, "
            f"html={target_display})"
        )
    return 0


# ---------------------------------------------------------------------------
# Self-test (stdlib unittest; temp dirs, no browser, no network)
# ---------------------------------------------------------------------------
TEMPLATE_TEXT = (
    "<html><body>{{TITLE}}|{{SUBTITLE}}|{{CHANNEL}}|{{REPOSITORY}}|{{DOCS_URL}}|"
    "{{CARD_VERSION}}|{{BRAND_MARK_DATA_URI}}|{{FONT_SANS_DATA_URI}}|"
    "{{FONT_MONO_DATA_URI}}</body></html>"
)


def _png_bytes(width: int = 1200, height: int = 630) -> bytes:
    return (
        PNG_SIGNATURE
        + struct.pack(">I", 13)
        + b"IHDR"
        + struct.pack(">II", width, height)
        + b"\x08\x06\x00\x00\x00"
        + b"\x00\x00\x00\x00"
    )


class TestRender(unittest.TestCase):
    def test_placeholders_are_substituted_and_no_placeholder_remains(self):
        rendered = render_card(
            TEMPLATE_TEXT,
            brand_mark=b"<svg/>",
            font_sans=b"sans",
            font_mono=b"mono",
        )
        self.assertNotIn("{{", rendered)
        self.assertIn(TITLE, rendered)
        self.assertIn(CHANNEL, rendered)

    def test_data_uris_decode_back_to_the_asset_bytes(self):
        rendered = render_card(
            TEMPLATE_TEXT,
            brand_mark=b"<svg/>",
            font_sans=b"sans-bytes",
            font_mono=b"mono-bytes",
        )
        for mime, payload in (
            ("image/svg+xml", b"<svg/>"),
            ("font/woff2", b"sans-bytes"),
        ):
            prefix = f"data:{mime};base64,"
            encoded = rendered.split(prefix, 1)[1].split("|", 1)[0].split('"', 1)[0]
            self.assertEqual(base64.b64decode(encoded), payload)

    def test_render_is_deterministic(self):
        first = render_card(
            TEMPLATE_TEXT, brand_mark=b"<svg/>", font_sans=b"s", font_mono=b"m"
        )
        second = render_card(
            TEMPLATE_TEXT, brand_mark=b"<svg/>", font_sans=b"s", font_mono=b"m"
        )
        self.assertEqual(first, second)

    def test_unresolved_placeholder_fails(self):
        with self.assertRaises(CardError) as caught:
            render_card(
                "{{UNKNOWN}}", brand_mark=b"", font_sans=b"", font_mono=b""
            )
        self.assertIn("PLACEHOLDER_UNRESOLVED", str(caught.exception))

    def test_real_template_has_no_absolute_path(self):
        rendered = build_card_html()
        for marker in ("C:\\Users", "/home/", "AppData", "file://"):
            self.assertNotIn(marker, rendered)

    def test_write_uses_lf_endings(self):
        with tempfile.TemporaryDirectory() as tmp:
            target = write_card_html(Path(tmp))
            self.assertEqual(target.name, "social-card.html")
            data = target.read_bytes()
            self.assertNotIn(b"\r\n", data)
            self.assertTrue(data.endswith(b"</html>\n"))


class TestCommittedCard(unittest.TestCase):
    def test_committed_card_matches_the_recorded_hash(self):
        self.assertEqual(verify_png(), CARD_SIZE)

    def test_wrong_size_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            card = Path(tmp) / "og.png"
            card.write_bytes(_png_bytes(640, 480))
            with self.assertRaises(CardError) as caught:
                verify_png(card, expected_sha256=hashlib.sha256(card.read_bytes()).hexdigest())
            self.assertIn("CARD_IHDR_INVALID", str(caught.exception))

    def test_wrong_hash_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            card = Path(tmp) / "og.png"
            card.write_bytes(_png_bytes())
            with self.assertRaises(CardError) as caught:
                verify_png(card)
            self.assertIn("CARD_HASH_MISMATCH", str(caught.exception))

    def test_not_a_png_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            card = Path(tmp) / "og.png"
            card.write_bytes(b"not a png")
            with self.assertRaises(CardError) as caught:
                verify_png(card, expected_sha256=hashlib.sha256(card.read_bytes()).hexdigest())
            self.assertIn("CARD_NOT_PNG", str(caught.exception))


class TestSocialHead(unittest.TestCase):
    HEAD = (
        "const SOCIAL_CARD_PATH = 'social/og-docs.png';\n"
        "const SOCIAL_CARD_VERSION = '1';\n"
        "const SOCIAL_CARD_ALT = 'Carbon Desktop user documentation card';\n"
    )

    def _write(self, text: str) -> Path:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        path = Path(tmp.name) / "SocialHead.astro"
        path.write_text(text, encoding="utf-8", newline="\n")
        return path

    def test_matching_head_passes(self):
        self.assertEqual(check_social_head(self._write(self.HEAD))["version"], "1")

    def test_path_mismatch_fails(self):
        with self.assertRaises(CardError) as caught:
            check_social_head(self._write(self.HEAD.replace("og-docs.png", "other.png")))
        self.assertIn("SOCIAL_HEAD_PATH_MISMATCH", str(caught.exception))

    def test_version_mismatch_fails(self):
        with self.assertRaises(CardError) as caught:
            check_social_head(
                self._write(self.HEAD.replace("SOCIAL_CARD_VERSION = '1'", "SOCIAL_CARD_VERSION = '2'"))
            )
        self.assertIn("SOCIAL_HEAD_VERSION_MISMATCH", str(caught.exception))

    def test_missing_alt_fails(self):
        with self.assertRaises(CardError) as caught:
            check_social_head(self._write(self.HEAD.replace("'Carbon Desktop user documentation card'", "''")))
        self.assertIn("SOCIAL_HEAD_ALT_MISSING", str(caught.exception))

    def test_real_head_passes(self):
        self.assertEqual(check_social_head()["path"], "social/og-docs.png")


class TestCli(unittest.TestCase):
    def test_unknown_flag_is_usage_error(self):
        self.assertEqual(main(["--nope"]), 2)

    def test_html_only_writes_the_card(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.assertEqual(main(["--html-only", "--html-dir", tmp]), 0)
            self.assertTrue((Path(tmp) / "social-card.html").is_file())


def _run_self_test() -> int:
    module = sys.modules.get(__name__)
    if module is None:
        print("generate_social_cards.py: self-test module is not importable", file=sys.stderr)
        return 1
    suite = unittest.defaultTestLoader.loadTestsFromModule(module)
    result = unittest.TextTestRunner(verbosity=1).run(suite)
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    raise SystemExit(main())
