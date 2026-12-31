#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Check the CDESK-74 regression matrix.

The matrix in ``docs/regression-matrix.md`` maps each acceptance criterion to
named tests. This checker fails when a mapped test name or file disappears,
when a required criterion has no row, or when a row names an unknown crate or
CI job.

Usage::

    python scripts/check-regression-matrix.py
    python scripts/check-regression-matrix.py --self-test
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MATRIX = Path("docs/regression-matrix.md")
WORKFLOW = Path(".github/workflows/desktop-ci.yml")

HEADERS = (
    "Criterion",
    "Test",
    "Crate",
    "CI job",
    "Last verified SHA",
    "Hardware-gated",
)

CRITERIA = {
    "two-accounts": "two accounts",
    "revocation": "revocation",
    "setup-cancellation": "setup cancellation",
    "repair": "repair",
    "contention": "contention",
    "tampered-content": "tampered content",
    "interrupted-updates": "interrupted updates",
    "lease-recovery": "lease recovery",
    "supervisor-descendants": "supervisor descendants",
}

TEST_RE = re.compile(r"^((?:crates/|src-tauri/src/)[A-Za-z0-9_./-]+\.rs)::([A-Za-z0-9_]+)$")
NATIVE_RE = re.compile(r"^native:(scripts/[A-Za-z0-9_./-]+\.(?:py|sh|ps1))$")
SHA_RE = re.compile(r"^[0-9a-f]{40}$")
HARDWARE_RE = re.compile(r"^Native .+\(.+\)$")


class MatrixError(Exception):
    """A malformed matrix that prevents validation."""


def split_row(line: str) -> list[str]:
    return [cell.strip() for cell in line.strip().strip("|").split("|")]


def parse_rows(text: str) -> list[dict[str, str]]:
    lines = text.splitlines()
    header_index = None
    for index, line in enumerate(lines):
        if line.strip().startswith("| Criterion |"):
            header_index = index
            break
    if header_index is None:
        raise MatrixError("matrix table header not found")

    headers = tuple(split_row(lines[header_index]))
    if headers != HEADERS:
        raise MatrixError(
            "unexpected header: expected "
            + " | ".join(HEADERS)
            + ", found "
            + " | ".join(headers)
        )

    rows: list[dict[str, str]] = []
    for line in lines[header_index + 1 :]:
        if not line.strip().startswith("|"):
            break
        if set(line.strip()) <= set("|-: "):
            continue
        cells = split_row(line)
        if len(cells) != len(HEADERS):
            raise MatrixError(
                f"row has {len(cells)} cells, expected {len(HEADERS)}: {line.strip()}"
            )
        rows.append(dict(zip(HEADERS, cells)))
    if not rows:
        raise MatrixError("matrix table has no rows")
    return rows


def crate_packages(root: Path, errors: list[str]) -> dict[str, str]:
    packages: dict[str, str] = {}
    manifests = sorted((root / "crates").glob("*/Cargo.toml"))
    for cargo in [*manifests, root / "src-tauri" / "Cargo.toml"]:
        match = re.search(r'^name\s*=\s*"([^"]+)"', cargo.read_text(encoding="utf-8"), re.M)
        if not match:
            errors.append(f"could not read a package name from {cargo}")
            continue
        packages[cargo.parent.name] = match.group(1)
    return packages


def allowed_jobs(root: Path, errors: list[str]) -> set[str]:
    try:
        workflow = (root / WORKFLOW).read_text(encoding="utf-8")
    except OSError as error:
        errors.append(f"cannot read {WORKFLOW}: {error}")
        return {"All six"}
    platforms = re.findall(r"^\s*-\s*platform:\s*(.+?)\s*$", workflow, re.M)
    if not platforms:
        errors.append(f"{WORKFLOW} has no platform matrix")
    return {"All six", "Native Linux host"} | {
        f"Build and test ({platform})" for platform in platforms
    }


def has_named_test(path: Path, name: str) -> bool:
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except OSError:
        return False
    function = re.compile(
        r"^\s*(?:pub\s+)?(?:async\s+)?fn\s+" + re.escape(name) + r"\s*\("
    )
    for index, line in enumerate(lines):
        if not function.match(line):
            continue
        attributes: list[str] = []
        previous = index - 1
        while previous >= 0:
            stripped = lines[previous].strip()
            if not stripped or stripped.startswith("#[") or stripped.startswith("//"):
                attributes.append(stripped)
                previous -= 1
                continue
            break
        if any(
            attribute.startswith("#[test]")
            or attribute.startswith("#[tokio::test]")
            for attribute in attributes
        ):
            return True
    return False


