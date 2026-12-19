# Installation repair and unreferenced content reclamation

This document defines the broad contract for a future Carbon Desktop installation verify/repair report and unreferenced-content reclaim flow. It is a report-and-contract target for `CDESK-51` Slice 5. The broad contract does not implement destructive cleanup, a background sweeper, or any change to the `fixture-library-v1` store. The one implemented GPUI surface in this document is the narrow, read-only, action-triggered `game-files-v1` snapshot described at the end; it is not the broad repair, reclaim or digest report.

The baseline for the anchors below is `origin/main` `16d802c0` (current `main` at the time of this slice). The implementation plan in `CDESK-51` comment `13148` was drafted against `e281acb5`; anchors were rechecked against this baseline.

Related contracts: [Local fixture storage](storage.md), [Data retention contract](retention.md), [Prepare vanilla game files](vanilla.md), [Personal vanilla profiles](profiles.md).

## Scope

In scope for the planned feature:

- A reachability model over app-owned vanilla stores: `game-files-v1` and `vanilla-metadata-v1`.
- A read-only reclaimable-space report with no delete and no required lock.
- An installation-wide verify/repair report that reuses existing digest verification paths.
- Opt-in destructive reclaim, gated by `CDESK-31` and lease/reference safety checks.

Out of scope for this contract and blocked or owned elsewhere:

- Profile archive/remove semantics. `ProfileAction` currently supports only `Create`, `Edit`, and `Clone` ([profiles/lib.rs](../crates/profiles/src/lib.rs)); no removal reference contract exists to reclaim against. Destructive reclaim is queued behind `CDESK-31`.
- World backup/restore trees. `CDESK-47` plans `world-backups-v1`; that root is absent on this baseline. Backup deletion is never coupled to cache GC.
- Eviction in `crates/store` fixture storage. The fixture has six possible objects and no eviction operation ([storage.md](storage.md), [store/fixtures.rs](../crates/store/src/fixtures.rs)).
- Automatic destructive cleanup, background sweepers, drive-wide scans outside app-owned roots, and any broad GPUI repair/reclaim report surface. The narrow, read-only `game-files-v1` snapshot described at the end is the only GPUI surface in scope here; it does not verify payload digests, decide completeness or reclaim candidacy, or perform repair/reclaim.

## Storage roots and protected classification

Every path below is relative to the app-owned library/data root. A report must emit relative roots, digest identifiers, and app-owned class names; it must not contain absolute user paths, host names, credentials, or unrelated user-owned paths.

| Root | Owner / contents | Protected classification | Reclaim notes |
| --- | --- | --- | --- |
| `game-files-v1/objects/<prefix>/<sha1>` | Verified immutable game payload objects shared across profiles ([vanilla/game/mod.rs](../crates/vanilla/src/game/mod.rs)). | Protected while referenced by any reachable generation, active receipt, prepared/leased instance view, or unresolved reference. | Unreferenced objects may be reported as reclaimable candidates only after reference resolution succeeds. |
| `game-files-v1/generations/<platform>-<pin>.json` | Verified logical file maps for a platform/pin ([vanilla/game/mod.rs](../crates/vanilla/src/game/mod.rs)). | Protected while named by an active receipt, a staged/rollback flow that is explicitly modeled, or another resolved reachable reference. | Orphaned generations are reportable; deletion is destructive and gated. |
| `game-files-v1/active/<profile>.json` | Profile activation receipts ([vanilla/game/mod.rs](../crates/vanilla/src/game/mod.rs)). | Protected app-owned state. Never delete as cache GC. | A missing or damaged receipt is a verification/report condition, not a reclaim signal. |
| `vanilla-metadata-v1/objects/<sha1>` | Verified version metadata/content objects ([vanilla/cache.rs](../crates/vanilla/src/cache.rs)). | Protected while referenced by any version pin, selected profile metadata flow, or unresolved reference. | Unreferenced metadata objects, including interrupted-publish residue, are reportable; deletion is gated. |
| `vanilla-metadata-v1/versions/<id>.json` | Accepted version pins ([vanilla/cache.rs](../crates/vanilla/src/cache.rs)). | Protected app-owned metadata. Never infer reclaimability from UI absence. | A damaged pin is preserved and reported; do not rewrite or delete silently. |
| `instances-v1/<profile>/content/` | Private app-owned prepared game content view bound to a profile/version/platform ([vanilla/game/view.rs](../crates/vanilla/src/game/view.rs)). | **Protected root.** Never a reclaim candidate. | Verify/repair may inspect it through existing view verification paths; reclaim must not delete or traverse it as cache garbage. |
| `instances-v1/<profile>/game/` | Player-owned instance working directory ([retention.md](retention.md)). | **Protected player data.** | Outside cache reclaim scope. Any deletion requires an explicit deletion mode defined elsewhere. |
| `world-backups-v1/` | Future world backup/restore trees (`CDESK-47`, absent on this baseline). | **Reserved protected root.** | Must be reported as protected/excluded and never scanned for cache reclaim. Backup deletion is permanently out of cache GC. |
| `fixture-library-v1/` | Disposable deterministic fixture store ([storage.md](storage.md)). | Fixture contract preserved; no eviction operation. | Installation repair/reclaim must not add eviction, deletion, or background cleanup to this fixture. |

