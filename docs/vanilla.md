# Prepare vanilla game files

The version check resolves a saved personal profile's pinned Minecraft version against Mojang's public version listing. It verifies the version JSON and reports the required Java major, the declared client JAR size, the declared asset-index JSON size and the number of library entries. The game file plan resolves the downloads for the current platform. Library entries can have platform rules and the count does not predict the number of files a particular player needs. [Mojang version listing](https://piston-meta.mojang.com/mc/game/version_manifest_v2.json)

The native entry point is `carbon_vanilla::prepare(root, profile_id, offline)`. The shell supplies the app-owned root. The caller provides a profile UUID and an offline flag. Rust reads the version from the saved profile, validates metadata against it, and rechecks the selection before returning. When another operation changes that version during a fetch, the verified object remains reusable while the caller receives a request to prepare the new selection. [Personal profile contract](profiles.md)

## Retrieval and verification

1. Read the selected version's local pin and content object. Check the pin's ID, release type, expected HTTPS source and digest. Rehash the original JSON bytes and validate the internal ID/type and typed Java and size fields.
2. Return a verified cache hit in either mode. An offline miss or damaged object returns an instruction to prepare online.
3. On an online miss, fetch the public listing and require one matching entry with the expected release or snapshot type. The per-version URL must identify that exact version and SHA-1. Fetch only that JSON and check the original bytes against the listing's SHA-1 before publication.
4. Atomically publish the verified object and then its version pin. Reopening and retrying a missing or corrupted regular cache entry performs verification again. Links and special files stop the operation.

Both metadata requests require TLS validation. The only allowed HTTPS hosts are `piston-meta.mojang.com` and `launchermeta.mojang.com`. The listing path is fixed and the version path takes the form `/v1/packages/<sha1>/<version>.json`. A redirect can switch between those hosts while retaining the approved path. The helper permits up to two redirects per request, bounds a complete resource request to 15 seconds, limits an individual connect attempt to five seconds, and caps the listing and version JSON at 2 MiB and 1 MiB respectively. Version selection uses only the profile and the official listing. Subsequent game planning validates the separate asset and game descriptors below.

## Cache and result

The separate `vanilla-metadata-v1` directory contains one regular file per digest under `objects/` and the last accepted descriptor under `versions/`. An OS lock serializes cooperative writers. Each publication stages a file in the destination directory, syncs it, then replaces the destination atomically. Unix also syncs the parent directory. Interruption before pin publication can leave an unreferenced content object. The durable profile version selects the binding on every read. Multiple profiles pinned to the same version reuse the same object.

The HTTPS listing supplies the expected SHA-1 on first retrieval. Offline verification trusts the previously accepted pin in the app-owned cache. It detects damaged bytes and inconsistent identities. This cache assumes the launcher controls its directory. There is no independent signature or freshness claim for an offline pin. A healthy cached version is reused on a subsequent online prepare.

The result reports `profileId`, `version`, `releaseType`, `javaMajor`, `clientBytes`, `assetIndexBytes`, `libraryCount`, `metadataSha1` and `origin` (`network` or `cache`). This step downloads only the public version JSON documents. Account entitlement, a compatible runtime, installation and a qualified runner have separate acceptance gates.

## Version catalog

`carbon_vanilla::catalog(root, offline)` returns the complete advertised version list. `version_catalog(root, offline, fetch)` performs the same read with an injected metadata source. Neither call changes preparation or the selected version of any profile.

The list prefers, in order, a verified local catalog, the public listing while online, and the bundled synthetic fixture while offline. The fixture keeps offline and CI runs deterministic; its ids are not real Minecraft versions and its source is reported as `fixture`. A cached catalog is trusted only when its sidecar record matches the stored body's exact byte length and SHA-256 digest. A damaged or relabelled record is ignored and the next source is used instead, so a partial document is never returned as the catalog.

The catalog lives under the existing `vanilla-metadata-v1` root.

| Path | Contents |
| --- | --- |
| `catalog/version_manifest_v2.json` | The accepted listing bytes, unchanged. |
| `catalog/version_manifest_v2.meta.json` | `sha256`, `fetchedAt`, `source` and `bytes` for that body. |

The body is published before its sidecar with the same lock, staging and atomic replace as the version cache. The catalog shares that lock with preparation, so a call waits for an in-flight preparation and holds the lock during its own request. A catalog write never reads, rewrites or removes a version pin under `versions/` or `objects/`. A failed write leaves the previous catalog active and still returns the list that was just verified.

Every entry carries the advertised id, category, metadata URL, SHA-1, release time and last-modified time. The category is a `release`, `snapshot`, `oldBeta`, `oldAlpha` or `unknown` value that retains unrecognised text. Validation is the same check preparation applies to a version pin: a non-empty id, a 40-character lowercase hexadecimal digest, the exact `/v1/packages/<sha1>/<id>.json` path on `piston-meta.mojang.com` or `launchermeta.mojang.com` over HTTPS, and no second entry with the same id. An entry that fails is dropped from the selectable list and reported as a typed `knownGaps` record instead. Beta and alpha categories are catalogued only; private game-file preparation still refuses their launch formats.

Versions are ordered newest first by `releaseTime`. Entries the listing does not date keep manifest order after the dated ones, so repeated parses of the same bytes produce the same catalog. Each gap records its id, advertised category, a `reason` and whether the listing advertised official metadata for it. The reasons are `missingMetadata`, `invalidDigest`, `unapprovedSource` for a host or path mismatch, `duplicateId` and `pinnedVersionMissing`. The last one is recorded through `record_missing_pin(id)` for a profile pin the catalog does not list, so an unavailable pin is reported instead of being silently remapped. Reading the catalog does not read or create personal profile files.

Only the public listing is requested, under the existing 2 MiB cap. The catalog reports `latestRelease`, `latestSnapshot`, `versions`, `knownGaps`, `fetchedAt` and `source` (`network`, `cache` or `fixture`). Both latest values are the listing's own strings, so an advertised latest that failed validation stays visible there while being absent from `versions` and present in `knownGaps`.

### Version readiness projection

`carbon_vanilla::readiness(catalog, reviewed, support)` is an advisory, listing-only projection of the version catalog. It is not admission, not preparation and not a selection authority, and it has no production consumer in S1: the picker, pack import, setup, play and launch paths do not call it. Exact admission remains `corpus::reviewed(raw)` at launch, where the metadata bytes are hashed.

The projection keeps four levels separate. A row records that the catalog lists the version (borrowing its id, kind, URL and SHA-1), whether the supplied reviewed slice contains the id, the Java accessibility of that reviewed major (`managed`, `unmanaged` or `unknown`), and the qualification of a supplied platform label (`qualified`, `notQualified` or `unknown`). Corpus membership is not admission: the catalog carries only the manifest URL and SHA-1, while admission compares the metadata SHA-256. Java accessibility does not say a runtime is installed or leased, and platform qualification does not say the version is playable.

The projection is pure and total. It reads no host, static corpus, clock, path, provider, cache or environment state; the caller supplies the reviewed facts, the platform label and the managed Java majors. It performs no I/O, returns a report for empty or unknown inputs without panicking, and keeps catalog gaps as a separate ordered list rather than attaching them to a row. A reviewed id the catalog does not list is reported separately.

Fixture entries are not installable metadata. A fixture catalog keeps `source = fixture` on every row and gains no preparation claim. The projection changes no selectable version, no profile and no persisted field.

## Import an existing vanilla client JAR

After preparing a profile, select its exact vanilla client JAR in the native file dialog. The Rust side opens the chosen regular file and passes a read-only handle to the importer. The importer compares its actual size and SHA-1 with the client descriptor in the reverified version metadata. It stages matching bytes under `vanilla-metadata-v1/clients/`, syncs and atomically publishes the file under its digest, then reads and verifies the published object. An existing healthy cache entry can satisfy multiple profiles. On repeat import, both the selected file and that cached object must verify. An invalid selection leaves the existing copy untouched.

The native signatures are `open_client_file(path)`, `import_client(root, profile_id, file)` and `client_status(root, profile_id)`. The file picker supplies the path. The webview receives a profile ID, version, expected byte count, expected SHA-1 and one of three status values.

| Status | Observation |
| --- | --- |
| `missing` | The cache has no object for the pinned client digest. |
| `verified` | A fresh bounded read verified the cached object's exact size and SHA-1. |
| `repairNeeded` | An ordinary cached file has a different size or digest. Select the exact client JAR to repair it. |

A missing metadata pin, unexpected cache file type or file-access failure returns an error. Expected size mismatch is rejected before copying. File reads are capped by the pinned size plus one byte, with a 256 MiB ceiling. This operation imports a single user-selected file. It never downloads the client, opens the JAR as executable code, changes the source file or accesses a world. The full preparation flow below can acquire the client directly from Mojang.

## Native bridge review

The local main-window capability grants named setup commands. The version check receives a saved profile UUID and the offline choice. The JAR import receives a UUID and opens a parented native file picker. Cancelling the picker returns an empty result. The chosen path stays in Rust, and the frontend receives status and descriptor data. The shell and store both check the selected profile version when asynchronous work crosses a picker or preparation step.

Review identified a case where copying a client or selecting Java succeeded but assembling the refreshed setup report could fail. The commands now identify the completed action and ask the player to recheck setup. A failed mutation clears the old report in the view. The Java installation progress event targets the main window and carries a profile ID and byte counts. The job ownership test verifies that cancellation applies only to the matching profile and that completing a job releases the slot.

The setup report continues to carry the account and protected-launch blockers. A selected Java folder's compatibility status describes its declared release metadata and expected binary's presence. It provides no observation of running that binary.

## Review and prepare the complete game file set

Preparation is manual today. The [CDESK-118 proposal](preparing-instance-states.md) describes automatic preparation after creation or eligible pack import and how offline retry would work.

Open the saved profile's setup, review the game file plan and choose preparation. The plan fetches verified version and asset-index JSON as necessary. It shows the host platform, applicable library file count, asset names and unique objects, logging configuration count, and total unique files and bytes. Plan totals include the client JAR and asset index. Two asset names or library paths may reference the same content.

The native planning call is `game_file_plan(root, profile_id, offline)`. The shell passes its result's `metadataSha1` to `prepare_reviewed_instance(root, profile_id, offline, metadata_sha1, on_progress)`. The core rebuilds the plan from reverified local JSON and checks that digest before starting a payload operation. A profile change during acquisition prevents the old plan from being recorded for the new selection. The UI receives progress for the requesting profile and can cancel that job. The shell supplies the library root.

| Required content | Approved HTTPS source |
| --- | --- |
| Client JAR and declared client logging configuration | `piston-data.mojang.com`, exact object digest and filename |
| Libraries and declared native classifiers | `libraries.minecraft.net`, exact reviewed library path |
| Asset index | The metadata hosts above, exact digest and index ID |
| Asset objects | `resources.download.minecraft.net`, path derived from the index digest for each asset |

The planner applies Mojang's ordered OS and architecture rules and preserves classpath order. It resolves any required native classifier for the platform. Unsupported rule fields and legacy virtual asset layouts stop preparation. The index is limited to 8 MiB. A game plan is limited to 32,768 unique files, 256 MiB per file and 16 GiB total. Up to eight workers stream and check content concurrently. Payload requests require HTTPS and reject redirects. Each attempt has a six-second connect timeout and a 120-second request timeout. Workers check for cancellation between files and in 256 KiB increments while transferring or hashing a large object. A pending network read can delay cancellation until that read returns or times out.

For each digest the worker verifies the exact length and SHA-1 of existing bytes. An online retry fetches missing or damaged files, stages bytes in the destination directory, then syncs and atomically publishes each verified file. A failed transfer preserves the previous bytes. Interrupted staged downloads are replaced on the next acquisition of that object. The offline path reads every required object during a successful verification and opens no network client. A failure identifies the object to repair online. Progress and result byte counts record completed verified objects. Requests for version metadata and the asset index made while planning are outside the subsequent transfer counters.

Shared game objects live under `game-files-v1/objects/<prefix>/<sha1>`. The client uses the same digest store as the optional file import. After verification the core publishes a logical file map in `game-files-v1/generations/` and then a profile receipt in `game-files-v1/active/`. The file map records the client digest, library classpath order, native archive names and provider logical paths. An OS lock serializes prepare jobs. Other profiles can reuse the same bytes. Cancellation or failed verification leaves already verified objects available for retry. The overview's `has_game_install` checks for a matching receipt and file map. An explicit offline check establishes current byte integrity.

The cache operation covers file acquisition and verification. The private preparation below gives each profile its own logical files. The application packages contain launcher code. Acquired game files stay in the app-owned library.

## Repeat the checks

```sh
cargo test --locked -p carbon-vanilla
cargo test --locked -p carbon-vanilla live_mojang_metadata_and_offline_reopen -- --ignored --nocapture
cargo test --locked -p carbon-vanilla live_mojang_version_catalog_and_offline_reopen -- --ignored --nocapture
cargo test --locked -p carbon-vanilla live_public_game_plans -- --ignored --nocapture
cargo clippy --locked -p carbon-vanilla --all-targets -- -D warnings
```

The deterministic tests use a disposable library and an injected metadata source. The catalog tests parse a synthetic manifest fixture, including deliberately invalid entries, and reopen a published catalog offline. The import tests use inert locally generated bytes with a test pin. They cover same-length corruption, size mismatch, repeated verification, shared reuse, repair, preservation of existing bytes on a rejected import and refusal to replace a special cache entry. The opt-in live check creates three temporary profiles, prepares their public metadata through the native library, then reopens each offline and compares its digest. It uses no account or credentials. The separate live plan check retrieves the asset index for every offered version and reconstructs each plan offline. Game preparation fixtures exercise aliases, platform rules, native classifiers, stale reviewed pins, source and size rejection, cancellation, interrupted staging, corruption, selective repair and profile changes before activation. The opt-in catalog check fetches the public listing, then reopens the same catalog offline.

## Native Windows live check

On 26 November 2026 the native Windows library fetched the official listing and immutable version JSON for each selection below. All three reported `network` on first use and `cache` on the offline reopen. The sizes are bytes declared in the verified metadata. The test did not fetch those payloads.

| Version | Type | Required Java | Client bytes | Asset-index bytes | Listed libraries | Verified metadata SHA-1 |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| 1.20.4 | release | 17 | 24,445,539 | 438,086 | 88 | `829b544d7c453c4d86ee106f0ee2eef16ba90b74` |
| 26.3 | release | 25 | 41,483,720 | 597,235 | 114 | `8696584e8d2da5726487597e6c5777480387ec22` |
| 24w14a | snapshot | 21 | 26,340,437 | 446,764 | 96 | `a19842623bd07c282b13f4f651adc4136f7694cf` |

## Current corpus pins on 14 December 2026

On 10 December 2026 Mojang republished the `26.3` and `24w14a` version JSON with only a new asset-index revision: same index id and byte size, new SHA-1, language-file objects only; client JAR, libraries, arguments, Java major, `id`, `type` and the version document's `time` and `releaseTime` are unchanged. The launch corpus now admits the new revision as canonical and keeps the previously pinned revision accepted by its exact SHA-256 while Mojang still serves it. Every revision is admitted by exact digest and planned with the canonical Java major. The `1.20.4` revision is dual-accepted too: on 14 December 2026 the served canonical revision is `2a73e00c6b7ac239784f0c5c4a2450e5b47f916c` (asset index `12`, SHA-1 `952468fc2fccc32e8ebca6a09f89e10cb12c7536`, totalSize 659,638,773) and the previously pinned revision `829b544d7c453c4d86ee106f0ee2eef16ba90b74` (asset index `12`, SHA-1 `52cf7c68811a1743536f7b01630ae8d069800e4d`, totalSize 659,597,921) remains accepted by exact SHA-256 while Mojang still serves it. The 26 November 2026 table above records the historical live check against the revisions pinned then and is not rewritten by this note.

| Version | Canonical metadata SHA-1 (asset-index SHA-1) | Still-accepted legacy SHA-1 (asset-index SHA-1) |
| --- | --- | --- |
| 1.20.4 | `2a73e00c6b7ac239784f0c5c4a2450e5b47f916c` (`952468fc2fccc32e8ebca6a09f89e10cb12c7536`) | `829b544d7c453c4d86ee106f0ee2eef16ba90b74` (`52cf7c68811a1743536f7b01630ae8d069800e4d`) |
| 26.3 | `a49f7d618fe9028d0a983d6dc24c8194b0e5dfb7` (`4ae5e74d691076cb661cb15ddcc3f6a29cc231c1`) | `8696584e8d2da5726487597e6c5777480387ec22` (`7b1c46ecb5292e80d36be4ccd18118f3d7b555aa`) |
| 24w14a | `59e2624af0d5edb24d4cfd25c4120d5f1c45abb6` (`7114568ee622fa29bad9909a6781d63d8990b144`) | `a19842623bd07c282b13f4f651adc4136f7694cf` (`613cfaa34b50b4890e6c5e561de4523627976f11`) |
| 1.21.1 | `c3450e3aea95635510c29b470bb2b720023876e5` (`8d51ecfd7ea11496c9b5a878e25f9d8ea111a518`) | none |
| 1.20.1 | `da2429a8f122eb71e48cf7f70a996536fba55088` (`2becc3593e315ccce95cded204d1527bdd2d1a8e`) | none |

A legacy revision is removed only in its own reviewed change after its URL stops serving the pinned bytes.

## Game files verified on 26 November 2026

Public metadata planning succeeded on native x86-64 Windows and on the x86-64 Linux build running under WSL2. Every row includes one client JAR, one asset index and one logging configuration. The 1.20.4 index contains 3,813 asset names referencing 3,790 distinct objects.

| Host | Version | Library files | Unique asset objects | Unique files | Total unique bytes |
| --- | --- | ---: | ---: | ---: | ---: |
| Windows | 26.3 | 74 | 5,149 | 5,226 | 617,783,881 |
| Windows | 1.21.1 | 70 | 3,890 | 3,963 | 922,881,420 |
| Windows | 1.20.4 | 64 | 3,790 | 3,857 | 746,755,015 |
| Windows | 1.20.1 | 64 | 3,577 | 3,644 | 738,787,077 |
| Windows | 24w14a | 69 | 3,864 | 3,936 | 754,691,566 |
| WSL2 Linux | 26.3 | 66 | 5,149 | 5,218 | 613,339,726 |
| WSL2 Linux | 1.21.1 | 56 | 3,890 | 3,949 | 918,086,753 |
| WSL2 Linux | 1.20.4 | 52 | 3,790 | 3,845 | 743,530,969 |
| WSL2 Linux | 1.20.1 | 52 | 3,577 | 3,632 | 735,979,239 |
| WSL2 Linux | 24w14a | 55 | 3,864 | 3,922 | 749,896,899 |

The native Windows 26.3 run started with an empty dedicated review library. After the plan fetched the index, preparation fetched 617,186,646 bytes from the official endpoints and reused the 597,235-byte index. Every required file passed exact-size and SHA-1 verification. A second pass verified all 617,783,881 bytes offline with zero fetched bytes. Repeating through the reviewed-pin bridge's core function also verified all 5,226 files offline. The remaining rows cover planning and metadata only. Gameplay, native Linux desktop use and live account entitlement have separate acceptance requirements.

To reproduce the full 26.3 preparation and offline repeat, run the following opt-in test on Windows. It retains content under the checkout's ignored `.artifacts/game-files-review-26-3/` directory. Allow at least 700 MiB of free disk space and network access for a cold run. Running it again reuses verified files.

```sh
cargo test --locked -p carbon-vanilla live_full_official_game_files_and_offline_repeat -- --ignored --nocapture
```

## Prepare a private profile game directory

The native `prepare_reviewed_instance(root, profile_id, offline, metadata_sha1, on_progress)` operation verifies or acquires the reviewed cache and then prepares the profile's private version of that content. A plan review still resolves public metadata and the asset index before a player approves preparation. The offline option checks both the cached files and the private content. The result keeps the existing transfer counts and adds `instanceView` with the profile UUID, version, host platform, metadata SHA-1, private logical file count and copied, reused and total bytes. Plot progress with the counters for the current phase. The view phases are `verifyingView`, `copyingView` and `activatingView`, and their totals are separate from the provider cache totals.

`has_instance_view(root, profile_id)` checks for a matching cache receipt, a private content receipt and the small private version JSON. Use explicit verification for full file integrity. A profile that already had a shared cache receipt can reuse those bytes to make its private directory. The cache APIs `has_game_install` and `prepare_reviewed_game_files` still describe the provider cache.

The trusted native API `prepare_instance_view(root, profile_id, expected_metadata_sha1, on_progress)` checks the prepared cache plan offline and returns the paths plus the summary. Keep the returned value alive while using those paths. Its OS file lease prevents another cooperative operation from replacing that profile's content during use. The shell supplies the app-owned library root. The webview may receive the statistics and identifiers from the summary.

| Private path under `instances-v1/<profile UUID>/` | Contents |
| --- | --- |
| `game/` | Persistent working directory for that profile's saves, settings, logs and other player files. |
| `content/versions/<version>/` | The verified client JAR and original pinned version JSON. |
| `content/libraries/` | Host-selected archives in the logical Maven layout. The native result returns the metadata's library order followed by the client JAR. |
| `content/assets/` | Object digests by prefix, the pinned `indexes/<id>.json` and the reviewed client configuration in `log_configs/`. |
| `content/natives/` | Empty managed native directory for these plans. A later protected runner must provide its own permitted writable native scratch for libraries that extract themselves. |
| `content/.carbon-view.json` | Identity of the profile, pin and platform bound to the private tree. |

Every ordinary private file is copied and verified against its source descriptor on first publication. The private copy has no links to the cache. A reuse verifies every expected file and both local records, rejects linked entries, and checks the directory inventory. To repair ordinary private corruption, copy a fresh tree from the cache. If the selected cached object is missing or damaged, an online game preparation repairs the cache before retrying private activation. A valid private tree can be independently reverified from its stored bytes by the native offline view API.

A same-directory stage contains each verified new tree. The operation checks cancellation during copy and hashing and checks the selected profile and pin immediately before committing. The final tree appears by rename after all files verify. An interrupted replacement can leave one previous tree and one partial tree. The next operation on that profile restores the last complete tree if necessary, clears the partial stage and verifies the recovered result. The directory used for player files is a sibling of the replaceable tree. Staging and repair leave its contents untouched. Keep player files in `game/`; `content/` is replaceable app-owned storage. Private content is bounded to 32,768 files and 16 GiB per profile, including logical aliases and the two small records. Allow additional space for a complete replacement beside an existing tree.

Current private preparation targets Windows and GNU/Linux x86-64. Supported modern LWJGL native JARs belong to the ordinary ordered library classpath. If metadata requires the older extraction-classifier flow, the service reports that the layout is unsupported before beginning combined preparation. It extracts no downloaded archives and neither builds a Java command nor consumes credentials. A protected runner still has to grant the sandbox specific access to the returned game directory and verified files, supply private writable native scratch, and independently resolve launch and account requirements. [LWJGL packaged native libraries](https://github.com/LWJGL/lwjgl3/blob/master/README.md)

### Installed content

`carbon-content` manages only mods in `game/mods` and their disabled counterpart `content-disabled/`. The sidecar `instances-v1/<profile UUID>/content-index.json` is a bounded, schema-v1 record of exact filenames, sizes, SHA-1/SHA-512 digests, origin and enabled state. It accepts at most 4096 records, 256 MiB per file and 2 GiB in total, and is refused above 1 MiB. Parsing rejects unknown fields, unsafe path components, case-insensitive duplicates and provider identities that are not exact eight-character identifiers.

`inspect` is read-only and classifies each record as ready, missing, damaged, interrupted, name-conflicting or unsupported, while listing untracked files. `verify` re-digests one ordinary file without writing. `add_local` copies exactly one `.jar` with an exclusive destination and records it as a local, enabled mod; a failed copy leaves no record. `set_enabled` moves the file between `game/mods` and `content-disabled/` after re-checking its digest, and repeating the current state is a no-op. `remove` renames the bytes into `removed/<batch>/` with a manifest before dropping the record; all operations take the shared or exclusive `view.lock` lease and use the stored generation as a compare-and-swap token. No operation opens a content file as an archive or executes it.

### Verify the private view

```sh
cargo test --locked -p carbon-vanilla
cargo test --locked -p carbon-vanilla live_private_26_3_view_from_public_cache -- --ignored --nocapture
```

The second command uses the dedicated public 26.3 cache from the preceding test and opens no network client. It copies the full version files per platform, then reopens the directory, verifies the private bytes and reads an isolated state sentinel. Tests with inert input also exercise a stale pin, missing receipt, profile changes, interrupted staging, cancellation, same-length corruption, failed cache repair, legacy classifiers, and preservation of sample saves and settings. The Unix fixture refuses a symbolic link to an outside file.

All five offered version plans passed private layout validation against public metadata on native Windows x86-64 and WSL2 Linux x86-64. Version 26.3 was also fully materialized and verified from each platform's existing public cache. In both runs the classpath included the host's native JARs, the cache was read offline and a second pass reused all private files while preserving the state sentinel.

| Host | Private files | Private bytes | Copy from cache | Reopen and verify |
| --- | ---: | ---: | ---: | ---: |
| Native Windows | 5,228 | 617,829,523 | 20.8 s | 8.9 s |
| WSL2 Linux | 5,220 | 613,385,366 | 102.7 s | 62.1 s |

These are single observed runs. The unprivileged WSL process read and wrote the review library on the mounted Windows drive. Native Linux desktop and game execution still require separate verification.
