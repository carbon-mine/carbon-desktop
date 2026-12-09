<!-- SPDX-License-Identifier: MPL-2.0 -->

# Windows ARM64 qualification matrix (CDESK-79)

This is the CDESK-79 docs-slice deliverable. It is a **qualification matrix and
contract draft**, not a report that any Windows ARM64 case has been qualified.
Every Windows ARM64 hardware and gameplay cell is `Pending (Not Run) ·
hardware-gated`. This slice performed no Cargo build, no test run and no native
qualification.

## Ticket context and limits of this claim

CDESK-79 was read live on 2 December 2026 (issue `10775`, status `To Do`, plan
comment `13169` dated 1 December 2026). Its live description covers recognition
and management of plugins for compatible server and proxy hosts, including the
acceptance instruction to "record combinations awaiting qualification". This
matrix is the Windows ARM64 qualification record authored for CDESK-79 as
assigned. It does **not** claim that the plugin/host acceptance cases have been
qualified, that Windows ARM64 is a supported target, or that CDESK-79's scope is
limited to the rows below. The plugin-host combinations themselves remain
`Pending (Not Run)` at row G7.

## Base and verification

Anchors were verified by reading the current checkout on branch
`codex/cdesk79-docs`; no code or lockfile was changed or executed for this slice.

| Anchor | What it establishes |
| --- | --- |
| `docs/ci.md:7-16` | Six-target matrix; Windows ARM64 uses hosted `windows-11-arm` with target `aarch64-pc-windows-msvc`. Each job verifies runner and Rust host architecture, the design seed and `Cargo.lock`, then builds GPUI, runs workspace tests and checks formatting and strict Clippy. Windows jobs install a matching fixture JDK. |
| `docs/ci.md:28` | The first-usable-frame smoke is explicitly a **Windows x64** CI job. Native play, OS credential stores and interactive accessibility require separate verification. |
| `docs/ci.md:36` | PR CI never publishes packages or implies gameplay qualification; hosted or virtual runs never replace physical hardware or provider gates. |
| `docs/runtime.md:80-91` | Arm64 is not enabled by the managed runtime contract; the artifact table returns `Unsupported` outside Windows x64 and Linux x64. Enabling needs pinned artifacts, notice review, archive layout, storage, download/integrity qualification and a product gate. CI target coverage alone is insufficient. |
| `docs/release-gates.md:9`, `:15`, `:24`, `:32`, `:42-44` | **Desktop CI Gate** is the aggregate PR check; release promotion needs the exact tested SHA and manual hardware/provider gates; a green hosted run is build/test/lint evidence only and merge is not promotion. |
| `docs/implementation.md:7`, `:25` | Historical Windows development host is x64 MSVC with WebView2 Runtime; the NSIS bundle is an unsigned x64 development artifact, not a release or ARM64 package. |
| `docs/gpui.md:65`, `:72`, `:86` | GPUI owns windowing, layout, rendering and native frame; the WebView2 process tree belongs to the retired Svelte/Tauri comparison baseline, not the shipped GPUI artifact. |
| `docs/performance-protocol.md:12-15` | The GPUI/WebView2 distinction is a comparison baseline; process-tree scope must be reported explicitly. |
| `docs/discovery/README.md:89` | Proposed starting combination is x86-64 native Windows with WebView2 and NTFS; WSL file checks are filesystem evidence only. |
| `docs/handoff.md:23` | A six-target Build and test matrix passed in hosted run `46114519561` at head `56d5941`. This is recorded CI evidence, not physical ARM64 or gameplay evidence. |

## What hosted CI establishes, and what it does not

The Windows ARM64 CI job runs on a GitHub-hosted `windows-11-arm` runner targeting
`aarch64-pc-windows-msvc`. Whether a given check is cross-compiled or executed on
a native-architecture hosted runner, its evidence class is the same:
**build, workspace test, format, strict Clippy, design-seed and lockfile smoke
only**. It does not establish a package that installs on a physical Windows ARM64
device, a painted launcher frame on that device, a usable Java runtime, or a
playable game. The recorded x64 first-usable-frame check (`docs/ci.md:28`) cannot
be transferred to ARM64. No cell below is advanced by a green **Desktop CI Gate**.

## Evidence classes

| Class | Meaning | Claim allowed here |
| --- | --- | --- |
| `hosted-ci` | Build/test/lint/seed/lock smoke on hosted runners | Build and test evidence only; never hardware or gameplay qualification |
| `fixture` | Deterministic controlled inputs or contract draft | No provider, account or game process |
| `pending-external` | Physical hardware, supplier artifact, provider or game process | Never claimed; cell stays `Pending (Not Run)` |
| `native-hw` | Physical Windows ARM64 device run with recorded OS, SoC, driver and GPU | Required to advance any ARM64 hardware or gameplay cell; none recorded |

All `native-hw` and gameplay cells below are `Pending (Not Run) · hardware-gated`
because this slice supplies `hosted-ci` and `fixture` evidence only.

