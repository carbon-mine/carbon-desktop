# CurseForge manifest archive import contract

This document defines the planned offline contract for importing a CurseForge `manifest.json` archive into Carbon Desktop. It is a docs/contract slice for CDESK-43. No CurseForge provider integration, no archive-import implementation, and no native runtime behavior is shipped by this document.

Read this together with [Launcher discovery and first-build handoff](discovery/README.md), [Personal vanilla profiles](profiles.md), and [Data retention contract](retention.md). The existing `.mrpack` importer in `crates/pack/src/lib.rs` is the current archive-handling baseline; CurseForge import must reuse its safety properties rather than invent a parallel archive path.

## Status

**Unshipped.** Carbon Desktop does not currently import CurseForge manifest archives. This document records the offline parsing/validation boundary, archive-safety requirements, and the explicit external-provider gate that blocks download resolution.

## CDESK-39 external distribution/API gate split

CDESK-43 has two halves with different blockers. They must not be conflated.

| Half | Status | What it covers | What it must not do |
| --- | --- | --- | --- |
| Offline archive contract | Parallel now, unshipped | Parse and validate a local CurseForge manifest archive; enumerate manifest file entries as unresolved requirements; copy only allowed override content into a new instance through the existing journaled import path; report unresolved counts and omissions before mutation. | No provider request, no API key use, no terms decision, no unofficial scraping, no third-party mirror, no cached URL guessing, no download resolution. |
| Provider resolution and restricted download handling | Gated by CDESK-39 | Resolve `projectID`/`fileID` entries through approved CurseForge access, verify returned digests/sizes, distinguish restricted/missing/not-distributable/provider-failure outcomes, and support any approved manual user-assisted path for author-disallowed files. | Must not start before Desktop has approved service access and fixture/distribution permissions. Must not present an unavailable provider as a generic failure. |

