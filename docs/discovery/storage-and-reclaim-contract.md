<!-- SPDX-License-Identifier: MPL-2.0 -->

# Storage reclaim and safety-boundary contract (CDESK-31)

Status: **contract draft and discovery record**, not an implementation or qualification report.
Reviewed 2 December 2026 against live Jira `CDESK-31` and the locked worktree base
`a0187f08f45a2173eb649ed628ec28f49d9e85ab` (`origin/main`). This docs-only slice changes no
Rust, no lockfile and no other document. It does not run Cargo, delete data, or claim that any
native or cross-filesystem case below has been observed.

`CDESK-31` is **To Do** at the time of review. Its description asks to "Create, rename, edit,
archive and remove profiles with clear data choices. Verify operations do not modify another
profile or remove shared content still in use." Two ticket comments supply the design basis:

- Comment `12947` (29 November 2026) proposes a reversible archive sidecar, a typed
  `Remove(PROFILE_ID, KeepOrDelete)`, tombstone-plus-journal deletion, refusal while a run or
  content lease is active, and exact-name confirmation for delete. It is explicitly a plan,
  not an approval or an implemented change.
- Comment `13362` (1 December 2026) is a read-only safety critique:
  profile-library locking and per-instance view/session reservations are separate domains,
  so checking for a run or lease under only the profile lock does not prevent a new run or
  lease before deletion; single-file atomic publication is not a multi-file transaction; and
  pathname checks alone do not prove safe deletion traversal. No code, status change or data
  deletion accompanied that critique.

This document turns those inputs into one reviewable contract for **CDESK-31 profile
removal, archive, Keep/Delete and related recovery boundaries**. It is distinct from
`CDESK-51` unreferenced cache-object reclaim in [storage-repair.md](../storage-repair.md):
CDESK-51 covers report-first reachability and opt-in reclaim of unreferenced app-owned cache
objects, while this contract covers only the selected instance/profile lifecycle actions and
their same-instance recovery fences. It is also separate from selective-clone work in
`CDESK-32`; cloning/copying selected data classes is not defined here. Where the contract
cannot yet be met, it says so and marks qualification `Pending (Not Run)`.

## Evidence classes

| Class | Meaning | Claim allowed in this document |
| --- | --- | --- |
| `ticket` | Live Jira description and comments on `CDESK-31` | Product intent, proposed design and stated safety objections only |
| `source` | Current files in the locked checkout | Shape of existing metadata, locks and leases; absence of a remove/archive primitive |
| `contract-draft` | Required behavior defined here | Expected outcome and record shape; no implementation result |
| `unit-tempdir` | Documented crate tests over disposable roots | Suite exists and is described by its doc; **not run in this docs slice** |
| `native-pending` | Native OS or cross-filesystem qualification | Never claimed; every cell stays `Pending (Not Run)` |

## Current behavior and data boundaries

The current checkout has no archive or remove operation. `carbon_profiles::ProfileAction`
exposes Create, Edit and Clone only; `Library::change` appends or edits a profile. The docs
state that the crate does not back up data or delete profiles
([profiles](../profiles.md)). Instance layout and shared object ownership are described in
[retention](../retention.md) and [session reservation](../session-reservation.md).

| Data class | Representative location | Owner and retention expectation |
| --- | --- | --- |
| Personal indexes and sidecars | `personal/profiles.json`, `personal/java.json`, `personal/profiles.lock`, `personal/library-mode.json`, `personal/folders.json` | App-owned metadata under one writer lock. Preserve malformed bytes; fail closed. |
| Instance player data | `instances-v1/<profile-id>/game/` | Player-authored saves, settings, screenshots, configs. Never deleted without explicit confirmed deletion of that instance. |
| Instance app-owned content | `instances-v1/<profile-id>/content/` | Replaceable prepared content. Retain on Keep; scoped deletion only on confirmed Delete. |
| Content lease | `instances-v1/<profile-id>/view.lock` | Cooperative lease for content readers. A stop condition, not data to delete through. |
| Session/run reservation | `pending-run-v2`, named job object | Separate run-domain fence with its own UUID and session scope. Not controlled by the profile lock. |
| Shared game objects | `game-files-v1/objects/`, `active/`, `generations/` | Immutable objects that may be referenced by several instances. Always retained by a single-instance removal. |
| Imported source and metadata cache | Imported source archive, `vanilla-metadata-v1/` | User-selected source or replaceable app cache. Never deleted by instance removal. |
| Folder membership | `personal/folders.json` | May reference a removed instance. Left unresolved; never silently pruned by removal. |

