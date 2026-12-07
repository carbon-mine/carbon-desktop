# Standalone operating-system acceptance matrix

This document defines the standalone acceptance rows for Carbon Desktop and records
their current state on Windows x64 and Linux x64. It is the Slice 67-S1 artifact: it
defines the rows, modes, gates and evidence record. It does not claim that any row has
passed.

The matrix is deliberately separate from the [release promotion gates](release-gates.md).
A row result here is acceptance evidence for one tested build and host. It is not a
release approval, a distribution sign-off, or a provider/account qualification. Release
publication still requires the separate owner approval and evidence listed in
[release-gates.md](release-gates.md).

## Scope

The rows cover a standalone Carbon instance with Carbon service endpoints disabled or
not configured:

- fresh install, first run, instance creation and relaunch;
- local modpack import;
- game-file and managed-JDK preparation with offline verification;
- entitled standalone play and save integrity;
- world backup and restore;
- portable profile export and re-import;
- ordinary authenticated multiplayer join;
- Fabric and Quilt instance installation and launch;
- recovery from interruption, fixture corruption and restart;
- closed offline policy behavior;
- endpoint and privacy behavior.

Rows that depend on an unimplemented feature, a physical host, or an external account
provider are marked **Blocked** with the gate that must clear first. They are not
marked Pass, Partial pass, or "covered by CI".

## Result vocabulary

Every operating-system cell contains exactly one of these values. Blank cells and
inferred results are not allowed.

| Result | Meaning |
| --- | --- |
| `Pass` | A named operator ran the row on the named physical host and tested SHA, observed the stated pass criteria, and recorded redacted evidence. |
| `Fail` | The row ran and did not meet the pass criteria, or exposed a safety, data-loss, credential or endpoint violation. |
| `Blocked (<gate>)` | The row cannot produce a Pass until the named gate clears. The gate may be an absent implementation, an external account/provider approval, or a native-host qualification. |
| `Not Run` | The row is runnable on that host with the current implementation, but no qualifying run has been recorded yet. |

A row is complete only when both operating-system cells contain `Pass` or an explicit
`Blocked (<gate>)` that is accurate for the current build. `Fail` and `Not Run` keep the
row open.

`Blocked` is not a failure of the software and not a substitute for running a row. It
means no pass claim may be recorded. A gate clears only when its required evidence is
attached to the row or to the release record that the row cites.

## Modes

| Mode | Definition | Allowed data |
| --- | --- | --- |
| `standalone-closed` | Carbon service endpoints are disabled or not configured. The app may use public Mojang metadata for preparation and an approved provider for account verification where the row says so. | Synthetic profiles, saves and packs; a disposable app data root. |
| `provider-online` | A separately approved Microsoft application registration and an entitled test account are used. | Synthetic or dedicated test content; no personal library, saves or credentials in evidence. |
| `fixture` | A disposable fixture root seeded by the development-fixture flags. | Synthetic fixture data only. Fixture rows never qualify real user data or provider behavior. |

A row may require more than one mode. A pass in `fixture` mode does not satisfy a
`provider-online` row, and a pass in `standalone-closed` does not establish provider
behavior.

The closed-mode network boundary is observed, not assumed. On Windows, capture with
`pktmon`; on Linux, capture with `tcpdump` or `ss`. Record the capture window, the
interfaces, the Carbon endpoint configuration (or its absence), and every remote
endpoint observed. Provider traffic to Microsoft or Mojang is permitted only in rows
that declare `provider-online`; unexpected Carbon service traffic fails the row.

## Gates

Gate markers name the missing prerequisite. The implementation anchors below are the
current baseline evidence that the feature or qualification is absent.

