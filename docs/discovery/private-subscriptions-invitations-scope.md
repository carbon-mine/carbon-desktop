# Private subscriptions, invitations and Panel publishing scope (CDESK-58)

**Status:** Decision record (docs only). No implementation, publishing, or authorization is claimed. Every qualification and verification cell in this record is `Pending (Not Run)` unless marked `Blocked (CDESK-53 To Do)`.

Records owner decisions and access requirements for optional private or Panel-assisted workflows while retaining independent registry operation. Tracked in Jira CDESK-58; plan comment `13191` (2026-12-01). This is docs slice 1 from that plan. Slices 2 (dependency matrix) and 3 (retention/ownership table) are folded into this record where useful. Implementation slice 4 and every publishing decision remain blocked.

## Scope

- Frame the decision options for private subscriptions, invitations/grants and Panel-assisted publishing.
- Compare trust model, data ownership, signature/revocation authority and the retained independent-registry path for each option.
- Record open owner questions instead of assuming answers.
- Map each option to the CDESK-53 versioned sync contract fields.
- State which data classes cross the trust boundary for each option, by reference to `docs/retention.md`.
- Carry the non-goals and safety rules from plan comment `13191`.

## Non-goals

- No implementation of private subscription, invitation or publishing flows before the decision and the contract.
- No silent expansion of Panel authority into desktop trust decisions.
- No decision that removes or degrades independent registry operation.
- No release, provider or authorization claim arising from this ticket.
- No second desktop frontend: Panel publishing cannot be scoped as a frontend; GPUI remains the sole active frontend.
- No logging or rendering of token or invitation identifiers.
- No change to `home.rs`, Rust, Cargo, UI or any file other than this document.
- No claim that private subscriptions, invitations or Panel publishing exist or are authorized.

## Base and verification

Verified against `origin/main` at `2d80d7abff754028d9fd82e687d232867e5215e0`. Anchors were re-checked with `git show origin/main:<path>`. Plan comment `13191` states its base as `16d802c0`; the anchors it cites still resolve at the current `origin/main`, with line numbers re-derived below.

## Retention clause (acceptance test)

The live ticket requires recorded owner decisions and access requirements for optional private or Panel-assisted workflows **while retaining independent registry operation**. That clause is the acceptance test for every option here: no option may make an independent registry path impossible or second class. Any option that fails this clause is rejected, not deferred.

## Candidate workflow families (none exists today)

These are candidate families for a decision. None is shipped or authorized.

### A. Private subscriptions

A publisher or owner offers a non-public release stream to a bounded audience. The desktop consumes it only through the same verified install/update path as any other release.

- **Trust model:** publisher identity and release authenticity still come from the signed contract (CDESK-53). Privacy of the stream does not replace or weaken signature, freshness, revocation or rollback checks.
- **Data ownership:** release bytes and metadata remain publisher/registry data; instance player data remains player-owned and untouched (`docs/retention.md`).
- **Authoritative for signature/revocation:** the publisher under the contract for its own releases; the desktop verifies. Panel, if involved, is not a substitute trust root.
- **Retained independent path:** an independent (public) registry path must remain available and documented for the same content class; a private subscription is an additional audience, not a replacement.
- **Open risks:** audience enumeration, token handling, cache isolation between audiences, and whether a private stream can be mirrored independently.

### B. Invitations / grants

An owner or publisher issues a scoped grant that lets a specific audience install or update a release.

- **Trust model:** a grant is an access decision layered on top of the signed release; it never bypasses verification. Fail closed when audience/scope does not match.
- **Data ownership:** grant records and audience identifiers are service-side or app-local metadata; they must never be logged or rendered. Player data is unaffected.
- **Authoritative for signature/revocation:** release signature authority stays with the publisher/contract; grant issuance and revocation authority is a separate, explicitly owned decision.
- **Retained independent path:** the underlying release must still be obtainable and verifiable through the independent registry path where the publisher permits; grants add access, they do not redefine the release.
- **Open risks:** grant scope/audience definition, expiry, revocation propagation, and whether a revoked grant blocks new installs only or also affects existing safe A.

### C. Panel-assisted publishing

Panel acts as a publisher or registry helper for a release, rather than as a second desktop frontend or a trust root.

- **Trust model:** Panel-published artifacts are verified by the desktop under the same contract as any publisher. Panel does not bypass desktop verification or mutate local player data.
- **Data ownership:** Panel holds publishing/registry-side data; the desktop holds instance/player data. No cross-ownership of player data.
- **Authoritative for signature/revocation:** Panel may be a publisher for its own releases only, under the contract; it is not an implicit authority over other publishers. Revocation follows the contract.
- **Retained independent path:** independent registry operation must remain possible without Panel; Panel-assisted publishing is optional and must not make the independent path second class.
- **Open risks:** whether Panel is publisher, registry or both; key custody; auditability; and whether "Panel publishing" implies a hosted dependency.

