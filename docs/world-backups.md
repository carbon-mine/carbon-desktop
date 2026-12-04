# World backup and restore contract

This document defines the production contract for an app-owned world backup and
restore point: a restorable copy of one instance's save directory taken before an
incompatible change, listed with its recorded compatibility, and published back
into a save directory only through an explicit, verified operation. It is a
**contract for implementation and review**, not a report that the service ships.

The plan this contract formalizes is the 2026-11-29 comment on
[CDESK-47](https://carbonpanel.atlassian.net/browse/CDESK-47). Every code anchor
below was re-verified with `git show`/`git grep` against local `origin/main`
`172d3bc75c1c792735ef8d64e8f32bc2eca3a6ba`. No Rust, Cargo, CI or GPUI change is
part of this slice. At that baseline `crates/profiles/src/world_backup.rs` and
`crates/profiles/src/world_ops.rs` are absent; `world-backups-v1` appears in
docs as a reserved/protected name, but no `world-backups-v1` implementation or
app-owned runtime root exists in source. The service, its manifest and its UI
are all planned, not implemented. Where behavior is not shipped, this document
says so.

Merged #186 (`a37e65c1cfdcf59a1431a1babd83d6b125c74b51`, in `172d3bc`) added
store fixture path-containment and backup-atomicity invariants in
`crates/store/src/invariants.rs`. It covers those fixture/store invariants only;
it does not implement the `world-backups-v1` world-backup service, add restore
behavior, or change this contract.

Related contracts: [Data retention contract](retention.md),
[Local fixture storage](storage.md), [Personal vanilla profiles](profiles.md),
[Protected sample run reservation](session-reservation.md),
[Discovery launcher matrix](discovery/README.md).

## Status and ownership

| Layer | Owner at `172d3bc` | Mutation | Evidence |
| --- | --- | --- | --- |
| World projection | `carbon_profiles::world_library` (`crates/profiles/src/library.rs:196`) over `world_snapshot` (`crates/profiles/src/targets.rs:464`) | None. Reads only. | "Nothing in this module moves, copies, deletes or reinterprets user data" (`crates/profiles/src/library.rs:5`) |
| Save inventory | `inventory` / `inspect` (`crates/profiles/src/targets.rs:99`, `:163`) | None. Bounded, link-refusing scan. | `level.dat` presence check at `crates/profiles/src/targets.rs:139` |
| Shared profile lock and journal publish | `storage::open`, `import`, `recover_import`, `publish` (`crates/profiles/src/storage.rs:121`, `:206`, `:263`, `:350`) | Writes app-owned index/stage files under lock | Stage/sync/rename at `crates/profiles/src/storage.rs:243`; conservative recovery at `:285` |
| Installed-view lease | `prepare_instance_view`, `lease_installed_view` (`crates/vanilla/src/game/view.rs:187`, `:213`) | Cooperative lock on `view.lock` (`:229`) | Content lease row in [retention.md](retention.md#data-class-inventory) |
| World backup service | **Absent at `172d3bc`** | Planned: `world_backup.rs` using `WorldId` | CDESK-47 comment `12949` |
| Backup/restore UI | **Absent at `172d3bc`** | Planned: minimal "Create restore point" and restore chooser | Queued behind the service |

Related contract docs on this baseline include `docs/worlds.md` (CDESK-46
transfer contract) and `docs/storage-repair.md` (CDESK-51 repair/reclaim
contract). Their clauses are summarized here where relevant; line numbers from
those files are not claimed as `172d3bc` anchors unless listed in the anchor
index. `docs/discovery/library-modes-worlds.md:90` on this baseline lists
CDESK-46 as browse/transfer and CDESK-47 as backup/restore.

## Scope

**Agreed non-restoring initial slice**

- The reserved `world-backups-v1` root, its identity layout and manifest fields.
- `create`, `list` and `verify` semantics for immutable backup snapshots: publish
  a backup, report manifests/integrity, and re-check a backup without mutating
  the source save.
- Stage / fsync / rename / verify / quarantine / rollback discipline for backup
  publication, shared with world transfers where the code can be common.
- `create` safety preflight: refuse when the instance is archived/being removed
  or when a content lease or run cannot be ruled out; take no write into a live
  save.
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

## Reserved root and identity

The backup service owns one reserved root under the app-owned library/data root:

```
world-backups-v1/<instance UUID>/<SHA-256 of save directory>/<backup ID>/
```

- `<instance UUID>` is the backing instance; `<SHA-256 of save directory>` is the
  hex digest of the exact save directory name, so two instances with the same
  folder label never collide and no display label is reinterpreted as a path.
- `<backup ID>` is a fresh, unique identifier allocated with `create_new`
  semantics. A duplicate ID is a refusal, not an overwrite.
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

All operations are named operations called by the UI. No operation accepts a raw
source path; the world is named by `WorldId`, the instance by UUID, and the
service resolves paths itself. The agreed non-restoring initial slice covers
`create`, `list` and `verify`; `restore` and live-save lease/publish
coordination are described here as unresolved scope, not as shipped or agreed
initial implementation behavior.

| Operation | Input | Effect |
| --- | --- | --- |
| `create` | `WorldId`, optional custom label for the restore point | Publishes a new immutable backup and its manifest; source unchanged; the recorded display label uses the custom label when safe, otherwise the exact save directory name when safe, otherwise the fixed neutral fallback `World backup`; the exact save directory name remains private folder identity, not a display or public report default when unsafe |
| `list` | `WorldId` | Reads manifests and reports recorded display label, size, date, recorded version/loader and integrity state, including issues; public/shared output never exposes an unsafe canonical folder/relative name |
| `restore` | `WorldId`, backup ID, destination mode | **Unresolved live-save lease/restore scope.** Publishes a new save directory or an exact-match in-place replacement; backup never deleted |
| `verify` | backup ID or restore journal | Re-checks the published tree or backup against its manifest |

### `create`

The source is exactly `instances-v1/<instance UUID>/game/saves/<save directory>`.

1. **Plan.** Under the shared profile lock (`crates/profiles/src/storage.rs:121`),
   resolve and check the instance, `game` and `saves` as ordinary directories.
   Run the existing bounded inventory (`crates/profiles/src/targets.rs:99`): an
   absent saves directory is empty, an incomplete scan is a refusal, and
   `level.dat` is checked for presence as an ordinary file only
   (`crates/profiles/src/targets.rs:139`). Compute entry and byte counts; refuse
   over a bound.
2. **Preflight safety.** Refuse if the instance is archived or being removed
   (CDESK-31), or if a content lease or run cannot be ruled out (see
   [Safety invariants](#safety-invariants)). Take an exclusive per-instance
   mutation lease for the snapshot.
3. **Journal.** Record the operation id, instance, exact save directory,
   allocated backup ID, stage name and plan counts *before* writing content,
   following the `import` journal precedent at
   `crates/profiles/src/storage.rs:206`. Names and counts only; no absolute
   path, file list or secret.
4. **Stage.** Create a fresh dot-prefixed stage **under `world-backups-v1`**, on
   the same volume as the final backup, never inside `game/saves` or a live save.
   An existing reserved name is a refusal, not a reuse.
5. **Copy and hash.** Walk with `symlink_metadata` only. Copy ordinary files and
   directories, refuse links, Windows reparse points and special files, enforce
   the file and byte ceilings, and hash each file while copying. Never open a
   source file for write.
6. **fsync.** Sync every file, then every stage directory from deepest upward,
   then the stage itself (`crates/profiles/src/storage.rs:51`, `:243`).
7. **Verify the stage.** Recheck the tree against the plan and the digests, then
   write and sync the manifest, then fsync the stage directory so the manifest
   entry is durable before publish. A failure removes only the recorded stage.
8. **Publish.** Rename the stage to the final `BACKUP_ID` directory with a
   same-volume rename and sync the parent (`crates/profiles/src/storage.rs:350`).
   Clear the journal only after the published backup verifies.

A failed `create` leaves a stage only: no manifest is published and the source
is untouched. Cleanup is retryable and removes only journal-recorded names.

### `list`

`list` reads manifests for one `WorldId` and reports the recorded display label,
size, creation date, recorded version and loader, and an integrity state:
`verified`, `missing`, `damaged`/incomplete, `published-unverified`
(post-rename recovery), `unverified` (compatibility), or `lease-blocked`.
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

The backup service and the CDESK-46 transfer service may share one staging and
verification helper so the crash-safety code exists once, but the product
semantics stay separate: a transfer produces a second live world, while a
backup produces a restorable copy that is not listed as a world until a restore
publishes it. The discipline mirrors `stage_import`/`recover_import`
(`crates/profiles/src/storage.rs:243`, `:263`).

| Failure point | Recovery |
| --- | --- |
| Before the journal is published | Nothing written; no stage, no visible change |
| During stage, fsync, copy or hash | Remove only the recorded stage; source untouched |
| Duplicate ID, traversal/alias input, reparse point, over-limit or read-only source | Fail closed before any publish; no manifest |
| During the in-place rename sequence | Keep the journal; restore the `.pre-restore` tree if the staged tree is not valid |
| After publish, before receipt | Verify the published tree. If valid, finish the journal and report a completed operation. If the tree is published but cannot be verified, distinguish it as `published-unverified` (post-rename recovery): preserve the published backup and journal, report the issue, and delete no backup data |
| Damaged or inconsistent manifest/journal | Preserve everything and report; never guess which side is authoritative |

Rollback never deletes an unrecognized directory. Only exact journal-recorded
stage and `.pre-restore` names are removable, following the conservative rule at
`crates/profiles/src/storage.rs:285`. A lost result is resolved by reloading the
library before retrying, not by guessing.

## Safety invariants

| Invariant | Enforcement |
| --- | --- |
| Active lease/run refusal | Refuse `create` and `restore` when a content lease or running game/process tree may still use the save. Reuse the installed-view lease (`crates/vanilla/src/game/view.rs:213`, `:229`) and the per-instance run reservation ([session-reservation.md](session-reservation.md)). Never terminate a game or break a lock. This extends the retention rule at `docs/retention.md:58`. |
| Exclusive per-instance mutation | Hold an exclusive per-instance mutation lease for the snapshot and publish; serialize against profile/target writes through the shared lock (`crates/profiles/src/storage.rs:121`, `:350`). A lease that cannot be excluded refuses the operation. |
| No write into a live save | `create` only reads the source; all staging is under `world-backups-v1`. Restore stages outside `game/saves` and publishes by rename. |
| No link or reparse follow | `symlink_metadata` plus the shared `ordinary` predicate (`crates/profiles/src/storage.rs:18`, `:29`, `:40`) in enumeration, copy, verification and restore. Refuse links, junctions, reparse points and special files; see `docs/retention.md:59`. |
| Source and backup preservation | A failed create never touches the source; a failed restore leaves the original untouched; no flow deletes a backup. |
| Redaction | Local private records (manifests and journals) may retain canonical private identity needed for verification/restore: instance UUID, exact save directory name, and exact per-file relative paths. Those canonical names are not display text and may themselves resemble a path, credential or endpoint; recorded display text is checked only by the conservative marker heuristic under Manifest, which is not a general sanitizer. Public/shared outputs (reports, receipts, progress, errors, logs, accessibility text, and UI defaults) expose only safe fields: instance identity as permitted by existing policy, counts, dates, sizes, hashes/digests where appropriate, recorded version/loader, and the recorded display label. The local summary's instance UUID, exact creation time and directory-derived label remain local metadata and need a separate privacy decision before shared or off-device use. When a canonical folder/relative name is unsafe, public/shared outputs must use neutral redaction or the recorded display label and must never fall back to the unsafe canonical name; the unsafe case is refused or redacted without mutating, renaming, quarantining, or deleting the save/backup or destroying restore identity. See `docs/retention.md:61`. |
| No second identity | Reuse `WorldId` (`crates/profiles/src/library.rs:44`); do not invent a parallel world key or parse `level.dat`. |
| Platform honesty | Lease and lock behavior differs across Windows, Linux and macOS. No platform-specific claim is made until it is natively verified; see `docs/retention.md:62`. |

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
| List across restart | Manifests survive a reopen; size, date, version, loader and integrity are reported |
| Restore as copy | New world is byte-identical; original and backup untouched; new `WorldId` |
| Exact-match replace | In-place replace succeeds; injected failure leaves the original and the `.pre-restore` tree recoverable |
| `unverified` delta | Different version or loader is copy-only; in-place replace is refused |
| Pre-change prompt | Version edit with saves offers a backup; cancel and explicit no-backup paths do not mutate data |
| Failure per stage | Disk full, read-only source, locked file, partial copy and injected rename/verify failure leave a resolvable journal |
| Unsafe input | Missing/incomplete scan, corrupt manifest, duplicate ID, link/reparse, traversal or alias input is refused or isolated; no foreign file changes |
| Lease/run canary | A second instance or leased/running world is isolated; no cross-instance writes |
| Redaction | Private manifests retain identity, per-file paths and digests for verification. Local manifest summaries and UI omit those separate private fields and never fall back to an unsafe name. Logs and shared receipts use neutral redaction. The marker check is not a general sanitizer. |

The eventual Rust verification belongs in the backup service's own test module
and must run under `cargo test --locked -p carbon-profiles` (and
`-p carbon-vanilla` if the module lives there), with strict Clippy,
`cargo fmt --all -- --check`, focused GPUI tests, the design seed and six-target
Desktop CI. Those are obligations of the implementation slices, not claims of
this document. Native Linux desktop evidence remains host-gated and labelled
separately.

## Anchor index

All anchors re-verified at local `origin/main` `172d3bc75c1c792735ef8d64e8f32bc2eca3a6ba`.

| Anchor | What it establishes |
| --- | --- |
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
| `crates/profiles/src/storage.rs:350` | Bounded, synced, atomic `publish` |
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
git show 172d3bc:crates/profiles/src/storage.rs | sed -n '243,260p'
git grep -n "world-backups-v1" 172d3bc -- .
```

At this baseline the second command reports doc references to the reserved
`world-backups-v1` name (for example in `docs/storage-repair.md`); no
`world-backups-v1` implementation or app-owned runtime root exists in source.