## Qualification matrix

`Pending (Not Run) · hardware-gated` means no physical Windows ARM64 observation
exists for that row. The gate column states the minimum evidence needed before a
cell could be reconsidered; it is not a claim that the evidence is available.

### A. Windows ARM64 native packaging

| ID | Case and expected outcome | Hosted CI evidence (build/test smoke) | Native Windows ARM64 hardware/gameplay | Gate to advance |
| --- | --- | --- | --- | --- |
| P1 | `aarch64-pc-windows-msvc` workspace build and tests succeed | Hosted `windows-11-arm` job per `docs/ci.md:7-16`; recorded six-target pass at `56d5941` (`docs/handoff.md:23`) | Pending (Not Run) · hardware-gated | Physical ARM64 install of the exact tested SHA |
| P2 | Architecture assertion and locked inputs agree on the device | Runner/host architecture, design seed and `Cargo.lock` checked per job (`docs/ci.md:16`) | Pending (Not Run) · hardware-gated | Record device OS build, SoC, target triple and artifact hash |
| P3 | ARM64 native installer or distributable package installs and launches | None. Only an unsigned x64 development NSIS artifact is documented (`docs/implementation.md:7`, `:25`) | Pending (Not Run) · hardware-gated | ARM64 package produced, then install/uninstall run on physical hardware |
| P4 | Install location, Start Menu and uninstall leave no residue and preserve personal data | No ARM64 package under test | Pending (Not Run) · hardware-gated | Disposable-profile install/uninstall record; private saves, settings and backups preserved |
| P5 | Significant/provenance and release promotion | PR CI must not publish (`docs/ci.md:36`); promotion is a separate owner gate (`docs/release-gates.md:11`, `:23`) | Pending (Not Run) · hardware-gated | Signed ARM64 artifact plus owner-approved promotion record for the exact SHA |
| P6 | Build outputs, credentials, personal libraries and game downloads stay out of Git | Repository rule (`AGENTS.md`) | Pending (Not Run) · hardware-gated | Repository audit of the physical qualification workspace |

### B. WebView and GPUI rendering

| ID | Case and expected outcome | Hosted CI evidence (build/test smoke) | Native Windows ARM64 hardware/gameplay | Gate to advance |
| --- | --- | --- | --- | --- |
| R1 | Launcher paints a first usable frame | Recorded smoke is Windows **x64** only (`docs/ci.md:28`) | Pending (Not Run) · hardware-gated | On-screen first-frame evidence on physical Windows ARM64 with that device's GPU/driver |
| R2 | GPUI windowing, layout, rendering, native frame, caption controls and menus at the target DPI | Build/test only; `docs/gpui.md:65`, `:72` describe x64 development observations | Pending (Not Run) · hardware-gated | Record DPI scaling, wide/narrow sizes, themes, focus and native menu behavior on device |
| R3 | WebView2 availability and ABI on ARM64 | WebView2 is a historical Svelte/Tauri baseline component, not a shipped GPUI component (`docs/gpui.md:86`; `docs/performance-protocol.md:12-15`) | Pending (Not Run) · hardware-gated | If a WebView-dependent path is in scope, record ARM64 WebView2 runtime version and process tree separately |
| R4 | GPU/driver compositor behavior and scenery motion decode | x64 release measurements recorded in `docs/gpui.md:149-151`; not ARM64 | Pending (Not Run) · hardware-gated | Media Foundation/H.264 and GPUI image path run on physical ARM64 with driver details |
| R5 | Keyboard navigation, AccessKit/UIA and assistive technology | No ARM64 native interaction run | Pending (Not Run) · hardware-gated | Physical keyboard and screen-reader walkthrough on the device |
| R6 | Screenshot and capture evidence is reviewed and contains no player data | No ARM64 captures | Pending (Not Run) · hardware-gated | Only synthetic fixtures and deliberately selected, reviewed screenshots |

### C. Java runtime selection

