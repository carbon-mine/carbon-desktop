<!-- SPDX-License-Identifier: MPL-2.0 -->

# Per-instance run lease and backup publication

This document is the CDESK-47 prerequisite design for the writable world-backup
service. It defines the smallest shared per-instance lease that a backup, a game
run and a future restore can agree on, the run record that makes an
interrupted run fail closed, and a publish sequence that does not depend on a
portable directory no-replace rename. It is a **contract and design note**, not
an implementation report. No Rust, Cargo, CI, GPUI or test change is part of this
slice.

Anchors were re-verified with `git show` against public `main` `0ad4b79`
(`CDESK-47: define bounded private world backup manifests (#223)`). At that base
`crates/profiles/src/world_backup.rs` contains manifest, bound, validation and
display types only: its module contract says it "never reads, creates, copies,
publishes, lists or restores a backup or save directory, and it takes no lock"
(`crates/profiles/src/world_backup.rs:5-8`), and no `world-backups-v1` runtime
root exists. The service, its lease and its publisher are all absent.

Code anchors below are at `0ad4b79`, the same CDESK-47 baseline now stated in
[docs/world-backups.md](world-backups.md). `docs/worlds.md` keeps its own
CDESK-46 baseline (`16d802c0`) and refers to this document by section, not line.
Companion references in all three documents are by section; no companion line
number is an anchor for this contract.

Related contracts: [World backup and restore](world-backups.md),
[Worlds and screenshots transfer](worlds.md),
[Repair and reclaim](storage-repair.md),
[Protected sample run reservation](session-reservation.md),
[Protected Windows instance state](windows-private-state.md),
[Data retention](retention.md), [Local fixture storage](storage.md),
[Personal vanilla profiles](profiles.md).

## What already exists

| Primitive | Key and path | Mode | Covers | Does not cover |
| --- | --- | --- | --- | --- |
| Shared profile lock | `personal/profiles.lock` (`crates/profiles/src/storage.rs:12`, `:121`) | Exclusive writer, shared reader | `profiles.json`, Java choices and sidecar writes | Any single instance, `game/`, or run admission |
| Installed-view lease | `instances-v1/<instance>/view.lock` (`crates/vanilla/src/game/view.rs:213`, `:229`) | Shared for a launch/reader, exclusive for content materialization (`:387`) | The replaceable `content/` tree | `game/`, saves, or a second run of the same instance |
| Protected state lease | `instances-v1/<instance>/.protected-state-host-v1/lease.lock` (`crates/session/src/windows_state.rs:90`, `:130`) | Exclusive | Windows x64 NTFS `protected-state-v1` and its run journal | `game/`; it deliberately keeps `game/` a read-denied canary. Windows x64 only and unwired |
| Sample run reservation | `sample-sessions/<instance>/sample.lock` (`crates/session/src/reservation.rs:20`, `:28`) | Exclusive | The disposable Windows Java fixture and its `pending-run-v2` record | Production instances, `instances-v1`, Linux or macOS |
| App-wide runtime lease | `java-<major>.lock` (`crates/runtime/src/storage.rs:127`) | Shared launch, exclusive install | One managed JDK generation | Any instance or save |
| File publish | stage `create_new`, sync, `rename`, then sync the parent (`crates/profiles/src/storage.rs:350-374`) | Cooperative | One index file | Directory identity and power-loss durability; Windows directory sync is a no-op (`:51`) |
| Directory publish | `fs::rename(stage, destination)` in pack import (`storage.rs:250`), view activation (`view.rs:533-542`) and runtime generations (`crates/runtime/src/lib.rs:356-366`) | Cooperative, under a writer lock | Replacing a known destination | A no-replace claim; all three rely on the destination being absent or already owned |

`crates/vanilla/src/game/view.rs:155` states the installed-view boundary
directly: "The private view lock protects content. It does not reserve other
stores for launch." The earlier `docs/world-backups.md` preflight reused that
lease for backups and asked for an exclusive per-instance mutation lease
without defining where it lives. The mutation-lease sentence is the real
prerequisite; the installed-view reuse is a category error. This document
replaces both, and the companion wording in `docs/world-backups.md` now points
here instead of to `view.lock`.

## Findings

**F1 — `view.lock` cannot be the run/save lease.** It is shared while a launch
reads `content/`, so two runs of one instance can hold it at once. It is
exclusive only while replacing app-owned content. It is not taken by anything
that writes `game/saves`, and `PreparedInstanceView` never claims save
exclusivity. Reusing it would either forbid two legitimate content readers or
claim a save exclusion the lock does not provide.

**F2 — `StateLease` is a real per-instance exclusive lease, but not this one.**
It is Windows x64 only, it owns `protected-state-v1` rather than `game/`, and its
own contract requires an external supervisor to prove positive membership and
drain of the exact run's boundary before retirement
(`crates/session/src/windows_state.rs:183-267`;
`docs/windows-private-state.md:5`, `:11`). Its directory is deliberately separate
from `game/`; during the lease the adjacent `game/` directory is a read-denied
canary (`docs/windows-private-state.md:29`). It is the right shape, the wrong
scope and one platform.

**F3 — the sample reservation is the right protocol, the wrong namespace.** It
holds an exclusive per-instance lock for the whole run, publishes a no-replace
record before process creation, and retires the record only after a named-job
drain observation (`crates/session/src/reservation.rs:28-87`;
`docs/session-reservation.md:3-13`). It is Windows x64 fixture code under
`sample-sessions/`, and `docs/session-reservation.md:21` says it is not a
production game runner. Its pattern transfers; its paths, job names and payload
do not.

**F4 — `std::fs::rename` is not a portable directory no-replace.** POSIX
`rename(2)` atomically replaces an existing **empty** destination directory.
Rust's Windows implementation uses `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING`,
a flag documented as not applicable when either name is a directory, so an
existing destination directory fails instead. The same call therefore silently
replaces an empty directory on Linux/macOS and refuses on Windows, with different
error kinds. `create_new` is file-only, and `tempfile::persist_noclobber` is
file-only as well (the sample uses it for the record, not for a tree,
`reservation.rs:50-57`). The only portable directory no-replace operation in
`std` is `create_dir`, because `mkdir` fails with `EEXIST` on every supported
platform and never replaces.

