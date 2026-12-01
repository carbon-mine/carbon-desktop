# Portable profile export contract

This document defines the Slice 3 export contract and author-format evaluation for
Carbon Desktop. It is a documentation and contract slice only: there is no export
writer, preview UI, import of foreign author formats, network resolution, upload,
or publisher integration in this change.

The contract is grounded in the shipped profile and archive anchors at
`origin/main` `6facc33`: `crates/pack/src/lib.rs`,
`crates/profiles/src/lib.rs`, `crates/profiles/src/storage.rs`,
`crates/profiles/src/server.rs`, `crates/profiles/src/targets.rs`,
`crates/profiles/src/library.rs`, `crates/profiles/src/folder.rs`,
`crates/profiles/src/icons.rs`, `crates/vanilla/src/game/view.rs`,
`crates/setup/src/lib.rs`, and the current docs under `docs/`.

## Scope

The export contract covers a deterministic, local, preview-before-write plan for a
single portable profile export. A future implementation must classify every
candidate entry as included, excluded, or omitted. The plan is the single source
of truth for both preview and write; preview and write must not be computed by
different rules.

The contract does not authorize:

- importing Prism/MultiMC, ATLauncher, packwiz, CurseForge, or other foreign
  author formats;
- claiming fidelity for an unimplemented format;
- exporting credentials, tokens, keyring references, session material, or logs
  with canaries;
- exporting personal data by default;
- following symlinks or Windows reparse points into exported content;
- bundling shared game-file store objects blindly;
- network access, remote artifact resolution, upload, sharing, publishing, or
  telemetry.

## Current shipped anchors

| Anchor | Current shipped behavior | Export relevance |
| --- | --- | --- |
| `crates/profiles/src/lib.rs` | `Profile` stores `id`, `name`, `version`, `memoryMiB`, `windowWidth`, `windowHeight`, optional `iconId`, optional `importedPack`, and optional `serverAddress`. `ImportedPack` stores `name`, optional `loader`, and `pendingFiles`. | These are the only profile fields a portable export can map without inventing data. |
| `crates/profiles/src/storage.rs` | Personal library data lives under `personal/` (`profiles.json`, lock, Java choices, import journal) and private instance content lives under `instances-v1/<id>/`. Writes are staged and published by rename; ordinary directories/files and link refusal are enforced. | Export must treat `personal/` and `instances-v1/` as app-owned storage classes with different exposure rules. |
| `crates/profiles/src/server.rs` | `ServerAddress` is a normalized DNS/IPv4/bracketed IPv6 address with optional port; parsing performs no DNS lookup. Server join readiness distinguishes no server, unqualified pack, and protected launch unavailable. | A server address is portable metadata only when explicitly selected; it is not a credential, but it can be personal/network-identifying. |
| `crates/profiles/src/targets.rs` | Passive launch targets are stored per instance in `personal/targets-<id>.json`; local worlds are discovered under `instances-v1/<id>/game/saves` and never followed through links/reparse points. | World/save labels and target preferences are personal data and must not be exported by default. |
| `crates/profiles/src/library.rs` | World projection is read-only and identifies worlds by backing instance UUID plus exact save directory name. Library mode is app-owned presentation state in `personal/library-mode.json`. | World identity is not a portable path; presentation state is local UI state. |
| `crates/profiles/src/folder.rs` | The system folder opener reveals only `instances-v1/<id>/game`. | The game directory is the user-visible instance content root, not the whole instance storage root. |
| `crates/profiles/src/icons.rs` | Icon choices are built-in Carbon artwork IDs; unknown future IDs are preserved but only built-in choices can be selected. | Icon IDs may be exported only as Carbon metadata; other formats will usually lose them. |
| `crates/pack/src/lib.rs` | `.mrpack` review/import is bounded (`MAX_ARCHIVE` 16 MiB, `MAX_INDEX` 256 KiB, `MAX_ENTRIES` 4096), rejects unsafe paths/links/device names/collisions, accepts only selected game-content paths, and imports client overrides into a staged `instances-v1/<id>/game`. | Export must reuse the same safety mindset: bounded, deterministic, path-safe, no silent unsafe inclusion. |
| `crates/vanilla/src/game/view.rs` | Prepared private vanilla content lives under `instances-v1/<id>/content`; `view.lock` is a preparation/lease file; active shared game-file receipts live under `game-files-v1/active`; verified store objects live under `game-files-v1`. | `content`, `view.lock`, and `game-files-v1` are internal/runtime/storage classes and must not be exported as raw local filesystem state. |
| `crates/setup/src/lib.rs` | Setup verifies `game-files-v1/active/<id>.json` receipts and refuses missing/invalid active receipts. | Active receipt presence is local installation state, not portable profile content. |

