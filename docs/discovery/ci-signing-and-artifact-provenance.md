<!-- SPDX-License-Identifier: MPL-2.0 -->
# CI signing and artifact provenance (CDESK-74, CDESK-76)

**Status:** Documentation-only discovery/checklist deliverable. No Cargo, build, game,
signing, notarization or release run was performed for this document. Every signing,
notarization, physical-hardware and provider qualification cell below is
`Pending (Not Run)` / externally gated. This record defines the evidence contract; it does
not claim that any artifact exists, was signed, or was promoted.

**Base:** `a0187f08f45a2173eb649ed628ec28f49d9e85ab` (`origin/main`, branch
`codex/cdesk74-76-docs`).

**Issue anchors (read live):** [CDESK-74](https://carbonpanel.atlassian.net/browse/CDESK-74)
description and comments `12819`, `13495`;
[CDESK-76](https://carbonpanel.atlassian.net/browse/CDESK-76) description and comments
`12918`, `13099`, `13209`, `13354`, `13496`. Document anchors:
[Desktop CI](../ci.md), [Release promotion gates](../release-gates.md), and
[the A/B update qualification matrix](../ab-update-qualification-matrix.md) for the
existing `Pending (Not Run)` convention.

## Scope and non-goals

In scope:

- The provenance record required to connect a distributable desktop artifact to an exact
  tested commit and a green **Desktop CI Gate**.
- SHA-256 checksum discipline and what a checksum does and does not establish.
- A release-gate verification checklist with explicit hosts, owners and status values.
- A hard separation between hosted CI build evidence and native hardware / signing-identity
  qualification, as required by CDESK-74 and CDESK-76.

Out of scope:

- No Rust, Cargo, lockfile, workflow YAML, protection-rule or release change.
- No execution of any check. No hosted run, local build, WSL check, native play, hardware
  qualification or provider entitlement check is claimed here.
- No signing key, notarization credential, timestamp authority or distribution-channel
  access. No unsigned development bundle is treated as a release artifact.
- No Jira state transition, no PR merge and no release publication. Merge into `main` is not
  promotion ([release-gates.md:38-45](../release-gates.md)).

## What hosted CI actually establishes

The current workflow ([desktop-ci.yml](../../.github/workflows/desktop-ci.yml)) is build,
test and lint evidence only. It does **not** build, sign, notarize, checksum or publish a
distributable.

| Hosted check | Evidence it gives | What it does not give |
| --- | --- | --- |
| Six native platform jobs (Windows x64/ARM64, Linux x64/ARM64, macOS Intel/Apple Silicon) | Locked workspace build, tests, formatting/Clippy, design seed and `Cargo.lock` consistency ([ci.md:7-16](../ci.md)) | Release artifact, installer, or platform distribution identity |
| **Desktop CI Gate** ([desktop-ci.yml:229-244](../../.github/workflows/desktop-ci.yml)) | Single required aggregate check; all six jobs must succeed ([release-gates.md:9](../release-gates.md)) | Qualification of a different SHA, or release promotion |
| Windows x64 disposable-library first-frame and accessibility probe | Smoke behaviour on a hosted runner; accessibility evidence uploaded only on failure ([desktop-ci.yml:186-209](../../.github/workflows/desktop-ci.yml)) | Physical display, GPU, driver or gameplay qualification |
| Pinned build inputs | SHA-pinned Actions and a SHA-256-verified Windows ARM64 fixture JDK archive ([desktop-ci.yml:83-112](../../.github/workflows/desktop-ci.yml)) | Authenticity of any output artifact; that hash covers a build *input* only |
| Least-privilege workflow permissions | `contents: read` on Desktop CI and empty permissions on the required gate; the screenshot workflow's `id-token: write` is scoped to Pages publication | Any signing authority or entitlement to publish a release |

CDESK-76 makes action provenance part of the discipline: pin every action to a full commit
SHA, verify upstream tag provenance and input compatibility, and keep least-privilege
permissions (comment `12918`). The same discipline applies to any future signing or
notarization tool: pin it, record its provenance, and review the workflow diff on the PR.
CDESK-76 run-reliability observations (comment `12932` decode ready timeout, `13099`
rustup DNS failure and the narrow retry, `13158` unexplained macOS cancellation, `13209`
runner saturation with zero attributable flakes, `13354`/`13394` unqualified Windows decode
failure) are datapoints only. None establishes a root cause, a hardware result, or a
release-ready build; do not widen permissions or relax assertions to absorb a flake.

CDESK-74 supplies the fixture discipline: deterministic, network-independent inputs with
no live provider credentials or player data in CI (comment `13495`). Those fixture digests
are build-input evidence. They do not substitute for artifact checksums or for the native
Linux supervision matrix and packaged smoke checks, which remain `Pending (Not Run)`
because this account has no such hosts (comment `12819`).

## Artifact identity and provenance contract

A release artifact cannot be identified by "the build passed" alone. A promotion record
must bind the following fields to one exact artifact, and the binding must be reproducible
from the inputs named here:

| Field | Required record | Source class |
| --- | --- | --- |
| Tested commit | Exact commit SHA, branch/tag context, and the build command used for that SHA | CI-observable |
| Green required CI | **Desktop CI Gate** result and run URL for that same SHA; a green PR run is not a substitute | CI-observable |
| Build inputs | Pinned toolchain, pinned Actions, `Cargo.lock`, design seed digest, target triple and native runner label for each platform | CI-observable |
| Artifact identity | Filename, version, platform/architecture, build flavor, and the immutable byte blob the checksum covers | Contract only |
| Checksum | Algorithm label (`SHA-256`), hex digest, byte count, and where the authoritative manifest is stored | Contract only |
| Signature | Signing identity, certificate chain/validity, timestamp, signature verification command and result | Externally gated |
| Notarization | Provider, submission ID, staple/ticket validation result where the channel requires it | Externally gated |
| Reproduction | Command and environment that would regenerate byte-identical output, or a recorded reason why bit-for-bit reproduction is not expected | Contract only |
| Approval | Named release owner and manual gate registry entries satisfied for the claims being made | Externally gated |

A Git commit SHA authenticates source history, not the bytes of a downloaded installer.
A SHA-256 digest gives integrity against corruption, not authenticity against an attacker
who can replace both the file and the manifest. Authenticity comes from a verified
signature/notarization chain delivered through an authenticated channel; the checksum binds
that chain to the exact bytes. Record both, never one in place of the other.

## Checksums

1. Compute `SHA-256` over the exact distributable bytes (installer, archive or bundle), not
   over a directory listing, a source tree, or a development build output.
2. Publish a manifest with one line per artifact containing algorithm, digest, byte count
   and filename. Keep the manifest with the release evidence for the tested SHA, and serve
   it over the same authenticated channel as the artifact.
3. Independently recompute the digest on a machine that did not produce the artifact, and
   record the tool, host and result. A digest copied from the build job is not independent
   verification.
4. Compare the manifest digest with the digest covered by the signature/notarization
   record. A signed manifest that names different bytes does not cover the artifact.
5. Keep fixture, JDK and design-seed digests in their own build-input section. Reusing a
   build-input hash as release-artifact evidence is a false equivalence.
6. Do not put credentials, tokens, private keys, personal libraries, player data or game
   downloads into a manifest or release record ([release-gates.md:38-45](../release-gates.md)).

## Signing and notarization by distribution channel

All rows are `Pending (Not Run)` / externally gated: there is no distributable, signing
identity or notarization credential in this docs slice. Verification commands below are the
shape of evidence to attach when a channel is chosen, not evidence that they were run.

| Channel | Required provenance evidence | Verification shape | Status |
| --- | --- | --- | --- |
| Windows installer/app | Authenticode signature from the approved identity, valid chain, timestamp, and digest of the exact signed file | Verify signature and chain on a clean Windows host; compare its digest to the manifest | Pending (Not Run) / externally gated |
| macOS app | Approved Developer ID signature plus notarization for the channel; staple/ticket validation where applicable | Verify code signature and notarization staple/ticket on a clean macOS host; compare digest | Pending (Not Run) / externally gated |
| Linux packages/archives | Channel-appropriate repository or detached signature, or a checksum delivered through an authenticated channel | Verify signature/checksum on a clean Linux host; compare digest | Pending (Not Run) / externally gated |
| Local development build | Unsigned by design | Not a release artifact; never promote or relabel | Not claimed |

Signing identity qualification is separate from signature verification: the identity must be
approved for the channel and its key/credential handling reviewed before any signature is
trusted. Hosting a signed file or reporting a green CI run does not qualify that identity.

## Release-gate verification checklist

Complete every applicable row before claiming a release-ready artifact. Statuses below are
the state of **this document**, not of a promotion record. Owners are placeholders from
[release-gates.md:17-24](../release-gates.md) until a named owner is assigned.

| # | Check | Evidence to attach | Owner | Status |
| --- | --- | --- | --- | --- |
| 1 | Exact tested commit and artifact build command | SHA, branch/tag, command, artifact filename | Release owner | Pending (Not Run) |
| 2 | Green required CI for that SHA | **Desktop CI Gate** run URL for the exact SHA, all six platform jobs green | Release owner | Pending (Not Run) |
| 3 | Asset and license review | `design-system/source-lock.json`, landscape `NOTICE.md`, `third_party/` review record | Legal/review owner | Pending (Not Run) |
| 4 | Dependency and build-input provenance | `Cargo.lock` review, action pins, pinned toolchain, fixture digests | Engineering owner | Pending (Not Run) |
| 5 | Artifact checksum manifest | Algorithm, per-artifact SHA-256, byte count, independent recomputation record | Release/signing owner | Pending (Not Run) |
| 6 | Signature and notarization for the exact artifact | Identity, chain, timestamp, notary ticket/staple, verification transcript | Release/signing owner | Pending (Not Run) / externally gated |
| 7 | Native hardware qualification for each claimed platform | Physical host, tested SHA, OS/driver/GPU details, result, limitations | Platform/provider owner | Pending (Not Run) / externally gated |
| 8 | Provider/account qualification for each entitlement claim | Entitled test profile, redacted evidence, tested SHA | Provider qualification owner | Pending (Not Run) / externally gated |
| 9 | CI prohibition review | No publish, no private inputs, no gameplay claim from hosted results | Reviewers | Pending (Not Run) |
| 10 | Separate owner promotion approval | Named owner decision after all applicable rows are complete | Release owner | Pending (Not Run) |

Rows 1-4 and 9 are CI-observable or document-reviewable. Rows 5-8 and 10 require evidence
produced outside this repository slice and stay externally gated. Missing evidence in any
applicable row blocks promotion; an empty row must not be read as a pass.

## Hosted checks versus qualification

| Question | Hosted CI can answer | Requires external qualification |
| --- | --- | --- |
| Does the locked workspace build, test and lint on six native targets? | Yes, via the six jobs and **Desktop CI Gate** | No |
| Did the exact release artifact pass the gate? | Only if the release record names the same SHA and artifact; no release artifact is produced by this workflow | Signing and checksum binding |
| Are fixtures deterministic and free of credentials/player data? | Yes for the deterministic suites described in CDESK-74 comment `13495` | Provider entitlement and live data claims |
| Are native Linux supervision and packaged smoke checks covered? | No; hosted runners are not a substitute (CDESK-74 comments `12819`, `13495`) | Physical Linux host and packaged smoke host: `Pending (Not Run)` |
| Is a Windows decode/watchdog flake root-caused? | No; only observations exist (CDESK-76 comments `12932`, `13354`, `13394`) | Isolated physical Windows build lane with exact-head/host provenance: `Pending (Not Run)` |
| Is the artifact signed/notarized by an approved identity? | No; CI has no signing credential and must not publish | Signing identity, HSM/key handling and provider notarization: `Pending (Not Run)` / externally gated |
| Is the build release-ready? | Never; a green gate is build/test/lint evidence only | Owner-approved promotion after the checklist above |

WSL runs, where used, are virtualized GUI evidence and must be labelled separately from
native Linux display and hardware results. Hosted or virtual evidence never replaces
physical hardware or provider qualification ([release-gates.md:38-45](../release-gates.md)).

## Verification of this document

- Documentation-only: no Rust, Cargo, lockfile, workflow, protection or release change.
- No Cargo, build, test, WSL, native gameplay, signing or notarization command was run for
  this slice. All qualification cells remain `Pending (Not Run)` / externally gated.
- Before staging, the only working-tree change was this file.