## 1. Safe storage reclaim

In this CDESK-31 contract, reclaim means narrow, owning **recovery of interrupted
profile-removal artifacts** (tombstones, journals and staged scratch) for the selected
instance. It is not the CDESK-51 unreferenced cache-object reclaim/report flow described in
[storage-repair.md](../storage-repair.md), not a general cleanup service, and not a cache GC.

- **Scope is generated names only.** A reclaim walk may touch only app-owned roots and exact
  generated name shapes: interrupted stage directories with the expected prefix, same-directory
  `.tmp` scratch, a removal journal entry, and a tombstone of the form
  `instances-v1/.removing-<PROFILE_ID>-<NONCE>`. Unknown entries, user-created files, real
  library data, credentials and OS keyring state are never reclaimed.
- **Owning path only.** Readers ignore interrupted scratch. Only the recovery path that owns a
  journal entry may advance or clear it. A second process must never infer ownership from a
  name alone.
- **Tombstone and journal, not in-place deletion.** Delete moves the instance directory to a
  same-volume tombstone, publishes the index without the profile, then removes the tombstone.
  Every step is journaled before the filesystem mutation it describes.
- **Restart reconciliation.** On reopen: if the profile is still indexed, restore the
  tombstone; if it is absent, finish deleting. A crash at the tombstone, journal, index or
  cleanup phase must yield either a complete instance or complete absence of it — never a
  half index, a half-deleted sibling, or a changed canary outside the selected instance.
- **Failure keeps the fence.** If deletion fails, keep the tombstone and report files as
  retained for later cleanup. Never delete another instance, a shared object, a folder file or
  a user-selected source to recover from the failure.
- **Conservative default.** The least destructive choice is the default. Reclaim never turns a
  Keep request into a Delete request, and never reports a retained file as deleted.

## 2. Refusal when leased

The trust domains are separate and must stay separate:

1. `personal/profiles.lock` serializes personal index writers.
2. `instances-v1/<id>/view.lock` is the per-instance content lease held for content readers and
   publication.
3. Session reservations (`pending-run-v2` plus a named job in its recorded Windows session)
   fence a live or recently lost run.

Checking for a run or lease while holding only the profile lock is **not** a sufficient
guard: a new run or lease can be acquired after that check and before the deletion completes.
This is an unresolved CDESK-31 dependency: a reviewed cross-domain reservation and
lock-lifetime protocol, and the corresponding lifecycle convention for when removal may
observe, reserve and release those domains, are required before removal can be implemented.
Until that dependency is resolved and reviewed, removal/archive behavior remains unimplemented
and `Pending (Not Run)`. The contract for that protocol is:

- **Refuse on activity.** Refuse removal while a session/run reservation for the instance is
  live or unconfirmed, or while a content lease is held. A different instance holding its own
  lease or run does not block this instance and must not be touched.
- **Fail closed.** If activity cannot be observed — unreadable reservation, mismatched session,
  denied job open, unreadable lease state — treat the instance as leased and refuse. An
  unconfirmed owner is not a free owner.
- **No coercion.** Do not signal, force, break or clear a lease or run on behalf of removal.
  Do not kill a process by a number read from storage. Clearing a reservation follows the
  existing owner-verified recovery path only.
