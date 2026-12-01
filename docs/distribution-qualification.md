# Native Windows and Linux distribution qualification

This document records the CDESK-64 qualification plan for native Windows and Linux distribution of Carbon Desktop. It is a qualification plan and evidence matrix, not release approval. Release publication remains a separate owner decision per [Release promotion gates](release-gates.md).

## Source and base

- Jira: [CDESK-64](https://carbonpanel.atlassian.net/browse/CDESK-64), comment `13193` (Atharv Naphade, 2026-12-01T11:42:52.280+1100), read live during this task.
- Base reviewed by the plan: `origin/main` `16d802c0` as recorded in comment `13193`; this branch is based on `origin/main` `03bef540`.
- Related gates: [Release promotion gates](release-gates.md), [Desktop CI](ci.md), [Linux development package](linux-build.md), [GPUI launcher](gpui.md).

## Scope

Qualify the selected native Windows and Linux distribution paths for install, upgrade, signing, updater recovery, uninstall, dependency and asset notices, and maintenance of shipped helpers. Updater recovery and asset notices are explicit acceptance items.

## Reconciliation finding: stale Linux packaging path

The Linux packaging path is stale for the GPUI-only flow and must be reconciled before Linux install qualification is treated as meaningful evidence.

| Location | Observed state | GPUI gap |
| --- | --- | --- |
| [`scripts/linux-package.sh:13-16`](../scripts/linux-package.sh) | Fails unless `dist/index.html` exists and instructs `bun run build`. | GPUI packaging should not require the legacy Svelte `dist/index.html` frontend artifact. |
| [`scripts/linux-package.sh:30-40`](../scripts/linux-package.sh) | Fingerprints `index.html`, `vite.config.ts`, `src`, `src-tauri`, `dist`, and builds `cargo build --locked --target "$target" -p carbon-desktop`. | The shipped GPUI binary is `carbon-desktop-gpui` (`crates/gpui-launcher/src/main.rs`, [GPUI build/run](gpui.md#build-and-run)); the script targets `carbon-desktop` and fingerprints legacy frontend/Tauri inputs. |

This is a concrete packaging defect to fix before Linux install qualification, not only a documentation point. This document records the gap; it does not change the script.

## Non-goals

- No release publication.
- No macOS distribution claim (tracked separately by CDESK-78).
- No implicit gameplay qualification.
- No bundling of credentials, personal libraries, game downloads, or private saves in packages or qualification artifacts.

## Anchors

| Anchor | Relevance |
| --- | --- |
| [`.github/workflows/desktop-ci.yml`](../.github/workflows/desktop-ci.yml) | Six-target Desktop CI matrix; build/test only. |
| [`docs/ci.md`](ci.md) | Desktop CI Gate, runner/target table, and note that native play, OS credential stores, and interactive accessibility need separate verification. |
| [`docs/release-gates.md`](release-gates.md) | PR/merge/release gate separation; signing/provenance evidence; manual Windows/Linux hardware gates; prohibitions against PR CI publishing packages or implying production gameplay qualification. |
| [`docs/linux-build.md`](linux-build.md) | Linux review package is an unsigned development artifact; GTK/WebKitGTK runtime dependencies; extracted Ubuntu deb qualified app in-session while installer integration/distribution stayed open. |
| [`docs/gpui.md`](gpui.md) | GPUI build/run commands, review binary path, startup marker, and current Linux/Windows handoff evidence boundaries. |
| [`scripts/linux-package.sh`](../scripts/linux-package.sh) | Current Linux package script with stale `dist/index.html` prerequisite, legacy fingerprint inputs, and `-p carbon-desktop` build target. |
| [`crates/gpui-launcher/src/main.rs`](../crates/gpui-launcher/src/main.rs) | GPUI launcher binary entry point; confirm exact target/package naming when fixing packaging. |
| [`docs/retention.md`](retention.md) | User data retention expectations relevant to upgrade/uninstall qualification. |

## Ordered qualification slices

| Slice | Status | Notes |
| --- | --- | --- |
| 1. Distribution matrix doc | In progress (this document) | Record artifact types/naming, SHA-256/provenance capture, supported OS/arch, and unsigned-development versus release-signed boundary, referencing `docs/release-gates.md`. |
| 2. Linux packaging fix | Pending | Reconcile `scripts/linux-package.sh` with the GPUI binary: correct target, remove or make explicit the `dist/index.html` prerequisite, and refresh fingerprint inputs. |
| 3. Windows packaging prep | Pending | Document review/install path, icon and signing placeholders, install location/uninstall expectations, and checksum/metadata capture. |
| 4. Native qualification | Gated | Clean Windows and native Linux install, upgrade, uninstall, dependency, desktop integration, and updater-recovery runs on physical hardware. |

Parallel now: slices 1-3. Gated: slice 4 and signing/provenance evidence.

## Distribution matrix

| Dimension | Windows | Linux | Status |
| --- | --- | --- | --- |
| Target artifact | Native Windows package/review executable as selected by release owner | Native Linux package/review artifact (deb/appimage/tarball as selected) | Pending (Not Run) |
| Architecture | x64 / ARM64 as claimed by release record | x64 / ARM64 as claimed by release record | Pending (Not Run) |
| Build provenance | Exact commit SHA, build command, CI run URL, artifact SHA-256 | Exact commit SHA, build command, CI run URL, artifact SHA-256 | Pending (Not Run) |
| Signing/provenance | Authenticode/signing, SmartScreen/reputation state, provenance record | Package signing/provenance record as required by selected channel | Pending (Not Run) |
| Runtime dependencies | Recorded explicitly; no unexplainable runtime dependency on clean machine | GTK/WebKitGTK/system dependencies recorded explicitly; no unexplainable runtime dependency on clean machine | Pending (Not Run) |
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
| Fresh install on clean Windows | Launches; no unexplainable runtime dependency. | Physical Windows host record, tested SHA, artifact hash, install log/screenshots. | Pending (Not Run) |
| Upgrade over previous version | Settings, saves, and profile identity preserved. | Before/after data inventory on same host/profile. | Pending (Not Run) |
| Updater interrupted mid-application | Recovers to a runnable state. | Controlled interruption record and recovery result. | Pending (Not Run) |
| Uninstall | Removes shipped files; leaves user data per [`docs/retention.md`](retention.md). | File/system inventory before and after uninstall. | Pending (Not Run) |
| Signature or SmartScreen state | Recorded explicitly, not inferred. | Signing/provenance record and observed OS trust UI. | Pending (Not Run) |
| Dependency and asset notices | Shipped and readable. | Package contents review and in-product/file evidence. | Pending (Not Run) |
| Shipped helper maintenance | Version and update path documented. | Release record identifying helper versions and maintenance path. | Pending (Not Run) |
| Linux deb extract and run | Matches the built artifact by hash. | SHA-256 comparison and extracted-run log. | Pending (Not Run) |
| Package contents | No secrets, personal data, or game downloads. | Package inspection record. | Pending (Not Run) |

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
