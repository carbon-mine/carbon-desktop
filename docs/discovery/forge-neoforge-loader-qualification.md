<!-- SPDX-License-Identifier: MPL-2.0 -->

# Forge and NeoForge loader qualification

This document defines the qualification contract for Forge and NeoForge loader families in Carbon Desktop. It describes boundaries and refusal behavior; it does not claim shipped support, gameplay qualification, or a release-ready loader path.

## Status

Forge and NeoForge support is **unshipped**. Carbon does not currently install, execute, or launch qualified Forge or NeoForge instances. Any loader-bearing imported pack remains outside the qualified launch path until the contract below is satisfied and native evidence is recorded.

CDESK-35 tracks the Forge and NeoForge implementation and qualification work for this contract; Fabric and Quilt loader qualification is tracked separately under CDESK-34. This document is the contract slice only; it does not authorize processor execution, provider downloads, or gameplay claims.

## Current refusal behavior

Carbon currently treats loader-bearing packs as unqualified:

- **Server join readiness** reports `UnqualifiedPack` when an imported pack has a loader or pending files. The message is: "Join server is unavailable. This local pack still needs supported client files or a qualified loader." See [`crates/profiles/src/server.rs`](../../crates/profiles/src/server.rs).
- **Vanilla preparation** refuses imported packs whose loader is present or whose pending file count is non-zero before vanilla preparation can complete. See [`crates/vanilla/src/lib.rs`](../../crates/vanilla/src/lib.rs).
- **Launch planning and input review** reject imported packs and unsupported/legacy launch shapes fail closed. The setup launch-input review reports that imported packs require their own launch preparation. See [`crates/setup/src/lib.rs`](../../crates/setup/src/lib.rs), [`crates/vanilla/src/game/launch.rs`](../../crates/vanilla/src/game/launch.rs), and [`crates/vanilla/src/game/view.rs`](../../crates/vanilla/src/game/view.rs).
- **Pack import** may record reviewed Forge/NeoForge dependency metadata as display/import metadata, but it does not make the pack launchable. Loader installation remains pending and unqualified.

These refusals are intentional fail-closed boundaries. They must remain in place for any pack or loader family that is not explicitly qualified.

## Untrusted input boundary

Forge and NeoForge installer metadata, installer archives, processor jars, processor inputs/outputs, library descriptors, profile fragments, and remote descriptors are untrusted input. Carbon must treat them as data until they pass explicit validation:

- Validate schema, size, path, digest, host allowlist, and duplicate/collision checks before use.
- Reject path traversal, zip-slip, unexpected URL hosts/schemes, ambiguous archive entries, unsupported processors, and unverifiable outputs.
- Do not construct shell command strings from metadata. Processor execution, when implemented, must use structured arguments and explicit environment/cwd/temp boundaries.
- Do not write outside instance-owned staging/content directories. Preserve personal saves, settings, backups, and other player data.
- Publish atomically or roll back on failure; never leave a partial active instance.

## Metadata and plan parsing vs processor isolation

Carbon separates loader metadata handling from code execution:

| Concern | Allowed before qualification | Execution boundary |
| --- | --- | --- |
| Metadata/profile parsing | Parse reviewed metadata as data with schema/size/digest/host checks. Build deterministic install/launch plans. | No execution of installer code, processors, scripts, or embedded hooks during parsing. |
| Artifact acquisition | Only through reviewed, allowlisted, digest-pinned sources with offline re-verification. | No floating latest resolver, no unreviewed mirror, no arbitrary URL from pack metadata. |
| Processor execution | Not allowed in the current unshipped state. | Gated on a qualified protected runner / isolated execution boundary before any Forge or NeoForge processor execution ships. Processors run only through that qualified boundary with declared inputs, outputs, hashes, and recovery state. |
| Launch | Not allowed for unqualified Forge/NeoForge packs. | Only after qualified install outputs, protected launch planning, account/entitlement gates, and native qualification evidence exist. |

A Forge-family processor must use the protected runner before its own instructions. PortableMC's direct processor execution path is a comparison-only observation and is not an acceptable Carbon execution model. See [Vanilla launch adapter comparison](launch-adapter.md) and [ADR 0003](../adr/0003-vanilla-launch-planning.md).

## Protected runner gate

