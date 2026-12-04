# Worlds and screenshots transfer contract

This document defines how Carbon Desktop browses instance-owned worlds and
screenshots, and how it copies, imports and exports a world without corrupting
user data. It is the Slice 4 docs deliverable for `CDESK-46` comment `13147`. It
is a **contract for implementation and review**, not a report that the operation
service exists.

Two layers are deliberately separate:

- a **read-only projection** of worlds that already ships in the profiles crate,
  plus the implemented metadata-only media inventory;
- a **transactional world-operation service** that does not exist yet and is
  specified here for Slices 1–3, with the browser UI queued behind `CDESK-60`
  and `CDESK-114`/`115` as Slice 5.

Anchors below were re-verified with `git show` against `origin/main` at
`16d802c0` (`docs(gpui): document primary launcher backend parity matrix
(CDESK-59) (#80)`). Comment `13147` states its plan against `e281acb5`; the
profile, target, storage and pack anchors cited there still resolve at
`16d802c0`, but line numbers moved in `crates/gpui-launcher/src/view.rs`, so no
UI line is cited here. Every code anchor in this document is the re-verified
one. `crates/profiles/src/world_ops.rs` is absent at `16d802c0`; the name is
used here as the planned owner of the mutation service, not as existing code.
`CDESK-47` is specified by [World backup and restore](world-backups.md) and
[Per-instance run lease and backup publication](world-backup-lease.md). Those
documents use their own `0ad4b79` code-anchor baseline; this document keeps
`16d802c0` and links to them by section, not line.

## Scope

**In scope**

- The passive world and screenshot inventory: which entries are listed, which
  fields reach the UI, and which bounds refuse a scan.
- The world operation surface: copy between instances, export to a user-chosen
  archive, import from a user-chosen archive, and a scoped reveal in the OS file
  manager.
- The publish discipline: stage, fsync, rename, verify, roll back.
- Conflict modes: reject, rename, confirmed replace.
- `level.dat` ordinary-file verification and the no-link/no-reparse invariant.
- Receipts, redaction, failure reporting and recovery.
- The boundary against backups/restore (`CDESK-47`) and direct launch
  (`CDESK-101`/`CDESK-106`).

**Out of scope**

- Any Rust, Cargo, CI or GPUI change. This slice is prose only.
- Direct world launch. `WorldLaunch::Unavailable`
  (`crates/profiles/src/library.rs:90`) stays until protected execution and
  confirmed world entry are qualified.
- Backup/restore compatibility policy, automatic pre-change backups and restore
  UX. `CDESK-47` owns those semantics; this document only shares the staging,
  verification and rollback vocabulary so the helper is designed once.
- Parsing `level.dat`, decoding region files, editing saves, chunk tools or map
  previews.
- Deleting worlds or screenshots, bulk operations, cross-machine or cloud sync,
  and modpack-aware migration.
- Profile-shaped archive interchange (`CDESK-45`).
- Rewriting profile records, target preferences or folder membership.

## Two layers and one owner

