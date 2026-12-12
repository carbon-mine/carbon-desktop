#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Check Carbon Desktop release-evidence records for completeness.

A release-promotion record lives at ``docs/release-evidence/<version>.md`` and
follows ``docs/release-evidence/_template.md``. This checker validates field
presence and shape. The optional package-entry dry run also compares local
package bytes. Neither mode resolves links, verifies approvals or checks signatures.

Usage::

    python scripts/check-release-evidence.py --self-test
    python scripts/check-release-evidence.py docs/release-evidence/0.1.0.md
    python scripts/check-release-evidence.py --directory docs/release-evidence
"""
from __future__ import annotations

import argparse
import hashlib
import re
import sys
import tempfile
import unittest
from pathlib import Path

RECORD_FORMAT = "carbon-release-evidence/1"
VERSION_RE = re.compile(r"^(?:v)?[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z][0-9A-Za-z.-]*)?$")
COMMIT_RE = re.compile(r"[0-9a-f]{40}")
SHA256_RE = re.compile(r"[0-9a-f]{64}")
DATE_RE = re.compile(r"[0-9]{4}-[0-9]{2}-[0-9]{2}")
CI_URL_RE = re.compile(r"https://github\.com/[^/\s]+/[^/\s]+/actions/runs/[0-9]+")
APPROVAL_URL_RE = re.compile(r"https://|^[A-Z][A-Z0-9_]+-[0-9]+$")
PLACEHOLDER_ANGLE_RE = re.compile(r"<[^>]*>")
PLACEHOLDER_WORD_RE = re.compile(
    r"(?i)\b(tbd|todo|placeholder|unassigned|changeme|change me|replace this|fill this in)\b"
)
EVIDENCE_PLACEHOLDER_RE = re.compile(
    r"(?i)\b(tbd|todo|placeholder|unassigned|changeme|change me|replace this|fill this in|not run|pending)\b"
)
REASON_RE = re.compile(r"(?i)\breason\s*:")

TARGETS = {
    "x86_64-pc-windows-msvc": "carbon-desktop-gpui.exe",
    "aarch64-pc-windows-msvc": "carbon-desktop-gpui.exe",
    "x86_64-unknown-linux-gnu": "carbon-desktop-gpui",
    "aarch64-unknown-linux-gnu": "carbon-desktop-gpui",
    "x86_64-apple-darwin": "carbon-desktop-gpui",
    "aarch64-apple-darwin": "carbon-desktop-gpui",
}

OWNER_ROLES = (
    "release owner",
    "legal/asset review owner",
    "engineering/dependency review owner",
    "signing/notarization owner",
    "windows qualification owner",
    "linux qualification owner",
    "macos qualification owner",
    "provider/account qualification owner",
)

ASSET_ITEMS = (
    "design-system/source-lock.json",
    "design-system/landscapes/notice.md",
    "third_party",
)

SIGNING_CHANNELS = (
    "windows authenticode",
    "linux package provenance",
    "macos notarization",
)

MANUAL_GATES = (
    "windows native hardware qualification",
    "linux native hardware qualification",
    "macos native hardware qualification",
    "provider/account gate",
    "distribution signing gate",
)


def _normalize(value):
    return " ".join(value.strip().strip("`").split()).lower()


def _plain(value):
    return value.strip().strip("`").strip()


def _cells(line):
    text = line.strip()
    if text.startswith("|"):
        text = text[1:]
    if text.endswith("|"):
        text = text[:-1]
    return [cell.strip() for cell in text.split("|")]


def _tables(section):
    """Return (header, rows) for every Markdown table in a section."""
    lines = section.splitlines()
    tables = []
    index = 0
    while index < len(lines):
        if not lines[index].strip().startswith("|"):
            index += 1
            continue
        block = []
        while index < len(lines) and lines[index].strip().startswith("|"):
            block.append(lines[index])
            index += 1
        if len(block) < 2:
            continue
        header = [_normalize(cell) for cell in _cells(block[0])]
        separator = _cells(block[1])
        if not separator or not all(re.fullmatch(r":?-{3,}:?", cell) for cell in separator):
            continue
        rows = []
        for line in block[2:]:
            row = [_plain(cell) for cell in _cells(line)]
            if row and any(row):
                rows.append(dict(zip(header, row)))
        tables.append((header, rows))
    return tables


def _sections(text):
    sections = {}
    current = None
    buffer = []
    for line in text.splitlines():
        match = re.match(r"^##\s+(.+?)\s*$", line)
        if match:
            if current is not None:
                sections[current] = "\n".join(buffer)
            current = _normalize(match.group(1))
            buffer = []
        elif current is not None:
            buffer.append(line)
    if current is not None:
        sections[current] = "\n".join(buffer)
    return sections


def _kv_table(section):
    for header, rows in _tables(section):
        if header == ["field", "value"]:
            return {_normalize(row.get("field", "")): row.get("value", "").strip() for row in rows}
    return {}


def _is_placeholder(value, evidence=False):
    if not value.strip():
        return True
    if PLACEHOLDER_ANGLE_RE.search(value):
        return True
    regex = EVIDENCE_PLACEHOLDER_RE if evidence else PLACEHOLDER_WORD_RE
    return bool(regex.search(value))


def _require(value, label, errors, evidence=False):
    if _is_placeholder(value, evidence=evidence):
        errors.append(f"{label} is missing or still a placeholder")
        return False
    return True


def _require_vocab(value, label, allowed, errors):
    if not _require(value, label, errors, evidence=True):
        return False
    if value.strip().lower() not in allowed:
        errors.append(f"{label} must be one of {', '.join(sorted(allowed))} (got {value!r})")
        return False
    return True


def _keyed_rows(rows, key, errors, label, transform=_normalize):
    keyed = {}
    for row in rows:
        name = transform(row.get(key, ""))
        if not name:
            errors.append(f"{label} has a row without {key}")
            continue
        if name in keyed:
            errors.append(f"{label} repeats {name!r}")
            continue
        keyed[name] = row
    return keyed


def _distribution_packages(sections, errors):
    """Index reviewed final packages separately from the executable rows."""
    section = sections.get("distribution packages")
    if section is None:
        return {}
    tables = _tables(section)
    if len(tables) != 1 or tables[0][0] != ["target", "artifact", "sha-256", "provenance"] or not tables[0][1]:
        errors.append("Distribution packages: expected one populated Target / Artifact / SHA-256 / Provenance table")
        return {}
    packages = {}
    for row in tables[0][1]:
        target, name, digest = row.get("target", ""), row.get("artifact", ""), row.get("sha-256", "")
        label = f"Distribution packages: {target}/{name}"
        if target not in TARGETS:
            errors.append(f"{label}: unsupported target")
        if _is_placeholder(name) or name in (".", "..") or any(c in name for c in "/\\:"):
            errors.append(f"{label}: expected a package filename")
        if name in TARGETS.values():
            errors.append(f"{label}: expected a final package, got a build executable")
        if not SHA256_RE.fullmatch(digest):
            errors.append(f"{label}: invalid SHA-256")
        _require(row.get("provenance", ""), f"{label} provenance", errors, evidence=True)
        if (target, name) in packages:
            errors.append(f"{label}: duplicate package identity")
        packages[target, name] = digest
    return packages


def check_record(path, text=None, *, package_entry=None):
    """Return a list of problems; an empty list means the record is complete."""
    path = Path(path)
    errors = []
    if text is None:
        try:
            text = path.read_text(encoding="utf-8")
        except (OSError, UnicodeError) as error:
            return [f"cannot read record: {error}"]

    name = path.name
    if not VERSION_RE.fullmatch(path.stem):
        errors.append("file name must be <version>.md with a three-part version")
    sections = _sections(text)

    required_sections = (
        "record identity",
        "owner register",
        "build artifacts",
        "asset and license review",
        "dependency and provenance review",
        "signing and provenance",
        "manual gate results",
        "known limitations",
        "approval",
    )
    for section in required_sections:
        if section not in sections:
            errors.append(f"missing section: {section.title()}")

    identity = _kv_table(sections.get("record identity", ""))
    if _normalize(identity.get("record format", "")) != RECORD_FORMAT:
        errors.append(f"Record identity: Record format must be {RECORD_FORMAT}")
    version = identity.get("version", "").strip()
    if not VERSION_RE.fullmatch(version):
        errors.append("Record identity: Version must be a three-part version")
    elif version != path.stem:
        errors.append(f"Record identity: Version {version!r} does not match file name {path.stem!r}")
    if not COMMIT_RE.fullmatch(identity.get("tested commit", "").strip()):
        errors.append("Record identity: Tested commit must be a 40-character lowercase commit SHA")
    _require(identity.get("branch or tag context", ""), "Record identity: Branch or tag context", errors)
    _require(
        identity.get("tested artifact or build command", ""),
        "Record identity: Tested artifact or build command",
        errors,
        evidence=True,
    )
    ci_url = identity.get("desktop ci gate url", "").strip()
    if not CI_URL_RE.match(ci_url):
        errors.append("Record identity: Desktop CI Gate URL must be a GitHub Actions run URL")
    _require_vocab(
        identity.get("desktop ci gate result", ""),
        "Record identity: Desktop CI Gate result",
        {"pass"},
        errors,
    )
    hold = identity.get("release hold", "").strip().lower()
    _require_vocab(hold, "Record identity: Release hold", {"held", "cleared"}, errors)

    owner_section = sections.get("owner register", "")
    owner_tables = _tables(owner_section)
    owner_rows = owner_tables[0][1] if owner_tables else []
    owners = _keyed_rows(owner_rows, "role", errors, "Owner register")
    named_owners = set()
    for role in OWNER_ROLES:
        row = owners.get(role)
        if row is None:
            errors.append(f"Owner register: missing {role}")
            continue
        owner = row.get("named owner", "").strip()
        if _require(owner, f"Owner register: {role} named owner", errors):
            if len(owner) < 3 or owner.lower() in {"name", "owner", "team", "role"}:
                errors.append(f"Owner register: {role} named owner must be a person's name")
            else:
                named_owners.add(_normalize(owner))
        _require(row.get("scope", ""), f"Owner register: {role} scope", errors)
        if not DATE_RE.fullmatch(row.get("assigned", "").strip()):
            errors.append(f"Owner register: {role} assigned must be YYYY-MM-DD")
        if not row.get("independent reviewer", "").strip():
            errors.append(f"Owner register: {role} independent reviewer must state a name or why none is assigned")

    artifact_section = sections.get("build artifacts", "")
    artifact_tables = _tables(artifact_section)
    artifact_rows = artifact_tables[0][1] if artifact_tables else []
    artifacts = _keyed_rows(artifact_rows, "target", errors, "Build artifacts")
    for target, executable in TARGETS.items():
        row = artifacts.get(_normalize(target))
        if row is None:
            errors.append(f"Build artifacts: missing target {target}")
            continue
        artifact = _plain(row.get("artifact", ""))
        if artifact != executable:
            errors.append(f"Build artifacts: {target} artifact must be {executable}")
        if not SHA256_RE.fullmatch(row.get("sha-256", "").strip()):
            errors.append(f"Build artifacts: {target} SHA-256 must be 64 lowercase hex characters")
        _require(
            row.get("provenance", ""),
            f"Build artifacts: {target} provenance",
            errors,
            evidence=True,
        )
    for target in artifacts:
        if target not in {_normalize(item) for item in TARGETS}:
            errors.append(f"Build artifacts: unexpected target {target}")

    packages = _distribution_packages(sections, errors)
    executable_hashes = {row.get("sha-256") for row in artifact_rows}
    if any(digest in executable_hashes for digest in packages.values()):
        errors.append("Distribution packages: final package SHA-256 reuses a build executable digest")

    asset_section = sections.get("asset and license review", "")
    asset_tables = _tables(asset_section)
    asset_rows = asset_tables[0][1] if asset_tables else []
    assets = _keyed_rows(
        asset_rows, "item", errors, "Asset and license review", lambda value: _normalize(value).rstrip("/")
    )
    for item in ASSET_ITEMS:
        row = assets.get(_normalize(item).rstrip("/"))
        if row is None:
            errors.append(f"Asset and license review: missing {item}")
            continue
        result = row.get("result", "").strip().lower()
        evidence = row.get("evidence", "")
        if not _require_vocab(
            result,
            f"Asset and license review: {item} result",
            {"reviewed", "not-applicable"},
            errors,
        ):
            continue
        if not _require(evidence, f"Asset and license review: {item} evidence", errors, evidence=True):
            continue
        if result == "not-applicable" and not REASON_RE.search(evidence):
            errors.append(f"Asset and license review: {item} not-applicable needs 'reason:'")

    dependency = _kv_table(sections.get("dependency and provenance review", ""))
    if not SHA256_RE.fullmatch(dependency.get("cargo.lock sha-256", "").strip()):
        errors.append("Dependency and provenance review: Cargo.lock SHA-256 must be 64 lowercase hex characters")
    _require(
        dependency.get("dependency review", ""),
        "Dependency and provenance review: Dependency review",
        errors,
        evidence=True,
    )
    _require(
        dependency.get("build-input provenance", ""),
        "Dependency and provenance review: Build-input provenance",
        errors,
        evidence=True,
    )

    signing_section = sections.get("signing and provenance", "")
    signing_tables = _tables(signing_section)
    signing_rows = signing_tables[0][1] if signing_tables else []
    channels = _keyed_rows(signing_rows, "channel", errors, "Signing and provenance")
    for channel in SIGNING_CHANNELS:
        row = channels.get(channel)
        if row is None:
            errors.append(f"Signing and provenance: missing {channel}")
            continue
        result = row.get("result", "").strip().lower()
        evidence = row.get("evidence", "")
        if not _require_vocab(
            result,
            f"Signing and provenance: {channel} result",
            {"verified", "not-applicable"},
            errors,
        ):
            continue
        if not _require(evidence, f"Signing and provenance: {channel} evidence", errors, evidence=True):
            continue
        if result == "not-applicable" and not REASON_RE.search(evidence):
            errors.append(f"Signing and provenance: {channel} not-applicable needs 'reason:'")

    manual_section = sections.get("manual gate results", "")
    manual_tables = _tables(manual_section)
    manual_rows = manual_tables[0][1] if manual_tables else []
    gates = _keyed_rows(manual_rows, "gate", errors, "Manual gate results")
    for gate in MANUAL_GATES:
        row = gates.get(gate)
        if row is None:
            errors.append(f"Manual gate results: missing {gate}")
            continue
        result = row.get("result", "").strip().lower()
        evidence = row.get("evidence", "")
        owner = row.get("owner", "").strip()
        if not _require_vocab(
            result,
            f"Manual gate results: {gate} result",
            {"pass", "not-applicable", "not-required"},
            errors,
        ):
            continue
        if not _require(evidence, f"Manual gate results: {gate} evidence", errors, evidence=True):
            continue
        if result in {"not-applicable", "not-required"} and not REASON_RE.search(evidence):
            errors.append(f"Manual gate results: {gate} {result} needs 'reason:'")
        if _require(owner, f"Manual gate results: {gate} owner", errors):
            if _normalize(owner) not in named_owners:
                errors.append(f"Manual gate results: {gate} owner must match a named owner in Owner register")

    limitations = [
        line.strip()[1:].strip()
        for line in sections.get("known limitations", "").splitlines()
        if line.strip().startswith("- ")
    ]
    if not limitations:
        errors.append("Known limitations must list at least one limitation")
    for item in limitations:
        if _is_placeholder(item):
            errors.append("Known limitations contains an empty or placeholder entry")

    approval = _kv_table(sections.get("approval", ""))
    decision = approval.get("decision", "").strip().lower()
    if not _require_vocab(
        decision,
        "Approval: Decision",
        {"approved", "withheld"},
        errors,
    ):
        decision = ""
    _require(approval.get("approver", ""), "Approval: Approver", errors)
    if not DATE_RE.fullmatch(approval.get("date", "").strip()):
        errors.append("Approval: Date must be YYYY-MM-DD")
    record = approval.get("approval record", "").strip()
    if _require(record, "Approval: Approval record", errors, evidence=True):
        if decision == "approved" and not APPROVAL_URL_RE.match(record):
            errors.append("Approval: Approval record must be a URL or Jira key when Decision is approved")
    if hold == "held" and decision not in {"withheld", ""}:
        errors.append("Approval: Decision must be withheld while Release hold is held")
    if hold == "cleared" and decision not in {"approved", ""}:
        errors.append("Approval: Decision must be approved before Release hold is cleared")
    if package_entry and not errors:
        errors.extend(_check_package_entry(version, packages, *package_entry))
    return errors


def _check_package_entry(release_version, packages, package, version, target, digest):
    """Compare transcribed entry fields and local bytes with the record's package row."""
    package = Path(package)
    if version != release_version:
        return [f"package entry version {version!r} differs from release {release_version!r}"]
    reviewed = packages.get((target, package.name))
    if reviewed is None:
        return [f"no reviewed distribution package for {target}/{package.name}"]
    if digest != reviewed:
        return ["package entry SHA-256 differs from the reviewed final package digest"]
    try:
        if not package.is_file():
            return ["expected a local regular package file"]
        actual = hashlib.sha256()
        with package.open("rb") as stream:
            for block in iter(lambda: stream.read(1024 * 1024), b""):
                actual.update(block)
    except OSError as error:
        return [f"cannot read local package: {error}"]
    if actual.hexdigest() != reviewed:
        return ["local package bytes differ from the reviewed final package digest"]
    return []


