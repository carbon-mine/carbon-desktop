# Private subscriptions, invitations and Panel publishing scope (CDESK-58)

**Status:** Decision-adjacent record (docs only). The owner decision itself lives in `docs/adr/0006-private-subscriptions-scope.md`, which is authoritative for CDESK-58 and remains **Proposed** (the owner decision is not signed). No implementation, publishing, or authorization is claimed. Every qualification and verification cell in this record is `Pending (Not Run)` unless marked `Blocked (CDESK-53 In Progress)`.

Supplements the authoritative CDESK-58 scope decision with the discovery scope, non-goals, evidence and boundary framing, and qualification placeholders for optional private or Panel-assisted workflows while retaining independent registry operation. Tracked in Jira CDESK-58; plan comment `13191` (2026-12-01). This is docs slice 1 from that plan. Slices 2 (dependency matrix) and 3 (retention/ownership table) are folded into this record where useful. Implementation slice 4 and every publishing decision remain blocked.

## Scope

- Carry the discovery scope for private subscriptions, invitations/grants and Panel-assisted publishing; the decision options themselves are framed and owned by `docs/adr/0006-private-subscriptions-scope.md` (authoritative, still Proposed).
- State the CDESK-53 dependency: what each option would require from the versioned sync contract, and that none of it is delivered.
- State which data classes would cross the trust boundary for each option, by reference to `docs/retention.md`.
- Carry the non-goals and safety rules from plan comment `13191`.
- Keep qualification placeholders (`Pending (Not Run)` / `Blocked`) for every case; nothing here has been run.

## Non-goals

- No implementation of private subscription, invitation or publishing flows before the decision and the contract.
- No silent expansion of Panel authority into desktop trust decisions.
- No decision that removes or degrades independent registry operation.
- No release, provider or authorization claim arising from this ticket.
- No second desktop frontend: Panel publishing cannot be scoped as a frontend; GPUI remains the sole active frontend.
- No logging or rendering of token or invitation identifiers.
- No change to `home.rs`, Rust, Cargo, UI or any file other than this document.
- No claim that private subscriptions, invitations or Panel publishing exist or are authorized.
- No competing owner-decision record: `docs/adr/0006-private-subscriptions-scope.md` is the only decision record for CDESK-58; this record neither ratifies it nor substitutes for it.

## Base and verification