## Verify/repair report-only contract

The installation verify/repair flow is report-only. It produces a plan; it does not mutate bytes, delete files, publish receipts, or repair cache objects implicitly.

The report covers referenced artifacts for the selected scope (profile/instance or installation-wide scan over app-owned roots) and emits per-artifact status:

| Status | Meaning | Allowed report action |
| --- | --- | --- |
| `verified` | Bytes and identity checks passed using the existing verification path. | None. |
| `missing` | A referenced artifact is absent. | Report the missing artifact and the explicit repair/acquire action. |
| `damaged` | An ordinary artifact exists but fails size/digest/type checks. | Report damage; do not delete. Repair requires an explicit action through existing acquisition/verification paths. |
| `unreferenced` | An artifact is not reachable from resolved references. | Report as reclaim candidate only when reference resolution is complete; no deletion in report-only mode. |
| `protected` | Artifact/root is excluded from reclaim by contract. | Report protection reason; no reclaim action. |
| `lease-blocked` | A lease/lock prevents safe mutation or proves active use. | Report blocker; fail closed. |

Verification must reuse existing digest and ordinary-file checks rather than reimplementing digest logic. For vanilla game objects, this means the same SHA-1/size verification used by transfer and view preparation ([vanilla/game/transfer.rs](../crates/vanilla/src/game/transfer.rs), [vanilla/game/view.rs](../crates/vanilla/src/game/view.rs)). For metadata pins/objects, this means the same pin/content validation used by the metadata cache ([vanilla/cache.rs](../crates/vanilla/src/cache.rs)).

A damaged but referenced artifact is never deleted by reclaim. The report names the artifact and the required repair decision. Destructive reclaim must refuse to remove a referenced damaged artifact unless a future explicit contract defines that decision.

## Reclaimable-space report schema

The table describes the broader reporting contract. The shipped Slice 1 dry run is described below. The field names model `carbon_store::Metrics` where practical, extended for reachability classes. [Store metrics](../crates/store/src/lib.rs)

| Field | Type | Meaning |
| --- | --- | --- |
| `totalBytes` | integer bytes | Total logical bytes observed in scanned app-owned roots. |
| `reachableBytes` | integer bytes | Bytes reachable from resolved references. |
| `reclaimableBytes` | integer bytes | Bytes that are unreferenced and eligible for destructive reclaim *after* prerequisites pass; zero in report-only mode unless explicitly marked candidate-only. |
| `protectedBytes` | integer bytes | Bytes under protected roots or protected by contract, including `instances-v1` content. |
| `leasedBytes` | integer bytes | Bytes currently blocked by an active lease/lock or whose safety cannot be established. |
| `roots` | array | Per-root breakdown with root id, classification, counts/bytes, and reason codes. |

The report must distinguish "candidate unreferenced" from "deleted". A dry-run can report candidate bytes but performs no deletion. Any implementation that exposes `reclaimableBytes` before `CDESK-31` lands must treat them as diagnostic candidates, not an authorized delete set.

## CDESK-31 prerequisite for destructive reclaim

Destructive reclaim (Slice 4) is opt-in and blocked until `CDESK-31` provides the profile reference/removal contract needed to prove that an object is not reachable from retained or removed-but-retained profile state.

Before any destructive reclaim:

- A prior dry-run report is required.
- Reference resolution must succeed for the selected scope; unresolved references fail closed.
- The operation must acquire relevant locks: `game-files-v1/prepare.lock` for game store mutations ([vanilla/game/mod.rs](../crates/vanilla/src/game/mod.rs)) and any `instances-v1/<profile>/view.lock` or lease it touches ([vanilla/game/view.rs](../crates/vanilla/src/game/view.rs)).
- Deletion is limited to app-owned cache roots named by this contract.
- Every deletion is attributed per file/object in the result report.
- No instance data is deleted because no UI path currently surfaces it; `instances-v1/<profile>/game` and `instances-v1/<profile>/content` remain protected.

If `CDESK-31` slips, Slices 1-3 still ship value as diagnostics/reporting. Slice 4 must not ship on assumed removal semantics.

## Lease-aware cleanup rules

Cleanup is lease-aware and fail-closed:

