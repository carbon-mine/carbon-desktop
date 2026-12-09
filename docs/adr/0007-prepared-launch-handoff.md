# 0007 · Hand the prepared launch through the merged composer

Status: **Proposed** — contract decision for CDESK-23 S23-2a, written against
`origin/main` at `07345b6`; re-verified against `origin/main` at `9c42114`
(2026-12-09); several statements below were already stale at that commit and
were corrected on 9 December 2026. The merged composer (`PlaySession::begin`)
exists, and since #277 (S23-2b) it constructs and consumes the handoff value
defined here inside admission (`crates/play/src/lib.rs:298-311`,
`crates/play/src/lib.rs:384-419`); nothing serializes it. No owner has
adopted the contract, and no execution path is authorized by it: the realized
spec is dropped at the seam (`crates/play/src/lib.rs:311`), and the native
runner consumes `java_major` and the per-run scratch path
(`crates/session/src/reservation.rs:686-690`); it still consumes no grant set.
The composer's native host refuses with `PlayBlocker::IsolationRequired` at
`grant_available`, before it prepares a reservation
(`crates/play/src/lib.rs:681-701`, `crates/account/src/play.rs:256-258, 267-269`),
and the fixture path remains the only path that launches anything
(`crates/session/src/launch.rs:16-19`). S23-3 records ratification now that S22-1's seam (#273, #275; the per-run
scratch path in #280) and S23-2b (#277) have landed; the runner-side grant
reader is still outstanding, so the decision is decided but not yet ratified,
and this ADR stays Proposed until the owner ratifies it.
ADR 0003 stays gated.

## Context

Launch planning and execution are deliberately unjoined. `carbon-vanilla`
produces a `LaunchPlan<'a>` that borrows the prepared view and the runtime
lease. Its documentation says the plan "has no execution or authorization API"
(`crates/vanilla/src/game/launch.rs:121-132`), and its identity argument slots
are unresolved until an account session exists. `carbon-session` owns a
`Reservation` that claims protected state and a `LaunchRequest` that carries
`java_major`, the requested grant roots and the per-run scratch path; its
request deliberately carries no executable or command
(`crates/session/src/reservation.rs:498-501, 503-507`).

The merged composer in `carbon-play` now joins those vocabularies without
inventing a host-owned admission. It leases the verified view and runtime,
prepares the reservation through `SessionBackend::prepare`, builds the
`Installation` grant, requests a `LaunchDecision`, and enters
`accounts.with_launch_authority(decision, Some(&installation), || ...)`. Inside
that scope it rechecks the borrowed plan and consumes the reservation through
`start` (`crates/play/src/lib.rs:359-418`). That is the seam this contract must
name. An earlier draft proposed a competing
`carbon-session::start(PreparedLaunch, LaunchAdmission)` boundary with a
host-built admission; that boundary contradicts the merged ownership model and
is rejected here.

The remaining gap is not a missing function call. It is a missing value: the
thing that says "these exact bytes, these exact arguments, this directory, this
environment and these requested grants are the launch, and they were authorized
for this installation." If the runner takes loose fields, every caller
re-parses and re-decides, and the authorization evidence degrades into
convention. ADR 0003 already requires the runner to recheck the activation,
both leases and the account decision before spawn; this ADR defines the value
that carries the rechecked facts through that boundary without escaping the
admission that produced them.

The CDESK-23 slice plan (§3, S23-2) requires the contract as a document before
any implementation, and forbids a plan field that is "a raw user string that the
runner re-parses." S22-1 defines the consumer seam; S23-2b implements the
composer adapter; S23-3 ratifies.

## Decision

Adopt the merged composer seam, not a parallel one.

1. **The host composer constructs `LaunchRequest`.** Today that is
   `LaunchRequest::new(runtime_major, requested_grants, scratch)`. The contract
   extends it with the runner-side grant intersection — remaining S22-1 work,
   since the seam itself has landed; it never carries an executable, an argument
   or a credential.
2. **`SessionBackend::prepare` claims the protected state.** The resulting
   reservation is inert and spawns nothing. It is moved into the admission
   closure and consumed only there.
3. **`Accounts::prepare_launch` issues the only authority.** The typed,
   single-use `LaunchDecision` is bound to one `Installation` and never reaches
   a renderer, a log or a child.
4. **`accounts.with_launch_authority(decision, Some(&installation), || ...)` is
   the admission.** The composer rechecks the borrowed `PlannedLaunch<'a>` and
   calls `reservation.start` inside that closure. The account state lock and the
   run serialization are both held there; blocking work stays outside.
