<!-- SPDX-License-Identifier: MPL-2.0 -->
# CI determinism and artifact retention bounds

Discovery note for CDESK-75 (packaged desktop accessibility and smoke checks) and CDESK-77 (qualification and release promotion gates). It records what hosted CI actually enforces, the retention bounds of the artifacts it produces, and the boundary between hosted smoke/determinism evidence and native hardware release qualification. It changes no workflow, lockfile, Rust source, or gate: it describes the current contract for implementation and review.

Status labels used below:

- **Hosted check (source-verified):** a step present in the checked workflow; its result is build/test/lint/smoke evidence for the tested commit only.
- **Pending (Not Run):** no evidence exists in this slice. It is not a pass, not a waiver, and not a claim about a shipped artifact.

Related records: [Desktop CI](../ci.md), [Data retention contract](../retention.md), [Release promotion gates](../release-gates.md), [GPUI accessibility](../gpui-accessibility.md), [README screenshots](../readme-screenshots/README.md), [Desktop CI workflow](../../.github/workflows/desktop-ci.yml), [README screenshots workflow](../../.github/workflows/readme-screenshots.yml).

## 1. Offline/locked Cargo determinism

Determinism comes from **locked inputs plus an input-immutability guard**, not from a claim that hosted CI runs without network access. Every Cargo invocation in the hosted jobs carries `--locked`; the toolchain is pinned; and the job fails if resolution or build mutates the checked-in inputs.

| Invariant | Enforcement | Evidence class |
| --- | --- | --- |
| Dependency resolution is fixed | `cargo build --locked`, `cargo test --locked --workspace`, the dev-simulation test/lint commands, and `cargo clippy --locked` are the only Cargo forms used in [Desktop CI](../../.github/workflows/desktop-ci.yml). Dev builds, smoke scripts, and the screenshot job also build with `--locked`. | Hosted check (source-verified) |
| Lockfile and design seed cannot drift during a job | `git diff --exit-code -- Cargo.lock design-system` runs after build, test, and lint. `design-system/verify_seed.py` runs before them. A changed lockfile or seed fails the job. | Hosted check (source-verified) |
| Toolchain is pinned | Each job installs `1.99.1-<target>` with up to three retries for a transient toolchain-fetch failure; a persistent failure still fails the job. | Hosted check (source-verified) |
| Runner and target agree | Each job asserts `RUNNER_ARCH` equals the expected architecture and that the Rust `host` equals `CARGO_BUILD_TARGET`. | Hosted check (source-verified) |
| Formatting and lints are strict | `cargo fmt --all -- --check` and `cargo clippy ... -- -D warnings`, including dev-simulation feature sets. | Hosted check (source-verified) |
| Fixtures are synthetic | Startup, UIA, and screenshot steps use disposable seeded libraries; no personal library, save, account, credential, licensed media, or game download is an input. | Hosted check (source-verified) |

Local checks mirror the hosted commands:

```sh
python design-system/verify_seed.py
cargo fmt --all -- --check
cargo build --locked -p carbon-desktop-gpui
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
git diff --exit-code -- Cargo.lock design-system
```

**Offline boundary.** The same `--locked` command set is reproducible offline when the crate cache is pre-populated and the fixture root is disposable; that is a local reproducibility property of the lockfile and cache, **not** a hosted-CI claim. Hosted CI does not pass `--offline` and still fetches the pinned toolchain. Do not describe a hosted pass as an offline build. Trend signals such as the ignored bundled-scenery decode timing test are diagnostic output from variable hosted machines, not deterministic performance gates ([performance protocol](../performance-protocol.md)).

## 2. Six-target Desktop CI Gate invariants

[Desktop CI](../../.github/workflows/desktop-ci.yml) runs on pull requests to `main`, merge-group `checks_requested`, and pushes to `main`. The matrix is `fail-fast: false`; all six platform jobs must succeed. The aggregate job named **Desktop CI Gate** (`needs: build`, `if: always()`) fails unless the matrix result is `success`, and is the single required branch-protection check ([ci.md](../ci.md), [release gates](../release-gates.md)).

