# Modrinth pack round-trip qualification contract

This document defines when Carbon Desktop may claim that a Modrinth `.mrpack` survives a round-trip through an independent launcher. It records the fields a round-trip maps, the fields it loses or omits, the personal data that must never enter an archive, and the external verification matrix that must pass before the claim is made. It is a contract for implementation and review, not evidence that the round-trip has been performed.

**Current status.** Carbon Desktop imports packs but does not export them. There is no writer, no export preview, no export command in the UI, and no recorded independent-launcher run. The "reopen the resulting `.mrpack` in an independent tool" clause in CDESK-42 is therefore **not satisfied**. The import-only behavior is documented in [Build, run and review](implementation.md) and in the [launcher matrix](discovery/README.md).

## Scope and non-goals

The contract covers one operation: produce a spec-conformant `.mrpack` from an instance Carbon already imported, then reopen that archive elsewhere. It targets the same bounded client-side subset the importer accepts today.

Non-goals:

- **No new format.** Export targets Modrinth pack format version 1 only.
- **No re-derivation of the index.** The stored index is the source of declared pack metadata. Export re-verifies and re-emits it; it does not rebuild it from the local model.
- **No invented files.** Export never downloads a declared artifact, never fabricates a payload, and never bundles a file the importer refused.
- **No server semantics.** `server-overrides/` is not produced. Server-side pack behavior stays out of scope until the client subset is stable.
- **No execution.** Export reads and hashes bytes. It never opens a jar as code and never runs an installer, processor or game.
- **No personal-data sanitization claim.** Personal-data classes are excluded by construction (see below). Content inside included pack directories is exported as authored, including any player-specific value a mod config happens to contain.
- **No support claim beyond evidence.** A third-party tool has not accepted a Carbon export until the matrix below records it. No document may imply otherwise.

## Implementation status

| Capability | Status | Anchor |
| --- | --- | --- |
| Pack review from a selected file | Implemented | `crates/pack/src/lib.rs:361-363` |
| Pack import into a new instance | Implemented | `crates/pack/src/lib.rs:365-433` |
| Stored index bytes and `pack.sha256` receipt | Implemented | `crates/pack/src/lib.rs:383-392` |
| Client/common override merge with client precedence | Implemented | `crates/pack/src/lib.rs:170-184` |
| Import independence and personal-path refusal tests | Implemented | `crates/pack/src/lib.rs:496-567` |
| Deterministic export writer | **Not implemented** | No export entry point; the ZIP writer appears only in the test harness at `crates/pack/src/lib.rs:439-449` |
| Typed export preview and omissions | **Not implemented** | — |
| Self round-trip (export then import) tests | **Not implemented** | — |
| Export command in the UI | **Not implemented** | Preview only: `docs/implementation.md:42`; no extraction or install: `docs/critical-review.md:27` |
| Independent-launcher verification | **Not run — external gate** | Blocks the CDESK-42 acceptance clause |

The ordered implementation slices are tracked in CDESK-42: writer, preview, self round-trip, independent consumer, then UI. This document describes the contract those slices must satisfy. It does not move their status.

## Format surface

The archive has one fixed manifest name, `modrinth.index.json` (`crates/pack/src/lib.rs:16`). The typed schema is `Index` plus `Artifact` (`crates/pack/src/lib.rs:18-37`), with camelCase JSON names. The importer retains the original index bytes, so a later export can preserve every member, including members the typed model does not interpret.

### Index fields

| Field | Import treatment | Round-trip class | Export contract |
| --- | --- | --- | --- |
| `formatVersion` | Must equal `1` (`crates/pack/src/lib.rs:215-222`). | Preserved | Re-emit `1`; refuse any other value. |
| `game` | Must equal `minecraft` (`crates/pack/src/lib.rs:215-222`). | Preserved | Re-emit `minecraft`; refuse any other value. |
| `versionId` | Bounded label (`crates/pack/src/lib.rs:218`, `84-90`). | Preserved in bytes; **omitted** from the local profile model | Re-emit the stored value; never substitute the profile name or a new date. |
| `name` | Bounded label; must equal its trim and fit 80 characters (`crates/pack/src/lib.rs:217`, `283-285`). | Preserved in bytes; **lossy** against the live profile name | Re-emit the pack name from the stored index. A later local rename changes `Profile.name` but not the export; the local display name is not written back. |
| `dependencies.minecraft` | Required, bounded label (`crates/pack/src/lib.rs:223-228`). | Preserved | Re-emit. It must still equal the instance's `Profile.version`; the editor refuses a version change for an imported profile (`crates/profiles/src/lib.rs:221-236`). |
| `dependencies.<loader>` | At most one key from `forge`, `neoforge`, `fabric-loader`, `quilt-loader`; value is a bounded label (`crates/pack/src/lib.rs:286-300`). | Preserved; surfaced as `"<kind> <version>"` | Re-emit the key and value. Never add a loader key and never downgrade to vanilla. Loader installation is not performed; the review states it is pending (`crates/pack/src/lib.rs:309-311`). |
| Other dependency keys | Refused at import (`crates/pack/src/lib.rs:286-300`). | Refused | Must not appear in an export produced from a valid stored index. |
| Unknown index members | Ignored by the typed parse, but retained in the stored bytes. | Preserved in bytes, not interpreted | Re-emit unchanged. Do not silently drop an unknown member. |
| `files` | At most 4096 descriptors (`crates/pack/src/lib.rs:219`). | Declaration preserved; payload omitted | Re-emit the declaration. Payload handling is described below. |