| Layer | Owner today | Mutation | Evidence |
| --- | --- | --- | --- |
| World projection | `carbon_profiles::world_library` (`crates/profiles/src/library.rs:196`) over `crate::targets::world_snapshot` (`crates/profiles/src/targets.rs:464`) | None. Reads only. | `docs/profiles.md` "Library mode and world projection" (`docs/profiles.md:54`) |
| Instance target inventory | `crate::targets::inventory` (`crates/profiles/src/targets.rs:99`) and `inspect` (`crates/profiles/src/targets.rs:163`) | None. Bounded scan. | Existing target chooser, `docs/instance-launch-targets.md` |
| Media inventory | `carbon_profiles::screenshot_inventory` (`crates/profiles/src/media.rs`) | None. Reads entry metadata only. | Implemented passive listing; see [Screenshot entries](#screenshot-entries) |
| World operations | None at `16d802c0`; planned `world_ops` module | Stage and publish under a journal | This document |
| Reveal in file manager | `carbon_profiles::open_game_folder` (`crates/profiles/src/folder.rs:18`) | Spawns the OS file manager; creates the game directory if absent | Existing **Open folder** action |
| Labels, folders, selections | `targets-<id>.json`, `personal/folders.json` | App-owned metadata only | `docs/instance-launch-targets.md`, `docs/library-folders.md` |

Rules that follow from the split:

1. Browsing never mutates. The projection acquires the profile snapshot, drops
   the lock, and walks save directories without opening `level.dat`
   (`crates/profiles/src/library.rs:196-205`, `:5`).
2. Only the operation service writes world bytes, and only into its own staging
   directory before a publish step.
3. The UI calls named operations. It never receives a path, a file handle or an
   archive handle. `docs/profiles.md` already requires the same shape for
   profiles: "It accepts no filesystem paths, JVM arguments or command strings."
4. A label is display text keyed by instance and directory
   (`crates/profiles/src/targets.rs:304-311`, `:377-408`). It never renames a
   directory, and it is never copied as part of world content.

## Inventory contract

### Locations

| Data | Location | Owner |
| --- | --- | --- |
| World | `instances-v1/<instance UUID>/game/saves/<directory>` | The backing profile |
| Screenshot | `instances-v1/<instance UUID>/game/screenshots/<file>` | The backing profile |
| World label | `personal/targets-<instance UUID>.json` | App-owned metadata |
| Library mode | `personal/library-mode.json` | App-owned metadata |
| Folders | `personal/folders.json` | App-owned metadata |

`game/` is player data and is preserved by default; see the instance player-data
row in [Data retention contract](retention.md). World operations treat it as
read-only input and as a publish destination, never as scratch space.

### World entries

A listed world is a **direct ordinary directory** directly under `game/saves`
that contains an **ordinary `level.dat` file**. The scan is the existing one: it
uses `symlink_metadata`, refuses links and Windows reparse points, and reports
an incomplete scan instead of guessing (`crates/profiles/src/targets.rs:99-175`).
The projected fields are unchanged from `LibraryWorld`
(`crates/profiles/src/library.rs:95-108`):

| Field | Meaning |
| --- | --- |
| `id` | `WorldId { instance, directory }` (`crates/profiles/src/library.rs:44-47`) — the exact save directory, not a label and not a path |
| `display_name` | The instance's launcher label when one exists, otherwise the directory name |
| `backing` | `Local`, `Imported`, `ServerBound`, or reserved `Managed` |
| `instance_name`, `version`, `loader` | From the backing profile record |
| `selected` | The backing instance's passive launch-target preference |
| `issue` | A scan limitation that does not by itself prove the save is missing |
| `launch` | `WorldLaunch::Unavailable` |

Duplicate display names stay distinct because identity is the directory.
Server-bound profiles are projected for inspection only and keep their restricted
join behaviour.

### Screenshot entries

Media is implemented by `screenshot_inventory` (`crates/profiles/src/media.rs`).
The contract is metadata-only and deliberately narrow:

| Field | Meaning |
| --- | --- |
| `instance` | The backing profile UUID |
| `file` | The exact direct child file name under `game/screenshots` |
| `display` | The presentation label: `file` with control, bidirectional and separator characters removed; a stable `Screenshot` label when nothing else remains |
| `bytes` | File length from `symlink_metadata` |
| `modified_ms` | Last modification time when the filesystem supplies it |
| `kind` | `MediaKind::Screenshot` |

- Only direct ordinary files with a case-insensitive `png` extension are listed,
  because that is what the game writes. Other ordinary entries are ignored
  without an error. Links, reparse points and special files produce a reported
  scan issue and are skipped, never followed. Child lookup or stat failures and
  enumeration denial also make the scan incomplete rather than complete or a hard
  error.
- An otherwise eligible direct ordinary PNG whose name cannot be represented as
  Unicode cannot be addressed by the DTO. The scan reports an incomplete issue
  instead of silently omitting it; the file is neither renamed nor read.
- The filename is not validated as a display label. It reaches the UI as data,
  never as a path, and any control or bidirectional formatting characters are
  stripped for display only; the underlying `file` is preserved so the entry
  stays addressable. The UI renders `display`, not the raw name.
- No image is decoded and no thumbnail cache is written in this slice. Pixel
  dimensions, capture date and in-game coordinates are not claimed because
  reading them would require decoding or parsing the PNG.
- The media DTO carries no absolute path, no instance root and no account or
  server identifier. A reveal or copy-out request names the instance and file,
  and the service resolves the path itself.

Path resolution is deliberately stricter than the leaf scan. `instances-v1`, the
instance directory and `game` must each be an ordinary directory. A missing
component is an empty complete list, the same as an absent `screenshots` folder.
An existing parent component whose stat/type check fails or shows it is linked,
a reparse point or otherwise not an ordinary directory is refused as an error,
because the result cannot be attributed to the requested instance. By contrast,
when game metadata is accessible but checking the `screenshots` child or its
entries fails with a stat/type failure, ambiguous permission or child
lookup/enumeration denial, the scan reports an incomplete list: entries that did
pass are reported and nothing is followed. The implementation uses the existing
`storage::ordinary_directory` distinction between absent and not-ordinary; it
does not introduce a second parent-chain resolver.

### Bounds

Bounds are refusals, not truncations. An over-limit library reports an issue and
the affected action stays unavailable; it never lists a partial world as
complete.

| Limit | Value | Status |
| --- | --- | --- |
| Save directory entries per instance | 4,096 (`MAX_WORLD_ENTRIES`, `crates/profiles/src/targets.rs:15`) | Existing |
| Screenshot entries per instance | 4,096 (`MAX_SCREENSHOT_ENTRIES`, `crates/profiles/src/media.rs`) | Implemented |
| Entries in one world transfer or archive | 4,096 | Proposed; matches the save-entry bound |
| Bytes in one world file | 1 GiB | Proposed |
| Total bytes in one world transfer | 8 GiB | Proposed |
| Total bytes of one screenshot | 64 MiB (`MAX_SCREENSHOT_BYTES`, `crates/profiles/src/media.rs`) | Implemented |
| Total screenshot bytes per instance | 2 GiB (`MAX_SCREENSHOT_TOTAL_BYTES`, `crates/profiles/src/media.rs`) | Implemented |
| Archive bytes on disk | 8 GiB | Proposed |
| Expanded archive bytes | 16 GiB | Proposed |

The proposed values exist so the first implementation has reviewable numbers.
They are chosen above observed vanilla save sizes and below the point where a
copy, a hash pass or a progress meter becomes unusable on a low-end laptop.
Changing one is a contract change and needs its own review.

### Ordering and presentation

Worlds sort by case-insensitive display name, then instance name, then `WorldId`
(`crates/profiles/src/library.rs:247-253`). Media sorts by the raw `file` name;
the UI renders `display` while `file` remains the addressable identity. Both
lists are stable across refresh. A scan issue is shown once per instance and
does not hide the entries that did pass the checks.

## Operations

Planned surface, all in the operation service. Names are illustrative until
Slice 1 lands; the semantics are normative.

| Operation | Input | Effect |
| --- | --- | --- |
| `copy` | source `WorldRef`, destination instance, conflict mode, optional new label | Publishes an independent world directory in the destination instance |
| `export` | source `WorldRef`, user-chosen archive path | Writes a world-shaped archive; source unchanged |
| `import` | user-chosen archive path, destination instance, conflict mode, optional new label | Publishes an independent world directory in the destination instance |
| `reveal` | `WorldRef` or media entry | Opens the containing folder in the OS file manager |
| `verify` | transfer journal or receipt | Re-checks the published destination |

`WorldRef` aliases the existing `WorldId`. No operation accepts a raw path from
the UI; the destination instance is identified by UUID, the source world by
`WorldId`, and the archive by a path produced by the OS file picker. World
operations never touch `game-files-v1`, the shared immutable game content, and
never delete or dedupe it.

### Stage, fsync, rename, verify, roll back

Every publishing operation follows the same sequence. It mirrors the reviewed
pack-import precedent in `crates/profiles/src/storage.rs:243-260` (create the
stage, populate, write and sync the completion marker, sync the stage directory,
rename) and its recovery in `:263-322`.

1. **Plan.** Under the shared profile lock, resolve the profile, the instance
   directory, `game`, and `game/saves`. Refuse if any component is not an
   ordinary directory. Enumerate the source with the inventory rules and compute
   the plan: entry count, per-file bytes, total bytes. Refuse over a bound.
2. **Preflight the destination.** Refuse if the destination instance is
   archived, being removed (`CDESK-31` lifecycle state), or running or leased.
   Apply the conflict mode against the destination name; `reject` stops here
   before any write.
3. **Journal.** Publish a transfer record before writing content, so an
   interrupted operation is recoverable rather than ambiguous. The record names
   the operation id, the stage name, the destination directory, the replaced
   directory when applicable, the mode, and the plan counts. It contains names
   and counts, never an absolute path or a source file list.
4. **Stage.** Create a fresh dot-prefixed stage directory with `create_new`
   semantics **under the destination instance root**, not under `game/saves` and
   not inside any live save directory — for example
   `instances-v1/<dest>/.world-stage-<operation id>`. It is on the same
   filesystem as the destination, so the later rename cannot degrade into a copy
   and cannot fail with a cross-device error. An existing reserved name is a
   refusal, not a reuse.
5. **Copy the bytes.** Walk the source with `symlink_metadata` only. Refuse any
   link, reparse point or special file. Create each file with `create_new` under
   the stage, copy exactly the planned length, and refuse a short or over-long
   result. No file is opened for write in the source tree.
6. **fsync.** Sync every file, then every directory in the stage from the
   deepest upward, then the stage directory itself. This matches the fsync
   discipline in `crates/pack/src/lib.rs:415-430` and
   `crates/profiles/src/storage.rs:51-57`.
7. **Verify the stage.** Re-run the structural checks on the stage: ordinary
   directory, ordinary `level.dat`, planned entry and byte counts, no links. A
   failure removes only the recorded stage.
8. **Publish.** For `reject` and `rename`, rename the staged world directory to
   `game/saves/<final name>`. For `confirmed-replace`, first rename the existing
   world directory to a journal-recorded quarantine name beside the stage, then
   rename the staged directory into place. Sync `game/saves` and the instance
   directory afterwards.
9. **Verify the destination.** Re-check the published path, not the stage:
   ordinary directory, ordinary `level.dat`, counts, no links. A published path
   can still be wrong if an external actor changed the tree between steps.
10. **Receipt and cleanup.** Return a receipt, remove the quarantine directory,
    and clear the journal. Every cleanup step is itself synced.

Rollback:

| Failure point | Recovery |
| --- | --- |
| Before the journal is published | Nothing was written; there is no stage and no visible change |
| After staging, before publish | Remove the recorded stage; the destination is untouched |
| During the replace rename sequence | Complete the sequence if the staged directory is still present and the destination is absent, otherwise restore the quarantined directory |
| After publish, before the receipt | Verify the destination; if it is valid, finish the journal and return a receipt describing a completed transfer |
| Unreadable, damaged or inconsistent journal | Preserve everything and report. Never guess which side is authoritative |

A rollback never deletes an unrecognized directory. Only the exact stage and
quarantine names recorded in the journal are removable, following the same
conservative rule as `recover_import`
(`crates/profiles/src/storage.rs:285-300`). If a result is lost, the UI reloads
the library before retrying, consistent with the profile contract.

### Conflict modes

The destination is `game/saves/<final name>`. A conflict exists when that
directory is already present, compared case-insensitively on Windows so `Home`
and `home` collide.

| Mode | Behaviour | User-visible requirement |
| --- | --- | --- |
| `reject` | Default. Stop before any write and report the conflicting name. | The confirmation offers the other two modes; nothing is written silently |
| `rename` | Choose a new directory name derived from the source directory, for example `Home (2)`, and publish there | The confirmation shows the exact resulting directory name before the copy |
| `confirmed-replace` | Replace the existing world contents at the same directory name, with the previous directory quarantined until the new one verifies | The confirmation names the destination instance, the exact directory, the existing byte count and the incoming byte count, and states that the existing world contents will be replaced |

Rules:

- `reject` is the default for every entry point, including import. There is no
  mode that silently overwrites.
- A rename candidate must pass the same path checks as an archive entry: no
  device names, no trailing dot or space, no control characters, no reserved
  separators, bounded length (`crates/pack/src/lib.rs:57-82`). It is generated
  from the validated source directory name, not from a display label, so a label
  containing separators can never influence a directory name.
- Replacement is directory-granular. The service does not merge files, keep a
  union of regions, or rewrite `level.dat`.
- Labels and folders are keyed by `{instance, directory}`. A copy or rename
  therefore starts unlabelled in the destination and joins no folder. A
  confirmed replace keeps the destination's existing label and folder membership
  for that directory name, because the metadata describes the directory, not the
  content; the confirmation must say so, and the receipt must repeat it. No
  operation rewrites `folders.json` or `targets-<id>.json`. Whether a transfer
  should offer an explicit, confirmed label remap is an open owner decision.
- The source's selection and labels are untouched by every mode.

### Archive import and export

A world archive is **world-shaped**: one world directory at the root, containing
`level.dat`. It is not a profile or modpack archive, and it does not reuse the
`modrinth.index.json` contract (`crates/pack/src/lib.rs:16`).

Export:

- Writes only ordinary directory entries and ordinary files from the plan. A
  link, reparse point or special file is a refusal, not a skipped entry.
- Uses one root directory name derived from the world's directory, then the
  same relative structure.
- Writes to a user-chosen path through a stage-then-rename sequence in the
  archive's own directory, so an interrupted export never leaves a
  half-written archive under the final name. The source world is opened
  read-only and never modified.
- Enforces the archive bounds during writing, not after.

Import:

- Applies every archive guard before the first write, mirroring the existing pack
  guards (`crates/pack/src/lib.rs:13-15`, `:57-82`) and their traversal tests
  (`:559-593`):
  - reject `..` components, absolute paths, drive letters, UNC prefixes and
    mixed separators;
  - reject Windows device names, trailing dots or spaces, and control
    characters;
  - reject duplicate entries and case-insensitive collisions;
  - reject encrypted entries, entries whose uncompressed size disagrees with the
    declared size, and an archive that exceeds an entry, total or expansion
    bound;
  - reject a root that is missing `level.dat` or that contains a second
    top-level world directory.
- Extracts into the stage with `create_new`, copying exactly the declared length
  and refusing a short read. Never extracts through a link.
- Publishes with the same stage, fsync, rename and verify steps as a copy, so the
  conflict modes and rollback table above apply unchanged.
- Does not trust the archive's own metadata beyond its bytes: no author, server
  address or display name from the archive reaches the UI or the receipt.

A round trip of a synthetic fixture must preserve relative paths, file bytes and
counts. Archive work that changes profile records or pack contents belongs to
`CDESK-45`, not here.

### Reveal

Reveal uses the existing trusted path seam rather than a new process path. Today
`open_game_folder` resolves `instances-v1/<id>/game` under the library lock and
reveals it (`crates/profiles/src/folder.rs:5-21`). A world- or media-scoped
reveal is a planned extension in the same module:

- it takes the instance UUID and the exact directory or file name;
- it re-reads the instance from the profile index and validates the name as one
  direct child, so `..`, separators, device names and absolute forms are refused
  even though the UI never sends a path;
- it requires the entry to already exist as an ordinary directory or file, and
  must **not** create it — the current game-folder helper creates missing
  directories (`crates/profiles/src/folder.rs:11-13`), which is correct for a
  game folder the launcher owns and wrong for a world that may have been removed;
- it reveals the containing folder, not a shell-open of the entry itself, so no
  file association runs on a player file.

## Verification, receipts and redaction

`verify` is evidence, not decoration. It runs on the published destination after
the rename and records what it observed.

Checks:

1. The destination is an **ordinary directory** — no link, no Windows reparse
   point (`crates/profiles/src/storage.rs:18-27`, `:40-49`).
2. `level.dat` exists and is an **ordinary file**. Presence is the only check;
   the file is not parsed, and its bytes are not trusted as identity.
3. Every parent from `instances-v1` down to the world directory is an ordinary
   directory.
4. Entry count and total bytes match the plan; no entry is a link or special
   file.
5. The source world is unchanged: same entry count and byte count as the plan
   snapshot, and the copy never wrote to it.
6. The copied directory yields a **new** `WorldId` in the destination instance,
   and the source keeps its own.

A receipt carries only:

- the operation kind and the operation id;
- the source instance name and directory name, and the destination instance
  name and final directory name;
- counts and total bytes for planned, copied and verified;
- the conflict mode applied and whether an existing directory was replaced;
- the verification result per check.

A receipt never carries an absolute path, a drive letter, a UNC path, an account
identifier, a server address, a token, or a full file list. Progress text,
accessibility labels and error strings follow the same rule. Instance and world
names are user-authored display text and are the only path-like data allowed.

Verification does **not** prove the save is loadable. It proves the destination
is a complete, ordinary, structurally valid world directory. Version
compatibility, downgrade safety and the ability of a game to open the save are
separate: Carbon does not parse `level.dat`, so the instance's pinned Minecraft
version is not evidence about the save's data version. `CDESK-47` owns
compatibility and restore; `CDESK-101`/`CDESK-106` own launch.

The preview boundary is unchanged. `WorldPreviews::record_confirmed_entry`
(`crates/profiles/src/world_preview.rs:67`) still requires a confirmed in-game
entry, so a copied world shows no map, no thumbnail and no visit until the user
actually enters it.

## Safety invariants

| Invariant | Enforcement |
| --- | --- |
| No link or reparse follow | `symlink_metadata` plus the shared `ordinary` predicate (`crates/profiles/src/storage.rs:18-27`) in enumeration, copy, verification and extraction |
| No write into a live save | All staging is under the destination instance root outside `game/saves`; publish is a rename |
| Path containment | Every archive entry is rejected before writing if it is absolute, drive-qualified, UNC, contains `..`, is a device name, or collides case-insensitively |
| Bounds are refusals | Entry, per-file, total and expansion limits are checked before and during the write; over-limit never truncates |
| Running or leased instance | Transfer refuses when the source or destination instance is running or holds the per-instance lease. Use the exclusive `instance.lock` in [Per-instance run lease and backup publication](world-backup-lease.md); `view.lock` (`crates/vanilla/src/game/view.rs:213-236`, `:387-399`) only protects content. A busy lock is `lease-blocked`; a `run.json` record whose membership and drain cannot be proven is `recovery-required`, not `lease-blocked`. The sample reservation is a pattern, not a production lease. |
| Shared content untouched | `game-files-v1` is never written, deduped or deleted by a world operation; see the shared-object row in [Data retention contract](retention.md) |
| Folder and label integrity | No transfer writes `folders.json` or `targets-<id>.json`; folder membership and preferences survive copy, rename and replace |
| Redaction | Receipts, errors, progress and accessibility text name instances, directories and counts only |
| Conservative recovery | Only journal-recorded stage and quarantine names are removable; unrecognized data is preserved and reported |

Concurrency: a transfer that touches one instance takes that `instance.lock`
first, then the shared profile lock while planning, journaling and publishing,
and is serialized against profile and target writes
(`crates/profiles/src/storage.rs:121`, `:350`). A transfer between two instances
takes both instance locks in ascending instance-UUID order before the profile
lock and releases them in reverse; it never holds the higher UUID while waiting
for the lower one. No path holds the profile lock while waiting for an instance
lock. The same lock discipline already covers a multi-megabyte pack import, so a
large copy blocking a library write is a known cost, not a new class of stall.
If measurement shows the copy itself must run outside the lock, the publish step
must revalidate the plan immediately before the rename; that change needs its own
review because it widens the window between plan and publish.

## Separation from adjacent work

| Ticket | Owns | This contract must not claim |
| --- | --- | --- |
| `CDESK-47` backup and restore | Pre-change compatibility policy, automatic or scheduled backups, restore of an older save, version-down rules | That a transfer is a backup, that a receipt is a restore point, or that a copied world will still open after a game-version change |
| `CDESK-101`/`CDESK-106` direct launch | Protected execution, Quick Play world argument, confirmed world entry | That browse or transfer implies launch, or that a verified world directory is a successful launch |
| `CDESK-31` instance lifecycle | Archive and removal states of an instance | That transfer is allowed on an archived or removing instance |
| `CDESK-45` profile/pack archive export | Profile-shaped and modpack-shaped interchange | That a world archive is a modpack or profile archive |
| `CDESK-32` selective clone | Copying selected instance data when cloning a profile | That cloning a profile copies saves; it does not, and a world copy is explicit |
| `CDESK-48` retention | Data classes, preservation on uninstall and reinstall, deletion modes | That this service deletes anything, or that transfer changes retention |
| `CDESK-60`, `CDESK-114`/`115` | Library rail/detail placement, shell and command bar | Any layout or rail position in this document |

Backups and transfers may share one staging and verification helper so the
crash-safety code exists once, but the product semantics stay separate. A
transfer produces a second live world; a backup produces a restorable copy that
is not listed as a world until a restore publishes it.

## Browse and transfer UI contract (queued)

Slice 5 is queued behind the shell and library layout work. The contract it must
satisfy:

- **Action availability.** Browse, reveal, copy and export are available for a
  projected world with no scan issue. Import is available when the destination
  instance is not archived or removing. Actions are unavailable, with a stated
  reason, for a world with a scan issue, a locked target inventory, or a running
  or leased destination instance. Launch is always unavailable and labeled so.
- **Confirmation.** A transfer confirmation names source instance, source world,
  destination instance, final directory name, conflict mode, and byte counts. A
  confirmed replace additionally states that existing contents will be replaced
  and that the existing label and folder membership for that directory name will
  now describe the new contents.
- **Progress and cancel.** Progress shows counts and bytes, not absolute paths.
  Cancel stops before publish and removes only the recorded stage; once the
  publish rename has started, cancel reports that the transfer is completing
  rather than pretending to abort it.
- **Keyboard and assistive technology.** Every action is reachable and operable
  without a pointer, focus returns to the originating row, and status and error
  text is announced through the existing accessibility surface. Error strings
  are redacted by the backend, not by the view.
- **Narrow windows.** Long world names, duplicate names and instance names are
  distinguishable by showing the instance and the list position, matching the
  existing target chooser.

## Failure and recovery

| Situation | State after | What the user sees |
| --- | --- | --- |
| Conflict under `reject` | Untouched | The conflicting name and the mode choice |
| Bound exceeded | Untouched | The bound that was exceeded, with the observed value |
| Source changed during the copy | Stage removed | "The world changed while it was being copied. Refresh and retry." |
| Link, reparse point or special file found | Stage removed | The entry that was refused, without its absolute path |
| Disk full or write error mid-stage | Stage removed | A copy failure; the destination is untouched |
| Publish rename fails | Stage or quarantine retained as the journal records | A transfer failure that names the retained stage |
| Verification fails after publish | Published directory and journal retained | A verification failure; nothing is silently deleted |
| Result lost after publish | Journal retained until verified | Reload the library; the receipt is reconstructed only from a completed verification |
| Unreadable or inconsistent journal | Everything preserved | "An interrupted transfer could not be resolved. Preserve the library and reload." |

Deleting a world or a screenshot is not part of this contract. The ticket's open
question about screenshot scope is answered conservatively for the first slice:
browse plus copy-out, no delete.

## Synthetic test matrix (planned)

Every case uses disposable libraries and synthetic bytes. No real world, account,
server or gameplay process participates.

| Case | Assertion |
| --- | --- |
| Enumeration | Worlds and screenshots listed from a synthetic tree; symlinks, reparse points and special files skipped with a reported issue |
| Incomplete scan | A missing saves directory yields an empty list, not an error; an unreadable one yields an issue |
| Copy to a second instance | Bytes preserved, new independent `WorldId`, source unchanged, receipt counts correct |
| `reject` | Destination untouched, no stage left behind |
| `rename` | New directory published with a checked name; existing directory untouched |
| `confirmed-replace` | Atomic publish, quarantine removed after verification, injected failure restores the previous directory |
| Injected failure per step | Failure at stage, fsync, rename and verify leaves either the old state or a resolvable journal |
| Archive traversal | `..`, absolute, drive-letter, UNC, device-name, duplicate and case-collision fixtures rejected before any write |
| Archive round trip | Valid fixture exports and imports with identical relative paths, bytes and counts |
| Bounds | Over-count and oversize fixtures refused with explicit reasons; no partial publish |
| `level.dat` missing | Verification fails and the published directory is retained for inspection, not silently accepted |
| Leased or running instance | Operation refused, no writes, no journal |
| Folder and label integrity | Membership, labels and target preferences unchanged after copy, except the documented absence of a destination label |
| Redaction | Receipts, errors and progress contain no absolute path, account identifier, address or token |
| UI | Availability, confirmation text, progress, cancel boundary, error redaction and keyboard-only flow |

The eventual Rust verification belongs in the fused operation module's test
module, alongside the profiles suite, and must run under the
`cargo test --locked -p carbon-profiles` command already documented in
`docs/profiles.md`. This slice runs no Cargo command and supplies no test
result.

## Open owner decisions

These are carried from `CDESK-46` comment `13147` and are not decided here:

1. Screenshot scope in the first slice: view and copy-out only, or also delete.
   This document assumes view and copy-out only.
2. Replace semantics: allow in-place replacement of an existing world, or
   restrict the first release to `reject` and `rename`. This document specifies
   all three modes and defaults to `reject`.
3. Whether a transfer records an automatic label or folder remap for the new
   world, or leaves it unlabelled and unfiled. This document assumes the
   conservative default: unlabelled and unfiled, with any remap an explicit,
   confirmed action.

## Anchor index

All line numbers verified at `origin/main` `16d802c0`.

| Anchor | What it establishes |
| --- | --- |
| `crates/profiles/src/library.rs:5` | The projection moves, copies and deletes nothing |
| `crates/profiles/src/library.rs:44` | `WorldId { instance, directory }` |
| `crates/profiles/src/library.rs:90` | `WorldLaunch::Unavailable` |
| `crates/profiles/src/library.rs:95` | `LibraryWorld` fields |
| `crates/profiles/src/library.rs:196` | `world_library` passive scan |
| `crates/profiles/src/library.rs:247` | Deterministic world ordering |
| `crates/profiles/src/targets.rs:15` | `MAX_WORLD_ENTRIES = 4096` |
| `crates/profiles/src/targets.rs:99` | Bounded save inventory |
| `crates/profiles/src/targets.rs:163` | `inspect` uses `symlink_metadata`, refuses non-ordinary entries |
| `crates/profiles/src/targets.rs:304` | Labels override display name only |
| `crates/profiles/src/targets.rs:377` | Label action, never a directory rename |
| `crates/profiles/src/targets.rs:464` | `world_snapshot` for world-first presentation |
| `crates/profiles/src/targets.rs:476` | `instance_targets` entry point |
| `crates/profiles/src/storage.rs:18` | `ordinary`: no symlink, no Windows reparse point |
| `crates/profiles/src/storage.rs:40` | `ordinary_directory` |
| `crates/profiles/src/storage.rs:51` | `sync_directory` |
| `crates/profiles/src/storage.rs:121` | `open` acquires the shared writer lock |
| `crates/profiles/src/storage.rs:243` | Stage, sync, rename publish sequence |
| `crates/profiles/src/storage.rs:263` | `recover_import` journal recovery |
| `crates/profiles/src/storage.rs:350` | `publish`: bounded, synced, renamed |
| `crates/profiles/src/folder.rs:18` | Existing reveal seam for the game folder |
| `crates/profiles/src/world_preview.rs:67` | Preview requires a confirmed entry |
| `crates/pack/src/lib.rs:13` | Archive entry, index and size bounds |
| `crates/pack/src/lib.rs:57` | Archive path and device-name validation |
| `crates/pack/src/lib.rs:415` | Per-file and per-directory fsync during extraction |
| `crates/pack/src/lib.rs:559` | Traversal and ambiguous-path rejection tests |
| `crates/vanilla/src/game/view.rs:213` | Installed-view lease |
| `crates/vanilla/src/game/view.rs:387` | Exclusive preparation lock and its refusal message |
| `docs/profiles.md:54` | The read-only projection claim this service will later follow |
| `docs/discovery/README.md:35` | L10 keep, inspect and recover worlds and media |
| `docs/retention.md:14` | Instance player data, including screenshots, is preserved by default |

Re-verify an anchor before relying on it:

```sh
git show 16d802c0:crates/profiles/src/library.rs | sed -n '190,200p'
git grep -n "MAX_WORLD_ENTRIES" 16d802c0 -- crates/profiles/src/targets.rs
```

## Follow-up edits this slice does not make

Comment `13147` also asks the docs slice to update the read-only claim at
`docs/profiles.md:54-57` to point at the new service and to note the L10 workflow
at `docs/discovery/README.md:35`. Both edits are deferred here:

- `docs/profiles.md:54-57` still describes the shipped behaviour correctly: the
  projection is read-only and mutation "remain[s] blocked until protected launch,
  confirmed world entry and a transactional world-operation service are
  independently qualified." Changing that sentence before the service exists
  would claim a capability the crate does not have.
- The L10 row in `docs/discovery/README.md` is a reference comparison with a
  discovery status, not a Carbon service pointer. It should link this document
  when the operation slices land, not while it is a contract.

Those two edits belong to the slice that introduces `world_ops`, so the claim
changes only when the code exists. Until then this document is the forward
reference and `docs/profiles.md` remains the accurate description of shipped
behaviour.
