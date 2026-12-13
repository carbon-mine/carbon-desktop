<!-- SPDX-License-Identifier: MPL-2.0 -->

# Java runtime discovery and artifact pin matrix

This is a desk record for [CDESK-17](https://carbonpanel.atlassian.net/browse/CDESK-17) and [CDESK-30](https://carbonpanel.atlassian.net/browse/CDESK-30), read live from the Desktop Jira project on 2 December 2026. It defines the discovery boundary for the managed JDK, the passive inspection of a user-selected Java home, and the Minecraft-version-to-Java-major matrix that the effective-settings check observes. It changes no code: the pin values below are transcribed from the checked-in sources named in each section, and every live or native claim is recorded separately from the offline checks.

The two stories meet at the same seam but remain independent:

- CDESK-30 validates the *effective* settings of a saved instance — Java source, resolved major and architecture, required major, memory and window — with read-only observation. It never executes Java and never prepares a runtime.
- CDESK-17 keeps offline play blocked until a provider-authorized entitlement decision, a verified installed world, a native spawn and an OS-level egress denial are qualified. A verified Java home is necessary for that path but does not grant entitlement or constitute a launch qualification. Offline and online evidence are never merged.

## Trust boundary

| Concern | Owner | Boundary |
| --- | --- | --- |
| Managed JDK selection, download, verification, staged install, cache verification, leases | `carbon-runtime` ([`crates/runtime/src/artifact.rs`](../../crates/runtime/src/artifact.rs), [`lib.rs`](../../crates/runtime/src/lib.rs)) | Pins only; HTTPS to approved hosts; no pack-supplied path, URL, checksum or argument; never starts a JVM. `RuntimeStatus::Ready` carries a Rust-only `java_home` that is not serialized to the webview. |
| System Java and selected-folder inspection | `carbon-setup` ([`crates/setup/src/java.rs`](../../crates/setup/src/java.rs)) | Reads `release` metadata and ordinary-file layout only; no subprocess, no mutation of `JAVA_HOME`, `PATH` or system installs. Reasons are static strings with no local path. |
| Effective-settings validation | `carbon-setup::validate` ([`crates/setup/src/validate.rs`](../../crates/setup/src/validate.rs)) | Pure static checks plus the already-observed Java state. For an existing managed generation it calls `installed`, which takes a shared per-major runtime lock and may return `Busy`; an unobservable store fails closed as `CannotValidate`. It performs no write, download or silent fallback to Managed. For managed Java, `Ready` is a presence/length check only (pinned archive length plus three files), not an archive digest or installed-tree hash. Fail closed as `CannotValidate` when state is unobservable. |
| Entitlement, offline eligibility and session authority | Trusted account service (CDESK-17) | Bound to the selected Java profile UUID, evidence revision, activated generation and expiry; rechecked at the final spawn gate. Runtime discovery contributes no authorization. |

The full runtime contract — provider licensing, approved-source policy, storage roots, locking, publish and cancellation semantics — is recorded in [docs/runtime.md](../runtime.md). This document restates only the discovery and pin facts needed by the two stories.

## Managed JDK artifact pin matrix

`artifact()` resolves a major through `artifact_for(major, std::env::consts::ARCH, std::env::consts::OS)`. A pin exists only when the architecture is exactly `x86_64` and the OS is `windows` or `linux`; every other architecture, OS or major returns `None`, which callers see as `RuntimeStatus::Unsupported` with no storage created. There is no floating latest-release resolver.

| Java major | Pinned Temurin release | Windows x64 `.zip` bytes / SHA-256 | Linux x64 `.tar.gz` bytes / SHA-256 |
| --- | --- | --- | --- |
| 17 | `17.0.21.1+2` | 191,150,540 · `eafba0944f777abdc74d5aad16049c9b5a1275b6ce99e2939ba9f7f3e6f08c87` | 193,630,735 · `0b0ac5eab6db6abaec68c9913bcddb31321e5da411c45073d520d9c125e6f7b4` |
| 21 | `21.0.13.1+2` | 205,447,663 · `bbebea1469996b276683c9299c227b294f85c847039c82633218186a4ad4fbf2` | 207,869,899 · `bb8a93f9ae6e7a693b2b721e85dbeff26ae1a77447985a8d7afcdd9c7cf6222e` |
| 25 | `25.0.5.1+2` | 141,295,462 · `849d380ab0a64d9098e7d3a2de28beb73841c3b255c8284f019ccd8748c5eb5b` | 141,362,230 · `760f91b22c3efc9bd1b64ff950598231be82928cc807e30691a0e7a2995a62c0` |

Source: the six entries in [`crates/runtime/src/artifact.rs`](../../crates/runtime/src/artifact.rs); releases are the Adoptium Temurin pages linked from [docs/runtime.md](../runtime.md). Each record binds the exact release URL, archive format, byte length and SHA-256. URLs follow `https://github.com/adoptium/temurin<major>-binaries/releases/download/jdk-<release with + as %2B>/OpenJDK<major>U-jdk_x64_<os>_hotspot_<release with + as _>.<zip|tar.gz>`. The published generation name is `java-<major>-<sha256>`, so a pin change produces a new generation rather than mutating an existing one.

Updating a pin requires matching archives for **every** supported OS, byte-count and SHA-256 comparison against provider metadata, notice review and a repeat of the supported install and cache-verification paths. Arm64, macOS and all other combinations stay `Unsupported` until supplier artifacts, notices, archive-layout checks, storage semantics and native download/integrity qualification exist; CI target coverage alone is not support evidence.

### Verification and safe extraction

The archive is untrusted until every check passes:

1. **Pin before trust.** Byte length and SHA-256 are checked before archive parsing or publication; length, digest and same-length bit-flip mismatches are integrity failures.
2. **Bounded reads.** Empty archives, archives over the 256 MiB cap and responses whose byte count differs from the pin are rejected; read loops reject overlong streams.
3. **Approved source.** HTTPS only, approved GitHub release hosts, non-default ports/userinfo and unapproved redirects refused, no inherited proxy, bounded request timeouts, and an optional `Content-Length` that, when present, must match the pin; responses without the header are still subject to the mandatory actual byte-count and SHA-256 checks.
4. **Layout allowlist.** Only the expected `jdk-<release>` root is accepted. Traversal, unsafe components and Windows device names, unsupported characters, case collisions, duplicate or overlapping ZIP entries, encrypted entries, special files, hardlinks and unexpected links are rejected. Legal notices that Temurin ships as `legal/java.sql`-style links are materialized as private files, not links.
5. **Materialization limits.** At most 4,096 nodes and 768 MiB of expanded data; overlong paths refused.
6. **Required contents.** Platform `java`/`javac`, `release`, `lib/modules`, `legal/java.base/LICENSE` and `legal/java.base/ASSEMBLY_EXCEPTION`.
7. **Staged publish.** A same-volume private `.stage-java-<major>-*` is verified first; the previous generation is retired only at the atomic publish, with rollback, cooperative cancellation and scoped stale-stage cleanup. Cache reuse rehashes `source.archive` and compares the entire installed tree; a failure is a repair state, not a cache hit.

## System Java capability probing

`inspect_home_checked` establishes *declared capability*, not a live JVM probe:

- The home must be an absolute path, an ordinary directory (no symlink or Windows reparse point) with an ordinary `bin` and platform `java` executable. `release` is opened with no-follow flags, must be ordinary, at most 64 KiB, and its parsed `JAVA_VERSION` is bounded to 64 safe characters. The legacy `1.x` prefix is accepted; `OS_ARCH` is bounded and mapped (`amd64`/`x86_64`, `aarch64`/`arm64`, plus exact native match) and `OS_NAME` must match the running OS.
- `state` is `compatible` only when the declared major equals the required major **and** the declared OS and architecture match; otherwise `incompatible`. Anything unreadable or unsafe becomes `missing` with a specific static reason. No Java binary is ever executed.
- Selection precedence in `inspect`: explicit selected folder, then the managed Carbon Temurin home when supplied, then `JAVA_HOME`, then absolute `PATH` entries (capped and deduplicated). Candidates are tried in that order, but a compatible system candidate takes precedence over an earlier incompatible one: `inspect` returns the first compatible report immediately and retains the first (earliest) report only as a fallback when no compatible candidate exists. A `Managed` choice with no prepared home reports Managed specifically rather than silently falling back to system Java.

CDESK-30 projects these observations into `JavaEffective` (`requiredMajor`, `source`, `state`, `version`, `major`, `architecture`, `managedState`) and a combined `EffectiveSettings`. The result is one of `Valid`, `Invalid`, `Blocked` (imported pack or server-bound instance) or `CannotValidate`. A wrong major or a wrong architecture is an `Error` with the effective and selected values; unreadable state, an unobservable managed store or a linked/reparse home is `Unavailable`, never `Valid`. Messages omit absolute paths, account identifiers and tokens. Validation never writes profiles, Java choices, receipts, leases or runtime directories, and imported-pack and server-bound profiles carry no launch claim.

## Minecraft version-to-Java major compatibility matrix

Carbon reads the requirement from the **verified Mojang version document** (`javaVersion.majorVersion`) rather than from a floating resolver or a hard-coded launcher guess. The table below records the majors associated with the versions present in this checkout and the discovery sources; a future version change (CDESK-25 widening) is a data update to this matrix, not a new code path.

| Minecraft version | Type | Java major | Evidence in this checkout |
| --- | --- | --- | --- |
| `26.3` | release | 25 | [Discovery manifest note](README.md#initial-game-dependency-and-provider-matrix); pinned [vanilla corpus](../../fixtures/launch-corpus/vanilla.json) (`javaMajor: 25`). |
| `24w14a` | snapshot | 21 | Pinned [vanilla corpus](../../fixtures/launch-corpus/vanilla.json) (`javaMajor: 21`). |
| `1.21.1` | release | 21 | [Discovery manifest note](README.md#initial-game-dependency-and-provider-matrix); pinned [vanilla corpus](../../fixtures/launch-corpus/vanilla.json) (`javaMajor: 21`, SHA-256 `c777c905…`, asset index `17`). |
| `1.20.4` | release | 17 | [Discovery manifest note](README.md#initial-game-dependency-and-provider-matrix); pinned [vanilla corpus](../../fixtures/launch-corpus/vanilla.json) (`javaMajor: 17`, canonical SHA-256 `dcc77d74…` with the still-accepted legacy revision `f341db0c…`, asset index `12`). |
| `26.4-pre-1` | prerelease | 25 | [Discovery manifest note](README.md#initial-game-dependency-and-provider-matrix); not a selectable profile in this checkout. |
| `1.20.1` | release | 17 | [Discovery manifest note](README.md#initial-game-dependency-and-provider-matrix); pinned [vanilla corpus](../../fixtures/launch-corpus/vanilla.json) (`javaMajor: 17`, SHA-256 `38b9d056…`, asset index `5`). |

An instance whose metadata declares no supported major (`0`) is `CannotValidate` in CDESK-30 and fails before a launch plan in the vanilla planner. Managed Java is published only for majors 17, 21 and 25 on Windows x64 and Linux x64; a version requiring any other major leaves Managed `Unsupported` and requires a user-selected, matching, ordinary Java home. Selecting a Java 17 home for a Java 21 instance is reported as an invalid override naming both majors, never silently accepted.

## Evidence boundary

No Cargo command was run for this docs-only PR. The statuses below distinguish code-level checks from qualification that has **not** been performed here; a prior note in another document is not a fresh result on this branch.

| Check | Class | Status for this PR | What it does and does not prove |
| --- | --- | --- | --- |
| Pin-table shape, host/explicit arch-OS lookup, unsupported refusal, digest and length rejection, generation naming (`pinned_artifacts_cover_only_x86_64_windows_and_linux`, `unsupported_*`, `pin_verification_rejects_length_digest_and_cancellation`, `generation_names_are_pinned_per_major_and_digest`) | Offline unit / synthetic | Implemented in `crates/runtime/src/tests.rs`; **not re-run here** | Proves table shape and fail-closed logic with synthetic bytes and a tempdir root. Does not fetch or verify supplier bytes. |
| Bounded reads, archive layout, legal-link rewrite, special-file and hardlink refusal, staging rollback, cancellation, shared leases (`archive_*`, `rejects_extra_links_and_unsafe_zip_paths_without_publication`, `linux_legal_link_is_recreated_as_a_private_file`, `failed_staging_keeps_the_previous_generation_and_publishes_nothing_partial`, `launch_lease_verifies_managed_java_without_writing_and_holds_the_lock`) | Offline unit / tempdir with synthetic ZIP and tar.gz | Implemented; **not re-run here** | Proves extraction, publish and cache behavior for inert fixtures. Does not qualify a real Temurin archive or an OS filesystem. |
| Passive Java check and effective-settings validation (`passive_check_requires_matching_declared_os_major_and_architecture`, setup `validate.rs` tests) | Offline unit / tempdir with an inert `release` file | Implemented; **not re-run here** | Proves metadata-only inspection, redaction and fail-closed reporting. No JVM is launched, so capability is not execution. |
| `cargo test --locked -p carbon-runtime live_native_temurin_preparation -- --ignored --nocapture` | Live JDK download | **Pending (Not Run)** | Would download the three pinned runtimes to a disposable per-user directory and re-verify executables, metadata and cache hits. It does not start Java and was not executed for this PR. |
| Native Windows x64 and native Linux x64 launch and installed-world reopen | Native OS qualification | **Pending (Not Run)** | Requires the real game window, input, sound, save reopen and boundary observations on each OS. WSL results are filesystem evidence only, not native Linux desktop or Java launch evidence. |
| macOS and Arm64 managed runtime support | Native OS qualification | **Pending (Not Run)** / `Unsupported` | Needs pins, notices, layout, storage, download/integrity and product-gate evidence before the table can be extended. |
| CDESK-17 offline play with an entitled identity, verified world and OS egress denial | Live entitlement + native integration | **Pending (Not Run)** | Provider-authorized evidence, a production issuer and a verified spawn/egress witness are outstanding; no offline or online launch claim is made here. |
| CDESK-30 Settings UI slice and real-runtime native validation | UI / native follow-up | **Pending (Not Run)** | Backend validation is recorded as merged in Jira; the UI slice and native checks remain queued. |

Repeat the offline checks from the checkout with `cargo test --locked -p carbon-runtime` and `cargo test --locked -p carbon-setup`; record the build, host and outcome before advancing any status. Record fixture/live and WSL/native results separately, and keep credentials, player data and downloaded runtime bytes outside Git.

## Sources

- Jira: [CDESK-17](https://carbonpanel.atlassian.net/browse/CDESK-17) (offline eligibility, plan and acceptance), [CDESK-30](https://carbonpanel.atlassian.net/browse/CDESK-30) (validation plan and merged backend slices).
- Code: [`crates/runtime/src/artifact.rs`](../../crates/runtime/src/artifact.rs), [`crates/runtime/src/tests.rs`](../../crates/runtime/src/tests.rs), [`crates/setup/src/java.rs`](../../crates/setup/src/java.rs), [`crates/setup/src/validate.rs`](../../crates/setup/src/validate.rs), [`crates/vanilla/src/lib.rs`](../../crates/vanilla/src/lib.rs).
- Docs: [runtime contract](../runtime.md), [launcher discovery and matrix](README.md), [launch adapter](launch-adapter.md), [profile validation](../../docs/profiles.md).
- Provider: [Temurin releases](https://adoptium.net/temurin/releases/), [Adoptium API schema](https://api.adoptium.net/q/swagger-ui/), [Mojang version manifest](https://piston-meta.mojang.com/mc/game/version_manifest_v2.json).