## Exact data-class boundaries

The paths below are app-owned library-root classes. A portable export must
classify them by data class, not by convenience.

| Data class | Exact boundary | Contains | Default export classification | Notes |
| --- | --- | --- | --- | --- |
| Personal library metadata | `personal/` | `profiles.json`, `profiles.lock`, `java.json`, `library-mode.json`, `folders.json`, `targets-<id>.json`, pack-import journals, and other app-owned profile metadata. | Exclude raw files by default. | Raw `personal/` files contain local library state, IDs, preferences, and local paths (for example Java directory choices). A portable export may emit a derived manifest from selected fields, but must not copy this tree verbatim. |
| Instance game content | `instances-v1/<id>/game` | The instance's private game directory: saves, options/config, screenshots, resource/shader packs, logs, and other game/runtime files created for that instance. | Exclude by default; selectively include only explicitly opted-in categories after preview. | This is the only user-facing instance content root revealed by `open_game_folder`. Paths must be normalized relative to this root before any archive write. |
| Prepared private view content | `instances-v1/<id>/content` | Prepared vanilla/private game files, staged view content, natives/assets/libraries layout used by the view builder. | Exclude. | This is generated/local prepared content. It may contain absolute-path-derived layout assumptions or machine-specific prepared state and can be rebuilt from verified sources. |
| Instance view lease | `instances-v1/<id>/view.lock` | Lock/lease file for private view preparation and access. | Exclude. | It is a runtime coordination artifact, not profile content. |
| Shared game-file store | `game-files-v1` | Verified shared immutable game-file objects and active receipts (`game-files-v1/active/<id>.json`). | Exclude raw store objects and receipts. | Shared content must be referenced by identity where a format supports it; never blindly bundle store objects or local receipts. |
| Local fixture/sample store | `fixture-library-v1` (when present in app-local fixture flows) | Deterministic inert fixture objects and player sample state used by storage tests/review flows. | Exclude. | Fixture data is not a user profile export source. |

Any file not covered by an explicit allow rule is omitted with a reason. Unknown
is not included.

## Portable export contract

### Plan model

A future exporter must produce a deterministic export plan before writing bytes.
The plan records:

- export schema/version identifier;
- source profile identity used for preview (profile ID and a stable profile
  snapshot/hash);
- selected export format/profile target;
- normalized relative destination path for every candidate entry;
- classification: `include`, `exclude`, or `omit`;
- reason code for every `exclude` or `omit`;
- data class for every candidate entry;
- personal-data opt-in selections;
- byte counts and entry counts for included entries;
- warnings for lossy mappings or unsupported fields.

The same plan object/serialization must drive the preview UI and the archive
writer. If the source profile snapshot or candidate file set changes after
preview, the write must be refused and the user must re-preview.

### Default inclusion policy

The default export is metadata-first and conservative.

| Class | Default | May be included only with explicit opt-in |
| --- | --- | --- |
| Profile identity and launch preferences | Include derived fields needed by the chosen format: name, pinned Minecraft version, memory/window preferences where representable, loader metadata where representable. | N/A |
| Server address | Exclude by default. | User explicitly opts into exporting network destination metadata. |
| Saves/worlds | Exclude. | User explicitly opts into saves/personal world data. |
| Screenshots | Exclude. | User explicitly opts into screenshots/media. |
| Options/config/resource packs/shader packs | Exclude. | User explicitly opts into personal configuration/content categories. |
| Credentials, tokens, keyring/session material, account IDs, logs with canaries | Never include. | No opt-in. |
| Local absolute paths, cache paths, store paths, lock files, receipts, journals | Never include. | No opt-in. |
| Shared `game-files-v1` objects | Never include raw objects. | No opt-in; use references only where representable. |