- **`game-files-v1` prepare lock:** Any mutation of shared game objects, generations, or receipts must hold the game prepare lock. If the lock cannot be acquired, report the operation as blocked; do not partially delete.
- **`instances-v1` view lease/lock:** `prepare_instance_view`/materialization takes an exclusive view lock; `lease_installed_view` takes a shared lease while paths are in use ([vanilla/game/view.rs](../crates/vanilla/src/game/view.rs)). Reclaim must not mutate or delete content protected by an active view lease. If a view lock cannot be acquired or active use cannot be ruled out, fail closed.
- **Store fixture content lock:** The `fixture-library-v1` store defers activation while a content reader holds a lease and refuses object mutation when readers exist ([store/lib.rs](../crates/store/src/lib.rs)). This behavior is a reference for lease-aware safety; the fixture still has no eviction/reclaim operation.
- **Metadata cache lock:** `vanilla-metadata-v1` cache operations serialize through `cache.lock` ([vanilla/cache.rs](../crates/vanilla/src/cache.rs)). Reclaim touching metadata objects/pins must respect this lock and preserve pin/object consistency.
- **Process exit:** OS file locks are released on process exit, but cleanup must not assume a stale file means no active owner. It must recheck through ordinary lock acquisition and refusal paths.

## Qualification boundary

The shipped diagnostics are the GPUI game-file summary and the separate dry-run reachability report described below. Repair and destructive reclaim remain planned work. Native installer retention, credential-store deletion, world backup interaction, and large-library performance require separate qualification. Claims about uninstall, reinstall, or reclaim behavior require native evidence on the claimed platform. Use synthetic disposable fixtures for verification.

## First read-only `game-files-v1` packet

The first implementation packet is narrower than this contract. `carbon-vanilla` now provides a read-only, bounded `game_file_store_summary` operation over `game-files-v1/generations`, `game-files-v1/active` and the presence of object paths named by valid generations. The GPUI setup diagnostics render its redacted `GameFileStoreSummary` only after the user chooses **Check game-file storage**. Starting an action that can change the shared `game-files-v1` store — install review, setup and Java checks, game-file preparation, client import, the protected sample, or a selection-triggered setup inspection — clears storage snapshots for every profile before that action runs. A scan that returns after such a change, or that was admitted while such an action was still in flight, is discarded instead of being shown as current. Scanning an absent store reports not prepared without creating `game-files-v1`. The read-only scan preserves unrelated setup errors and the last launch-input review. Client JAR references stored under the metadata client area are deferred and counted separately.

The packet does not scan `vanilla-metadata-v1`, profiles, instances, game directories, backups or fixtures. It does not hash payload bytes, decide global completeness or reclaim candidacy, take a lock, repair, delete, export, use the network, or scan automatically on startup or selection. It assumes a stable, single-writer, app-owned store snapshot rather than a race-free view under concurrent repair. Only generation-manifest and active-receipt leaf files are opened without following links where the platform supports it, and their opened handles are revalidated at open with a best-effort size and modification-time check. Path-based parent directories are checked before enumeration but are not pinned, and object status is a stat observation. This is not a security boundary. A concurrent replacement can still be reported conservatively as unavailable; only size or modification-time changes at open are detected, and there is no post-read revalidation. Missing and malformed entries are findings; observed linked/reparse-point, special, unreadable or changed leaf entries are unavailable rather than traversed. Enumeration, parsing and output are bounded: 1024 generations, 1024 receipts of 4 KiB each, 32 MiB per generation manifest, 64 MiB of manifests in total charged for bytes actually read, 36,867 logical manifest paths and 2,048 library paths enforced during deserialization, and 65,536 unique object references. Repeated paths may share one object digest. Generation and receipt checks are bounded and schema-shaped, including the canonical client path, writer-valid 512-byte library suffixes under `libraries/`, 512-byte single-component index and logging names under `assets/indexes/` and `assets/log_configs/`, and receipt/manifest version agreement; they are not full writer equivalence or payload verification. The operation accepts a cancellation check and returns no summary when the background task is cancelled.

The summary contains only a coverage state (not prepared, readable, partial or unavailable) and counters for generations, receipts and object presence. It omits roots, logical paths, version strings, profile identifiers and payload digests, so the launcher can render it directly. The UI labels the result a local snapshot taken on request and unverified, distinguishes receipt findings from deferred client JAR payloads, and never presents it as a health, repair, reclaim or live-cache verdict. The accessible tree exposes the summary title, each labelled value and the missing-store message.

## Read-only reachability report

`carbon_vanilla::reclaim_report` is a service API separate from **Check game-file storage**. It reads generation, active receipt, and pin records under `game-files-v1` and `vanilla-metadata-v1` and hashes object payloads within scan bounds. It reports referenced, unreferenced, damaged, missing, and indeterminate findings. Only resolved roots contribute to byte totals, and `reclaimableBytes` counts undamaged, unreferenced objects as diagnostic candidates. [PR #331](https://github.com/carbon-mine/carbon-desktop/pull/331) · [Report implementation](../crates/vanilla/src/game/reclaim.rs)

The report observes `instances-v1` and `world-backups-v1` as protected roots without traversing their contents. `leasedBytes` is zero in Slice 1. The report is a read-only snapshot, so any future repair or reclaim still requires the reference and lock checks above.
