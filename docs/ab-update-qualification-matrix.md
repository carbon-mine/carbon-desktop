# A/B update qualification matrix (CDESK-55)

This document is the Slice 1 docs deliverable for `CDESK-55`, plan comment `13188`.
It is a **qualification matrix and contract draft**, not a report that any case has been
run. All evidence named here is **local fixture evidence or contract-draft only**. No
signed-registry, provider-download, gameplay, protected-execution or release-promotion
qualification is claimed.

`CDESK-53` ("Obtain the versioned sync contract and independent test registry") is
`To Do` and supplies no signed A/B contract, trust anchors or reference registry.
Therefore **signed-registry interop is not claimed anywhere in this document**, and every
signed-registry cell below is `Pending (Not Run)`.

## Base and verification

Anchors were re-verified with `git show` against `origin/main` at
`08a24de5cf7fa79ec79a01cfc9133b575edfdacd`
(`docs(discovery): link social integration deferral (CDESK-88 follow-up) (#119)`).
The `docs/release-gates.md` anchors were re-checked on 2026-12-07 for the CDESK-77 S1
release-evidence-record change.
Plan comment `13188` states its base as `16d802c0`; the store, fixture, storage and
owner-review anchors it cites still resolve at `08a24de5`, with the line numbers re-derived
for that commit below. The only movement since `74be17f` is seven inserted lines at
`crates/store/src/lib.rs:18-24`, so every store anchor after line 18 moved by seven.
Every code anchor in this document is the re-verified one.

## Scope

### In scope

- The ten A/B acceptance cases from plan comment `13188`.
- Expected outcomes, required evidence artifacts and the `CDESK-53` gate column.
- The local fixture / contract-draft labels for each row.
- The safety rules carried from the plan.

### Out of scope

- Any Rust, Cargo, GPUI, Tauri or UI change. This slice is prose only.
- Running qualification. Every qualification cell in this matrix is `Pending (Not Run)`.
- Signed-registry replay. Blocked on `CDESK-53`.
- Gameplay-visible filesystem, install or launch qualification. That belongs to
  `CDESK-57`.
- Release promotion. A matrix row is supporting evidence only; see
  `docs/release-gates.md`.

## Evidence classes

| Class | Meaning | Claim allowed here |
| --- | --- | --- |
| `local` | Existing local fixture behaviour in `crates/store` | Behaviour of the inert fixture only |
| `fixture` | Deterministic inert blobs and JSON player files | No provider, registry, account or game process |
| `contract-draft` | Expected outcome and record shape defined by this document | No implementation or run result |
| `pending-external` | Protected execution or signed registry | Never claimed; cell stays `Pending (Not Run)` |

The store is a **local, fixed-input fixture store** (`crates/store/src/lib.rs:1`). It has no
game, provider, registry, account or game-process participation. Its six objects are
deterministic inert bytes with checked-in seeds and digests
(`crates/store/src/fixtures.rs:1-63`).

## Acceptance matrix

`Pending (Not Run)` appears in every qualification cell because this docs slice performs
no run. `Blocked (CDESK-53 To Do)` in the gate column means the signed-registry replay
cannot start until `CDESK-53` supplies a contract.

