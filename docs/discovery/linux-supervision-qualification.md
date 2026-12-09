# Linux process supervision and process-tree qualification matrix (CDESK-20)

This document is the docs-only deliverable for `CDESK-20`
("Run protected Minecraft and setup workers on native Linux"). It is a
**qualification matrix and contract draft**, not a report that any native
Linux worker or gameplay run has occurred. Every native Linux worker-host
and gameplay-host cell below is `Pending (Not Run)`.

`CDESK-22` ("shared session supervisor") owns the supervision contract that
this matrix consumes. `CDESK-20` owns the native Linux qualification of that
contract for protected Minecraft and setup workers. The existing
`scripts/linux-supervision.py` fixture is a **synthetic, disposable
process-tree probe**; it is subsystem evidence only and is never substituted
for a native Linux desktop or gameplay qualification
(`docs/release-gates.md:42-43`, `docs/linux-build.md:111`).

## Base and verification

Anchors were re-verified with `git show` against `origin/main` at
`a0187f08f45a2173eb649ed628ec28f49d9e85ab`
(`test(runtime): verify managed JDK artifact pins and path safety (CDESK-29) (#134)`).
The CDESK-20 plan comment (`13429`) cites its anchors against
`2d80d7ab`; those anchors still resolve at `a0187f08`, with line numbers
re-derived for that commit below. Every code anchor in this document is the
re-verified one.

## Scope

### In scope

- Linux process supervision for protected Minecraft and setup workers.
- Descendant-tree tracking bounds: PID-namespace boundary (fixture),
  `pidfd` identity, cgroup scope, and session/process-group boundaries.
- Exit-code capture and crash attribution for supervised workers.
- Clean teardown, drain observation, timeout and forced-kill handling.
- Explicit distinction between unit/synthetic supervision tests and
  `Pending (Not Run)` native Linux worker and gameplay host qualification.

### Out of scope

- Any Rust, Cargo, GPUI, Tauri or UI change. This slice is prose only.
- Running qualification. Every native Linux worker-host and gameplay-host cell
  is `Pending (Not Run)`.
- Modifying the shared session registry, installed files, saves or cgroups.
- Claiming a production launch, provider entitlement or release promotion.
- Gameplay-visible filesystem, install or launch qualification beyond the
  supervision boundary (owned by `CDESK-57` and the runtime host).

## Evidence classes

| Class | Meaning | Claim allowed here |
| --- | --- | --- |
| `unit` | Rust unit/integration tests in `carbon-session` and adjacent crates, run on the host where they are supported | Behaviour of the code paths under test only; no Linux host, namespace, cgroup or game process |
| `synthetic` | `scripts/linux-supervision.py` under an ordinary Linux user (native or WSL2), Bubblewrap user/PID/net/IPC/UTS namespaces, fixed disposable fixture | Namespace admission, reaping, forced drain, owner loss, permission denial for the fixed fixture only |
| `subsystem` | WSL2 build, package, rendering, accessibility and filesystem evidence | Build/link/archive and bounded subsystem behaviour only; never native desktop or gameplay |
| `native-pending` | Native Linux desktop worker or gameplay host qualification | Never claimed; cell stays `Pending (Not Run)` |
| `pending-external` | Provider, account or entitled-content checks (`CDESK-14`) | Never claimed; cell stays `Pending (Not Run)` |

The shared session supervisor is a **boundary and lease contract**, not a
game runtime. Its Linux side has no production worker implementation yet; the
fixture supplies a disposable PID-namespace tree so that admission, reaping
and forced drain can be exercised without an account, installed game files,
profile or save directory (`docs/linux-supervision.md:1,11,39`).

## Synthetic and unit test inventory

These are the only supervision tests that have actually been run. None of
them qualifies a native Linux worker or gameplay host.