| Gate | Required for | Current blocker evidence |
| --- | --- | --- |
| `GATE-HOST-WIN` | Any Windows x64 row claimed as passed | No row has a recorded physical Windows x64 run at the tested SHA. Hosted or virtual CI is build/test evidence only ([release-gates.md](release-gates.md) lines 32-35, 42-44). |
| `GATE-HOST-LINUX` | Any Linux x64 row claimed as passed | No row has a recorded physical Linux x64 run at the tested SHA. WSL, Xvfb and CI never fill a Linux cell ([release-gates.md](release-gates.md) lines 33, 42-44). |
| `GATE-ACCOUNT` | Entitled play, save integrity, and authenticated join | Live Microsoft sign-in, entitlement and provider behavior are not qualified. An approved application registration and entitled test account are required ([account.md](account.md) line 20; [play-authorization.md](play-authorization.md) line 3). |
| `GATE-MULTIPLAYER` | Ordinary authenticated server join | The launcher keeps **Join server** unavailable and offers **Copy server address** as a manual fallback ([multiplayer-join.md](multiplayer-join.md) line 9). |
| `GATE-IMPL-PLAY` | Launching a real entitled Minecraft client or entering a world | The production service issues no play decisions. Offline single-player returns `OfflinePolicyUnavailable`; online multiplayer returns `OnlineSessionUnavailable` ([crates/account/src/play.rs](../crates/account/src/play.rs) lines 26-27, 169-170; [play-authorization.md](play-authorization.md) line 7). |
| `GATE-IMPL-JOIN` | Planned join, connection attempt and confirmed join | `LaunchMode::OnlineMultiplayer` exists but the planner is not invoked with it and no join evidence is recorded ([multiplayer-join.md](multiplayer-join.md) line 9). |
| `GATE-IMPL-LOADER` | Fabric or Quilt installation and launch | Import records a loader as a pending display string and performs no installation. Vanilla preparation refuses a profile with a loader or pending files ([fabric-quilt-loader-qualification.md](discovery/fabric-quilt-loader-qualification.md) lines 52-54; [gpui.md](gpui.md) line 61). |
| `GATE-IMPL-EXPORT` | Portable profile export and foreign-format re-import | The export document is a contract only; there is no writer, preview UI, foreign import, upload or publisher integration ([export.md](export.md) lines 3-6). |
| `GATE-IMPL-BACKUP` | World backup create, verify and restore | The world backup service and backup/restore UI are absent; only contract types exist ([world-backups.md](world-backups.md) lines 47-48). |
| `GATE-SIGNING`, `GATE-LICENSE`, `GATE-PUBLISH`, `GATE-UPDATER` | Publishing a distributable or making a release claim | Separate release-promotion evidence; not row acceptance evidence ([release-gates.md](release-gates.md) lines 17-24, 28-36). |

`GATE-HOST-WIN` applies to every Windows cell that is not feature-blocked. The Windows
fixture rows are scheduled for 67-S2 and remain `Not Run` until executed. `GATE-HOST-LINUX`
applies to every Linux cell; no native Linux run is part of 67-S1 or 67-S2, and WSL/CI
evidence does not clear it.

## Row register

No row is Pass today. The two operating-system columns record the state of the current
baseline, not a forecast. "None recorded" means no qualifying evidence exists yet; it
does not mean the row was skipped.

