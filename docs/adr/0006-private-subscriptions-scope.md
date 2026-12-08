# 0006 · Keep the independent registry while scoping private subscriptions and Panel publishing

Proposed scope decision for CDESK-58, 7 December 2026, against `origin/main` `7084b01`. The owner decision is not yet signed. This record frames the options and states the exact decision required before any subscription, invitation or publishing work begins.

Carbon Desktop has no private library, invitation, subscription or publishing surface. `docs/discovery/README.md:59` records Carbon-managed releases as not shipped and C1/C2 interoperability as blocked on the sync contract; `:99` keeps managed releases opt-in and separate from personal libraries. `docs/destinations.md:77` records invitations and friend or party flows as out of scope. The local managed fixture carries no publisher or registry trust (`docs/adr/0001-desktop-boundaries.md:9`), and there is no registry crate or release-signature verifier in `crates/`. The independent registry remains the only stated direction, and the CDESK-53 contract handoff has not arrived (`docs/discovery/README.md:139-148`).

## Decision

Keep the independent local registry as the default in every case. Do not implement private Panel libraries or Panel-assisted publishing until the owner signs one of the options below and the CDESK-53 sync contract defines verification, freshness, revocation and rollback. Until then, documentation and UI keep stating that private libraries, invitations and cloud sync are not implemented, and no subscription, invitation or publishing code lands.

## Options

### A — independent local registry (default)

A publisher or operator runs their own feed. Carbon verifies signed releases and applies them to managed scope exactly as it would for any other publisher; it holds no account relationship, issues no invitations and has no Panel dependency. This option adds no new trust surface and is supportable once the CDESK-53 contract supplies anchors, revocation and the reference feed. It remains the baseline even if B or C is selected.

### B — private Panel libraries (optional)

A player opts in per account to a private Carbon Panel library. The release bytes still arrive as signed metadata verified by the desktop; Panel only decides who may see or fetch them. B therefore requires, beyond the A path: an invitation and grant model with explicit scope and audience, access revocation that blocks new installs without destroying a healthy local generation, a data-residency statement for account and library metadata, export and deletion of private library records, an abuse-reporting and support path, and an explicit statement that registry identity never grants game entitlement. A revoked or unmatched grant fails closed and never weakens signature, freshness or rollback checks. B is an additional audience, not a replacement for A.

### C — Panel-assisted publishing

A maintainer uploads signed releases to Carbon Panel. The desktop verifies them through the same contract and verifier as any independent publisher; Panel's role is publication convenience, not a trust root. C requires provider paperwork and an explicit publication-approval step naming who may publish, which keys they hold and how a release is withdrawn. Panel-published artifacts do not bypass desktop verification, do not mutate local player data without explicit user intent, and do not make an independent registry path second class. Whether Panel acts as publisher, registry or both, and who holds the signing keys, is part of the owner decision.

## Independent-registry clause

Independent registry operation remains supported in all options and is the acceptance test for B and C. A desktop must be able to obtain, verify, install, update and roll back releases from an independent registry without a Panel account, an invitation or a private subscription, using the same signed-release path. Any option that makes that path impossible, undocumented or materially worse is rejected rather than deferred. Privacy of a stream never substitutes for publisher signatures, and Panel never becomes an authority over another publisher's releases.

No option changes the existing boundaries. Registry verification never grants Minecraft entitlement; the account service remains the only play authority. Signed metadata stays untrusted input with bounded parsing and typed refusal. Personal saves, settings, backups and unrelated instances are never rewritten by a subscription, invite or publication. Tokens and invitation identifiers never appear in logs, support bundles or rendered UI. GPUI remains the only frontend and renders named operations only.

## Owner decision required before implementation

The owner must record the following, and implementation stays blocked until it is recorded:

| Field | Required entry | Status |
| --- | --- | --- |
| Selected option | A, B or C; B and C may be selected as optional additions to A, never as replacements | Pending |
| Decision date and signer | The named owner and the date the choice is signed | Pending |
| Named operators | Who runs the independent feed; who issues and revokes invitations; who approves Panel publications and holds signing keys | Pending |
| Access requirements | Account, invitation, audience and scope rules for B; publisher and key-custody rules for C | Pending |
| Data residency and retention | Which data classes cross the trust boundary and their retention and deletion, by reference to `docs/retention.md:7-21` and `:32-41` | Pending |
| Support and abuse path | Where a player reports a private library or publisher problem, and who responds | Pending |
| Revocation semantics | Whether revoking a grant blocks new installs only or also acts on an installed safe generation | Pending |
| Follow-up tickets | Created for the selected option, or the unselected options explicitly rejected | Pending |

The clause above is not delegable: the owner must also confirm that the independent registry path stays supported. Until the table is complete, the current "not implemented" statements remain accurate and no subscription, invitation or publishing code is written.

## Consequences and verification

This change is documentation only. It adds no Rust, Cargo, GPUI, account, registry or storage behaviour and claims no provider authorization, signed registry or native qualification. The decision is done when the owner signs the table and the follow-up tickets exist or the remaining options are explicitly rejected; a green hosted CI run is build evidence only and not gameplay or provider qualification (`docs/release-gates.md:42-43`). The sync contract and its signed A/B fixtures remain with the CDESK-53 owner. See [discovery scope](../discovery/README.md), [data retention](../retention.md), [release gates](../release-gates.md) and [desktop boundaries](0001-desktop-boundaries.md).
