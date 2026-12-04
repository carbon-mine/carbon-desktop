# GPUI native Windows and Linux distribution qualification

This document records the CDESK-64 GPUI-only qualification plan for native Windows and Linux distribution of the Carbon Desktop GPUI launcher. It is a qualification plan and evidence matrix, not release approval. Release publication remains a separate owner decision per [Release promotion gates](release-gates.md).

## Source and base

- Jira: [CDESK-64](https://carbonpanel.atlassian.net/browse/CDESK-64), comment `13193` (Atharv Naphade, 2026-12-01T11:42:52.280+1100), read during the original planning pass.
- Public main comparison: `ba30689` (`CDESK-47: define backup lease and recovery boundaries (#228)`) is the referenced public main commit; it does not contain this qualification document. This branch is based on `03bef540`, an ancestor of `ba30689` (`ba30689` includes `03bef540`, not the reverse).
- Base reviewed by the original plan: `origin/main` `16d802c0` as recorded in comment `13193`.
- Related gates: [Release promotion gates](release-gates.md), [Desktop CI](ci.md), [Linux development package](linux-build.md), [GPUI launcher](gpui.md), [GPUI shell](gpui-shell.md).

## Scope

Qualify the selected native Windows and Linux GPUI distribution paths for install, upgrade, signing, updater recovery, uninstall, dependency and asset notices, and maintenance of shipped helpers. Updater recovery and asset notices are explicit acceptance items.

This document covers the GPUI launcher (`carbon-desktop-gpui`) only. The legacy Svelte/Tauri desktop path is historical reference material, not a current distribution target.

## Reconciliation finding: legacy Tauri packaging script and WebKit dependencies (historical)

The checked-in Linux packaging script is a legacy Tauri path. It is not evidence for GPUI distribution qualification.

| Location | Observed historical state | GPUI-owned correction |
| --- | --- | --- |
| [`scripts/linux-package.sh:13-16`](../scripts/linux-package.sh) | Fails unless `dist/index.html` exists and instructs `bun run build`. | A GPUI package must not require the legacy Svelte `dist/` frontend artifact. |
| [`scripts/linux-package.sh:30-41`](../scripts/linux-package.sh) | Fingerprints `index.html`, `vite.config.ts`, `src`, `src-tauri`, `dist`, and builds `cargo build --locked --target "$target" -p carbon-desktop`. | The GPUI binary is `carbon-desktop-gpui` ([GPUI build/run](gpui.md#build-and-run), [`crates/gpui-launcher/src/main.rs`](../crates/gpui-launcher/src/main.rs)). Fingerprint/package inputs must be the GPUI-owned crate, locked Cargo inputs, and reviewed assets/licenses. |
| [`scripts/linux-package.sh:41-46`](../scripts/linux-package.sh) | Invokes the Tauri Debian bundler (`tauri ... --bundles deb`). | A GPUI-owned packaging path should produce a reviewable Linux artifact from the built `carbon-desktop-gpui` binary without Tauri bundling or WebView packaging. |
| [`scripts/linux-package.sh:37`](../scripts/linux-package.sh), [`docs/linux-build.md`](linux-build.md) | Require/describe GTK3, WebKitGTK 4.1, JavaScriptCoreGTK and Tauri bundler dependencies for the legacy package. | Treat WebKitGTK/JavaScriptCoreGTK/Tauri bundler dependencies as historical for that script. A GPUI-owned Linux package path must record only the runtime dependencies actually required by the built GPUI artifact (per [GPUI launcher](gpui.md) and measured package metadata), not inherited WebView assumptions. |

Proposed GPUI-owned path (documentation only; no script change in this ticket): build per [GPUI build/run](gpui.md#build-and-run) for the selected target (Windows review binary uses the two `--config profile.dev.package.gpui{,-component}.debug-assertions=false` overrides; Linux uses the plain locked build), stage the named binary plus required notices/assets, emit SHA-256 and provenance metadata, and package with a GPUI-owned script that has no `dist/index.html`, no Tauri bundler, and no WebKitGTK/JavaScriptCoreGTK package prerequisite unless a measured GPUI dependency requires it.

## Non-goals

- No release publication.
- No macOS distribution claim (tracked separately by CDESK-78).
- No implicit gameplay qualification.
- No installer implementation or hosted artifact upload.
- No new scenery picker or scenery runtime-contract change.
- No bundling of credentials, personal libraries, game downloads, or private saves in packages or qualification artifacts.

## Anchors

| Anchor | Relevance |
| --- | --- |
| [`.github/workflows/desktop-ci.yml`](../.github/workflows/desktop-ci.yml) | Six-target Desktop CI matrix; build/test only. |
| [`docs/ci.md`](ci.md) | Desktop CI Gate, runner/target table, and note that native play, OS credential stores, and interactive accessibility need separate verification. |
| [`docs/release-gates.md`](release-gates.md) | PR/merge/release gate separation; signing/provenance evidence; manual Windows/Linux hardware gates; prohibitions against PR CI publishing packages or implying production gameplay qualification. |
| [`docs/linux-build.md`](linux-build.md) | Historical Linux Tauri/WebKitGTK review-package record; unsigned development artifact; do not treat as GPUI qualification evidence. |
| [`docs/gpui.md`](gpui.md) | GPUI build/run commands, review binary naming, startup marker, and current Linux/Windows handoff evidence boundaries. |
| [`scripts/linux-package.sh`](../scripts/linux-package.sh) | Historical Tauri Linux package script; stale for GPUI and not a qualification path. |
| [`crates/gpui-launcher/src/main.rs`](../crates/gpui-launcher/src/main.rs) | GPUI launcher binary entry point (`carbon-desktop-gpui`). |
| [`crates/gpui-launcher/src/scenery/package.rs`](../crates/gpui-launcher/src/scenery/package.rs) | Existing runtime scenery package contract; optional scenery remains independent. |
| [`docs/retention.md`](retention.md) | User data retention expectations relevant to upgrade/uninstall qualification. |

## Ordered qualification slices

| Slice | Status | Notes |
| --- | --- | --- |
| 1. Distribution matrix doc | In progress (this document) | Record artifact types/naming, SHA-256/provenance capture, supported OS/arch, and unsigned-development versus release-signed boundary, referencing `docs/release-gates.md`. |
| 2. GPUI-owned Linux packaging path | Pending | Replace the historical Tauri script path with a GPUI-owned packaging path: correct target, no `dist/index.html`, no Tauri bundler, and dependency metadata derived from the GPUI artifact. |
| 3. Windows packaging prep | Pending | Document review/install path, icon and signing placeholders, install location/uninstall expectations, and checksum/metadata capture. |
| 4. Native qualification | Gated | Clean Windows and native Linux install, upgrade, uninstall, dependency, desktop integration, and updater-recovery runs on physical hardware. |

Parallel now: slices 1-3. Gated: slice 4 and signing/provenance evidence.

## First local portable review-directory slice (record)

This is the first local portable review-directory evidence record required before wider qualification claims. No release, installer, signing, or gameplay claim is made by this record.

| Field | Required evidence | Status / value |
| --- | --- | --- |
| Slice name | First local portable review-directory slice | Planned (no slice recorded) |
| Native targets | Windows PE (`x86_64-pc-windows-msvc` or selected Windows target), Linux ELF (`x86_64-unknown-linux-gnu` or selected Linux target), macOS Mach-O target named only for artifact-format completeness; macOS distribution remains out of scope for CDESK-64. | PE/ELF required for this ticket; Mach-O named but not qualified here |
| Revision | Exact tested commit SHA / branch context | Not captured in this doc revision (record at execution time) |
| Path | Local review-directory path containing only the reviewed portable artifacts and metadata | Not captured (no CDESK-64 portable review-directory slice recorded; `gpui.md` holds separate review artifacts) |
| Digest | SHA-256 for every artifact in the slice | Not captured |
| Locked-build smoke | Locked build command/output reference for `carbon-desktop-gpui` and smoke launch marker/result for the exact artifact | Not captured |
| Synthetic wrong-target check | Attempt/use of wrong OS/arch artifact must be rejected and recorded | Pending (Not Run) |
| Synthetic wrong-hash check | Digest mismatch must be rejected and recorded | Pending (Not Run) |
| Synthetic unsafe-path check | Unsafe archive/path traversal or unsafe review-directory path case must be rejected and recorded | Pending (Not Run) |

Evidence rule: record only observed local results. Do not backfill digests, paths, or smoke outcomes without an execution record.

## Optional scenery independence

Optional scenery remains independent of distribution qualification and uses the existing runtime contract. The launcher may use bundled scenery, a review-directory scenery package, or no optional scenery package; absence or rejection of optional scenery must not block GPUI launcher qualification.

- Existing runtime contract anchors: [GPUI launcher](gpui.md), [`crates/gpui-launcher/src/scenery/package.rs`](../crates/gpui-launcher/src/scenery/package.rs), [`scripts/stage-scenery-package.py`](../scripts/stage-scenery-package.py).
- No new scenery picker.
- No hosted artifact upload.
- No scenery/runtime contract change in this ticket.

## Distribution matrix

| Dimension | Windows | Linux | Status |
| --- | --- | --- | --- |
| Target artifact | Unsigned portable review directory containing `carbon-desktop-gpui.exe` (native PE) | Unsigned portable review directory containing `carbon-desktop-gpui` (native ELF) | Pending (Not Run) |
| Architecture | x64 / ARM64 as claimed by release record | x64 / ARM64 as claimed by release record | Pending (Not Run) |
| Build provenance | Exact commit SHA, locked build command, CI run URL, artifact SHA-256 | Exact commit SHA, locked build command, CI run URL, artifact SHA-256 | Pending (Not Run) |
| Signing/provenance | Authenticode/signing, SmartScreen/reputation state, provenance record | Package signing/provenance record as required by selected channel | Pending (Not Run) |
| Runtime dependencies | Recorded explicitly from the built GPUI artifact; no unexplainable runtime dependency on clean machine | Recorded explicitly from the built GPUI artifact; no inherited WebKitGTK/JavaScriptCoreGTK/Tauri assumption; no unexplainable runtime dependency on clean machine | Pending (Not Run) |
| Asset/license notices | Bundled notices reviewed and readable | Bundled notices reviewed and readable | Pending (Not Run) |
| User data boundary | Settings/saves/profile identity preserved per `docs/retention.md` | Settings/saves/profile identity preserved per `docs/retention.md` | Pending (Not Run) |

## Install / upgrade / uninstall / clean-machine matrix

All execution cells are `Pending (Not Run)` until evidence is captured on the named physical host or approved qualification environment. Do not infer pass/fail from package presence, CI, or prior development artifacts.

| Case | Windows clean machine | Windows upgrade | Windows uninstall | Linux clean machine | Linux upgrade | Linux uninstall |
| --- | --- | --- | --- | --- | --- | --- |
| Fresh install launches | Pending (Not Run) | N/A | N/A | Pending (Not Run) | N/A | N/A |
| No unexplainable runtime dependency | Pending (Not Run) | Pending (Not Run) | N/A | Pending (Not Run) | Pending (Not Run) | N/A |
| Settings preserved | N/A | Pending (Not Run) | Pending (Not Run) | N/A | Pending (Not Run) | Pending (Not Run) |
| Saves preserved | N/A | Pending (Not Run) | Pending (Not Run) | N/A | Pending (Not Run) | Pending (Not Run) |
| Profile identity preserved | N/A | Pending (Not Run) | N/A | N/A | Pending (Not Run) | N/A |
| Updater recovery / interrupted application | Pending (Not Run) | Pending (Not Run) | N/A | Pending (Not Run) | Pending (Not Run) | N/A |
| Signature / SmartScreen / provenance state recorded | Pending (Not Run) | Pending (Not Run) | N/A | Pending (Not Run) | Pending (Not Run) | N/A |
| Dependency and asset notices shipped/readable | Pending (Not Run) | Pending (Not Run) | N/A | Pending (Not Run) | Pending (Not Run) | N/A |
| Shipped helper maintenance/version/update path documented | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| Uninstall removes shipped files; leaves user data per retention policy | N/A | N/A | Pending (Not Run) | N/A | N/A | Pending (Not Run) |
| Package contents contain no secrets/personal data/game downloads | Pending (Not Run) | Pending (Not Run) | N/A | Pending (Not Run) | Pending (Not Run) | N/A |
| Desktop integration / launcher smoke | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |

## Acceptance matrix

| Case | Expected | Evidence | Status |
| --- | --- | --- | --- |
| Fresh install on clean Windows | GPUI launcher launches; no unexplainable runtime dependency. | Physical Windows host record, tested SHA, artifact hash, install log/screenshots. | Pending (Not Run) |
| Upgrade over previous version | Settings, saves, and profile identity preserved. | Before/after data inventory on same host/profile. | Pending (Not Run) |
| Updater interrupted mid-application | Recovers to a runnable state. | Controlled interruption record and recovery result. | Pending (Not Run) |
| Uninstall | Removes shipped files; leaves user data per [`docs/retention.md`](retention.md). | File/system inventory before and after uninstall. | Pending (Not Run) |
| Signature or SmartScreen state | Recorded explicitly, not inferred. | Signing/provenance record and observed OS trust UI. | Pending (Not Run) |
| Dependency and asset notices | Shipped and readable. | Package contents review and in-product/file evidence. | Pending (Not Run) |
| Shipped helper maintenance | Version and update path documented. | Release record identifying helper versions and maintenance path. | Pending (Not Run) |
| Linux review artifact run | Matches the built artifact by hash. | SHA-256 comparison and portable review-directory run log. | Pending (Not Run) |
| Package contents | No secrets, personal data, or game downloads. | Package inspection record. | Pending (Not Run) |
| Portable review-directory slice | Native PE/ELF slice recorded with revision, path, digest, locked-build smoke, and synthetic wrong target/hash/unsafe-path rejects. | Local review-directory record. | Pending (Not Run) |

## Signing, notarization, and provenance gates

These gates follow [Release promotion gates](release-gates.md). They are required before any release claim that depends on them; they are not satisfied by PR CI.

| Gate | Requirement | Evidence | Owner placeholder | Status |
| --- | --- | --- | --- | --- |
| Tested commit / artifact identity | Exact tested commit SHA, branch/tag context, artifact/build command, and SHA-256 for every promoted artifact. | Release record with immutable artifact hashes. | Release owner | Pending (Not Run) |
| Green required CI | Desktop CI Gate green for the tested SHA; links to relevant runs. | CI run URLs and gate result. | Release owner | Pending (Not Run) |
| Windows signing / SmartScreen | Authenticode signature and trust state recorded for the exact promoted Windows artifact; unsigned development builds labeled unsigned. | Signing certificate/provenance record, signature verification, observed SmartScreen state. | Release/signing owner | Pending (Not Run) |
| macOS notarization | Not applicable to this CDESK-64 Windows/Linux qualification scope; required before any macOS release claim. | N/A for this ticket; separate macOS gate record when in scope. | Release/signing owner | N/A |
| Linux package provenance/signing | Channel-appropriate package signing/provenance for the exact promoted Linux artifact. | Signature/provenance verification record. | Release/signing owner | Pending (Not Run) |
| Dependency and provenance review | Dependency changes reviewed, including `Cargo.lock`; provenance for build inputs and distributable artifacts recorded. | Dependency/provenance review record. | Engineering owner | Pending (Not Run) |
| Asset and license review | Bundled design assets and third-party material reviewed, including `design-system/source-lock.json`, `design-system/landscapes/NOTICE.md`, and `third_party/` as applicable. | Legal/review record. | Legal/review owner | Pending (Not Run) |
| Windows native hardware qualification | Physical Windows hardware run for any Windows release claim including native gameplay or hardware-dependent behavior. | Tested SHA, OS/driver/GPU details, observed result, limitations. | Windows qualification owner | Pending (Not Run) |
| Linux native hardware qualification | Physical Linux host run for any Linux release claim including native gameplay or hardware-dependent behavior. | Tested SHA, distro/compositor/driver details, observed result, limitations. | Linux qualification owner | Pending (Not Run) |

## Safety and evidence rules

- PR CI must never publish packages, upload private inputs, or imply production gameplay qualification.
- Unsigned development builds are labeled as such and are never promoted as release artifacts.
- Hosted or virtual runs never replace physical hardware or provider qualification gates.
- Packaging scripts and qualification artifacts must not collect personal libraries, credentials, game downloads, or private saves.
- Accessibility and shell smoke are part of install qualification but are not claimed from package presence alone.
- Missing evidence blocks promotion.
