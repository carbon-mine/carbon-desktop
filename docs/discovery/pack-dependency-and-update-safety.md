# Pack dependency resolution and safe update contract

This document is the discovery-level contract for **mod/pack dependency resolution, version-pin conflicts, incompatible-loader refusal, and safe update/rollback** across the Carbon Desktop pack/import/migration surfaces. It is a docs-only contract slice for **CDESK-42** (Modrinth round-trip), **CDESK-43** (CurseForge manifest import), and **CDESK-44** (Prism/MultiMC migration). It ships no Rust, no Cargo change, no UI, no schema migration, no provider traffic, and no download/install execution.

Read this together with [Launcher discovery and first-build handoff](README.md), [Pack dependencies and catalog updates](../pack-dependencies.md), [Modrinth pack round-trip qualification contract](../roundtrip-mrpack.md), [CurseForge manifest archive import contract](../import-curseforge.md), [Migrate Prism](../migrate-prism.md), [Personal vanilla profiles](../profiles.md), [Data retention contract](../retention.md), and [Build, run and review](../implementation.md).

## Status

**Contract, with the CDESK-42 writer shipped.** Carbon Desktop imports a bounded client-side `.mrpack` subset and exports an imported pack instance back to `.mrpack` through the preview and deterministic writer in `crates/pack/src/export.rs`; it does not resolve CurseForge identifiers and does not migrate Prism/MultiMC instances. The CDESK-43 and CDESK-44 slices remain contract-only. This document records the contract those slices must satisfy. It does not move their status and does not claim any run has occurred.

## Base and verification

Anchors were re-verified against `origin/main` at the worktree base. The cited code anchors are the same ones recorded in [Pack dependencies and catalog updates](../pack-dependencies.md) and in the CDESK-42/43/44 implementation plans. This slice performs no `cargo` command, build, test, provider request, archive open, or gameplay run.

## Scope

### In scope

- Dependency resolution entries for mod/pack content: `Required`, `Optional`, `Conflict`, `Unavailable`, each carrying a machine-readable reason.
- Version-pin conflicts and immutable-pin discipline.
- Incompatible-loader refusal across Modrinth, CurseForge, and Prism/MultiMC inputs.
- Safe update review (`CatalogUpdate`) and safe rollback/recovery.
- Explicit separation of **unit/synthetic fixture tests** from **Pending (Not Run)** live catalog and gameplay cells.

### Out of scope

- Any Rust, Cargo, GPUI, Tauri, or UI change.
- Any live provider request, catalog fetch, or gameplay run. Every live cell is `Pending (Not Run)`.
- Forge-family processor resolution or execution.
- Claiming that any independent launcher accepted a Carbon export.
- Release promotion. A row here is supporting evidence only; see [Release gates](../release-gates.md).

## Evidence classes

| Class | Meaning | Claim allowed here |
| --- | --- | --- |
| `unit` | Pure, in-memory resolution over already-parsed input and installed-content receipts | Logic of the resolver only; no filesystem, provider, or game process |
| `synthetic-fixture` | Deterministic inert archives, manifests, and player files generated locally | No provider, account, registry, or gameplay participation |
| `contract-draft` | Expected outcome and record shape defined by this document | No implementation or run result |
| `pending-live` | Live catalog, provider, or gameplay qualification | **Never claimed**; cell stays `Pending (Not Run)` |

Carbon's pack and import surfaces are local, fixed-input, and offline by contract. Live catalog qualification is gated on provider approval (CDESK-38/CDESK-39) and on the protected runtime host (CDESK-57). A green hosted or virtual CI run is build, test, and lint evidence only; it is not gameplay or provider qualification ([Release gates](../release-gates.md)).

## Dependency resolution contract

The resolver is pure and offline over already-parsed input and installed-content receipts. It produces metadata and typed reasons; it never authorizes writes. This reuses the CDESK-40 contract in [Pack dependencies and catalog updates](../pack-dependencies.md) rather than replacing it.