### No-replace vocabulary

"No-replace" is used narrowly here. It means an operation that fails when the
destination already exists and never substitutes its contents: `create_dir` for
the leaf directory reservation, and a genuine no-clobber file primitive such as
`create_new` or `tempfile::NamedTempFile::persist_noclobber` for a file that is
being created as a new object. An atomic file publish that renames over an
existing file is a *replace*, not a no-replace operation; it is safe only where
the target is proven absent or already owned. A directory reservation is the
only no-replace step in `create`; the journal, run record and manifest commit use
file no-clobber primitives.

`persist_noclobber` is a file no-clobber name creation, not a portable
atomic-and-durable publish. In the locked `tempfile` 3.27, Linux uses
`renameat2(RENAME_NOREPLACE)` and macOS uses the equivalent
`renameatx_np(RENAME_EXCL)` where the kernel and filesystem support it; otherwise
it falls back to `link` + `unlink`. Windows uses `MoveFileExW` without replace.
No-replace is the guaranteed property. On Unix, durability requires a
successful parent-directory sync, and a filesystem that does not honor directory
fsync has no proven durability here. No reviewed Windows primitive proves that
the name binding survives power loss. These are process-crash semantics, not a
power-loss guarantee.

**F5 — no "a game may still be running" record exists for `game/`.**
`view.lock` is released when its process exits, but the game is a child; a
launcher crash can release the lock while the tree survives. `StateLease` is
unwired. The sample record covers only `sample-sessions`. A backup that inferred
safety from a free lock would be exactly the fake lease this design must avoid.

**F6 — the earlier `create` publish step was unsound.**
The previous `create` step in `docs/world-backups.md` renamed the stage to the
final `BACKUP_ID` directory and called that a same-volume rename. On Linux/macOS
it can replace a previously reserved empty directory; on Windows it cannot. It
also has no portable way to prove the destination was absent. The first
writable slice does not need that rename at all; the companion `create` wording
now reserves the final directory and commits with a manifest.

**F7 — a missing boundary is not membership evidence.** The sample's recovery
observation returns "empty" when the named job is absent
(`crates/session/src/windows/sandbox/job.rs:322-334`), which is the same result
as a run whose boundary was never created. Absence is acceptable only because
admission creates the boundary before process creation, starts the root suspended
with creation-time membership of that exact boundary (the sample uses
`PROC_THREAD_ATTRIBUTE_JOB_LIST`), and verifies `IsProcessInJob` before resume
(`crates/session/src/windows/sandbox.rs:404-455`). That construction leaves no
window in which the root can run outside the boundary: if the boundary was never
created, no payload exists; if it was created, kill-on-owner-loss destroys it and
its members. The witness kind certifies the construction; a record from an
unknown or older kind fences. A recovery rule that reads absence without that
chain would treat a failed admission as a clean run. Retirement therefore
requires positive membership and drain of the same boundary.

## The lease

### Identity

The lease key is `(library root, instance UUID)`. The root is supplied by the
trusted shell and never by the UI. The instance UUID is the existing
`Profile.id` (`crates/profiles/src/lib.rs:90`) and the same UUID used by
`WorldId { instance, directory }` (`crates/profiles/src/library.rs:44`); no
second instance or world identity is introduced. Names, display labels and save
directory names never select the lock.

Files, all at the instance root and all app-owned metadata:

| File | Purpose | Lifetime |
| --- | --- | --- |
| `instances-v1/<instance>/instance.lock` | Cross-process exclusive ownership of mutable instance state | Ordinary file; persists; the OS lock is held only while a guard lives |
| `instances-v1/<instance>/run.json` | Durable record that a run may still own `game/` | Written before process creation, removed only after confirmed drain |

`instance.lock` is deliberately not called `view.lock` and is not placed under
`game/`. `game/` is player data; the lease is launcher metadata. The files are
validated as ordinary, non-reparse, single-link objects through an open handle
before use, following `crates/profiles/src/storage.rs:18-49` and the Windows
one-link check in `crates/runtime/src/storage.rs:73`, `:102`. An existing link,
junction, reparse point, directory or special file is a refusal, not a target to
follow.

Because the lock lives inside the instance directory, a removal flow must not
unlink or replace `instance.lock` while a guard is live. On Unix, unlinking a
locked file lets a second creator lock a new inode while the first still holds
the old one. Removal must take the lease first and move the whole instance
directory to a quarantine name (or leave the lock in place) before deleting the
moved tree. That is a CDESK-31 obligation, not an optional cleanup detail.

Any operation that copies an instance directory — a future clone-with-saves,
pack import, or whole-instance restore — must exclude `instance.lock`,
`run.json` and `view.lock`. They are host-local ownership, not instance data; a
copied record would fence the new instance for a run that never happened.

### Modes and consumers

The lease has one exclusive mode. There is no shared mode: the only legitimate
holder is the process that owns the instance for a run or a mutation. Read-only
projections still read `game/` without the lease, as they do today; the lease
excludes other owners, not those projections.

| Consumer | Holds the lease | Why |
| --- | --- | --- |
| Game run admission (future production runner) | Exclusive, from before process creation through confirmed drain | One run per instance; blocks backup and restore while the game can write |
| `backup create` | Exclusive for plan, journal, copy, commit and verify | Stable snapshot; blocks a run and a second create |
| `backup restore` (later) | Exclusive for the publish and verification | Blocks a run and a concurrent create |
| `list` and `backup verify` | **No** | They read immutable backups or app-owned manifests. They report no lease state; `lease-blocked` is a `create`/`restore` admission result |
| World projection, media scan, reveal | **No** | Existing read-only surfaces must keep working while a game runs |
| Profile edit | **No**, but it takes the profile index write lock | A profile edit does not write saves. The human-readable name/version may change during a copy; the manifest records the start snapshot |
| Content preparation (`prepare_instance_view`) | **No**, it keeps `view.lock` | It replaces `content/`, not `game/`. A run already holds `view.lock` shared, so preparation still defers |

