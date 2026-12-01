# Selective personal-data instance clone contract

This document defines the contract for cloning a personal vanilla instance with an
explicit personal-data choice. It is a documentation and contract slice only. No
`clone_with_data` API, clone dialog, clone journal format, or clone test evidence
exists in this change, and no behavior described below is shipped or enabled
today. Where the contract depends on work that has not landed, it says so.

The contract is grounded in `origin/main` `03bef540`, the base of the
`codex/cdesk32-clone-docs` branch. The CDESK-32 implementation plan quotes line
numbers against an earlier `e281acb5` anchor; those numbers have drifted, so the
anchors below were re-verified with `git show 03bef540:<path>` and are the ones
this document uses.

## Status and sequencing

| Item | Status at `03bef540` |
| --- | --- |
| Basic wire clone `ProfileAction::Clone { id, name }` | Shipped: creates an independent profile identity and name. |
| Selective-data native API `clone_with_data` | Planned, unshipped. No function exists in `crates/profiles/src/lib.rs`. |
| Clone selection/plan/receipt types | Planned, unshipped. No `clone.rs` module exists. |
| Staged `.clone-<new-id>` copy and clone journal | Planned, unshipped. Only the pack-import analogue exists. |
| GPUI clone choice and data-impact line | Planned, unshipped; queued behind the CDESK-114/115 shell and CDESK-60 layout slices. |
| Backend slices (request/plan/journal, staged copy/recovery) | UI-independent but queued behind CDESK-31; see [Dependency on CDESK-31](#dependency-on-cdesk-31). |

## Verified anchors

All anchors were verified at `03bef540`.

| Anchor | What it establishes |
| --- | --- |
| `crates/profiles/src/lib.rs:95-116` | `ProfileAction` is a tagged enum with `deny_unknown_fields`; the wire variants are `Create`, `Edit`, and `Clone { id, name }`. |
| `crates/profiles/src/lib.rs:210-214` | The existing imported-pack clone refusal and its exact user-facing message. |
| `crates/profiles/src/lib.rs:215-220` | Basic clone allocates a new v4 UUID, copies profile fields, and clears `server_address`. |
| `crates/profiles/src/lib.rs:300-328` | `change_if_current` provides the stale-editor guard, Java-choice copy, and index save path. |
| `crates/profiles/src/storage.rs:9-16` | Index size limit and pack-import journal names/limits used as the bounded precedent. |
| `crates/profiles/src/storage.rs:18-49` | `ordinary` guards reject symlinks and Windows reparse points for files and directories. |
| `crates/profiles/src/storage.rs:121` | `open` is the point at which interrupted staged work is recovered. |
| `crates/profiles/src/storage.rs:206-261` | Pack import publishes a bounded journal, stages content, writes a completion marker, and renames. |
| `crates/profiles/src/storage.rs:263-324` | The pack-import recovery decision table, including ambiguous-state preservation. |
| `crates/profiles/src/storage.rs:350-376` | `publish`: bounded write, sync, rename, and directory sync for personal indexes. |
| `crates/vanilla/src/game/view.rs:16-17` | View byte/file bounds (`MAX_VIEW_BYTES`, `MAX_VIEW_FILES`) for a bounded copy walk. |
| `crates/vanilla/src/game/view.rs:212-236` | `lease_installed_view` is the lease concept: `content`, `view.lock`, and the shared lock acquired by `try_lock_shared`. |
| `crates/vanilla/src/game/view.rs:387` | `regular_lock` is the existing lock discipline to reuse for lease/refusal checks. |
| `crates/vanilla/src/game/view.rs:621-629` | `content`, `.content-stage`, and `game` are distinct instance-local classes. |
| `crates/setup/src/lib.rs:215` and `crates/vanilla/src/game/mod.rs:68` | Active receipts and verified objects live under `game-files-v1` and are shared state. |

## Native API and wire stability

The future native entry point is `clone_with_data` in the `carbon_profiles`
crate. It is a native API only. It takes an explicit, typed `CloneSelection`
value, a source profile ID, and a new display name, and returns a clone plan or
receipt that reports copied, skipped, and reused categories so a dialog and any
later receipt can state the exact impact. The exact Rust receiver and parameter
shape remain an implementation decision; the contract is that the selection is
typed and never arrives as untyped wire input.

`ProfileAction` must keep its current wire shape (`lib.rs:95-116`):

- the tagged `Clone { id, name }` action stays accepted exactly as today, with no
  new fields and no new variant;
- `deny_unknown_fields` stays in force for every consumer of `ProfileAction`;
- `CloneSelection` is not a `ProfileAction` variant and is not deserialized from
  the action JSON;
- any later wire-level clone choice requires its own compatibility PR and a
  matching update to [Personal vanilla profiles](profiles.md).

This keeps the existing shell and any other JSON consumer on the same accepted
wire set while the native API grows a richer choice.

### Selection scope

The first selection axis is deliberately narrow: **saves included or saves
excluded**. The default must be conservative (saves excluded is the
recommendation; the final default is still an open owner decision). Settings,
screenshots, resource packs, servers, and other axes are non-goals unless the
owner explicitly selects them for this ticket; they must not be silently
implied by the saves choice. The choice is explicit at the native call site and
must be visible in any later UI before confirmation.

## Data-class boundary

| Class | Source location | Clone action |
| --- | --- | --- |
| Selected personal saves | `instances-v1/<src>/game/saves` | Copy only when the selection includes saves; otherwise absent in the destination. |
| Other personal game data | `instances-v1/<src>/game/...` | Not copied in this slice; unselected categories are absent in the destination. |
| New profile identity | `personal/profiles.json` | New v4 UUID and chosen name; preferences copied through the existing index path. |
| Java choice | `personal/java.json` | Copied to the new ID through `change_if_current` before the new ID is exposed. |
| Prepared private content | `instances-v1/<src>/content` | Never copied. The destination starts unmaterialized; normal prepare/install resolves `content` later. |
| View lease | `instances-v1/<src>/view.lock` | Never copied. It is a runtime coordination artifact. |
| Shared game-file store | `game-files-v1/objects`, `game-files-v1/generations`, `game-files-v1/active` | Never copied. Object and receipt counts must be unchanged; content reuse is by the normal verified prepare path, not by filesystem copy. |
| Personal indexes and journals | `personal/profiles.json`, `java.json`, other sidecars | Never copied verbatim; published only through the existing bounded writer. |
| Credentials, tokens, account IDs, absolute paths | OS credential store, session state, local preferences | Never copied into instance data, receipts, errors, or UI strings. |

The source is never modified. The clone never merges into an existing instance
and never overwrites or replaces a destination world.

## Staged copy and journal recovery

The planned write sequence mirrors the shipped pack-import transaction
(`storage.rs:206-261`), with the clone-specific stage name:

1. Allocate a fresh v4 UUID and require `instances-v1/<new-id>` to be absent at
   preflight. A destination that exists, or that appears before the destination
   parent is claimed in step 5, is a collision, not a merge.
2. Write a bounded, versioned clone journal under `personal/`, following the
   `pack-import.json` precedent (`storage.rs:13-16`) and its publish-before-copy
   ordering. The journal records source and destination identity, the selection,
   the stage name, and enough information to finish or discard the copy. Malformed
   journal data is preserved and reported; it is never silently rewritten.
3. Stage under `instances-v1/.clone-<new-id>` on the same filesystem. The name is
   analogous to the existing `.pack-<id>` stage (`storage.rs:216`). No other
   staging name is eligible for cleanup.
4. Walk only subpaths under `instances-v1/<src>/game`. Resolve and verify
   containment before each read; never read outside the instance root. Inspect
   entries with `symlink_metadata` and the `ordinary` guards
   (`storage.rs:18-49`); symlinks, Windows reparse points, and special files are
   refused with no partial publish. Bound file count and bytes in the style of
   `storage.rs:9-16` and `view.rs:16-17`.
5. Sync each copied file and the stage directory, then write a completion marker.
   Claim the destination parent next: create `instances-v1/<new-id>` exclusively
   (a create that fails if anything already exists there), so a concurrent
   external creation is a collision rather than a merge, and so the operation
   never publishes into a directory it did not create. Only after the claim
   succeeds, rename the stage to `instances-v1/<new-id>/game` as one atomic step.
   The claimed parent is initially empty and is removed only while it is still
   empty and contains no `game` entry. Use the `publish` durability semantics of
   `storage.rs:350-376` for index writes.
6. Publish the new profile index only after the copy succeeds, through
   `change_if_current` (`lib.rs:300-328`), passing `Some(&editor_snapshot)` from
   the editor state that requested the clone. Its `original: Option<&Profile>`
   argument makes the stale-editor guard conditional, so passing `None` is not an
   acceptable implementation of this path. That call keeps the stale-editor guard
   and copies the Java choice before the new ID becomes visible. A lost result is
   recovered by reloading the list before retrying.

Recovery happens on the next `storage::open` (`storage.rs:121`), using the
clone journal and the existing `recover_import` decision pattern
(`storage.rs:263-324`):

- **Complete destination plus valid marker and consistent index** (this clone's
  own entry may be absent): publish the index entry if missing, confirm
  durability, then clear the journal.
- **Stage only, no published destination, and a valid completion marker:**
  discard the recorded stage, remove the claimed destination parent if it exists
  and is still empty (no `game` entry), publish no profile, clear the journal.
- **Ambiguous state** (stage plus destination, index mismatch, missing or invalid
  marker, unexpected entry): fail closed. Preserve bytes, report the condition,
  and publish no new profile. Only the exact recorded `.clone-<new-id>` stage may
  be removed by the owning recovery path.

The completion marker is checked before the destination: a stage without a valid
marker is ambiguous even when no destination exists, so an interrupted copy is
preserved rather than silently discarded. The "stage only" rule applies only to a
stage that completed and whose destination was never published.

Source bytes are never deleted or modified. An injected mid-copy failure must
leave either no new profile or a complete clone, with no partial index entry and
a cleaned stage; a claimed but empty destination parent is removed with it.
Errors, receipts, and UI strings must not contain an absolute
source path, an account identifier, or a token; the destination is identified by
the user-chosen name.

## Refusal conditions

The native clone must fail closed and publish no profile in the cases below. The
guarantee differs by phase: a preflight refusal writes nothing, while a failure
after the journal and stage exist can only clean up its own recorded artifacts.

Preflight refusals, before the journal or stage is written, write nothing:

- the source profile has an `imported_pack`. The existing refusal and message at
  `lib.rs:210-214` ("Import the same pack again to make an independent copy of its
  original contents.") are preserved for both the wire clone and
  `clone_with_data`; the native path is not a bypass;
- a game run or a content lease may be active. Reuse the `regular_lock`
  discipline (`view.rs:387`) and the lease concept (`view.rs:212-236`, `:623`);
  when activity cannot be ruled out, refuse rather than take a point-in-time
  snapshot;
- the copied selection contains a link, reparse point, or special file, or
  exceeds the file/byte bounds;
- the editor snapshot passed to `change_if_current` is stale (`lib.rs:306-310`).

Refusals after the journal and stage exist:

- a destination directory already exists or appears during the copy, or the
  destination-parent claim fails. This is not a no-write case: the journal and
  the `.clone-<new-id>` stage already exist. Publish no profile, remove only the
  recorded stage and the claimed parent while it is still empty, clear the
  journal only when the remaining on-disk state is unambiguous, and otherwise
  preserve and report the ambiguous state;
- journal recovery finds inconsistent state.

A live-instance clone is not a shipped capability. Whether a later slice allows
it as an explicitly documented point-in-time copy is an open owner decision and
requires its own contract update.

## Dependency on CDESK-31

The clone journal is lifecycle-adjacent and must align with CDESK-31, which
defines the archive/remove/tombstone and journal conventions. Cloning must not
create a parallel removal or archive path. In particular:

- do not open a parallel branch that edits `crates/profiles/src/storage.rs`
  while CDESK-31 is in flight;
- land the clone journal after those conventions settle, and mirror their
  marker, recovery, and ambiguous-state rules;
- keep the retention modes and active-lease stop conditions in
  [Data retention contract](retention.md) authoritative for removal behavior.

The UI slice is additionally queued behind the CDESK-114/115 shell and CDESK-60
layout work. This documentation slice lands with backend slice 2 and does not
authorize any UI or Rust edit.

## Non-goals

- No imported-pack clone change; the existing refusal stays.
- No copy of `content`, `view.lock`, receipts, bindings, or any `game-files-v1`
  object.
- No overwrite, replace, or merge into an existing destination.
- No point-in-time snapshot of a live-running instance.
- No cross-machine transfer, cloud sync, world import/export, or backup/restore
  (owned by CDESK-46 and CDESK-47).
- No fine-grained switches beyond saves in this story.
- No wire-format change to `ProfileAction` and no new accepted JSON fields.
- No network, telemetry, or secret access.

## Verification expectations (not yet performed)

These are requirements for future implementation slices, not evidence of tests
that exist today. No `cargo` command was run for this documentation slice.

- Saves excluded: new ID, independent record, no `game/saves`, source
  byte-identical.
- Saves included: selected files byte-identical, unselected categories absent,
  source unchanged.
- Shared content: `game-files-v1` object/receipt counts unchanged; no `content`
  or `view.lock` in the destination.
- Imported pack: clone still refused with the existing message.
- Symlink/reparse/special file in the selected path: safe refusal, no partial
  destination, index unchanged.
- Active lock or run: clone refused, no writes.
- Injected mid-copy failure: no profile or a complete clone; stage cleaned.
- Destination collision before staging: rejected with no write. Collision after
  staging or at the parent claim: no profile published, only the recorded stage
  and the empty claimed parent removed.
- Interrupted then reopened library: journal recovers to a consistent state,
  source intact.
- GPUI: choice required, keyboard-only operation, cancel makes no changes.

## Related documents

- [Personal vanilla profiles](profiles.md) — shipped profile and clone wire contract.
- [Data retention contract](retention.md) — data classes, lease refusal, CDESK-31 lifecycle dependency.
- [Portable profile export contract](export.md) — shared data-class boundaries for `content`, `view.lock`, and `game-files-v1`.
- [Discovery matrix, L05](discovery/README.md) — owner evaluation of clone data options.
- [Large-library organization evaluation](library-organization-evaluation.md) — why clone controls are CDESK-32 scope.