### Resolution entries

Each entry identifies the subject file or dependency and reports one state:

| State | Meaning |
| --- | --- |
| `Required` | The change cannot be completed correctly without this entry. |
| `Optional` | The entry is compatible and reviewable but not required for a correct apply. |
| `Conflict` | The entry cannot be applied with the selected/current state; the conflict reason must name the competing identity or path. |
| `Unavailable` | The entry cannot be obtained or applied; the reason must distinguish why. |

Entry identity includes a file identity and a version identity. Version identity carries provider IDs and must not collapse identity to slugs.

### Conflict classes

- Same normalized game-owned path, including case-alias, file/directory, and archive-collision cases rejected by existing path rules (`crates/pack/src/lib.rs:57-82`, `crates/pack/src/lib.rs:344-359`).
- Same provider project pinned to two versions in one reviewed resolution.
- Dependency whose loader family is incompatible with the target instance.

### Unavailable classes

Distinct, machine-readable codes for:

- Not found / missing dependency.
- License or distribution restriction / author-disabled distribution / API-disallowed artifact.
- Geographic or provider policy restriction where a provider can report it.
- Provider error, timeout, 429, or 410-style removal/unavailability, surfaced as provider-state reasons rather than generic missing.
- Withdrawn or missing pinned artifact/version.

Distribution restriction is an unavailable reason, not a generic "not found".

## Version-pin conflicts

- A profile or pack pin is an exact recorded identity/digest binding.
- An already recorded pin is shown as pinned and is never silently re-pointed.
- If a pinned version/artifact is missing from a catalog or provider response, record it as a typed gap (`PinnedVersionMissing` or an equivalent specific unavailable reason). Do not remap to latest, floating, or "closest" content.
- A missing pinned entry blocks automatic apply for that entry and keeps the previous accepted state intact.
- A catalog repin (logical identity stable, exact pin/digest/version binding changes) is reviewable, never silent.
- Provenance changes (source host/path, provider identity, signature/provenance metadata, or equivalent trust signal) move the entry into `provenanceChanged` or `gaps` depending on whether it remains verifiable.
- Catalog metadata sidecars keep body/sidecar discipline: digest and byte count verified before trusting cached data; corrupt or relabelled records are ignored and the previous catalog remains active (`crates/vanilla/src/catalog.rs:177-184`, `crates/vanilla/src/catalog.rs:279-307`).
- Pending file counts are not decremented on cached provider metadata alone. Only verified publication may reduce declared pending work.

## Incompatible-loader refusal

Loader incompatibility is a first-class refusal, not a warning:

- **Modrinth (CDESK-42):** at most one loader key from `forge`, `neoforge`, `fabric-loader`, `quilt-loader`; the value is a bounded label (`crates/pack/src/lib.rs:286-300`). A pack imported with a loader still records that loader requirement after export; it is not silently downgraded. Export never adds a loader key and never downgrades to vanilla.
- **CurseForge (CDESK-43):** at most one recognised loader component by family prefix. Missing, unknown, ambiguous, or multiple loader components are refused with a typed reason. No loader installation or processor execution is part of this contract. A source with a loader component yields an omission naming the component plus a recorded requirement, and the resulting instance stays blocked rather than appearing playable.
- **Prism/MultiMC (CDESK-44):** a recognised component maps to a shared loader identity only when CDESK-34/CDESK-35 are satisfied; otherwise it is an omission plus a recorded requirement, never a working instance.
- An accessory or dependency whose loader family is incompatible with the target instance is a `Conflict`, not a silent skip.

## Safe update and rollback contract

