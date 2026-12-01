# Registry config conflicts, grants, withdrawal and rotation (CDESK-56)

**Slice 1 docs-only part: state taxonomy.** This document is the documentation slice of the plan in CDESK-56 comment `13189` ("Doc — state taxonomy (parallel now)"). It enumerates conflict, grant, denial, withdrawal and rotation states with proposed user-facing diagnostics, recovery actions and a mapping to CDESK-53 fixture cases. It is a **local, fixture-only, contract-draft** document.

## Status and scope

| Item | Value |
| --- | --- |
| Classification | **Local / fixture / contract-draft.** Documentation only. No Rust, Cargo, UI, dependency, installer or registry change. |
| Source of truth | CDESK-56 plan comment `13189`, ordered slice 1 (docs-only part). |
| Hard gate | **The CDESK-53 signed contract is NOT available in this checkout.** No signed-registry interop is claimed, tested or implied anywhere in this document. |
| Execution | No qualification was run for this slice. It is docs-only; no `cargo` command was run. Every unrun qualification cell below reads `Pending (Not Run)`. |
| Anchors | All `file:line` anchors below were read from `origin/main` at `08a24de5cf7fa79ec79a01cfc9133b575edfdacd` and match the cited content. They are source reads, not execution evidence. |

### Boundary: what this document is not

- It is **not** production key rotation, trust bootstrap or publisher withdrawal enforcement. Those are non-goals until the authoritative contract arrives (CDESK-56 comment `13189`, "Non-goals and the CDESK-53 gate").
- It is **not** a grant or entitlement authority decision. The app does not decide who is entitled to a release.
- It does **not** expand Panel authority into desktop trust decisions.
- It is **not** a release or promotion record. `docs/release-gates.md:3` states that the gate document "describes the gate; it does not enact publication"; `docs/release-gates.md:11` keeps release promotion as a separate owner approval.
- It invents **no second retention policy**. The allowed exit and personal copy are mapped to the existing contract in `docs/retention.md` only (see §5).
- `docs/handoff.md:103` records that integration with signed releases A and B from an independent registry is outstanding and that "the recorded local fixture supplies no signature or protocol acceptance." This document does not change that status.

## 1. Verified anchors on `origin/main`

Checked with `git show origin/main:<path>` at `08a24de5cf7fa79ec79a01cfc9133b575edfdacd`.

| Anchor | What it supports |
| --- | --- |
| `docs/discovery/README.md:110-121` | C1/C2 managed contract: no authoritative versioned client sync contract or independent producer fixtures were available. Required handoff includes trust bootstrap and rotation, signature verification, freshness, revocation, rollback policy, normative client errors, and expired, bad-hash, stale, revoked, wrong-scope, rotation and intentional-withdrawal cases. Local manifests are labelled, not published protocol identity (`:121`). |
| `docs/discovery/README.md:116-118` | Specific requested inputs: contract version/schema/protocol profile, canonicalisation, trust bootstrap and rotation, scopes, signed A/B variants, grants, conflict expectations and fixture registry reference. **Requested, not supplied.** |
| `crates/store/src/lib.rs:424-575` | Local fixture activation/rollback state machine: phase/generation guards (`:446-473`), content-lease refusal (`:475-478`), health gate (`:479-487`), save-compatibility refusal (`:488-491`), pre-B backup (`:492-494`), and player-data edits (`:548-569`). |
| `crates/store/src/lib.rs:263-304` | Object validity checks (SHA-256 and length, `:263-286`) and reader/lease refusal protecting objects in use (`:288-303`). |
| `crates/profiles/src/storage.rs:192-205` | Journal validation for a staged pack import before its contents are trusted. |
| `crates/profiles/src/storage.rs:263-321` | Interrupted import recovery: ambiguous or unsafe state is preserved; only the recorded safe stage is discarded; recovery is fail-closed. |
| `crates/pack/src/lib.rs:361-395` | Reviewed hash must still match the selected file before import (`:373-375`); otherwise the import is refused. |
| `crates/pack/src/lib.rs:547-567` | Fixture test: changed archives or personal paths never publish an instance. |
| `docs/server-bound-instances.md:11` | Conflicting binding changes are detected under the profile lock and preserve identity, saves, settings and pins. |
| `docs/retention.md:22-31` | Default preservation guarantees across upgrade, uninstall and reinstall, plus malformed-data and shared-cache conservatism. |
| `docs/retention.md:32-45` | Explicit deletion modes and their status; `:42` states that no production removal/archive/export UI or full-removal flow exists today. |
| `docs/retention.md:3` | Retention is a contract for implementation and review; where behavior is not implemented or natively verified it states that boundary rather than claiming it. |

