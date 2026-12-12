#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Static WCAG contrast witness for the Carbon Desktop GPUI glass controls.

Why this exists
---------------
``crates/gpui-launcher/src/theme.rs`` tests opaque palette pairs with WCAG 2.2
relative luminance. The translucent glass action and the frosted Home shelf are
excluded there because their composited color depends on the backdrop
(``docs/gpui-accessibility.md``, "Contrast"). This checker bounds that backdrop:
the shelf tint is composited over pure black and pure white, which bracket every
possible scene, and each pair is evaluated against both extremes. The worse
ratio is reported.

Honesty rules
-------------
* Alpha is composited in sRGB, exactly as ``crates/gpui-launcher/src/home.rs``
  composites the shelf. It is never discarded.
* A translucent foreground is composited over its background before measuring.
* The glass border is measured against the shelf outside the control. If the
  fill is painted beneath the border, the true ratio is slightly lower, so the
  border ratio here is an upper bound. A failure at the upper bound is
  conclusive; a pass would need native confirmation.
* Opaque roles resolve from ``design-system/workspace.css``; only translucent
  GPUI literals are duplicated in the fixture, each with a ``source`` entry that
  ``--check-sources`` verifies against the file and line.
* Known gaps are recorded as ``expect: "fail"``. A gap that starts passing, or
  a passing pair that regresses, both exit non-zero until the fixture is
  updated deliberately. Nothing is skipped: a missing token, malformed color,
  unknown theme or unreadable source is an error.

Usage::

    python scripts/check-gpui-contrast.py --self-test
    python scripts/check-gpui-contrast.py --fixture scripts/fixtures/gpui-contrast.json
    python scripts/check-gpui-contrast.py --fixture scripts/fixtures/gpui-contrast.json --check-sources
    python scripts/check-gpui-contrast.py --fixture scripts/fixtures/gpui-contrast.json --strict
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TOKENS = Path("design-system/workspace.css")
DEFAULT_FIXTURE = Path("scripts/fixtures/gpui-contrast.json")

HEX = re.compile(r"^#([0-9a-fA-F]{6})([0-9a-fA-F]{2})?$")
BLOCK = re.compile(r"^(:root(?:\[[^\]]+\])?)\s*\{\s*$")
DECL = re.compile(r"^(--desktop-[a-z0-9-]+):\s*([^;]+);\s*$")
LIGHT_BLOCK = ":root"
DARK_BLOCK = ':root[data-carbon-theme="dark"]'

# Declarations in the color blocks that are not colors. A new non-color token
# must be classified here deliberately instead of being silently ignored.
NON_COLOR_ROLES = {"ui-font", "code-font", "radius-control", "radius-surface"}

# A passing pair closer than this to its minimum is reported for review.
REVIEW_MARGIN = 0.1

Color = tuple[float, float, float, float]


class WitnessError(Exception):
    """A malformed fixture, token or source that prevents measurement."""


def parse_color(value: str) -> Color:
    match = HEX.match(value)
    if not match:
        raise WitnessError(f"not a hex color: {value!r}")
    rgb = int(match.group(1), 16)
    alpha = int(match.group(2), 16) if match.group(2) else 255
    return (
        float((rgb >> 16) & 255),
        float((rgb >> 8) & 255),
        float(rgb & 255),
        float(alpha),
    )


def parse_tokens(css: str) -> dict[str, dict[str, Color]]:
    """Parse the light root and dark theme blocks of workspace.css.

    Any ``--desktop-*`` declaration in those blocks must be either a valid
    color or an explicitly classified non-color role. Missing or malformed
    tokens are errors, never skips.
    """
    themes: dict[str, dict[str, Color]] = {LIGHT_BLOCK: {}, DARK_BLOCK: {}}
    current: str | None = None
    for number, line in enumerate(css.splitlines(), start=1):
        stripped = line.strip()
        block = BLOCK.match(stripped)
        if block:
            current = block.group(1) if block.group(1) in themes else None
            continue
        if stripped == "}":
            current = None
            continue
        if current is None:
            continue
        decl = DECL.match(stripped)
        if not decl:
            continue
        role, value = decl.group(1)[len("--desktop-") :], decl.group(2).strip()
        if HEX.match(value):
            themes[current][role] = parse_color(value)
        elif role not in NON_COLOR_ROLES:
            raise WitnessError(
                f"{TOKENS}:{number}: {decl.group(1)} is neither a hex color nor a "
                f"classified non-color role: {value!r}"
            )
    for selector, tokens in themes.items():
        if not tokens:
            raise WitnessError(f"{TOKENS}: no --desktop-* tokens found in {selector}")
    return {"light": themes[LIGHT_BLOCK], "dark": themes[DARK_BLOCK]}


