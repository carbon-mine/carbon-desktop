# Join-triggered optional sync states (CDESK-81)

Docs-only slice for CDESK-81, slices 1-3: join-triggered optional sync states.
Slice 4 (external signed sync and join) is blocked on CDESK-53, CDESK-55,
CDESK-57, and the native/account gates CDESK-26 and CDESK-27. Every
verification cell in this document is unrun and is marked
`Pending (Not Run)`.

## Status

- Scope: documentation, state contract, local synthetic-manifest planner spec,
  and UI/service copy boundaries only.
- No Rust, Cargo, UI, installer, or other documentation files are changed by
  this slice.
- No join is claimed. No external signed sync is claimed. Sync remains opt-in
  and join-triggered only.
- All native, WSL, and fixture cells below are `Pending (Not Run)`.

## GPUI-only default

`AGENTS.md:3` establishes GPUI as the sole active frontend and the former
Svelte/Tauri shell as a historical visual reference. `docs/gpui-parity.md:17-37`
records the same reconciliation. `docs/server-bound-instances.md:13` notes that
two existing profile initializers keep the retired workspace source-compatible
while its package is still in CI.

The CDESK-81 plan asks whether pending, cancelled, refused, and retry states
must be exposed in both interfaces. This document scopes those states to GPUI
only. The historical Svelte/Tauri shell keeps its current no-binding interface
unless the owner explicitly extends scope. If the owner selects a different
reading, that decision must be recorded in a follow-up docs/policy change
before implementation slices rely on it.

## Trigger and non-trigger rules

Sync is evaluated only on an explicit **Join server** intent.

- `docs/server-bound-instances.md:5`: opening the editor, selecting an
  instance, and copying an address do not start Minecraft, reach the server,
  resolve DNS, sync a pack, or download content.
- `docs/server-bound-instances.md:7`: Carbon does not currently offer a working
  Join server or Open Minecraft for these instances.
- `docs/multiplayer-join.md:5-9`: a saved binding, copied address, launcher
  process start, or JVM process observed under WSL does not complete a join.

Never sync on selection, details, copy address, or any passive inspection path.

## State machine

The state machine is join-triggered and optional. Generation A is the
policy-eligible, currently playable generation. Generation B is the optional
synced replacement. An interrupted transition to B leaves A intact.

| State | Meaning | Entry condition | Exit / next |
| --- | --- | --- | --- |
| `Idle` | Sync disabled or not requested. Ordinary local-pack path unchanged. | Default; sync not requested or policy ineligible. | `Pending` on explicit Join server with eligible policy. |
| `Pending` | Policy and metadata checks, staging, and verification are in progress. | Explicit Join server with eligible policy and a server-bound address. | `Staged` on full verification; `Cancelled` on user/system cancel; `Refused` on invalid metadata, signature, hash, scope, or policy denial. |
| `Staged` | Generation B is fully verified and staged. Generation A is still active. | All target objects verified; interrupted staging resumed to completion. | `ActiveB` on activation; `Cancelled` to discard pending selection. |
| `Cancelled` | Pending selection discarded. Verified bytes remain available for reuse. | Cancel before activation. | `Idle` or `Pending` on retry; no duplicate publish. |
| `Refused` | Attempt refused before activation. Generation A unchanged. | Invalid metadata, signature, hash, scope, policy denial, unreachable server, or mismatched pack. | `Pending` on retry with corrected input; `Idle` if abandoned. |
| `Retry` | Reuse verified content and continue without duplicating bytes. | Cancelled or interrupted attempt with verified prefix. | `Staged` or `ActiveB` using verified bytes. |
| `ActiveB` | Generation B is active. Pre-B player backup retained. | Activation passes content-reader lease, A health, B health, and save-compatibility checks. | `Rollback` to A when compatible; remains `ActiveB` if save was edited under B. |
| `Rollback` | Return to generation A after verification and compatibility checks. | Save did not require B; A and save compatibility verified. | `Idle`/`ActiveA` with A active. |
| `CompletedNoJoin` | Sync completed but is never reported as a join. | Activation of B finished. | Terminal for sync; join remains governed by CDESK-26. |

