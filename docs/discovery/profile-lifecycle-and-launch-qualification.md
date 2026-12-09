# Profile lifecycle and direct launch qualification matrix (CDESK-106)

Status: **docs-only qualification contract**. This document defines acceptance criteria and a
qualification matrix for profile creation, cloning/copying, deletion safety, and direct launch
from Library/Worlds. It is not an implementation report and not evidence that any case has been
executed. No Cargo command was run for this document.

Source of record: [CDESK-106](https://carbonpanel.atlassian.net/browse/CDESK-106) description
and implementation-plan comment `13207` (1 December 2026), plus
[library modes and Carbon-managed worlds](library-modes-worlds.md). Code anchors were read from
`origin/main` at `a0187f08f45a2173eb649ed628ec28f49d9e85ab`; the plan comment states its own
base as `6facc33`, and the anchors it cites still resolve at this commit.

## Scope and boundary

- This slice gates public activation of Worlds-mode actions. The shipped read-only preview must
  not claim create, copy, delete or direct launch, and this matrix does not activate them.
- Managed-world records remain reserved. An existing profile is never silently relabelled
  `Managed`; a world identity stays `(instance UUID, exact save-directory name)` and
  `level.dat` is never parsed for identity.
- Every mutation must be transactional: refuse unsafe paths, preserve saves and settings,
  refuse duplicate or ambiguous IDs, enforce destination version/loader compatibility and the
  supported shared/managed instance policy, tolerate concurrent launchers and restart at every
  stage, and never report success for an unverified game entry.
- Out of scope here: Rust, Cargo, UI changes, mode-switch verification (CDESK-107), navigation
  work, folder grouping, migration or adoption of existing profiles, server join, bulk import,
  and any public activation of Worlds actions.

## Baseline at `origin/main` `a0187f0`

| Anchor | What is present today |
| --- | --- |
| `crates/profiles/src/lib.rs:103-117` | `ProfileAction` has `Create`, `Edit` and `Clone` only; there is no profile `Delete` action. |
| `crates/profiles/src/lib.rs:299-316` | `change` and `change_if_current` publish profile records under the library lock with a revision guard for clone/edit. |
| `crates/profiles/src/storage.rs:104-139`, `:350-374` | Shared lock for reads, exclusive lock for writes; `publish` stages `*.next`, `sync_all`, renames and syncs the directory (no-op directory sync off Unix). |
| `crates/profiles/src/library.rs:40-61`, `:63-92` | `WorldId` is instance UUID plus exact directory; `WorldBacking` classifies Local/Imported/ServerBound, `Managed` is reserved; `WorldLaunch::Unavailable` is the only launch value. |
| `crates/profiles/src/library.rs:127-135`, `:196-206` | A world with a scan issue is visible but not silently recommended; projection snapshots profiles, drops the lock, then scans. |
| `crates/profiles/src/targets.rs:13-19`, `:99-151`, `:161-172` | Caps (64 destinations, 64 labels, 4096 entries, 256 KiB); save scan validates ancestors and entries with `symlink_metadata`, requires an ordinary `level.dat`, records observed rejected names, and reports incomplete scans; unreadable paths are errors, never absence. |
| `crates/profiles/src/world_preview.rs:15-22`, `:59-84` | `EntryKey` carries instance, monotonic sequence, destination and dimension; `record_confirmed_entry` rejects an older or equal sequence and supplies no entry evidence by itself. |
| `crates/session/src/lib.rs:103-114`, `:226-234` | `RunPhase` covers Starting/Running/Stopping/Draining/Finishing/Finished; `active_runs` and `inspect` expose a redacted live view. |
| `crates/session/src/reservation.rs:10-13`, `:28-57` | Pending-run record and header fence a lost launcher; admission is published with `persist_noclobber`. |
| `crates/vanilla/src/game/launch/arguments.rs:138-158` | All four Quick Play features resolve to `false`; unknown features are `PlanError::UnsupportedRule`. |
| `crates/vanilla/src/game/launch/tests.rs:120-127` | Locked argument test asserts `--quickPlayMultiplayer` is absent. |
| `docs/gpui.md:57` | Ships the explicit statement that direct launch is unavailable while protected launch and entry are unqualified. |
| `docs/discovery/library-modes-worlds.md:179-184`, `:211-217` | Managed operations are gated on this slice; this checkout implements only the mode preference, read-only projection and reachable preview. |

No public create/copy/delete/direct-launch operation for a projected world exists at this base.
Plan slices 5A–5H in comment `13207` describe the future work; nothing in this document asserts
that those slices are implemented.

## Evidence vocabulary

| Status | Meaning | Claim allowed |
| --- | --- | --- |
| `Unit/tempdir (existing test)` | A checked-in unit test exercises the synthetic/tempdir behaviour. Its source was read, **not executed** in this docs PR. | Host-side logic of that test only; no native OS or game claim. |
| `Pending (Not Run) — unit/tempdir` | No checked-in unit test covers the case. | None; the expected outcome is a contract draft. |
| `Pending (Not Run) — native OS` | Windows, Linux or macOS native observation, including reparse points, native locks, quarantine and restart. | None. |
| `Pending (Not Run) — gameplay` | A real game process, observed world entry or save reopening. | None. |
| `N/A — no game process` | The case is metadata or planning only. | No gameplay claim is applicable. |

Every native-OS cell below is `Pending (Not Run)` because this PR performs no native run. A green
hosted CI run would be build, lint and test evidence only, never native OS or gameplay evidence.
WSL filesystem checks, if added later, remain filesystem evidence only.

## Acceptance criteria

### A. Profile creation

- **AC-C1**: A profile gets a generated UUID, never derives a path from a display name, and a
  name is validated (1–80 characters, no control or directional formatting characters).
- **AC-C2**: The profile index is written under the exclusive library lock with a staged
  `*.next`, `sync_all` and atomic rename; a crashed write leaves the previous index readable.
- **AC-C3**: A newly created profile has no worlds until a real save directory with an ordinary
  `level.dat` exists; Carbon never fabricates a world or a `level.dat`.
- **AC-C4**: Creation during an active or pending run for the instance, or from a second
  launcher without the lock, is refused with an actionable message rather than duplicating data.
- **AC-C5**: Native Windows, Linux and macOS creation, first-use serialization and restart
  reads are observed on a disposable root.

### B. Cloning / copying

- **AC-K1**: A profile clone has a new UUID and independent settings; editing the clone does not
  change the source profile or any other profile.
- **AC-K2**: A world copy is a transaction: stage under `saves/.carbon-stage-<op uuid>`, copy
  each entry with a no-follow check, exclude `session.lock`, fsync files and the staged
  directory, then publish by rename. Any injected failure removes the stage and leaves the
  source unchanged with no half world visible.
- **AC-K3**: A copy never overwrites an existing destination. Collision checks compare
  case-insensitively while preserving stored spelling, and a copied save gets a new save
  directory and therefore a new `WorldId`; display-name collisions stay distinct.
- **AC-K4**: The destination's Minecraft version and loader must be compatible. Imported-pack
  loader requirements and server-bound profiles are respected; `Managed` is not assigned.
- **AC-K5**: Links, junctions, reparse points at any depth, traversal outside `game/saves`, and a
  file where a directory is expected are refused; rejected names are recorded, never reported
  as missing and never replaced.
- **AC-K6**: Mutation is refused while a run is Starting/Running/Stopping/Draining/Finishing or
  a pending-run record still fences the instance. A restart at each stage, a second launcher,
  the 4096-entry and 64-destination caps, and progress/cancel on a large world are qualified.

### C. Deletion safety

- **AC-D1**: No public delete exists in this checkout. Removing a library folder changes only
  the folder record and never a profile, save, target or launch preference.
- **AC-D2**: A future world delete moves the save directory to
  `personal/world-trash/<op uuid>/<directory>` and writes an operation manifest atomically. No
  direct recursive delete of user data; restore from the manifest is available.
- **AC-D3**: A failed delete leaves the world either present and unchanged or fully quarantined
  with a restore path. Final purge is a separate explicit, qualified action, not part of delete.
- **AC-D4**: Delete refuses a live or fenced run, a second launcher mid-operation, unsafe paths,
  and restart during any stage; the original is never lost to a partial move.
- **AC-D5**: Native OS qualification covers Windows reparse points/junctions, Linux symlinks,
  macOS equivalents, cross-volume behaviour of the trash move, and post-restart restore.

### D. Direct launch from Library/Worlds

- **AC-L1**: The UI states that direct launch is unavailable; `WorldLaunch::Unavailable` remains
  the only value. Selection, details, a passive target preference, a projected `level.dat` and a
  map capture are not entry evidence.
- **AC-L2**: Launch planning keeps singleplayer, multiplayer and Realms Quick Play features
  disabled and does not accept the `${quickPlaySingleplayer}` or `${quickPlayMultiplayer}`
  substitution unless an explicit, separately qualified plan input enables singleplayer only.
- **AC-L3**: Direct launch is wired to a protected run and to an observed game event. Only a
  monotonic `EntryKey` from the qualified observer may advance a world from unavailable; an
  older sequence or an out-of-band provider response is ignored.
- **AC-L4**: No success is reported without confirmed entry into the requested save. The
  multiplayer and Realms arguments stay absent, and server-bound profiles keep their existing
  server-address behaviour with no implied direct join.
- **AC-L5**: Concurrent launchers, a lost launcher with a pending-run record, run-phase
  refusal, restart recovery and failure reporting are qualified before any UI activation.
- **AC-L6**: Native Windows, Linux and macOS gameplay reaches the chosen save, preserves saves
  and settings on exit, and confirms that no test credentials or private library data enter
  logs, evidence or Git.

## Qualification matrix

`Covered` means a checked-in unit/tempdir test exists for that row; this docs PR did not run it.
`Pending (Not Run)` is the status of every unexecuted native-OS, gameplay and unimplemented
unit case. Gates name the ticket that must supply the missing capability before the row can be
qualified; a gate is not evidence.

### A. Profile creation

| ID | Case | Expected outcome | Source / contract anchor | Unit / tempdir | Native OS | Gameplay | Gate |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P1 | Create with valid and invalid names | Generated UUID; name normalized and validated; no path is built from the name | `crates/profiles/src/lib.rs:103-117`, `:119-129`; `crates/profiles/src/tests.rs:224-251`, `:253-287` | Covered: `creates_edits_and_clones_without_sharing_settings_or_using_names_as_paths`, `invalid_fields_names_options_and_unknown_ids_preserve_the_last_index` | Pending (Not Run) | N/A — no game process | None for the existing unit case |
| P2 | Publish index and serialize first use | `*.next` staged, synced, renamed; previous index survives a crash; four processes keep four distinct profiles | `crates/profiles/src/storage.rs:121-139`, `:350-374`; `crates/profiles/src/tests.rs:351-379` | Covered: `separate_processes_serialize_first_use_and_keep_every_created_profile` | Pending (Not Run) | N/A — no game process | None for the existing unit case |
| P3 | Create then inspect worlds | Fresh profile lists no world; a folder without ordinary `level.dat` is not a world | `crates/profiles/src/library.rs:410-423`; `crates/profiles/src/targets.rs:99-151` | Covered: `missing_level_data_does_not_invent_a_world` | Pending (Not Run) | N/A — no game process | None for the existing unit case |
| P4 | Create during a live or fenced run | Refused with an actionable diagnostic; no duplicate profile or directory | `crates/session/src/lib.rs:103-114`, `:226-234`; `crates/session/src/reservation.rs:10-13` | Pending (Not Run) — unit/tempdir | Pending (Not Run) | N/A — no game process | Blocked (CDESK-31, CDESK-24) |
| P5 | Native create, restart and persistence | Profile and ID retained after restart on each OS; no real library touched | `crates/profiles/src/storage.rs:104-139` | Pending (Not Run) — unit/tempdir | Pending (Not Run) | N/A — no game process | Pending (Not Run) |

### B. Cloning / copying

| ID | Case | Expected outcome | Source / contract anchor | Unit / tempdir | Native OS | Gameplay | Gate |
| --- | --- | --- | --- | --- | --- | --- | --- |
| K1 | Clone a profile | New UUID; settings and Java choices do not leak between profiles | `crates/profiles/src/lib.rs:113-117`, `:195-219`; `crates/profiles/src/tests.rs:190-222` | Covered: `java_selection_survives_reopen_and_clones_independently`, P1 clone assertions | Pending (Not Run) | N/A — no game process | None for the existing unit case |
| K2 | Transactional world copy | Stage with no-follow copy, exclude `session.lock`, fsync, rename publish; injected failure removes stage and leaves source intact | Comment `13207` slices 5C; `crates/profiles/src/targets.rs:161-172` | Pending (Not Run) — unit/tempdir | Pending (Not Run) | N/A — no game process | Blocked (CDESK-32, CDESK-31) |
| K3 | Collision, overwrite and IDs | No overwrite; case-insensitive collision check; copy gets a new directory and new `WorldId`; duplicate display names stay distinct | `crates/profiles/src/library.rs:40-61`, `:340-390`; comment `13207` slice 5A | Covered for projection identity: `projection_keeps_duplicate_names_and_server_bound_sources_distinct`, `world_identity_is_the_exact_directory_even_when_the_label_changes`; copy itself Pending (Not Run) | Pending (Not Run) | N/A — no game process | Blocked (CDESK-32) |
| K4 | Version, loader and source policy | Compatible destination required; imported loader and server-bound behaviour respected; no `Managed` relabel | `crates/profiles/src/library.rs:63-92`, `:393-407`; `docs/discovery/library-modes-worlds.md:130-133` | Covered for classification only: `backing_sources_are_explicit_and_do_not_relabel_existing_profiles`; copy policy Pending (Not Run) | Pending (Not Run) | Pending (Not Run) for imported-loader gameplay | Blocked (CDESK-32, CDESK-24) |
| K5 | Links, reparse points and traversal | Refused at any depth and outside `game/saves`; observed rejected names are not reported as missing | `crates/profiles/src/targets.rs:99-151`, `:161-172`; `crates/profiles/src/storage.rs:18-49` | Covered for read-only scan on Unix: `launcher_never_selects_linked_or_removed_worlds`; Windows junctions and mutation Pending (Not Run) | Pending (Not Run) | N/A — no game process | Blocked (CDESK-32) |
| K6 | Concurrency, restart and scale | Live-run/pending-run refusal; restart at each stage; 4096 entries and 64 destinations; progress reports and cancels | `crates/session/src/lib.rs:103-114`; `crates/session/src/reservation.rs:28-57`; `crates/profiles/src/targets.rs:13-19`, `:470-551` | Partly covered for scan limits: `over_limit_save_scan_keeps_destination_crud_and_revision_guards`; copy concurrency Pending (Not Run) | Pending (Not Run) | Pending (Not Run) for large-world cancel | Blocked (CDESK-31, CDESK-32) |

### C. Deletion safety

| ID | Case | Expected outcome | Source / contract anchor | Unit / tempdir | Native OS | Gameplay | Gate |
| --- | --- | --- | --- | --- | --- | --- | --- |
| D1 | Current delete surface | No public profile or world delete; folder remove touches only `folders.json` | `crates/profiles/src/lib.rs:103-117`; `crates/profiles/src/folders/tests.rs:93-178` | Covered: `empty_library_starts_flat_and_creates_the_folder_file_only_on_write`, `rename_move_and_remove_only_change_the_folder_file_and_never_instance_data` | Pending (Not Run) | N/A — no game process | None for the existing boundary |
| D2 | Quarantine and manifest | Save moved to `personal/world-trash/<op uuid>/<directory>`; manifest published atomically; restore path available; no recursive delete | Comment `13207` slice 5D; `crates/profiles/src/storage.rs:350-374` | Pending (Not Run) — unit/tempdir | Pending (Not Run) | N/A — no game process | Blocked (CDESK-47, CDESK-31) |
| D3 | Failed or interrupted delete | Original unchanged or fully quarantined; no half world in the library; final purge is a separate explicit action | Comment `13207` slice 5D; `crates/profiles/src/library.rs:122-135` | Pending (Not Run) — unit/tempdir | Pending (Not Run) | N/A — no game process | Blocked (CDESK-47) |
| D4 | Live run, second launcher and restart | Refused while a run phase or pending record fences the instance; no data loss after restart at any stage | `crates/session/src/lib.rs:226-234`; `crates/session/src/reservation.rs:10-13` | Pending (Not Run) — unit/tempdir | Pending (Not Run) | N/A — no game process | Blocked (CDESK-31, CDESK-24) |
| D5 | Native quarantine and restore | Windows reparse points/junctions, Linux symlinks, macOS equivalents and cross-volume trash moves preserve saves and restore correctly | `crates/profiles/src/storage.rs:18-49`; `crates/profiles/src/targets.rs:161-172` | Pending (Not Run) — unit/tempdir | Pending (Not Run) | Pending (Not Run) for restored-save reopen | Blocked (CDESK-47) |

### D. Direct launch from Library/Worlds

| ID | Case | Expected outcome | Source / contract anchor | Unit / tempdir | Native OS | Gameplay | Gate |
| --- | --- | --- | --- | --- | --- | --- | --- |
| L1 | Truthful unavailable state | `WorldLaunch::Unavailable` only; UI states direct launch is unavailable; selection, target preference and map capture are not entry evidence | `crates/profiles/src/library.rs:86-92`, `:236`; `docs/gpui.md:57`; `crates/profiles/src/world_preview.rs:121-164` | Covered: `captures_and_passive_target_inventory_are_not_entry_evidence`, projection test asserting all launches unavailable | Pending (Not Run) | N/A — no game process | None for the existing truthful state |
| L2 | Quick Play remains disabled | Four features resolve false; no singleplayer/multiplayer substitution accepted; multiplayer argument absent | `crates/vanilla/src/game/launch/arguments.rs:138-158`; `crates/vanilla/src/game/launch/tests.rs:120-127` | Covered: `rule_order_platform_and_classpath_are_deterministic` (absence assertion) | Pending (Not Run) | N/A — no game process | None for the existing disabled state |
| L3 | Enable singleplayer only behind explicit plan input | Exact `--quickPlaySingleplayer <save-folder>` command proved in a locked test; multiplayer and Realms stay disabled | Comment `13207` slice 5F; Mojang Quick Play article linked in `docs/discovery/library-modes-worlds.md:28-47` | Pending (Not Run) — unit/tempdir | Pending (Not Run) | Pending (Not Run) | Blocked (CDESK-24) |
| L4 | Confirmed entry observation | Only an observed event with a monotonic sequence advances a world; older sequences and old provider responses ignored; no success without entry | `crates/profiles/src/world_preview.rs:15-22`, `:59-105`, `:166-215` | Covered: `scopes_worlds_dimensions_and_server_joins_independently`, `an_old_provider_response_cannot_overwrite_a_newer_request_or_visit`; live observer Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Blocked (CDESK-84, CDESK-24) |
| L5 | Concurrent launchers and restart | Live run phases and pending-run record refuse mutation/launch; restart recovery is deterministic; failures are actionable | `crates/session/src/lib.rs:103-114`, `:226-234`; `crates/session/src/reservation.rs:10-57` | Pending (Not Run) — unit/tempdir | Pending (Not Run) | Pending (Not Run) | Blocked (CDESK-24) |
| L6 | Native gameplay into the chosen save | On each OS the game enters the requested save, saves/settings survive exit, and no credentials or private library data leak into logs or evidence | `docs/discovery/library-modes-worlds.md:28-34`, `:187-209`; comment `13207` gate constraints | Pending (Not Run) — unit/tempdir | Pending (Not Run) | Pending (Not Run) | Blocked (CDESK-24, CDESK-84) |

## Gate summary

- `CDESK-31` (instance lifecycle) owns the directory that copy and delete mutate.
- `CDESK-32` (selective clone) supplies the copy choices and independent-save transaction.
- `CDESK-47` (backup/restore) supplies the quarantine guarantee for delete.
- `CDESK-24` and `CDESK-84` supply protected launch and observed world entry.
- `CDESK-106` itself gates public activation of Worlds-mode actions; `CDESK-107` starts after
  5H and must not run in parallel on the same files.
- Every future code PR still needs design seed, rustfmt, strict Clippy, locked workspace tests
  and the six-target **Desktop CI Gate**, plus independent review. Those checks are not part of
  this docs-only PR and do not substitute for the native OS and gameplay cells above.

## Verification performed for this document

- Read `AGENTS.md`, live `CDESK-106` (description and comment `13207`), and
  `docs/discovery/library-modes-worlds.md`.
- Re-read the cited code and test anchors at `origin/main` `a0187f0`; no source file was edited.
- No Cargo command was run; no native app, game process, sign-in or real player library was used.
- This PR changes only `docs/discovery/profile-lifecycle-and-launch-qualification.md`.
