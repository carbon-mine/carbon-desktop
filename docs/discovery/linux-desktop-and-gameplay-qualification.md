<!-- SPDX-License-Identifier: MPL-2.0 -->

# Linux desktop and gameplay qualification checklist

**Status:** Planning record. Every Linux desktop and gameplay acceptance cell below is
`Pending (Not Run)` and externally hardware-gated. This document claims **no native Linux
qualification** and grants no release or publication approval. It is documentation only:
no Rust, Cargo, lockfile, CI or other document changes belong in this change.

Tracking issue: [CDESK-65](https://carbonpanel.atlassian.net/browse/CDESK-65),
description and implementation-plan comment `13431` (2026-12-02). Reviewed base:
`origin/main` at `a0187f08f45a2173eb649ed628ec28f49d9e85ab`; the earlier anchor
`2d80d7ab` used in comment `13431` resolves to the same cited lines.

## Purpose

CDESK-65 asks for an authorized native Linux review desktop and for actual compositor,
GPU, audio, input, fullscreen and sleep/wake results from gameplay checks, while preserving
WSL results as **subsystem evidence**. This document turns that request into an acceptance
checklist that can be filled in only on a native host. It records the evidence boundary,
the host facts that must be captured, and the gates that stay open.

## Scope and non-goals

- **In scope:** the host-facts record, Linux desktop integration (X11 and Wayland),
  Secret Service/keychain storage, and native Minecraft Java gameplay acceptance.
- **Out of scope:** any claim of native Linux qualification, any Wayland claim without a
  compositor walkthrough, any WSL/Xvfb capture presented as native evidence, real
  credentials or personal data in evidence, release publication, and changes to code,
  lockfiles or other docs.
- **Evidence rule:** a cell becomes `Verified` only after a named native run on an
  authorized host records the tested SHA, exact distro/kernel, compositor and display
  session, GPU/driver, audio device, input path, observed result and unresolved
  limitations. Until then the only honest status is `Pending (Not Run)`.

## What is already evidenced (and what it is not)

| Existing evidence | What it establishes | What it does **not** establish |
| --- | --- | --- |
| WSL2 Ubuntu 24.04 build, source manifests and artifact hashes ([linux-build.md](../linux-build.md) lines 5, 91-102) | Compilation, linkage and package/archive contents on a WSL2 SDK; unsigned development artifact. | Native install, rendering, picker, assistive technology or gameplay. |
| WSL2/Xvfb window probe, 1040 × 760 window and nested PID/seccomp view ([handoff.md](../handoff.md) line 55) | Subsystem window and isolation evidence only. | Physical Linux desktop, game, GPU, input, audio or assistive technology. |
| Linux Bubblewrap namespace probe ([critical-review.md](../critical-review.md) line 25, [linux-supervision.md](../linux-supervision.md) line 39) | Ordinary-user namespace admission, process-tree drain and permission-denial evidence for fixed programs. | Native desktop launch, native runtime/storage selection or real Minecraft acceptance. |
| Windows AppContainer and Windows Java fixture ([critical-review.md](../critical-review.md) lines 23-24) | Windows-only scoped access and an AWT window peer. | Linux native execution; they are not portable evidence. |
| CI running the GPUI shell to first frame ([ci.md](../ci.md) line 28) | Build, test and lint evidence on hosted runners. | Native gameplay, OS credential stores or interactive accessibility. |

## A. Authorized host and evidence record

The host owner must supply access and facts before any native cell can be attempted.
All rows are externally gated and remain `Pending (Not Run)`.

| ID | Check | Required record / anchor | Gate | Status |
| --- | --- | --- | --- | --- |
| H01 | Authorized native Linux desktop and access window confirmed | Hardware owner grants a physical host; no shared or borrowed credentials ([discovery/README.md](README.md) line 89) | Hardware owner | Pending (Not Run) — externally hardware-gated |
| H02 | Distro, kernel and package versions recorded | Exact distro/kernel, filesystem and package runtimes ([discovery/README.md](README.md) line 89) | Hardware owner | Pending (Not Run) — externally hardware-gated |
| H03 | Compositor and display session identified | Confirm GNOME/KDE compositor and display session with the actual host; record Wayland and X11 separately ([discovery/README.md](README.md) lines 60, 89) | Compositor owner | Pending (Not Run) — externally hardware-gated |
| H04 | GPU and driver recorded | GPU/driver and renderer details ([discovery/README.md](README.md) line 89, [performance-protocol.md](../performance-protocol.md) line 77) | Hardware owner | Pending (Not Run) — externally hardware-gated |
| H05 | Audio device and input path recorded | Audio device and input path for the session ([discovery/README.md](README.md) line 89) | Hardware owner | Pending (Not Run) — externally hardware-gated |
| H06 | Tested artifact identity recorded | Exact executable/package hash and tested SHA; unsigned development artifact only ([linux-build.md](../linux-build.md) lines 91-102) | Linux qualification owner | Pending (Not Run) — externally hardware-gated |
| H07 | Evidence hygiene confirmed | No credentials, personal libraries, saves or game downloads in captures; redact evidence ([discovery/README.md](README.md) line 60, [release-gates.md](../release-gates.md) line 41) | Reviewer | Pending (Not Run) — externally hardware-gated |
| H08 | WSL results labelled as subsystem evidence | Keep WSL2/Xvfb results distinct from native claims ([linux-build.md](../linux-build.md) line 111, [handoff.md](../handoff.md) line 55) | Reviewer | Pending (Not Run) — externally hardware-gated |

## B. Linux desktop integration acceptance

Every cell is `Pending (Not Run)`. X11 has only WSL2/Xvfb code-inspected or subsystem
observations; Wayland is an explicit gap. No native Linux desktop result is claimed.

### B1. X11 session

| ID | Check | Anchor | Gate | Status |
| --- | --- | --- | --- | --- |
| X01 | Package installs and launches on a native desktop with host-managed runtime dependencies | [linux-build.md](../linux-build.md) lines 5, 102, 104-111; [handoff.md](../handoff.md) line 99 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| X02 | Seeded review run with `--temporary-review --seed-review` reaches first usable frame | [linux-build.md](../linux-build.md) lines 104-109 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| X03 | Main window fixed-size/work-area policy observed natively (not indirectly under Xvfb) | [window-conventions.md](../window-conventions.md) line 49 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| X04 | Owned child popups and transient parent observed on a native window manager | [window-conventions.md](../window-conventions.md) line 50 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| X05 | GTK/xdg-desktop-portal native picker returns selection and restores focus | [window-conventions.md](../window-conventions.md) line 52 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| X06 | Close guard during a protected task observed on Linux | [window-conventions.md](../window-conventions.md) line 51 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| X07 | AT-SPI/AccessKit focus and announcement checked with a screen reader | [window-conventions.md](../window-conventions.md) lines 49, 135-136 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| X08 | Fullscreen/maximize/resize drift correction and return to windowed state observed | [window-conventions.md](../window-conventions.md) lines 31, 49 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| X09 | Sleep/wake and display reconnect behavior recorded | CDESK-65 description (sleep/wake) | Hardware owner | Pending (Not Run) — externally hardware-gated |

### B2. Wayland session

The current implementation writes no fixed-size hints on Wayland and returns no work area;
the compositor owns geometry. Each row requires its own native walkthrough.

| ID | Check | Anchor | Gate | Status |
| --- | --- | --- | --- | --- |
| W01 | Exact compositor and session type confirmed on the native host | [discovery/README.md](README.md) line 89 | Compositor owner | Pending (Not Run) — externally hardware-gated |
| W02 | Main window geometry, decorations and fullscreen behavior under compositor policy | [window-conventions.md](../window-conventions.md) line 58 | Compositor owner | Pending (Not Run) — externally hardware-gated |
| W03 | Parented toplevel behavior for floating popups and modals | [window-conventions.md](../window-conventions.md) lines 59-60 | Compositor owner | Pending (Not Run) — externally hardware-gated |
| W04 | Portal chooser returns selection and preserves `picker_open` guards | [window-conventions.md](../window-conventions.md) line 61 | Compositor owner | Pending (Not Run) — externally hardware-gated |
| W05 | AccessKit/AT-SPI projection and focus announcements on Wayland | [window-conventions.md](../window-conventions.md) lines 58-61, 135-136 | Compositor owner | Pending (Not Run) — externally hardware-gated |
| W06 | GPU, audio, input and sleep/wake recorded in the Wayland session | CDESK-65 description; [discovery/README.md](README.md) line 89 | Hardware owner | Pending (Not Run) — externally hardware-gated |

## C. Secret Service / keychain acceptance

Linux uses an encrypted desktop Secret Service connection through the session bus; a
session without Secret Service, a denied/locked vault, or an oversized credential can still
sign in interactively for the current session. Only a successfully saved credential can be
verified automatically on restart. All cells are `Pending (Not Run)`.

| ID | Check | Anchor | Gate | Status |
| --- | --- | --- | --- | --- |
| S01 | Per-profile vault slot created through the session bus on the native desktop | [account.md](../account.md) line 38 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| S02 | Locked or denied vault falls back to interactive sign-in for the current session | [account.md](../account.md) line 38 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| S03 | Session without Secret Service handled with the documented neutral path | [account.md](../account.md) line 38 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| S04 | Saved credential verified automatically on restart; unsaved profile is not | [account.md](../account.md) lines 38, 40 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| S05 | Refresh/switch/sign-out scope correctness and failed vault deletion retry | [account.md](../account.md) line 40 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| S06 | Client-ID namespace change does not swap the live vault or delete entries | [account.md](../account.md) lines 34, 38 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| S07 | Native vault smoke test run from an interactive session with the store available | [account.md](../account.md) line 42; no Cargo run in this docs-only pass | Hardware owner | Pending (Not Run) — externally hardware-gated |
| S08 | No keyring material, tokens or canaries in logs, diagnostics or exports | [support-diagnostics.md](../support-diagnostics.md) line 20, [retention.md](../retention.md) line 20, [export.md](../export.md) line 103 | Reviewer | Pending (Not Run) — externally hardware-gated |
| S09 | Reinstall / full-removal credential behavior stated only for the verified platform | [retention.md](../retention.md) lines 20, 62 | Reviewer | Pending (Not Run) — externally hardware-gated |

## D. Native Minecraft Java gameplay acceptance

Gameplay is separately gated: it needs an authorized native desktop, a real GPU/audio/input
stack, and an approved registration plus an entitled account for any provider-dependent
claim. No native gameplay result is claimed here.

| ID | Check | Anchor | Gate | Status |
| --- | --- | --- | --- | --- |
| G01 | Approved public client registration and entitled test account supplied | [discovery/README.md](README.md) lines 106-107, [account.md](../account.md) line 32 | Provider owner (CDESK-14) | Pending (Not Run) — externally gated |
| G02 | Pinned Java and game metadata prepared natively on the chosen distro | [discovery/README.md](README.md) line 93, [linux-build.md](../linux-build.md) lines 104-109 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| G03 | First real game window observed with actual renderer/GPU | [discovery/README.md](README.md) line 67, [performance-protocol.md](../performance-protocol.md) line 77 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| G04 | Keyboard and pointer input reach the game; focus returns to the launcher | [discovery/README.md](README.md) line 67, CDESK-65 description | Hardware owner | Pending (Not Run) — externally hardware-gated |
| G05 | Audio device produces in-game sound on the native host | CDESK-65 description, [discovery/README.md](README.md) line 89 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| G06 | Fullscreen entry/exit and sleep/wake during a live session recorded | CDESK-65 description, [window-conventions.md](../window-conventions.md) lines 31, 49 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| G07 | Disposable world created, saved and reopened on the native host | [discovery/README.md](README.md) lines 50, 67, 68 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| G08 | Approved ordinary online-mode join after game-session authorization | [discovery/README.md](README.md) lines 67, 108; [release-gates.md](../release-gates.md) line 35 | Provider owner (CDESK-14) | Pending (Not Run) — externally gated |
| G09 | Child/loader process tree and scoped writes observed natively for a real game/loader | [discovery/README.md](README.md) line 65, [critical-review.md](../critical-review.md) line 25, [linux-supervision.md](../linux-supervision.md) line 39 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| G10 | Native gameplay performance measured against the Linux hardware gate | [performance-protocol.md](../performance-protocol.md) lines 74-81 | Hardware owner | Pending (Not Run) — externally hardware-gated |
| G11 | Personal saves, settings and backups preserved; no game downloads in Git | [AGENTS.md](../../AGENTS.md) repository policy, [retention.md](../retention.md) | Reviewer | Pending (Not Run) — externally hardware-gated |
| G12 | Native evidence entered in the release record by the Linux qualification owner | [release-gates.md](../release-gates.md) lines 33, 35; [handoff.md](../handoff.md) line 99 | Release owner | Pending (Not Run) — externally gated |

## Exit criteria

This checklist is complete only when a named reviewer has recorded, for an authorized
physical Linux host: tested SHA, distro/kernel, compositor/session, GPU/driver, audio and
input facts; observed results for every attempted cell above; and unresolved limitations.
A Wayland path remains a separate walkthrough with its own compositor evidence. WSL2, Xvfb,
CI and code inspection remain supporting evidence only and never advance a native cell.
No release claim, publication or native Linux qualification follows from this document;
that requires the separate Linux native hardware and provider gates in
[release-gates.md](../release-gates.md).

## Safety rules

- Treat pack files, installers and game processes as untrusted; keep runner grants scoped
  and local.
- Preserve private saves, settings and backups. Do not place personal libraries,
  credentials, local machine configuration, game downloads or build outputs in Git.
- Keep credentials, tokens, keyring material and player data out of captures; record only
  redacted evidence.
- Distinguish tests, WSL checks and native gameplay in every report. A green automated or
  virtual run is never a native gameplay claim.