def composite(foreground: Color, background: Color) -> Color:
    """Composite in sRGB, matching crates/gpui-launcher/src/home.rs."""
    alpha = foreground[3] / 255.0
    return (
        foreground[0] * alpha + background[0] * (1.0 - alpha),
        foreground[1] * alpha + background[1] * (1.0 - alpha),
        foreground[2] * alpha + background[2] * (1.0 - alpha),
        255.0,
    )


def luminance(color: Color) -> float:
    def linear(channel: float) -> float:
        value = channel / 255.0
        return value / 12.92 if value <= 0.04045 else ((value + 0.055) / 1.055) ** 2.4

    return 0.2126 * linear(color[0]) + 0.7152 * linear(color[1]) + 0.0722 * linear(color[2])


def contrast(foreground: Color, background: Color) -> float:
    first, second = luminance(foreground), luminance(background)
    lighter, darker = max(first, second), min(first, second)
    return (lighter + 0.05) / (darker + 0.05)


def resolve(spec: str, theme: dict[str, Color]) -> Color:
    if spec.startswith("#"):
        return parse_color(spec)
    if spec in theme:
        return theme[spec]
    raise WitnessError(
        f"unknown token {spec!r}; available: {', '.join(sorted(theme))}"
    )


def load_fixture(path: Path) -> dict:
    try:
        fixture = json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError as error:
        raise WitnessError(f"fixture not found: {path}") from error
    except json.JSONDecodeError as error:
        raise WitnessError(f"{path}: invalid JSON: {error}") from error
    for key in ("minimums", "backdrops", "pairs"):
        if key not in fixture:
            raise WitnessError(f"{path}: missing {key!r}")
    seen = set()
    for pair in fixture["pairs"]:
        for key in ("id", "theme", "fg", "bg", "min", "expect"):
            if key not in pair:
                raise WitnessError(f"{path}: pair {pair.get('id', '?')!r} is missing {key!r}")
        if pair["theme"] not in fixture["backdrops"]:
            raise WitnessError(f"{path}: pair {pair['id']!r} has unknown theme {pair['theme']!r}")
        if pair["min"] not in fixture["minimums"]:
            raise WitnessError(f"{path}: pair {pair['id']!r} has unknown minimum {pair['min']!r}")
        if pair["expect"] not in ("pass", "fail"):
            raise WitnessError(f"{path}: pair {pair['id']!r} has unknown expectation {pair['expect']!r}")
        key = (pair["theme"], pair["id"])
        if key in seen:
            raise WitnessError(f"{path}: duplicate pair {key!r}")
        seen.add(key)
    return fixture


def shelves_for(theme: dict[str, Color], backdrop: dict) -> list[Color]:
    tint = resolve(backdrop["shelf_tint"], theme)
    return [composite(tint, parse_color(scene)) for scene in backdrop["scenes"]]


def row_ratio(pair: dict, theme: dict[str, Color], shelves: list[Color]) -> float:
    foreground = resolve(pair["fg"], theme)
    backgrounds = shelves if pair["bg"] == "shelf" else [resolve(pair["bg"], theme)]
    ratios = []
    for background in backgrounds:
        drawn = composite(foreground, background) if foreground[3] < 255 else foreground
        ratios.append(contrast(drawn, background))
    return min(ratios)


def evaluate(
    fixture: dict, themes: dict[str, dict[str, Color]], strict: bool = False
) -> list[dict]:
    minimums = fixture["minimums"]
    rows = []
    for theme_name in ("light", "dark"):
        theme = themes[theme_name]
        shelves = shelves_for(theme, fixture["backdrops"][theme_name])
        for pair in fixture["pairs"]:
            if pair["theme"] != theme_name:
                continue
            ratio = row_ratio(pair, theme, shelves)
            minimum = minimums[pair["min"]]
            status = "pass" if ratio >= minimum else "FAIL"
            expected = "pass" if strict else pair["expect"]
            rows.append(
                {
                    "theme": theme_name,
                    "id": pair["id"],
                    "ratio": ratio,
                    "minimum": minimum,
                    "expected": expected,
                    "status": status,
                    "ok": status.lower() == expected,
                }
            )
    return rows


