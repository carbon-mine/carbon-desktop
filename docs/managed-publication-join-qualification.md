# Managed publication and server join qualification

Status: local/fixture/contract-draft (CDESK-57 Slice 1, docs-only).

This document defines the qualification runbook, evidence checklist, and artifact schema for managed publication and server join. It is a contract draft for future qualification work. It does not claim that independent managed publication, signed-registry interoperability, protected launch, or authenticated multiplayer join is qualified today.

## Scope and boundaries

- This slice is documentation only. It records the contract draft and evidence shape required before any qualification claim.
- Every claim in this document is local/fixture/contract-draft unless backed by a separately recorded native qualification artifact on an approved host.
- CDESK-53 signed contract is not available. Do not claim signed-registry interoperability, independent registry trust, or cross-implementation publication compatibility from this document or from local fixtures.
- Hosted or virtual CI evidence never replaces physical hardware or provider qualification gates (`docs/release-gates.md:98`).
- A WSL or JVM process start alone does not qualify a join (`docs/server-bound-instances.md:20`, `docs/multiplayer-join.md:56`).
- Process start, connection attempt, and confirmed in-game join must be recorded as separate phases; no phase may be inferred from another (`docs/multiplayer-join.md:13-22`, `docs/server-bound-instances.md:20`).

## Related documents

Adjacent drafts and records merged after this draft's pinned base:

- [Registry subscription and release contract](registry-subscription-release-contract.md) — CDESK-54-side contract draft, blocked on the same CDESK-53 handoff, with its own acceptance matrix; complementary to this document's publication/join evidence schema.
- [Prepared launch handoff](launch-handoff.md) and [ADR 0007](adr/0007-prepared-launch-handoff.md) (Proposed) — the prepared-launch seam the join phases in this runbook ride on.
- [Acceptance matrix](acceptance-matrix.md) row A8 (`:111`) — the OS-level authenticated multiplayer join row, blocked by `GATE-ACCOUNT`, `GATE-MULTIPLAYER`, `GATE-IMPL-PLAY`, and `GATE-IMPL-JOIN`.
- [Packaging qualification matrix](packaging.md) — publication/distribution adjacency for the artifacts this runbook publishes, installs, and verifies.

## Verified anchors (origin/main at `78707c3b`)

Every anchor below was re-read at `origin/main`
`78707c3b546a9a70d585c45e9e4d50329df76191`. Line numbers are not portable across commits;
re-read them if that SHA changes. `docs/release-gates.md` was rewritten on 2026-12-07
(`d3df6da`) and `docs/discovery/README.md` content moved since the pinned base, so anchors
in both files are re-derived for this commit.