### File descriptors

Each `files[]` entry (`crates/pack/src/lib.rs:28-37`) describes a downloadable artifact. The importer validates the declaration but does not acquire the bytes.

| Member | Import treatment | Round-trip class | Export contract |
| --- | --- | --- | --- |
| `path` | Must pass the path validator (`crates/pack/src/lib.rs:57-82`), be case-insensitively unique (`247-253`), and, for client files, sit under a game-owned directory (`263`). | Preserved declaration | Re-emit unchanged. Never reclassify a path. |
| `fileSize` | Counted toward the 1 TiB declared-payload ceiling (`crates/pack/src/lib.rs:268-273`). | Preserved declaration | Re-emit unchanged. The declared size is not evidence that the payload exists. |
| `hashes.sha1` | Required, 40 hex characters (`crates/pack/src/lib.rs:233-237`). | Preserved declaration | Re-emit unchanged. Recompute only from real bytes if an acquisition slice later stores the payload; never re-declare an old digest over changed bytes. |
| `hashes.sha512` | Required, 128 hex characters (`crates/pack/src/lib.rs:233-237`). | Preserved declaration | Same rule as `sha1`. |
| `downloads` | Non-empty list of HTTPS URLs with a host and no userinfo (`crates/pack/src/lib.rs:238-246`). | Preserved declaration; **never fetched** | Re-emit unchanged. Export performs no network access. |
| `env` | Optional `client`/`server` map with `required`, `optional` or `unsupported` (`crates/pack/src/lib.rs:254-259`). A `client: unsupported` file is skipped for acquisition and pending counts (`260-262`). | Preserved declaration; **omitted payload** | Re-emit unchanged. A client-unsupported file stays declared but is never a payload candidate. |
| Payload bytes | Not acquired at import; counted as `pending_files` when required or optional on the client (`crates/pack/src/lib.rs:264-267`). | **Omitted** from the instance and from an export payload | The export preview lists each unacquired file as an explicit omission with the path and declared size. Export does not download it and does not pretend it is bundled. |
| Per-payload digest evidence | No payload digest is recorded for overrides. | **Omitted** for guard content | The writer may compute digests for its preview and evidence, but it must not add them to the index or present them as provider-authenticated. |

### Archive entries

| Entry class | Import treatment | Round-trip class | Export contract |
| --- | --- | --- | --- |
| `modrinth.index.json` | Required; at most 256 KiB; complete read required (`crates/pack/src/lib.rs:199-212`). | Preserved byte-for-byte | Emit the verified stored bytes as the first fixed entry. |
| `client-overrides/...` | Collected as client content; must resolve under a game-owned directory (`crates/pack/src/lib.rs:170-182`). | **Lossy layer identity** | Emit accepted content under `client-overrides/` (see the layer decision below). |
| `overrides/...` | Collected as common content with the same path rule (`crates/pack/src/lib.rs:170-182`). | **Lossy layer identity** | The instance stores only the merged tree, so the original common/client split cannot be reconstructed. |
| `server-overrides/...` | Structurally validated but never copied (`crates/pack/src/lib.rs:153-169`, `170-182`). | **Omitted** | Never emit. |
| Other root entries | Structurally validated, then ignored. | **Omitted** | Never emit. Unknown entries are dropped rather than copied. |
| `pack.sha256` | Carbon writes it into the instance root (`crates/pack/src/lib.rs:388-392`). | **Omitted** — Carbon-local receipt | Read and verify before export, then leave it out of the archive. It is not a Modrinth pack member. |
| Directory entries | Accepted when the name is valid; modes are masked to `0`, `0o040000` or `0o100000` (`crates/pack/src/lib.rs:162-166`). | Not normative | Emit regular file entries only. Do not rely on directory records. |
| Duplicate, overlapping, encrypted or link entries | Refused (`crates/pack/src/lib.rs:144-169`). | Refused | The writer must fail rather than emit one. |
| Timestamps, compression, entry order, extra fields | Not interpreted. | **Lossy** — no semantic value | Fixed by the writer for determinism (below). |
| Aggregate archive digest | Recorded as `PackReview.sha256` (`crates/pack/src/lib.rs:317`). | New value | An export has a new digest. The original digest is evidence of the input, not a property the export can preserve. |