This keeps the cost small: one extra exclusive lock around the two operations
that actually write or depend on a stable save tree, and no new lock on the hot
read paths.

### Acquisition order

One order applies everywhere:

1. `instance.lock` (exclusive; acquired before any other lock; a second one only
   under the multi-instance order below)
2. `view.lock` (shared for a run, exclusive for preparation)
3. the app-wide `java-<major>.lock` and the profile index lock, as the existing
   code already takes them

An operation takes one `instance.lock` per instance it owns, and normally only
one. A multi-instance operation — a clone-with-saves (CDESK-32), a cross-instance
restore, or a transfer between two instances — takes all of its instance locks in
ascending instance-UUID order and releases them in reverse. It never holds a
higher UUID while waiting for a lower one. If that order cannot be established
without releasing a held lock, the operation refuses rather than waits. All
instance locks in a multi-instance operation are acquired before `view.lock` and
before the rest of the list.

A caller that already holds the profile lock and then needs the instance lease
must release the profile lock and retry. This matters for a future clone-with-
saves (CDESK-32): it must take the instance lease first, then open the profile
index, or a long copy will hold the profile lock while waiting for an instance.
`backup create` receives the instance UUID as an argument, so it can take the
lease first and only then read the profile snapshot under the shared lock.

The existing launch path takes `view.lock` inside `lease_installed_view` and the
runtime lock after it. Adding the instance lease as the outermost guard does not
change that internal order.

### The run record

`run.json` is a small versioned local record, bounded and validated before use:

```json
{"format":1,"instance":"<uuid>","run":"<uuid>","witness":{"kind":"windowsSession","session":3}}
```

- `instance` must equal the requested instance and must be a version-4 UUID.
- `run` is a fresh version-4 UUID allocated for this admission.
- `witness` is the platform evidence needed to prove positive membership and
  drain of the recorded run's exact boundary after a crash. `kind` values are
  closed; an unknown kind is unverifiable and therefore fenced.
- The record carries no executable, account, credential, PID, save path or
  player name. It is local private metadata, not display text.
- It is published with a flushed temporary file and a no-replace persist
  (`tempfile::NamedTempFile::persist_noclobber`), exactly as the sample record is
  (`crates/session/src/reservation.rs:50-57`). It is never overwritten. A crash
  before the persist leaves only an orphan temporary file, which is ignored; a
  crash after it leaves the complete record. The sample helper does not sync the
  directory after the persist; the instance-directory sync below is additional.