### Catalog update review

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
| `added` | Entries newly present in the candidate and not represented in the current accepted state. |
| `removed` | Entries absent from the candidate and no longer selectable/installable through that update. |
| `retained` | Entries unchanged in identity, pin, and provenance. |
| `repinned` | Entries whose logical identity remains but whose exact pin/digest/version binding changes. Reviewable; an existing immutable pin must not be silently rewritten. |
| `provenanceChanged` | Entries whose content identity may be stable or changed but whose source/provenance metadata changed and requires review. |
| `gaps` | Entries that cannot be offered as verified selections, represented with typed gap reasons rather than omitted silently. |

`CatalogUpdate` extends the existing gap vocabulary (`GapReason`/`KnownGap`: `MissingMetadata`, `InvalidDigest`, `UnapprovedSource`, `DuplicateId`, `PinnedVersionMissing`) instead of creating a parallel one.

### Apply and rollback safety

- Every apply path requires explicit review of one specific resolution. No automatic upgrade.
- Optimistic concurrency: an edit/apply based on stale profile data is refused when the stored profile no longer equals the reviewed original (`crates/profiles/src/lib.rs:295-328`).
- Journal and recovery: content is staged, completion is recorded, then published by same-volume rename; interrupted imports recover through the journal and preserve ambiguous state (`crates/profiles/src/storage.rs:206-324`, `crates/profiles/src/lib.rs:331-370`).
- Interrupted apply/recovery preserves complete previous or complete new state, never a half-published instance.
- A rejected archive, changed source after review, validation refusal, or failed copy leaves the library and existing instances byte-identical except for permitted diagnostic/logging behaviour outside player data.
- Retry after interruption yields either the previous complete state or the completed new instance, never a half-published directory.
- Personal data is selected, not swept: worlds, screenshots, logs, and options are each an explicit choice with a visible default of omitted; source integrity is re-hashed before and after copy (CDESK-44).
- No execution: no jar is opened as code, no script is run, no launcher binary is invoked.

### Cross-source pending counts

- Modrinth imports count required/optional client files as `pending_files` when not acquired; the declared download is never fetched by import (`crates/pack/src/lib.rs:264-267`).
- CurseForge manifests carry no hashes or URLs, so every `files` entry is initially unresolved; `pending_files` reflects the unresolved count and is only reduced by verified publication.
- Prism/MultiMC migration records loader components as requirements rather than pretending readiness.
- `pending_files` is bounded by the journal ceiling (`crates/profiles/src/storage.rs:184-204`); an over-large input is refused, not clamped.

## Verification matrix

All qualification cells are `Pending (Not Run)` for live catalog and gameplay. Synthetic-fixture and unit cells are defined by this contract and remain unrun in this docs slice.