### The override layer decision

The importer merges `overrides/` and `client-overrides/` into one map, extending the common map with the client map so that a duplicate path resolves to the client copy (`crates/pack/src/lib.rs:170-184`). The instance under `instances-v1/<id>/game/` therefore holds merged bytes with **no record of which layer supplied each path**.

The writer cannot recover the split. It must pick one placement and declare it. This contract chooses `client-overrides/` for every accepted game file because:

- the exported subset is explicitly client-side;
- placing merged content in `overrides/` would present client-only files as common files, which is a stronger and less accurate claim;
- it keeps server-overrides semantics out of the archive, matching the non-goals.

The original layer of each path is **lossy** and must be listed as such in the export preview. The contract may be revised only with an owner decision and a corresponding change to this section; an implementation must not silently choose the other layer.

## Instance-side mapping

An import stores only what the next export needs plus the personal profile record.

| Stored item | Location or type | Role in export |
| --- | --- | --- |
| Original index bytes | `instances-v1/<id>/modrinth.index.json` (`crates/pack/src/lib.rs:383-387`) | Sole source of declared pack metadata. Re-verified and re-emitted. |
| Archive receipt | `instances-v1/<id>/pack.sha256` (`crates/pack/src/lib.rs:388-392`) | Integrity check against the imported archive. A mismatch refuses the export. |
| Merged override bytes | `instances-v1/<id>/game/<path>` (`crates/pack/src/lib.rs:393-424`) | Sole source of archive content. Only the six game-owned directories are read. |
| Import summary | `ImportedPack { name, loader, pendingFiles }` (`crates/profiles/src/lib.rs:69-75`) | Display and cross-check. Not a replacement for the stored index. |
| Profile identity and launch settings | `Profile` (`crates/profiles/src/lib.rs:77-93`) | Local only. The name may have been edited after import; memory, window size, icon and server binding are never exported. |
| Folders, targets, Java choice, library mode | Personal indexes | Local only. Never exported. |

The import itself is a staged, journaled publication: content is written under a staging directory, finalized, then renamed, and an interrupted import is recovered under the same identity (`crates/profiles/src/storage.rs:206-261`). This matters to export only because the writer can assume a published instance is complete or explicitly recoverable, not half-written.

## Export writer contract (unshipped)

The writer exposes one entry point analogous to `review_file`. It builds the archive in memory, or in an app-owned staging file, and publishes only after every check passes.

### Required checks, in order

1. **Re-verify the receipt and index.** Read `pack.sha256` and `modrinth.index.json`; a changed receipt, unreadable index or identity mismatch refuses the export with a typed reason. Do not produce an archive that misdescribes its source.
2. **Re-validate against the current importer.** Run the prospective index through the same acceptance rules the importer applies (`crates/pack/src/lib.rs:199-300`). An index that the current build would reject is refused, never emitted.
3. **Enumerate only game-owned content.** Walk exactly `config`, `mods`, `resourcepacks`, `shaderpacks`, `defaultconfigs` and `kubejs` (`crates/pack/src/lib.rs:331-342`). Do not walk `game/` and filter afterwards; a new personal directory must not be reachable by default.
4. **Refuse hostile names and collisions.** Apply `valid_path` and `register_path` (`crates/pack/src/lib.rs:57-82`, `344-359`) to every prospective entry. Refuse device names, trailing dots or spaces, backslashes, `..` components, absolute paths and case aliases before writing.
5. **Refuse links and special files.** Read ordinary files only. Do not follow symlinks, junctions, Windows reparse points or other special files. The importer already applies local-file and reparse checks to the selected archive (`crates/pack/src/lib.rs:92-137`); the writer applies the equivalent discipline to the source tree.
6. **Verify digest-bearing content.** For any path also declared in the index, compare current bytes with the declared digest when the bytes are available. A mismatch is a typed omission, never a silent re-hash and never a re-declaration of the old digest. Override-only paths carry no index digest; the preview records their observed size and computed digest as local evidence, not as provider metadata.
7. **Bound the output.** Refuse to exceed the 16 MiB archive, 256 KiB index, 4096 entries, 64 MiB unpacked override and 1 TiB declared-payload ceilings (`crates/pack/src/lib.rs:13-15`, `185-198`, `268-273`). Fail loudly; never truncate.
8. **Preview before write.** Return a typed preview containing every prospective entry with its path, size, source (index or override) and digest source, plus explicit omissions, the count of unacquired declared files, and the chosen override layer. The player chooses the destination after seeing this list.
9. **Publish atomically.** Write to a staging path and rename only after a complete, synced archive exists. A failed or cancelled export leaves no partial `.mrpack` at the chosen destination.