| Test / fixture | Platform | What it proves | What it does not prove | Status |
| --- | --- | --- | --- | --- |
| `scripts/linux-supervision.py` self-test (`self_test`) | Linux ordinary user (WSL2 observed; native Linux pending) | Namespace admission and refusal before admission; root exit with a surviving grandchild; release-pipe EOF leaving the grandchild alive; repeated stop draining an uncooperative descendant in 209-211 ms; independent second tree draining naturally; owner death closing the witness in 2-3 ms; permission denial under `RestrictNamespaces` | Production worker supervision, `pidfd`, cgroups, resource limits, crash recovery by stable identity, game execution, save acknowledgement | Observed on WSL2 (10 consecutive runs); native Linux `Pending (Not Run)` |
| `cargo test --locked -p carbon-session` (Windows job objects) | Windows x64 | Job-object process-tree drain, repeated stop idempotence, `pending-run-v2` retirement, redacted run phases, `RunOutcome` terminal delivery | Linux namespaces, `pidfd`, cgroups, Bubblewrap, native Linux host behaviour | Observed on Windows x64 (handoff: 45 locked workspace tests) |
| `LaunchPlan::recheck` unit tests (`crates/vanilla/src/game/launch.rs:174-194`) | Host-agnostic | Account revision, generation binding, profile settings and leased input verification at the final spawn gate | OS process boundaries, namespace admission, teardown | Observed (unit) |
| `preview_launch_inputs` (`crates/vanilla/src/game/launch.rs:321-345`) | Host-agnostic | Managed runtime verification and argument summary without mutation | Worker admission or supervision | Observed (unit) |
| Windows AppContainer parent/child checks | Windows x64 | Scoped file reads/writes, token checks, job attachment at process creation | Linux worker admission or teardown | Observed on Windows x64 |

A green hosted, WSL or unit run is build, test and lint evidence only. It is
not native Linux worker or gameplay qualification
(`docs/release-gates.md:42-43`, `docs/linux-build.md:111`).

## Qualification matrix

`Pending (Not Run)` appears in every native Linux column because this docs
slice performs no run. `Blocked` means the check cannot start until the named
dependency is satisfied.