Rollback refusal rule: if the save was edited under generation B, its minimum
compatible generation rises and a return to A is blocked. This preserves player
data and prevents an incompatible downgrade.

## Local synthetic manifest planner spec

The planner is a pre-join, local-only planning layer over synthetic manifests.
It performs no network access, no DNS lookup, no server probe, no account check,
and no signed-registry verification. It reuses the A/B transaction semantics in
`crates/store/src/lib.rs:367-569` and the staged-import journal in
`crates/profiles/src/storage.rs:206-321`.

### Inputs

- Instance identifier and normalized server address
  (`crates/profiles/src/server.rs:166-183` for the local join-readiness model).
- Current generation A selection and its health.
- Synthetic manifest B (locally authored, labeled, disposable) describing the
  intended replacement object set.
- Policy eligibility flag from the explicit Join server intent.
- Player save compatibility marker (`requires_b`).

### Outputs

- Plan decision: `eligible`, `ineligible`, or `refused` with a typed reason.
- Staged object plan: added, removed, and retained items for review.
- Resume/cancel/interrupt checkpoints with completed position.
- Activation result: success, deferred (content reader active), refused, or
  rollback result.
- Reuse counters: source bytes added vs verified bytes reused.

### Phases

1. **Review** lists added, removed, and retained items. No content is written.
2. **Stage** journals the interrupted state before writing content, publishes
   verified objects one at a time, and records the completed position. An
   explicit interrupt stops after the first verified object; an interrupt of a
   fully staged update pauses before activation.
3. **Resume** rechecks the journaled prefix and verifies remaining objects.
4. **Cancel** discards the pending selection. Verified objects remain available
   for reuse. No duplicate publish occurs.
5. **Activate** checks for a live content reader, re-verifies A for rollback and
   every target object, refreshes the pre-B player backup, and publishes the
   library index with one same-volume rename.
6. **Rollback** verifies the retained A selection and the current save's
   compatibility before changing that same index.

### Invariants

- Generation A remains playable on any interrupted transition to B.
- Verified bytes are reused on retry; no duplicate publish.
- Player data, saves, settings, and profile identity are preserved per
  `docs/retention.md`.
- A save edited under B raises its minimum compatible generation and blocks
  rollback to A.
- Sync completion is never reported as a join.
- Staging never mutates generation A.
- Activation is deferred while a content reader holds a lease.
- Repair operates only on immutable objects.

### Synthetic-manifest constraints

- Manifests are local, labeled, disposable, and synthetic. No real mod,
  registry, provider, account, or game process participates.
- Inputs are limited to application-owned identifiers and manifest references.
  No path, file contents, URL, executable, or command argument input is
  accepted from untrusted sources.
- The planner must pass the same crash/recovery expectations as the fixture
  store: process exit before and after publication leaves a complete old or new
  generation with player data intact.

## UI and service copy boundaries

GPUI owns presentation, user intent, focus, and copy. Shared Rust services own
commands, authoritative state, and local storage. Named operations are exposed
to GPUI; decisions stay in services.

### GPUI responsibilities

- Render pending, cancelled, refused, and retry states.
- Route explicit Join server intent to the service layer.
- Show manual fallback (copy server address) when sync is unavailable or
  refused.
- Preserve selection/details/copy paths as zero-network, zero-sync.
- Keep accessibility and keyboard flows consistent with `docs/gpui-parity.md`.

### Service responsibilities

- Evaluate policy eligibility and metadata validity.
- Stage, verify, activate, cancel, retry, and roll back.
- Preserve player data and backups.
- Report typed refusal reasons without exposing secrets or unrelated paths.
- Never auto-sync on selection or details.

### Copy boundary rules

- "Join server" is only available when the local pack is qualified and the
  protected launch path is available; otherwise show the readiness message from
  `crates/profiles/src/server.rs:166-183`.
- Sync progress copy must distinguish staging, verification, activation, and
  completion. It must never imply a join.
- Cancelled copy must state that verified bytes remain available for reuse.
- Refused copy must state that generation A remains unchanged and provide a
  manual fallback.