### Baseline: independent registry operation

The retained baseline against which every option is tested: a desktop can obtain, verify, install, update and roll back releases from an independent registry without Panel, invitation or private subscription. This baseline is not optional and is not a fallback of lesser quality.

## Decision options comparison

| Axis | A. Private subscriptions | B. Invitations / grants | C. Panel-assisted publishing | Baseline independent registry |
| --- | --- | --- | --- | --- |
| Exists today? | No (candidate only) | No (candidate only) | No (candidate only) | Partially (local contract-draft only) |
| Trust root | Publisher under CDESK-53 contract | Publisher under CDESK-53 contract | Publisher under CDESK-53 contract | Publisher under CDESK-53 contract |
| Signature authority | Publisher | Publisher | Publisher (Panel as a publisher only) | Publisher |
| Revocation authority | Publisher (per contract) | Grant issuer + publisher (open question) | Publisher (Panel as publisher) | Publisher |
| Freshness/rollback safety | Must remain full strength | Must remain full strength | Must remain full strength | Full strength (target) |
| Data that crosses trust boundary | Release bytes/metadata; audience identity | Release bytes/metadata; grant/audience identifiers | Release bytes/metadata; publishing metadata | Release bytes/metadata only |
| Independent path retained? | Required (acceptance test) | Required (acceptance test) | Required (acceptance test) | Is the baseline |
| Status | Open owner decision | Open owner decision | Open owner decision | Retained baseline |

## Owner questions (open, not assumed)

1. Is private subscription a publisher feature, a registry feature or a desktop feature, and who owns the audience list?
2. What is the minimum grant scope vocabulary (read, install, update, play-adjacent) and who may issue and revoke grants?
3. Does Panel-assisted publishing make Panel a publisher, a registry or both, and under which key custody model?
4. Which identifier (if any) may be shown in the UI or logs for a token or invitation, and is it always redacted?
5. Does revocation of a grant block new installs only, or also require action on already-installed safe A?
6. Can a private or invited release be mirrored or obtained through the independent registry path, and on what terms?
7. What data classes (if any) beyond release bytes/metadata may cross the trust boundary for each option, and with what retention and deletion guarantees?
8. Does any option change the trust boundary enough to require an ADR rather than a Jira decision?
9. Who is the named owner for grant issuance, revocation and Panel publishing decisions?
10. What success and failure evidence is required before any of these moves from candidate to implementation?

## CDESK-53 dependency

CDESK-53 ("Obtain the versioned sync contract and independent test registry") is `To Do` and supplies no signed A/B contract, trust anchors or reference registry. Every option below is blocked on it for anything involving signatures, freshness, revocation, rollback, audience/scope grants or normative errors.

| Contract field (from CDESK-53 / plan comment `13191`) | Required by A | Required by B | Required by C | Status |
| --- | --- | --- | --- | --- |
| Versioning / contract version | Yes | Yes | Yes | Blocked (CDESK-53 To Do) |
| Canonicalisation rules | Yes | Yes | Yes | Blocked (CDESK-53 To Do) |
| Trust bootstrap and rotation | Yes | Yes | Yes | Blocked (CDESK-53 To Do) |
| Signature verification | Yes | Yes | Yes | Blocked (CDESK-53 To Do) |
| Freshness | Yes | Yes | Yes | Blocked (CDESK-53 To Do) |
| Revocation | Yes | Yes | Yes | Blocked (CDESK-53 To Do) |
| Rollback policy | Yes | Yes | Yes | Blocked (CDESK-53 To Do) |
| Audience / scope grants | Optional | Yes (core) | Optional | Blocked (CDESK-53 To Do) |
| Normative client error cases | Yes | Yes | Yes | Blocked (CDESK-53 To Do) |

Until CDESK-53 delivers, use labelled controlled local manifests only; they supply no published protocol identity.

## Retention and ownership (by reference)

Data classes are defined in `docs/retention.md` (`docs/retention.md:7-21`, `:32-41`). This record does not restate them. Crossing the trust boundary means a data class leaves the desktop trust boundary toward a service, registry or publisher.