The discovery baseline already records this gate: CurseForge catalog/download qualification is blocked until Desktop has approved service access and fixture permissions, and author-controlled distribution may make files unavailable ([discovery/README.md:96](discovery/README.md#L96)). CurseForge manifest is also named as a per-source mapping that requires its own permissions and mapping review ([discovery/README.md:97](discovery/README.md#L97)). Before import/export, Carbon should list mapped files, omissions, private data, and terms ([discovery/README.md:34](discovery/README.md#L34)).

## Offline manifest boundary

The offline input is a local archive containing `manifest.json` at the archive root plus the declared overrides directory. The manifest describes a Minecraft modpack; it does not carry Modrinth-style per-file hashes, download URLs, or `env` maps.

Planned offline parsing/validation boundaries:

- **Archive identity:** accept only the expected local archive file selected by the user. Reuse the existing regular-file/link refusal and bounded read discipline used by pack review/import (`crates/pack/src/lib.rs:92-137`).
- **Archive structure:** refuse duplicate entry names, non-zero archive offset, overlapping entries, encrypted entries, unsupported entry modes, and unsupported/raw path encoding (`crates/pack/src/lib.rs:139-169`).
- **Manifest location and shape:** require `manifest.json` at archive root. Validate JSON as a typed manifest; unknown or invalid required fields are refused. A wrong `manifestType`, unsupported `manifestVersion`, or malformed manifest is a typed parse refusal.
- **Pack identity:** the manifest name follows the existing profile-name rule: reject control and directional formatting characters, trim surrounding whitespace, and persist a value of 1 to 80 Unicode scalar values. The validated name and version are retained in the parse result.
- **Minecraft version:** the manifest's Minecraft version must map to a supported Carbon version. A version outside the supported catalogue is refused with a named reason, not coerced (`crates/profiles/src/lib.rs:36-67`).
- **Loader component:** allow at most one recognised loader component/family prefix. Carbon's offline parser currently accepts only the exact Fabric, Quilt, Forge and NeoForge provider ids. A valid manifest naming another loader is outside this parser's supported scope and is refused explicitly, not treated as malformed. Missing, unknown, ambiguous, or multiple loader components are also refused with a typed reason. No loader installation or processor execution is part of this contract.
- **Files entries:** each `files` entry is an unresolved requirement carrying provider identifiers (`projectID`, `fileID`) and required/optional intent as defined by the manifest. Identifiers are validated as bounded integer values at parse time; identifier fields must not smuggle URLs, paths, or arbitrary strings. The accepted ceiling is a Carbon parser bound, not a CurseForge schema limit, and a larger value is refused rather than clamped. Exact duplicate `(projectID, fileID)` pairs are refused. Distinct files for the same project remain separate unresolved requirements; listing a project does not establish that any file for it is installed, installable, or authorized for installation.
- **Counts and bounds:** refuse manifests or override trees that exceed archive, index, entry-count, unpacked-size, or declared-payload ceilings. Inherit the existing pack bounds unless a narrower CurseForge-specific bound is justified and documented (`crates/pack/src/lib.rs:13-15`, `crates/pack/src/lib.rs:185-198`, `crates/pack/src/lib.rs:219`, `crates/pack/src/lib.rs:268-273`).
- **Review before mutation:** produce a review that names mapped files, unresolved file requirements, copied overrides, omissions, and private-data exclusions before any import write. A changed source after review is refused, matching the existing reviewed-import pattern (`crates/pack/src/lib.rs:361-433`).

## Archive safety

CurseForge archives are untrusted input. The importer must enforce the same or stricter safety rules as the existing pack path.

### Path and traversal rules

- Reuse one path validator/registrar for every emitted path; no second ad hoc path check (`crates/pack/src/lib.rs:57-82`, `crates/pack/src/lib.rs:344-359`).
- Refuse `..` components, absolute paths, rooted paths, backslashes where a normalized archive path is required, empty components, and ambiguous separators.
- Refuse Windows device names and trailing dot/space path forms, including overrides directory names and archive entry paths.
- Refuse case-only collisions, file/directory collisions, and alias collisions.
- The declared overrides directory must be a single validated component/name as permitted by the format, not a path traversal target. A value such as `..`, an absolute path, or a device name is refused before entries are read.

### Entry and size bounds

- Enforce a hard archive size cap and reject reads beyond the cap.
- Enforce index/manifest size caps and reject oversized metadata before trusting it.
- Enforce entry-count ceilings and unpacked override ceilings with overflow-safe accumulation.
- Reject overlapping ZIP entries, duplicate names, encrypted entries, unsupported file modes/symlinks/device entries, and malformed/truncated archives without partial publication.

### Write scope and personal data

- Copy only game-owned content directories allowed by the import contract. The existing `.mrpack` write scope allows `config`, `mods`, `resourcepacks`, `shaderpacks`, `defaultconfigs`, and `kubejs` (`crates/pack/src/lib.rs:331-342`). CurseForge overrides must be limited to an equivalent explicit allowlist; no broader write scope is implied.
- Never extract or copy personal/player data from a third-party archive: saves/worlds, logs, screenshots, account state, launcher metadata, and launch configuration remain outside archive write scope. The current pack tests already assert personal-path refusals for `saves/` and `options.txt` (`crates/pack/src/lib.rs:559-565`); the CurseForge path must preserve that boundary.
- Imports create a new Carbon instance/profile content area. They must not write into an existing instance's player-owned `game/` data except through the explicitly designed, journaled import publication flow for that new instance.

## Unresolved requirements and persistence

The offline half cannot verify or publish remote mod files because CurseForge manifests do not include file hashes or download URLs. Therefore:

- Every manifest `files` entry is initially unresolved in the offline flow.
- The parsed result carries an explicit unresolved state even when the manifest lists zero files. An empty list means only that nothing was listed; it never means installation was verified.
- Nothing is declared resolved or installed without a verified digest from an approved source.
- The review/import result must report the unresolved count and the gate reason when provider resolution is unavailable.
- Unresolved CurseForge identifiers must not be forced into `profiles.json` by widening `ImportedPack` ad hoc. `ImportedPack` currently contains only `name`, `loader`, and `pending_files` (`crates/profiles/src/lib.rs:71-75`), and `Library` is a strict versioned schema (`crates/profiles/src/lib.rs:156-181`).
- A sidecar record beside the imported instance is the planned place for bounded unresolved requirement metadata, subject to normal validation on read. A tampered or oversized sidecar is refused rather than trusted.
- `pending_files` may represent the unresolved count only when it remains consistent with journal/import validation. The import journal currently requires `pending_files <= 4096` (`crates/profiles/src/storage.rs:184-204`); an over-large manifest/import must be refused, not clamped.

## Recovery and preservation

Offline import must preserve user data on rejection, retry, or interruption:

- Use the existing journaled import publication model: staged content is prepared, completion is recorded, and the profile/index is published through the existing recovery path (`crates/profiles/src/lib.rs:331-370`, `crates/profiles/src/storage.rs:206-324`).
- A rejected archive, changed source after review, validation refusal, or failed copy leaves the library and existing instances byte-identical except for permitted diagnostic/logging behavior outside player data.
- Retry after interruption yields either the previous complete state or the completed new instance, never a half-published directory.
- Recovery preserves ambiguous state and only removes its own recorded staging directory (`crates/profiles/src/storage.rs:263-324`).

## Non-goals

This contract explicitly does not claim:

- Modrinth `.mrpack` semantics for CurseForge manifests.
- CurseForge catalog browsing, API client implementation, or provider authentication.
- Downloading, installing, or verifying restricted/modpack files without approved CDESK-39 access.
- Forge/NeoForge/Fabric/Quilt loader installation, processor execution, Java provisioning, or launch.
- Gameplay, server join, or managed-registry interoperability claims.
- Unofficial scraping, redistribution, or bypass of author distribution settings.

## Verification expectations for a future implementation

A future implementation slice should prove the offline contract with synthetic, inert fixtures and no provider requests. At minimum:

- Valid minimal manifest review reports unresolved requirements and copies only allowed overrides.
- Wrong manifest type/version, unknown/ambiguous loader, unsupported Minecraft version, and invalid identifiers are refused with typed reasons.
- Path traversal, device names, trailing dot/space, case collisions, disallowed personal paths, oversize/count bounds, encrypted/symlink/overlapping/malformed archives are refused before publication.
- Changed source after review is refused.
- Retry/rejection/interruption preserve existing library and player data.
- The UI/review surface states unresolved CurseForge-gated files explicitly and disables gated install actions while CDESK-39 is unapproved.

Any implementation must pass the normal repo checks for touched code and the Desktop CI Gate before merge. This docs-only slice does not run Cargo.