- **Hold the reservation across the whole mutation.** The cross-domain reservation is acquired
  before the tombstone move and held through index publication and tombstone cleanup. Releasing
  it early reintroduces the race identified in comment `13362`.
- **Multi-file transaction.** A single-file atomic index write does not make tombstone, journal
  and index one transaction. The journal plus restart reconciliation in section 1 is the
  transaction boundary; a partial sequence is an error state, never a success.

## 3. Symlink, junction and ancestor-file safety

- **No-follow inspection.** Path checks use `symlink_metadata`/ordinary-file checks and refuse
  symlinks, Windows junctions and other reparse points, and special files at every component,
  including existing ancestors. A hard-linked file is refused where link count is part of the
  ownership check.
- **Ancestor file is a refusal, not a missing directory.** If a component that must be a
  directory is a regular file, the operation fails closed. It does not traverse through it,
  replace it, or treat it as an empty directory.
- **Generated names only.** Every path comes from app-owned code: the library root, a version-4
  profile UUID and a generated nonce. No path, glob, `..` component, drive-relative form,
  user-supplied name, URL or command string crosses the GPUI boundary into removal. Names are
  checked for the exact expected shape before any filesystem operation.
- **Same-volume rename.** Tombstone moves and publication use same-volume renames inside the
  app-owned root. A cross-volume copy followed by delete is not part of this contract.
- **Deletion walk.** The tombstone cleanup repeats the no-follow checks at each component.
  It does not follow a link discovered after the move, and it deletes only nodes verified to be
  inside the exact tombstone it owns.
- **Residual TOCTOU limit.** An external writer that replaces a directory between inspection
  and open is outside the cooperative-root model. Native qualification must use hostile
  fixtures — junction, symlink, ancestor-file and replacement-during-walk cases — to establish
  what the OS actually enforces. Until that evidence exists, do not claim protection against
  an untrusted same-user process.
- **Redaction.** UI, reports and logs name data classes and the selected instance ID or
  display name. They expose no absolute personal paths, credentials, tokens, account data or
  another profile's contents.

## 4. Destructive-delete confirmation contract

- **Typed operation with a safe default.** Removal is `Remove(PROFILE_ID, KeepOrDelete)`.
  `Keep` is the default. There is no silent or ambiguous "remove everything" shortcut and no
  force-unlock variant.
- **Exact-name confirmation only for Delete.** The dialog offers **Keep files** and **Delete
  instance data**. Only Delete requires the user to type the exact instance name. Archive and
  unarchive are reversible metadata actions and do not use that destructive confirmation.
- **Common prefix.** Both modes remove the profile record and its `java.json` entry under the
  existing writer lock. An unreadable or malformed index stops the operation; no data is
  deleted and no fresh index is created beside existing data.
- **Keep mode.** Leave `instances-v1/<PROFILE_ID>` and every shared `game-files-v1` object
  byte-identical. Return a path-free "files retained" result. Do not rewrite `folders.json` or
  silently prune an unresolved reference (CDESK-110).
- **Delete mode.** Follow the tombstone, journal and reconciliation protocol in section 1.
  Delete only the selected instance subtree. Never delete a shared immutable cache object, an
  imported source archive, a sibling instance, a folder sidecar or credentials.
- **Archive is metadata.** A reversible archive state lives in `personal/archived.json`
  (format 1, revision UUID), not as a new field in `profiles.json`, so an older build still
  reads the existing wire contract. A malformed or unknown sidecar is preserved and reported,
  never silently replaced. Archived rows are omitted from the default library and can be
  restored with the same ID and position.
- **UI boundary.** Archive/Restore and "Remove instance..." use existing command-row and dialog
  patterns. Keyboard-only operation, focus return and explicit destructive confirmation are
  required; archived rows are not selectable by default. No visual restyle or change to the
  CDESK-60/96 layout decisions belongs to this contract.
- **No cross-profile effect.** After either mode, every other profile's index entry,
  `game/saves` canary, Java choice and instance bytes are unchanged. Verification must prove
  this with two synthetic profiles, not with a real player library.