| ID | Journey | Preconditions | Windows x64 result | Linux x64 result | Evidence | Gate | Notes/limits |
| --- | --- | --- | --- | --- | --- | --- | --- |
| A1 | Fresh install, first run, vanilla instance creation, relaunch and reopen | Fresh disposable root; tested build | `Not Run` | `Blocked (GATE-HOST-LINUX)` | None recorded; see A1 below | `GATE-HOST-WIN`, `GATE-HOST-LINUX` | Modes: `standalone-closed`, `fixture`. Coverage: fixture. |
| A2 | Import a local synthetic `.mrpack`, repeat confirmation, re-pick archive | Fixture root; reviewed and malformed synthetic archives | `Not Run` | `Blocked (GATE-HOST-LINUX)` | None recorded; see A2 below | `GATE-HOST-WIN`, `GATE-HOST-LINUX` | Mode: `fixture`. Coverage: fixture and negative. |
| A3 | Prepare managed JDK and game files, then verify offline with the network disabled | First preparation network; cache receipt; network control | `Not Run` | `Blocked (GATE-HOST-LINUX)` | None recorded; see A3 below | `GATE-HOST-WIN`, `GATE-HOST-LINUX` | Modes: `standalone-closed`, `fixture`. Coverage: fixture and negative. |
| A4 | Launch an entitled standalone world (online single-player) | Approved registration; entitled test account; physical host | `Blocked (GATE-ACCOUNT, GATE-IMPL-PLAY)` | `Blocked (GATE-ACCOUNT, GATE-IMPL-PLAY, GATE-HOST-LINUX)` | None; blocked | `GATE-ACCOUNT`, `GATE-IMPL-PLAY` | Mode: `provider-online`. No production play decision exists. |
| A5 | Save, quit, reopen and verify save integrity | A4; dedicated world; physical host | `Blocked (GATE-ACCOUNT, GATE-IMPL-PLAY)` | `Blocked (GATE-ACCOUNT, GATE-IMPL-PLAY, GATE-HOST-LINUX)` | None; blocked | `GATE-ACCOUNT`, `GATE-IMPL-PLAY` | Mode: `provider-online`. Depends on A4. |
| A6 | Create, verify and restore a world backup | Backup service; disposable restore target | `Blocked (GATE-IMPL-BACKUP)` | `Blocked (GATE-IMPL-BACKUP, GATE-HOST-LINUX)` | None; blocked | `GATE-IMPL-BACKUP` | Modes: `fixture`, `provider-online`. Service and UI absent. |
| A7 | Export a portable profile and re-import it | Export writer; disposable import root | `Blocked (GATE-IMPL-EXPORT)` | `Blocked (GATE-IMPL-EXPORT, GATE-HOST-LINUX)` | None; blocked | `GATE-IMPL-EXPORT` | Mode: `fixture`. Contract only. |
| A8 | Join an ordinary online-mode server with a matching pack | Approved account; authorized server; matching pack | `Blocked (GATE-ACCOUNT, GATE-MULTIPLAYER, GATE-IMPL-PLAY, GATE-IMPL-JOIN)` | `Blocked (GATE-ACCOUNT, GATE-MULTIPLAYER, GATE-IMPL-PLAY, GATE-IMPL-JOIN, GATE-HOST-LINUX)` | None; blocked | `GATE-ACCOUNT`, `GATE-MULTIPLAYER`, `GATE-IMPL-PLAY`, `GATE-IMPL-JOIN` | Mode: `provider-online`. Join planner and evidence absent. |
| A9 | Install and launch a Fabric or Quilt instance | Loader artifacts; compatible game version; physical host | `Blocked (GATE-IMPL-LOADER)` | `Blocked (GATE-IMPL-LOADER, GATE-HOST-LINUX)` | None; blocked | `GATE-IMPL-LOADER` | Mode: `provider-online`. Installation absent. |
| A10 | Recovery: interrupted prepare, corrupt fixture repair, storage repair snapshot, restart | Fault fixture; disposable corruption copy | `Not Run` | `Blocked (GATE-HOST-LINUX)` | None recorded; see A10 below | `GATE-HOST-WIN`, `GATE-HOST-LINUX` | Mode: `fixture`. Fixture and negative coverage; broad reclaim out of scope. |
| A11 | Closed offline policy refuses play without a partial launch | Credential-free build; prepared instance; capture | `Not Run` | `Blocked (GATE-HOST-LINUX)` | None recorded; see A11 below | `GATE-HOST-WIN`, `GATE-HOST-LINUX` | Mode: `standalone-closed`. Negative coverage. |
| A12a | No Carbon service traffic in closed mode | Closed configuration; OS packet capture | `Not Run` | `Blocked (GATE-HOST-LINUX)` | None recorded; see A12a below | `GATE-HOST-WIN`, `GATE-HOST-LINUX` | Mode: `standalone-closed`. Negative coverage. |
| A12b | No credentials or tokens in app-owned diagnostics | Closed build; diagnostics and support output | `Not Run` | `Blocked (GATE-HOST-LINUX)` | None recorded; see A12b below | `GATE-HOST-WIN`, `GATE-HOST-LINUX` | Mode: `standalone-closed`. Negative coverage. |
| A12c | Export and diagnostic data contains no personal or credential material | Export writer; diagnostic bundle | `Blocked (GATE-IMPL-EXPORT)` | `Blocked (GATE-IMPL-EXPORT, GATE-HOST-LINUX)` | None; blocked | `GATE-IMPL-EXPORT` | Mode: `fixture`. Export leg blocked; diagnostic leg is A12b. |

## Runnable fixture and negative coverage

These rows are defined so they can be executed against the current implementation
without a provider account. A `Pass` here is evidence about synthetic fixtures, refusal
behavior, or a disposable closed-mode root. It is not evidence of entitled play,
multiplayer, loader support, or real user data.