5. **`LaunchCommand` is realized and consumed inside admission.** It is the
   single contract value, defined by this decision. It has no `Clone`, no
   serialization and no public constructor. Its merged readers are the
   consuming `into_spec` (`crates/play/src/lib.rs:402`) and the crate-internal
   `requested_grants()` reader (`crates/play/src/lib.rs:396-398`), which is also
   the one owned return: it clones the merged `RequestedGrants` that #277
   introduced. The borrowed grant accessor that I1 requires is remaining S22-1
   work, not part of the landed seam. `LaunchCommand` never escapes the closure,
   so no caller can replay a decision with a copied command.

`PlannedLaunch<'a>` stays borrowed on purpose, like `LaunchPlan<'a>`, so the
composer cannot recheck against released inputs
(`crates/play/src/lib.rs:255-266`). This is not an implementation detail to be
optimized away: the borrow is what makes the in-admission recheck meaningful.
If a future consumer needs a value outside the closure, it gets a consume API
inside the closure, never an owned snapshot outside it.

### Placement

The contract types live in `carbon-play`. It is already the only crate that
knows the account, vanilla, runtime and session vocabularies at once
(`crates/play/src/lib.rs:1-10`), it already builds `AccountReference`,
`Installation` and `LaunchDecision` inputs, and it is the natural producer of
`LaunchCommand` (`crates/play/src/lib.rs:391-413`). `carbon-session` gains no
dependency on account or vanilla vocabulary; it accepts the consumed parts
through the S22-1 `LaunchSpec` seam.

The earlier proposal for a new `carbon-launch` leaf crate is withdrawn. A leaf
crate can hold inert data, but it cannot hold the authorization scope that makes
the handoff meaningful; it would either duplicate the composer's vocabularies or
force `carbon-session` to depend on an authority it must not own. The value is
consumed by exactly one adapter, so a separate crate adds a dependency edge
without a boundary.

### Invariants

- **I1 — One consumer.** `LaunchCommand` is consumed exactly once by
  `into_parts` (or an equivalent `start`-scoped seam) inside admission. No
  accessor returns the argv, the executable path, the environment values or the
  grants as owned copies. Test-only inspect hooks stay inside `carbon-play`.
  The merged `requested_grants()` clone (`crates/play/src/lib.rs:396-398`) is the
  one known deviation to close with that borrowed accessor.
- **I2 — No re-parse.** Arguments are `Vec<LaunchToken>`, where a token is an
  already-split `OsString` or slot plus a delivery class. Execution calls
  `Command::new(executable).args(tokens)` and never joins, splits, quotes or
  interpolates. The guarantee is one argv element per token after the
  operating system's own quoting, not a byte-for-byte promise across the
  Windows UTF-16 boundary.
- **I3 — Closed environment.** Execution starts from an empty environment
  (`env_clear`) and sets only allowlisted keys. There is no implicit
  inheritance. Host-derived values (`SystemRoot`, `ComSpec`, `PATH`) are set
  explicitly; they are not a claim of isolation.
- **I4 — Enumerated roots, narrowed.** Every path is absolute, canonical and
  inside an enumerated root. No parent-directory grants, no globs, no symlink or
  junction traversal, no grant to a user home, an app config directory or the
  instance root. Requested roots come from the plan; authorized roots come from
  the `Installation` and reservation; the runner intersects them and refuses a
  shortfall. `Path` tokens are re-resolved and rechecked at every gate that can
  touch the filesystem.
- **I5 — Authority is separate and scoped.** There is no host-owned
  `LaunchAdmission`. Authority lives inside
  `with_launch_authority(decision, Some(&installation), || ...)`; the
  reservation is claimed outside the closure at most, and consumed inside it.
  A command alone cannot start anything, and a decision alone cannot name a
  launch.
- **I6 — Recheck at the gate.** Inside admission, execution rechecks the
  activation, account reference, runtime lease, working directory, path tokens,
  private-save ownership and network boundary immediately before spawn. A
  `LaunchCommand` built before those facts changed is refused, not repaired.
- **I7 — Fail closed and typed.** Every refusal is a `PlayError::Denied(PlayBlocker)`,
  `PlayError::Plan`, `PlayError::Runtime`, `PlayError::Session` or
  `PlayError::Spec(LaunchSpecError)`. The
  `PREPARED-*` names from the earlier draft are a documented mapping only; they
  are not a second taxonomy, a log key or a support-bundle code. Messages
  contain no path, token or account value, and every refusal happens before any
  process start, job-object creation or `RunPhase` transition.

### Redaction

Redaction is a property of the type, not of each call site:

- `Debug` for `LaunchCommand` renders only the instance UUID, the mode, the JVM
  major, token classes and grant categories. It never renders a value. The
  version renders only after identifier-shape validation; otherwise it renders
  `<version>`.
- `Secret` tokens are slots, not values. They are resolved inside admission and
  written directly into the `Command`; they are omitted from logs, `Debug`, UI
  summaries and support bundles, including their count and length.