| Anchor | Verified fact used by this contract draft |
| --- | --- |
| `docs/release-gates.md:3`, `:24-26`, `:99` | Release promotion is a separate owner-approved gate; merge/CI is not release promotion. |
| `docs/release-gates.md:47`, `:51` | Promotion evidence must identify exact tested SHA and required evidence categories. |
| `docs/release-gates.md:81-91` | Manual gate registry covers Windows/Linux/macOS native hardware, provider/account, and distribution signing gates. |
| `docs/release-gates.md:95-97` | PR CI cannot publish packages, upload private inputs, or imply production gameplay qualification. |
| `docs/server-bound-instances.md:7` | Carbon does not currently offer a working Join server or Open Minecraft for bound instances. |
| `docs/server-bound-instances.md:19` | CDESK-27 still needs approved account reference/entitlement, protected runner, exact qualified game/loader Quick Play combination, and independent connection verification. |
| `docs/server-bound-instances.md:20` | CDESK-26 needs real authorized online-mode server, matching local pack, native Windows/Linux, approved app registration; evidence must distinguish process start, connection attempt, confirmed in-game join; includes stopped/unreachable, mismatched pack, manual fallback. |
| `docs/multiplayer-join.md:1-10` | Authenticated multiplayer join is not yet qualified; saved binding/copy/process start/JVM-under-WSL do not complete CDESK-26. |
| `docs/multiplayer-join.md:11-22` | Join phases are ordered and distinct: `ProcessStarted`, `ConnectionAttempted`, `JoinConfirmed`; failures record typed outcome after last observed phase. |
| `docs/multiplayer-join.md:24-37` | Join evidence records are app-owned, redacted, and must identify attempt without secrets/tokens. |
| `docs/multiplayer-join.md:39-49` | Admission/readiness gates require re-read/validation under locks: bound address, account/entitlement/multiplayer permission, qualified pack match, protected runner/supervision/adapter, provider-scoped online boundary. |
| `docs/multiplayer-join.md:50-59` | External qualification gates require approved registration/native sign-in, protected launch path, authorized server with matching pinned local pack, native Windows and Linux, separate phase evidence, and failure coverage. |
| [crates/profiles/src/server.rs:169-183](../crates/profiles/src/server.rs#L169-L183) | Local `ServerJoinReadiness` is narrow (`NoServer`, `UnqualifiedPack`, `ProtectedLaunchUnavailable`) and reports local explanations only; no account/provider/server/network authorization. |
| [crates/profiles/src/server.rs:186-198](../crates/profiles/src/server.rs#L186-L198) | Join readiness is derived from local binding and imported-pack qualification state only. |
| `docs/discovery/README.md:147-148` | C2 handoff requires independent fixture registry reference/hosting semantics, maintainer publish instruction, matching online-mode server inputs, and expected verification/install/update/denial/recovery results for both consumers. |
| `docs/gpui.md:17-54` | GPUI build/run path and `--ready-file` startup marker provide an application-side timing signal; on-screen image and matched external interval are needed for paint/comparison qualification. |

## Prerequisites and gates

All items below are qualification prerequisites. No item may be marked complete by local fixtures, docs, or hosted CI alone.

Ownership: this ticket (`CDESK-57`) owns the protected runtime host, the join runbook, and the protected-execution evidence. `CDESK-55` owns the A/B release cases and their evidence format; its slice 4 defers the runtime host here, which is why the `CDESK-55` row is a data prerequisite rather than a host dependency.

| Gate | Requirement | Status |
| --- | --- | --- |
| CDESK-53 signed contract | Independent signed publication contract, trust bootstrap/rotation/revocation/freshness/rollback policy, and signed fixture identity are required before any signed-registry interop claim. | Pending (Not Run) |
| CDESK-55 A/B release evidence | Staged immutable A/B releases and consumer recovery evidence, in the shape defined by the CDESK-55 A/B matrix (PR #115), required before publish-to-join qualification uses managed publication fixtures. `CDESK-57` owns the protected runtime host; `CDESK-55` supplies the A/B release cases and evidence shape only, so this gate is not circular. | Pending (Not Run) |
| Approved app registration / native sign-in | Approved Microsoft application registration and native sign-in/credential storage path required for authenticated join evidence. | Pending (Not Run) |
| Protected launch path | Production protected launch, native runner/supervision/adapter dependencies, and account/entitlement checks required by approved join path. | Pending (Not Run) |
| Authorized online-mode server | Real authorized online-mode server with matching pinned local client pack; base case has no Carbon registry dependency. | Pending (Not Run) |
| Native Windows host | Physical Windows hardware qualification run with OS/driver/GPU details and observed result. | Pending (Not Run) |
| Native Linux host | Physical Linux host qualification run with distro/compositor/driver details and observed result. | Pending (Not Run) |
| Provider/account entitlement | Provider-specific manual verification on an entitled test profile, with redacted evidence. | Pending (Not Run) |

## Evidence artifact schema (contract draft)

Every qualification run must produce a redacted artifact bundle. Fields below are required unless marked optional. Unknown or unavailable values must be recorded explicitly; do not omit required fields.

### Run metadata

| Field | Type | Description |
| --- | --- | --- |
| `schema_version` | string | Contract-draft schema identifier for this document revision. |
| `run_id` | string | Unique local/fixture/contract-draft run identifier. |
| `ticket` | string | Jira ticket, e.g. `CDESK-57`. |
| `tested_sha` | string | Exact Git commit SHA tested. |
| `tested_ref` | string | Branch/tag/PR context for the tested SHA. |
| `build_artifact` | object | Build command, artifact path/name, hash, and signing/provenance state. Unsigned dev builds must be labeled unsigned. |
| `host` | object | `platform` (`windows` or `linux`), physical/virtual flag, OS version, CPU/GPU/driver/compositor details, and whether the host is native. |
| `tester` | string | Operator identity or role label; redact personal contact details. |
| `started_at` | RFC 3339 timestamp | Run start time. |
| `ended_at` | RFC 3339 timestamp | Run end time. |
| `duration_ms` | integer | Total run duration in milliseconds. |
| `result` | enum | `Pending (Not Run)`, `pass`, `fail`, `blocked`, or `incomplete`. Unrun qualification rows use `Pending (Not Run)`. `unavailable` is a case-level outcome only (see the join attempt record); a run with no confirmed case is recorded here as `blocked` or `incomplete`, with the case-level outcomes preserved. |

### Publication cycle record

| Field | Type | Description |
| --- | --- | --- |
| `cycle_id` | string | Stable cycle identifier within the run. |
| `cycle_kind` | enum | `publish_a`, `publish_b`, `recovery_a`, `recovery_b`, or other explicitly named cycle. |
| `publisher_identity` | string | Redacted maintainer/operator identity; no secrets. |
| `source_input` | object | Local/fixture/contract-draft input reference. Must not be described as CDESK-53 signed-registry interop. |
| `immutable_release_id` | string/null | Immutable release identity/digest for the published artifact. Present and non-null when publication completed; null/absent when publication did not complete. |
| `previous_release_id` | string/null | Prior release identity for mutation checks; null for first release. |
| `publish_started_at` | RFC 3339 timestamp/null | Publication start; present and non-null when publication started, null/absent when it did not. |
| `publish_completed_at` | RFC 3339 timestamp/null | Publication completion, or null if not completed. |
| `publish_duration_ms` | integer/null | Publication duration. |
| `verification` | object | Hash/signature/manifest verification outcomes. Signature verification against CDESK-53 is `Pending (Not Run)` until CDESK-53 exists. |
| `install_started_at` | RFC 3339 timestamp/null | Install start; present and non-null when the install step started, null/absent when it did not. |
| `install_completed_at` | RFC 3339 timestamp/null | Install completion; present and non-null when the install step completed, null/absent when it did not. |
| `install_duration_ms` | integer/null | Install duration. |
| `outcome` | enum | `Pending (Not Run)`, `pass`, `fail`, `blocked`, or `incomplete`. |
| `failure_class` | enum/null | Required when outcome is `fail` or `blocked`; see Failure classification. |
| `notes` | string | Redacted operator notes. |

Timestamps and the release identity in this record follow one rule: present and non-null when the corresponding publish or install step started or completed, absent/null when it did not. A `fail` or `blocked` cycle therefore carries partial timestamps and the required `failure_class`, with null/absent fields for the steps that never ran; a step that completed always records its completion timestamp.

### Join attempt record

| Field | Type | Description |
| --- | --- | --- |
| `attempt_id` | string | Unique attempt identifier. |
| `cycle_id` | string | Publication cycle identifier for the release this attempt installs and tests; the same identifier the publication cycle record uses. This link is what proves which publication cycle and `immutable_release_id` each join attempt tested. |
| `instance_id` | string | App-owned instance/profile identifier. |
| `account_revision` | string/null | Redacted account revision/reference used for admission. |
| `activation_digest` | string/null | Installed/activation digest for the qualified pack/content. |
| `server_address_normalized` | string | Normalized bound destination; redact or use reserved test addresses in public artifacts. |
| `admission_checks` | object | Bound address match, account/entitlement/multiplayer permission, qualified pack match, protected runner/supervision/adapter, and provider-scoped online boundary. Each check is `Pending (Not Run)`, `pass`, `fail`, or `blocked`. |
| `phases.process_started_at` | RFC 3339 timestamp/null | `ProcessStarted` timestamp. |
| `phases.connection_attempted_at` | RFC 3339 timestamp/null | `ConnectionAttempted` timestamp. |
| `phases.join_confirmed_at` | RFC 3339 timestamp/null | `JoinConfirmed` timestamp. |
| `last_observed_phase` | enum/null | `ProcessStarted`, `ConnectionAttempted`, `JoinConfirmed`, or null. |
| `outcome` | enum | `Pending (Not Run)`, `confirmed`, `unavailable`, `failed`, `blocked`, or `incomplete`. |
| `failure_class` | enum/null | Required for `unavailable`, `failed`, `blocked` or `incomplete`. For an `unavailable` outcome the class is specific, and a stopped, unreachable or DNS-failing destination is `connection_unreachable`. |
| `join_duration_ms` | integer/null | Duration from `ProcessStarted` to `JoinConfirmed` when confirmed; otherwise null. |
| `evidence_refs` | array | Redacted log/screenshot/video/trace references. No secrets, tokens, or private server secrets. |

`unavailable` is deliberately distinct from `failed`. A stopped, unreachable or DNS-failing
destination is an unavailable outcome with `failure_class: connection_unreachable`; it is
not a join failure, because no join was refused on its merits. `failed` is reserved for an
attempt that reached admission or connection and did not join. Do not record an
`unavailable` case as `failed`, and never record any of them as `confirmed`.

## Runbook checklist (contract draft)

The checklist below is ordered. Do not skip a gate and do not promote a later phase result when an earlier required gate is blocked.

| Step | Action | Expected evidence | Result |
| --- | --- | --- | --- |
| 1 | Record exact tested SHA, build command/artifact hash, and host details. | Run metadata complete; host classified as physical native Windows/Linux or explicitly blocked. | Pending (Not Run) |
| 2 | Confirm gate status for CDESK-53, CDESK-55, app registration, protected launch, authorized server, and entitled account. | Gate table completed with blocked reasons where applicable. | Pending (Not Run) |
| 3 | Publish immutable release A through the approved independent path. | Publication cycle record with immutable ID, verification outcome, duration, and failure class if any. | Pending (Not Run) |
| 4 | Install/activate release A on target host and record install duration. | Install record tied to immutable release A; no mutation of unrelated instance data. | Pending (Not Run) |
| 5 | Launch, connect, and attempt join for release A on matching authorized server. | Join attempt record with distinct phase timestamps or typed blocked/failure before start. | Pending (Not Run) |
| 6 | Publish immutable release B as a distinct release. | Release B has distinct immutable identity; release A remains unchanged. | Pending (Not Run) |
| 7 | Install/activate release B and repeat join cycle. | Separate cycle/join records with durations and failure classification. | Pending (Not Run) |
| 8 | Exercise recovery/failure cases: stopped/unreachable server, mismatched pack, entitlement/permission missing, and manual fallback. | Each case has a typed outcome and failure class; a stopped or unreachable server is recorded as `unavailable` with `connection_unreachable`, never as a join failure; no case recorded as `JoinConfirmed` without confirmation evidence. | Pending (Not Run) |
| 9 | Record redacted artifacts and unresolved limitations. | Artifact bundle contains required fields, redaction applied, and no secrets/private inputs. | Pending (Not Run) |

## Acceptance matrix

Every unrun qualification cell is `Pending (Not Run)`. A cell may be updated only by a recorded native/provider qualification run with evidence refs.

| Case | Expected | Windows | Linux |
| --- | --- | --- | --- |
| Two immutable releases published by a maintainer | Distinct immutable identities; release B does not mutate release A. No CDESK-53 signed-registry interop claim. | Pending (Not Run) | Pending (Not Run) |
| Publish-to-join cycle A | Publish, install, launch, connect, and join evidence recorded with cycle duration and failure classification. | Pending (Not Run) | Pending (Not Run) |
| Publish-to-join cycle B | Independent second cycle recorded; release A/B identities remain distinct; durations/failures recorded separately. | Pending (Not Run) | Pending (Not Run) |
| Stopped or unreachable server | Reported as unavailable, not as a join failure: `outcome: unavailable` with `failure_class: connection_unreachable`; no `JoinConfirmed`; manual fallback preserved. | Pending (Not Run) | Pending (Not Run) |
| Mismatched local pack | Refused before or at admission with typed diagnostic; no join confirmation; manual fallback offered where applicable. | Pending (Not Run) | Pending (Not Run) |
| Entitlement or multiplayer permission missing | Blocked before `ProcessStarted`; no process launch. | Pending (Not Run) | Pending (Not Run) |
| Process start without join | Never recorded as joined; final outcome is `unavailable`, `failed`, `blocked` or `incomplete` with the last observed phase and, where the outcome requires one, a failure class. A destination that stops, becomes unreachable or fails DNS after start is `unavailable` with `connection_unreachable`, not a join failure. | Pending (Not Run) | Pending (Not Run) |
| Manual fallback | Copy server address/manual path remains available; fallback is not recorded as Carbon join qualification. | Pending (Not Run) | Pending (Not Run) |

## Failure classification (contract draft)

| Failure class | Meaning | Typical last phase |
| --- | --- | --- |
| `blocked_prerequisite` | Required gate missing (CDESK-53, CDESK-55, approved registration, protected launch, authorized server, entitled account, native host). | null |
| `publication_failed` | The publish step failed after it started (e.g., registry/upload/publish error); no immutable release was produced. | null (no join attempted) |
| `installation_failed` | The install/activation step failed after it started (e.g., disk full, install error); the release was not activated. | null (no join attempted) |
| `admission_denied` | Local/admission checks refused start (address mismatch, entitlement/permission, unqualified/mismatched pack, runner unavailable, boundary unavailable). | null |
| `process_start_failed` | Protected runner could not start the intended client process. | null |
| `connection_unreachable` | Destination stopped/unreachable/DNS/refused before confirmed join. Recorded with outcome `unavailable`, not `failed`. | `ProcessStarted` or `ConnectionAttempted` |
| `join_unconfirmed` | Connection attempted but independent in-game/server confirmation missing or ambiguous. | `ConnectionAttempted` |
| `evidence_invalid` | Missing, corrupt, duplicate, out-of-order, or unreadable evidence; fail closed. | last valid phase or null |
| `operator_cancelled` | User/operator cancelled before confirmation; record explicitly. | last observed phase or null |
| `environment_invalid` | Host/run was not a qualifying native environment (e.g., WSL-only, virtualized claim, missing hardware/provider evidence). | any |

Failed artifact verification (the publication cycle record's `verification` object) is classified `evidence_invalid`, not `publication_failed` or `installation_failed`: a failed hash/signature/manifest check is a digest/signature evidence failure about the published release, not a failure of the publish or install step itself.

## Redaction and safety

- Do not record credentials, bearer tokens, reusable session material, private keys, or raw private server secrets in evidence artifacts.
- Do not store personal libraries, game downloads, or unrelated user-owned paths in the repository.
- Preserve instance data through failure and recovery cases; destructive cleanup is out of scope for this qualification contract.
- Any claim that depends on a manual gate must cite the corresponding release-gates/manual-evidence record; absence of evidence blocks promotion (`docs/release-gates.md:47`, `:83`).