def print_rows(rows: list[dict]) -> None:
    for row in rows:
        note = ""
        if not row["ok"]:
            note = "UNEXPECTED"
        elif row["status"] == "pass" and row["ratio"] - row["minimum"] < REVIEW_MARGIN:
            note = "review (thin margin)"
        else:
            note = "ok"
        print(
            f"{row['theme']:5s} {row['id']:28s} {row['ratio']:5.2f}:1 "
            f"min {row['minimum']:3.1f} expect {row['expected']:4s} "
            f"{row['status']:4s} {note}"
        )


def check_sources(fixture: dict) -> None:
    """Verify every duplicated literal still appears at its recorded line."""
    entries = []
    for theme_name, backdrop in fixture["backdrops"].items():
        entries.append((f"{theme_name} shelf tint", backdrop.get("source")))
    for pair in fixture["pairs"]:
        # Only duplicated literals carry a source; opaque roles resolve from
        # workspace.css and must not repeat a color value in the fixture.
        if pair.get("source") is not None:
            entries.append((f"{pair['theme']}:{pair['id']}", pair["source"]))
        elif pair["fg"].startswith("#"):
            raise WitnessError(f"{pair['theme']}:{pair['id']}: literal fg without a source entry")
    for label, source in entries:
        path = ROOT / source["path"]
        if not path.is_file():
            raise WitnessError(f"{label}: source file not found: {source['path']}")
        lines = path.read_text(encoding="utf-8").splitlines()
        line_number = source["line"]
        if not 1 <= line_number <= len(lines):
            raise WitnessError(
                f"{label}: line {line_number} is outside {source['path']} "
                f"({len(lines)} lines)"
            )
        if source["literal"].lower() not in lines[line_number - 1].lower():
            raise WitnessError(
                f"{label}: {source['literal']} is not on {source['path']}:{line_number}; "
                f"the source moved or the fixture is stale"
            )
    print(f"check-sources: ok ({len(entries)} literals)")


def self_test(fixture_path: Path) -> int:
    # 1. WCAG math anchor.
    anchor = contrast(parse_color("#000000"), parse_color("#ffffff"))
    assert abs(anchor - 21.0) < 0.01, f"black on white is {anchor:.2f}:1, expected 21:1"
    # 2. Identity.
    assert contrast(parse_color("#777777"), parse_color("#777777")) == 1.0
    # 3. Alpha is composited, not discarded.
    backdrop = parse_color("#262626")
    translucent = composite(parse_color("#ffffff24"), backdrop)
    assert contrast(translucent, backdrop) < 3.0, "translucent white should not reach 3:1"
    assert contrast(parse_color("#ffffff"), backdrop) > 3.0, "opaque white should exceed 3:1"
    # 4. The fixture path can fail: a mutated token must be detected, and the
    #    unmutated fixture must match its recorded expectations (positive control).
    themes = parse_tokens((ROOT / TOKENS).read_text(encoding="utf-8"))
    fixture = load_fixture(fixture_path)
    baseline = evaluate(fixture, themes)
    unexpected = [row for row in baseline if not row["ok"]]
    assert not unexpected, (
        "fixture baseline is not clean; update the known-gap entries deliberately: "
        + ", ".join(f"{row['theme']}:{row['id']}={row['status']}" for row in unexpected)
    )
    mutated = {name: dict(tokens) for name, tokens in themes.items()}
    mutated["light"]["control-line"] = parse_color("#dedede")
    changed = evaluate(fixture, mutated)
    assert any(
        row["id"] == "compact-hover-boundary" and not row["ok"] for row in changed
    ), "a mutated control-line token was not detected"
    print(
        "self-test: ok (21:1 anchor, identity anchor, alpha-sensitive composite, "
        "fixture mutation detected, fixture baseline clean)"
    )
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--fixture", type=Path)
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--check-sources", action="store_true")
    parser.add_argument(
        "--strict",
        action="store_true",
        help="require every pair to pass, ignoring recorded known gaps",
    )
    args = parser.parse_args()
    try:
        if args.self_test:
            return self_test(args.fixture or ROOT / DEFAULT_FIXTURE)
        if args.fixture is None:
            parser.error("--fixture is required unless --self-test is used")
        fixture = load_fixture(args.fixture)
        themes = parse_tokens((ROOT / TOKENS).read_text(encoding="utf-8"))
        if args.check_sources:
            check_sources(fixture)
        rows = evaluate(fixture, themes, strict=args.strict)
        print_rows(rows)
        failures = [row for row in rows if not row["ok"]]
        if failures:
            print(
                f"contrast witness: {len(failures)} unexpected row(s): "
                + ", ".join(f"{row['theme']}:{row['id']}" for row in failures)
            )
            return 1
        print(f"contrast witness: ok ({len(rows)} rows)")
        return 0
    except WitnessError as error:
        print(f"error: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
