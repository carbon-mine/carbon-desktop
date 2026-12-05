# Standalone acceptance matrix (Carbon endpoints disabled)

This is the `CDESK-67` docs-only standalone acceptance matrix for the GPUI Carbon
Desktop candidate. It is a status and evidence map. It is **not** a gameplay,
provider, release-readiness, or production-qualification claim.

- **Inspected base:** `origin/main` `03bef540` (`CDESK-67`).
- **Governing ticket comment:** `CDESK-67` comment `13196`.
- **Companion gates:** [Release promotion gates](release-gates.md),
  [Desktop CI](ci.md), [GPUI primary launcher parity matrix](gpui-parity.md),
  [Launcher discovery and first-build handoff](discovery/README.md).
- **Scope:** standalone Windows x64 and native Linux x64 only, with Carbon
  endpoints disabled. Managed/registry/sync flows are exercised separately.

## Status vocabulary

| Status | Meaning |
| --- | --- |
| `Pending (Not Run)` | Planned cell with no execution evidence yet. |
| `Blocked` | A prerequisite (provider account, hardware, OS qualification) is missing. |
| `Observed` | A dated run exists with build SHA, host details, captures/logs, and limits. |
| `Failed` | A run was attempted and did not meet the expected outcome. |

Unexecuted hardware/OS cells are recorded as `Pending (Not Run)`. They are never
implied to pass, and a green CI or WSL run never substitutes for them.

## Non-goals

- No macOS or ARM sign-off claim (`CDESK-78`).
- No managed or Carbon-endpoint flow inside this matrix.
- No release publication.
- No inference of native Linux behaviour from WSL, or of native behaviour from
  CI/virtual runs.
- No Rust, Cargo, UI, CI, or other documentation changes are part of this
  matrix document.

## Universal preconditions (every row)

1. Carbon endpoints are disabled: no registry, sync, managed-release, or
   provider-coupled flow is active. Standalone local behaviour only.
2. Disposable library/profile and synthetic fixtures only. No personal accounts,
   saves, worlds, credentials, or game downloads in evidence.
3. Reviewed candidate build SHA, build command, and artifact identity recorded.
4. OS, display session, GPU/driver, filesystem, and Java/game versions recorded.
5. Accessibility minimum per run: keyboard-only core flow, visible and restored
   focus, and a screen-reader spot check where tooling exists. This is not a
   full assistive-technology compliance claim.
6. Network state is stated per row (`online`, `offline`, or `controlled`).

## Evidence capture (every observed row)

Record all of the following, or mark the row `Pending (Not Run)` / `Blocked`:

- Tested commit SHA and branch/tag context.
- Build artifact identity and build command.
- OS, architecture, distro/compositor, display session (X11 vs Wayland), display
  scale, GPU and driver, filesystem, package/runtime versions.
- Java supplier and version, Minecraft version, loader/version where applicable.
- Disposable profile/instance identity and fixture revision.
- Steps performed, expected vs observed outcome.
- Captures, logs, or script output paths (redacted; no secrets or private data).
- Limits and unresolved failures.

## Automation inputs and runner sequence

Automation class per row: `Automated` (CI/workspace test), `Scripted` (checked-in
script), or `Manual` (dated human run).

Existing inputs:

- `scripts/check-gpui-startup.py`
- `scripts/check-gpui-uia.ps1`
- `scripts/check-gpui-atspi.py`
- `scripts/linux-package.sh`
- `docs/gpui-accessibility.md`
- `docs/linux-build.md`

Runner sequence (documentation only; execution is hardware-gated):

1. Build the candidate with the locked toolchain and record the SHA.
2. Launch with a disposable library root and `--comparison-review` or an
   equivalent seeded disposable root.
3. Run the scripted accessibility/startup checks for the target OS.
4. Execute the journey rows for that OS using disposable profiles only.
5. Record observed/blocked/pending status and publish tested combinations/limits.

WSL, hosted CI, and virtual runs are supporting evidence only. They are never
recorded as native acceptance.

## Matrix: Windows x64 (native hardware)

All rows below are currently `Pending (Not Run)` because they require physical
Windows x64 hardware and, for entitled play, provider prerequisites.

| Journey | Preconditions (Carbon endpoints disabled) | Expected outcome | Automation | Status |
| --- | --- | --- | --- | --- |
| Entitled play | Approved entitled test account; protected launch path; endpoints disabled | Play readiness and protected launch succeed or blocked state is reported honestly | Manual (provider-gated) | Pending (Not Run) |
| Ordinary multiplayer | Reachable compatible-version server; compatible instance; endpoints disabled | Join succeeds, or refusal/unreachable is reported with reason | Manual | Pending (Not Run) |
| Loaders | Supported loader combination on a disposable profile; endpoints disabled | Combination installs/runs or is reported unsupported with reason | Manual | Pending (Not Run) |
| Import | Synthetic `.mrpack` on a disposable profile; endpoints disabled | Imported, refused, or unsupported with explicit reason and no corrupt state | Scripted/Manual | Pending (Not Run) |
| Export | Disposable profile; endpoints disabled | Export artifact produced with verifiable integrity | Manual | Pending (Not Run) |
| Backup | Disposable profile; endpoints disabled | Backup and restore succeed with integrity verified | Manual | Pending (Not Run) |
| Offline | No network; prepared disposable profile; endpoints disabled | Library loads; launch behaviour and refusal are explicit and safe | Manual | Pending (Not Run) |
| Recovery | Interrupted update or corrupt object on a disposable profile; endpoints disabled | Recovered state with preserved user data and no silent data loss | Manual | Pending (Not Run) |