- Paths render as labels (`<runtime>`, `<instance>/game`, `<scratch>/natives`),
  never as host paths. `io::Error` values are mapped to a category before they
  reach a message, because Windows error strings can embed paths.
- The support bundle never includes a `LaunchCommand`. It includes the typed
  refusal and the binding digests, which are already published in plan
  summaries.

The full sink matrix is in the handoff document.

## Consequences and verification

This contract constrains S22-1 more than a loose `LaunchSpec` would: the runner
must accept by value, clear the environment, narrow grants, recheck paths and
refuse rather than repair. That is the intent. The cost is one consume API, a
`LaunchRequest` extension and two test suites.

The contract makes no claim about launching Minecraft. The fixture runner stays
the only process-starting path, and the "one recorded real launch" evidence
remains a CDESK-22 acceptance item. It also makes no claim about containment
that the code does not provide: a job object contains processes, not file opens;
grants are declarative until the launch runner adopts an OS boundary; `Denied`
egress is unenforced until S23-4; and pack-controlled `-agentpath:`/`-javaagent:`
arguments are outside this slice and remain an open policy decision.

Verification of the eventual implementation is a fixed set of gates, all with
synthetic fixtures and a fake JVM: zero starts with the runner disabled, zero
starts without a valid decision, argv element fidelity before OS quoting, exact
environment equality, write isolation to `game/` and per-run scratch, refusal
on a replaced executable or stale binding, redaction of a synthetic secret,
release on abandon, per-run native scratch, single consumption, off-Windows
refusal, live private-save and network rechecks, and path rechecks after a
junction swap. Gates are listed with assertions and slices in
[the handoff contract](../launch-handoff.md). No gate is satisfied by this
document, by WSL filesystem checks or by a GUI screenshot.

## Required owner decisions

| Decision | Owner | Needed by | If declined |
| --- | --- | --- | --- |
| Accept the merged composer seam as the only planning→execution boundary | Desktop owner | S23-3 ratification | S22-1 keeps a private `LaunchSpec`; this ADR stays Proposed and the composer stays a fixture |
| Accept `LaunchCommand` as a consume-only value realized inside admission | Desktop owner | S23-2b | The adapter keeps loose fields and re-parses them, losing the single-consumption property |
| Keep contract types in `carbon-play` rather than a new leaf crate | Desktop owner | S23-2b | A leaf crate duplicates vocabularies or forces an execution dependency on planning |
| Decide the policy for pack native-loading arguments | Desktop owner and security reviewer | before any reviewed pack launch | Reviewed pack launches stay gated; grants are not a code-loading boundary |
| Accept `Denied` egress as unenforced until S23-4 | Desktop owner and security reviewer | S23-3 | Offline runs remain a promise, not a mechanism, and cannot be reported as isolated |

## References

- [Prepared launch handoff contract](../launch-handoff.md)
- [ADR 0001: desktop boundaries](0001-desktop-boundaries.md)
- [ADR 0003: vanilla launch planning](0003-vanilla-launch-planning.md)
- [ADR 0005: sync trust boundary](0005-sync-trust-boundary.md)
- [Play authorization](../play-authorization.md)
- [Session reservation](../session-reservation.md)
- [Vanilla planning](../vanilla.md)
- Merged seam: `crates/play/src/lib.rs`, `crates/account/src/play.rs`,
  `crates/session/src/reservation.rs`
- CDESK-23 slice plan §3 S23-2 and §7 ordering

## Resolution log

### 2026-12-09 — retrospective audit of the merged text (PR #281)

A separate-model docs-vs-code review of the merged documents found six material
errors, corrected in PR #282: the requested-grant-roots contradiction, the
`IsolationRequired` vs `InstallationRequired` fail-closed variant, runner
`java_major` + scratch consumption, the three-argument constructor, the
`PREPARED-*` mapping, and citation drift after #280. The S0.1 review below had
checked the design, not the merged code, and several statements here were never
true after the seam was rewritten.

### 2026-12-09 — CodeRabbit review of PR #282

- `requested_grants()` returns an owned clone
  (`crates/play/src/lib.rs:396-398`). Decision item 5 no longer claims "no owned
  accessors", and I1 names this clone as the one deviation to close with the
  borrowed reader.
- "S22-1 has landed" read against "the reader arrives with S22-1". The seam
  landed in #273/#275/#280; the runner-side reader and grant intersection are
  stated as remaining S22-1 work.

### 2026-12-09 — NVIDIA GLM exact-head review of PR #282

Verdict READY WITH NITS at `66e1a59`; all corrections verified against code.

- The reservation move site was cited as `725-732, 739-747`; `739-747` is the
  installation-grant region. Corrected to `725-732, 766-772`.
- `LaunchRequest` prose omitted the scratch field; the handoff now names it.
- I7 listed four `PlayError` variants; `PlayError::Spec(LaunchSpecError)` is now
  included.
