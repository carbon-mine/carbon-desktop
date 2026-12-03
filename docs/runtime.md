<!-- SPDX-License-Identifier: MPL-2.0 -->

# Managed JDK and runtime contract

Carbon prepares an application-owned Eclipse Temurin HotSpot JDK on demand. The runtime crate verifies pinned archives, stages files inside an app-owned root, and exposes trusted Java-home paths only to Rust callers. It never launches Java, accepts pack-supplied paths or URLs, or mutates system Java installations.

## Scope

This contract covers the managed JDK preparation path in [`crates/runtime`](../crates/runtime/src/lib.rs) and the passive Java inspection boundary in [`crates/setup/src/java.rs`](../crates/setup/src/java.rs).

- `carbon-runtime` owns pinned artifact selection, download, archive verification, staged installation, cache verification, and shared leases.
- `carbon-setup` owns passive Java metadata inspection for selected folders, managed homes, `JAVA_HOME`, and `PATH`. It reads release metadata only and never executes a JVM.
- Higher layers decide when to prepare or inspect a runtime. The webview and pack data do not supply installer paths, URLs, checksums, executables, or arguments.

## Supported platforms

The current pin table covers Java 17, 21, and 25 for Windows x86-64 and GNU/Linux x86-64 only.

| Java | Pinned Temurin release | Windows x64 ZIP | Linux x64 tar.gz |
| --- | --- | ---: | ---: |
| 17 | [17.0.21.1+2](https://github.com/adoptium/temurin17-binaries/releases/tag/jdk-17.0.21.1%2B2) | 191,150,540 bytes | 193,630,735 bytes |
| 21 | [21.0.13.1+2](https://github.com/adoptium/temurin21-binaries/releases/tag/jdk-21.0.13.1%2B2) | 205,447,663 bytes | 207,869,899 bytes |
| 25 | [25.0.5.1+2](https://github.com/adoptium/temurin25-binaries/releases/tag/jdk-25.0.5.1%2B2) | 141,295,462 bytes | 141,362,230 bytes |

The [pin table](../crates/runtime/src/artifact.rs) records the exact release URL, archive format, byte length, and SHA-256 for each supported major and OS. `artifact()` returns `None` when the target architecture is not `x86_64`, and also returns `None` for unsupported major/OS combinations. `RuntimeStatus::Unsupported` is the caller-visible result for unsupported requests.

Carbon has no floating latest-release resolver. Updating a pin requires matching JDK archives and checksums for every supported OS, byte-count and SHA-256 comparison against provider metadata, archive layout and notice review, and rerunning the supported installation and cache verification paths.

## Provider and license

The JDK comes directly from Eclipse Adoptium Temurin release repositories. Eclipse identifies OpenJDK source licensing as GPLv2 with the Classpath and Assembly Exceptions and provides component-specific notices with each binary. Carbon preserves the package notice tree, including expected linked legal notices, when installing the selected archive. The app distributes pin metadata and installer logic; the user retrieves runtime bytes from the approved release host.

- [Eclipse Temurin project license listing](https://projects.eclipse.org/projects/adoptium.temurin)
- [Adoptium licensing notes](https://adoptium.net/about/)
- [Adoptium API schema](https://api.adoptium.net/q/swagger-ui/)

## Pinned archive verification

Preparation and cache verification treat the pinned archive as untrusted input until every check passes.

- **Pin match before trust.** Downloaded bytes must match the pinned archive byte length and SHA-256 before archive parsing or publication. `verify_pin` rejects length mismatches and SHA-256 mismatches as integrity failures.
- **Bounded reads.** Archive reads reject empty archives, archives larger than the 256 MiB cap, and responses whose byte count differs from the pin. Read loops also reject overlong streams.
- **Archive layout validation.** Extraction/verification accepts only the expected archive root `jdk-<release>`. It rejects traversal, unsafe path components, Windows device names, unsupported characters, case collisions, duplicate/overlapping ZIP entries, encrypted ZIP entries, unsupported entry types, hardlinks, special files, and unexpected links.
- **Materialization limits.** The archive checker allows at most 4,096 materialized nodes and 768 MiB of expanded file data. Paths longer than the internal limit are rejected.
- **Required JDK contents.** A verified runtime must contain the platform Java executable, platform javac executable, `release`, `lib/modules`, `legal/java.base/LICENSE`, and `legal/java.base/ASSEMBLY_EXCEPTION`.
- **Complete cache verification.** `inspect` and lease verification rehash the retained `source.archive` and compare the entire installed runtime tree against the archive record, including file contents, exact names, file/link types, extra or missing nodes, and Unix execute mode. A failed check returns repair state; a complete cache hit requires no network.

## Download source allowlist

Downloads are constrained to the approved Temurin release delivery path.

- **HTTPS only.** The HTTP client is built with `https_only(true)` and platform TLS.
- **Approved hosts only.** `approved_url` accepts only `https://github.com`, `https://release-assets.githubusercontent.com`, and `https://objects.githubusercontent.com`.
- **No nonstandard endpoint features.** URLs with a non-default port, username, or password are rejected.
- **Redirect policy.** Redirects are followed only when the redirect target is approved and the chain has at most four previous responses. Any other redirect is stopped and treated as a rejected source.
- **No inherited proxy.** The client disables inherited proxy configuration with `no_proxy()`.
- **Timeouts and identity.** Connection timeout is 15 seconds, request timeout is five minutes, and the user agent is `Carbon-Desktop-runtime-preparation`.
- **Response checks.** The final response URL must be approved, the HTTP status must be successful, and any `Content-Length` header must match the pinned archive size.

## Staged install and atomic publish

Managed runtime installation is staged in the app-owned root and published only after verification.

- **Private root checks.** Storage roots must be absolute, free of `..` traversal, on supported Windows disk prefixes, and free of symlinks/reparse points along existing ancestors. Unix roots are created with mode `0700`.
- **Per-major lock.** Preparation takes an exclusive per-major lock; inspection and lease acquisition take shared locks. A busy lock returns `RuntimeError::Busy`.
- **Same-volume staging.** Preparation creates a private `.stage-java-<major>-*` directory in the same root, writes `candidate/home`, saves `source.archive`, extracts and verifies the staged tree, then syncs staged files and directories.
- **Atomic generation publish.** The published generation name is `java-<major>-<sha256>`. If a previous generation exists, it is renamed to `retired` inside the stage before the verified candidate is renamed into place. The root directory is synced after publish.
- **Failure safety.** A failed or cancelled repair leaves the previous install untouched until activation. If publish fails and rollback cannot restore the old generation, the stage is preserved for diagnosis. Interrupted stale stage directories with the expected name shape are eligible for scoped cleanup on retry.
- **Cooperative cancellation.** `prepare_with` reports downloaded/total bytes and checks cancellation between chunks, throughout verification and extraction, and immediately before publication. An in-flight transport read may complete only when its timeout returns.

## Separation from user-selected Java

Managed runtime preparation is separate from user-selected Java inspection.

- **Managed path is app-owned.** `RuntimeStatus::Ready` carries a Rust-only `java_home` path (`#[serde(skip)]`). Trusted callers acquire or verify it through runtime APIs; the webview does not receive an installer-controlled Java path.
- **Passive inspection only.** `carbon-setup::java::inspect_home` reads `release` metadata and checks the Java executable, declared version, declared OS, and declared architecture. It never executes Java.
- **Selection precedence.** Setup inspection checks, in order: an explicit selected Java directory, a managed Carbon Temurin home when supplied, `JAVA_HOME`, then absolute entries on `PATH`. Selected-folder and managed choices report their specific source when missing or incompatible.
- **No ambient mutation.** Preparing a managed runtime does not change `JAVA_HOME`, `PATH`, system Java installs, or profile Java selection. Existing Java folders remain untouched.

## Arm64 and macOS qualification gates

Arm64 and macOS are not enabled by the current managed runtime contract. The artifact table intentionally returns `Unsupported` outside Windows x64 and Linux x64.

Before enabling a new architecture or OS, Carbon needs all of the following:

- **Pinned supplier artifacts.** Add exact Temurin release URLs, byte lengths, and SHA-256 values for the target major/OS/architecture combination.
- **License and notice review.** Review the published archive's OpenJDK/Temurin license and notice layout, including any legal-link behavior that differs from current Linux pins.
- **Archive layout validation.** Confirm the archive root, executable paths, required notice files, symlink/hardlink behavior, and case/path semantics against the runtime checker.
- **Storage and filesystem qualification.** Verify private-root checks, lock behavior, atomic rename/sync semantics, and path safety on the target OS/filesystem.
- **Download and integrity qualification.** Verify approved-source download, SHA-256 pinning, cache verification, repair, cancellation, and stale-stage cleanup on native hardware or an equivalent trusted environment.
- **Product gate.** Keep the target `Unsupported` until the pin table, tests, and release verification cover it. CI target coverage alone is not sufficient to claim managed runtime support.

## Verification

Run the runtime crate tests from the Desktop checkout:

```sh
cargo test --locked -p carbon-runtime
```

For live native Temurin preparation against the approved release hosts:

```sh
cargo test --locked -p carbon-runtime live_native_temurin_preparation -- --ignored --nocapture
```

The default runtime tests cover offline reuse, mutation and extra-file detection, repair, integrity failure, cancellation, conflicting installers, interrupted-stage cleanup, strict notice copying, and unsafe archive paths. The ignored live test downloads the native pins into a disposable per-user directory and verifies executable presence, release metadata, and cache hits. It does not execute the downloaded runtimes.

Run live preparation on every supported native OS before claiming support. A WSL result covers Linux-format extraction, file modes, and cache checks under that environment; native Linux desktop and Java launch require separate observations.
