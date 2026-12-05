<!-- SPDX-License-Identifier: MPL-2.0 -->

# Windows process supervision and clean-teardown qualification matrix (CDESK-19)

This document is the CDESK-19 docs-only deliverable for the plan comment `12379`
("Implementation plan for protected Windows setup and Minecraft"). It is a
**qualification matrix and contract draft**, not a report that any case below has
been run. Every row separates the **unit / synthetic supervision fixture** in
`crates/session` from **physical Windows host** observation and **real gameplay**
qualification. No physical-host or gameplay cell is claimed here.

CDESK-22 owns shared process lifetime and drain. This matrix consumes the Windows
supervision boundary it provides; it does not redefine that boundary. CDESK-23 is
the single producer of the typed launch plan, and the protected runner rechecks
that plan before resume. The fixed Java AWT sample and the controlled
`isolation-probe` remain the only runnable fixtures. Neither runs Minecraft, a
loader processor, or a setup worker payload.

## Status legend

- **Fixture declared (not run here)** — the behaviour is encoded as a unit test
  over benign synthetic children and windows in `crates/session`. The test source
  is an anchor, not an observation. This docs-only PR ran no Cargo, so no fixture
  result is claimed by this document.
- **Contract-draft** — expected outcome and redacted record shape defined here;
  no implementation claim for a real game or setup payload.
- **Pending (Not Run)** — no observation exists on a physical Windows x64 host,
  with a real game process, or on a second GPU/driver class.
- **Blocked (external gates)** — approved entitlement, supported session handoff
  and the approved native host are not available here, so the gameplay row cannot
  start even as a local fixture.

A hosted CI run is build/test/lint evidence only, not Windows Job Object or
gameplay qualification (`docs/release-gates.md:42-43`). The Linux fixture in
`docs/linux-supervision.md:1-39` is a Bubblewrap/PID-namespace witness: its WSL2
observations say nothing about Windows Job Objects, `TerminateJobObject`, or
Windows descendant-tree termination. Run it or re-read it does not advance any
cell in this matrix.

## Scope

### In scope

- Windows creation-time job assignment, suspended admission checks and the
  one-process boundary (`crates/session/src/windows/sandbox.rs:364-585`).
- Named Job Object identity, kill-on-close owner loss, active-process refusal and
  descendant-tree termination (`crates/session/src/windows/sandbox/job.rs:41-360`).
- Exit-code handling and crash attribution into the redacted `RunEnd` record
  (`crates/session/src/lib.rs:103-180`,
  `crates/session/src/windows/sandbox/runs.rs:231-286`).
- Clean teardown, drain proof and state-lease retirement
  (`crates/session/src/windows_state.rs:63`, `:252`).
- Evidence classes, per-case matrix, safety rules and the anchor index.

### Out of scope

- Any Rust, Cargo, lockfile, `home.rs`, GPUI, Tauri or UI change. This slice is
  prose only.
- Running the unit fixtures, a physical Windows host run, or a real game run.
  Every host and gameplay cell is `Pending (Not Run)`.
- Protected Play, authenticated online-mode join, loader processors, legacy
  natives and native-renderer/audio/input qualification. Those retain their own
  CDESK-19 gates (`docs/discovery/launch-adapter.md:30-34`,
  `docs/discovery/README.md:65-67`).
- Release promotion. A matrix row is supporting evidence only
  (`docs/release-gates.md:1-3`, `:15`).

## Evidence classes

| Class | Meaning | Claim allowed here |
| --- | --- | --- |
| `source` | Code path read for this matrix | Boundary shape, not an execution result |
| `unit-synthetic` | Benign fixture children, a synthetic fixture window, synthetic run UUIDs and temp roots inside `crates/session` tests | Mechanics of the fixture process only; no game, setup payload, account or credential |
| `contract-draft` | Expected outcome and redacted record shape defined by this document | No implementation or run result for a real payload |
| `pending-external` | Physical Windows x64 host, real game process, approved entitlement/session | Never claimed; cells stay `Pending (Not Run)` |

## What the Windows boundary does

**Creation-time assignment and suspended admission.** `launch` builds a job with
`job::create(1, run)` for the fixed sample, registers the run, and passes the job
handle in `PROC_THREAD_ATTRIBUTE_JOB_LIST` on `CreateProcessW` with
`CREATE_SUSPENDED` (`crates/session/src/windows/sandbox.rs:404-435`). The child is
already a job member when it is created; there is no post-spawn adopt window. A
named job whose name already exists is refused rather than adopted or reconfigured
(`crates/session/src/windows/sandbox/job.rs:89-100`). Before `ResumeThread`, the
host checks the AppContainer SID and that `IsProcessInJob` reports membership in
the designated job; a failed check terminates the suspended root and drains the
job, and a stop accepted before resume prevents the payload from running at all
(`crates/session/src/windows/sandbox.rs:439-506`, `:334-359`). The job's DACL lets
same-user processes query the name but denies control opens
(`crates/session/src/windows/sandbox/job.rs:52-88`,
`crates/session/src/windows/sandbox/job.rs:715-733`).