- Retry copy must state reuse of verified content and no duplicate publish.
- Rollback copy must state the save-compatibility rule when refused.
- The historical Svelte/Tauri shell exposes no sync state and no binding
  interface.

## Rollback and player-data preservation

Player data is preserved per `docs/retention.md`: instance player data, saves,
settings, and profile identity remain across sync attempts. Shared immutable
objects are retained conservatively. The store refreshes the pre-B backup
atomically on each activation, including after a compatible rollback. A
compatible rollback switches immutable content and keeps current player files.
Editing a save under B raises its minimum compatible generation and blocks a
return to A.

## Acceptance matrix

All cells are unrun.

| Case | Expected | Status |
| --- | --- | --- |
| Sync disabled or not requested | No sync; ordinary local-pack path unchanged. | Pending (Not Run) |
| Selection, details, or copy address | Zero network, zero sync. | Pending (Not Run) |
| Interrupted B transition | Policy-eligible A remains playable. | Pending (Not Run) |
| Invalid metadata, signature, hash, or scope | Refused before activation; A unchanged. | Pending (Not Run) |
| Cancel and retry | Verified bytes reused; no duplicate publish. | Pending (Not Run) |
| Save edited under B | Rollback refused per compatibility rule. | Pending (Not Run) |
| Unreachable server or mismatched pack | Unavailable or refused, with manual fallback. | Pending (Not Run) |
| Sync completes without join | Never reported as a join. | Pending (Not Run) |

## Dependencies and blocked slice 4

Slice 4 (external signed sync and join) is blocked and is not implemented by
this document:

- CDESK-53: contract and signed fixtures.
- CDESK-55: A/B qualification.
- CDESK-57: publication and join.
- CDESK-26: real authorized online-mode server, native Windows and Linux, and
  approved application registration; evidence must distinguish process start,
  connection attempt, and confirmed in-game join.
- CDESK-27: approved account reference and entitlement check, protected runner,
  exact qualified game and loader combination, and independent connection
  verification.

`docs/discovery/README.md:107-118` records the C1/C2 managed contract handoff
required before external managed sync. Until that handoff arrives, only labeled
controlled local manifests may exercise the shared install/cache/journal path.
A local manifest experiment supplies no published protocol identity.

## Verification scope

All native, WSL, fixture, and UI walkthrough cells are `Pending (Not Run)`.
No Cargo commands were run for this slice.

## Anchors

Verified against `origin/main`:

- `AGENTS.md:3` - GPUI is the sole active frontend.
- `docs/server-bound-instances.md:3-13` - binding is passive; opening, selecting,
  and copying start no game, reach no server, resolve no DNS, and sync nothing.
- `docs/server-bound-instances.md:19-20` - the CDESK-27 and CDESK-26 gates.
- `crates/profiles/src/server.rs:166-183` - join readiness reports an unqualified
  pack rather than implying a join.
- `crates/profiles/src/storage.rs:206-321` - staged import journal, `.pack-{id}`
  staging, completion marker, and recovery that preserves ambiguous state.
- `crates/store/src/lib.rs:367-569` - stage B while A serves, interrupt/resume/
  cancel, activate with health and save-compatibility checks, guarded rollback.
- `docs/storage.md:28-35` - transactional recovery rules.
- `docs/storage.md:62-80` - loopback HTTP transfer and exclusions for signed
  registry, external provider downloads, and game-visible filesystem views.
- `docs/retention.md:13-21` - data-class inventory and preservation guarantees.
- `docs/retention.md:22-31` - default preservation guarantees.
- `docs/multiplayer-join.md:3-9` - current state and readiness model.
- `docs/multiplayer-join.md:11-21` - join phases.
- `docs/multiplayer-join.md:37-46` - admission and readiness gates.
- `docs/multiplayer-join.md:49-58` - external qualification gates.
- `docs/multiplayer-join.md:60-62` - non-goals.
- `docs/gpui-parity.md:17-37` - Svelte/Tauri reconciliation and GPUI sole
  frontend.
- `docs/discovery/README.md:107-118` - CDESK-53 contract and fixture handoff
  required before external managed sync.