### Determinism

Two exports of an unchanged instance must be byte-identical. That requires all of:

- sorted entry order;
- a fixed timestamp;
- a fixed compression method;
- `create_system = 3`;
- external attributes `0o100644 << 16`, which leaves mode `0o100000` after the importer's `& 0o170000` mask (`crates/pack/src/lib.rs:162-166`).

The existing preview fixture already uses that recipe: fixed `2020-01-01`, deflate, `create_system = 3`, and `0o100644 << 16` (`scripts/make-preview.py:9-17`). The writer copies it exactly. The test helper at `crates/pack/src/lib.rs:439-449` uses ZIP defaults and is not a determinism precedent.

Determinism is what makes the self round-trip assertion meaningful. Without it, "export then import yields an equal review" could pass while the archive changes on every run.

### Overrides and omissions

- A path that exists in both original layers is one exported entry with the client copy winning, matching the merge rule (`crates/pack/src/lib.rs:184`).
- A declared file that was never acquired is an explicit omission in the preview: path, declared size, and the reason "not acquired". It is not downloaded and not fabricated.
- A declared file that was acquired and later drifted is an explicit omission with the digest mismatch as the reason. It is not re-declared under the old digest.
- A player-added file inside one of the six directories is exported. The export is the current client content, not a byte-for-byte reproduction of the original pack.
- A declared index file that is shadowed by an override is not also written as a separate payload path. The index still declares it, and the importer resolves the override by precedence.

## Round-trip invariants

The self round-trip compares the **exported archive's own review** with the review produced by importing that archive. It does not compare the export with the original provider archive.

| Invariant | Pass condition |
| --- | --- |
| Metadata equivalence | Re-import reports the same name, game version, loader, `pending_files`, override count and declared digests as the review of the exported archive. |
| Byte determinism | Two exports of an unchanged instance have identical SHA-256 digests. |
| Layer precedence | A client path shadowing a common path exports once, with the client bytes. |
| Scope | A path outside the six game-owned directories is refused at export, not emitted. |
| Case collision | Two paths differing only by case are refused at export. |
| Receipt drift | A stored receipt that no longer matches its index is refused with a typed reason. |
| Content drift | An override or declared payload whose bytes no longer match a recorded digest is reported as an omission; the export contains only verified entries. |
| Unacquired file | A declared but never acquired file is an explicit omission, not a silent drop. |
| Bounds | An instance exceeding a named ceiling is refused with that ceiling in the message. |
| Empty pack | An index declaring no files exports a valid archive with an empty `files` array, and importing it yields a valid instance with zero pending files. |
| Loader retention | A pack imported with a loader still records that loader requirement after export; it is not silently downgraded. |
| Hostile names | A device name, trailing dot, backslash or `..` component in the source tree is refused before any archive exists. |
| Independence | Importing the export into a second root yields an instance whose later edits do not affect the first (`crates/pack/src/lib.rs:496-544`). |

A failure in any row blocks the round-trip claim for that build. A pass in the self round-trip does not substitute for the independent-launcher matrix.

## Personal data exclusion

The writer uses an allowlist, not a denylist. It enumerates the six game-owned directories and never traverses the rest of the instance. The following classes are therefore excluded by construction.

| Data class | Representative path | Export behavior |
| --- | --- | --- |
| Worlds and saves | `game/saves/` | Excluded. Never traversed. |
| Player options | `game/options.txt`, `game/optionsof.txt` | Excluded. |
| Logs and crash reports | `game/logs/`, `game/crash-reports/` | Excluded. |
| Screenshots | `game/screenshots/` | Excluded. |
| Server list and last-session data | `game/servers.dat`, `game/servers.dat_old`, `game/usercache.json` | Excluded. |
| Launcher metadata and prepared content | `personal/`, `instances-v1/<id>/content/`, `instances-v1/<id>/view.lock` | Excluded. |
| Carbon receipt | `instances-v1/<id>/pack.sha256` | Verified, then excluded from the archive. |
| Credentials and account state | OS credential store, session broker state, tokens, private keys | Never read, never exported. Export performs no sign-in and no provider request. |
| Downloaded provider payloads | Any declared `downloads` URL | Never fetched by export. Only an already-acquired, verified file inside a game-owned directory can be included. |