| Option | Data classes that may cross the trust boundary | Classes that must not cross | Retention reference |
| --- | --- | --- | --- |
| A. Private subscriptions | Release bytes/metadata; audience identity (open question) | Instance player data; credentials/tokens; personal indexes | `docs/retention.md:14`, `:20`, `:30` |
| B. Invitations / grants | Release bytes/metadata; grant/audience identifiers | Instance player data; credentials; tokens/keys | `docs/retention.md:14`, `:20`, `:30` |
| C. Panel-assisted publishing | Release bytes/metadata; publishing metadata | Instance player data; credentials; personal indexes | `docs/retention.md:14`, `:17`, `:20` |
| Baseline | Release bytes/metadata only | All player data, credentials, indexes | `docs/retention.md:14`, `:20`, `:30` |

Shared immutable caches (`game-files-v1`) and replaceable metadata (`vanilla-metadata-v1`) remain conservatively retained; removal flows must not delete shared objects of ambiguous ownership (`docs/retention.md:17`, `:30`, `:59`).

## Acceptance cases (from plan comment `13191`)

| Case | Expected | Verification status |
| --- | --- | --- |
| Private subscription | independent registry path still available and documented | Pending (Not Run) |
| Invitation or grant | scope and audience explicit; fail closed when unmatched | Pending (Not Run) |
| Panel-published artifact | verified by the desktop under the same contract as any publisher | Pending (Not Run) |
| Revoked or withdrawn access | new install blocked; existing safe A remains | Pending (Not Run) |
| Token or invitation identifiers | never logged or rendered | Pending (Not Run) |
| Ambiguous ownership | recorded as an open owner question, not assumed | Recorded in this document |

Signed-registry replay for any case above is `Blocked (CDESK-53 To Do)`.

## Safety

- Private or invited access must not weaken signature verification, freshness, revocation or rollback safety.
- Panel publishing must not bypass desktop verification or mutate local player data without explicit user intent and transactional safety.
- Decisions that change the trust boundary require an ADR, not only a Jira decision.
- A green hosted or virtual CI run is build, test and lint evidence only; it is not gameplay or provider qualification (`docs/release-gates.md:42-43`).
- Release promotion is a separate owner decision from PR CI and merge (`docs/release-gates.md:1-3`, `:11`, `:15`).

## Anchors verified against origin/main

| Anchor | What it establishes |
| --- | --- |
| `docs/discovery/README.md:110-121` | Panel's registry proposal describes publisher/registry behaviour and suggests TUF as an option; Cloud's managed-hosting contracts concern server placement and allocation; no authoritative versioned Desktop client sync contract exists in the inspected inputs |
| `docs/adr/0001-desktop-boundaries.md:3-17` | Desktop owns the library and execution boundary; install, account, execution and storage decisions stay in services with named operations exposed to GPUI |
| `AGENTS.md:3` | GPUI is the sole active frontend |
| `docs/gpui-parity.md:21-22`, `:32-35` | Svelte/Tauri shell is a historical visual/reference artifact only; no second active frontend |
| `docs/storage.md:3-5` | Local fixture excludes registry, provider and account participation |
| `docs/storage.md:62-80` | Loopback supplier is app-owned and not selectable; no published protocol identity |
| `docs/server-bound-instances.md:5-7` | Binding is passive; an address certifies nothing about destination, pack or account |
| `docs/server-bound-instances.md:20` | Join path still needs approved account, protected runner, qualified game/loader and independent connection verification |
| `docs/release-gates.md:1-3`, `:11`, `:15`, `:40-44` | Release promotion is separate from PR CI/merge; hosted/virtual runs are not gameplay qualification; PR CI never publishes |
| `docs/handoff.md:90` | The sync owner supplies authority, signed fixtures and independent registry before interoperability can be tested |
| `docs/handoff.md:103` | Remaining gate: integrate the sync workstream's versioned contract and signed releases A and B from an independent registry |
| `docs/retention.md:7-21` | Data-class inventory |
| `docs/retention.md:32-41` | Explicit deletion modes and retention expectations |
| `docs/retention.md:30`, `:56-60` | Shared cache conservatism and safety boundaries for deletion/recovery |
| `docs/account.md:18-29` | Microsoft consumer account verification and entitlement boundaries |
| `docs/account.md:30-46` | Desktop account service boundaries, vault namespaces, sign-out scope |
| `docs/ab-update-qualification-matrix.md:9-13` | CDESK-53 is To Do and supplies no signed contract; signed-registry interop is not claimed |
| `docs/ab-update-qualification-matrix.md:82` | Retention rules reference (`docs/retention.md:30`, `:56-60`) |

## Verification status

- This change is documentation-only. It adds no Rust, Cargo, GPUI, Tauri, UI, account, storage or Jira workflow behavior changes.
- Every qualification and verification cell above is `Pending (Not Run)`; signed-registry cells are `Blocked (CDESK-53 To Do)`.
- No private subscription, invitation or Panel publishing flow is claimed to exist or be authorized by this record.