### Path and archive safety

Export writing must follow the same defensive posture already used by pack review
and profile storage:

- normalize candidate paths to relative archive paths;
- reject `..`, absolute paths, drive letters, UNC paths, empty paths, NUL/control
  characters, and device/reserved names;
- reject duplicate archive names and case-collision pairs;
- inspect source entries with `symlink_metadata` and never follow symlinks or
  Windows reparse points;
- omit or refuse non-ordinary entries with an explicit reason;
- enforce archive/count/size bounds before publishing;
- write to a same-directory temporary file, flush/fsync as required, then rename
  into place;
- never publish a partial archive;
- never overwrite an existing destination without explicit confirmation.

### Redaction and privacy invariants

- No credential, token, password, refresh/session secret, keyring reference, or
  OS secret-store value is exported.
- No absolute local filesystem path is written into manifests or archive metadata.
- No personal data leaves by default. Saves, screenshots, options/config, logs,
  and similar user data require explicit opt-in.
- Unknown files are omitted by default with a reason; omission must be visible in
  preview.
- Shared immutable content is referenced, not copied, when the selected format
  supports references.
- Export has no network behavior. Missing remote metadata is reported as lossy or
  unavailable; it is not fetched.

## Format evaluation matrix

Sources reviewed for this matrix: Modrinth modpack format docs
<https://support.modrinth.com/en/articles/8802351-modrinth-modpack-format-mrpack>,
Modrinth pack usage docs
<https://support.modrinth.com/en/articles/8802250-modpacks-on-modrinth>,
Prism Launcher wiki (instance creation/import/copy/migration pages)
<https://prismlauncher.org/wiki/getting-started/create-instance/> and
<https://prismlauncher.org/wiki/getting-started/migrating-multimc/> and
<https://prismlauncher.org/wiki/help-pages/zip-import/>,
ATLauncher source/project <https://github.com/ATLauncher/ATLauncher>,
packwiz <https://packwiz.infra.link/>,
and CurseForge third-party API terms/distribution docs
<https://support.curseforge.com/support/solutions/articles/9000207405-curse-forge-3rd-party-api-terms-and-conditions>
and
<https://support.curseforge.com/support/solutions/articles/9000207877>.
This is a desk evaluation; no foreign-format writer is implemented here.

