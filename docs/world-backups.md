# World backup and restore contract

This document defines the production contract for an app-owned world backup and
restore point: a restorable copy of one instance's save directory taken before an
incompatible change, listed with its recorded compatibility, and published back
into a save directory only through an explicit, verified operation. It is a
**contract for implementation and review**, not a report that the service ships.

The plan this contract formalizes is the 2026-11-29 comment on
[CDESK-47](https://carbonpanel.atlassian.net/browse/CDESK-47). Every code anchor
below was re-verified with `git show`/`git grep` against `origin/main`
`0ad4b79` (`CDESK-47: define bounded private world backup manifests (#223)`),
the same CDESK-47 anchor baseline as [Per-instance run lease and backup
publication](world-backup-lease.md). The non-manifest anchors in this document
also resolve unchanged at `172d3bc`; `docs/worlds.md` keeps its own CDESK-46
baseline and is linked by section. No Rust, Cargo, CI or GPUI change is part of
this slice. At `0ad4b79` `crates/profiles/src/world_backup.rs` contains manifest,
bound, validation and display types only; it never reads, creates, copies,
publishes, lists or restores a backup or save directory and takes no lock.
`crates/profiles/src/world_ops.rs` is absent. `world-backups-v1` appears in docs
as a reserved/protected name, but no `world-backups-v1` implementation or
app-owned runtime root exists in source. The service, its publisher, its lease
and its UI are all planned, not implemented. Where behavior is not shipped, this
document says so.

Merged #186 (`a37e65c1cfdcf59a1431a1babd83d6b125c74b51`, in `172d3bc`) added
store fixture path-containment and backup-atomicity invariants in
`crates/store/src/invariants.rs`. It covers those fixture/store invariants only;
it does not implement the `world-backups-v1` world-backup service, add restore
behavior, or change this contract.

Related contracts: [Data retention contract](retention.md),
[Worlds transfer](worlds.md), [Storage repair](storage-repair.md),
[Local fixture storage](storage.md), [Personal vanilla profiles](profiles.md),
[Protected sample run reservation](session-reservation.md),
[Per-instance run lease and backup publication](world-backup-lease.md),
[Discovery launcher matrix](discovery/README.md).

## Status and ownership

| Layer | Owner at `0ad4b79` | Mutation | Evidence |
| --- | --- | --- | --- |
| World projection | `carbon_profiles::world_library` (`crates/profiles/src/library.rs:196`) over `world_snapshot` (`crates/profiles/src/targets.rs:464`) | None. Reads only. | "Nothing in this module moves, copies, deletes or reinterprets user data" (`crates/profiles/src/library.rs:5`) |
| Save inventory | `inventory` / `inspect` (`crates/profiles/src/targets.rs:99`, `:163`) | None. Bounded, link-refusing scan. | `level.dat` presence check at `crates/profiles/src/targets.rs:139` |
| Shared profile lock and journal publish | `storage::open`, `import`, `recover_import`, `publish` (`crates/profiles/src/storage.rs:121`, `:206`, `:263`, `:350`) | Writes app-owned index/stage files under lock | Stage/sync/rename at `crates/profiles/src/storage.rs:243`; conservative recovery at `:285` |
| Installed-view lease | `prepare_instance_view`, `lease_installed_view` (`crates/vanilla/src/game/view.rs:187`, `:213`) | Cooperative lock on `view.lock` (`:229`) | Content lease row in [retention.md](retention.md#data-class-inventory) |
| World backup service | **Absent at `0ad4b79`** | Planned: service over the existing `world_backup.rs` types, using `WorldId` | CDESK-47 comment `12949` |
| Backup/restore UI | **Absent at `0ad4b79`** | Planned: minimal "Create restore point" and restore chooser | Queued behind the service |

Related contract docs include `docs/worlds.md` (CDESK-46 transfer contract, at
its own baseline), `docs/storage-repair.md` (CDESK-51 repair/reclaim contract)
and `docs/world-backup-lease.md` (the CDESK-47 per-instance lease and
reserve-and-commit design, at the same `0ad4b79` baseline). Their clauses are
summarized here where relevant; line numbers from `docs/worlds.md` are not
claimed as `0ad4b79` anchors unless listed in the anchor index. `docs/discovery/library-modes-worlds.md:90` on this baseline
lists CDESK-46 as browse/transfer and CDESK-47 as backup/restore.

## Scope

**Agreed non-restoring initial slice**

- The reserved `world-backups-v1` root, its identity layout and manifest fields.
- `create`, `list` and `verify` semantics for immutable backup snapshots: publish
  a backup, report manifests and structural state, and re-check a backup without
  mutating the source save.
- Reserve / fsync / manifest-last / verify / conservative recovery for backup
  publication. Bounded copy, hashing and verification may be shared with world
  transfers, but the publish step differs and stays separate.
- `create` safety preflight: refuse when the instance is archived/being removed
  or when a run cannot be ruled out by the per-instance lease in
  [Per-instance run lease and backup publication](world-backup-lease.md); take
  no write into a live save.
- Integrity states, redaction, bounds and a synthetic verification matrix.

**Unresolved live-save lease/restore scope**

- `restore` semantics, including default copy restore into `game/saves` and the
  exact-match in-place replace with quarantine and rollback.
- Active lease/run refusal and per-instance mutation coordination for restore and
  any operation that publishes into a live-save namespace.
- The honest, recorded compatibility delta and the `ready` / `unverified`
  restore gate, with no `level.dat` parsing.
- The pre-change restore-point prompt for version/loader edits. This contract
  describes the intended behavior, but live-save publish, lease coordination and
  restore UX remain unresolved implementation scope.

**Out of scope** (owned elsewhere or explicitly deferred)

- Rust, Cargo, GPUI, CI or design changes; test results; release. This slice is
  prose only.
- World copy, import, export, browse, labels and folders: CDESK-46. Its transfer
  contract lives in `docs/worlds.md` on this baseline.
- Cache verification and unreferenced-content reclaim: CDESK-51. Its repair and
  reclaim contract lives in `docs/storage-repair.md` on this baseline.
- Managed world create/copy/delete and direct launch: CDESK-101/CDESK-106.
  `WorldLaunch::Unavailable` (`crates/profiles/src/library.rs:90`) stays.
- Parsing or rewriting `level.dat`, decoding region files, map previews, chunk
  tools or "loadable save" claims (CDESK-103 no-`level.dat` contract).
- Cloud or sync backups, screenshots, real user saves, account entitlement.
- Deleting a backup through any other flow; profile-shaped archive export
  (CDESK-45); instance removal (CDESK-31) and retention modes (CDESK-48).

**Writable implementation gate**

Nothing here unblocks a writable implementation. The contract below is a
process-crash contract; it makes no power-loss or platform-durability claim.
`create` stays blocked until the persist/durability evidence in [Per-instance
run lease and backup publication](world-backup-lease.md#what-must-land-before-a-writable-service)
(G15) is recorded: the no-replace file-persist behavior, Unix parent-directory
sync, and Windows name durability. Until a membership/drain witness exists,
`create` refuses every `run.json` record rather than retiring it. `list` and
`verify` are read-only and are not gated by G15; `create` and `restore` are.
Synthetic tests do not substitute for that evidence.

## Reserved root and identity

The backup service owns one reserved root under the app-owned library/data root:

```
world-backups-v1/<instance UUID>/<SHA-256 of save directory>/<backup ID>/
```

- `<instance UUID>` is the backing instance; `<SHA-256 of save directory>` is the
  hex digest of the exact save directory name, so two instances with the same
  folder label never collide and no display label is reinterpreted as a path.
- `<backup ID>` is a fresh, unique identifier reserved with `create_dir`
  no-replace semantics. A duplicate ID is a refusal, not an overwrite. The
  reserved directory is the stage; there is no second stage directory to rename.
- The keyed identity of the backed-up world remains `WorldId { instance,
  directory }` (`crates/profiles/src/library.rs:44`): the exact save directory,
  not a label and not a path. There is no second world identity.
- A backup is **not a world** and is never added to `world_library`. It becomes a
  save directory only when a `restore` publishes it under `game/saves`.
- `world-backups-v1/` is a **reserved protected root**. CDESK-51's repair/reclaim
  contract classifies it as protected/excluded and never scans it for cache
  reclaim; backup deletion is permanently out of cache GC. It is not scratch
  space for transfers, installs or downloads.

### Manifest

Each backup directory contains a versioned manifest plus the copied tree. The
manifest is a local, app-owned private record. It records only:

- instance UUID and exact save directory name as canonical private folder
  identity. This local field retains the exact relative directory name even when
  that name is unsafe for public display, because refusing, renaming,
  quarantining, or mutating the live save, or destroying restore identity, is
  not allowed. It is never copied into public reports, receipts, progress,
  errors, logs, accessibility text, or UI defaults;
- recorded display label at backup time (display text only): use the custom
  label when it is safe; otherwise use the exact save directory name only when
  it is safe; if neither candidate is safe, use the fixed neutral fallback label
  `World backup`. A recorded label is refused when it is empty, overlong, has
  leading or trailing whitespace, carries control or directional formatting, or
  contains a path separator, a leading `~`, a drive-letter prefix, an `@`
  account marker, or a token shaped like `host:port` after common punctuation
  and Unicode wrappers are stripped. Numeric clock-like values such as `8:30`
  are not treated as endpoints. This is a conservative refusal heuristic for
  common path and endpoint shapes, not a general sanitizer: a bare host name,
  opaque token, account identifier or other sensitive free text without those
  markers may still pass. The recorded display label is safe to render locally,
  but it may be derived from the save directory and is not by itself
  telemetry-safe;
- recorded profile version and loader at backup time, or an explicit unknown
  value when not known;
- creation time, file count and total byte count;
- per-file relative path, byte size and SHA-256 digest as canonical private
  backup content identity. These local fields may retain exact relative names
  needed for verification and restore identity; when any such name is unsafe for
  public display, public outputs must not expose it and must use neutral
  redaction such as counts, hashes, or a fixed placeholder without mutating the
  save, backup, or manifest.

Recorded display text is checked against the conservative marker heuristic
above; that check is not a general sanitizer and does not prove that free text
contains no sensitive value. Canonical private folder/relative names may be
retained only in local private records required for identity, verification, or
restore, and those names are not display text: they may themselves resemble a
path, credential or endpoint. Public reports, receipts, progress, errors, logs,
accessibility text, and UI defaults must use the recorded display label or
neutral redaction and must not fall back to an unsafe canonical name. The local
display summary may carry the instance UUID, exact creation time and a
directory-derived label; treat those as local metadata and keep them off shared
or off-device destinations without a separate privacy decision. This follows the
redaction rule in `docs/retention.md:61`. The manifest is evidence about bytes
and recorded metadata only; it is not proof that a game can load the save.

## Bounds

Bounds are refusals, not truncations, and match the transfer bounds so one
bounded-copy helper can serve both. An over-limit library reports an issue and
never presents a partial backup as complete.

| Limit | Value | Rationale |
| --- | --- | --- |
| Save directory entries in one world | 4,096 | Same order as `MAX_WORLD_ENTRIES` (`crates/profiles/src/targets.rs:15`), which bounds the per-instance `game/saves` listing; this backup bound applies to one world's tree and is separate |
| Files in one backup tree | 4,096 | Matches the save-entry bound |
| Bytes in one world file | 1 GiB | Above observed vanilla saves, below unusable hashing |
| Total bytes in one backup | 8 GiB | Bounded snapshot and progress |
| Manifest bytes | Bounded and validated before use | Same preservation rule as other indexes (`docs/retention.md:29`) |

A change to any bound is a contract change requiring its own review.

## Operations

All user-facing operations are named operations called by the UI. No operation
accepts a raw source path; the world is named by `WorldId`, the instance by
UUID, and the service resolves paths itself. The agreed non-restoring initial slice covers
`create`, `list` and `verify`; `restore` and live-save lease/publish
coordination are described here as unresolved scope, not as shipped or agreed
initial implementation behavior.

| Operation | Input | Effect |
| --- | --- | --- |
| `create` | `WorldId`, optional custom label for the restore point | Publishes a new immutable backup and its manifest; source unchanged; the recorded display label uses the custom label when safe, otherwise the exact save directory name when safe, otherwise the fixed neutral fallback `World backup`; the exact save directory name remains private folder identity, not a display or public report default when unsafe |
| `list` | `WorldId` | Reads manifests and reports recorded display label, size, date, recorded version/loader and structural state, including issues; public/shared output never exposes an unsafe canonical folder/relative name |
| `restore` | `WorldId`, backup ID, destination mode | **Unresolved live-save lease/restore scope.** Publishes a new save directory or an exact-match in-place replacement; backup never deleted |
| `verify` | backup ID | Read-only; re-checks the published tree against its manifest; takes no lease and never mutates a journal or reservation |

Journal recovery is a separate internal step performed under `instance.lock`;
`list` and `verify` never clear a journal or remove a reservation. See the
lease-held recovery rules in [Per-instance run lease and backup
publication](world-backup-lease.md#lease-held-journal-recovery).

### `create`

The source is exactly `instances-v1/<instance UUID>/game/saves/<save directory>`.

1. **Lease.** Take the exclusive `instance.lock` defined in [Per-instance run
   lease and backup publication](world-backup-lease.md) first, for the snapshot,
   journal, publish and recovery. Do not acquire it while holding the profile
   lock; if the caller already holds the profile lock, release it and retry.
2. **Plan and preflight.** Refuse if the instance is archived or being removed
   (CDESK-31), or if a run cannot be ruled out (see
   [Safety invariants](#safety-invariants)). Then, under the shared profile lock
   (`crates/profiles/src/storage.rs:121`), resolve and check the instance, `game`
   and `saves` as ordinary directories. Run the existing bounded inventory
   (`crates/profiles/src/targets.rs:99`): an absent saves directory is empty, an
   incomplete scan is a refusal, and `level.dat` is checked for presence as an
   ordinary file only (`crates/profiles/src/targets.rs:139`). That inventory
   lists direct save directories; it is not a recursive tree walker. Compute
   entry and byte counts with a bounded recursive walker over the selected world,
   refusing links, reparse points, special files and any over-limit result before
   writing.
3. **Journal.** Publish a no-clobber journal *before* reserving or writing
   content: create and validate `world-backups-v1/<instance>/journals/` as an
   ordinary directory, write bounded bytes to a temporary file there, sync the
   file, `persist_noclobber` it to `<operation id>.json`, then sync
   `journals/` on Unix. The journal records the operation id, instance, exact
   save directory, allocated backup ID, reserved directory name and plan counts.
   Names and counts only; no absolute path, file list or secret.
   `persist_noclobber` is a same-directory file no-clobber step, not a directory
   reservation and not a universal atomic-or-durable publish; see
   [Durability boundary](#durability-boundary).
4. **Reserve.** Create the final
   `world-backups-v1/<instance>/<save hash>/<backup ID>/` directory with
   `create_dir`, never inside `game/saves` or a live save. `EEXIST` is a
   refusal, not a reuse. The reserved directory is the stage; there is no second
   directory and no directory rename. A crash between `create_dir` and a durable
   ownership witness can leave an empty reserved-looking directory
   indistinguishable from a pre-existing foreign duplicate; keep the journal and
   reservation for qualified operator review and do not remove it automatically or
   on retry absent proof of ownership. Create `tree/` inside it for the copied
   world so a source `manifest.json` cannot collide with the app-owned manifest.
5. **Copy and hash.** Walk with `symlink_metadata` only. Copy ordinary files and
   directories into `tree/`, refuse links, Windows reparse points and special
   files, enforce the file and byte ceilings, and hash each file while copying.
   Never open a source file for write.
6. **fsync.** Sync every file, then every directory bottom-up, then `tree/` and
   the reserved directory (`crates/profiles/src/storage.rs:51`, `:243`).
7. **Verify the staged tree (pre-commit).** Recheck `tree/` against the plan and
   the digests. A pre-commit failure removes only a provably journal-owned
   reservation; if ownership is not proven, preserve the journal and reservation
   for qualified operator review.
8. **Commit the manifest last.** Write `manifest.next` with `create_new`, sync
   it, publish it to `manifest.json` with the same no-clobber file persist used
   for the journal, then sync the reserved directory on Unix. An existing
   `manifest.json` is a refusal, not an overwrite. The manifest is the last
   artifact written and is the commit marker; this is a file no-clobber
   operation, not a directory rename or a directory no-replace claim, and it
   does not by itself prove power-loss durability. Re-read the manifest and
   re-hash `tree/`; clear the journal only after that verification succeeds. A
   post-marker verification failure (after `manifest.json` is committed) is not a
   pre-commit failure: preserve the manifest, `tree/` and journal, report the
   backup as published-but-unverified, and never treat it as unpublished. No
   backup data is deleted or rolled back by this failure.

A failed pre-commit `create` leaves at most a journal-recorded reservation: no
manifest is committed and the source is untouched. Lease-held cleanup removes
only a provably journal-owned reservation; if ownership is not proven (including
a crash between `create_dir` and a durable ownership witness), the journal and
reservation are preserved for qualified operator review and are not removed
automatically or on retry. A post-marker verification failure leaves the
committed manifest, `tree/` and journal in place; the backup is reported as
published-but-unverified and is never treated as unpublished.

### `list`

`list` reads manifests for one `WorldId` and reports the recorded display label,
size, creation date, recorded version and loader, and a structural state:
`present`, `incomplete` (no committed manifest), or `damaged`/unreadable. A
restore compatibility state (`ready`/`unverified`) is separate from that
structural state. `list` takes no `instance.lock`, so it reports no
`lease-blocked` state; that outcome belongs to `create` and `restore`. `list`
does not re-hash the tree, so it never claims byte-level `verified`; `verify`
supplies that evidence and is read-only. A backup exists only when
`manifest.json` is present and valid.
Public/shared output identifies the save by the recorded display label or neutral
redaction; it must not expose an unsafe canonical folder or relative name. A
missing, corrupt or incomplete backup is shown as an issue and is **preserved**,
not silently deleted, following the corrupt-index preservation rule at
`docs/retention.md:29`. A stale backup is reported; no flow auto-deletes it.

### `restore` (unresolved live-save lease/restore scope)

Default **Restore as copy**: publish a new directory
`instances-v1/<instance UUID>/game/saves/<name> (restored)`, with a checked,
collision-free name. `<name>` is derived from the recorded directory name only
when that name is safe for public/display and filesystem use; if it is unsafe,
the restore uses a neutral safe generated name and must not derive, display, or
log the unsafe canonical name. The original save and the backup are untouched,
and the restored world is a new `WorldId`.

An **in-place replace** is permitted only when both conditions hold:

1. the recorded and current version and loader are all known and exactly match
   (the `ready` state below); and
2. the user explicitly confirms, with the confirmation naming the instance, the
   recorded display label or neutral redaction when the canonical folder name is
   unsafe, the existing byte count and the incoming byte count. The confirmation
   must not expose an unsafe canonical folder/relative name.

Before replacing, rename the existing world directory to
`.pre-restore-<backup ID>` beside the stage; rename the staged tree into place;
sync the parents; then verify the published path. The `.pre-restore` tree is the
rollback and is removed **only after** the replacement verifies. The backup is
never deleted. Replacement is directory-granular: no file merge, no region
union, no `level.dat` rewrite, and no change to labels or folder membership
beyond what the directory name already implies.

### Compatibility before a version or loader change (unresolved live-save lease/restore scope)

Compatibility is an honest **recorded delta**, not a parse of `level.dat`:

| State | Condition | Allowed restore |
| --- | --- | --- |
| `ready` | Recorded and current version and loader are all known and exactly match | Copy or explicitly confirmed in-place replace |
| `unverified` | Any version or loader difference, or any unknown version or loader on either side | Copy only; in-place replace is refused |

Carbon does not parse `level.dat`, so the instance's pinned version is not
evidence about the save's data version. A verification that a tree is complete
and structurally valid is explicitly **not** a claim that a game can open it.

Before a version or loader edit on an instance with existing saves, the flow
must offer or auto-create a restore point labelled with the old and new values.
An explicit "change without backup" path remains, with a warning. There is no
silent version change. This is the only write path that couples a backup to a
profile edit, and it must not mutate any save bytes itself.

## Stage, fsync, rename, quarantine, rollback

The backup service and the CDESK-46 transfer service may share one bounded
copy/hash/verify helper, but their publish steps differ: a transfer renames a
stage into a live namespace, while a backup reserves its final directory and
commits with a manifest. The product semantics stay separate: a transfer
produces a second live world, while a backup produces a restorable copy that is
not listed as a world until a restore publishes it. The conservative recovery
discipline mirrors `stage_import`/`recover_import`
(`crates/profiles/src/storage.rs:243`, `:263`).

### Durability boundary

The publication sequence is ordered for process-crash recovery, not for
power-loss durability. `persist_noclobber` guarantees that an existing
destination name is not replaced; it does not guarantee a universal
atomic-and-durable publish. In the locked `tempfile` 3.27, Linux uses
`renameat2(RENAME_NOREPLACE)` and macOS uses the equivalent
`renameatx_np(RENAME_EXCL)` where the kernel and filesystem support it;
otherwise it falls back to `link` then `unlink`. Windows uses `MoveFileExW`
without replace. On Unix, durability requires a successful parent-directory sync; a
filesystem that does not honor directory fsync has no proven durability here.
On Windows Carbon has no reviewed primitive that proves the name binding
survives power loss. A crash between a successful persist and the parent sync
can therefore leave a name that is visible now but absent after a power loss.
This contract claims only that a process crash at a recorded step leaves a
resolvable journal and either no committed manifest or a committed manifest; it
does not claim that a committed backup survives power loss, and a committed
manifest does not by itself mean post-marker verification succeeded.

| Failure point | Recovery |
| --- | --- |
| Before the journal is published | Nothing written; no reservation or stage, no visible change |
| During reserve, fsync, copy or hash (pre-commit) | Remove only a provably journal-owned reservation or stage; if ownership is not proven (including a crash between `create_dir` and a durable ownership witness), preserve the journal and reservation for qualified operator review. Source untouched |
| Duplicate ID, traversal/alias input, reparse point, over-limit or read-only source | Fail closed before any publish; no manifest |
| During the in-place rename sequence (restore only) | Keep the journal; restore the `.pre-restore` tree if the staged tree is not valid |
| After manifest commit, before receipt (post-marker verification failure) | Verify the committed backup. If valid, finish the journal and report a completed operation. If verification fails, preserve the manifest, `tree/` and journal, report published-but-unverified, and never treat the backup as unpublished; delete no backup data |
| Damaged or inconsistent manifest/journal | Preserve everything and report; never guess which side is authoritative |

Rollback never deletes an unrecognized directory. Only exact journal-recorded
reservation, stage and `.pre-restore` names are candidates for removal, and only
when ownership is proven (for a backup reservation, by a durable ownership
witness). If ownership or shape cannot be proven, preserve the entry and report
it for qualified operator review; do not remove it automatically or on retry. A
lost result is resolved by reloading the library before retrying, not by
guessing.

## Safety invariants

| Invariant | Enforcement |
| --- | --- |
| Active lease/run refusal | Refuse `create` and `restore` when a run may still use the save. Use the exclusive `instance.lock` and the `run.json` membership-and-drain fence defined in [Per-instance run lease and backup publication](world-backup-lease.md); the installed-view `view.lock` is not a save lease (`crates/vanilla/src/game/view.rs:155`). A busy lock is `lease-blocked`. A record whose membership or drain cannot be proven is `recovery-required` (verification unable), never `lease-blocked`. Never terminate a game or break a lock. This extends the retention rule at `docs/retention.md:58`. |
| Exclusive per-instance mutation | Take `instance.lock` before the shared profile lock (`crates/profiles/src/storage.rs:121`, `:350`) and before `view.lock`; a single-instance operation holds only that one. A multi-instance operation takes all of its instance locks in ascending instance-UUID order and never holds a higher UUID while waiting for a lower one. A lease that cannot be excluded refuses the operation. |
| No write into a live save | `create` only reads the source; its reservation is under `world-backups-v1`. Restore stages outside `game/saves` and publishes by rename. |
| Preserve on ambiguity | If a journal, reservation, manifest or directory shape cannot be proven to be the app-owned one, preserve it and report; never delete or overwrite it. |
| No link or reparse follow | `symlink_metadata` plus the shared `ordinary` predicate (`crates/profiles/src/storage.rs:18`, `:29`, `:40`) in enumeration, copy, verification and restore. Refuse links, junctions, reparse points and special files; see `docs/retention.md:59`. |
| Source and backup preservation | A failed create never touches the source; a failed restore leaves the original untouched; no flow deletes a backup. |
| Redaction | Local private records (manifests and journals) may retain canonical private identity needed for verification/restore: instance UUID, exact save directory name, and exact per-file relative paths. Those canonical names are not display text and may themselves resemble a path, credential or endpoint; recorded display text is checked only by the conservative marker heuristic under Manifest, which is not a general sanitizer. Public/shared outputs (reports, receipts, progress, errors, logs, accessibility text, and UI defaults) expose only safe fields: instance identity as permitted by existing policy, counts, dates, sizes, hashes/digests where appropriate, recorded version/loader, and the recorded display label. The local summary's instance UUID, exact creation time and directory-derived label remain local metadata and need a separate privacy decision before shared or off-device use. When a canonical folder/relative name is unsafe, public/shared outputs must use neutral redaction or the recorded display label and must never fall back to the unsafe canonical name; the unsafe case is refused or redacted without mutating, renaming, quarantining, or deleting the save/backup or destroying restore identity. See `docs/retention.md:61`. |
| No second identity | Reuse `WorldId` (`crates/profiles/src/library.rs:44`); do not invent a parallel world key or parse `level.dat`. |
| Platform honesty | Lease and lock behavior differs across Windows, Linux and macOS. The no-replace file persist, Unix parent-directory sync, Windows durable name binding, and membership/drain witness are not proven until natively verified; see [Platform honesty](world-backup-lease.md#platform-honesty). No power-loss guarantee is made. See `docs/retention.md:62`. |

## Separation from adjacent work

| Ticket | Owns | This contract must not claim |
| --- | --- | --- |
| CDESK-46 world transfer | Browse, copy, export/import and reveal; conflict modes that produce a second live world | That a transfer is a backup, that a transfer receipt is a restore point, or that a copied world survives a version change |
| CDESK-51 repair/reclaim | Verify/repair reports and gated reclaim of `game-files-v1`/`vanilla-metadata-v1` | That `world-backups-v1` is cache, that a backup can be reclaimed, or that GC may scan or delete backup trees |
| CDESK-31 lifecycle | Archive/removal state and leases | That a backup or restore is allowed on an archived/removing instance |
| CDESK-48 retention | Data classes and deletion modes | That this service deletes instance data or changes retention |
| CDESK-101/CDESK-106 launch | Protected execution and confirmed world entry | That a verified restore is a successful launch |
| CDESK-45 export | Profile/modpack-shaped archives | That a backup is a portable export format |
| CDESK-103 | No-`level.dat` contract | That compatibility comes from parsing save data |

## Synthetic verification matrix (planned)

Every case uses disposable libraries and synthetic bytes. No real world, account,
server or gameplay process participates. These are planned assertions, **not**
results; this slice runs no Cargo command.

| Case | Assertion |
| --- | --- |
| Create | Synthetic `level.dat` plus nested region files: manifest and copied bytes match; source tree is byte-identical |
| List across restart | Manifests survive a reopen; size, date, version, loader and structural state are reported |
| Restore as copy | New world is byte-identical; original and backup untouched; new `WorldId` |
| Exact-match replace | In-place replace succeeds; injected failure leaves the original and the `.pre-restore` tree recoverable |
| `unverified` delta | Different version or loader is copy-only; in-place replace is refused |
| Pre-change prompt | Version edit with saves offers a backup; cancel and explicit no-backup paths do not mutate data |
| Failure per stage | Disk full, read-only source, locked file, partial copy and injected persist/verify failure leave a resolvable journal |
| Unsafe input | Missing/incomplete scan, corrupt manifest, duplicate ID, link/reparse, traversal or alias input is refused or isolated; no foreign file changes |
| Lease/run canary | A second instance or leased/running world is isolated; a busy lease reports `lease-blocked`, an unprovable record reports `recovery-required`, and no cross-instance writes occur |
| Redaction | Private manifests retain identity, per-file paths and digests for verification. Local manifest summaries and UI omit those separate private fields and never fall back to an unsafe name. Logs and shared receipts use neutral redaction. The marker check is not a general sanitizer. |

The eventual Rust verification belongs in the backup service's own test module
and must run under `cargo test --locked -p carbon-profiles` (and
`-p carbon-vanilla` if the module lives there), with strict Clippy,
`cargo fmt --all -- --check`, focused GPUI tests, the design seed and six-target
Desktop CI. Those are obligations of the implementation slices, not claims of
this document. Native Linux desktop evidence remains host-gated and labelled
separately.

## Anchor index

All code anchors re-verified at `origin/main` `0ad4b79`; the non-manifest
anchors also resolve at `172d3bc`. Companion document references are by section.

| Anchor | What it establishes |
| --- | --- |
| `crates/profiles/src/world_backup.rs:5` | Manifest module is pure data; it takes no lock and touches no backup |
| `crates/profiles/src/world_backup.rs:50` | Manifest and backup bounds |
| `crates/profiles/src/world_backup.rs:112` | `BackupManifest` |
| `crates/profiles/src/library.rs:5` | Projection moves, copies, deletes and reinterprets nothing |
| `crates/profiles/src/library.rs:44` | `WorldId { instance, directory }`; the single world identity |
| `crates/profiles/src/library.rs:90` | `WorldLaunch::Unavailable` |
| `crates/profiles/src/library.rs:196` | `world_library` passive scan; backups are not worlds |
| `crates/profiles/src/library.rs:247` | Deterministic world ordering |
| `crates/profiles/src/targets.rs:15` | `MAX_WORLD_ENTRIES = 4096` |
| `crates/profiles/src/targets.rs:99` | Bounded save inventory |
| `crates/profiles/src/targets.rs:139` | `level.dat` ordinary-file presence check; no parse |
| `crates/profiles/src/targets.rs:163` | `inspect` uses `symlink_metadata`, refuses non-ordinary entries |
| `crates/profiles/src/targets.rs:464` | `world_snapshot` used by the read-only projection |
| `crates/profiles/src/storage.rs:18` | `ordinary`: no symlink, no Windows reparse point |
| `crates/profiles/src/storage.rs:51` | `sync_directory` fsync discipline |
| `crates/profiles/src/storage.rs:121` | `open` acquires the shared writer lock |
| `crates/profiles/src/storage.rs:206` | `import` journal published before content |
| `crates/profiles/src/storage.rs:243` | Stage, sync, rename publish sequence |
| `crates/profiles/src/storage.rs:263` | `recover_import` journal recovery |
| `crates/profiles/src/storage.rs:285` | Only journal-recorded names are removable |
| `crates/profiles/src/storage.rs:350` | Bounded, synced file `publish` sequence |
| `crates/vanilla/src/game/view.rs:213` | Installed-view lease |
| `crates/vanilla/src/game/view.rs:229` | `view.lock` lease path |
| `docs/retention.md:14` | `game/` is preserved player data |
| `docs/retention.md:16` | `view.lock` is a lease, a stop condition, not data to delete through |
| `docs/retention.md:58` | Active lease/run refusal |
| `docs/retention.md:59` | No symlink/reparse traversal |
| `docs/retention.md:61` | Redaction of reports and UI |
| `docs/discovery/library-modes-worlds.md:90` | CDESK-46 transfer vs CDESK-47 backup/restore |

Re-verify before relying on an anchor:

```sh
git show 0ad4b79:crates/profiles/src/storage.rs | sed -n '243,260p'
git grep -n "world-backups-v1" 0ad4b79 -- .
```

At this baseline the second command reports doc references to the reserved
`world-backups-v1` name (for example in `docs/storage-repair.md`); no
`world-backups-v1` implementation or app-owned runtime root exists in source.
