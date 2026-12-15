<!-- SPDX-License-Identifier: MPL-2.0 -->

# Fabric and Quilt loader qualification contracts

Status: **contract only, no qualification evidence claimed**. Reviewed against
`origin/main` `a0187f08f45a2173eb649ed628ec28f49d9e85ab` on 2 December 2026. This
is a documentation-only change. It defines the acceptance contracts that a later
implementation and native verification must satisfy; it does not install a loader,
fetch a live artifact, launch Java, or claim a playable modded instance.

## Scope and issue linkage

The live Jira records read for this contract are:

- [CDESK-36](https://carbonpanel.atlassian.net/browse/CDESK-36), "Manage installed
  mods and version pins" (status To Do, comments `13167`). It covers a versioned
  mod inventory and lock model, local/catalog inspection, reversible enable and
  disable, dependency-conflict reporting, and preservation of local additions
  across updates.
- [CDESK-37](https://carbonpanel.atlassian.net/browse/CDESK-37), "Manage resource
  packs, shaders, datapacks and configuration" (status To Do, comments `13168`).
  It covers a typed content-scope registry, local versus catalog provenance, and
  restart or world-reload signaling.

Loader installation and qualification ownership is mapped to **CDESK-34** for
Fabric and Quilt. **CDESK-35** remains the Forge and NeoForge loader ownership
lane. Mod and content management (**CDESK-36** and **CDESK-37**) are downstream
consumers gated by the loader contracts they depend on; this document does not
change Jira state or redefine either story's scope.

The two families covered here are separate contracts. A result from one never
qualifies the other, and no result here qualifies Forge, NeoForge, or legacy
loaders.

## Non-goals

- No Rust source, Cargo manifest, lockfile, schema, UI, or workflow change.
- No live provider request, loader download, installer execution, or game launch.
- No redistribution of loader, game, or mod binaries; no commercial game JAR,
  signed-in profile, credential, or private world in any fixture.
- No claim that Fabric or Quilt installation, launch, or gameplay is complete.
  Every live cell in the qualification matrix is **Pending (Not Run)**.
- No Forge-family processor path, no arbitrary JVM arguments, and no execution of
  untrusted instructions outside the protected runner boundary.

## Current baseline

| Area | Current contract | Anchor |
| --- | --- | --- |
| Trusted vanilla planning | `carbon_vanilla::launch::plan_launch` verifies metadata bytes against an audited SHA-256, borrows a prepared view and runtime lease, and returns a trusted argument vector plus a redactable `LaunchSummary`. | [launch-adapter.md](launch-adapter.md) sections "Trusted API and restrictions" and "Redacted sample plan" |
| Unresolved launch requirements | Native search needs an immutable host-verified generation; JNA/LWJGL/Netty extraction properties remain unresolved and a runner must refuse admission while any extraction requirement is open. | [launch-adapter.md](launch-adapter.md) "Trusted API and restrictions" |
| Loader as a pending requirement | `.mrpack` accepts at most one of `forge`, `neoforge`, `fabric-loader`, `quilt-loader`; import records it as a display string with pending files and performs no loader installation. | [roundtrip-mrpack.md](../roundtrip-mrpack.md), [pack-dependencies.md](../pack-dependencies.md) |
| Shared compatibility vocabulary | `carbon_compat`, merged in `88cc2bc` (CDESK-34/CDESK-38), provides pure exact game/loader identity and provider-claim versus Carbon-qualification types. It is an existing pure prerequisite only; it does not install loaders, fetch artifacts, plan launches, or qualify runtime behavior. | `crates/compat/src/lib.rs` at `88cc2bc` |
| Refusal before qualification | A profile whose imported pack has a loader or pending files is refused by vanilla preparation; review and server join apply the same refusal. | `crates/vanilla/src/lib.rs:152-164`, [launch-adapter.md](launch-adapter.md) "Review already installed inputs" |
| Diagnostics phase | Loader metadata and pending loader/file failures map to the `Loader` phase; raw game output is out of scope. | [support-diagnostics.md](../support-diagnostics.md) |
| Discovery starting point | Fabric metadata/profile spike and one 1.21.1 / Java 21 candidate; Quilt, Forge, NeoForge and legacy paths stay separately identified. S2 loader evidence requires exact loader build and file hashes plus a protected native run. | [discovery README](README.md) "Loaders" and "S2 · Loader and catalog adapters" |

## Qualification contract

### 1. Loader installation

An installation cell is qualified only when all of the following hold for the
selected family.

1. **Exact identity.** Record family (`fabric-loader` or `quilt-loader`), exact
   loader build, target Minecraft version, required Java major, target platform,
   source, SHA-256 and byte length. A floating "latest" reference is not a pin.
   A family change, loader rebuild with the same label, game-version change, or
   runtime major change is a new combination requiring its own review.
2. **Bounded fetch.** Metadata and artifacts come from an approved source over a
   reviewed endpoint policy with redirect, timeout, status, and size limits.
   Verify digest and length from the pin before writing anything to an instance.
   No arbitrary URL, unapproved mirror, or failed-verification fallback is
   accepted. Treat every downloaded archive, manifest, and embedded metadata
   entry as untrusted input.
3. **Staged write.** Validate archive entries with the existing path rules,
   reject traversal, device names, case aliases, symlinks, special files and
   over-limit declarations, then stage and publish atomically into the
   instance-owned game content paths. Never overwrite unrelated files, never
   touch private saves, settings, backups, or launcher metadata, and leave a
   complete previous or complete new state on interruption.
4. **No execution.** The install path parses data only. No installer, processor,
   helper, or jar is opened as code; any future execution path must go through
   the protected runner with its own containment evidence.
5. **Truthful state.** Until the full chain below is qualified, ordinary user
   launch keeps the pending loader/files state and the existing preparation
   refusal. An installed file is not a playable loader. A separately approved
   protected qualification path may admit a disposable instance for first native
   gameplay evidence only, after all reviewed pre-spawn checks pass and only
   while using all reviewed protected launch and authorization controls. That
   path requires explicit owner approval, is not a bulk unlock, and does not
   make ordinary preparation or launch qualified.

### 2. Metadata resolution

The resolver is pure and offline over verified inputs. It produces a reviewable
loader plan, not authority to write or run.

- Inputs: the pinned loader profile document, the verified vanilla manifest for
  the exact game version, the loader library list, declared main class, argument
  templates, and any `inheritsFrom` chain. Bound chain depth and input size;
  reject an unresolved or cyclic parent.
- Fail closed on unknown or conflicting profile fields, unsupported features,
  unknown selected placeholders, processor commands, unreviewed JVM flags, and
  any field whose meaning has not been reviewed for the selected combination.
- Publish a provenance record with source, exact version, digest, byte count and
  observation time, following the body/sidecar discipline used by the vanilla
  catalog. A corrupt or relabelled record is ignored; it never authorizes a
  write or reduces a pending-file count.
- The normalized result carries the ordered classpath entries, main class,
  explicit JVM flags, game arguments, enabled features and unresolved native
  extraction requirements. Identity placeholders stay unresolved and tokens
  stay with the account service.
- Resolved metadata for one family is never reused to satisfy the other family,
  even where version numbers or library names coincide.

### Offline loader-profile witness (Q08/Q09)

`crates/setup/src/loader_profile.rs` adds the metadata-resolution half of Q08/Q09
without a network call or filesystem write. It consumes only a
`VerifiedLoaderMetadata` (the pin fixes the exact game version and loader
family/build; the bytes already matched the pinned length, SHA-1 and SHA-512)
and normalizes one document into a bounded `LoaderProfilePlan`.

- The document is read through the existing strict JSON reader in
  `forge_family_plan`, promoted to `pub(crate)` visibility only: no parser,
  depth or duplicate-key behavior changed.
- Bounds are reviewed policy ceilings, not measurements of live documents: a
  256 KiB document, 512 libraries, a 256-byte main class and 512-byte Maven
  names, with each library origin one exact HTTPS `FileOrigin`.
- Only `id`, `inheritsFrom`, `mainClass`, `arguments.game`/`arguments.jvm`,
  `libraries` (`name`, `url`, `sha1`, `size`) and the inert `releaseTime`,
  `time` and `type` fields are accepted. Processors, `data`, `installer` and
  any unreviewed field are refused.
- Argument text is never retained. The plan keeps counts and recognized
  placeholder names only; no value is resolved and no account token is stored.
- The plan is not a qualification: it converts to no `LoaderTarget`,
  `LoaderQualification` or `CarbonQualification`, exposes no launch-admission
  path and grants no write, install or launch authority. Doctests witness those
  absences as compile failures.

Synthetic fixtures under `crates/setup/fixtures/loader_profile/` cover two
accepted profiles (Fabric, Quilt) and sixteen rejection cases, all with
`example.invalid` origins. They are synthetic; they are not provider documents
and do not advance Q01/Q02.

### 3. Launch-adapter integration

The loader plan feeds the audited vanilla planner rather than replacing it.

- `plan_launch` receives trusted profile settings, a `PreparedInstanceView`, a
  `RuntimeLease` for the same app root, a requested mode and an account
  reference. It re-verifies the exact metadata bytes against the audited
  SHA-256 before producing arguments. A provider revision with the same version,
  Java major and entry point still requires review.
- Classpath order follows the verified install plan and appends the verified
  client JAR. Loader libraries are included in that verified order. The
  launcher does not probe jars, execute classpath entries, or invent files.
- Manifest rules are evaluated in order with the last matching action; Carbon
  supplies bounded memory and omits the provider's optional default user JVM
  preferences. The only entry point is the reviewed main class. Paths, including
  directories with spaces, are single argv elements.
- The activation digest binds exact metadata and the verified file map to the
  instance and platform. The next runner must take exclusive ownership of the
  instance, rebuild the account reference, recheck the digest and selected
  generation, and rehash both leased inputs at the final spawn gate.
- Java major and architecture must match the selected game and loader build.
  A wrong major, wrong architecture, stale account revision, stale activation,
  or changed profile fails before a command is assembled.
- Native search and extraction requirements stay unresolved until the host can
  qualify preparation and promotion of the native libraries. Admission is
  refused while any extraction requirement remains open. No online session,
  entitlement, or game execution is implied by a successful plan.
- Only a redacted `LaunchSummary` reaches the UI. Raw commands, paths, tokens,
  and game-process output are not diagnostics content; loader-specific failures
  map to the `Loader` phase.

### 4. Crash and version-mismatch acceptance criteria

| Class | Trigger | Required outcome |
| --- | --- | --- |
| Loader/game mismatch | Loader build not declared compatible with the pinned game version. | Fail before argument assembly with a typed reason; no install published and no launch attempt claimed. |
| Family mismatch | Pack or mod declares `fabric-loader` against a Quilt instance, or the reverse; both family keys present. | Refuse with the competing identities named. Never downgrade to vanilla or silently swap families. |
| Java mismatch | Runtime major or architecture does not satisfy the loader and game combination. | Fail closed at runtime validation; report the required major/architecture without raw paths. |
| Mod metadata mismatch | Mod `fabric.mod.json` / `quilt.mod.json` declares an incompatible game range or loader dependency. | Structured conflict report before any mutation; pinned entries keep their exact identity. |
| Stale binding | Receipt, pin, profile, or activation changed after review. | Recheck rejects the plan; no repair, no download, no fallback to an older accepted state without explicit review. |
| Unresolved native extraction | JNA/LWJGL/Netty extraction or native search requirements still open. | Runner refuses admission; the UI states the requirement rather than a generic crash. |
| Loader failure after spawn | Game exits or crashes once a qualified loader plan was admitted. | Record the last observed phase and redacted exit status only. This is a separate failure investigation; it does not by itself prove loader qualification or gameplay. |
| Crash during staging | Interruption, verification failure, or process exit while publishing loader files. | Preserve the complete previous or complete new state, retain receipts and backups, and allow deterministic retry. |

A gameplay cell is accepted only after a native run on a named build and host
reaches the world with the relevant mod or content active, with exact game,
loader, Java, and artifact pins recorded. Automated tests and WSL filesystem
checks are reported separately and never substituted for native gameplay.

## Qualification matrix

Every cell below is **Pending (Not Run)**. No fetch, install, launch, gameplay,
or crash result has been observed for this contract.

| ID | Cell | Required evidence to advance | Status |
| --- | --- | --- | --- |
| Q01 | Live Fabric metadata/profile fetch | Approved endpoint, exact pins, digest/length verification, redacted request log | Pending (Not Run) |
| Q02 | Live Quilt metadata/profile fetch | Approved endpoint, exact pins, digest/length verification, redacted request log | Pending (Not Run) |
| Q03 | Live Fabric loader artifact fetch and verification | SHA-256, byte count, source and provenance record | Pending (Not Run) |
| Q04 | Live Quilt loader artifact fetch and verification | SHA-256, byte count, source and provenance record | Pending (Not Run) |
| Q05 | Live Fabric install into a disposable instance | Staged write, path validation, atomic publish, private-data canaries intact | Pending (Not Run) |
| Q06 | Live Quilt install into a disposable instance | Staged write, path validation, atomic publish, private-data canaries intact | Pending (Not Run) |
| Q07 | Provider failure states (429/410, timeout, redirect, tampered metadata) | Typed reasons, no partial publish, deterministic retry | Pending (Not Run) |
| Q08 | Offline synthetic metadata-resolution fixtures, Fabric | Bound inputs, fail-closed cases, normalized plan identity | Pending (Not Run) |
| Q09 | Offline synthetic metadata-resolution fixtures, Quilt | Bound inputs, fail-closed cases, normalized plan identity | Pending (Not Run) |
| Q10 | Launch-adapter plan with a verified Fabric loader profile | Audited SHA-256, classpath order, Java major, unresolved extraction reported | Pending (Not Run) |
| Q11 | Launch-adapter plan with a verified Quilt loader profile | Audited SHA-256, classpath order, Java major, unresolved extraction reported | Pending (Not Run) |
| Q12 | Protected launch admission with real runtime and private state lease | Ownership, account recheck, rehash, final spawn gate | Pending (Not Run) |
| Q13 | Version-mismatch and crash fixtures | Structured typed reasons, no mutation, known state after failure | Pending (Not Run) |
| Q14 | Native Windows gameplay, Fabric | Named build, exact pins, world entry, relevant mod active, redacted evidence | Pending (Not Run) |
| Q15 | Native Windows gameplay, Quilt | Named build, exact pins, world entry, relevant mod active, redacted evidence | Pending (Not Run) |
| Q16 | Native Linux gameplay, Fabric | Named build, exact pins, world entry, relevant mod active, redacted evidence | Pending (Not Run) |
| Q17 | Native Linux gameplay, Quilt | Named build, exact pins, world entry, relevant mod active, redacted evidence | Pending (Not Run) |
| Q18 | WSL/filesystem comparison only | Filesystem observations reported separately from native gameplay | Pending (Not Run) |
| Q19 | Mod-inventory gate (CDESK-36 consumer) | Mod operations recheck the qualified loader identity before apply | Pending (Not Run) |
| Q20 | Content-scope gate (CDESK-37 consumer) | Scope and restart/world-reload signaling verified on a qualified loader instance | Pending (Not Run) |

**Q08/Q09 offline witness:** the synthetic `loader_profile` fixtures and tests
exercise pinned-input acceptance, fail-closed rejection and normalized plan
identity offline. They do not fetch provider metadata, verify a live artifact,
install anything or launch a game, so Q08/Q09 remain Pending (Not Run) until the
live and native cells are recorded.

## Evidence discipline

To advance any cell, record the fixture revision, build commit and dirty state,
command or manual observer steps, expected and observed outcomes, OS and build,
filesystem, GPU/driver, exact game, Java, loader and provider IDs, artifact
digests, and logs or captures, and state whether the fixture was controlled or
live. Keep credentials, private worlds, saves, and personal libraries outside
evidence. Include host-side witness hashes for native cases and preserve only
redacted diagnostics. Report automated tests, WSL checks, and native gameplay as
distinct support levels. Owner acceptance is required for adoption; this
document supplies none.

## Reproduction plan (not executed)

Reuse the offline corpus and trace procedure in [launch-adapter.md](launch-adapter.md)
with synthetic manifests and inert files under an ignored folder. No live provider
traffic, no commercial game JAR, no signed-in profile, and no real loader or game
process is part of this docs-only slice. Nothing in this section was run while
preparing this document.

## Verification of this change

- Updates this contract document only. No Rust file, lockfile, `home.rs`, or
  other document is modified.
- No Cargo command was executed; no code path changed, so no Desktop CI Gate,
  loader fetch, install, launch, or gameplay result is claimed here.
- `git status --short` and `git diff --check` were run before commit; only
  `docs/discovery/fabric-quilt-loader-qualification.md` is in scope for this
  narrow documentation fix.

## References

- [Vanilla launch adapter comparison](launch-adapter.md)
- [Launcher discovery and first-build handoff](README.md)
- [Pack dependencies and catalog updates](../pack-dependencies.md)
- [Support diagnostics and redacted export contract](../support-diagnostics.md)
- [Mrpack round-trip contract](../roundtrip-mrpack.md)
- [Desktop boundaries ADR](../adr/0001-desktop-boundaries.md)