| ID | Case | Expected outcome | Unit / synthetic fixture (offline) | Live catalog & gameplay (Pending (Not Run)) |
| --- | --- | --- | --- | --- |
| D1 | Required dependency present | Entry is `Required`; apply proceeds only after review | Defined (contract) | Pending (Not Run) |
| D2 | Optional dependency available | Entry is `Optional`; not required for correct apply | Defined (contract) | Pending (Not Run) |
| D3 | Missing dependency | `Unavailable(NotFound)`; apply blocked for that entry | Defined (contract) | Pending (Not Run) |
| D4 | Distribution-restricted artifact | `Unavailable(Restricted)` distinct from not-found | Defined (contract) | Pending (Not Run) |
| D5 | Provider 429/410/timeout | `Unavailable(ProviderState)` with provider code, not generic missing | Defined (contract) | Pending (Not Run) |
| D6 | Withdrawn pinned artifact | `Unavailable(Withdrawn)` / `PinnedVersionMissing`; previous state intact | Defined (contract) | Pending (Not Run) |
| D7 | Same path collision (case alias / file-dir) | `Conflict` naming the competing path | Defined (contract) | Pending (Not Run) |
| D8 | Same provider project, two versions | `Conflict` naming both versions | Defined (contract) | Pending (Not Run) |
| D9 | Incompatible loader family | `Conflict` (loader family incompatible); no silent skip | Defined (contract) | Pending (Not Run) |
| P1 | Immutable pin present in catalog update | Shown as pinned; never silently re-pointed | Defined (contract) | Pending (Not Run) |
| P2 | Missing pinned artifact | Typed gap; blocks automatic apply; previous state intact | Defined (contract) | Pending (Not Run) |
| P3 | Catalog repin | Reviewable entry in `repinned`; never silent | Defined (contract) | Pending (Not Run) |
| P4 | Provenance change | Entry moves to `provenanceChanged` or `gaps` | Defined (contract) | Pending (Not Run) |
| L1 | Modrinth pack with loader | Loader requirement preserved through export; no downgrade | Defined (contract) | Pending (Not Run) |
| L2 | CurseForge manifest, two loaders | Refused with typed reason before publication | Defined (contract) | Pending (Not Run) |
| L3 | Prism source with loader | Omission naming component plus recorded requirement; instance stays blocked | Defined (contract) | Pending (Not Run) |
| U1 | `CatalogUpdate` diff | `added/removed/retained/repinned/provenanceChanged/gaps` all populated | Defined (contract) | Pending (Not Run) |
| U2 | Stale profile apply | Refused on optimistic-concurrency mismatch | Defined (contract) | Pending (Not Run) |
| U3 | Interrupted apply | Previous complete or new complete state; no half-publish | Defined (contract) | Pending (Not Run) |
| U4 | Rejected archive retry | Library byte-identical; personal data preserved | Defined (contract) | Pending (Not Run) |
| U5 | Source drift between before/after hash | Publication refused; nothing published | Defined (contract) | Pending (Not Run) |
| S1 | Modrinth pending file count | Equals unresolved required/optional client files | Defined (contract) | Pending (Not Run) |
| S2 | CurseForge unresolved count | Equals manifest `files` count; install disabled while gated | Defined (contract) | Pending (Not Run) |
| S3 | Prism source integrity | Source subtree hash before and after must match | Defined (contract) | Pending (Not Run) |

## Safety rules carried from the base contracts

- Allowlist, not denylist. Export/import collects only paths that already satisfy the game-owned directory allowlist (`config`, `mods`, `resourcepacks`, `shaderpacks`, `defaultconfigs`, `kubejs`). Personal data is excluded by construction (`crates/pack/src/lib.rs:331-342`).
- No re-derivation of the index. The stored index bytes and receipt are re-verified before use; a changed receipt refuses the operation (`crates/pack/src/lib.rs:383-392`).
- Hashes describe real bytes. A file whose bytes no longer match its recorded digest is reported as an omission with a typed reason, never re-declared with the old digest (`crates/pack/src/lib.rs:233-237`).
- Bounded output. Over-limit input is refused, not truncated (16 MiB archive, 256 KiB index, 4096 entries, 64 MiB unpacked overrides, 1 TiB declared payload) (`crates/pack/src/lib.rs:13-15`, `crates/pack/src/lib.rs:185-198`, `crates/pack/src/lib.rs:268-273`).
- No traversal. The same validator and registrar the importer runs applies to every emitted path (`crates/pack/src/lib.rs:57-82`, `crates/pack/src/lib.rs:344-359`).
- No execution. Resolution reads and hashes bytes only; it never opens a jar as code and never runs an installer or processor.
- Preview before write. The player sees the exact entry list, omissions, and size before a write path is chosen.
- External gates are visible. The independent-launcher clause of CDESK-42 and the provider clauses of CDESK-43 stay documented as not satisfied until their gates clear.

## Non-goals and gates

- No claim of live catalog qualification: blocked on CDESK-38/CDESK-39 provider approval.
- No claim of gameplay qualification: blocked on CDESK-57 protected runtime host.
- No claim that an independent launcher opened a Carbon export: the matrix in [Modrinth pack round-trip qualification contract](../roundtrip-mrpack.md) has not run.
- No release promotion claim. A row here is supporting evidence only ([Release gates](../release-gates.md)).
- This docs slice does not run Cargo.

