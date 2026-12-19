# Modrinth pack round-trip qualification contract

This document records the Carbon pack crate's round-trip behavior, the data it preserves or omits, and the separate checks needed to qualify interchange with an independent launcher.

**Current status.** [PR #266](https://github.com/carbon-mine/carbon-desktop/pull/266) merged a typed export review, deterministic archive writer, and synthetic Carbon-to-Carbon round-trip tests in `carbon-pack`. The GPUI export command and its review flow remain pending. The independent-launcher matrix has no recorded run, so CDESK-42's independent-consumer acceptance check remains open.

## Scope and non-goals

The contract covers one operation: produce a spec-conformant `.mrpack` from an instance Carbon already imported, then reopen that archive elsewhere. It targets the same bounded client-side subset the importer accepts today.

Non-goals:

- **No new format.** Export targets Modrinth pack format version 1 only.
- **No re-derivation of the index.** Export validates the stored index and serializes its JSON values with the `files` array in path order.
- **No invented files.** Export never downloads a declared artifact, never fabricates a payload, and never bundles a file the importer refused.
- **No server semantics.** `server-overrides/` is not produced. Server-side pack behavior stays out of scope until the client subset is stable.
- **No execution.** Export reads and hashes bytes. It never opens a jar as code and never runs an installer, processor or game.
- **No personal-data sanitization claim.** Personal-data classes are excluded by construction (see below). Content inside included pack directories is exported as authored, including any player-specific value a mod config happens to contain.
- **No support claim beyond evidence.** A third-party tool has not accepted a Carbon export until the matrix below records it. No document may imply otherwise.

## Implementation status

| Capability | Status | Anchor |
| --- | --- | --- |
| Pack review from a selected file | Implemented | [`review_file`](../crates/pack/src/lib.rs#L362-L364) |
| Pack import into a new instance | Implemented | [`import_reviewed`](../crates/pack/src/lib.rs#L366-L460) |
| Stored index bytes, source digest and override provenance | Implemented | [Pack import](../crates/pack/src/lib.rs) writes `modrinth.index.json`, `pack.sha256` and `pack.overrides.json`. |
| Client/common override merge with client precedence | Implemented | `crates/pack/src/lib.rs:170-184` |
| Import independence and personal-path refusal tests | Implemented | [`imports_reviewed_client_contents_into_independent_persistent_profiles` and `changed_archives_or_personal_paths_never_publish_an_instance`](../crates/pack/src/lib.rs#L571-L645) |
| Deterministic export writer | Implemented in `carbon-pack` | [`export_instance`, `export_reviewed`](../crates/pack/src/export.rs). The latter compares the reviewed source snapshot before writing. |
| Typed export review and omissions | Implemented in `carbon-pack` | [`review_export` and `ExportReview`](../crates/pack/src/export.rs) expose counts, warnings, an opt-in requirement and readiness. |
| Self round-trip and determinism | Synthetic tests implemented | [`export_round_trips_index_and_overrides`, `overrides_only_export_is_byte_identical_when_reexported`, `destination_is_never_overwritten_without_replace_and_exports_are_deterministic`](../crates/pack/src/export/tests.rs) |
| GPUI export command and review flow | Pending | No GPUI caller for the pack export APIs. |
| Independent-launcher verification | **Not run — external gate** | Blocks the CDESK-42 acceptance clause |

The [synthetic tests](../crates/pack/src/export/tests.rs) also cover preserved references in `artifacts_keep_declared_references_and_report_local_state`, override omissions in `missing_or_drifted_overrides_refuse_the_write_unless_explicitly_omitted`, untracked content exclusion in `untracked_game_files_are_counted_but_never_archived`, and refusal to write after a reviewed index change in `a_preview_refuses_the_write_when_the_instance_changed`.

## Format surface

The archive has one fixed manifest name, `modrinth.index.json`. The importer retains the original index bytes. The exporter uses the typed `Index` and `Artifact` model for validation and serializes the parsed JSON value, which retains uninterpreted members and sorts `files` by path. JSON formatting, object member order and the original `files` order can change. [Pack importer](../crates/pack/src/lib.rs) · [Export index handling](../crates/pack/src/export.rs)

### Index fields

| Field | Import treatment | Round-trip class | Export contract |
| --- | --- | --- | --- |
| `formatVersion` | Must equal `1` (`crates/pack/src/lib.rs:215-222`). | Preserved | Re-emit `1`; refuse any other value. |
| `game` | Must equal `minecraft` (`crates/pack/src/lib.rs:215-222`). | Preserved | Re-emit `minecraft`; refuse any other value. |
| `versionId` | Bounded label. | Preserved JSON value | Re-emit the stored value. |
| `name` | Bounded label that must equal its trim and fit 80 characters. | Preserved pack name | Re-emit the pack name from the stored index. A later local rename only changes the profile display name. |
| `dependencies.minecraft` | Required and parsed as a game version. [Version parsing](../crates/pack/src/lib.rs#L223-L230) | Preserved | Re-emit the validated version from the stored index. The profile editor separately protects the version of an imported profile. |
| `dependencies.<loader>` | At most one key from `forge`, `neoforge`, `fabric-loader` or `quilt-loader`, with a validated version. [Loader handling](../crates/pack/src/lib.rs#L303-L329) | Preserved | Re-emit the key and value. The import review shows the loader requirement and reports installation pending. |
| Other dependency keys | Refused by [import loader validation](../crates/pack/src/lib.rs#L303-L316). | Refused on normal import | The exporter preserves stored dependency members. Re-import applies its own loader and dependency rules. |
| Unknown index members | Ignored by the typed parse and retained in the stored bytes. | Preserved JSON values | Serialize alongside interpreted members. |
| `files` | At most 4096 descriptors (`crates/pack/src/lib.rs:219`). | Declaration preserved; payload omitted | Re-emit the declaration. Payload handling is described below. |

### File descriptors

Each `files[]` entry describes a downloadable artifact. The importer validates the declaration without acquiring the bytes. [Artifact schema](../crates/pack/src/lib.rs#L39-L47)

| Member | Import treatment | Round-trip class | Export contract |
| --- | --- | --- | --- |
| `path` | Must pass path validation, be case-insensitively unique and, for client-supported files, sit under a game-owned directory. [Path checks](../crates/pack/src/lib.rs#L266-L283) | Preserved declaration | Re-emit unchanged. Never reclassify a path. |
| `fileSize` | The 1 TiB import total includes every client-supported declaration, even those with a winning override. It excludes `client: unsupported`. [Import limit](../crates/pack/src/lib.rs#L277-L290) | Preserved declaration | Export calculates its 1 TiB total across all declarations, including `client: unsupported`. [Export limit](../crates/pack/src/export.rs#L321-L330) |
| `hashes.sha1` | Required, 40 hex characters. [Digest checks](../crates/pack/src/lib.rs#L235-L251) | Preserved declaration | Re-emit unchanged. Local checks can classify a file against the declared digests without changing them. |
| `hashes.sha512` | Required, 128 hex characters. [Digest checks](../crates/pack/src/lib.rs#L235-L251) | Preserved declaration | Same rule as `sha1`. |
| `downloads` | Non-empty list of HTTPS URLs with a host and no userinfo. [Download validation](../crates/pack/src/lib.rs#L251-L267) | Preserved declaration | Re-emit unchanged. Export performs no network access. |
| `env` | Optional `client`/`server` map with `required`, `optional` or `unsupported`. The importer treats absent `client` values as client-supported. [Environment checks](../crates/pack/src/lib.rs#L271-L279) | Preserved declaration | Re-emit unchanged. |
| Payload bytes | Import counts a declaration as pending only if it supports the client and no winning override has that path. [Pending count](../crates/pack/src/lib.rs#L277-L285) · [Synthetic count test](../crates/pack/src/lib.rs#L532-L551) | **Omitted** from the export archive | The typed review reports aggregate verified, mismatched and absent local file counts. Every declared reference remains in the index. |
| Override digests | Import records winning override size and SHA-256 in `pack.overrides.json`. | Local provenance | The writer verifies selected override bytes against the receipt. The archive carries the selected bytes without adding receipt digests to its index. |

### Archive entries

| Entry class | Import treatment | Round-trip class | Export contract |
| --- | --- | --- | --- |
| `modrinth.index.json` | Required and capped at 256 KiB (`crates/pack/src/lib.rs:199-212`). | Preserved JSON values | Emit the serialized index first with its `files` array sorted by path. |
| `client-overrides/...` | Collected as client content under the allowed game directories. | Winning bytes and client layer preserved | With opt-in, emit verified client winners under `client-overrides/`. |
| `overrides/...` | Collected as common content under the same path rules. | Winning bytes and common layer preserved | With opt-in, emit verified common winners under `overrides/`. A common entry shadowed at import is lost. |
| `server-overrides/...` | Archive names and entry types are checked. Only common and client override entries are copied. [Archive inspection](../crates/pack/src/lib.rs#L145-L184) | **Omitted** | Never emit. |
| Other root entries | Structurally validated, then ignored. | **Omitted** | Never emit. Unknown entries are dropped rather than copied. |
| `pack.sha256` and `pack.overrides.json` | Carbon stores the source archive digest and the winning override receipt in the instance root. | **Omitted** as Carbon-local records | Compare the archive digest recorded in both receipts before planning. Neither receipt is archived. |
| Directory entries | The importer accepts modes `0`, `0o040000` or `0o100000` after applying the file-type mask. [Entry validation](../crates/pack/src/lib.rs#L145-L154) | Not normative | Emit regular file entries only. |
| Duplicate, overlapping, encrypted or link entries | Refused. [ZIP validation](../crates/pack/src/lib.rs#L128-L169) | Refused | The writer must fail rather than emit one. |
| Timestamps, compression, entry order, extra fields | Not interpreted. | **Lossy** — no semantic value | Fixed by the writer for determinism (below). |
| Aggregate archive digest | Recorded as `PackReview.sha256`. [Import review](../crates/pack/src/lib.rs#L331-L340) | Recomputed from exported bytes | The result can match a prior archive digest when the bytes are identical. [Export digest](../crates/pack/src/export.rs#L748-L772) · [Byte-identical re-export test](../crates/pack/src/export/tests.rs#L207-L237) |

### The override layer decision

The importer merges common and client overrides into the instance game directory. The receipt records each winning file's layer, size and SHA-256. Export uses that recorded layer for each verified override. When a client path shadows a common path, only the client winner and its bytes survive the import. [Import and receipt](../crates/pack/src/lib.rs) · [Archive entry naming](../crates/pack/src/export.rs)

## Instance-side mapping

An import stores only what the next export needs plus the personal profile record.

| Stored item | Location or type | Role in export |
| --- | --- | --- |
| Original index bytes | `instances-v1/<id>/modrinth.index.json` | Source of declared pack metadata. Export validates and serializes the parsed JSON values. |
| Archive receipt | `instances-v1/<id>/pack.sha256` | Holds the original archive digest. A mismatch with the override receipt refuses export. |
| Override provenance | `instances-v1/<id>/pack.overrides.json` | Records winning paths, layers, lengths and SHA-256. Legacy instances without the receipt are refused. |
| Merged override bytes | `instances-v1/<id>/game/<path>` | Candidate payloads must be recorded in the override receipt and pass verification. The preview separately counts untracked game files with a bounded scan. |
| Import summary | [`ImportedPack`](../crates/profiles/src/lib.rs#L105-L109) | Supplies review context. The stored index supplies the archive declarations. |
| Profile identity and launch settings | [`Profile`](../crates/profiles/src/lib.rs#L174-L195) | Stored locally and excluded from the archive. |
| Folders, targets, Java choice, library mode | Personal indexes | Local only. Never exported. |

The import itself is a staged, journaled publication: content is written under a staging directory, finalized, then renamed, and an interrupted import is recovered under the same identity (`crates/profiles/src/storage.rs:206-261`). This matters to export only because the writer can assume a published instance is complete or explicitly recoverable, not half-written.

## Export writer in `carbon-pack`

The crate exposes `review_export`, `export_instance` and `export_reviewed`. Review and write share a planner. The reviewed write rebuilds the plan and compares the reviewed snapshot of index bytes, receipt bytes and selected profile metadata. The writer rechecks included override size and digest while copying.

### Review and write behavior

1. **Validate the index and receipts.** The planner checks the saved index's format, game, Minecraft version, artifact paths, digests, environments and HTTPS references. Receipt validation checks recorded paths, sizes and source digest agreement with `pack.sha256`. The archive digest in the receipts does not authenticate the current index or its publisher.
2. **Select verified receipt entries.** Payload candidates come from valid override receipt entries in `config`, `mods`, `resourcepacks`, `shaderpacks`, `defaultconfigs` and `kubejs`. Invalid receipt paths and case aliases fail validation. The file-open check rejects final-component symlinks on Unix, final-component reparse points on Windows, and nonregular files. A separate bounded walk counts untracked files, with invalid untracked names outside receipt validation. [File-open checks](../crates/pack/src/overrides.rs#L189-L219) · [Untracked scan](../crates/pack/src/export.rs#L640-L678)
3. **Classify local files.** The planner counts verified, absent and mismatched declared artifacts without changing their recorded references. Override verification uses the recorded size and SHA-256. Missing or modified overrides block a strict write. Explicit permission to omit them allows a write with aggregate omission counts.
4. **Bound the archive.** The planner caps the stored index at 256 KiB and the sum of all declared artifact sizes at 1 TiB. The writer caps the archive at 16 MiB, 4096 entries and 64 MiB of unpacked output.
5. **Return a typed review.** `ExportReview` reports identity fields, counts, byte totals, warnings and whether the chosen options allow a write. The GPUI workflow for presenting this review and choosing a destination remains pending.
6. **Stage the write.** The writer builds and syncs a temporary file beside the destination before renaming it. At preflight, an existing destination requires replacement to be enabled and the path to be a regular file.

### Determinism

Two exports of an unchanged instance must be byte-identical. That requires all of:

- index first, followed by override entries in source path order
- fixed timestamp of January 1, 2020
- deflate compression
- Unix ZIP attributes for regular files with mode `0644`

Tests compare repeat export bytes and the bytes from re-exporting an imported overrides-only fixture. [Writer options](../crates/pack/src/export.rs) · [Determinism tests](../crates/pack/src/export/tests.rs)

Determinism is what makes the self round-trip assertion meaningful. Without it, "export then import yields an equal review" could pass while the archive changes on every run.

### Overrides and omissions

- A path that exists in both original layers is one exported entry with the client copy winning, matching the merge rule (`crates/pack/src/lib.rs:184`).
- Declared artifacts remain reference entries whether the local file is absent, matches, or has drifted. Review counts those states. Their payloads are never downloaded or bundled by export.
- Imported override bytes require explicit opt-in. Their receipt must still match; otherwise the write is refused unless the caller permits omissions.
- Untracked files, including player additions inside allowed directories, are excluded. A declared path that also has a verified and opted-in override keeps its index reference and the override layer entry.

## Round-trip invariants

The self round-trip compares the **exported archive's own review** with the review produced by importing that archive. It does not compare the export with the original provider archive.

| Invariant | Pass condition |
| --- | --- |
| Metadata equivalence | Re-import reports the pack name, game version, loader, client pending count and override count expected from the exported archive. Compare declared digests in the archive index itself. |
| Byte determinism | Two exports of an unchanged instance have identical SHA-256 digests. |
| Layer precedence | A client path shadowing a common path exports once, with the client bytes. |
| Scope | An override receipt path outside the six game-owned directories is refused. Untracked entries are excluded from the archive. |
| Case collision | Two paths differing only by case are refused at export. |
| Receipt drift | A receipt with inconsistent source archive digests is refused. A reviewed write also refuses a changed index or override receipt. |
| Content drift | An edited override is refused unless the caller allows omissions. Mismatched declared artifacts retain their original references and contribute to the review warning and count. |
| Unacquired file | An absent artifact contributes to the review count while its download reference remains in the archive index. |
| Bounds | An archive exceeding the applicable limits is refused. |
| Empty pack | An index declaring no files exports a valid archive with an empty `files` array, and importing it yields a valid instance with zero pending files. |
| Loader retention | A pack imported with a loader still records that loader requirement after export; it is not silently downgraded. |
| Unsafe receipt paths | A device name, trailing dot, backslash or `..` component in a receipt path is refused before the writer stages an archive. |
| Independence | Separate imports create distinct profiles and editing one instance leaves the other intact. The [import independence test](../crates/pack/src/lib.rs#L571-L621) exercises two profiles in one library. |

A failure in any row blocks the round-trip claim for that build. A pass in the self round-trip does not substitute for the independent-launcher matrix.

## Personal data exclusion

The writer selects override payloads from validated receipt entries in the six game-owned directories. A separate bounded scan of `game/` contributes only the count of untracked files. The following classes are excluded from the archive.

| Data class | Representative path | Export behavior |
| --- | --- | --- |
| Worlds and saves | `game/saves/` | Excluded from the payload. |
| Player options | `game/options.txt`, `game/optionsof.txt` | Excluded. |
| Logs and crash reports | `game/logs/`, `game/crash-reports/` | Excluded. |
| Screenshots | `game/screenshots/` | Excluded. |
| Server list and last-session data | `game/servers.dat`, `game/servers.dat_old`, `game/usercache.json` | Excluded. |
| Launcher metadata and prepared content | `personal/`, `instances-v1/<id>/content/`, `instances-v1/<id>/view.lock` | Excluded. |
| Carbon receipts | `instances-v1/<id>/pack.sha256`, `instances-v1/<id>/pack.overrides.json` | Used for provenance checks and excluded from the archive. |
| Credentials and account state | OS credential store, session broker state, tokens, private keys | Never read, never exported. Export performs no sign-in and no provider request. |
| Downloaded provider payloads | Any declared `downloads` URL | The index preserves the reference. The exporter does not fetch or embed declared artifact payloads. |

Two limits must be stated honestly:

- **Included content is pack content.** Receipt-backed files under `config/`, `defaultconfigs/` and `kubejs/` can contain player-specific values. Export preserves those file bytes. The typed review supplies counts and requires an explicit override opt-in.
- **The receipt governs inclusion.** Discovering a file during the untracked count never makes it eligible for export.

The export also performs no execution and no network access. It does not open a jar as code, run a loader processor, launch an installer, or request a declared URL.

## Independent launcher verification matrix

This matrix is the external gate. It is **not run**. All rows are blocked until the owner approves a specific third-party build and its licence and copying terms. [Pinned launcher versions](discovery/README.md#L31-L33) · [Licensing and copying terms](discovery/README.md#L131)

### Approved tool set

| Role | Tool and build | Platform scope | Approval status |
| --- | --- | --- | --- |
| Primary consumer | Prism Launcher 11.1.1 | Windows and Linux packages as listed in the discovery baseline | **Pending owner approval.** Licence review required before use. |
| Alternate consumer | Modrinth App 0.23.5 | Windows and Linux | **Not approved.** [Package-specific GPL and branding terms](discovery/README.md#L131) apply. |
| Alternate consumer | X Minecraft Launcher 0.73.1 | Windows and Linux | **Not approved.** Catalog behavior still needs mapping to an installed release. |
| Author tooling reference | ATLauncher and packwiz | Desktop interchange and host-side publishing | **Not approved.** Import/export fidelity needs an independent tool and selected version. |

Only the approved build may appear in evidence. A result from an unapproved build is an informal observation, not a gate pass.

### Preconditions for any run

- The archive comes from an owned synthetic fixture. No credentials, account, private world or third-party hosted asset is used.
- The exported archive's SHA-256 is recorded before the tool opens it.
- The tool build, installer digest and licence/copying review reference are recorded.
- Network access is controlled. If the tool attempts to download declared artifacts, that is recorded as an observation, not treated as a Carbon download.
- The run uses a disposable instance root. No existing player library is opened.

### Checks

| ID | Observation | Pass condition | Evidence |
| --- | --- | --- | --- |
| V1 | The tool opens the archive | Import starts without a format or ZIP error. | Tool build, archive digest, screenshot or log excerpt. |
| V2 | The tool reads the index | Name, pack version, game version and loader requirement match the stored index. | Rendered fields or tool log. |
| V3 | Client content materializes | Every exported file in `overrides/` and `client-overrides/` appears in the tool's instance at a recorded location. Record any tool-specific remapping. | Path listing before and after. |
| V4 | Layer handling | Observe how the tool handles both common and client layers. Record any ignored or merged layer and its effect on the result. | Tool documentation excerpt plus observed result. |
| V5 | Loader requirement | The tool reports the declared loader, or explicitly reports it as unsupported. It does not silently install vanilla over the declared loader. | Rendered requirement or log. |
| V6 | Declared artifacts | The tool shows each unacquired client-supported declaration without a bundled override as pending or explicitly refuses it. | Tool state or log. |
| V7 | Personal data absent | No save, log, options file, screenshot, server list or Carbon receipt appears in the imported instance beyond what the archive declared. | Recursive listing of the tool's instance compared with the archive inventory. |
| V8 | No unexpected execution | Import does not run a game, loader installer or processor that Carbon did not authorize. Any tool-initiated installer is recorded and escalated as an owner decision. | Process observation and tool log. |
| V9 | Repeatability | A second import of the same archive produces an independent instance; editing one does not change the other. | Two instance roots and a marker edit. |
| V10 | Carbon control | Carbon re-imports the same archive and reports the expected metadata and client pending count from the index and winning overrides. | Carbon review output. V10 is the Carbon control. |
| V11 | Hostile archive behavior | Optional: the same tool is offered a deliberately unsafe archive to document its own rejection behavior. | Tool error text. This tests the tool, not Carbon. |

### Evidence record

A row is complete only when the record names:

- the exact Carbon commit and the exported archive SHA-256;
- the tool name, version, installer or build digest, and licence review reference;
- the OS, architecture, filesystem and package identity;
- the steps performed, including whether network was available;
- the observed result, quoted or captured with secrets removed;
- the pass, fail or blocked status, and every limitation observed.

Do not record a pass from a different build, a different archive or a similar tool. A hosted or virtual run is evidence for that environment only.

## What may be claimed

| Claim | Status |
| --- | --- |
| "Carbon previews and imports a bounded client-side `.mrpack` subset." | Implemented, with the limits in this document and [Build, run and review](implementation.md). |
| "The `carbon-pack` crate writes a bounded `.mrpack`." | Implemented through the crate APIs. The GPUI command remains pending. |
| "Carbon can re-import its own synthetic `.mrpack` export." | Covered by the crate's synthetic round-trip tests. Independent interchange remains unverified. |
| "An independent launcher opened a Carbon export." | **Not claimable.** The matrix has not run. |
| "Pack preview metadata proves authenticity or playability." | **Not claimable.** Preview supplies neither; see `docs/critical-review.md:27`. |

## Open decisions and blockers

1. **GPUI export flow.** The interface still needs to present the review, request override and omission choices as appropriate, and offer a destination.
2. **Payload acquisition.** This export slice preserves download references and reports any locally available bytes against the declarations. Provider acquisition remains outside this slice.
3. **Independent tool approval.** The primary consumer is blocked on the exact Prism Launcher build and its licence/copying review. The alternates have unresolved terms or behavior mapping.
4. **Receipt status.** `pack.sha256` is a Carbon-local receipt. Whether it becomes a documented sidecar or stays internal is an implementation choice; it must not be emitted as a pack member without a format decision.
5. **Platform coverage.** The discovery baseline names Windows and Linux packages. macOS packaging and an approved consumer build are not assessed here and must not be implied by a Windows or Linux pass.
6. **`config/` content.** Included directories can hold player-specific values. A future redaction or secret-scanning feature would be a separate contract; this document does not promise one.
