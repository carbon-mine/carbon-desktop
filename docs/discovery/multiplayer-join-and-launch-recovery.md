<!-- SPDX-License-Identifier: MPL-2.0 -->

# Multiplayer join and launch recovery contract (CDESK-21..23)

**Status:** Contract and acceptance-criteria definition. Documentation only.

This document defines the acceptance criteria that CDESK-21, CDESK-22 and CDESK-23 must satisfy before a direct multiplayer join, a destination pin, a crash-on-launch recovery, or a descendant-process cleanup can be called qualified. It is a definition of the target, not a claim that the target has been reached.

The authoritative join-phase and join-evidence contract remains [Authenticated multiplayer join](../multiplayer-join.md) (CDESK-26). This document does not redefine its `ProcessStarted` / `ConnectionAttempted` / `JoinConfirmed` phases, its evidence record, or its external qualification gates. The candidate-route and fixture framing follows the [launcher discovery and first-build handoff](README.md), and the launch-plan input binding follows the [vanilla launch adapter comparison](launch-adapter.md).

## Contract sources

Read live from Jira for this document. Ticket status is recorded as read and is unchanged by this documentation-only change.

| Ticket | Status as read | Scope in this contract |
| --- | --- | --- |
| [CDESK-21](https://carbonpanel.atlassian.net/browse/CDESK-21) | To Do | Reviewed grants, instance classes and host-service/egress refusal; ordinary multiplayer route. Plan in comment `13260`; merged synthetic binding slice in comment `13372`. |
| [CDESK-22](https://carbonpanel.atlassian.net/browse/CDESK-22) | In Progress | Trusted ownership of the whole OS process tree, crash-on-launch recovery and descendant cleanup. Restart recovery in comment `12702`, inspect/stop in `12706`, close policy in `12712` and `12765`, stop semantics in `12722` and `12818`, outcome in `12733` and `12824`, fixtures and flake classification in `12409`, `12410`, `13087`. |
| [CDESK-23](https://carbonpanel.atlassian.net/browse/CDESK-23) | In Progress | One framework-neutral typed launch-plan producer; pinned corpus; destination/argument validation. Upstream comparison in comment `12381`. |

No Cargo command, native run, provider call, launch, live multiplayer join, Jira status or assignee change was made for this documentation-only change. Evidence described below is either (a) previously recorded in the linked Jira comments or repository documents and attributed as such, or (b) explicitly `Pending (Not Run)`.

## Vocabulary used here

- **Direct multiplayer join** — an explicit player action that starts the client and targets a pinned Java server destination without passing through the in-game multiplayer menu or a saved favourites/Recent shortcut. Direct join is a *proposed* route in the [handoff](README.md) (L03); this document does not adopt it or authorize it. It remains behind the CDESK-26 gates and an owner decision.
- **Destination pin** — the normalized host and port stored in a server-bound instance binding together with the immutable instance generation, installed/activated pack, runtime and account revision that the join attempt is allowed to use. The pin is an app-owned binding; it is not a DNS name, a probe result, a copied address, or proof of a server.
- **Crash-on-launch recovery** — admission after a lost owner while a run was being established. Recovery must establish a verified OS-boundary identity and a confirmed empty boundary before a new run is admitted. It is not a numeric PID read from a record.
- **Descendant-process cleanup** — observation that the full owned OS tree is empty, not merely that the root process exited or a stage directory was removed.

## Instance classes and the ordinary multiplayer route (CDESK-21)

### Instance classes

| Class | Readiness outcome required | Notes |
| --- | --- | --- |
| Personal (local) | `NoServer` when there is no binding; typed blocker otherwise. | Personal library and its lock stay under the app-owned `personal` root. |
| Imported | `UnqualifiedPack` when the imported pack carries a loader or pending files; that result precedes `ProtectedLaunchUnavailable`. A server binding on an imported instance does not make it qualified. | Imported metadata is untrusted input until qualified. |
| Managed | Typed outcome, but no current code path produces this backing. Any case that must exercise it needs an owner decision on when the record is created. | Reserved for a future explicit world-owned record. |
| Server-bound | Local readiness only (`NoServer`, `UnqualifiedPack`, `ProtectedLaunchUnavailable`) until the gates below are satisfied. | The binding holds one optional normalized Java destination and performs no DNS lookup, server probe or account check ([server-bound-instances.md](../server-bound-instances.md) as cited by [multiplayer-join.md](../multiplayer-join.md)). |

### Reviewed-grant acceptance criteria

A grant may authorize an online join only when all of the following hold and are re-read under the relevant locks at the admission gate:

1. Issuer session, profile, registration, mode and policy digest in the evidence all match the current request. A mismatch is `EvidenceMismatch` — including a mismatch carried only in profile or only in registration.
2. Online mode requires a selected, verified account with Java online entitlement and multiplayer permission. A missing permission is `MultiplayerPermissionRequired`; an unavailable online session is `OnlineSessionUnavailable`.
3. A shifted or untrusted clock is `ClockUntrusted`; an offline boundary with no policy is `OfflinePolicyUnavailable`; an offline-denied boundary must not be reused for an online attempt.
4. An `Unverified` network boundary fails closed as `IsolationRequired`. No grant widens a boundary.
5. The protected native runner, supervision, adapter path and CDESK-27 account reference/entitlement checks are available. A generic unavailable state is not sufficient when a specific blocker is known.
6. The installed local pack matches the qualified server-bound client configuration. An unqualified or mismatched pack blocks the attempt before any process start.

### Host-service and egress boundary

The current protected backend exists on Windows x64 only; elsewhere it reports `Unsupported`, and an isolation failure reports `Isolation` with the meaning "No unprotected session was opened". The Windows protected run uses an AppContainer SID with default (empty) capabilities plus a named job object with a one-process limit. Recorded source inspection found no egress, firewall, loopback, proxy or host-service restriction code, so the reachable host services are the AppContainer defaults, **not an audited isolated boundary**.

Acceptance requires a written contract naming which host services the protected token can reach (clipboard, audio, filesystem, credential stores, XPC) and which egress paths exist (direct sockets, DNS, system proxy, updater), with an explicit fail-closed rule for an `Unverified` boundary. The word *isolated* must not describe a current capability in any user-visible string, and no test or document may describe the Java AWT fixture as a game run.

### What CDESK-21 does not establish

The ordinary multiplayer route stays a typed refusal with a named blocker until CDESK-14, CDESK-15, CDESK-19, CDESK-26 and CDESK-27 are satisfied. The merged slice recorded in comment `13372` is test-only evidence binding in `crates/account/src/play_tests.rs`; it is not reviewed-grant enforcement, not network isolation and not a multiplayer route. A JVM process under WSL or a copied address is not qualification ([multiplayer-join.md](../multiplayer-join.md)).

## Destination pinning and validation (CDESK-23)

CDESK-23 selects one framework-neutral producer for a typed Minecraft launch plan. The in-house Rust resolver is the selected development producer in [launch-adapter.md](launch-adapter.md); both shells consume the same producer, CDESK-19 consumes and rechecks the plan on Windows, CDESK-22 owns supervision, and account/entitlement decisions remain with CDESK-17. The existing Rust artifact plan and leased private view do not by themselves constitute a validated game command.

### Pin acceptance criteria

1. **Corpus pins** record manifest identifiers and digests, supported platform, app-managed Java versions, expected main class, argument/rule evaluation, classpath, asset index and natives, starting from a supported current release and snapshot. Legacy argument formats and an independently obtainable modern Forge processor are comparison fixtures only and expand the shipping matrix only after their own support decisions. No commercial game files, credentials or private worlds are committed.
2. **Typed plan** binds immutable instance, generation, runtime, platform, mode, arguments and account reference. Sensitive paths and the account decision stay in trusted code; only redacted diagnostics leave it. Unknown placeholders, malformed input, unexpected executables, wrong platform/JVM, changed content and a stale account or generation are refused before a command can be assembled. There is no arbitrary-command launch bridge and no account secret in a serialized plan or subprocess metadata.
3. **Plan generation is offline and inert.** Carbon alone fetches or verifies artifacts through its approved transport. Library self-download, telemetry, Java discovery probes, processor spawn, hooks and fallback network access are disabled. Isolated offline generation expects zero external network attempts and zero spawned helpers; any evaluated on-demand planner sidecar is started by Carbon before that measurement, accounted for explicitly, and cannot start helpers or use the network. Missing metadata or an injected failure leaves the active generation and saves unchanged.
4. **Destination validation at admission** re-reads and rechecks, under the relevant locks, that the bound host and port still match the normalized saved address, that the plan's instance/generation/runtime and installed pack still match the pin, and that the reviewed grant and network boundary from CDESK-21 are still current. A server-bound instance that merely parses and stores an address satisfies none of this.
5. **Determinism and negative controls** cover platform exclusions, old and new argument models, classpath order, missing natives, paths with spaces, tampered artifacts, wrong JVM and stale account/generation from both shells. With the runner disabled, every game/installer start is refused. Offline preparation, isolated fixtures and genuinely entitled game-window evidence are recorded separately.
6. **Decision record** delivers a repeatable corpus, candidate matrix, source pins, redacted sample plan, negative-control traces and an ADR, with cold/warm time, helper/process memory, disk size, dependency maintenance and the effect of a second metadata/loader revision. Prefer the smallest maintainable qualified route. If none qualifies, record blockers, keep Play disabled and keep the existing install path usable. Production adoption requires separate owner review.

## Crash-on-launch recovery and descendant cleanup (CDESK-22)

### Trusted ownership

A run owns its full OS process tree until that boundary is empty. Separate instances can run together; stopping run A cannot affect run B or another instance. The framework-neutral operations are start, inspect, subscribe and idempotent stop-by-run-ID, consuming the validated plan from CDESK-23 and the account decision from CDESK-17 through trusted host interfaces.

Tracked state carries starting / running / stopping / draining / finishing, root status, termination initiator, resource-limit reason and confirmed drain, and preserves an `unsettled` outcome where observation was lost. UI receives only redacted run state (run UUID, instance UUID, phase and terminal observation); only the owning host controls the run. Vault entries, passwords and reusable bearers stay out of start messages, serialized session state, logs and game-visible inputs. Subscribe and outcome are read-only: they cannot start, stop or reconfigure a run.

### Crash-on-launch recovery acceptance criteria

1. **Durable identity, not a stored PID.** Recovery is determined by a verified OS-boundary identity. On Windows the run creates a job object named from the run UUID in the session-local namespace with kill-on-last-close, and writes the pending-run record before process creation with the run UUID and originating Windows session only — no executable, credential or PID. The creating handle keeps full control; the DACL grants the launcher's user only query access so a fresh open cannot reconfigure or terminate the job.
2. **Recovery-required fence.** A record left by a lost owner is retired only when its session matches the current session and the named job is absent or reports zero active members. A live job, a different session, an unreadable job, an observation error, a legacy `pending-run-v1` record or damaged content all return the recovery-required result. A duplicate job name is refused rather than adopted. The transient tree is retained until the boundary is verified, then retired. After a double failure, refuse a conflicting restart until emptiness is established.
3. **Admission-time enforcement.** An accepted stop survives the transition to running: a suspended root created into a stopped job is terminated and drained before it can run, with a recheck immediately before resume. A late stop cannot suppress a completed run; a stop that wins publishes no disposable save.
4. **Linux boundary.** Use a fresh PID namespace with a trusted init/reaper and an external owner that observes GUI death before admitting the payload. Report confirmed drain only after `waitpid` returns `ECHILD`. If using a delegated cgroup v2 subtree, verify delegation, controllers, `cgroup.kill` and `cgroup.events populated`; size `pids.max` for JVM threads rather than Windows process counts. Restricted hosts surface an explicit refusal. WSL/subsystem evidence is reported separately from native Linux acceptance.

### Descendant-process cleanup acceptance criteria

1. Root exit, a stage-directory removal and a JVM/WSL process observation do not prove drain. Completion is claimed only after the owning run observes an empty boundary: job membership/count on Windows, reaped descendants and `ECHILD` on Linux.
2. Stop first requests a supported graceful close and only then escalates after a documented bound. Repeated stop is idempotent while draining; force and graceful are distinct in the redacted record, and a forced result must not read as a graceful close that might imply the game saved.
3. Root status is distinct from drain observability: a drained run whose root failed reports a sample failure, while `unsettled` is reserved for outcomes the owner could not verify. An observed resource-limit refusal is recorded separately from the end reason.
4. The requested stop-and-exit closes the launcher only when the retained terminal record reports an empty boundary. An unconfirmed or still-populated boundary keeps the launcher open with a recovery state; no save success is claimed without a game acknowledgement.
5. No leaked handles or leases, untouched unrelated canaries and a second instance still working, with player saves, settings and private state preserved across every refusal and recovery path. Cross-process per-instance exclusivity holds from reservation through confirmed drain; global registry locks cover short record mutations only and are released before OS waits. Short registry locks, stale events and two launchers racing for one instance are covered by named negative cases.
6. Benign fixtures without a live account exercise a parent exiting before its child/grandchild, startup cancellation, repeated stop, ignored graceful requests, owner loss at each admission/drain boundary, restricted hosts and stale events. Record membership before/after, time to drain and exit reason. Native Windows and native Linux have separate acceptance records.

## Evidence classification

`Verified (recorded)` means the result was reported in the linked Jira comments or repository documents at the named checkpoint and is **not re-run in this PR**. `Pending (Not Run)` means no qualifying evidence exists in the cited inputs. This PR adds no test result of its own.

| Check | Evidence class | Status | What advances it |
| --- | --- | --- | --- |
| Synthetic evidence-binding mismatches (profile-only, registration-only, mode, issuer session, policy digest) | Unit / synthetic, `crates/account/src/play_tests.rs` | Verified (recorded, CDESK-21 comment `13372`) | Review, not a live grant; live entitlement remains blocked. |
| Deterministic argument generation and corpus pins, tampered artifacts, wrong JVM, stale generation | Unit / synthetic and pinned public corpus | Verified (recorded, [launch-adapter.md](launch-adapter.md), CDESK-23 comment `12381`) | Both-shell comparison with the selected producer and an ADR decision. |
| Windows job drain, repeated stop, separate jobs, same-instance reservation conflict, owner exit without destructors | Unit / fixture, Windows x64 | Verified (recorded, CDESK-22 comments `12418`, `12426`, `12702`, `12706`) | Production game tree under CDESK-19, not the one-process Java sample. |
| Restart recovery by named job identity, foreign session, denied control open, duplicate name, damaged/legacy record | Unit / fixture, Windows x64 | Verified (recorded, CDESK-22 comment `12702`) | Unresolved-journal recovery for a real run that writes player saves. |
| Graceful-then-forced stop, root failure vs `unsettled`, resource-limit reason, stop-and-exit gate | Unit / fixture plus scoped native sample observation | Verified (recorded, CDESK-22 comments `12722`, `12765`, `12818`, `12824`, `12825`) | Confirmation on a production game tree rather than the fixed sample. |
| PID namespace descendant reaping, owner-death witness, restricted-host refusal | Ordinary-user WSL2 fixture, Ubuntu 24.04 x86-64 | Verified (recorded as subsystem evidence, CDESK-22 comments `12409`, `12410`) | Native Linux desktop acceptance; WSL2 does not qualify it. |
| Native Windows x64 supervision of a real game tree with descendants and player saves | Native OS / game process | **Pending (Not Run)** | Authorized CDESK-19 launch with a benign game tree and disposable saves; record OS/build, membership, drain time and exit reason. |
| Native Linux desktop supervision, audio, reopening a world and restricted-host behavior | Native OS / game process | **Pending (Not Run)** | Native Linux host with authorized launch; WSL2 fixture evidence does not substitute. |
| Live host-service and egress inventory under the protected token | Fixture plus native OS boundary | **Pending (Not Run)** | Implemented boundary, fixture-only checks asserting today's refusal path, and native witness; do not describe the current state as isolated. |
| Direct multiplayer join to a pinned destination with confirmed in-game/server evidence | Live multiplayer server with an entitled account | **Pending (Not Run)** | CDESK-14 registration, CDESK-15 native sign-in/credential storage, CDESK-19 protected launch, CDESK-26 join evidence and CDESK-27 entitlement, plus a real authorized online-mode server with a matching pinned pack and separate native Windows and native Linux runs. |
| Destination validation against a live DNS/probe/server response | Live multiplayer server | **Pending (Not Run)** | Explicit connection attempt through the provider-scoped online boundary and independent confirmation; a copied address, DNS resolution or process start is not sufficient. |

## Non-goals

This contract does not adopt or authorize direct join, favourites/Recent shortcuts, Quick Play, LAN, invitations, Realms or service-specific routes; it does not define server pack synchronization or automatic reconnect. It does not change the CDESK-80 server-binding contract, the CDESK-26 join phases or evidence record, account/entitlement decisions (CDESK-17), the protected launch entry point (CDESK-19), or any Jira workflow state. It adds no credentials, tokens, entitlement material, private server secrets, player data or commercial game files. Nothing here claims native gameplay, a network isolation capability, a live multiplayer join or a production game-run qualification.
