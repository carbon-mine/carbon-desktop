# Catalog outage and cancellation recovery

This document defines how Carbon Desktop recovers catalog, acquisition, import and instance-state operations after a provider outage, withdrawal, rate limit, transport failure, storage failure or cancellation. It is a contract for implementation and review. Where a behavior is not implemented or not natively verified, this document states that boundary instead of claiming it.

The Mojang version catalog and game-file acquisition paths are implemented in `crates/vanilla`. Pack import recovery is implemented in `crates/profiles`. The account transport and retry floors are implemented in `crates/account`. The fixed-input instance store and reader leases are implemented in `crates/store`. Cancellation plumbing is implemented in `crates/gpui-launcher`. Third-party catalog clients (Modrinth, CurseForge and other providers) are **not shipped**; only their discovery and design evidence exists. They remain fixture-only or design-only and must not be described as production clients.

## Scope

- Recovery for the Mojang version catalog (`carbon_vanilla::catalog`, `version_catalog`).
- Recovery for game-file preparation and reviewed instance views (`prepare`, `prepare_reviewed_instance`, `prepare_instance_view`).
- Recovery for personal profile import and instance staging (`carbon_profiles::change` with `import`).
- Recovery for the fixed-input instance update store (`carbon_store::apply`).
- Cooperative cancellation through the shell's existing atomic flag.
- Preservation of installed content, player data and prior healthy instance state.

## Non-goals

- No automatic infinite retry and no unbounded backoff loop.
- No silent fallback to stale or unauthenticated source data; any offline catalog fallback is explicitly labelled with `CatalogSource::Fixture` provenance and is non-installable.
- No new provider surface. This contract hardens the clients and stores already built.
- No change to launch, loader installation, gameplay or account sign-in.
- A provider withdrawal is not a local removal. Installed content stays installed, readable and playable.
- No thread kill, no timeout that abandons a lock, and no cancellation that leaves a trusted scratch file.

## Recovery invariants

1. **Verification is never weakened.** Every resumed object is re-verified for exact size and digest before publication. A resumed prefix is re-checked, not trusted.
2. **No partial publication.** A failure before persist leaves the previous complete state in place. Staging and recovery are separate from activation.
3. **Ambiguity is preserved, not guessed.** Any state that cannot be classified returns an error that instructs the player to preserve the library or instance. No branch may delete a directory or file it did not create in this run.
4. **Withdrawal is not deletion.** A withdrawn provider version refuses new acquisition and is reported as a gap. Locally verified content remains installed, readable and playable.
5. **Cancellation is cooperative and bounded.** Workers observe the shared flag between files and in 256 KiB increments. A pending network read may delay cancellation until it returns or times out.
6. **Retry is bounded per object and per operation.** There is no retry after a terminal variant and no unbounded queue.
7. **Provider errors are never raw text.** Messages stay application-defined, as the account transport already does.
8. **Player data is untouched by recovery.** `game/` player files and saves remain siblings of replaceable `content/` trees and are never moved, renamed or deleted by staging, repair or cancellation.

## Failure taxonomy and recovery policy

One typed failure taxonomy is shared by catalog and acquisition operations. Each variant has a fixed recovery policy. The UI must not collapse two variants into one message, and each variant must be producible by a test.

| Variant | Typical cause | Recovery policy |
| --- | --- | --- |
| `Offline` | No verified cache and no connectivity | Terminal for this attempt. Actionable "prepare online once" message. No partial write. |
| `Timeout` | Connect or request timeout | Retryable, bounded, one retry per object. |
| `Transport` | Connection drop, reset, incomplete read | Retryable, bounded. |
| `RateLimited` | HTTP 429 with optional `Retry-After` | One bounded wait derived from the header, floored as in `crates/account/src/device.rs`. Never a loop. |
| `ServerError` | HTTP 5xx | Retryable within the same bounded policy. |
| `Withdrawn` | HTTP 410 or explicit takedown | Terminal and non-retryable. Reported as "this version is no longer offered." Never deletes installed content. |
| `NotFound` | HTTP 404 | Terminal, distinct from `Withdrawn`. |
| `Integrity` | Size, SHA-1 or SHA-256 mismatch | Terminal for this object. Stage discarded. Previous state intact. |
| `Cancelled` | Cooperative cancellation | Not an error state for the library. Verified content stays reusable. |
| `Storage` | No space, sync failure, rename failure | Terminal for this attempt with a distinct message. Previous generation intact. |