## 2. How to read the state tables

- **Trigger** and **diagnostic** and **recovery action** columns are **proposed contract-draft copy**, not shipped UI strings. No UI was changed in this slice.
- **Local precedent** bullets cite source already on `origin/main`. They describe existing local/fixture guards only; they are not evidence that registry behavior works.
- **CDESK-53 fixture case** bullets name the case the signed contract must supply. The contract is not available, so no case is staged, executed or accepted.
- **Qualification** cells record execution status only. An unrun cell is always `Pending (Not Run)`.

Safety rules inherited from comment `13189` apply to every state below:

1. Conflicts fail closed; no partial activation or publish on incompatible config or grant.
2. Grants and scope mismatches are authorization failures, not silent fallbacks.
3. Grant, invitation and rotation material is sensitive: no logging or UI leakage.
4. All refusal paths preserve saves, settings and profile identity.

## 3. State taxonomy

### 3.1 Config conflict and staleness

| State (contract-draft) | Local/fixture trigger | Proposed user-facing diagnostic | Proposed recovery action | Qualification |
| --- | --- | --- | --- | --- |
| Concurrent config update | A second writer changes the record between open and save. | "This instance's settings changed in another window. Review both values before saving." | Refuse the write; show both values; apply only an explicit choice. No mutation before the choice. | Pending (Not Run) |
| Outdated config base | The saved change is based on an older observed record. | "Your change is based on an older version. Reload and reapply it." | Refuse the write; preserve the current record and the attempted change; require an explicit reload/reapply. | Pending (Not Run) |
| Seeded vs player-owned change | A seeded fixture value and a player edit differ for the same field. | "Seeded value and your value both exist. Choose which to keep." | Show both with ownership visible; never silently overwrite player data. | Pending (Not Run) |
| Incompatible config | Config fields fail validation before any mutation. | "This configuration is not compatible with this instance. Nothing was changed." | Fail closed; preserve bytes; require a known-good config or explicit repair. | Pending (Not Run) |