def check_directory(directory):
    directory = Path(directory)
    records = [
        path
        for path in sorted(directory.glob("*.md"))
        if not path.name.startswith("_") and path.name.lower() != "readme.md"
    ]
    if not records:
        return 0, []
    errors = []
    for path in records:
        errors.extend(f"{path}: {error}" for error in check_record(path))
    return len(records), errors


def _sample_record(version="9.9.9", hold="held", decision="withheld"):
    artifact_rows = "\n".join(
        f"| `{target}` | `{exe}` | {'a' * 64} | review: build `{target}` at the tested commit |"
        for target, exe in TARGETS.items()
    )
    owner_rows = "\n".join(
        f"| {role.title()} | Atharv Naphade | release scope | 2026-12-07 | Not assigned — reason: single maintainer |"
        for role in OWNER_ROLES
    )
    asset_rows = "\n".join(
        f"| `{item}` | reviewed | review: asset/license record for {item} |"
        for item in ASSET_ITEMS
    )
    signing_rows = "\n".join(
        f"| {channel.title()} | verified | review: provenance record for {channel} |"
        for channel in SIGNING_CHANNELS
    )
    gate_rows = "\n".join(
        f"| {gate.title()} | pass | review: recorded run for {gate} | Atharv Naphade |"
        for gate in MANUAL_GATES
    )
    return f"""# Release evidence: {version}

## Record identity

| Field | Value |
| --- | --- |
| Record format | carbon-release-evidence/1 |
| Version | {version} |
| Tested commit | {'b' * 40} |
| Branch or tag context | main at the tested commit |
| Tested artifact or build command | review: locked build at the tested commit |
| Desktop CI Gate URL | https://github.com/example/carbon/actions/runs/123456 |
| Desktop CI Gate result | pass |
| Release hold | {hold} |

## Owner register

| Role | Named owner | Scope | Assigned | Independent reviewer |
| --- | --- | --- | --- | --- |
{owner_rows}

## Build artifacts

| Target | Artifact | SHA-256 | Provenance |
| --- | --- | --- | --- |
{artifact_rows}

## Asset and license review

| Item | Result | Evidence |
| --- | --- | --- |
{asset_rows}

## Dependency and provenance review

| Field | Value |
| --- | --- |
| Cargo.lock SHA-256 | {'c' * 64} |
| Dependency review | review: Cargo.lock and dependency changes |
| Build-input provenance | review: runner image, toolchain, and build command |

## Signing and provenance

| Channel | Result | Evidence |
| --- | --- | --- |
{signing_rows}

## Manual gate results

| Gate | Result | Evidence | Owner |
| --- | --- | --- | --- |
{gate_rows}

## Known limitations

- No native macOS hardware run is recorded for this candidate.

## Approval

| Field | Value |
| --- | --- |
| Decision | {decision} |
| Approver | Atharv Naphade |
| Date | 2026-12-07 |
| Approval record | {'https://github.com/example/carbon/issues/1' if decision == 'approved' else 'release hold in force; no approval requested'} |
"""