### Mojang game-object downloads

A 404 reports a missing game file and a 410 reports a withdrawn file. Both finish after one request. A 5xx or connection failure permits one immediate retry. These rules apply to the individual object being prepared. A locally verified copy is reused before any request, and a failed download leaves the previous file intact. The synthetic loopback tests exercise these outcomes through the acquisition path. Mojang metadata handling and cancellable rate-limit waits require separate qualification. [Object transfer and tests](../crates/vanilla/src/game/transfer.rs)

## Atomic `.part` cleanup

Game-file transfer stages each object in its destination directory and publishes it only after verification.

- `crates/vanilla/src/game/transfer.rs:95-153` (`one`): if a `.{}.game-part` scratch file remains from a killed process, it is discarded before a new attempt. Bytes are then staged in a tempfile with the same prefix, verified for exact size and SHA-1, synced, atomically persisted to the final path, and the directory is synced.
- `crates/vanilla/src/game/transfer.rs:25-59` (`fetch`): one retry on a 5xx or transport failure; a declared content-length mismatch is refused before reading.
- `crates/vanilla/src/game/transfer.rs:155-249` (`objects`): worker pool with an explicit stopped flag; cancellation is checked between files and in 256 KiB increments; the first error is preserved.
- `crates/vanilla/src/game/transfer.rs:180-210`: a cancelled tick returns a reusable-content error rather than a partial result.
- Interruption before publication can leave an unreferenced content object, but never a trusted partial final file. The next acquisition discards the interrupted scratch and re-verifies.

## Journaled import recovery

Pack import uses a journal that is published before any content is written.

- `crates/profiles/src/storage.rs:206-261` (`import`): the `pack-import.json` journal is written before staging. The prospective index size is checked before writing content that recovery must publish later (`:234-240`). A stage failure calls recovery and then reports the error.
- `crates/profiles/src/storage.rs:263-324` (`recover_import`): only the recorded staging name (`.pack-<id>`) may be removed. If the destination directory exists and is complete, the profile index is published or its durability is established. If the destination is missing, a stale stage is discarded. Any inconsistent or ambiguous state is preserved with an explicit error rather than guessed.
- `crates/profiles/src/storage.rs:179-182` (`save`) and `:350-376` (`publish`): the index is staged, synced and atomically renamed; an interrupted scratch file is ignored by readers and replaced on the next write.

## 429/5xx backoff without silent fallback

Rate limiting and server errors are classified as temporary and never collapse into a silent success or stale-data fallback.

- `crates/account/src/transport.rs:150-164`: `Retry-After` is parsed into a duration. HTTP 429 and 5xx return a response with no body and a `retry_after` value. Malformed or absent `Retry-After` yields `Duration::MAX` at the transport boundary; higher-level code applies a bounded floor.
- `crates/account/src/device.rs:11-16`: explicit retry floors, minimum poll interval, and bounded lifetimes (`MIN_POLL`, `RATE_LIMIT_FLOOR`, `TEMPORARY_DELAY_LIMIT`).
- `crates/account/src/device.rs:306-314`: a pending poll returns a `retry_after` duration instead of spinning.
- `crates/vanilla/src/provider.rs:25-85`: one shared deadline across up to two redirects, a 5-second connect timeout, a capped body, and any non-200 status as a typed error. Redirects are re-validated against host and path (`:39-63`). Any non-200 is a typed error, so 410 must be separated here rather than lumped in (`:64-68`).
- `crates/vanilla/src/catalog.rs:279-292` (`cached`): a cached catalog is trusted only when the sidecar matches the stored body's exact byte length and SHA-256 digest. A damaged or relabelled record is ignored and the next source is used, so a partial document is never returned as the catalog.
- `crates/vanilla/src/catalog.rs:358-378` (`version_catalog`): a failed catalog write leaves the previous catalog active and still returns the list that was just verified. Offline with a cold cache returns `Ok(VersionCatalog)` built from the bundled synthetic fixture and explicitly labelled `CatalogSource::Fixture`; fixture entries are display-only and are not installable metadata. The "Connect once to fetch it, then retry offline" error string in this function is reachable only if the bundled fixture itself fails to parse, not on the cold-cache path. `catalog` at `:386-387` delegates to `version_catalog` and inherits the same behavior.
- `crates/vanilla/src/lib.rs:190-195` (`prepare_with`, version-metadata preparation): an offline miss for verified version metadata returns the explicit "Prepare this profile online once, then retry offline." error rather than serving stale data. This is the version-metadata preparation path, not the catalog path.