| ID | Supervision check | Expected outcome | Evidence anchor | Synthetic / unit status | Native Linux worker host | Native Linux gameplay host |
| --- | --- | --- | --- | --- | --- | --- |
| L1 | Namespace admission, fail-closed setup | Bubblewrap user/PID/net/IPC/UTS namespaces, read-only system and fixture view, all capabilities dropped; handshake closes and fixture exits 1 on setup failure; no host process fallback | `docs/linux-supervision.md:5,11`; `scripts/linux-supervision.py:145-150` | Pass (WSL2, 10 runs) | Pending (Not Run) | Pending (Not Run) |
| L2 | Trusted init identity | Init is PID 1 with its own procfs; refuses to run directly on the host before admission | `docs/linux-supervision.md:11,13`; `scripts/linux-supervision.py:54-56` | Pass (WSL2, 10 runs) | Pending (Not Run) | Pending (Not Run) |
| L3 | Descendant-tree tracking under PID-namespace boundary | Root exits while a grandchild survives; init reaps the root and announces `root-exited-descendant-live`; adopted orphans are reaped by namespace init | `docs/linux-supervision.md:13,24`; `scripts/linux-supervision.py:82-93` | Pass (WSL2, 10 runs) | Pending (Not Run) | Pending (Not Run) |
| L4 | `pidfd`-based descendant identity | Supervision keys descendants by `pidfd` (or equivalent stable boundary identity) so PID reuse cannot be mistaken for a live worker; crash recovery uses the stable identity | `docs/linux-supervision.md:39` (run-ID and per-instance leases, crash recovery by stable boundary identity still open); `crates/vanilla/src/game/launch.rs:174-194` (binding recheck) | Not implemented; unit binding checks only | Pending (Not Run) | Pending (Not Run) |
| L5 | cgroup scope and resource containment | Worker and its descendants are placed in a dedicated cgroup; memory, CPU and process-count limits are enforced; teardown kills the whole cgroup | `docs/linux-supervision.md:39` (fixture does not configure cgroups); `docs/discovery/README.md:94` | Not configured by fixture | Pending (Not Run) | Pending (Not Run) |
| L6 | Session / process-group boundary | `setsid`/new session and process group keep `kill(-1)` scoped to the supervised tree; no signal reaches the host or an unrelated tree | `scripts/linux-supervision.py:146` (`--new-session`); `docs/linux-supervision.md:13` | Pass (WSL2, 10 runs) | Pending (Not Run) | Pending (Not Run) |
| L7 | Exit-code capture | `waitpid` status is translated with `waitstatus_to_exitcode`; watchdog expiry surfaces as exit code 124; no silent success on abnormal exit | `scripts/linux-supervision.py:82-85` | Pass (WSL2, 10 runs) | Pending (Not Run) | Pending (Not Run) |
| L8 | Crash attribution | Owner death closes fixture stdout in 2-3 ms with no release byte; kernel parent-death handling triggers teardown; stdout closure is not treated as a game save acknowledgement | `docs/linux-supervision.md:28`; `scripts/linux-supervision.py:237-256` | Pass (WSL2, 10 runs) | Pending (Not Run) | Pending (Not Run) |
| L9 | Forced drain and `ECHILD` | Repeated stop establishes one 200 ms grace, then escalates to `SIGKILL` inside the namespace; drain requires `waitpid(-1, WNOHANG)` to report `ECHILD`; forced drain observed in 209-211 ms | `docs/linux-supervision.md:13,26`; `scripts/linux-supervision.py:114-122` | Pass (WSL2, 10 runs) | Pending (Not Run) | Pending (Not Run) |
| L10 | Timeout handling | A 5-second observation bound and a 15-second descendant watchdog are independent; watchdog expiry emits `descendant-watchdog-expired` and exits 124 instead of a successful drain | `docs/linux-supervision.md:15`; `scripts/linux-supervision.py:25-29,39,123-124` | Pass (WSL2, 10 runs) | Pending (Not Run) | Pending (Not Run) |
| L11 | Repeated stop idempotence | A second stop request while draining reports the same phase without signalling again or starting a new bound | `crates/session/src/lib.rs` run phases (`draining`); `docs/handoff.md:37` | Observed (Windows synthetic) | Pending (Not Run) | Pending (Not Run) |
| L12 | Independent second tree isolation | A second supervised tree stays live until its own release and then drains naturally; stopping one tree leaves the other running | `docs/linux-supervision.md:27`; `scripts/linux-supervision.py:212-227` | Pass (WSL2, 10 runs) | Pending (Not Run) | Pending (Not Run) |
| L13 | Negative control: release-pipe EOF | Closing the release pipe while init stays alive makes the grandchild acknowledge EOF and stay alive until forced stop; a variant that exits on EOF fails this check | `docs/linux-supervision.md:15,25` | Pass (WSL2, 10 runs) | Pending (Not Run) | Pending (Not Run) |
| L14 | Owner loss after admission | Killing the external owner after admission makes an independent observer see fixture stdout close in 2-3 ms with no release byte sent | `docs/linux-supervision.md:28`; `scripts/linux-supervision.py:237-256` | Pass (WSL2, 10 runs) | Pending (Not Run) | Pending (Not Run) |
| L15 | Permission denial / user-namespace policy | Forbidding user namespaces makes Bubblewrap report kernel permission denial, closes the handshake and exits 1; reproduced with a transient systemd service | `docs/linux-supervision.md:30-37` | Pass (WSL2, 10 runs) | Pending (Not Run) | Pending (Not Run) |
| L16 | Launch-input recheck at final gate | `recheck` compares account revision, selected generation, profile settings and re-hashes leased inputs without repair or download; refuses on mismatch | `crates/vanilla/src/game/launch.rs:172-194`; `docs/discovery/launch-adapter.md:34` | Observed (unit) | Pending (Not Run) | Pending (Not Run) |
| L17 | Preview without mutation | `preview_launch_inputs` verifies runtime and summarizes arguments without changing state | `crates/vanilla/src/game/launch.rs:321-345` | Observed (unit) | Pending (Not Run) | Pending (Not Run) |
| L18 | Crash recovery by stable boundary identity | Run-ID and per-instance leases survive a supervisor crash; a live job or another session keeps the instance fenced; retirement happens only after the named, query-restricted job is absent or empty | `docs/handoff.md:37`; `docs/linux-supervision.md:39` | Observed (Windows synthetic) | Pending (Not Run) | Pending (Not Run) |
| L19 | Explicit launcher shutdown policy | On stop, ask every visible top-level window of the run's own job to close, then apply a five-second bound to what remains; repeated requests report the same phase | `docs/handoff.md:37`; `docs/multiplayer-join.md:44,54` | Observed (Windows synthetic) | Pending (Not Run) | Pending (Not Run) |
| L20 | Setup worker qualification | Protected setup worker runs under the same supervision boundary, with scoped filesystem, device and network restrictions | `docs/discovery/README.md:89,94`; `docs/linux-supervision.md:39` | Not run | Pending (Not Run) | Pending (Not Run) |
| L21 | Real Minecraft acceptance | Protected Minecraft worker starts, runs and tears down cleanly on a native Linux desktop; no WSL-only claim | `docs/linux-supervision.md:39`; `docs/release-gates.md:33` | Not run | Pending (Not Run) | Pending (Not Run) |

## Safety rules carried from the plan and fixture

- Hosted, WSL or unit evidence is never substituted for physical native Linux
  worker or gameplay qualification (`docs/release-gates.md:42-43`,
  `docs/linux-build.md:111`).
- Namespace setup failure must fail closed with no host process fallback
  (`docs/linux-supervision.md:11`).
- `os.kill(-1, ...)` is scoped to the supervised PID namespace; it must never
  reach the host (`scripts/linux-supervision.py:127-133`).
- `pidfd`, cgroup and session identity must be treated as the production
  tracking boundary; PID numbers alone are not sufficient for crash recovery.