**Descendant tree and termination.** No breakaway flag is set, so descendants
inherit job membership. The boundary is created with
`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS`
(`crates/session/src/windows/sandbox/job.rs:128-131`); the fixed sample's limit is
one process, and a helper case needs a reviewed bounded limit with same-SID,
same-job and inherited-denial witnesses before it can be qualified. A child that
survives its parent is still counted in `ActiveProcesses`
(`crates/session/src/windows/sandbox/job.rs:529-548`, `:589-603`). Graceful stop
posts `WM_CLOSE` only to visible top-level windows owned by current members, with
a fresh membership check so a recycled PID cannot redirect the request
(`crates/session/src/windows/sandbox/job.rs:259-312`). If the tree has not drained
by the 5-second close bound, the escalator calls `TerminateJobObject` on the whole
job (`crates/session/src/windows/sandbox/job.rs:353-360`,
`crates/session/src/windows/sandbox/runs.rs:29-33`, `:435-488`). A lost owner's
last job handle destroys any tree that never drained, and the named boundary's
absence or empty member list is the recovery witness, fenced to the same Windows
session (`crates/session/src/windows/sandbox/job.rs:45-47`, `:322-334`,
`crates/session/src/reservation.rs:87-119`).

**Exit code and crash attribution.** The redacted terminal record is `RunOutcome`
with `run`, `instance`, `end`, `drained` and `resource_limit` only — no PID, path
or identity (`crates/session/src/lib.rs:163-180`). `RunEnd` distinguishes
`Completed`, `StopRequested`, `StopForced`, `SampleFailed` and `Unsettled`
(`crates/session/src/lib.rs:124-150`). `RunGuard::drop` chooses the end only after
a fresh drain observation: an unconfirmed or non-empty boundary is `Unsettled`
before any other label; a forced stop is `StopForced`; a stop that claimed the run
is `StopRequested`; a drained root that reported its own failure is
`SampleFailed`; and only the owner's settled completion is `Completed`
(`crates/session/src/windows/sandbox/runs.rs:231-286`). The sample checks
`GetExitCodeProcess` after the drain; a zero code keeps the completion, while a
non-zero code withdraws it with `run.fail()` and returns the concrete error to the
caller (`crates/session/src/windows/sandbox.rs:566-580`,
`crates/session/src/windows/sandbox/runs.rs:213-223`). A refused extra member is
reported as `ResourceLimit::ActiveProcess` from the job's completion port rather
than inferred from a missing process
(`crates/session/src/windows/sandbox/job.rs:101-126`, `:143-164`). Any failed
drain, post-launch check or observation makes the record `Unsettled`; it never
promotes a crash, a timeout or a killed tree into a completed run
(`crates/session/src/lib.rs:146-149`,
`crates/session/src/windows/sandbox.rs:508-556`).

**Clean teardown and state.** Drain is an OS-boundary observation
(`ActiveProcesses == 0` or a missing named job), never a root `WaitForSingleObject`
result, a released file lock or a marker file
(`crates/session/src/windows/sandbox/job.rs:192-204`, `:318-349`). The durable
state lease is retired only after supervisor-proven drain
(`crates/session/src/windows_state.rs:63`, `:252`,
`docs/windows-private-state.md`); an earlier valid install and saved world are
preserved on any failed precondition. No save acknowledgement is inferred from a
graceful close request, and no claim about player data is made without a real
save/reopen witness.

## Acceptance matrix

`Fixture declared (not run here)` is the only evidence class present in this
repository for the unit rows. `Pending (Not Run)` appears in every physical-host
and gameplay cell because this docs slice performs no run. `Blocked (external
gates)` means the gameplay case cannot start without approved entitlement, a
supported session handoff and the approved native host.