There is no silent fallback to stale or unauthenticated network data. A network failure during catalog read either uses a verified cache (`CatalogSource::Cache`) or, offline with a cold cache, returns an explicitly labelled bundled fixture (`CatalogSource::Fixture`) whose entries are non-installable display data. No unverified network body is served as a catalog. The actionable offline "prepare online once" error in this area belongs to version-metadata preparation at `crates/vanilla/src/lib.rs:190-195`, not to `version_catalog`.

## Preserving healthy prior instance state

Recovery never disturbs a healthy prior instance, save or setting.

- `crates/store/src/lib.rs:298-324` (`ensure`): verifies before reuse and never re-downloads a healthy object.
- `crates/store/src/lib.rs:326-333` (`healthy`): health is computed from verification, not from a flag.
- `crates/store/src/lib.rs:367-400` (`stage`): journaled prefix, resume re-verifies the prefix, and interruption returns a resumable state.
- `crates/store/src/lib.rs:439-454` (`Cancel`): leaves verified objects reusable and returns the instance to its prior phase.
- `crates/store/src/lib.rs:472-476` (`Activate`): refuses to activate a new generation unless generation A is still healthy, preserving a complete rollback.
- `crates/store/src/lib.rs:402-415` (`protect_backup`): protects player backup data before activation.
- `crates/store/src/lib.rs:638-652` (`acquire_content_lease`): reader leases prevent a repair or activation from disturbing a live reader.
- `crates/vanilla/src/game/transfer.rs:120-153`: a failed transfer preserves previous bytes; interrupted staged downloads are replaced on the next acquisition.
- `docs/vanilla.md:154`: private content staging uses a same-directory stage; an interrupted replacement can leave one previous tree and one partial tree, and the next operation restores the last complete tree, clears the partial stage, verifies the recovered result, and leaves `game/` untouched.

Withdrawal and outage handling never remove or damage already verified content and never make the local library unreadable.

## Cooperative cancellation

Cancellation reuses the shell's existing plumbing rather than inventing a second path.

- `crates/gpui-launcher/src/data.rs:82-87`: `Activity` holds an atomic cancel flag.
- `crates/gpui-launcher/src/main.rs:924-928`: `cancel_task` sets the flag.
- `crates/gpui-launcher/src/main.rs:194-203`: `Task` carries `can_cancel` and `protects_session`.
- `crates/gpui-launcher/src/view.rs:1351-1371`: the Cancel command is bound to a running task.
- `crates/vanilla/src/game/transfer.rs:155-249`: worker pool observes the stopped flag; cancellation is checked between files and in 256 KiB increments.
- `crates/vanilla/src/game/transfer.rs:180-210`: a cancelled tick returns a reusable-content error rather than a partial result.

Cancellation during a `Retry-After` wait returns promptly rather than sleeping the full interval. After the task ends, Cancel is re-enabled for the next run.

## Recovery on reopen

Interrupted work reconciles to either the previous complete state or the completed new state, never a half-published directory.

- `crates/profiles/src/storage.rs:263-324` (`recover_import`): reconciles the journal on reopen.
- `crates/vanilla/src/game/transfer.rs:126-131`: an interrupted scratch file is discarded on the next acquisition.
- `docs/vanilla.md:154`: an interrupted private replacement restores the last complete tree.
- `crates/store/src/lib.rs:380-399`: an interrupted stage returns a resumable state and can be resumed or cancelled.

## Reader leases

A repair or activation never disturbs a live reader.

- `crates/store/src/lib.rs:281-296` (`require_no_readers_using`): checks content leases before replacing a shared object.
- `crates/store/src/lib.rs:638-652` (`acquire_content_lease`): a reader holds an OS file lock while using a selected generation; dropping it releases the lock.

## Unshipped catalog client status

The following are **not shipped** and must not be claimed as production behavior:

- No GPUI view consumes `carbon_vanilla::catalog` or `version_catalog` in the current launcher. The native API exists and is exercised by tests, but there is no production catalog browser or selection surface built on it.
- No third-party catalog client (Modrinth, CurseForge, ATLauncher, packwiz, FTB, Technic) is implemented. Discovery evidence exists in `docs/discovery/README.md`, but live catalog browsing, download, update and export remain unqualified.
- The fixed-input store in `crates/store` is a fixture-only harness. It is not a production network supplier and must never be reachable from a release build.
- The fault-injection origin is test-only and follows the precedent at `crates/store/src/tests/http.rs:1-7`.

Any future catalog client must align with this recovery contract rather than creating a parallel retry, cancellation or recovery path.

## Synthetic offline test matrix

The following cases are required and must each produce the typed variant named:

- 429 with `Retry-After`: exactly one bounded wait, then `RateLimited`, with the counter proving no further request was made.
- 429 with absent or malformed `Retry-After`: bounded floor applied, still one attempt.
- 410: terminal `Withdrawn`, zero retries, installed content byte-identical afterwards.
- 404: terminal `NotFound`, distinct from `Withdrawn`.
- 500 then 200: one retry succeeds and the object is published once.
- 500 twice: terminal `ServerError`, stage discarded, previous state intact.
- Truncated body mid-object: `Integrity` or `Transport`, never a published object; the next attempt reuses the previously verified prefix and re-fetches only what is missing.
- Declared content-length mismatch: refused before reading.
- Connection dropped after headers: same outcome as truncation, with a distinct reason.
- No space and sync failure: `Storage`, previous generation intact.
- Cancel between chunks: `Cancelled`, verified objects reusable, instance unchanged, Cancel re-enabled after the task ends.
- Cancel during a wait for `Retry-After`: returns promptly rather than sleeping the full interval.
- Offline with a warm verified cache: succeeds and reports `CatalogSource::Cache` as the provenance.
- Offline with a cold cache: `version_catalog` succeeds with the bundled synthetic fixture and reports `CatalogSource::Fixture` as the provenance; fixture entries are non-installable and no partial write occurs.
- Offline version-metadata miss in `prepare_with` (`crates/vanilla/src/lib.rs:190-195`): explicit "Prepare this profile online once, then retry offline." error, no partial write.
- Interrupted import then reopen: either the previous complete instance or the completed new one, never a half-published directory.
- Outage while a pack instance is installed: the instance still lists, still opens, and remains visibly blocked only by its existing pack requirement, not by the outage.

## Verification

Runs under the locked workspace test and strict Clippy commands in `docs/ci.md`, and must pass the Desktop CI Gate on all six platforms. No `cargo` command is run by this documentation change.

## Verified anchors

- `crates/vanilla/src/game/transfer.rs:25-59`
- `crates/vanilla/src/game/transfer.rs:95-153`
- `crates/vanilla/src/game/transfer.rs:120-153`
- `crates/vanilla/src/game/transfer.rs:126-131`
- `crates/vanilla/src/game/transfer.rs:155-249`
- `crates/vanilla/src/game/transfer.rs:180-210`
- `crates/vanilla/src/provider.rs:25-85`
- `crates/vanilla/src/provider.rs:39-63`
- `crates/vanilla/src/provider.rs:64-68`
- `crates/vanilla/src/catalog.rs:279-292`
- `crates/vanilla/src/catalog.rs:358-378`
- `crates/vanilla/src/lib.rs:190-195`
- `crates/profiles/src/storage.rs:179-182`
- `crates/profiles/src/storage.rs:206-261`
- `crates/profiles/src/storage.rs:234-240`
- `crates/profiles/src/storage.rs:263-324`
- `crates/profiles/src/storage.rs:350-376`
- `crates/account/src/transport.rs:150-164`
- `crates/account/src/device.rs:11-16`
- `crates/account/src/device.rs:306-314`
- `crates/store/src/lib.rs:281-296`
- `crates/store/src/lib.rs:298-324`
- `crates/store/src/lib.rs:326-333`
- `crates/store/src/lib.rs:367-400`
- `crates/store/src/lib.rs:380-399`
- `crates/store/src/lib.rs:402-415`
- `crates/store/src/lib.rs:439-454`
- `crates/store/src/lib.rs:472-476`
- `crates/store/src/lib.rs:638-652`
- `crates/gpui-launcher/src/data.rs:82-87`
- `crates/gpui-launcher/src/main.rs:194-203`
- `crates/gpui-launcher/src/main.rs:924-928`
- `crates/gpui-launcher/src/view.rs:1351-1371`
- `docs/vanilla.md:154`