| Format | Mapped fields | Lossy / unmapped fields | Permissions / redistribution | Status | Why deferred / excluded |
| --- | --- | --- | --- | --- | --- |
| Modrinth `.mrpack` | Minecraft version; loader dependency where representable; file entries with hashes/download URLs/env; `overrides`/`client-overrides` for allowed game-content paths. Current Carbon `.mrpack` import already understands this bounded subset. | Carbon profile UUID, memory/window preferences, Java choice, server address, library folders, world labels, icon, pending/unsupported loader state semantics, personal saves/options/screenshots by default, and any non-game-content local files. | Exporting downloadable artifacts requires rights to redistribute or a reference-by-URL/hash model with permitted sources. User personal data requires explicit opt-in. | Candidate for a future bounded writer; evaluation only in this slice. | A faithful writer needs a versioned manifest decision, explicit personal-data opt-in model, remote artifact reference policy, and preview/write implementation. Current code imports a subset but does not export. |
| Prism/MultiMC instance | Instance name, Minecraft version, loader/components, memory/window settings, and selected managed files can be represented conceptually. | Carbon profile UUID, Carbon icon IDs, server binding model, library folders/world projection, target preferences, pending-file/import provenance semantics, and Carbon-specific safety metadata. | Exporting third-party mods/packs requires permission; Prism/MultiMC exports may include files whose redistribution rights differ. Personal data must remain opt-in. | Deferred. | Carbon has no Prism/MultiMC writer, no component-model mapping, and no fidelity test for its config/layout variants. A lossy writer would create misleading interoperability claims. |
| ATLauncher instance/package | Name, Minecraft version, loader, and selected content can be represented at a high level. | Carbon-specific profile metadata, passive target preferences, world projection, icon catalog, server join readiness, and exact local storage classes. | ATLauncher format/tooling and third-party content carry their own licensing/redistribution constraints; author/publisher rights must be checked per artifact. | Deferred. | No ATLauncher writer or schema mapping exists in Carbon. Export would require separate format selection, permission checks, and round-trip validation. |
| packwiz | Minecraft version, loader, and mod/file metadata can be expressed as pack metadata and index/toml structures in principle. | Carbon local profile settings, Java path/managed choice, window/memory unless deliberately mapped, server binding, worlds/saves, targets, folders, icons, and local-only content. | packwiz packs typically reference downloadable files; redistribution rights and source URLs/hashes must be lawful and stable. Personal data is out of scope by default. | Deferred / excluded as a first export target. | packwiz is an authoring/distribution workflow, not a one-file local profile snapshot. It needs network/source decisions and publisher intent outside the local export contract. |
| CurseForge pack | Name, Minecraft version, loader, and mod/file references may be representable where CurseForge metadata exists. | Carbon local-only metadata, pending file state, custom/local files without CurseForge mapping, personal data, server binding semantics, and non-CurseForge provenance. | CurseForge third-party API terms and project distribution settings restrict automated access and redistribution. Some files are not available for third-party download. | Excluded for now. | API terms, distribution permissions, and third-party key/access requirements make it unsuitable for a default local export path without explicit legal/product approval. |

## Carbon fields that do not map cleanly

The following current fields have no faithful cross-format representation and must
be treated as Carbon-only metadata or omitted with an explicit reason:

- `Profile.id` (internal UUID identity);
- `Profile.iconId` (built-in Carbon artwork ID);
- `Profile.serverAddress` (portable only as opt-in metadata, not a universal pack
  field);
- `ImportedPack.pendingFiles` and Carbon-specific import readiness semantics;
- Java selection (`personal/java.json`, directory path or managed preference);
- library mode (`personal/library-mode.json`);
- folders and world labels (`personal/folders.json`, `personal/targets-<id>.json`);
- world projection identity and scan issues;
- local lock/journal files, view leases, active receipts, and shared store paths.

## Required preview and write invariants

A future implementation must satisfy these invariants before exposing export:

1. **Preview equals write.** The archive writer consumes the reviewed plan, not a
   recomputed file walk.
2. **No silent omission.** Every excluded/omitted candidate has a reason.
3. **Default private.** Personal data and network destinations are off unless the
   user opts in.
4. **No credential export.** Secrets and secret-adjacent logs are never included.
5. **No unsafe paths.** Traversal, absolute paths, device names, duplicates, case
   collisions, links, and reparse points are refused or omitted safely.
6. **No raw store export.** `game-files-v1`, `content`, and `view.lock` are not
   copied as raw local storage.
7. **Atomic publish.** Temp file + fsync + rename; no partial output published.
8. **No destination overwrite without confirmation.** Existing user-selected files
   require explicit confirmation.
9. **Deterministic ordering.** Entries are ordered by normalized relative path so
   identical inputs produce identical plans/manifests.
10. **Bounded output.** Entry count and byte limits are enforced before publish.

## Verification expectations for future implementation

When implementation slices land, they should add synthetic tests for:

- preview classification showing included/excluded/omitted reasons;
- personal-data opt-in off/on behavior;
- credential/log/canary redaction;
- symlink/reparse/traversal/device-name/case-collision refusal;
- deterministic plan ordering and re-preview on source change;
- archive bounds and temp-write/rename publication;
- round-trip reading through `crates/pack` for the chosen supported format.

This document intentionally makes no claim that those tests or writers exist today.
