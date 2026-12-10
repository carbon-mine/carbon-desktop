<!-- SPDX-License-Identifier: MPL-2.0 -->

# Recovering private instance transactions

After a launcher restart, an empty directory called `.clone-<id>` could be a
stage Carbon created just before it stopped, or an older directory that blocked
the operation. Both must survive inspection. This slice lets a service recognize
a reservation that it finished marking before it stopped.

## What the service can prove

The `carbon_lifecycle::reservation` module creates one child under a directory
handle supplied by the owning service. A clone uses `instances-v1/.clone-<destination>`.
A backup uses `world-backups-v1/<instance>/<world-directory-hash>/<destination>`.
The caller selects and pins the private parent. The helper accepts UUIDs only,
with separate random v4 IDs for the journal operation, source instance and fresh
destination. Callers read these IDs from a validated operation journal.
The existing profile reader also admits some UUIDs with v4 version bits and
a different variant. A caller encountering such a legacy source must report
the operation as unavailable and preserve its files and original UUID.

`reserve` claims the generated leaf with exclusive directory creation. On
collision it leaves every existing entry intact. Through the opened directory,
it creates a new private file named `.carbon-reservation-v1`, writes the exact
version, kind, IDs and the directory's device and file identifier, and syncs the
file. On Unix it also syncs the child and parent directories. It returns the
open directory for staging. An error after creation preserves everything for
recovery. Windows directory-entry persistence after power loss remains unqualified.

`inspect` reads one recorded name. It checks directory and marker types,
rejects links, reparse points and multiply linked marker files, and compares
bounded bytes from the opened file. It reports `Absent`, `Matching` or
`Unproven`. A completed marker binds the reopened directory to the recorded
operation. Copying its bytes into a different live directory fails that check.
The marker contains private filesystem identifiers and stays outside `game/`
and the backed-up `tree/`. It belongs outside logs and support exports.

## Transaction order for callers

1. Acquire the operation's locks and resolve the selected instance and world
   again. Hold the relevant reservations through commit or recovery. Main at
   `008cad9` has a library-wide cooperative lifecycle lock and sample-run
   consumers. Save-writing callers still need per-instance run exclusion,
   external-writer checks and stable source handles. A working launcher lock
   alone cannot establish that Minecraft has closed a save.
2. Publish and sync the owning service's bounded, no-replace journal **before**
   reserving a directory. Include the exact expected private parent identity
   and operation inputs. Clone must retain its selected data and profile
   snapshot. Backup needs its exact world identity, backup ID and plan. A
   missing, foreign or malformed journal provides no ownership evidence.
3. Call `reserve` exactly once for that operation. A collision is a refusal.
   Keep both records after a partial failure. Inspection on retry is a separate
   operation under the same locks. Never promote an unmarked directory by adding
   a marker during recovery.
4. Perform the bounded copy through the returned handle. For a clone, verify
   the complete staged `game/`, use the clone completion marker, claim a fresh
   destination, publish the copied Java selection, then publish the profile
   index as the commit point. For a backup, copy
   and verify `tree/`, commit `manifest.json` last, then re-read and verify the
   published tree. The reservation marker can exist before the first game file
   is copied.
5. Clear the journal only after the owning operation has verified its terminal
   state. On interruption follow the operation-specific recovery table. Removal
   has a separate transaction: Keep detaches registration while preserving the
   instance. Delete requires consent, an exclusive writer fence, same-volume
   tombstone, registration/sidecar reconciliation and bounded cleanup. A clone
   or backup marker supplies no authority for either path.

| Interruption or observation | Evidence after reopen | Disposition |
| --- | --- | --- |
| Journal written, before mkdir | Exact child absent | Caller checks the other recorded artifacts before deciding to retire its intent. |
| Duplicate, or crash between mkdir and marker | Occupied child, missing marker | Preserve and report. |
| Short write, unknown version, wrong operation, copied marker, unreadable entry or changed filesystem ID | Unproven | Preserve and report. |
| Complete marker, before or during copy | Matching, possibly empty or partial payload | Check completeness under the operation's own contract. Preserve unexpected contents. |
| Clone completion marker or backup manifest published | Matching reservation may also exist | Revalidate the specific commit and its payload. Never infer a playable clone or restorable backup from the reservation. |
| Namespace or synchronization error | Publication or durability may be uncertain | Keep the intent, re-open and inspect. Recovery performs no automatic deletion in this slice. |

## Archive and removal integration

The following steps remain design work for their owning APIs. The stage
reservation helper does not move, edit or delete an existing instance.

- **Archive and unarchive.** Publish only the versioned archive sidecar. The
  UUID, instance tree, Java choice and folder references survive the round trip.
  Default lists and world-library queries need the same locked snapshot.
- **Admission.** Use the order in [the revised lifecycle
  plan](https://carbonpanel.atlassian.net/browse/CDESK-31?focusedCommentId=14481):
  library lifecycle guard, instance view lease, sample/run fence, then profile
  index lock. The [backup contract](world-backup-lease.md#acquisition-order)
  additionally places all per-instance leases before the view lease, in
  ascending instance-UUID order and released in reverse. The combined
  candidate puts the global lifecycle guard outside those instance leases.
  Before integrating either writer, exercise this order with simultaneous
  run, clone, backup and removal attempts, including an index reader that
  discovers a journal, releases its lock and retries from the outer guard.
  Re-read the selected UUID and submitted edit snapshot. Unresolved run
  evidence or missing writer coverage blocks mutation.
- **Keep files.** Detach only the selected registration. Every private tree and
  shared object survives each interruption. The proposed Keep operation has no
  deletion journal. Its multi-file sidecar cleanup still needs a crash test:
  the service must preserve a still-indexed profile's preferences, recover an
  interrupted detach and never reinterpret an orphan as removal consent.
- **Delete instance data.** Record exact consent for the selected UUID under
  the lease and durably publish the generated tombstone name before moving
  the instance tree. An interrupted move with the profile still indexed
  requires restoration from its proven tombstone. After index commit, only a
  proven tombstone is eligible for bounded cleanup. Two trees, a tombstone
  without its intent, a mismatched UUID or incomplete traversal leaves the
  bytes and journal in place. A failed sidecar or cleanup write must remain
  visible for retry. Assert sibling, folder, shared object and backup canaries
  across each fault point.

## Trust and qualification

The owning service must serialize changes to its private parent, including the
interval between directory creation and opening the child handle. The OS calls
are separate. The caller must also validate and pin the parent hierarchy and
bind the journal to that same parent. A writable or externally replaced parent
is unsuitable. The marker can be reproduced by a writer with access to these
private files. A matching marker never authorizes recursively deleting a tree
or treating unexpected contents as Carbon-owned.

The file identifier must be meaningful on the selected filesystem. A missing
identifier, mismatch, or unqualified network/removable volume requires
preservation by the owning service. IDs may change after moving data and can
eventually be reused. The helper provides process-restart evidence in a
cooperatively controlled namespace. Media recovery, adversarial directory
replacement and power-cut durability require separate qualification.

Run `cargo test --locked -p carbon-lifecycle` and
`cargo clippy --locked -p carbon-lifecycle --all-targets -- -D warnings`.
Synthetic tests cover no-replace contention between two processes, process
exit without unwinding, read-only reopen, missing and malformed markers, a
copied marker in a replacement directory, hard links and an untouched sibling.
The tests use temporary storage. Full journal publication, actual save copy,
archive/removal, restore and launcher UI still require integration.

See the [selective clone contract](selective-clone.md), [backup lease and
recovery contract](world-backup-lease.md), and [removal ownership
contract](discovery/storage-and-reclaim-contract.md).
