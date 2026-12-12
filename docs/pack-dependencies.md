# Pack dependencies and catalog updates

The catalog service reads dependency declarations from an exact Modrinth version response. Graph resolution, pin review, catalog-update comparison and application remain planned under CDESK-40.

## Exact-version declarations

`ExactVersionRecord::dependencies()` preserves each declared required, optional, incompatible or embedded relationship, in provider order. Each row carries the supplied project ID, version ID and optional display filename. A row may identify an external file only by name, or have an unidentified target. The filename is display text. A resolver needs separate evidence to identify or acquire that content. [Modrinth version schema](https://docs.modrinth.com/api/operations/getversion/) · [Exact-version parser](../crates/catalog/src/version.rs)

Legacy inputs that omit the list return `None`. A declared empty list returns `Some(&[])`. The parser admits up to 256 declarations in a response of up to 256 KiB, validates present IDs and filename labels, and rejects unsupported relation types and malformed lists. Contradictory and repeated declarations remain available to a future review. Runtime compatibility continues to describe the selected target's match with the provider's declaration.

## Scope

CDESK-40 covers review before apply for pack dependency changes and catalog updates:

- Resolve a reviewed pack or requested change into typed entries: **required**, **optional**, **conflicting**, and **unavailable**, each carrying a machine-readable reason.
- Produce a catalog-update review before anything is applied: `CatalogUpdate { added, removed, retained, repinned, provenanceChanged, gaps }`.
- Treat immutable pins as immutable. An already recorded pin is shown as pinned and is never silently re-pointed.
- Treat distribution restrictions as first-class unavailable states, distinct from missing metadata, missing files, or provider errors.

## Non-goals

- No automatic upgrade. Every apply path requires explicit review of one specific resolution.
- No download, extraction, loader install, or launch. Resolution is metadata only; acquisition belongs to CDESK-38 and CDESK-41.
- No live provider traffic in this contract slice (CDESK-38 gate 38-G1).
- No persisted schema change to `ImportedPack` or `profiles.json`.
- No Forge-family processor resolution or execution.

## Current baseline

The current codebase provides adjacent contracts that the CDESK-40 implementation must consume or extend, not replace:

| Area | Current contract | Anchor |
| --- | --- | --- |
| Pack index and file descriptors | Mrpack format v1, dependency map, artifact hashes/downloads/env, and 16 MiB / 256 KiB / 4096-entry bounds. | `crates/pack/src/lib.rs:13-37` |
| Pack validation | Exactly one `minecraft` game, supported name/version/count limits, at most one loader key, unknown env keys rejected, client `unsupported` entries excluded from pending files/tree. | `crates/pack/src/lib.rs:215-222`, `crates/pack/src/lib.rs:254-262`, `crates/pack/src/lib.rs:286-300` |
| Path safety | ASCII path validation, Windows device-name/trailing dot or space refusal, case-insensitive uniqueness, file/directory/case-alias collision detection, and game-owned directory allowlist. | `crates/pack/src/lib.rs:57-82`, `crates/pack/src/lib.rs:247-253`, `crates/pack/src/lib.rs:331-359` |
| Import/write boundary | Review/import writes only through the existing pack/profile write paths; personal worlds, launcher metadata, and launch configuration remain outside archive write scope. | `crates/pack/src/lib.rs:365-433`, `crates/profiles/src/storage.rs:206-324`, `crates/pack/src/lib.rs:329-342` |
| Mojang catalog gaps | `GapReason`, `KnownGap`, and `VersionCatalog` already represent missing metadata, invalid digest, unapproved source, duplicate id, and missing pinned versions. | `crates/vanilla/src/catalog.rs:69-128` |
| Catalog provenance sidecar | `CatalogMeta { sha256, fetchedAt, source, bytes }` is published with body/sidecar discipline; corrupt or relabelled records are ignored. | `crates/vanilla/src/catalog.rs:177-184`, `crates/vanilla/src/catalog.rs:279-307` |
| Review-before-apply shape | Store review carries added/removed/retained; stage/review/cancel/activate/rollback are journaled. | `crates/store/src/lib.rs:96-101`, `crates/store/src/lib.rs:367-400`, `crates/store/src/lib.rs:439-524` |
| Optimistic concurrency | An edit/apply based on stale profile data is refused when the stored profile no longer equals the reviewed original. | `crates/profiles/src/lib.rs:295-328` |
| Discovery baseline | L08 requires dependency review and pins, with missing dependency and unavailable/disallowed file states; S2 requires review of update dependencies and pins. | `docs/discovery/README.md:33`, `docs/discovery/README.md:66` |

## Planned resolution contract

The resolver is pure and offline over already-parsed input and installed-content receipts. It produces metadata and typed reasons; it never authorizes writes.

### Resolution entries

Each resolution entry identifies the subject file or dependency and reports one state:

| State | Meaning |
| --- | --- |
| `Required` | The change cannot be completed correctly without this entry. |
| `Optional` | The entry is compatible and reviewable but not required for a correct apply. |
| `Conflict` | The entry cannot be applied with the selected/current state; the conflict reason must name the competing identity or path. |
| `Unavailable` | The entry cannot be obtained or applied; the reason must distinguish why. |

Planned entry identity includes a file identity and version identity. Version identity carries provider IDs and must not collapse identity to slugs. A claim/result should distinguish unqualified, metadata-matched, and qualified-by-test states where applicable.

### Conflict and unavailable reasons

Reasons are machine-readable. The contract must not present one cause as another.

Expected conflict classes include:

- Same normalized game-owned path, including case-alias, file/directory, and archive-collision cases rejected by existing path rules.
- Same provider project pinned to two versions in one reviewed resolution.
- Dependency whose loader family is incompatible with the target instance.

Expected unavailable classes include distinct codes for:

- Not found / missing dependency.
- License or distribution restriction / author-disabled distribution / API-disallowed artifact.
- Geographic or provider policy restriction where a provider can report it.
- Provider error, timeout, 429, or 410-style removal/unavailability, surfaced as provider-state reasons rather than generic missing.
- Withdrawn or missing pinned artifact/version.

Distribution restriction is an unavailable reason, not a generic "not found".

## Planned catalog update contract

Catalog updates are reviewed as `CatalogUpdate` before apply:

```text
CatalogUpdate {
  added,
  removed,
  retained,
  repinned,
  provenanceChanged,
  gaps,
}
```

| Field | Meaning |
| --- | --- |
| `added` | Entries newly present in the candidate catalog/update and not represented in the current accepted state. |
| `removed` | Entries absent from the candidate and no longer selectable/installable through that update. |
| `retained` | Entries unchanged in identity, pin, and provenance. |
| `repinned` | Entries whose logical identity remains but whose exact pin/digest/version binding changes. A repin is reviewable; an existing immutable pin must not be silently rewritten. |
| `provenanceChanged` | Entries whose content identity may be stable or changed but whose source/provenance metadata changed and requires review. |
| `gaps` | Entries that cannot be offered as verified selections, represented with typed gap reasons rather than omitted silently. |

`CatalogUpdate` extends the existing gap vocabulary instead of creating a parallel one. Gap reasons should reuse `GapReason`/`KnownGap` patterns where they fit (`MissingMetadata`, `InvalidDigest`, `UnapprovedSource`, `DuplicateId`, `PinnedVersionMissing`) and add narrowly scoped reasons only when the existing vocabulary cannot represent the case.

## Guards

### Missing-pin guard

- A profile or pack pin is an exact recorded identity/digest binding.
- If a pinned version/artifact is missing from a catalog or provider response, record it as a typed gap (`PinnedVersionMissing` or an equivalent specific unavailable reason). Do not remap to latest, floating, or "closest" content.
- A missing pinned entry blocks automatic apply for that entry and keeps the previous accepted state intact.

### Provenance-change guard

- Provenance changes are review items, not silent refreshes. A change in source host/path, provider identity, signature/provenance metadata, or equivalent trust signal moves the entry into `provenanceChanged` or `gaps` depending on whether it remains verifiable.
- Catalog metadata sidecars must keep the body/sidecar discipline used by the vanilla catalog: digest and byte count are verified before trusting cached data; corrupt or relabelled records are ignored and the previous catalog remains active.
- Pending file counts must not be decremented on cached provider metadata alone. Only verified publication may reduce declared pending work.

## Safety constraints

- Every path in a resolution must pass the existing pack path validator and registrar before it can be listed as installable. Traversal, device names, trailing dot/space, backslashes, and case aliases are rejected, never normalized into acceptance.
- Writes remain limited to game-owned content directories allowed by the pack contract: `config`, `mods`, `resourcepacks`, `shaderpacks`, `defaultconfigs`, `kubejs`.
- Archived source documents are untrusted. Resolution derives from re-parsed/re-verified input, not previously accepted indexes.
- Resolution size is bounded by existing ceilings (4096 entries, 1 TiB declared payload, 16 MiB archive / 256 KiB index). Over-limit input is refused, not truncated.
- Interrupted apply/recovery must preserve complete previous or complete new state, never a half-published instance.

## Planned delivery slices

| Slice | Status | Dependency | Intent |
| --- | --- | --- | --- |
| 40-S1 Resolution types | Unshipped | Parallel now | Typed requirement/entry/identity/reason model in a pure crate. |
| 40-S2 Resolver | Unshipped | 40-S1 | Pure resolver over parsed index + installed-content receipts with conflict rules. |
| 40-S3 Catalog update diff | Unshipped | Parallel now | `CatalogUpdate` diff and sidecar/provenance discipline, extending existing catalog vocabulary. |
| 40-S4 Review UI before apply | Unshipped | CDESK-38 S3 | Review pane with required/optional/conflicting/unavailable entries; Apply disabled until complete. |
| 40-S5 Apply and pin persistence | Unshipped | CDESK-36, CDESK-34 | Persist reviewed pins and apply through gated write path. |

Live provider evidence remains behind CDESK-38 38-G1 approval. This document records the contract only; it does not authorize implementation outside the owned slice.