| ID | Case | Expected outcome | Evidence artifact (local / fixture / contract-draft) | Local fixture (slice 2) | Protected execution (slice 4) | Signed registry (slice 5) | CDESK-53 gate |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Q1 | Interrupt before or after object publish | Resume completes; A stays active and playable | `crates/store/src/lib.rs:374-407` (stage journals interrupted phase and keeps A active); `docs/storage.md:28-34` | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Blocked (CDESK-53 To Do) |
| Q2 | Cancel from review, staged or interrupted | Returns to idle; active generation unchanged | `crates/store/src/lib.rs:456-461` (cancel resets phase and progress); `docs/storage.md:30-31` | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Blocked (CDESK-53 To Do) |
| Q3 | Shared file between A and B | Reused, not refetched; counters attribute bytes correctly | `crates/store/src/fixtures.rs:1-63`; `crates/store/src/lib.rs:305-331` (validity check before reuse); `docs/storage.md:22-26`, `:48-56` | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Blocked (CDESK-53 To Do) |
| Q4 | Activate B | Only when staged and both generations healthy | `crates/store/src/lib.rs:462-507` (activate path); `:333-340` (healthy); `docs/storage.md:32` | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Blocked (CDESK-53 To Do) |
| Q5 | Rollback to A | Only when save is compatible | `crates/store/src/lib.rs:465-474` (rollback requires idle phase and B active); `:488-491` (save compatibility check); `docs/storage.md:32` | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Blocked (CDESK-53 To Do) |
| Q6 | Save edited under B | Rollback refused; pre-B backup preserved | `crates/store/src/lib.rs:488-491` (refusal when `save.requires_b`); `:409-422` (pre-B backup); `docs/storage.md:16` | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Blocked (CDESK-53 To Do) |
| Q7 | Shared-digest corruption | Repaired; unrelated instances unaffected | `crates/store/src/lib.rs:508-531` (repair visits needed objects); `:532-547` (simulate damage); `docs/storage.md:26` | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Blocked (CDESK-53 To Do) |
| Q8 | Full disk or partial response | No partial published object; retry reuses verified bytes | `crates/store/src/lib.rs:305-331` (verify before publish); `docs/storage.md:33-34` (atomic write and pre-mutation read rules), `:58` (store tests cover a simulated full disk), `:66` (a response closed halfway through staging discards the partial object, keeps A and its save, then resumes) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Blocked (CDESK-53 To Do) |
| Q9 | Parallel command or content lease | Refused with an actionable diagnostic; retry after the relevant content reader exits (observed semantics - the store does not queue or defer) | `crates/store/src/lib.rs:305-331` (`ensure` reuses already-verified bytes without a lease check, and only a fetch miss calls the cross-instance reader check at `:288-303`, which returns "A fixture instance is using this content. Close its reader and retry."); `:475-478` (activation checks the target instance's reader lease and refuses with "Activation is waiting for this instance's content reader to exit."); `docs/storage.md:17`, `:34` | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Blocked (CDESK-53 To Do) |
| Q10 | Invalid metadata or content | Rejected before activation; A untouched | `crates/store/src/lib.rs:380-382` (healthy A required before staging); `:263-286` (digest and length verification); `docs/storage.md:20` | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Blocked (CDESK-53 To Do) |

## Safety rules carried from the plan

- Never activate unverified B; never discard A until rollback safety holds.
- Cancellation preserves only verified immutable objects, never player data.
- Repair is limited to immutable objects; no silent rewrite of saves or settings.
  Retention rules are in `docs/retention.md` (`docs/retention.md:30`, `:56-60`).
- A green hosted or virtual CI run is build, test and lint evidence only; it is not
  gameplay or provider qualification (`docs/release-gates.md:56`).

## Non-goals and gates

- No claim of signed-registry qualification: blocked by `CDESK-53`.
- No provider-download claim beyond the app-owned allowlisted loopback fixture
  (`docs/storage.md:62-68`).
- No gameplay-visible filesystem, install or launch qualification; the protected runtime
  host and join qualification are owned by `CDESK-57`
  (the CDESK-57 qualification runbook, PR #117). This matrix supplies the A/B release
  cases that the `CDESK-57` runbook consumes; it does not gate the runtime host on itself.
- This ticket blocks `CDESK-57` and `CDESK-81`, so its evidence format must be
  reusable by both. The `CDESK-57` gate on "CDESK-55 staged A/B qualification" refers to
  these A/B release cases and their evidence shape, not to the runtime host, which
  `CDESK-57` owns.
- A qualification record here is supporting evidence, not release promotion
  (`docs/release-gates.md:20-26`, `:51`).

## Local M0 record

`docs/owner-review.md:6` already records that an interrupted update to B leaves A
playable and that retry verifies B before activation. That record also states that
signed-registry and gameplay evidence remain pending, which is consistent with this
matrix.

## Anchor index

All line numbers verified at `origin/main` `08a24de5`, except the `docs/release-gates.md`
anchors, re-checked on 2026-12-07 for CDESK-77 S1. Store anchors after
`crates/store/src/lib.rs:18` moved by seven lines relative to `74be17f`.

| Anchor | What it establishes |
| --- | --- |
| `crates/store/src/lib.rs:1` | Local, fixed-input fixture store; no game or provider access |
| `crates/store/src/lib.rs:49-53` | `Generation { A, B }` |
| `crates/store/src/lib.rs:55-62` | `Phase { Idle, Review, Interrupted, Staged }` |
| `crates/store/src/lib.rs:91-102` | `InstanceView` exposes generation, phase, health, revisions and review diff |
| `crates/store/src/lib.rs:263-286` | Cached object validity checks length and SHA-256 digest |
| `crates/store/src/lib.rs:288-303` | Reader lease refusal while content is in use |
| `crates/store/src/lib.rs:305-331` | `ensure`: reuse verified bytes or fetch, verify and publish |
| `crates/store/src/lib.rs:333-340` | `healthy`: all selected blobs verify |
| `crates/store/src/lib.rs:374-407` | `stage`: requires healthy A, journals interrupted phase, stages B while A stays active |
| `crates/store/src/lib.rs:409-422` | `protect_backup`: pre-B player backup |
| `crates/store/src/lib.rs:424-575` | `change`: action dispatch for review, stage, cancel, interrupt, resume, activate, rollback, repair and simulate/edit actions |
| `crates/store/src/lib.rs:456-461` | Cancel resets phase to idle and clears progress |
| `crates/store/src/lib.rs:462-507` | Activate and rollback path, including health and save checks |
| `crates/store/src/lib.rs:465-474` | Rollback requires idle phase with B active |
| `crates/store/src/lib.rs:475-478` | Activation refused while the content reader lease is held |
| `crates/store/src/lib.rs:488-491` | Save compatibility check and rollback refusal |
| `crates/store/src/lib.rs:508-531` | Repair visits needed immutable objects |
| `crates/store/src/lib.rs:532-547` | Simulate missing or corrupt shared object |
| `crates/store/src/fixtures.rs:1-63` | Deterministic inert blobs with checked-in seeds and digests |
| `docs/storage.md:16` | Pre-B backup and compatibility behaviour |
| `docs/storage.md:17` | OS file locks serialize operations; the storage doc calls the reader-lease refusal "defer activation" (Q9 records the observed behaviour: the store refuses and asks the caller to retry) |
| `docs/storage.md:20` | Path and symlink/reparse safety boundary |
| `docs/storage.md:22-26` | Fixture v1 objects and selections |
| `docs/storage.md:28-34` | Transaction and recovery rules |
| `docs/storage.md:30-31` | Resume and cancel behaviour |
| `docs/storage.md:32` | Activate and rollback verification |
| `docs/storage.md:33-34` | Atomic write and pre-mutation read rules |
| `docs/storage.md:48-56` | Measurement table and reuse counters |
| `docs/storage.md:58` | Existing store test coverage |
| `docs/storage.md:62-68` | Loopback HTTP transfer and 1 GiB workload bounds |
| `docs/owner-review.md:6` | M0 record: interrupted B leaves A playable; signed/gameplay evidence pending |
| `docs/release-gates.md:20-26` | Release promotion is separate from PR CI and merge |
| `docs/release-gates.md:51` | Release evidence requires exact tested commit SHA |
| `docs/release-gates.md:56` | Hosted or virtual runs are not gameplay qualification |
| `docs/retention.md:30` | Shared cache conservatism |
| `docs/retention.md:56-60` | Safety boundaries for deletion and recovery |

## Follow-up slices this document does not perform

- Slice 2 (local fixture test audit) may add cases only for real gaps against
  `docs/storage.md:58`.
- Slice 3 (evidence template) should reuse the row shape and gate column above.
- Slice 4 (protected execution) remains blocked on a runtime host owned by `CDESK-57`.
- Slice 5 (signed-registry replay) remains blocked on `CDESK-53`.