## Qualification boundary

The following table separates **documented unit/tempdir suites** from **native OS and
cross-filesystem qualification**. The unit/tempdir column names suites that exist in the
checkout's docs; none was run for this docs-only slice. Every native and cross-filesystem cell
is `Pending (Not Run)`. A WSL result is filesystem evidence only: it is not native Linux
desktop, native gameplay, or a cross-filesystem observation.

| ID | Case | Evidence class | Unit / tempdir suite documented here | Native Windows NTFS | Native Linux desktop | Cross-filesystem / WSL |
| --- | --- | --- | --- | --- | --- | --- |
| R1 | Tombstone move, journal, index publish and cleanup crash phases leave complete A or complete absence | `contract-draft` | No suite yet for removal journal; reconciled against `[storage](../storage.md)` transaction pattern (not run here) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| R2 | Keep mode leaves instance bytes, shared objects and folders sidecar unchanged | `contract-draft` | `[profiles](../profiles.md)` disposable-library and clone-independence suite covers metadata only (not run here) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| R3 | Delete mode removes only the selected subtree | `contract-draft` | No removal suite; two-profile canary fixture is a documented acceptance plan | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| R4 | Active content lease refuses removal | `contract-draft` | `[session reservation](../session-reservation.md)` two-process lease suite covers a separate domain (not run here) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| R5 | Active or unobservable run refuses removal; no signal, force or break | `contract-draft` | Named-job and recovery tests in `[session reservation](../session-reservation.md)` (not run here) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| R6 | New lease acquired after a profile-lock-only check cannot race the deletion | `contract-draft` | No suite; needs the reviewed cross-domain reservation protocol | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| R7 | Symlink, junction, reparse point and special-file refusal along path and ancestors | `source` + `contract-draft` | Unix linked-directory refusal is documented in `[profiles](../profiles.md)` and `[storage](../storage.md)` (not run here) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| R8 | Ancestor file where a directory is expected fails closed | `contract-draft` | No dedicated suite | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| R9 | Exact-name confirmation and keyboard/focus behavior for destructive delete | `contract-draft` | No suite; GPUI dialog checks pending | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| R10 | Malformed archive sidecar and missing index preserve bytes and fail closed | `contract-draft` | Corrupt/missing metadata suite in `[profiles](../profiles.md)` (not run here) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| R11 | Shared `game-files-v1` object and imported source survive a single-instance delete | `contract-draft` | Fixture-store shared-digest cases in `[storage](../storage.md)` (not run here) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| R12 | Host power loss, remote/network mounts and case-sensitivity differences | `contract-draft` | No suite | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |

Before any removal/archive behavior is called supported, the owning lane must supply the
cross-domain reservation review, backend journal tests with no UI, GPUI keyboard/focus checks,
six-target Desktop CI and independent review. The aggregate check remains **Desktop CI Gate**.
Native Windows and Linux observations must be recorded separately; macOS and ARM64 qualification
are outside this ticket. Commands are recorded in the linked runbooks and were **not** executed
for this docs-only slice.

## References

- Live Jira: `CDESK-31` — "Complete the independent instance lifecycle" (To Do), comments
  `12947` and `13362`.
- [Personal vanilla profiles](../profiles.md)
- [Data retention contract](../retention.md)
- [Protected sample run reservation](../session-reservation.md)
- [Local fixture storage](../storage.md)
- [Managed JDK and runtime contract](../runtime.md) (staged install, private-root checks and
  stale-stage cleanup conventions)
- [Installation repair and unreferenced content reclamation](../storage-repair.md) — `CDESK-51`
  report-only unreferenced cache-object reclaim contract; distinct from CDESK-31 profile
  removal/archive/Keep/Delete lifecycle actions.
- `CDESK-32` selective clone — separate lifecycle concern; no selective-clone behavior or data
  class copy semantics are specified here.
- [Launcher discovery handoff](README.md)