| ID | Case and expected outcome | Hosted CI evidence (build/test smoke) | Native Windows ARM64 hardware/gameplay | Gate to advance |
| --- | --- | --- | --- | --- |
| J1 | Managed runtime artifact table state for `aarch64-pc-windows-msvc` | Contract state: `Unsupported` outside Windows x64 and Linux x64 (`docs/runtime.md:82`) | Pending (Not Run) · hardware-gated | Pin table plus product gate before any `Supported` claim (`docs/runtime.md:84-91`) |
| J2 | Exact Temurin Windows ARM64 release URL, byte length and SHA-256 pin | Fixture JDK installed on hosted Windows jobs (`docs/ci.md:16`) is test input, not a managed runtime pin | Pending (Not Run) · hardware-gated | Reviewed supplier artifact with digest, signature and redistribution notice |
| J3 | Archive root, executable path, notice files and case/path semantics pass the runtime checker | No ARM64 archive under test | Pending (Not Run) · hardware-gated | ARM64 archive layout validation on physical hardware or equivalent trusted environment |
| J4 | Selected Java directory is inspected passively for version, OS and architecture without execution | No ARM64 run | Pending (Not Run) · hardware-gated | Run inspection against a real ARM64 JDK and a wrong-architecture candidate |
| J5 | Selection precedence: explicit folder, managed home, `JAVA_HOME`, then absolute `PATH` entries | No ARM64 run | Pending (Not Run) · hardware-gated | Exercise each source on device; verify missing/incompatible reasons and no ambient mutation |
| J6 | Approved-source download, SHA-256 pinning, cache verification, repair, cancellation and stale-stage cleanup | Not exercised for ARM64 | Pending (Not Run) · hardware-gated | Native download/integrity record with controlled interrupt cases |
| J7 | Game major versions requiring Java 17, 21 and 25 resolve to a matching ARM64 runtime | Candidate versions are evidence inputs only (`docs/discovery/README.md:93`) | Pending (Not Run) · hardware-gated | Native startup for each exact game/Java pair with supplier and digest recorded |
| J8 | `RuntimeStatus::Ready` java_home remains Rust-only and is not exposed to the UI | Contract (`docs/runtime.md:75`) | Pending (Not Run) · hardware-gated | Confirm on a device run and in logs/diagnostics |

### D. Minecraft Java gameplay (CDESK-79)

| ID | Case and expected outcome | Hosted CI evidence (build/test smoke) | Native Windows ARM64 hardware/gameplay | Gate to advance |
| --- | --- | --- | --- | --- |
| G1 | Pinned vanilla instance prepares and reaches the first game window | No game process in CI (`docs/ci.md:36`) | Pending (Not Run) · hardware-gated | Native launch on physical ARM64 with exact SHA, game and Java IDs |
| G2 | Game window, input, audio and renderer are usable | No native gameplay in CI (`docs/implementation.md:36`) | Pending (Not Run) · hardware-gated | Observed native session with GPU/driver and audio/input details |
| G3 | Disposable world is created, saved and reopened intact | No game or personal data in CI | Pending (Not Run) · hardware-gated | Independent disposable world run; real saves and backups untouched |
| G4 | Account broker, OS credential store and ordinary online join work | Credential stores explicitly excluded from CI (`docs/ci.md:28`) | Pending (Not Run) · hardware-gated | Entitled test profile and approved server with redacted evidence |
| G5 | Loader processors and modpack content run through the protected runner | Not exercised for ARM64; historical AppContainer pilot is x64 (`docs/implementation.md:36`) | Pending (Not Run) · hardware-gated | Native containment and game run with exact loader build and checksum |
| G6 | Protected isolation boundary behaves on ARM64 | No ARM64 isolation evidence | Pending (Not Run) · hardware-gated | Physical device run of the app-owned fail-closed runner |
| G7 | Server/proxy plugin-host combinations awaiting CDESK-79 qualification | Plugin/host compatibility and loading are unqualified; live issue status `To Do` | Pending (Not Run) · hardware-gated | Actual compatible host and version with exact plugin metadata; remote changes separately authorized |
| G8 | Performance protocol measurements are comparable | Historical x64 GPUI/WebView2 baseline only (`docs/gpui.md:86`; `docs/performance-protocol.md`) | Pending (Not Run) · hardware-gated | Same-build ARM64 measurement with process-tree scope and conditions recorded |
| G9 | WSL or virtual checks are not reported as native gameplay | Filesystem-only distinction (`docs/discovery/README.md:89`; `docs/implementation.md:32`) | Pending (Not Run) · hardware-gated | Report tests, WSL checks and native gameplay as separate evidence classes |

## Safety and evidence rules

- Treat pack files, installers and game processes as untrusted: bounded reads,
  no code loading from fixtures, and no private data used as inputs.
- Preserve private saves, settings and backups; use disposable roots for every
  qualification case.
- Keep personal libraries, credentials, local machine configuration, game
  downloads and build outputs out of Git.
- Include only synthetic fixtures and deliberately selected, reviewed
  screenshots in evidence.
- Record fixture revision, exact tested commit SHA, OS build, SoC/CPU, GPU and
  driver, WebView2 runtime version (baseline only), Java supplier/build/digest,
  game/loader versions, package ID and hash, steps, observed outcome and
  unresolved limitations. Keep credentials and player data outside evidence.
- Distinguish tests, WSL checks and native gameplay in every report. A hosted or
  virtual run is never substituted for a physical hardware gate
  (`docs/release-gates.md:42-43`).

## Non-goals

- No Rust, Cargo, lockfile, `home.rs` or other document was changed by this slice.
- No build, test, gameplay, provider, account or release-promotion qualification
  is claimed here; a matrix row is supporting evidence only
  (`docs/release-gates.md:1-3`, `:15`).
- No claim that Windows ARM64 is a supported target: the managed runtime contract
  still returns `Unsupported` (`docs/runtime.md:82`).
- No claim that CDESK-79 plugin/host acceptance has been satisfied.