### A1 — Fresh install, first run, instance creation and relaunch

**Preconditions:** a fresh disposable app data root, no personal library, and a debug
or review build at the tested SHA.

**Procedure:** launch with a disposable root (`--comparison-review`, or a new data
environment plus `--seed-fixtures`), create one vanilla instance, close the launcher
normally, relaunch against the same root, and reopen the instance.

**Pass criteria:** the instance survives relaunch with the same identity and settings;
selection and workspace reopen without a partial profile; no personal library or
existing Minecraft data is read or modified; the created files stay inside the
disposable root. A crash, duplicate identity, lost instance, or write outside the root
fails the row.

**Anchors:** [gpui.md](gpui.md) lines 47-51; `crates/profiles/src/library.rs`;
`crates/gpui-launcher/src/main.rs` profile creation and seed flows.

### A2 — Import a local synthetic `.mrpack`

**Preconditions:** fixture root; a reviewed synthetic `.mrpack` with only safe in-pack
paths; a second archive for the independent-copy case; a malformed or unsafe archive
for negative coverage.

**Procedure:** open **Import pack**, select the reviewed archive, inspect the review
window, confirm once, repeat the same confirmation, then choose the archive again and
confirm. Separately attempt the malformed or unsafe archive.

**Pass criteria:** the first confirmation creates one separate instance and
materializes only reviewed overrides; repeating the same confirmation keeps the same
import identity; re-picking the archive deliberately creates an independent copy; the
malformed or unsafe archive is refused with a typed error and no partial instance. A
loader or remote dependency is reported as pending, not installed.

**Anchors:** [gpui.md](gpui.md) line 61; [gpui-parity.md](gpui-parity.md) line 87;
`crates/pack/src/lib.rs` review/import and repeated-identity tests.

### A3 — Prepare and verify offline

**Preconditions:** fixture root or disposable closed-mode root; network available for
the first preparation; a way to disable or capture OS networking.

**Procedure:** review the combined managed-JDK and game-file plan, prepare once,
confirm the prepared state, disable the network, run **Verify game files**, and run
**Prepare from cache** where a verified cache receipt exists. As a negative case,
attempt an offline verification with a required object deliberately missing.

**Pass criteria:** the online preparation reports byte and file progress and binds the
reviewed metadata digest; offline verification opens no network client and succeeds
only when every required object verifies; the missing-object case fails closed with an
actionable repair instruction and no partial receipt; cancellation or failure leaves
verified objects reusable and never presents a partial install as complete.

**Anchors:** [gpui.md](gpui.md) line 59; [vanilla.md](vanilla.md) line 82;
`crates/vanilla/src/game/`.

### A10 — Interrupted prepare, fixture corruption, storage snapshot and restart

**Preconditions:** fixture root; the `faults` development fixture; a disposable copy
for deliberate corruption.

**Procedure:** interrupt a prepare or review task, restart the launcher, reopen the
affected instance, simulate content loss or corruption through the fixture behavior,
and use the available repair or regeneration action. Confirm the narrow read-only
`game-files-v1` snapshot remains an observation and not a repair or reclaim claim.

**Pass criteria:** the app recovers to a named state without deleting protected
instance content or personal saves; a damaged or missing object is reported with a
repair action; no partial publication is presented as complete; the read-only snapshot
does not hash payloads, decide completeness, or reclaim content. Broad destructive
storage repair and reclaim are outside this row and are not claimed
([storage-repair.md](storage-repair.md) lines 3, 100-112).

**Anchors:** [gpui.md](gpui.md) line 61; [dev-fixtures.md](dev-fixtures.md);
[storage-repair.md](storage-repair.md) lines 104-112.

### A11 — Closed offline policy refuses play

**Preconditions:** unconfigured or credential-free build, disposable root, and a
prepared synthetic instance.

**Procedure:** select the instance, choose **Play**, and choose the offline or
single-player path where the build exposes that choice. Capture the presented blocker
and confirm through the process tree and network capture that no game client was
spawned and no partial launch occurred.

**Pass criteria:** the app surfaces a typed blocker such as
`OfflinePolicyUnavailable`, or the earlier `AccountVerificationRequired` when no
verified account is present; it does not spawn a game client, write a partial
installation, or silently fall back to online play. This is negative coverage of the
closed policy. It does not establish that offline play works.