| ID | Case (CDESK-19) | Expected outcome | Evidence anchor | Unit / synthetic fixture | Physical Windows x64 host | Real-gameplay qualification | Gate |
| --- | --- | --- | --- | --- | --- | --- | --- |
| S1 | Creation-time job assignment | Root is a member of the named job before resume; an existing job name is refused, not adopted | `sandbox.rs:404-435`; `job.rs:89-100` | Fixture declared (not run here) | Pending (Not Run) | Pending (Not Run) | CDESK-22 |
| S2 | Suspended admission checks | SID, capabilities and job membership verified while suspended; failed check terminates the root and drains before any user code runs | `sandbox.rs:439-486`, `:334-359` | Fixture declared (not run here) | Pending (Not Run) | Pending (Not Run) | CDESK-22 |
| S3 | One-process limit and refused helper | Second member refused; completion port reports `ResourceLimit::ActiveProcess`; no untracked helper starts | `job.rs:41-43`, `:101-126`, `:143-164`, `:735-765` | Fixture declared (not run here) | Pending (Not Run) | Pending (Not Run) | CDESK-19 |
| S4 | Descendant survives root exit | Child remains a job member after the parent exits; root exit is distinct from tree drain | `job.rs:529-548`, `:589-603` | Fixture declared (not run here) | Pending (Not Run) | Pending (Not Run) | CDESK-22 |
| S5 | Owner loss / kill-on-close | Last-handle close destroys the tree; named boundary absent or empty; recovery fenced to the same Windows session | `job.rs:45-47`, `:322-334`, `:625-640`; `reservation.rs:87-119` | Fixture declared (not run here) | Pending (Not Run) | Pending (Not Run) | CDESK-22 |
| S6 | Graceful close scoped to the run | Only visible windows owned by current members receive `WM_CLOSE`; an outsider window is untouched | `job.rs:259-312`, `:642-696` | Fixture declared (not run here) | Pending (Not Run) | Pending (Not Run) | CDESK-19 |
| S7 | Stubborn tree and forced stop | Close ignored → 5 s bound expires → `TerminateJobObject` → empty boundary; record is `StopForced`, never `Completed` | `runs.rs:29-33`, `:435-488`; `job.rs:654-672` | Fixture declared (not run here) | Pending (Not Run) | Pending (Not Run) | CDESK-22 |
| S8 | Repeated stop is idempotent | Second request reports the same phase, posts no new bound and does not rewrite the outcome | `runs.rs:379-420`; `job.rs:351-360`, `:589-603` | Fixture declared (not run here) | Pending (Not Run) | Pending (Not Run) | CDESK-22 |
| S9 | Drain observation | `ActiveProcesses == 0` or missing named job; no drain inferred from root wait, file lock or marker | `job.rs:192-204`, `:318-349`; `runs.rs:231-263` | Fixture declared (not run here) | Pending (Not Run) | Pending (Not Run) | CDESK-22 |
| S10 | Zero exit keeps completion | Root exits zero, tree is drained and owner checks settle → `RunEnd::Completed`, `drained: Some(true)` | `sandbox.rs:540-565`; `runs.rs:259-271` | Fixture declared (not run here) | Pending (Not Run) | Pending (Not Run) | CDESK-19 |
| S11 | Non-zero exit / crash attribution | Completion withdrawn → `RunEnd::SampleFailed`; concrete exit error reaches caller; redacted record carries no path or identity | `sandbox.rs:566-580`; `runs.rs:213-223`, `:255-258`; `lib.rs:124-150` | Fixture declared (not run here) | Pending (Not Run) | Pending (Not Run) | CDESK-19 |
| S12 | Unconfirmed drain or check fails | Record is `Unsettled`; no stop, sample or completion is claimed even if a root was killed | `runs.rs:204-211`, `:245-263`; `lib.rs:146-149` | Fixture declared (not run here) | Pending (Not Run) | Pending (Not Run) | CDESK-22 |
| S13 | Root timeout | Fixed-sample deadline expires → stop and drain → error; no completion published | `sandbox.rs:508-538` | Fixture declared (not run here) | Pending (Not Run) | Pending (Not Run) | CDESK-22 |
| S14 | Clean state teardown | State grant retired only after supervisor-proven drain; prior saves, settings and backups untouched; no retired SID retains access | `windows_state.rs:63`, `:252`; `docs/windows-private-state.md` | Fixture declared (not run here) | Pending (Not Run) | Pending (Not Run) | CDESK-19 |
| S15 | Reviewed helper descendants | Bounded child count, same SID, same job and inherited-denial witnesses; no arbitrary subprocesses | Plan comment `12379` item 3; `job.rs:128-131` | Contract-draft only (fixed sample is one-process) | Pending (Not Run) | Pending (Not Run) | CDESK-19 |
| S16 | Real setup worker and game teardown | Save/reopen, no orphan on crash, launcher close and damaged-install recovery preserve world data; renderer/audio/input attributed by subsystem | Plan comment `12379` items 4-5; `docs/discovery/launch-adapter.md:30-34` | Not applicable (no game or setup payload fixture) | Pending (Not Run) | Blocked (external gates) | CDESK-19 external |

S1–S14 describe fixtures over benign processes only. Passing them would still not
qualify S15 or S16: CDESK-19 explicitly states that the fixed AppContainer Java
sample and the isolated child probe do not qualify Minecraft or loader
processors. S16 additionally needs the second GPU/driver class before broad
Windows compatibility can be claimed.

## Safety rules carried from the plan

- Treat pack files, installers, game processes and player-created content as
  untrusted. Keep credentials and reusable bearer material out of the whole
  process tree, files, logs and environment (`AGENTS.md:7`, plan comment `12379`).