| Platform | Runner | Rust target |
| --- | --- | --- |
| Windows x64 | `windows-2025` | `x86_64-pc-windows-msvc` |
| Windows ARM64 | `windows-11-arm` | `aarch64-pc-windows-msvc` |
| Linux x64 | `ubuntu-24.04` | `x86_64-unknown-linux-gnu` |
| Linux ARM64 | `ubuntu-24.04-arm` | `aarch64-unknown-linux-gnu` |
| macOS Intel | `macos-15-intel` | `x86_64-apple-darwin` |
| macOS Apple Silicon | `macos-15` | `aarch64-apple-darwin` |

Invariants:

1. The gate is **all six or fail**. A partial matrix, a cancelled job, or a skipped required job cannot satisfy it.
2. Every job repeats seed verification, locked build, workspace tests, strict Clippy, and the lockfile/design diff guard on its own native target.
3. Merge-group runs rerun the same workflow on each candidate with the current base; only green candidates squash-merge. A green individual PR run does not replace the merge-group result.
4. PR CI publishes no package, uploads no private input, and does not imply production gameplay qualification ([release gates, explicit prohibitions](../release-gates.md)).
5. Hosted smoke evidence is labelled by environment. The Windows x64 startup smoke waits for `CARBON_LIBRARY_READY`; the Windows x64 accessibility step asserts a real UIA tree with a five-minute bound. The Linux x64 hosted smoke runs the launcher on Xvfb with Openbox and D-Bus and exercises the AT-SPI tree with a five-minute bound. This covers a synthetic virtual-display session. Native desktop and screen-reader speech qualification remain open. [Workflow](../../.github/workflows/desktop-ci.yml) · [Passing Linux x64 job](https://github.com/carbon-mine/carbon-desktop/actions/runs/50513666269/job/155863286297#step:21:1)
6. These are development-build checks. They do not exercise an installed package, a physical monitor, a GPU, or a game process.

## 3. Artifact retention bounds

### 3.1 CI build and smoke evidence

| Artifact | Produced by | Retention | Bound and content rule |
| --- | --- | --- | --- |
| Windows UIA tree dumps | `desktop-ci.yml` "Upload the native accessibility evidence" | **7 days** | Uploaded **only on failure** of the Windows x64 job; `if-no-files-found: ignore`; name `a11y-windows-<run_id>-<run_attempt>` with `overwrite: true` to keep names unique across reruns. Generated from a disposable synthetic library. Not uploaded on a green run. |
| Other Desktop CI build outputs | The six build/test jobs | Not uploaded as artifacts | The workflow produces no binary or package upload; logs and check results are the record. No retained build artifact implies a shippable or qualified artifact. |

Seven days is a bounded diagnostic window for failure triage, not an archive. Redaction remains a required check before any evidence is shared: no user name, absolute library path, token, account, or save content may appear ([CDESK-75 remaining scope](#4-cdesk-75--cdesk-77-scope-and-status)).

### 3.2 Pages screenshots

The [README screenshots workflow](../../.github/workflows/readme-screenshots.yml) captures the hosted Windows x64 GPUI launcher against a deterministic `default` fixture library and hard-fails on blank, uniform, duplicate, or unstable captures.

| Artifact | Retention | Bound and content rule |
| --- | --- | --- |
| Raw screenshot artifact (`readme-screenshots-<sha>`) | **14 days** | Uploaded on every capture with `if-no-files-found: error`. Holds the PNGs plus the full local manifest; it is a short-lived workflow artifact, not a durable publication. |
| Pages artifact (staging) | Transient upload | Built only when deploy conditions are met; verified to contain **only** the PNGs and a path-free `manifest.json`. The published manifest exposes schema, repository, commit, source ref, generated time, appearance, and each image's id/file/alt/width/height/bytes/sha256 — no runner paths, fixture roots, or executable paths. |
| Published Pages site | Persistent public asset host | `https://carbon-mine.github.io/carbon-desktop/` serves three stable PNG URLs and `manifest.json`. There is no `index.html` and no gallery; the root returns the Pages 404 page. Deployment requires a **successful `Desktop CI` push run on `main` for the exact captured commit that is still the `main` tip**; a pull request or bare main push captures but cannot deploy. The deploy job re-checks the tip so a late run cannot overwrite newer screenshots ([readme-screenshots/README.md](../readme-screenshots/README.md)). |

The durable surface is intentionally small and public. Nothing private enters it, and the README image proxy caches per URL; no cache-purge step exists, so a stale image is handled by reverting the reference to the bundled fallback until the next deploy. Screenshot capture is hosted-runner evidence of rendering a synthetic library, not native desktop or gameplay qualification.

## 4. CDESK-75 / CDESK-77 scope and status

The two tickets own the policy that bounds the sections above; this note neither closes them nor changes their status.

| Ticket | What it owns here | State in this slice |
| --- | --- | --- |
| CDESK-75 — qualify packaged accessibility and smoke checks | Hosted native/virtual-display smoke, installer-layout checks, synthetic libraries, minimal redacted evidence, and separate labelling of hosted versus physical results. The Windows x64 UIA and Linux x64 virtual-display AT-SPI steps run in Desktop CI. | **Hosted checks** cover locked build/test/lint, Windows UIA and Linux Xvfb/AT-SPI against synthetic app data. **Pending (Not Run):** redaction check on a failing artifact, failure-sensitivity test-of-the-test, a scheduled smoke lane, and Phase 2 packaged install/launch/uninstall smoke (blocked on CDESK-64 producing CI packages). |
| CDESK-77 — define qualification and release promotion gates | Gate tiers, required release evidence, manual gate registry, and the prohibition that PR CI must not publish, upload private inputs, or imply gameplay qualification. The documentation slice is recorded in [release gates](../release-gates.md). | **Documented gate, not enacted.** **Pending (Not Run):** tested-SHA release record, green required CI at that SHA, asset/licence review, dependency/provenance review, signing/provenance, and manual native hardware/provider gates ([release gates](../release-gates.md)). |

### Hosted evidence versus native release qualification

| Claim | Evidence class | Status |
| --- | --- | --- |
| Locked six-target build, tests, Clippy, seed and lockfile guard passed for a commit | Hosted CI smoke/determinism | Hosted check (source-verified) |
| GPUI reached a first usable frame on a synthetic Windows library; UIA tree had expected controls and focus behavior | Hosted Windows smoke | Hosted check (source-verified) |
| Three README screenshots rendered from a synthetic library and were published for a tested `main` commit | Hosted capture / public asset | Hosted check (source-verified) |
| Windows native gameplay or hardware-dependent behavior on physical hardware | Manual release gate | **Pending (Not Run)** |
| Linux native desktop / AT-SPI acceptance on a physical host | Manual release gate | **Pending (Not Run)** |
| macOS native hardware, signing and notarization/provenance | Manual release gate | **Pending (Not Run)** |
| Provider/account entitlement and protected game launch on an approved profile | Manual provider gate | **Pending (Not Run)** |
| Packaged installer layout, install/launch/uninstall smoke | Planned CDESK-75 Phase 2 | **Pending (Not Run)** — blocked on CDESK-64 packages |
| Release publication / a release-ready build | Manual, owner-approved promotion | **Pending (Not Run)** — separate approval; merge into `main` is not promotion |

Hosted or virtual runs may be recorded as supporting smoke and determinism evidence only. They never substitute for physical hardware or provider qualification, and a green `Desktop CI Gate` does not authorize a release ([release gates](../release-gates.md), [ci.md](../ci.md)).