**Anchors:** `crates/account/src/play.rs` lines 26-27, 48-49, 160-171;
[play-authorization.md](play-authorization.md) line 3.

### A12a — No Carbon service traffic in closed mode

**Preconditions:** `standalone-closed` configuration with Carbon endpoints disabled or
not configured; OS-level capture.

**Procedure:** start capture before launch, exercise A1-A3 and A11 for the capture
window, then stop capture and enumerate remote endpoints.

**Pass criteria:** no connection to a Carbon service endpoint occurs. Public Mojang
metadata retrieval is recorded and explained if a row permits it; provider traffic is
absent unless the row declares `provider-online`. Any unexpected Carbon-domain or
telemetry request fails the row.

**Anchors:** [release-gates.md](release-gates.md) lines 40-44; [privacy policy](../PRIVACY.md).

### A12b — No credentials or tokens in app-owned diagnostics

**Preconditions:** `standalone-closed` build; a disposable root; an attempted account
flow only if the configured build exposes one.

**Procedure:** after the closed-mode exercises, inspect app-owned logs, crash reports,
diagnostics bundles and support output for cookies, bearer tokens, refresh tokens,
account identifiers, server addresses, private paths and personal save names.

**Pass criteria:** no credential, token, reusable session material, personal path or
personal save content is present. Redaction failures fail the row. Account identifiers
belong to a dedicated test identity only and are still redacted in retained evidence.

**Anchors:** [play-authorization.md](play-authorization.md) line 5;
[multiplayer-join.md](multiplayer-join.md) lines 23-26; [support-diagnostics.md](support-diagnostics.md).

## Blocked rows

These rows cannot produce a Pass on the current baseline. The gate names the exact
missing implementation, host or provider prerequisite. They must not be recorded as
`Not Run`, because a run today could only confirm the blocker, not the journey.

### A4 — Entitled standalone world launch

**Blocked by:** `GATE-ACCOUNT`, `GATE-IMPL-PLAY`; Linux also `GATE-HOST-LINUX`.

**Why:** the production account service issues no play decisions, and live offline
single-player and online multiplayer are unavailable
([play-authorization.md](play-authorization.md) line 3). Even with an online-verified
account, `missing_evidence` returns `OfflinePolicyUnavailable` for single-player
([crates/account/src/play.rs](../crates/account/src/play.rs) lines 160-171). The
successful offline evaluator path exists only in deterministic tests.

**Pass criteria when unblocked:** a dedicated entitled test account on a physical host
starts the exact intended client for the selected instance and activation digest, and
the player enters the intended local single-player world with an online-verified
account. The evidence records the tested SHA, account revision without identity, world
identity, process-start and world-entry observations, and the capture window.

### A5 — Save, quit, reopen and verify save integrity

**Blocked by:** `GATE-ACCOUNT`, `GATE-IMPL-PLAY`; Linux also `GATE-HOST-LINUX`. A5 also
depends on A4.

**Why:** save integrity cannot be qualified through a real client until A4 can launch
and enter a world. A protected sample session is not a substitute for real gameplay
evidence.

**Pass criteria when unblocked:** after a real session, quit normally, reopen the same
world, and verify the save is readable and unchanged apart from expected gameplay
writes. A crash, corrupt save, or lost backup fails the row.

### A6 — World backup create, verify and restore

**Blocked by:** `GATE-IMPL-BACKUP`; Linux also `GATE-HOST-LINUX`.

**Why:** the backup service and backup/restore UI are absent; only contract types exist
([world-backups.md](world-backups.md) lines 47-48). There is no operation to exercise.

**Pass criteria when unblocked:** create an immutable backup, verify its manifest and
content, restore it to a disposable instance, and confirm the restored save reopens
without touching the live save or publishing a partial backup. Failure, interruption
and quarantine paths leave a resolvable journal.

### A7 — Portable profile export and re-import

**Blocked by:** `GATE-IMPL-EXPORT`; Linux also `GATE-HOST-LINUX`.

**Why:** the export document is a contract only. There is no writer, preview UI,
foreign-format import, upload or publisher integration ([export.md](export.md) lines
3-6).