- The record is ordered before spawn: write the bounded temporary file, sync the
  file, `persist_noclobber` it to `run.json`, then sync the instance directory on
  Unix. If any step fails, admission aborts before a process exists. This is
  process-crash ordering, not a power-loss guarantee; see [No-replace
  vocabulary](#no-replace-vocabulary).
- The record fences; it does not prove drain. Retirement also requires the
  positive membership chain: admission creates the recorded boundary before
  process creation, starts the root suspended with creation-time membership of
  that exact boundary (or an equivalent construction with no outside window),
  verifies membership, and resumes only after that check. A missing named
  boundary retires a record only when its witness kind certifies that chain;
  otherwise it is unverifiable and stays fenced (F7).
- The witness is platform-specific and closed. `windowsSession` requires the
  Windows x64 same-session named-job boundary described below and must open the
  exact boundary derived from `run` and must implement the membership chain
  above; a runner that does not is an unknown witness. Linux and macOS have no
  production witness at `0ad4b79`; an unknown kind, a missing witness or an
  unverifiable observation fences the instance. A free lock is never a witness.

At `0ad4b79` the only implemented witness is the sample's Windows same-session
named job. A production game runner does not exist, so no production code can
currently write this record. That is not a reason to omit it: the lease API
without the record would make a launcher crash look like a clean instance, and
the first future runner would silently inherit that bug.

### Exit protocol

A run owner performs these steps in order:

1. Acquire `instance.lock` exclusively. If it is busy, refuse as
   `lease-blocked`; do not wait indefinitely.
2. Resolve the profile snapshot and validate the instance directory and `game/`
   as ordinary directories, and resolve the selected launch target without
   following a link or reparse point.
3. Prepare the existing view and runtime leases and the launch plan.
4. Write and fsync `run.json`, then fsync the instance directory on Unix. A
   failure here aborts before any process exists.
5. Create the OS boundary before process creation, start the payload suspended
   with creation-time membership of that exact boundary (or an equivalent
   construction with no outside window), verify membership, then resume. The
   boundary must be kill-on-owner-loss where the platform offers it (the Windows
   job does).
6. Wait for the supervisor's drain observation. The close-request/bound/forced-
   termination sequence belongs to CDESK-22, not to this document.
7. Verify positive membership and that the same boundary is empty. If either
   cannot be proven, keep the record and return the `recovery-required` error.
8. Remove `run.json`, then fsync the instance directory on Unix. A failure
   leaves the record in place and fences the next admission.
9. Drop the lease last.

The lock is owned by the supervising process, not by the game payload. It must
not be inherited into the payload: handle inheritance is platform- and
launch-mechanism-specific, and a payload-held lock would still not survive a
payload crash. The record is the evidence; the lock is only the live
mutual-exclusion primitive.

A clean game exit therefore produces no record. A launcher crash leaves the
record and releases the OS lock; the record, not the free lock, is the evidence.
An application quit must route through the same stop/drain path; it must not
drop the lease while the tree is alive. If the application is killed, the OS
boundary must end the tree (Windows kill-on-close) or the record stays fenced.

A failure between the record write and process creation is not an automatic
clean state either. A live owner that observed the failure may clear its own
record only while it can still prove that no payload was created; a later absent
boundary is not that proof. After a crash, absence is not membership evidence:
the record stays fenced unless the positive membership chain and drain of the
same boundary are proven (F7). A spawn error, or a creation error that leaves no
boundary, is not by itself permission to erase the record.

Before manifest commit, cancellation may remove a reservation only when its
journal proves ownership. Preserve an unproven reservation and its journal for
qualified review. After manifest commit, cancellation cannot remove the backup.
If verification is interrupted, preserve the manifest, tree and journal and
report the backup as published-but-unverified.

### Restart and recovery

| Observed on acquire | Action |
| --- | --- |
| Lock acquired, no `run.json` | Proceed |
| Lock busy | Refuse as `lease-blocked`; change nothing |
| `run.json` present, positive membership chain and the same boundary empty in the recorded session | Retire the record, sync the directory, proceed |
| `run.json` present, membership unproven, no witness, unknown witness kind, other session, live/non-empty boundary, unreadable observation or malformed record | Refuse as `recovery-required`; preserve the record and all data |
| `run.json` names a different instance, or is not a regular single-link non-reparse file | Refuse as `recovery-required`; preserve |
| Lock file or instance directory is a link, reparse point or special file | Refuse; do not follow |

`lease-blocked` and `recovery-required` (verification unable) are different
outcomes and must not be mapped to each other. `lease-blocked` means a live
process holds `instance.lock`; nothing was observed and nothing changed.
`recovery-required` means the lock was acquired but the recorded run could not be
proven drained; the data is preserved. A missing boundary is not by itself either outcome; it
retires a record only through the positive membership chain above.

There is deliberately no "force unlock" and no timeout that clears a record.
"Reacquiring the lock after a crash does not establish drain" is already the
state lease's rule (`docs/windows-private-state.md:11`); this lease adopts it.
On Linux and macOS the witness is not implemented at `0ad4b79`, so a leftover
record stays fenced until a qualified boundary identity exists or an operator
recovers with the app closed. That is an honest platform gap, not a reason to
infer safety from a free `flock`.

### Platform honesty

| Platform | Live lock | Pre-spawn fence | Crash witness at `0ad4b79` |
| --- | --- | --- | --- |
| Windows x64 | `instance.lock` | `run.json` no-clobber before spawn | Same-session named job; membership/drain chain required; production name, DACL and durable name binding still need review |
| Linux | `flock` through `File::try_lock` | `run.json` no-clobber before spawn | None; a leftover record fences |
| macOS | `flock` through `File::try_lock` | `run.json` no-clobber before spawn | None; a leftover record fences |

- **Windows x64.** The file lock, the single-link check and the named-job
  witness are implementable with the existing `carbon-session` primitives.
  Reuse the *pattern*, not the sample namespace: the sample job is
  `Local\CarbonDesktop.Sample.Job.<run>` and its directory is `sample-sessions/`
  (`docs/session-reservation.md:7`, `:21`). A production job needs its own
  reviewed name and DACL; it must not adopt or query the sample job. The witness
  must prove membership and drain, not merely that a job name is absent (F7).
- **Linux.** `flock` (through `File::try_lock`) is real across processes. A
  `pidfd`/cgroup/session witness is not implemented; the CDESK-20 draft matrix's
  L4 row records "run-ID and per-instance leases, crash recovery by stable
  boundary identity still open". Until that lands, a crash fences.
- **macOS.** The lock is real; there is no supervision boundary contract at
  `0ad4b79`. The same fence applies.
- **All platforms.** The lease is cooperative. A game started outside Carbon,
  a game started by a build that predates this protocol, or a non-cooperating
  process writing `game/`, is not excluded. No receipt, error or UI text may
  claim otherwise. The lease is a forward guarantee, not a retroactive one.
- **No-clobber persist.** This is a separate platform gate. Unix needs the
  parent directory synced for the name to be durable, and the locked `tempfile`
  may fall back from `renameat2` to `link` + `unlink`; Windows uses
  `MoveFileExW` without replace and has no reviewed durable name binding.
  Neither platform has power-loss evidence at `0ad4b79`. No receipt or recovery
  rule may claim that a persisted name survives power loss.

## Publication for the first writable slice

### Reserve and commit

The first writable operation, once G15's persist/durability evidence is
recorded, is `create`/`list`/`verify`; `restore` stays blocked. `create`
publishes one immutable backup without renaming a directory:

1. **Lease and plan.** Acquire `instance.lock`, resolve the profile snapshot,
   check the instance, `game/` and `game/saves` as ordinary directories, and run
   the existing bounded inventory (`crates/profiles/src/targets.rs:99`, `:163`).
   Refuse an incomplete scan or an over-limit tree. Compute counts and bytes with
   the bounded recursive walker that G6 requires; the current direct inventory
   is not that walker.
2. **Journal first, no-clobber before reserve.** Before reserving anything,
   create and validate `world-backups-v1/<instance>/journals/` as an ordinary
   directory, then publish a bounded journal at
   `world-backups-v1/<instance>/journals/<operation id>.json`. Write the bytes
   to a temporary file in `journals/`, sync the file, `persist_noclobber` it to
   the final operation id, then sync `journals/` on Unix. A duplicate operation
   id is a refusal, not an overwrite. The journal names the operation id,
   instance UUID, save directory (private identity), allocated backup id, plan
   counts and the reserved directory name. Names and counts only; no absolute
   path and no file list. Journals are per-operation so an interrupted create
   is identifiable even if a caller misuses the service; the service still
   serializes creates with the lease. The journal is visible before the
   reservation exists, so a process crash cannot create an unrecorded
   reservation. This is process-crash ordering, not a power-loss guarantee; see
   [No-replace vocabulary](#no-replace-vocabulary).
3. **Reserve.** Create `world-backups-v1/<instance>/<sha256(directory)>/<backup
   id>/` with `fs::create_dir`. `EEXIST` is a refusal, never a reuse. This is the
   only directory no-replace step: `mkdir` fails instead of replacing an existing
   directory on the supported platforms. The two parent components are created and
   validated as ordinary directories first (never through a link or reparse
   point); only the leaf backup id is the no-replace reservation. A crash between
   `create_dir` and a durable ownership witness can leave an empty
   reserved-looking directory indistinguishable from a pre-existing foreign
   duplicate; keep the journal and reservation for qualified operator review and do
   not remove it automatically or on retry absent proof of ownership. A failed
   reserve is resolved under the lease from the journal, never by guessing at a
   foreign directory.
4. **Write the tree.** Create `tree/` inside the reserved directory and copy the
   source into it with `create_new`, refusing links, reparse points and special
   files, enforcing the bounds, and hashing each file while copying. The source
   is opened read-only. The reserved directory is itself the stage; there is no
   second directory to rename later.
5. **fsync.** Sync every file, every directory bottom-up, then `tree/` and the
   reserved directory. On Windows the directory sync is a no-op; this is the
   existing file-publish limit (`crates/profiles/src/storage.rs:51`), not a new
   durability claim.
6. **Verify the staged tree (pre-commit).** Recheck the tree against the plan and
   digests. A failure before manifest commit follows the rollback rule below and
   leaves no committed backup.
7. **Commit the manifest last with a no-clobber persist.** After the tree is
   copied, synced and verified, write `manifest.next` with `create_new`, sync
   it, publish it to `manifest.json` with the same no-clobber file persist used
   for the journal, then sync the reserved directory on Unix. An existing
   `manifest.json` is a refusal, not an overwrite; the directory was freshly
   reserved, so an existing manifest means an unexpected writer. The manifest is
   the last artifact written inside the reservation and is the commit marker.
   This is a genuine file no-clobber operation, not a directory no-replace claim
   and not a directory rename. It does not by itself prove power-loss
   durability.
8. **Verify the published backup (post-marker).** Re-read the manifest and
   re-hash the tree. Only after that verification succeeds, clear the journal and
   return the receipt. A post-marker verification failure (after `manifest.json`
   is committed) is not a pre-commit failure: preserve the manifest, `tree/` and
   journal, report the backup as published-but-unverified, and never treat it as
   unpublished. No backup data is deleted or rolled back by this failure.

`tree/` is not cosmetic. It keeps a source world that happens to contain a file
named `manifest.json` from colliding with the app-owned manifest at the backup
root. The manifest's relative paths are relative to `tree/`. This is a small
change to the wording "a versioned manifest plus the copied tree" in the
`Manifest` section of `docs/world-backups.md`; it is required for a dependable
completeness check.

### Why not a directory rename

`create` has no need for one. The destination is a fresh UUID under an
app-owned root; reserving it with `mkdir` and committing with the manifest gives
readers a single rule: a backup exists only when `manifest.json` is present,
parses, names this instance and directory, and the `tree/` directory is ordinary.
A partially copied tree has no committed manifest and is never presented as a
restorable backup. This is semantic atomicity, not filesystem atomicity, and the
contract must say so. Only the directory reservation and the file no-clobber
persists are no-replace operations; the manifest commit does not borrow a
rename's replace semantics.

A platform no-replace rename would still need three implementations
(`renameat2(RENAME_NOREPLACE)` on Linux, `renamex_np(RENAME_EXCL)` on macOS,
`MoveFileExW` without replace on Windows), per-platform error mapping, and a
decision about what "no-replace" means for a tree that is already synced. It is
not worth taking for an immutable fresh UUID. It becomes relevant only when a
publish must replace a live namespace, i.e. restore.

### Read-only `list` and `verify`

`list` and `verify` are read-only. Neither takes `instance.lock`, and neither
clears, moves or deletes a journal or reservation.

- `list` reads manifests only. It ignores any child of the instance backup root
  that is not the expected 64-hex directory hash (including `journals/`). It
  reports the recorded metadata and a structural state (`present`, `incomplete`,
  `damaged`); it does not re-hash the tree and therefore does not claim byte
  verification. A directory with no `manifest.json` is `incomplete`; a directory
  with a damaged manifest is `damaged`/unreadable. Both are preserved, never
  silently deleted (`docs/retention.md:29`). An incomplete directory is never
  offered as a restore point.
- `verify` re-reads the manifest and re-hashes `tree/` under the bounds; it
  produces the `verified`/`damaged` evidence that `list` deliberately does not.
  It takes no lease because backups are immutable and a concurrent `create`
  writes a different backup id. It reports the first mismatch and preserves
  everything. It does not recover a journal; recovery is a separate lease-held
  step.
- Neither operation takes `instance.lock`; a library remains browsable while a
  game runs. Only `create` and `restore` report `lease-blocked`; neither `list`
  nor `verify` does.

### Lease-held journal recovery

The journal is best-effort ownership, not authority. Only a `recover` operation,
or a `create` running the same recovery pass for its own instance, mutates a
journal or a reserved directory, and both hold `instance.lock` exclusively.
`list` and `verify` never recover. Each bounded `journals/<operation id>.json`
is applied independently, and anything whose ownership or shape is not proven is
preserved:

| Journal and directory state | Recovery |
| --- | --- |
| No journal and no child reservation | Nothing to do |
| No journal, but a child reservation exists | Preserve it and report; without a journal it is not journal-owned and cannot be removed |
| Journal malformed, oversized, unreadable, not a regular single-link non-reparse file, or naming another instance | Preserve everything, report, remove nothing |
| Journal valid, reserved directory absent | Clear the journal after confirming that exact name is still absent; nothing was written |
| Journal valid, reserved directory present, no committed `manifest.json`, and the reservation is provably journal-owned by a durable ownership witness (a `manifest.next` may be present) | Remove only that recorded reserved directory, sync the parent, clear the journal |
| Journal valid, reserved directory present, no committed `manifest.json`, but ownership is not proven (including an empty reservation or a crash between `create_dir` and a durable ownership witness, or ambiguous foreign/unexpected content, link or reparse point, not an ordinary directory, or name mismatch) | Preserve the journal and reservation for qualified operator review; do not remove automatically or on retry absent proof |
| Journal valid, committed manifest present | Verify the tree under the bounds; if valid, clear the journal and report a completed create; if invalid, treat it as a post-marker verification failure: preserve the manifest, tree and journal, report published-but-unverified, and never treat it as unpublished |
| Journal valid, `manifest.json` present but damaged or unreadable | Preserve the directory, the journal and any `manifest.next`; report; never guess which side is authoritative |

Preserve-on-ambiguity is the rule: if ownership of the reservation or the shape
of the journal or tree cannot be proven from the recorded names and
ordinary-object checks, nothing is removed. `manifest.next` is never treated as
a manifest. It is removed with the reserved directory only under the
no-committed-manifest rule above when the reservation is provably journal-owned;
without that proof the journal and reservation are preserved for qualified
operator review. This follows the conservative `recover_import`
precedent (`crates/profiles/src/storage.rs:263-322`) and its "only
journal-recorded names" rule (`:285`). The `journals/` directory is bounded (a
small maximum file count and per-file size); an over-bound or unreadable journal
is preserved and reported, not deleted.

### Restore stays blocked

`restore` publishes into a live namespace, `game/saves`. Even "restore as copy"
can expose a partial save directory to a subsequent run; in-place replace
definitely needs a quarantine and a directory replace. Neither is safe with the
publish primitive above, and neither may borrow `create`'s reserve-and-commit
without a separate contract. The conditions in the `restore` section of
`docs/world-backups.md` still apply: exact compatibility, explicit confirmation,
quarantine, rollback, and a post-publish verification. That work also needs the
lease to be wired into
run admission, because a restore must be able to prove that no Carbon run owns
the instance.

## What must land before a writable service

"Create" below means the agreed non-restoring `create`/`list`/`verify` slice.
"Restore" means any publish into `game/saves`.

| Gate | Create | Restore | State at `0ad4b79` |
| --- | --- | --- | --- |
| G1. Lease primitive: `instance.lock`, ordinary-object validation, exclusive guard, two-instance and two-process tests | Required | Required | Absent. `view.lock` and `StateLease` are not it (F1, F2) |
| G2. Run record and exit protocol, including a witnessed restart rule | Required as a refusal gate; the witness is needed only to retire a record; the run side must write the record before any production launch | Required | Absent for `game/`; sample-only protocol in `crates/session` (F3, F5) |
| G3. Reserve-and-commit publication (`create_dir` + `tree/` + manifest last) | Required | Candidate for copy restore; not sufficient for in-place replace | Absent. The companion `create` wording now specifies reserve-and-commit, not a directory rename |
| G4. Journal and conservative recovery for the publication primitive | Required | Required | Precedent only (`crates/profiles/src/storage.rs:263`) |
| G5. Manifest verification, bounds and integrity states | Required | Required | Types and validation exist (`crates/profiles/src/world_backup.rs:50-223`); no filesystem verification |
| G6. Bounded recursive tree walker and link/reparse refusal | Required | Required | Partial. Direct save listing and per-entry `inspect` exist (`crates/profiles/src/targets.rs:99`, `:163`; `storage.rs:18-49`), but the bounded recursive walker over one world's tree, with per-file/per-tree byte limits and copy/hash, is absent and must land with G3 |
| G7. Profile/instance resolution and private identity | Required | Required | Exists (`crates/profiles/src/lib.rs:260`; `storage.rs:121`) |
| G8. Archived/removing lifecycle refusal | Required once the state exists | Required | No lifecycle field in `Profile` at this base; CDESK-31 owns it. Do not claim the refusal until it lands |
| G9. `world-backups-v1` protected-root classification | Required as a contract | Required | Docs only; no GC exists and `CDESK-51` must never scan it (`docs/storage-repair.md:38`) |
| G10. Portable no-replace directory publish or quarantine | Not required | Required for in-place replace | Absent (F4). Do not implement `create` by directory rename |
| G11. Compatibility/`ready` gate and restore confirmation | Not required | Required | Contract only (the `restore` and compatibility sections of `docs/world-backups.md`) |
| G12. Production runner holds the lease and writes the record | Required once a production launch exists; not a create gate while none does | Required | No production runner (`docs/session-reservation.md:21`) |
| G13. Receipts, errors, progress and UI availability with redaction | Required | Required | Manifest privacy fields exist (`crates/profiles/src/world_backup.rs`); no receipts or backup UI at this base |
| G14. Two real processes contending for one instance, one crashing without destructors, another instance unaffected | Required | Required | Pattern exists in `crates/session` tests (`docs/session-reservation.md:17`); not in profiles/backup |
| G15. Platform evidence: no-replace file persist, Unix parent-directory sync, Windows durable name binding, and a membership/drain witness | Required for the persist/durability part; the witness part is needed only to retire a record | Required | Absent. Synthetic tests prove ordering, not platform durability or witness membership |

G15 has two parts. The no-replace persist and name-binding evidence is required
for `create`. The membership/drain witness is required only to retire a record;
a `create` that refuses every unproven record is safe without it, but it stays
fenced until an operator recovers. `restore` needs both parts.

Exactly: an honest writable `create` needs **G1–G7, G9, G13, G14**, and G15's
persist/durability evidence, plus a written statement of G8's absence and G12's
transition condition. G6 is the weakest link: the direct save listing exists,
but its bounded recursive walker is still missing and is part of the G3 create
slice. `create` does **not** need G10 or G11, and it must not use a directory
rename. Restore needs all of G1–G15, with G10 and G11 being the genuinely new
work. Until G15's persist/durability evidence is recorded, no writable
implementation is unblocked.

The transition condition for G12 is concrete: `create` may be implemented before
the production runner only because no production launch path exists at
`0ad4b79`, and only after G15's persist/durability evidence is recorded. A
`create` without the witness part refuses every record rather than retiring it.
The slice that enables Play must acquire `instance.lock` and write `run.json`
before spawning, in the same change. Otherwise a backup can run beside a game
that does not hold the lease, and the gate is fiction.

## Overlap with current work

**CDESK-19 (Windows supervision qualification).** The CDESK-19 matrix is a
separate draft branch (`codex/cdesk19-docs`), not part of `0ad4b79`; the
base-visible evidence is `crates/session` and
[the sample reservation](session-reservation.md). That work owns the
creation-time job, named boundary, drain, exit-code attribution and the redacted
`RunOutcome`. This lease consumes a `windowsSession` witness of exactly that
kind; it must not define a second job namespace, a second stop path or a second
terminal record. The CDESK-19 matrix is docs-only and fixture-only; a green
`carbon-session` run is not gameplay evidence. The lease inherits that evidence
class: a synthetic child process proves lock and record mechanics, not that
Minecraft drains.

**CDESK-20 (Linux supervision qualification).** Its matrix is also a separate
draft branch (`codex/cdesk20-docs`); the base-visible fixture contract is
`docs/linux-supervision.md`. That work owns `pidfd`/cgroup/session identity. Its
L4 row already records that per-instance leases and crash recovery by stable
boundary identity are open. Until it lands, the Linux witness is "none" and a
leftover record fences. The lease must not import a PID from a file or treat a
free `flock` as a drain proof.

**CDESK-22 / 23 / 26 / 57 (shared supervisor, planner, join, runtime host).**
CDESK-22 owns stop and drain; `docs/discovery/launch-adapter.md:34` already
requires the next trusted runner to "take exclusive ownership of the instance
before admission" and to keep "the state, view and runtime leases through the
CDESK-22 drain". This lease is the missing portable ownership primitive behind
that sentence. `LaunchPlan::recheck` assumes "trusted callers and cooperative
locks"; the lease is that cooperative lock, not a replacement for the recheck.
CDESK-23's typed plan and CDESK-26's join evidence are unaffected.

**CDESK-31 / 48 (lifecycle, retention).** The lease is the stop condition those
contracts already require (`docs/retention.md:58`). They own archive/removal and
deletion modes; this design neither adds a lifecycle field nor deletes data.

**CDESK-46 (world transfer).** Its contract already refuses a "running or
leased" destination and shares the stage/verify vocabulary
(`docs/worlds.md`, "Running or leased instance"). It should consume the same
lease and the same reserve-and-commit primitive, but this design does not claim
transfer semantics or conflict modes.

**CDESK-51 (repair/reclaim).** `world-backups-v1` is a protected root and backup
deletion is permanently out of cache GC (`docs/storage-repair.md:38`). The
journal and reserved-directory cleanup above is backup-owned, under the lease,
and must never be reachable from a cache sweep.

**CDESK-32 (selective clone).** A future clone-with-saves is a second publisher
into an instance namespace. It must take the instance lease before the shared
profile lock, per the order above, or it will invert the order and deadlock
against `create`.

**CDESK-50 (writable backup service and resilience).** CDESK-50 owns the first
writable backup/restore service and its UI, including low-disk refusal,
interruption recovery, concurrency exclusion, corruption preservation, and
keeping one complete generation plus user files intact. It is the consumer of
this lease and of the gates below, not a second design. The mapping is:

| CDESK-50 concern | Mechanism in this design | Gates |
| --- | --- | --- |
| Low disk | Bounded plan before any write; a failed pre-commit copy removes only a provably journal-owned reservation and preserves an unproven reservation/journal for qualified operator review; a backup exists only after a committed manifest | G3, G4, G5, G6 |
| Interruption | No-clobber journal before reserve; manifest-last commit; lease-held recovery; orphan temporaries are ignored; post-marker verification failure preserves manifest/tree/journal and reports published-but-unverified, never unpublished | G3, G4 |
| Concurrency | One exclusive `instance.lock` per instance; a second create is `lease-blocked`; a duplicate reservation is `EEXIST`; `list` and `verify` stay read-only | G1, G2, G3, G14 |
| Corruption | Manifest validation and re-hash on `verify`; damaged manifests, journals and reservations are preserved; recovery never guesses | G4, G5 |
| One complete generation and user files | Reserve-and-commit plus manifest-last; the source is opened read-only; pre-commit rollback removes only a provably journal-owned reservation; a committed backup is never deleted or treated as unpublished by a post-marker verification failure | G3, G4, G6 |

If CDESK-50 also owns restore or lifecycle/removal, it adds G10 and G11 and the
archived-state check to G8. The lease key and acquisition order do not change.

## One independent usable contract step

The first step that can be specified and exercised **independently of the
lease, supervision and restore** is G3/G4: the reserve-and-commit publication
for an immutable backup. It is a design and synthetic-test step, not a writable
implementation green-light; G15 still blocks the service.

Why this one:

- It needs no run owner, no OS supervision witness, no new platform syscall and
  no pre-existing `world-backups-v1` root; it can be exercised with synthetic
  trees.
- It removes the only unsound rename from `create` (F4/F6) and gives `list` a
  precise completeness rule.
- It is reusable by the CDESK-46 transfer/export staging without deciding any
  backup semantics.
- It is falsifiable: duplicate reservation, crash after reservation, crash after
  copy, crash during manifest write, damaged manifest, and a source world that
  contains a file named `manifest.json` are all testable without a game.

Acceptance for that step: `create_dir` is the only directory no-replace
operation; the journal and manifest use file no-clobber persists; the manifest is
written last; a directory without a committed manifest is never a backup;
`manifest.next` is never read; only a provably journal-owned reservation is
removable, and an unproven reservation/journal is preserved for qualified
operator review; the source is never opened for write; and a second process
reserving the same id gets a refusal. The lease contract can land beside it, but
it is not a prerequisite for testing this primitive. This acceptance is limited
to synthetic ordering evidence and does not satisfy G15, so it does not unblock a
writable service.

## Synthetic verification matrix

No real world, account, server or gameplay process participates. Tests use
disposable roots and synthetic bytes; "two processes" means real child processes
of the test binary, as in `crates/session/src/reservation.rs` tests. These cases
prove process-crash ordering only; they do not prove power-loss durability or
platform name binding (G15).

| Case | Assertion |
| --- | --- |
| Lease contention | Two real processes contend for one instance; exactly one acquires; a second instance acquires independently |
| Crash without destructors | A child exits without dropping its guard; the record remains; the parent refuses unless the test witness proves membership and the same boundary empty |
| Missing boundary | An absent boundary without the certified membership chain is `recovery-required`; it is never reported as drained |
| Stale record | A malformed, wrong-instance, unknown-witness or other-session record is preserved and refused |
| Link/hard-link | A linked lock or record, and a hard-linked record on Windows, are refused without being followed |
| Create while leased | A second `create` while the first holds the lease returns `lease-blocked`; no journal, no reserved directory, no write |
| Duplicate reservation | A second `create_dir` for the same backup id fails; the first tree is untouched |
| Incomplete tree | A killed copy leaves a reserved directory with no committed manifest; `list` reports incomplete and never offers it; recovery removes only a provably journal-owned reservation and preserves an unproven reservation/journal for qualified operator review |
| Manifest commit | A crash before the manifest persist leaves no committed backup; a crash after it leaves a committed manifest and a journal that recovery verifies and clears only on success; a post-marker verification failure preserves manifest/tree/journal and reports published-but-unverified, never unpublished |
| Manifest collision | A synthetic source containing `manifest.json` at its root round-trips under `tree/` and does not confuse `list` |
| Damaged manifest | A corrupt `manifest.json` is preserved and reported; no deletion |
| Source immutability | Source entry count and bytes are unchanged after success and after an injected failure |
| Bounds | Over-count, oversize and incomplete-scan fixtures are refused before any reservation |
| Two instances | A create for instance A does not block or alter instance B |

## Open decisions

1. Whether `instance.lock` is created by the first mutator or with the instance
   directory. The design assumes the first mutator, because a profile can exist
   without an instance directory and `create` must still refuse when `game/` is
   absent rather than fabricate it.
2. Whether the production witness kind is the Windows named job only, or a
   cross-platform wrapper. This design assumes Windows-only at first and "none"
   elsewhere; adding a kind is a contract change.
3. Whether an operator-facing recovery action exists for a fenced record on a
   platform without a witness. This design leaves it out rather than invent a
   force-unlock; the app-closed manual path is the only current answer.
4. Whether `create` takes the shared profile lock for the whole copy. The design
   assumes a start snapshot only; a version edit during the copy is recorded as
   the start state, not blocked.
5. Whether journals are per operation (this design) or one per instance. The
   per-operation form keeps the publication primitive independent of the lease
   and makes an interrupted create individually identifiable; the lease still
   serializes normal creates.
6. Whether `list` may report `verified` without re-hashing. This design reserves
   byte-level `verified` for `verify` and has `list` report structural states;
   the companion `docs/world-backups.md` wording now matches that split.

## Anchor index

Code line numbers verified at `0ad4b79`; companion document references are by
section, not line, and `docs/worlds.md` keeps its own CDESK-46 baseline.

| Anchor | What it establishes |
| --- | --- |
| `crates/vanilla/src/game/view.rs:155` | The view lock protects content, not launch stores |
| `crates/vanilla/src/game/view.rs:213` | `lease_installed_view` takes the shared view lease |
| `crates/vanilla/src/game/view.rs:229` | `view.lock` path |
| `crates/vanilla/src/game/view.rs:387` | `regular_lock` takes the exclusive view lease for materialization |
| `crates/profiles/src/storage.rs:12` | `profiles.lock` |
| `crates/profiles/src/storage.rs:18` | Ordinary-file predicate (no link/reparse) |
| `crates/profiles/src/storage.rs:51` | Directory sync is a no-op off Unix |
| `crates/profiles/src/storage.rs:121` | Profile index writer lock |
| `crates/profiles/src/storage.rs:250` | Pack-import directory rename |
| `crates/profiles/src/storage.rs:263` | Conservative import recovery |
| `crates/profiles/src/storage.rs:350` | File publish: stage, sync, rename |
| `crates/profiles/src/world_backup.rs:50` | Manifest and backup bounds |
| `crates/profiles/src/world_backup.rs:112` | `BackupManifest` |
| `crates/profiles/src/targets.rs:99` | Direct save listing, not a recursive tree walker |
| `crates/profiles/src/targets.rs:163` | `inspect` refuses non-ordinary entries |
| `crates/profiles/src/library.rs:44` | `WorldId { instance, directory }` |
| `crates/profiles/src/lib.rs:90` | `Profile.id` |
| `crates/profiles/src/lib.rs:260` | `existing_profile` resolution |
| `crates/session/src/reservation.rs:28` | Sample exclusive reservation |
| `crates/session/src/reservation.rs:50` | No-replace `pending-run-v2` publish; no directory sync in the helper |
| `crates/session/src/reservation.rs:62` | Record cleared only after confirmed empty |
| `crates/session/src/windows.rs:103` | Record admission published before launch |
| `crates/session/src/windows/sandbox.rs:404` | Job boundary created before process creation |
| `crates/session/src/windows/sandbox.rs:454` | Root membership verified before resume |
| `crates/session/src/windows/sandbox/job.rs:48` | Job name derived from the run UUID |
| `crates/session/src/windows/sandbox/job.rs:322` | `boundary_empty` treats an absent job as empty |
| `crates/session/src/windows_state.rs:90` | `StateLease::acquire` |
| `crates/session/src/windows_state.rs:130` | `lease.lock` in `.protected-state-host-v1` |
| `crates/session/src/windows_state.rs:183` | `unfinished_run` |
| `crates/runtime/src/storage.rs:127` | App-wide runtime lease |
| `docs/windows-private-state.md:5` | `StateLease` is unwired |
| `docs/windows-private-state.md:11` | Reacquiring a lock does not prove drain |
| `docs/session-reservation.md:3` | Sample holds an exclusive per-instance lock |
| `docs/session-reservation.md:21` | Sample is not a production runner |
| `docs/discovery/launch-adapter.md:34` | The next runner must take exclusive instance ownership |
| `docs/retention.md:58` | Active lease/run refusal |
| `docs/storage-repair.md:38` | `world-backups-v1` is a protected root |