- **Local precedent:** `docs/server-bound-instances.md:11` (conflict detected under the profile lock, identity/saves/settings preserved); `crates/store/src/lib.rs:548-569` (player-owned sample setting/save edits are distinct from seeded objects); `crates/store/src/lib.rs:488-491` (incompatible save refused).
- **Vocabulary:** `stale` is reserved in this series for metadata freshness as defined by the sibling CDESK-54 registry contract draft (PR #114), which also reserves the `STALE` diagnostic. This table therefore says "outdated config base" for a base-revision conflict and never uses `stale` for it. The CDESK-54 draft is not on `main` yet, so this document cites the draft rather than a repository path.
- **CDESK-53 fixture case (requested, not supplied):** conflicting changes and compatible personal overrides, per `docs/discovery/README.md:119`. No signed fixture defines which variant wins.

### 3.2 Grant, scope, audience and expiry

| State (contract-draft) | Local/fixture trigger | Proposed user-facing diagnostic | Proposed recovery action | Qualification |
| --- | --- | --- | --- | --- |
| Grant missing | No grant is present for the selected release on this instance. | "No grant is available for this release on this instance." | Block selection and install. No anonymous or implicit fallback. | Pending (Not Run) |
| Wrong scope | Grant does not cover the requested scope. | "This grant does not cover the requested scope." | Authorization failure; block selection and install; do not downgrade the request. | Pending (Not Run) |
| Wrong audience | Grant is for a different audience or platform. | "This grant is for a different audience or platform." | Authorization failure; block selection and install. | Pending (Not Run) |
| Expired grant | Grant validity window has elapsed. | "This grant has expired." | Block selection and install; require a valid grant through the authorized channel. | Pending (Not Run) |

- **Local precedent:** none. `docs/discovery/README.md:112,121` records that authoritative grants and a producer contract were unavailable and that a local manifest experiment supplies no published protocol identity. `docs/discovery/README.md:116` lists publisher/registry/auth scopes as a requested input, not an implemented one. The local fixture has no grant authority.
- **CDESK-53 fixture case (requested, not supplied):** grants and conflict expectations, audience/platform variants and expired variants, per `docs/discovery/README.md:116-118`. Grant/invitation material must stay out of logs and UI leakage per the ticket's safety rules.

### 3.3 Denial and revocation

| State (contract-draft) | Local/fixture trigger | Proposed user-facing diagnostic | Proposed recovery action | Qualification |
| --- | --- | --- | --- | --- |
| Bad hash / changed file | Reviewed identity no longer matches the selected file. | "The selected release changed after review. Choose the file again." | Refuse the import; nothing published. | Pending (Not Run) |
| Bad signature | Signature verification fails against the trusted root. | "This release could not be verified." | Refuse selection and activation; no fallback to unverified content. | Pending (Not Run) |
| Revoked release or key | Release or signing key appears on a revocation record. | "This release has been revoked." | Block new activation; installed A unaffected; staged B discarded or quarantined per policy. | Pending (Not Run) |
| Unsupported / wrong-scope variant | Variant is not supported on this platform or scope. | "This variant is not supported here." | Block selection and install; do not substitute another variant. | Pending (Not Run) |

- **Local precedent:** none for revocation or withdrawal enforcement. `crates/pack/src/lib.rs:361-395` (reviewed hash must match) and `crates/pack/src/lib.rs:547-567` (changed archives or personal paths never publish) show only the refusal shape, and `crates/store/src/lib.rs:462-507` shows that an activation guard can refuse while A stays usable. No code reads, stores or checks a revocation or withdrawal record.
- **CDESK-53 fixture case (requested, not supplied):** bad-hash, bad-signature, stale, revoked and wrong-scope/unsupported variants, per `docs/discovery/README.md:117`. No signed revocation record exists in this checkout, so revocation behavior is contract-draft only.

### 3.4 Withdrawal

| State (contract-draft) | Local/fixture trigger | Proposed user-facing diagnostic | Proposed recovery action | Qualification |
| --- | --- | --- | --- | --- |
| Intentional publisher withdrawal | Registry marks a release intentionally withdrawn. | "This release was withdrawn by its publisher." | Block new activation; installed A unaffected; staged B discarded or quarantined per policy. | Pending (Not Run) |
| Interrupted withdrawal write | Journal or receipt is incomplete after an interruption. | "A withdrawal update was interrupted. Reload to continue." | Restore the previous safe state; preserve ambiguous state; discard only a recorded safe stage. | Pending (Not Run) |
| Withdrawal with active reader | A lease is still held on content being withdrawn. | "Close this instance's content reader and retry." | Fail closed; do not delete or replace in-use content. | Pending (Not Run) |

- **Local precedent:** none for withdrawal enforcement. `crates/profiles/src/storage.rs:263-321` (interrupted recovery preserves ambiguous state, discards only the recorded safe stage) and `crates/store/src/lib.rs:288-303`, `:475-478` (reader/lease refusal) supply only the recovery and in-use refusal shapes; `crates/store/src/lib.rs:462-507` shows rollback selection can stay on A. None of them implements a withdrawal record.
- **CDESK-53 fixture case (requested, not supplied):** intentional-withdrawal case and the periodic freshness/revocation record, per `docs/discovery/README.md:117`. Enforcement is blocked on the signed contract.

### 3.5 Key rotation

| State (contract-draft) | Local/fixture trigger | Proposed user-facing diagnostic | Proposed recovery action | Qualification |
| --- | --- | --- | --- | --- |
| Rotation inside allowed window | New signing key is within the fixture-defined overlap. | "This release uses a rotated signing key within the allowed window." | Accept only inside the defined overlap; record the generation transition. | Pending (Not Run) |
| Rotation outside window / stale freshness | New key is outside the overlap or the record is stale. | "The key transition is outside the allowed window or the record is stale." | Refuse activation; keep the currently installed generation intact. | Pending (Not Run) |
| Unknown or retired key | Signing key is not recognised or has been retired. | "The signing key is not recognised or has been retired." | Refuse; no silent trust-on-first-use. | Pending (Not Run) |
| Interrupted rotation write | Rotation journal is incomplete after an interruption. | "A key rotation update was interrupted. Reload to continue." | Restore the previous safe state; validate the journal before trusting it; preserve ambiguous state. | Pending (Not Run) |

- **Local precedent:** none for key trust or overlap. `crates/profiles/src/storage.rs:192-205` (journal validation before trust) and `:263-321` (fail-closed interrupted recovery) are pattern-only: they validate a staged pack-import journal, not a key-trust overlap. `crates/store/src/lib.rs:462-507` is a guarded generation transition, not a signing-key rotation.
- **CDESK-53 fixture case (requested, not supplied):** trust bootstrap and rotation, key-rotation variants and compatibility rules, per `docs/discovery/README.md:116-118`. The overlap window is fixture-defined; no signed key material or rotation schedule is present here.

## 4. Acceptance matrix (from CDESK-56 comment `13189`)

All qualification cells are `Pending (Not Run)` because no registry qualification was executed and the signed CDESK-53 contract is unavailable.

| Case | Expected (plan comment `13189`) | Local precedent (source read only) | CDESK-53 fixture case (contract-draft) | Qualification |
| --- | --- | --- | --- | --- |
| Concurrent or outdated config base | Refused; no mutation; active generation intact. | `docs/server-bound-instances.md:11`; `crates/store/src/lib.rs:424-575` | Conflicting change and metadata-freshness variants | Pending (Not Run) |
| Seeded vs player-owned change | Both shown distinctly, with ownership visible. | `crates/store/src/lib.rs:548-569` | Compatible personal overrides | Pending (Not Run) |
| Grant missing, wrong scope, wrong audience or expired | Selection and install blocked with a diagnostic. | None available (`docs/discovery/README.md:112,121`) | Missing / wrong-scope / wrong-audience / expired grants | Pending (Not Run) |
| Revoked or withdrawn release | New activation blocked; installed A unaffected; staged B discarded or quarantined per policy. | None available. No revocation or withdrawal record exists in this checkout; the activation guards and the reviewed-hash check are not revocation checks. The sibling CDESK-54 draft (PR #114) also records `revoked`/`withdrawn` as "Not exercisable locally; state reserved only". | Revoked and intentional-withdrawal variants | Pending (Not Run) |
| Key rotation in the allowed window | Accepted only in the fixture-defined overlap. | None available. Pack-import journal validation is not a key-trust overlap check. | Key-rotation variant inside overlap | Pending (Not Run) |
| Unknown or retired key | Refused. | None available. The reviewed-hash equality check is not a key-trust decision. | Unknown/retired key variant | Pending (Not Run) |
| Interrupted rotation or withdrawal write | Recovery restores the previous safe state. | None available. `crates/profiles/src/storage.rs:263-321` is a pattern-only interrupted-import recovery shape; no rotation or withdrawal record is implemented. | Interrupted rotation/withdrawal case | Pending (Not Run) |
| All refusal paths | Saves, settings and profile identity preserved. | `docs/retention.md:22-31`; `crates/store/src/lib.rs:424-575` | All denial and refusal cases | Pending (Not Run) |

## 5. Allowed exit and personal copy (cross-reference only)

The ticket treats the allowed exit or personal copy as a user-visible escape hatch in scope, not a footnote. This section maps it to the existing retention contract; it defines no new policy and implements no UI.

| Exit path (contract-draft) | Retention anchor | What is promised | Qualification |
| --- | --- | --- | --- |
| Keep files / remove instance registration | `docs/retention.md:38` | Player data retained on disk; shared caches retained; instance-local replaceable content only cleaned when ownership is unambiguous. Mode is **Planned**. | Pending (Not Run) |
| Delete selected instance data | `docs/retention.md:39` | Explicit confirmation; selected instance only; shared objects retained; other instances unaffected. Mode is **Planned**. | Pending (Not Run) |
| Preserve on upgrade, uninstall and reinstall | `docs/retention.md:26-30` | Personal indexes, sidecars, instance player data and shared caches preserved by default; malformed data preserved with an actionable error. | Pending (Not Run) |
| No production removal UI today | `docs/retention.md:42` | Users can inspect/open folders; deletion is not an app-managed lifecycle operation in this contract slice. | Pending (Not Run) |

The current implemented status in `docs/retention.md:42` is carried forward unchanged. No exit/personal-copy behavior is claimed to exist, and no second retention contract is created here.

## 6. Verification record for this slice

- Anchors: each `file:line` in §1, §3 and §4 was re-read at `origin/main` `08a24de5cf7fa79ec79a01cfc9133b575edfdacd` after rebasing this branch onto it, and matches the cited content. The store anchors moved by seven lines (insertion at `crates/store/src/lib.rs:18-24`) and the discovery anchors by three (`docs/discovery/README.md:11-13`); both shifts are already applied above.
- Review corrections applied in this revision: revocation, withdrawal and key-rotation precedent cells now read "None available" instead of citing unrelated guards; the config base-revision state is named "outdated config base" so `stale` keeps its metadata-freshness meaning across the series.
- Files changed: this document only. No Rust, Cargo, UI, dependency, installer or other documentation file was touched.
- Commands: none that execute product code. No `cargo`, no native app run, no provider or hardware qualification.
- CDESK-53 status: signed contract unavailable. No signed-registry interop, rotation enforcement, revocation enforcement or withdrawal enforcement is claimed.
- Every unrun qualification cell in this document reads `Pending (Not Run)`.