**Pass criteria when unblocked:** preview the export plan, confirm the explicit
personal-data choices, write an atomic portable archive, and re-import it into a
disposable root with equivalent bounded profile fields. No personal saves, options,
screenshots, credentials, local paths or server secrets are included by default.

### A8 — Ordinary authenticated multiplayer join

**Blocked by:** `GATE-ACCOUNT`, `GATE-MULTIPLAYER`, `GATE-IMPL-PLAY`,
`GATE-IMPL-JOIN`; Linux also `GATE-HOST-LINUX`.

**Why:** **Join server** is unavailable and the join planner is not invoked with
`OnlineMultiplayer`; there is no join evidence record ([multiplayer-join.md](multiplayer-join.md)
line 9). A copied address, launcher process start or JVM process observed under WSL
does not complete the row.

**Pass criteria when unblocked:** record `ProcessStarted`, `ConnectionAttempted` and
`JoinConfirmed` as distinct phases for the same attempt, with independent confirmation
of the authenticated player reaching the target server. Unknown phase order, duplicate
updates or missing confirmation fail closed.

### A9 — Fabric or Quilt installation and launch

**Blocked by:** `GATE-IMPL-LOADER`; Linux also `GATE-HOST-LINUX`.

**Why:** import records the loader as a pending display string and performs no
installation; vanilla preparation refuses a profile with a loader or pending files
([fabric-quilt-loader-qualification.md](discovery/fabric-quilt-loader-qualification.md)
lines 52-54; [gpui.md](gpui.md) line 61).

**Pass criteria when unblocked:** record the exact loader family and build, install it
with verified artifact provenance, prepare the matching game files, launch on a
physical host, and reach the world or server menu with the loader active. A loader
name in an imported manifest is not installation evidence.

### A12c — Export and diagnostic personal-data check

**Blocked by:** `GATE-IMPL-EXPORT`; Linux also `GATE-HOST-LINUX`.

**Why:** there is no export writer or portable archive to inspect. A12b can inspect
diagnostics, but the export leg cannot be completed.

**Pass criteria when unblocked:** a default export and an explicit opt-in export both
contain only the documented data classes; no credentials, tokens, personal saves,
screenshots, private paths or server secrets appear in the archive or its manifest.

## Evidence record

Each executed row gets one record. Records are redacted and stored outside Git; the
matrix links to the record identifier and the reviewed screenshot set, not to a
private evidence directory.

```text
Row: A1 (or A12a)
Result: Pass | Fail | Blocked (<gate>) | Not Run
Tested SHA:
Artifact and SHA-256:
Host: physical | virtual (virtual never counts for a host cell)
OS, build, compositor, driver and GPU:
Mode: standalone-closed | provider-online | fixture
Preconditions and seeded fixture:
Exact commands or UI steps:
Observed result:
Network capture: interface, window, endpoints observed
Screenshot/log references (redacted):
Operator and date:
Limitations and unresolved follow-ups:
```

A record must name the physical host and tested SHA for a Pass. A screenshot of a
rendered control, a green CI job, a WSL process, or an artifact filename without a
digest is supporting material only and cannot create a Pass.

## Publication

The published result must state the tested combinations, the tested SHA, the operating
systems and hosts, every failure and every limit. It must not aggregate `Not Run` or
`Blocked` cells into a pass percentage, and it must not describe fixture or negative
coverage as gameplay qualification.

The matrix is not a release promotion. Packaging, signing, licensing, update feeds and
publication remain behind `GATE-SIGNING`, `GATE-LICENSE`, `GATE-PUBLISH` and
`GATE-UPDATER` as described in [release-gates.md](release-gates.md). A separate owner
approval is required before any distributable is published.

## Ownership by slice

| Slice | Work | Rows |
| --- | --- | --- |
| 67-S1 | Matrix definition, gates, evidence template and this document | All |
| 67-S2 | Windows closed-mode fixture execution | A1, A2, A3, A10, A11, A12a, A12b |
| 67-S3 | Provider, play, save and multiplayer rows | A4, A5, A8, A9 |
| 67-S4 | Backup, export and export-privacy rows | A6, A7, A12c |
| 67-S5 | Native Linux execution for every unblocked row | All Linux cells |
| 67-S6 | Publication of tested combinations and limits | Completed records only |
