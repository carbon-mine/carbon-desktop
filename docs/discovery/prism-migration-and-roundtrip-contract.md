<!-- SPDX-License-Identifier: MPL-2.0 -->
# Prism migration and `.mrpack` round-trip acceptance contract

This is a discovery acceptance contract for the two workflows that cross a launcher boundary: bringing one user-selected Prism Launcher (or MultiMC-shaped) instance into Carbon, and reopening a Carbon-produced `.mrpack` in an independent launcher. It consolidates the mapping decisions already fixed in [Migrating a Prism or MultiMC instance](../migrate-prism.md) and the [Modrinth pack round-trip qualification contract](../roundtrip-mrpack.md), and states the personal-data defaults that [CDESK-48](https://carbonpanel.atlassian.net/browse/CDESK-48) requires when player data crosses either boundary.

**This document is a contract, not evidence.** It records what an implementation must satisfy and what an acceptance cell must show. It does not move any ticket's status and does not claim that a migration, an export, a fixture suite, a third-party build review or a live round-trip has been performed.

## Tracking and provenance

- **CDESK-48 — "Preserve player data through removal and reinstall"** is the live Jira story used here for the personal-data defaults. Its current status is **To Do**; its implementation plan makes explicit deletion choices, retained-files reporting and upgrade/uninstall/reinstall recovery the acceptance basis, and its comment `13233` records that the retention contract document (`docs/retention.md`, PR #79 at `36a8bb9`) merged without demonstrating removal, recovery or native uninstall qualification. The retained-files and preservation rules in [Data retention contract](../retention.md) are therefore the defaults applied below. This document does **not** widen CDESK-48 into a migration or export story; it only states how that story's preservation guarantees apply when data is copied across a launcher boundary.
- The migration slices are tracked separately on CDESK-44; the export and round-trip slices are tracked on CDESK-42. Neither implementation is shipped: there is no Prism parser or migration command, and there is no `.mrpack` writer, export preview or export command in the UI.
- The launcher baseline is the reviewed Prism Launcher 11.1.1 build and pinned-reference notes in [Launcher discovery and first-build handoff](README.md), notably L09 (archive exchange and launcher-profile migration). The primary independent consumer for a future round-trip is that same pinned Prism build, still **pending owner build and licence/copying approval**.
- This page was written from a read-only review of the two contract documents and the live Jira issue against `origin/main` `a0187f08f45a2173eb649ed628ec28f49d9e85ab`. No Cargo command, build, test, launcher launch, installer or filesystem copy was run to produce it.

## Evidence classes and status rule

Every acceptance cell in this document belongs to exactly one class. A cell's status is never promoted by evidence from another class.

| Class | What it exercises | Where it runs | Status |
| --- | --- | --- | --- |
| **U — Unit / synthetic fixture** | Deterministic, offline fixtures with disposable roots and synthetic data only: metadata parse, mapping, refusals, preview counts, source-hash preservation, writer determinism, self round-trip, bounds and hostile paths. | Locked GPUI workspace tests and strict Clippy under **Desktop CI Gate**, on all six target platforms. | **Pending (Not Run)** for this docs-only change. Fixture matrices are specified by CDESK-44 and CDESK-42; no suite was executed here. |
| **O — Pinned-release observation** | Read-only observation of a real Prism 11.1.1 instance to confirm the fixture key spellings and layout match the reviewed build. Separate, non-blocking evidence. | Disposable instance of the pinned build; no Carbon write. | **Pending (Not Run)**. It cannot substitute for class U assertions. |
| **R — Independent build and licence review** | Owner approval of the exact third-party package, installer/build digest and copying terms before that tool may appear in any evidence record. | Owner/product and licence review, per [launcher matrix](README.md). | **Pending owner approval**. Prism 11.1.1 is the proposed primary consumer; Modrinth App, XMCL, ATLauncher and packwiz remain unapproved. |
| **L — Live round-trip cell** | An approved independent launcher opens an owned synthetic Carbon export on a disposable root and its observed result is recorded (V1–V11 below). | Native Windows and Linux packages as approved in class R. | **Pending (Not Run)** and blocked by class R. WSL or hosted filesystem checks are not native gameplay or native launcher evidence. |

A row in class U may pass while a row in class L stays **Pending (Not Run)**; the reverse is not a valid way to advance a U row. "Not shipped", "not run" and "blocked" are distinct states and must be reported as written.

## Prism Launcher migration

### Source and destination contract

Discovery takes exactly one user-selected instance root and reads it without writing. Prism and MultiMC share the MultiMC-family layout, so one typed reader serves both; a MultiMC-shaped and a Prism-shaped fixture with the same content must produce the same plan. Metadata comes from the INI-style instance configuration and the JSON component map: `net.minecraft` declares the game version, every other component is described rather than silently accepted. Missing or truncated metadata, a missing `net.minecraft`, a version contradiction or a non-ordinary root is a typed refusal, not a repair. No value is inferred from directory names, jar contents or another launcher's manifest. Details and exact limits are in [migrate-prism.md, Source discovery and Destination contract](../migrate-prism.md).

| Source item | Destination result | Acceptance condition (class U) |
| --- | --- | --- |
| Display name | Mapped, lossy | Trimmed to 1–80 Unicode scalar values; refused character classes are rejected, not stripped. Duplicate names are legal. |
| Declared game version | Mapped only for the five supported identifiers | Any other version is an explicit omission, not text carried into the profile. |
| Memory allocation | Mapped in 512–16,384 MiB | Out of range is refused with the range, not clamped. |
| Window overrides | Mapped in 320–7,680 × 240–4,320 | Out of range is refused. |
| Saved server address | Opt-in, omitted by default | Even when mapped, the instance is never join-ready; it stays blocked by the existing requirement/launch guards. |
| Loader and other components | Omitted with a recorded requirement | Carried as `importedPack` with source name, loader description and pending file count so the instance is not presented as playable. |
| Prism icon file | Omitted; `iconId` refers to a Carbon-owned icon | No source icon file is copied into the profile record. |
| Identity | Fresh version 4 UUID | A source identity is never reused and an existing instance is never adopted. |
| `mods`, `config`, `defaultconfigs`, `kubejs`, `resourcepacks`, `shaderpacks` | Mapped under a migration-owned reviewed allowlist | The archive allowlist is not widened to serve migration; a user-selected local instance and an untrusted archive keep separate trust levels. |
| Java path, JVM arguments, wrapper commands, groups, notes, launcher settings, logs, crash reports | Omitted | Nothing executable is recorded or invoked; no jar is opened as code. |

Publication goes through the existing import journal, not a second one and not a direct index write. Instance contents are created and published before indexing, and a late failure reconciles through the library so no half-published profile remains. Every destination path passes the shared validator and collision registrar; relative, absolute, device-name, trailing-dot/space, backslash, `..` and case-only-colliding components are refused before any copy. Links are refused in both directions with `symlink_metadata`/ordinary-file discipline at discovery and again at publication. See [migrate-prism.md, Source names, links and scan limits; Non-destructive source preservation](../migrate-prism.md).

### Personal-data defaults (CDESK-48 boundary)

The defaults below implement CDESK-48's "preserve player data by default, delete only by explicit scoped choice" rule. They are the values the preview must show before any write; a silent adjustment is a defect.

| Personal-data class | Default | Explicit alternative | Boundary |
| --- | --- | --- | --- |
| Worlds under `saves` | Omitted | Opt-in per world | A selected world is copied into `game/saves`; it is never bound, moved or launched directly. |
| Screenshots | Omitted | Opt-in | Personal data is selected, never swept. |
| `options.txt` and game settings | Omitted | None until an owner decides among a reviewed subset, a Carbon-owned settings record or no mapping | The profile record has no settings fields and the pack scope refuses a root `options.txt`. |
| Saved server address | Omitted | Opt-in | Treated as player data; mapping it does not make the instance join-ready. |
| Logs, crash reports, groups, notes | Omitted | None | They remain in the source. |
| Source instance tree | Preserved byte-for-byte, always | None | Read-only opens only; no rename, delete, attribute write or in-place upgrade. A subtree hash is taken before and after; a difference refuses publication and publishes nothing. |

A partial world scan reports `world_issue` and locks save targets rather than guessing; a preview that cannot finish counting says so instead of reporting zero. All three allowlists and the source-hash comparison are acceptance criteria, not diagnostics. Retrying the same selection produces a second independent instance and leaves the first untouched.

### Migration acceptance checklist

| # | Cell | Class | Status |
| --- | --- | --- | --- |
| M1 | Same content in MultiMC shape and Prism shape yields the same typed plan. | U | Pending (Not Run) |
| M2 | Every mapped field and every refused/omitted field appears in the preview with its typed reason and matching counts. | U | Pending (Not Run) |
| M3 | Out-of-range memory/window, over-long or control-character name, unsupported version and truncated metadata each refuse without a write. | U | Pending (Not Run) |
| M4 | Hostile, case-colliding, absolute, device-named and symlinked source paths refuse before any copy. | U | Pending (Not Run) |
| M5 | Source subtree hash is identical before and after a successful copy; a deliberately modified source refuses publication. | U | Pending (Not Run) |
| M6 | Personal-data defaults hold: worlds and screenshots omitted, settings omitted, address omitted; the opt-in variants copy only what was selected. | U | Pending (Not Run) |
| M7 | Interrupted publication reopens as the previous complete state or the completed instance; a retry creates an independent second instance. | U | Pending (Not Run) |
| M8 | No destination path exists outside `instances-v1/<new-id>/game`; no network request, account or credential is touched. | U | Pending (Not Run) |
| M9 | A pinned Prism 11.1.1 instance's metadata keys and component map match the fixture assumptions. | O | Pending (Not Run); non-blocking |
| M10 | The exact Prism build and its licence/copying terms are approved as a reference and as a future independent consumer. | R | Pending owner approval |

## `.mrpack` round-trip

### Current boundary

Carbon imports a bounded client-side `.mrpack` subset but does not export one. The review, import, stored-index receipt and override-merge paths are implemented; the writer, typed export preview, self round-trip tests and UI export command are not. No independent-launcher run is recorded, so the CDESK-42 acceptance clause about reopening a resulting archive in an independent tool is **not satisfied**. See [roundtrip-mrpack.md, Implementation status](../roundtrip-mrpack.md).

### Mapping decisions the acceptance cells must enforce

| Field / entry | Round-trip class | Rule |
| --- | --- | --- |
| `formatVersion`, `game`, `dependencies.minecraft` | Preserved | Re-emit as stored and validated; refuse values the importer would reject. |
| `versionId`, unknown index members | Preserved in stored bytes | Re-emit the original bytes; never substitute the profile name, a date or a reconstructed model. |
| `name` | Preserved in bytes, lossy against the live profile name | A later local rename does not change the export. |
| `dependencies.<loader>` | Preserved | Re-emit key and value; never add a loader or silently downgrade to vanilla. |
| `files[]` declarations (`path`, sizes, SHA-1/SHA-512, `downloads`, `env`) | Preserved declaration | Re-emit unchanged; export performs no network request and never fabricates a payload. |
| Payload bytes for declared files | Omitted | Listed in the preview with path, declared size and the reason "not acquired". |
| `overrides/` and `client-overrides/` | Lossy layer identity | The instance holds only the merged tree; the chosen export layer is `client-overrides/` for every accepted game file. |
| `server-overrides/`, other root entries, `pack.sha256` | Omitted | `pack.sha256` is a Carbon-local receipt: verify it first, then exclude it from the archive. |
| Timestamps, compression, entry order, extra fields | Lossy, no semantic value | Fixed for byte-deterministic output. |

The export writer enumerates only the six game-owned directories (`config`, `mods`, `resourcepacks`, `shaderpacks`, `defaultconfigs`, `kubejs`). It is an allowlist, not a filtered walk of `game/`, so a new personal directory cannot enter by default. Worlds/saves, player options, logs, crash reports, screenshots, server lists, last-session data, Carbon receipts, launcher metadata and credentials are excluded by construction. Included directories can still hold player-specific values, so the export is **not** described as redacted or sanitized; the preview lists every path and the player chooses.

### Round-trip acceptance checklist

| # | Cell | Class | Status |
| --- | --- | --- | --- |
| T1 | A spec-conformant index is re-verified and re-emitted byte-for-byte; a changed receipt or identity mismatch refuses the export. | U | Pending (Not Run) |
| T2 | Two exports of an unchanged instance are byte-identical under the fixed writer recipe. | U | Pending (Not Run) |
| T3 | Re-import of the export reproduces the export review's name, version, loader, pending counts, override count and declared digests. | U | Pending (Not Run) |
| T4 | Client-overrides precedence, scope refusal, case-collision refusal, receipt/content drift, hostile names and all named ceilings behave as specified. | U | Pending (Not Run) |
| T5 | Empty-pack, loader-retention and second-root independence cases pass. | U | Pending (Not Run) |
| T6 | No personal-data class, credential or unacquired payload appears in the archive or in the exported instance listing. | U | Pending (Not Run) |
| T7 | A cancelled or failed export leaves no partial `.mrpack` at the destination. | U | Pending (Not Run) |
| T8 | The exact Prism 11.1.1 build, installer digest and licence/copying review are approved and recorded. | R | Pending owner approval |
| T9 | V1 — the approved tool opens the archive without a format or ZIP error. | L | Pending (Not Run), blocked by T8 |
| T10 | V2 — the tool reads name, pack version, game version and loader requirement from the stored index. | L | Pending (Not Run), blocked by T8 |
| T11 | V3/V4 — exported `client-overrides/` paths materialize at recorded locations and the tool's layer handling is observed, not assumed. | L | Pending (Not Run), blocked by T8 |
| T12 | V5/V6 — the declared loader is reported or explicitly unsupported, and unacquired files are pending/refused, never silently skipped. | L | Pending (Not Run), blocked by T8 |
| T13 | V7/V8 — no personal data beyond the archive declaration appears, and no unauthorised game, installer or processor execution is observed. | L | Pending (Not Run), blocked by T8 |
| T14 | V9/V10 — a second import is independent; Carbon's own re-import is a control, not independent evidence. | L | Pending (Not Run), blocked by T8 |
| T15 | V11 — hostile-archive reactions are recorded as tool behavior, not as a Carbon pass. | L | Pending (Not Run), blocked by T8 |

Every class-L result must record the exact Carbon commit and exported archive SHA-256, the tool name/version/build digest and licence-review reference, OS/architecture/filesystem/package identity, steps including network availability, sanitized observed output, and pass/fail/blocked status with every limitation. A result from a different build, archive or similar tool is not a gate pass, and a hosted or virtual run is evidence for that environment only.

## Claim boundary

| Claim | Status |
| --- | --- |
| "Carbon previews and imports a bounded client-side `.mrpack` subset." | Implemented, with the limits in [roundtrip-mrpack.md](../roundtrip-mrpack.md). |
| "Carbon reads a selected Prism instance into a preview that preserves player data by default." | **Not claimable.** No migration implementation; class U and O cells are Pending (Not Run). |
| "Carbon exports or round-trips an `.mrpack`." | **Not claimable.** No writer and no self round-trip evidence. |
| "An independent launcher opened a Carbon export." | **Not claimable.** Class R approval is pending and every class-L cell is Pending (Not Run). |
| "These fixture matrices pass on all six platforms." | **Not claimable for this change.** Docs-only PR; Cargo and Desktop CI Gate were not run. |

## Open owner decisions and blockers

1. Game-settings mapping, world default and saved-address default need recorded owner decisions; leaving them implicit changes what the migration preview must say. CDESK-48's preservation rule is the recommended starting point for each.
2. Export layer placement is `client-overrides/` by contract; changing it requires a contract revision before implementation.
3. Payload acquisition is unresolved: declared files cannot carry verified bytes until an acquisition slice stores them.
4. Independent-tool approval is blocked on the exact Prism 11.1.1 package and its licence/copying review; alternates have unresolved terms or behavior mapping.
5. Platform coverage must stay honest. The baseline names Windows and Linux; macOS packaging and an approved consumer build are not assessed here. WSL filesystem checks are not native evidence.
