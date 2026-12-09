# macOS and ARM64 platform qualification

This document tracks independent qualification for macOS and ARM64 desktop targets under [CDESK-78](https://carbonpanel.atlassian.net/browse/CDESK-78), reconciled against Jira comment `13203`. It separates hosted CI build/test evidence from physical hardware qualification. It does not claim release readiness, native gameplay qualification, or provider qualification.

## Scope

The CDESK-78 qualification scope covers these targets:

| Target | Architecture | Native runner (CI) | Rust target |
| --- | --- | --- | --- |
| macOS Intel | x64 | `macos-15-intel` | `x86_64-apple-darwin` |
| macOS Apple Silicon | ARM64 | `macos-15` | `aarch64-apple-darwin` |
| Windows ARM64 | ARM64 | `windows-11-arm` | `aarch64-pc-windows-msvc` |
| Linux ARM64 | ARM64 | `ubuntu-24.04-arm` | `aarch64-unknown-linux-gnu` |

Windows x64 and Linux x64 remain in the six-target CI matrix, but this document focuses on the macOS and ARM64 targets named by CDESK-78. They are included below only where needed to separate CI coverage from physical qualification.

## CI builds are not qualification

[Desktop CI](ci.md) builds and tests GPUI and shared Rust services on six native GitHub-hosted runners. The **Desktop CI Gate** requires every native platform job to succeed. That evidence is limited to compilation, formatting, lint, and automated tests executed by the workflow.

Per CDESK-78 and [Release promotion gates](release-gates.md):

- A successful native build or cross-build qualifies only compilation.
- Hosted or virtual CI runs never replace physical hardware or provider qualification gates.
- WSL or virtual-display evidence must stay separately labelled and must not be merged into a native claim.
- Native play, OS credential stores, and interactive accessibility require their own verification.

## Physical hardware qualification matrix

All physical hardware cells are `Pending (Not Run)`. No macOS or ARM64 physical qualification has been recorded in this document.

| Qualification item | macOS Intel | macOS Apple Silicon | Windows ARM64 | Linux ARM64 |
| --- | --- | --- | --- | --- |
| Launcher startup | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| Carbon-styled owned windows and dialogs | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| Input and accessibility | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| App-owned JDKs and Mojang artifact selection | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| Account storage | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| Enforced sandbox | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| Protected play / save / reopen | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |

## Target-specific evidence notes

These notes record what must be captured during physical qualification. They are not evidence.

| Target | Required physical evidence | Current status |
| --- | --- | --- |
| macOS Intel | Launch, owned windows/dialogs, input, VoiceOver spot check, Retina scaling, app-owned JDK, Mojang artifact selection, account storage, sandbox, protected play/save/reopen. Record tested SHA, macOS version, hardware, and observed result. | Pending (Not Run) |
| macOS Apple Silicon | Same as macOS Intel, plus confirmation the artifact is ARM64-native rather than emulated. Record tested SHA, macOS version, Apple Silicon hardware, and observed result. | Pending (Not Run) |
| Windows ARM64 | Launch, owned windows, UIA, scaling, input/render sanity; x64 emulation must not be claimed as native. Record tested SHA, OS/driver/GPU details, and observed result. | Pending (Not Run) |
| Linux ARM64 | Native desktop launch on X11 and Wayland recorded separately, AT-SPI, package/runtime dependencies, render/input sanity. Record tested SHA, distro/compositor/driver details, and observed result. | Pending (Not Run) |

## Current automated CI evidence

The current CI workflow provides automated build/test coverage for all six targets. This is compilation and automated-test evidence only.

| Target | CI job | Automated evidence | Physical hardware qualification |
| --- | --- | --- | --- |
| Windows x64 | `windows-2025` / `x86_64-pc-windows-msvc` | Build, tests, fmt, clippy, startup smoke, UIA check in CI | Pending (Not Run) |
| Windows ARM64 | `windows-11-arm` / `aarch64-pc-windows-msvc` | Build, tests, fmt, clippy; fixture JDK installed in workflow | Pending (Not Run) |
| Linux x64 | `ubuntu-24.04` / `x86_64-unknown-linux-gnu` | Build, tests, fmt, clippy | Pending (Not Run) |
| Linux ARM64 | `ubuntu-24.04-arm` / `aarch64-unknown-linux-gnu` | Build, tests, fmt, clippy | Pending (Not Run) |
| macOS Intel | `macos-15-intel` / `x86_64-apple-darwin` | Build, tests, fmt, clippy; Xcode/Metal toolchain verified | Pending (Not Run) |
| macOS Apple Silicon | `macos-15` / `aarch64-apple-darwin` | Build, tests, fmt, clippy; Xcode/Metal toolchain verified | Pending (Not Run) |

CI startup smoke and Windows UIA checks are currently Windows x64-specific workflow steps. Their absence on other targets is not physical qualification evidence and should not be read as a platform claim.

## Runtime JDK pin gap

App-owned runtime JDK pins are currently missing for macOS and ARM64 targets.

`crates/runtime/src/artifact.rs` defines `artifact(major: u16)` with an explicit architecture gate in `artifact_for` (`crates/runtime/src/artifact.rs:52-54`):

- It returns `None` when `arch != "x86_64"`.
- It only provides pinned Temurin artifacts for `windows` and `linux` on x64, for JDK majors 17, 21, and 25.
- It has no macOS artifact entries.
- It has no ARM64 artifact entries for Windows ARM64 or Linux ARM64.

Because of this gap, app-owned JDK provisioning and Mojang/runtime artifact selection cannot be treated as qualified on macOS Intel, macOS Apple Silicon, Windows ARM64, or Linux ARM64 until target-appropriate runtime artifacts are pinned, verified, and physically qualified. CI fixture JDK installation in `.github/workflows/desktop-ci.yml` is workflow test infrastructure, not an app-owned runtime JDK pin.

## Release gate relationship

Release promotion remains separate from PR CI and merge protection. Any macOS or ARM64 release claim must follow [Release promotion gates](release-gates.md), including:

- Tested commit SHA and green **Desktop CI Gate** for that SHA.
- Asset/license and dependency/provenance review as applicable.
- Signing/notarization/provenance evidence for distributable artifacts.
- Manual hardware/provider gate records for every platform or provider claim being made.

This document is a qualification tracker. It does not authorize release publication.

## References

- [CDESK-78](https://carbonpanel.atlassian.net/browse/CDESK-78), Jira comment `13203`
- [Desktop CI workflow](../.github/workflows/desktop-ci.yml)
- [Desktop CI docs](ci.md)
- [Release promotion gates](release-gates.md)
- [Runtime artifact pins](../crates/runtime/src/artifact.rs)