## Anchor index

| Anchor | What it establishes |
| --- | --- |
| `docs/pack-dependencies.md` | CDESK-40 resolution/update contract baseline |
| `docs/roundtrip-mrpack.md` | CDESK-42 round-trip and independent-launcher matrix |
| `docs/import-curseforge.md` | CDESK-43 offline archive and provider-gate split |
| `docs/migrate-prism.md` | CDESK-44 read-only discovery, mapping, copy, and source-integrity contract |
| `crates/pack/src/lib.rs:13-15` | Archive/index/entry bounds |
| `crates/pack/src/lib.rs:57-82` | Path validator |
| `crates/pack/src/lib.rs:139-152` | Duplicate-name, offset, and overlap refusal |
| `crates/pack/src/lib.rs:153-169` | Raw-name validation, case aliases, encrypted entries, mode mask |
| `crates/pack/src/lib.rs:170-184` | Override collection and client precedence |
| `crates/pack/src/lib.rs:199-212` | Index size and complete-read requirement |
| `crates/pack/src/lib.rs:215-222` | Format/game/bounds acceptance |
| `crates/pack/src/lib.rs:233-237` | Mandatory SHA-1/SHA-512 |
| `crates/pack/src/lib.rs:254-262` | Env map and client-unsupported handling |
| `crates/pack/src/lib.rs:264-267` | Pending-file counting |
| `crates/pack/src/lib.rs:268-273` | Declared-payload ceiling |
| `crates/pack/src/lib.rs:286-300` | Loader-key acceptance |
| `crates/pack/src/lib.rs:331-342` | Game-owned write allowlist |
| `crates/pack/src/lib.rs:344-359` | Path registrar and collision detection |
| `crates/pack/src/lib.rs:361-433` | Review/import split |
| `crates/pack/src/lib.rs:383-392` | Verbatim index and receipt write |
| `crates/pack/src/lib.rs:496-567` | Import independence and personal-path refusal |
| `crates/profiles/src/lib.rs:71-75` | `ImportedPack` shape |
| `crates/profiles/src/lib.rs:156-181` | Strict `Library` schema |
| `crates/profiles/src/lib.rs:295-328` | Optimistic concurrency |
| `crates/profiles/src/lib.rs:331-370` | Journaled instance publication |
| `crates/profiles/src/storage.rs:184-204` | Journal validation and pending ceiling |
| `crates/profiles/src/storage.rs:206-261` | Staged import and recovery |
| `crates/profiles/src/storage.rs:263-324` | `recover_import` and ambiguous-state preservation |
| `crates/vanilla/src/catalog.rs:69-128` | Gap vocabulary and catalog gaps |
| `crates/vanilla/src/catalog.rs:177-184` | `CatalogMeta` sidecar |
| `crates/vanilla/src/catalog.rs:279-307` | Sidecar discipline |
| `docs/discovery/README.md:36` | Dependency review and pins baseline |
| `docs/discovery/README.md:69` | Review of update dependencies and pins |
| `docs/discovery/README.md:99` | CurseForge provider gate |
| `docs/discovery/README.md:100` | Per-source mapping and permissions |

## Follow-up slices this document does not perform

- CDESK-42 preview and the deterministic `.mrpack` writer are implemented in `crates/pack/src/export.rs`; the self round-trip and independent-consumer cells of the [Modrinth pack round-trip qualification contract](../roundtrip-mrpack.md) have not run, and the export UI remains unimplemented.
- CDESK-43 provider resolution and restricted-download handling remain gated on CDESK-39.
- CDESK-44 copy/publish, worlds, and UI remain unimplemented; loader mapping remains gated on CDESK-34/CDESK-35.
- No unit, synthetic, or live test is run by this docs slice.