def validate(root: Path, text: str) -> list[str]:
    errors: list[str] = []
    try:
        rows = parse_rows(text)
    except MatrixError as error:
        return [str(error)]

    packages = crate_packages(root, errors)
    jobs = allowed_jobs(root, errors)
    seen_criteria: set[str] = set()

    for row in rows:
        criterion = row["Criterion"].strip("` ")
        if criterion not in CRITERIA:
            errors.append(f"unknown criterion: {criterion!r}")
        else:
            seen_criteria.add(criterion)

        test = row["Test"].strip()
        for entry in (part.strip().strip("` ") for part in test.split("<br>")):
            native = NATIVE_RE.match(entry)
            mapping = TEST_RE.match(entry)
            if native:
                path = root / native.group(1)
                if not path.is_file():
                    errors.append(f"{criterion}: native fixture does not exist: {entry}")
                if row["Hardware-gated"] == "No":
                    errors.append(f"{criterion}: native fixture must be hardware-gated: {entry}")
            elif mapping:
                path = root / mapping.group(1)
                name = mapping.group(2)
                if not path.is_file():
                    errors.append(f"{criterion}: mapped file does not exist: {entry}")
                elif not has_named_test(path, name):
                    errors.append(f"{criterion}: mapped test was not found: {entry}")
                parts = Path(mapping.group(1)).parts
                if len(parts) < 3 or ".." in parts:
                    errors.append(f"{criterion}: invalid workspace test path: {entry}")
                else:
                    expected = packages.get(parts[1] if parts[0] == "crates" else parts[0])
                    if expected is None:
                        errors.append(f"{criterion}: unknown package for {entry}")
                    elif row["Crate"] != expected:
                        errors.append(
                            f"{criterion}: crate {row['Crate']!r} does not own {entry}; "
                            f"expected {expected!r}"
                        )
            else:
                errors.append(f"{criterion}: malformed test reference: {entry!r}")

        job_cell = row["CI job"].strip()
        if not job_cell:
            errors.append(f"{criterion}: empty CI job")
        for job in (part.strip() for part in job_cell.split("<br>")):
            if job not in jobs:
                errors.append(f"{criterion}: unknown CI job: {job!r}")

        sha = row["Last verified SHA"].strip()
        if sha != "Pending" and not SHA_RE.match(sha):
            errors.append(
                f"{criterion}: last verified SHA must be Pending or 40 lowercase hex: {sha!r}"
            )

        hardware = row["Hardware-gated"].strip()
        if hardware != "No" and not HARDWARE_RE.match(hardware):
            errors.append(
                f"{criterion}: hardware gate must be No or "
                f"'Native ... (reason)': {hardware!r}"
            )

    missing = sorted(set(CRITERIA) - seen_criteria)
    for criterion in missing:
        errors.append(f"required criterion has no row: {criterion}")

    return errors


def self_test(root: Path) -> int:
    text = (root / MATRIX).read_text(encoding="utf-8")

    errors = validate(root, text)
    if errors:
        print("self-test: the checked-in matrix is invalid", file=sys.stderr)
        for error in errors:
            print(f"  {error}", file=sys.stderr)
        return 1

    broken = text.replace(
        "two_accounts_restore_switch_rotate_and_remove_independently",
        "missing_regression_matrix_test",
        1,
    )
    if broken == text:
        print("self-test: could not create a missing-test case", file=sys.stderr)
        return 1
    errors = validate(root, broken)
    if not any("missing_regression_matrix_test" in error for error in errors):
        print("self-test: a missing test name was not rejected", file=sys.stderr)
        return 1

    broken = re.sub(r"\| repair \|", "| repair-unknown |", text, count=1)
    errors = validate(root, broken)
    if not any("unknown criterion" in error for error in errors):
        print("self-test: an unknown criterion was not rejected", file=sys.stderr)
        return 1

    broken = text.replace("| Pending |", "| not-a-sha |", 1)
    errors = validate(root, broken)
    if not any("last verified SHA" in error for error in errors):
        print("self-test: an invalid SHA was not rejected", file=sys.stderr)
        return 1

    print("self-test: ok")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="run the checker against the checked-in matrix and known-bad mutations",
    )
    arguments = parser.parse_args()

    if arguments.self_test:
        return self_test(ROOT)

    try:
        text = (ROOT / MATRIX).read_text(encoding="utf-8")
    except OSError as error:
        print(f"error: cannot read {MATRIX}: {error}", file=sys.stderr)
        return 1

    errors = validate(ROOT, text)
    for error in errors:
        print(f"error: {error}", file=sys.stderr)
    if errors:
        return 1

    rows = parse_rows(text)
    criteria = {row["Criterion"] for row in rows}
    print(f"regression matrix ok: {len(rows)} rows, {len(criteria)} criteria")
    return 0


if __name__ == "__main__":
    sys.exit(main())