Untrusted installer and processor execution is gated on the protected runner boundary. CDESK-35 qualification planning identifies this protected-runner gate, which must be satisfied before processor execution ships. Implementation must not conflate metadata parsing progress with processor execution readiness: processor execution remains blocked until the isolated runner boundary is qualified for this use, regardless of metadata parsing progress.

The protected runner gate requires, at minimum:

- Structured processor invocation with no shell-string command construction from metadata.
- Explicit instance-owned staging, cwd, temp, and output boundaries.
- Deterministic capture of logs and declared outputs.
- Hash verification of declared outputs before activation.
- Crash-safe recovery/rollback that preserves prior instance state and player data.
- No host-wide Java install mutation as a side effect of processor execution.
- Fail-closed behavior for unknown processor families, missing digests, ambiguous dependencies, unsupported processors, or unverifiable outputs.

## Qualification requirements

Before Carbon can claim Forge or NeoForge support, every applicable gate below must be satisfied:

- **Metadata/install planning:** Deterministic, offline-verifiable metadata parsing and install planning for representative pinned Forge and NeoForge versions.
- **Processor isolation:** Required processors execute only through the qualified protected runner, with verified outputs and recovery evidence.
- **Launch integration:** Qualified launch plans flow through the existing protected launch path without weakening vanilla/imported-pack refusals for unqualified cases.
- **Native evidence:** Representative real-pack gameplay and recovery evidence on native Windows and native Linux, with approved provider access/User-Agent and qualification records. Hosted or virtual runs do not replace native hardware qualification.
- **Release gates:** Any release claim follows [Release promotion gates](../release-gates.md). PR CI and merge into `main` are not release promotion.
- **Honest status:** User-visible surfaces must report unqualified/blocked states clearly until qualification is complete.

## Verification

This is a contract/documentation slice. The metadata half of gate 1 is now implemented in [`crates/setup/src/forge_family_plan.rs`](../../crates/setup/src/forge_family_plan.rs): `ForgeInstallProfile::parse` and `ForgeVersionDescriptor::parse` read pinned libraries, processors with outputs, and `data` entries against a caller-supplied host allowlist, `ForgeFileIdentity::verify` reads at most one byte past the pinned length, refusing an over-long stream as `LengthMismatch` before it hashes the rest, and compares SHA-1 and SHA-512 once the length matches, and `plan_install` turns a parsed profile plus already-verified artifact identities into an ordered, deterministic `InstallPlan` without fetching, writing, or executing anything. Refusals are typed `ForgePlanError` variants — for example `UnsupportedSchema`, `DuplicateCoordinate`, `UnsafePath`, `HostNotAllowed`, `UnsupportedField`, `MissingArtifact`, `ConflictingArtifact`, `SizeConflict`, `DigestConflict`, `ShortFile`, `LengthMismatch`, and `PartialRead` — so unhonoured metadata is named rather than defaulted. Forge and NeoForge launch is still refused on every user-visible path, and gates 2-6 (processor isolation, launch integration, native evidence, release gates, honest status) remain unimplemented.

Current code anchors for the refusal contract:

- `ServerJoinReadiness::UnqualifiedPack` in [`crates/profiles/src/server.rs`](../../crates/profiles/src/server.rs).
- Imported-pack launch input refusal in [`crates/setup/src/lib.rs`](../../crates/setup/src/lib.rs).
- Vanilla imported-pack refusal in [`crates/vanilla/src/lib.rs`](../../crates/vanilla/src/lib.rs).
- Launch/view imported-pack and fail-closed checks in [`crates/vanilla/src/game/launch.rs`](../../crates/vanilla/src/game/launch.rs) and [`crates/vanilla/src/game/view.rs`](../../crates/vanilla/src/game/view.rs).

Related discovery and decision records:

- [Launcher discovery and first-build handoff](README.md) — loader and Forge-family processor containment notes.
- [Vanilla launch adapter comparison](launch-adapter.md) — Forge installer/processor comparison is data-only; processor qualification remains open.
- [ADR 0003](../adr/0003-vanilla-launch-planning.md) — launch planning keeps processor execution outside the audited planning boundary.
- [Data retention contract](../retention.md) — lifecycle/removal constraints relevant to instance-owned data preservation.