class ReleaseEvidenceTests(unittest.TestCase):
    def write(self, name, text):
        path = Path(self.folder.name) / name
        path.write_text(text, encoding="utf-8")
        return path

    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()

    def tearDown(self):
        self.folder.cleanup()

    def test_complete_record_passes(self):
        path = self.write("9.9.9.md", _sample_record())
        self.assertEqual([], check_record(path))

    def test_shipped_template_fails(self):
        template = Path(__file__).resolve().parent.parent / "docs" / "release-evidence" / "_template.md"
        self.assertTrue(template.exists(), "the shipped template is missing")
        self.assertTrue(check_record(template), "the template must fail the checker")

    def test_cleared_hold_with_withheld_decision_fails(self):
        path = self.write("9.9.9.md", _sample_record(hold="cleared", decision="withheld"))
        self.assertTrue(any("must be approved" in error for error in check_record(path)))

    def test_cleared_hold_with_approval_passes(self):
        path = self.write("9.9.9.md", _sample_record(hold="cleared", decision="approved"))
        self.assertEqual([], check_record(path))

    def test_missing_target_fails(self):
        text = _sample_record().replace(
            "| `aarch64-apple-darwin` | `carbon-desktop-gpui` | " + "a" * 64,
            "| `x86_64-apple-darwin` | `carbon-desktop-gpui` | " + "a" * 64,
        )
        path = self.write("9.9.9.md", text)
        self.assertTrue(any("missing target aarch64-apple-darwin" in error for error in check_record(path)))

    def test_short_digest_fails(self):
        text = _sample_record().replace("a" * 64, "a" * 63, 1)
        path = self.write("9.9.9.md", text)
        self.assertTrue(any("SHA-256" in error for error in check_record(path)))

    def test_placeholder_owner_fails(self):
        text = _sample_record().replace("| Release Owner |", "| Release Owner | <name> |")
        path = self.write("9.9.9.md", text)
        self.assertTrue(any("named owner" in error for error in check_record(path)))

    def test_version_mismatch_fails(self):
        path = self.write("9.9.8.md", _sample_record(version="9.9.9"))
        self.assertTrue(any("does not match file name" in error for error in check_record(path)))

    def test_gate_without_reason_fails(self):
        text = _sample_record().replace(
            "| Windows Native Hardware Qualification | pass | review: recorded run for windows native hardware qualification |",
            "| Windows Native Hardware Qualification | not-required | no reason here |",
        )
        path = self.write("9.9.9.md", text)
        self.assertTrue(any("needs 'reason:'" in error for error in check_record(path)))

    def test_package_entry_matches_reviewed_package_bytes_on_a_held_record(self):
        package = self.write("example-installer.zip", "synthetic container")
        digest = hashlib.sha256(package.read_bytes()).hexdigest()
        target = "x86_64-pc-windows-msvc"
        section = (
            "\n## Distribution packages\n\n| Target | Artifact | SHA-256 | Provenance |\n"
            "| --- | --- | --- | --- |\n"
        )
        row = f"| {target} | {package.name} | {digest} | synthetic packaging build |\n"
        record = self.write("9.9.9.md", _sample_record() + section + row)
        entry = (package, "9.9.9", target, digest)
        self.assertEqual([], check_record(record, package_entry=entry))
        for mismatch, message in [
            ((package, "9.9.8", target, digest), "version"),
            ((package, "9.9.9", "aarch64-pc-windows-msvc", digest), "no reviewed"),
            ((package.with_name("renamed.zip"), "9.9.9", target, digest), "no reviewed"),
            ((package, "9.9.9", target, "a" * 64), "entry SHA-256"),
        ]:
            with self.subTest(entry=mismatch):
                self.assertIn(message, " ".join(check_record(record, package_entry=mismatch)))
        package.write_bytes(b"other build")
        self.assertIn("local package bytes", " ".join(check_record(record, package_entry=entry)))
        package.unlink()
        self.assertIn("local regular package", " ".join(check_record(record, package_entry=entry)))
        for extra, message in [
            ("", "no reviewed"),
            (section + row + row, "duplicate package identity"),
            (section + row.replace(digest, "a" * 64), "executable digest"),
            (section + row.replace(package.name, "../other.zip"), "package filename"),
            (section + row.replace("synthetic packaging build", "<reference>"), "provenance"),
        ]:
            with self.subTest(record=message):
                self.assertIn(message, " ".join(check_record(record, _sample_record() + extra, package_entry=entry)))

    def test_directory_scan_skips_template_and_readme(self):
        directory = Path(self.folder.name) / "records"
        directory.mkdir()
        (directory / "_template.md").write_text("# empty\n", encoding="utf-8")
        (directory / "README.md").write_text("# notes\n", encoding="utf-8")
        (directory / "9.9.9.md").write_text(_sample_record(), encoding="utf-8")
        count, errors = check_directory(directory)
        self.assertEqual(1, count)
        self.assertEqual([], errors)