Two limits must be stated honestly:

- **Included content is pack content.** `config/`, `defaultconfigs/` and `kubejs/` can contain player-specific values, including API tokens for a mod integration. The allowlist excludes known personal-data classes; it does not sanitize file contents. The preview lists every path before the write, and the player chooses. No document may call the export "redacted" or "sanitized".
- **Exclusion is structural, not a filter.** Adding a filter over a walk of `game/` would fail open when a new personal directory appears. The implementation must fail closed by enumerating only the allowlisted roots.

The export also performs no execution and no network access. It does not open a jar as code, run a loader processor, launch an installer, or request a declared URL.

## Independent launcher verification matrix

This matrix is the external gate. It is **not run**. All rows are blocked until the owner approves a specific third-party build and its licence and copying terms, per the [launcher matrix](discovery/README.md) and its pinned-reference notes (`docs/discovery/README.md:16`, `93`).

### Approved tool set

| Role | Tool and build | Platform scope | Approval status |
| --- | --- | --- | --- |
| Primary consumer | Prism Launcher 11.1.1 | Windows and Linux packages as listed in the discovery baseline | **Pending owner approval.** Licence review required before use. |
| Alternate consumer | Modrinth App 0.23.5 | Windows and Linux | **Not approved.** Package-specific GPL and branding terms apply (`docs/discovery/README.md:93`). |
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
| V3 | Client content materializes | Every exported `client-overrides/` path appears in the tool's instance at a recorded location. Any tool-specific remapping is written down. | Path listing before and after. |
| V4 | Layer handling | The tool's treatment of `client-overrides/` is observed and recorded. If it ignores or merges the layer, that is a recorded limitation, not a pass by assumption. | Tool documentation excerpt plus observed result. |
| V5 | Loader requirement | The tool reports the declared loader, or explicitly reports it as unsupported. It does not silently install vanilla over the declared loader. | Rendered requirement or log. |
| V6 | Declared artifacts | Each declared but unacquired file is shown as pending/to-download, or explicitly refused. It is not silently skipped. | Tool state or log. |
| V7 | Personal data absent | No save, log, options file, screenshot, server list or Carbon receipt appears in the imported instance beyond what the archive declared. | Recursive listing of the tool's instance compared with the export preview. |
| V8 | No unexpected execution | Import does not run a game, loader installer or processor that Carbon did not authorize. Any tool-initiated installer is recorded and escalated as an owner decision. | Process observation and tool log. |
| V9 | Repeatability | A second import of the same archive produces an independent instance; editing one does not change the other. | Two instance roots and a marker edit. |
| V10 | Carbon control | Carbon re-imports the same archive and reproduces the metadata and pending counts from the export review. | Carbon review output. V10 is a control, not independent evidence. |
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
| "Carbon exports an `.mrpack`." | **Not claimable.** No writer exists. |
| "Carbon round-trips an `.mrpack`." | **Not claimable.** Depends on the writer and the self round-trip. |
| "An independent launcher opened a Carbon export." | **Not claimable.** The matrix has not run. |
| "Pack preview metadata proves authenticity or playability." | **Not claimable.** Preview supplies neither; see `docs/critical-review.md:27`. |

## Open decisions and blockers

1. **Export layer placement.** This contract chooses `client-overrides/`. An owner decision to emit common overrides would change the lossy-field declaration and require a contract revision before implementation.
2. **Payload acquisition.** Export can re-declare download artifacts but cannot verify their bytes because the current importer never acquires them. A later acquisition slice must store and verify payloads before export can include them with real digests.
3. **Independent tool approval.** The primary consumer is blocked on the exact Prism Launcher build and its licence/copying review. The alternates have unresolved terms or behavior mapping.
4. **Receipt status.** `pack.sha256` is a Carbon-local receipt. Whether it becomes a documented sidecar or stays internal is an implementation choice; it must not be emitted as a pack member without a format decision.
5. **Platform coverage.** The discovery baseline names Windows and Linux packages. macOS packaging and an approved consumer build are not assessed here and must not be implied by a Windows or Linux pass.
6. **`config/` content.** Included directories can hold player-specific values. A future redaction or secret-scanning feature would be a separate contract; this document does not promise one.