- Closing a release pipe or observing stdout closure supplies no game save
  acknowledgement (`docs/linux-supervision.md:15`).
- Do not modify the shared session registry, installed files, saves or cgroups
  from this matrix (`docs/linux-supervision.md:39`).
- Keep credentials and player data out of evidence
  (`docs/release-gates.md:41`).
- A green PR or CI run is build, test and lint evidence only; it is not
  gameplay or provider qualification.

## Non-goals and gates

- No claim of native Linux worker-host qualification: every such cell is
  `Pending (Not Run)`.
- No claim of native Linux gameplay qualification: every such cell is
  `Pending (Not Run)`.
- No production launch claim from the synthetic fixture, WSL evidence or unit
  tests.
- No cgroup, session-registry or resource-limit change is made by this
  document.
- `pidfd` and cgroup tracking are named here as required production
  boundaries; their implementation and qualification remain open.
- Native Linux desktop acceptance remains pending and requires run-ID and
  per-instance leases, artifact and runtime references, crash recovery by
  stable boundary identity, explicit launcher shutdown policy,
  resource-limit qualification and real Minecraft acceptance
  (`docs/linux-supervision.md:39`).
- A qualification record here is supporting evidence, not release promotion
  (`docs/release-gates.md:1-3`, `:15`).

## Anchor index

All line numbers verified at `origin/main` `a0187f08`.

| Anchor | What it establishes |
| --- | --- |
| `docs/linux-supervision.md:1` | Fixture scope: no account, installed game files, profile or save directory |
| `docs/linux-supervision.md:5` | Fixture command and ordinary-user, non-setuid Bubblewrap requirement |
| `docs/linux-supervision.md:11` | Namespace admission, read-only view, dropped capabilities, fail-closed setup |
| `docs/linux-supervision.md:13` | Reaping, forced drain, `ECHILD` requirement, timeout error |
| `docs/linux-supervision.md:15` | Release-pipe negative control, owner-loss check, watchdog, stdout closure semantics |
| `docs/linux-supervision.md:19-30` | WSL2 evidence table, including permission denial |
| `docs/linux-supervision.md:32-37` | Transient-service reproduction of the permission denial |
| `docs/linux-supervision.md:39` | Native acceptance pending; run-ID/leases, runtime refs, crash recovery, shutdown policy, resource limits, real Minecraft; no cgroups |
| `docs/linux-build.md:111-113` | WSL verifies build/link/archive only; native install, rendering and gameplay open; fixture pointer |
| `docs/critical-review.md:25` | WSL2 Bubblewrap probe; native launch and qualification pending |
| `docs/discovery/README.md:89` | Native Linux distro/compositor/GPU/audio and boundary confirmation |
| `docs/discovery/README.md:94` | AppContainer and Bubblewrap platform isolation starting point |
| `docs/discovery/launch-adapter.md:34` | Native path mapping, environment scrubbing, admission and online-session boundary open |
| `crates/vanilla/src/game/launch.rs:172-194` | `recheck`: account revision, generation binding, profile and leased input verification |
| `crates/vanilla/src/game/launch.rs:321-345` | `preview_launch_inputs`: verify runtime and summarize arguments without mutation |
| `docs/release-gates.md:33` | Linux native hardware qualification gate |
| `docs/release-gates.md:42-43` | Hosted or virtual runs are not gameplay qualification |
| `docs/handoff.md:37` | Windows job-object supervision, run phases, retirement and terminal outcome semantics |
| `scripts/linux-supervision.py:54-56` | Trusted init refuses to run outside the designated PID namespace |
| `scripts/linux-supervision.py:82-93` | Reaping loop, root exit with surviving grandchild announcement |
| `scripts/linux-supervision.py:114-122` | Stop, 200 ms grace, SIGKILL escalation |
| `scripts/linux-supervision.py:127-133` | `signal_tree` scoped to the PID namespace |
| `scripts/linux-supervision.py:145-150` | Bubblewrap namespace, capability and view setup |
| `scripts/linux-supervision.py:237-256` | Owner-death check and stdout closure observation |

## Follow-up slices this document does not perform

- Native Linux worker-host qualification: obtain an authorized native Linux
  desktop, record host facts, and run the protected setup and game workers
  under supervision (`docs/discovery/README.md:89`).
- `pidfd` and cgroup implementation and qualification in the shared session
  supervisor (`CDESK-22`).
- Resource-limit qualification and real Minecraft acceptance
  (`docs/linux-supervision.md:39`).
- Release promotion remains a separate owner decision
  (`docs/release-gates.md:1-3`).