def main(argv=None):
    parser = argparse.ArgumentParser(description="Check release-evidence records")
    parser.add_argument("record", nargs="?", help="record file to check")
    parser.add_argument("--directory", help="check every <version>.md record in a directory")
    parser.add_argument("--self-test", action="store_true", help="run the focused unittest suite")
    parser.add_argument("--package-entry", nargs=4, metavar=("FILE", "VERSION", "TARGET", "SHA256"),
                        help="dry-run a proposed entry against local package bytes and a release record")
    args = parser.parse_args(argv)

    if args.package_entry:
        if not args.record or args.directory or args.self_test:
            parser.error("--package-entry requires one release record and no other mode")
        errors = check_record(args.record, package_entry=args.package_entry)
        for error in errors:
            print(error, file=sys.stderr)
        if errors:
            return 1
        print("MATCH: local package and proposed entry agree with the record (offline dry run only)")
        return 0
    if args.self_test:
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(ReleaseEvidenceTests)
        result = unittest.TextTestRunner(verbosity=2).run(suite)
        return 0 if result.wasSuccessful() else 1
    if args.directory:
        count, errors = check_directory(args.directory)
        if not count:
            print(f"No candidate records in {args.directory}")
            return 0
        for error in errors:
            print(error, file=sys.stderr)
        if errors:
            print(f"FAIL: {count} record(s) checked, {len(errors)} problem(s)", file=sys.stderr)
            return 1
        print(f"PASS: {count} record(s) checked")
        return 0
    if args.record:
        errors = check_record(args.record)
        for error in errors:
            print(f"{args.record}: {error}", file=sys.stderr)
        if errors:
            print(f"FAIL: {args.record} ({len(errors)} problem(s))", file=sys.stderr)
            return 1
        print(f"PASS: {args.record}")
        return 0
    parser.error("provide a record, --directory, or --self-test")
    return 2


if __name__ == "__main__":
    sys.exit(main())