Re-verified against `origin/main` at `78707c3b546a9a70d585c45e9e4d50329df76191` on 2026-12-10, after the independent review of 2026-12-09 (this branch's head `66a3599e` against main `33294126`). Anchors were re-checked with `git show origin/main:<path>`. Plan comment `13191` states its base as `16d802c0`; the anchors it cites still resolve at the current `origin/main`, with line numbers re-derived below.

## Retention clause (acceptance test)

The live ticket requires recorded owner decisions and access requirements for optional private or Panel-assisted workflows **while retaining independent registry operation**. That clause is the acceptance test for every option here: no option may make an independent registry path impossible or second class. Any option that fails this clause is rejected, not deferred. ADR 0006 records the same clause as its independent-registry acceptance test (`docs/adr/0006-private-subscriptions-scope.md:25-29`).

## Decision options (ADR 0006 is authoritative)

`docs/adr/0006-private-subscriptions-scope.md` is the canonical decision record for CDESK-58 and remains **Proposed**; its owner decision is unsigned (`docs/adr/0006-private-subscriptions-scope.md:3`). The option labels below follow ADR 0006 exactly (they replace the conflicting A/B/C labels of this record's first draft, which duplicated the decision ADR 0006 now owns). Nothing here ratifies or implements any option.

| Option (per ADR 0006, `:13`, `:17`, `:21`) | Summary | Status |
| --- | --- | --- |
| A — independent local registry (default) | A publisher or operator runs their own feed; the desktop verifies signed releases exactly as for any other publisher; no account relationship, no invitations, no Panel dependency. Adds no new trust surface. | Default; remains the baseline even if B or C is selected |
| B — private Panel libraries (optional) | Per-account opt-in to a private Panel library; release bytes still arrive as signed metadata verified by the desktop. Requires, beyond the A path: an invitation and grant model with explicit scope and audience, revocation that blocks new installs without destroying a healthy local generation, data-residency, export/deletion and support paths; a revoked or unmatched grant fails closed and never weakens signature, freshness or rollback checks. | Pending owner decision |
| C — Panel-assisted publishing | A maintainer uploads signed releases to Panel; the desktop verifies them under the same contract as any independent publisher. Panel is publication convenience, not a trust root; requires publication-approval and key-custody decisions. | Pending owner decision |

The retained baseline — a desktop can obtain, verify, install, update and roll back releases from an independent registry without Panel, invitation or private subscription — is ADR 0006's independent-registry clause (`docs/adr/0006-private-subscriptions-scope.md:25-29`) and is the acceptance test for B and C there and here.

Open owner questions (audience ownership, grant scope vocabulary, key custody, revocation semantics, data residency, support path) are recorded in ADR 0006's owner-decision table (`docs/adr/0006-private-subscriptions-scope.md:31-46`), with evidence expectations in its consequences clause (`:50`), and are not duplicated here.

Grant, audience, withdrawal and rotation mechanics are sketched in `docs/registry-config-grants-rotation.md` (CDESK-56); that document is a local, fixture-only contract draft, not a delivered guarantee.

## CDESK-53 dependency

CDESK-53 ("Obtain the versioned sync contract and independent test registry") is **In Progress** in Jira (verified 2026-12-10 UTC) and has delivered no signed A/B sync contract, trust anchors or independent reference registry (`docs/adr/0005-sync-trust-boundary.md:3-5`). Every option below is blocked on it for anything involving signatures, freshness, revocation, rollback, audience/scope grants or normative errors.

| Contract field (from CDESK-53 / plan comment `13191`) | Required by A (independent registry) | Required by B (private libraries) | Required by C (Panel-assisted publishing) | Status |
| --- | --- | --- | --- | --- |
| Versioning / contract version | Yes | Yes | Yes | Blocked (CDESK-53 In Progress) |
| Canonicalisation rules | Yes | Yes | Yes | Blocked (CDESK-53 In Progress) |
| Trust bootstrap and rotation | Yes | Yes | Yes | Blocked (CDESK-53 In Progress) |
| Signature verification | Yes | Yes | Yes | Blocked (CDESK-53 In Progress) |
| Freshness | Yes | Yes | Yes | Blocked (CDESK-53 In Progress) |
| Revocation | Yes | Yes | Yes | Blocked (CDESK-53 In Progress) |
| Rollback policy | Yes | Yes | Yes | Blocked (CDESK-53 In Progress) |
| Audience / scope grants | No (A issues no invitations) | Yes (core) | Optional | Blocked (CDESK-53 In Progress) |
| Normative client error cases | Yes | Yes | Yes | Blocked (CDESK-53 In Progress) |

Until CDESK-53 delivers, use labelled controlled local manifests only; they supply no published protocol identity. The contract shape sketched in `docs/registry-subscription-release-contract.md` (CDESK-54 draft: trust states, CDESK-53 field mapping, acceptance matrix) is local/fixture contract-draft evidence, not a delivered guarantee.

## Retention and ownership (by reference)

Data classes are defined in `docs/retention.md` (`docs/retention.md:7-21`, `:32-41`). This record does not restate them. Crossing the trust boundary means a data class leaves the desktop trust boundary toward a service, registry or publisher.

| Option (per ADR 0006) | Data classes that may cross the trust boundary | Classes that must not cross | Retention reference |
| --- | --- | --- | --- |
| A — independent local registry (default) | Release bytes/metadata only | All player data, credentials, indexes | `docs/retention.md:13`, `:14`, `:20`, `:30` |
| B — private Panel libraries (subscription stream) | Release bytes/metadata; audience identity (open question) | Instance player data; credentials/tokens; personal indexes | `docs/retention.md:14`, `:20`, `:30` |
| B — invitation and grant model | Release bytes/metadata; grant/audience identifiers | Instance player data; credentials; tokens/keys | `docs/retention.md:14`, `:20`, `:30` |
| C — Panel-assisted publishing | Release bytes/metadata; publishing metadata | Instance player data; credentials; personal indexes | `docs/retention.md:14`, `:17`, `:20` |

Shared immutable caches (`game-files-v1`) and replaceable metadata (`vanilla-metadata-v1`) remain conservatively retained; removal flows must not delete shared objects of ambiguous ownership (`docs/retention.md:17-18`, `:30`, `:60`).

## Acceptance cases (from plan comment `13191`)

| Case | Expected | Verification status |
| --- | --- | --- |
| Private subscription | independent registry path still available and documented | Pending (Not Run) |
| Invitation or grant | scope and audience explicit; fail closed when unmatched | Pending (Not Run) |
| Panel-published artifact | verified by the desktop under the same contract as any publisher | Pending (Not Run) |
| Revoked or withdrawn access | new install blocked; existing safe A remains | Pending (Not Run) |
| Token or invitation identifiers | never logged or rendered | Pending (Not Run) |
| Ambiguous ownership | recorded as pending owner-decision fields (e.g. Named operators) in ADR 0006, not assumed | Recorded in this document |

Signed-registry replay for any case above is `Blocked (CDESK-53 In Progress)`.

## Safety

- Private or invited access must not weaken signature verification, freshness, revocation or rollback safety.
- Panel publishing must not bypass desktop verification or mutate local player data without explicit user intent and transactional safety.
- Decisions that change the trust boundary require an ADR, not only a Jira decision.
- A green hosted or virtual CI run is build, test and lint evidence only; it is not gameplay or provider qualification (`docs/release-gates.md:97-98`).
- Release promotion is a separate owner decision from PR CI and merge (`docs/release-gates.md:3`, `:16`, `:99`).

## Anchors verified against origin/main

| Anchor | What it establishes |
| --- | --- |
| `docs/adr/0006-private-subscriptions-scope.md:3`, `:11-23`, `:25-29`, `:31-46` | Authoritative CDESK-58 scope decision: Proposed, owner decision unsigned; option definitions A/B/C; independent-registry acceptance clause; owner-decision fields still pending |
| `docs/adr/0005-sync-trust-boundary.md:3-5` | The sync workstream has not delivered a signed release, trust anchor, revocation feed or reference registry |
| `docs/registry-subscription-release-contract.md:1-3` | CDESK-54 contract draft (local/fixture): trust-state and field shape only; not an implementation, not signed-registry interoperability |
| `docs/registry-config-grants-rotation.md:1-3` | CDESK-56 state-taxonomy draft (local/fixture) for conflicts, grants, withdrawal and rotation; no delivered guarantee |
| `docs/discovery/README.md:139-150` | Panel's registry proposal describes publisher/registry behaviour and suggests TUF as an option (claim at `:141`); Cloud's managed-hosting contracts concern server placement and allocation; no authoritative versioned Desktop client sync contract exists in the inspected inputs |
| `docs/adr/0001-desktop-boundaries.md:3-17` | Desktop owns the library and execution boundary; install, account, execution and storage decisions stay in services with named operations exposed to GPUI |
| `AGENTS.md:3` | GPUI is the sole active frontend |
| `docs/gpui-parity.md:22-23`, `:33-36` | Svelte/Tauri shell is a historical visual/reference artifact only; no second active frontend |
| `docs/storage.md:3-5` | Local fixture excludes registry, provider and account participation |
| `docs/storage.md:62-80` | Loopback supplier is app-owned and not selectable; no published protocol identity |
| `docs/server-bound-instances.md:5-7` | Binding is passive; an address certifies nothing about destination, pack or account |
| `docs/server-bound-instances.md:19` | Join path still needs approved account, protected runner, qualified game/loader and independent connection verification |
| `docs/release-gates.md:3`, `:16`, `:95`, `:97-99` | Release promotion is separate from PR CI/merge; PR CI never publishes; hosted/virtual runs are not gameplay or hardware/provider qualification; merge is not release promotion |
| `docs/handoff.md:90` | The sync owner supplies authority, signed fixtures and independent registry before interoperability can be tested |
| `docs/handoff.md:103` | Remaining gate: integrate the sync workstream's versioned contract and signed releases A and B from an independent registry |
| `docs/retention.md:7-21` | Data-class inventory |
| `docs/retention.md:32-41` | Explicit deletion modes and retention expectations |
| `docs/retention.md:30`, `:56-60` | Shared cache conservatism and safety boundaries for deletion/recovery |
| `docs/account.md:18-29` | Microsoft consumer account verification and entitlement boundaries |
| `docs/account.md:30-46` | Desktop account service boundaries, vault namespaces, sign-out scope |
| `docs/ab-update-qualification-matrix.md:9-12` | The matrix records that CDESK-53 supplies no signed contract and that signed-registry interop is not claimed there (the matrix's own `To Do` ticket-status text is stale; live Jira shows In Progress as of 2026-12-10) |
| `docs/ab-update-qualification-matrix.md:84` | Retention rules reference (`docs/retention.md:30`, `:56-60`) |

## Verification status

- This change is documentation-only. It adds no Rust, Cargo, GPUI, Tauri, UI, account, storage or Jira workflow behavior changes.
- Every qualification and verification cell above is `Pending (Not Run)`; signed-registry cells are `Blocked (CDESK-53 In Progress)`.
- CDESK-53 was read from live Jira on 2026-12-10 UTC: status `In Progress`; no signed A/B contract or independent reference registry has been delivered.
- No private subscription, invitation or Panel publishing flow is claimed to exist or be authorized by this record. The owner decision remains open in ADR 0006 (Proposed, unsigned).