- Fail closed: any failed admission, token/job check, drain or post-launch check
  terminates the suspended or live root, preserves the previous valid install and
  saves, and records `Unsettled` rather than a success.
- Never infer game save acknowledgement from `WM_CLOSE` or process exit. Only a
  real save/reopen witness can claim player data survived.
- Never promote setup outputs while a worker or descendant can still write them;
  the host validates and publishes only after confirmed drain.
- Record only redacted outcomes: run/instance UUIDs, `RunEnd`, drain flag, limit
  kind, bounded HRESULTs and digests. No PID, path, account identity, credential
  or personal save bytes in evidence.

## Evidence to capture when qualifying

For a physical-host row, record OS/build, host architecture, game and runtime
digests, driver/GPU and actual rendering API, job/token evidence, exit codes and
`RunEnd` values, drain observations, redacted failure traces, and whether the
observation was a unit fixture, a WSL check or native gameplay. Keep these axes
separate in the report; a green hosted gate or a WSL filesystem check does not
advance a Windows Job Object or gameplay cell. For S16 also record the approved
entitlement and session-handoff provenance and the second GPU/driver class.

## Anchor index

| Anchor | What it establishes |
| --- | --- |
| `AGENTS.md:7` | Game processes and player content are untrusted; distinguish tests, WSL checks and native gameplay |
| `docs/discovery/README.md:65-67` | M1 runner and S1 Play fixture expectations; native Windows results still required |
| `docs/discovery/launch-adapter.md:30-34` | Trusted launch plan, unresolved native extraction and runner admission boundary |
| `docs/linux-supervision.md:1-39` | Linux/Bubblewrap fixture; WSL2 observations are not Windows supervision evidence |
| `docs/windows-private-state.md` | Durable state lease and supervisor-proven drain boundary |
| `docs/release-gates.md:1-3`, `:15`, `:42-43` | Release promotion and hosted-run limits |
| `crates/session/src/lib.rs:103-114` | `RunPhase` transitions |
| `crates/session/src/lib.rs:124-150` | Redacted `RunEnd` values and their meanings |
| `crates/session/src/lib.rs:152-180` | `ResourceLimit` and the redacted `RunOutcome` shape |
| `crates/session/src/lib.rs:272-289` | Public `stop` entry point and close-before-force policy |
| `crates/session/src/windows/sandbox.rs:334-359` | Suspended-root termination and drain |
| `crates/session/src/windows/sandbox.rs:404-435` | Creation-time job attribute, `CREATE_SUSPENDED`, one-process job |
| `crates/session/src/windows/sandbox.rs:439-506` | Pre-resume SID/job checks and stop-before-resume handling |
| `crates/session/src/windows/sandbox.rs:508-580` | Wait, drain, exit-code check and failure attribution |
| `crates/session/src/windows/sandbox/job.rs:39-50` | 10-second drain bound and named job identity |
| `crates/session/src/windows/sandbox/job.rs:52-141` | Query-only named job DACL, existing-name refusal, completion port and limits |
| `crates/session/src/windows/sandbox/job.rs:143-164` | Active-process refusal from the completion port |
| `crates/session/src/windows/sandbox/job.rs:192-204`, `:318-349` | Member count, named-boundary query and bounded wait |
| `crates/session/src/windows/sandbox/job.rs:259-312` | Run-scoped graceful window close |
| `crates/session/src/windows/sandbox/job.rs:353-360` | Whole-job termination and drain |
| `crates/session/src/windows/sandbox/job.rs:498-765` | Synthetic child/window fixtures and their declared assertions |
| `crates/session/src/windows/sandbox/runs.rs:29-33` | Close grace, repeat interval and drain poll bounds |
| `crates/session/src/windows/sandbox/runs.rs:171-286` | Run guard, outcome claim and `RunGuard::drop` attribution |
| `crates/session/src/windows/sandbox/runs.rs:379-488` | Stop claim, escalation and forced termination |
| `crates/session/src/windows/sandbox/runs.rs:502-1181` | Declared teardown, drain, stop and outcome fixtures |
| `crates/session/src/reservation.rs:87-119` | Owner-loss recovery fenced to the same Windows session |
| `crates/session/src/windows_state.rs:63`, `:252` | State lease retired only after supervisor-proven drain |

## Follow-up this document does not perform

- Run the declared `crates/session` unit fixtures on Windows x64 and record the
  observed S1–S14 results separately from any host or game result.
- Qualify S15 with a reviewed bounded-helper plan and inherited-denial witnesses.
- Qualify S16 on ordinary-user native Windows with approved entitlement, prepared
  game data, real save/reopen, crash and close recovery, and a second
  GPU/driver class.
- Update CDESK-19 after the protected merge; this matrix is supporting evidence,
  not a claim that production Play is available.