## Matrix: Linux x64 (native, X11)

All rows below are currently `Pending (Not Run)` because they require a physical
Linux desktop. WSL results are filesystem/build evidence only.

| Journey | Preconditions (Carbon endpoints disabled) | Expected outcome | Automation | Status |
| --- | --- | --- | --- | --- |
| Entitled play | Approved entitled test account; protected launch path; endpoints disabled | Play readiness and protected launch succeed or blocked state is reported honestly | Manual (provider-gated) | Pending (Not Run) |
| Ordinary multiplayer | Reachable compatible-version server; compatible instance; endpoints disabled | Join succeeds, or refusal/unreachable is reported with reason | Manual | Pending (Not Run) |
| Loaders | Supported loader combination on a disposable profile; endpoints disabled | Combination installs/runs or is reported unsupported with reason | Manual | Pending (Not Run) |
| Import | Synthetic `.mrpack` on a disposable profile; endpoints disabled | Imported, refused, or unsupported with explicit reason and no corrupt state | Scripted/Manual | Pending (Not Run) |
| Export | Disposable profile; endpoints disabled | Export artifact produced with verifiable integrity | Manual | Pending (Not Run) |
| Backup | Disposable profile; endpoints disabled | Backup and restore succeed with integrity verified | Manual | Pending (Not Run) |
| Offline | No network; prepared disposable profile; endpoints disabled | Library loads; launch behaviour and refusal are explicit and safe | Manual | Pending (Not Run) |
| Recovery | Interrupted update or corrupt object on a disposable profile; endpoints disabled | Recovered state with preserved user data and no silent data loss | Manual | Pending (Not Run) |

## Matrix: Linux x64 (native, Wayland)

Wayland is recorded separately from X11. All rows are `Pending (Not Run)`.

| Journey | Preconditions (Carbon endpoints disabled) | Expected outcome | Automation | Status |
| --- | --- | --- | --- | --- |
| Entitled play | Approved entitled test account; protected launch path; endpoints disabled | Play readiness and protected launch succeed or blocked state is reported honestly | Manual (provider-gated) | Pending (Not Run) |
| Ordinary multiplayer | Reachable compatible-version server; compatible instance; endpoints disabled | Join succeeds, or refusal/unreachable is reported with reason | Manual | Pending (Not Run) |
| Loaders | Supported loader combination on a disposable profile; endpoints disabled | Combination installs/runs or is reported unsupported with reason | Manual | Pending (Not Run) |
| Import | Synthetic `.mrpack` on a disposable profile; endpoints disabled | Imported, refused, or unsupported with explicit reason and no corrupt state | Scripted/Manual | Pending (Not Run) |
| Export | Disposable profile; endpoints disabled | Export artifact produced with verifiable integrity | Manual | Pending (Not Run) |
| Backup | Disposable profile; endpoints disabled | Backup and restore succeed with integrity verified | Manual | Pending (Not Run) |
| Offline | No network; prepared disposable profile; endpoints disabled | Library loads; launch behaviour and refusal are explicit and safe | Manual | Pending (Not Run) |
| Recovery | Interrupted update or corrupt object on a disposable profile; endpoints disabled | Recovered state with preserved user data and no silent data loss | Manual | Pending (Not Run) |

## Tested combinations and limits publication rules

1. Publish only combinations actually exercised on a named physical host and build
   SHA. Untested cells remain `Pending (Not Run)` or `Blocked`.
2. A published combination must include: OS/architecture, display session
   (X11/Wayland), display scale, distro/compositor, GPU and driver, filesystem,
   Java supplier and version, Minecraft version, loader and version (if
   applicable), profile type, network state, and build SHA.
3. Do not generalize beyond the tested combinations. Similar hardware, distros,
   compositors, GPUs, filesystems, or Java suppliers are not covered by
   inference.
4. Separate observed behaviour from not-run and blocked behaviour in every
   published table.
5. WSL, hosted CI, and virtual runs may be listed as supporting evidence, but
   never as native acceptance or hardware qualification.
6. Provider/account-gated rows (entitled play) require an approved entitled test
   profile and redacted evidence. A mock or controlled fixture does not confer
   entitlement.
7. Accessibility results are limited to the checks actually performed; they are
   not a full assistive-technology compliance claim.
8. This matrix feeds release evidence but does not replace signing,
   notarization/provenance, or manual hardware/provider gates in
   [Release promotion gates](release-gates.md).

## Safety

- Disposable libraries and synthetic fixtures only.
- No personal accounts, saves, worlds, credentials, or game downloads in
  evidence.
- Redact credentials, tokens, signed URLs, private IDs, and account identifiers.
- Keep Carbon endpoints disabled for every row in this matrix.