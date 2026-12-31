# GPUI primary launcher parity matrix

> Historical record. The GPUI launcher, playback assets and associated review tools were retired after [585d54ae](https://github.com/carbon-mine/carbon-desktop/tree/585d54aec305c4884335397a062d98531d87892c). Paths and commands below refer to that revision. Use the [current runbook](https://github.com/carbon-mine/carbon-desktop/blob/main/docs/implementation.md) for Tauri.


This document records the Slice 1 docs-only parity matrix for the GPUI primary
launcher. The original Slice 1 baseline was inspected on `origin/main` at
`e7a03d51` (`CDESK-60: add the pure staged-split layout contract (#76)`);
this living record was accuracy-checked against protected `main`
`43f2b9b8bfb00bf5deaa0d03735c60b5b8066754` on 2026-12-20. Historical row
anchors may still cite earlier SHAs where that is the inspected evidence.
It is a status and evidence map, not a gameplay, provider, release, or
production-qualification claim.

## Scope

- **In scope:** flow-by-flow parity status for the GPUI launcher against the
  shared Rust backend crates; required evidence type per row; honest gaps; the
  Svelte/Tauri historical-reference reconciliation note; and the dated
  cross-launcher parity ledger with independent owner-decision axes.
- **Out of scope:** implementing missing parity, changing Rust/Cargo behavior,
  changing CI workflows, changing `AGENTS.md`, or claiming native gameplay,
  Microsoft provider qualification, signed distribution, or release readiness.

## Svelte/Tauri reconciliation

`AGENTS.md` states:

> GPUI is the sole active frontend. The former Svelte/Tauri shell is a
> historical visual reference. Keep install, account, execution and storage
> decisions in those services. Expose named operations to GPUI.

`CDESK-59` comment `13153` records an open owner wording question because the
issue description says "retain the Svelte build" while `AGENTS.md` and current
CI establish GPUI as the sole active frontend. On `e7a03d51`, the Svelte/Tauri
sources remain in the tree, but `.github/workflows/desktop-ci.yml` has no Bun,
Vite, Svelte, or Tauri build step and `docs/implementation.md` frames the
Tauri instructions as historical.

**Slice 1 interpretation:** the Svelte/Tauri shell is treated as a
**historical visual/reference artifact only**. This matrix does not add a second
active frontend, does not add Svelte/Tauri CI, and does not claim a retained
optional or shipped Svelte build. If the owner selects a different reading in
`CDESK-59` comment `13153`, that decision should be recorded in a follow-up
docs/policy change before implementation slices rely on it.

## Recent merged evidence (bounded, 2026-12-20)

- **#427 (merged, `ee416bfe`, PR head `afd8379`)** - `scripts/check-gpui-uia.ps1`
  adds a compact Actions overflow owner-modality witness at observed 96 DPI
  (Escape/Close/WM_CLOSE) and restores the captured outer size; Migration remains
  a separate disposable fixture with Cancel/Escape only and no `WM_CLOSE` claim.
  Evidence is test-only and narrowly qualified (96 DPI, disposable launcher
  fixture, compact Actions only; other display scales and SupportPreview remain
  unverified). Cited runs: Desktop CI 50596171295 (+ gate, PR head `afd8379`).
  Separate hosted witness 50596494897 (workflow_dispatch, head `210dff5`,
  PASS, as recorded) ran on a tree one commit ahead of `afd8379` that changed
  only `.github/workflows/readme-screenshots.yml`; that dispatched workflow
  pinned/verified `scripts/check-gpui-uia.ps1` to the `afd8379` script blob
  (`0a601424`). This is bounded evidence from that separate evidence-branch
  run, not the PR #427 head CI run for `afd8379`.
- **#428 (merged, `43f2b9b`, PR head `d932398`)** - adds a read-only redacted
  support-bundle preview (`SupportPreview`) built off the UI thread from a
  redacted diagnostics snapshot (`export::preview` / `read_only_preview_text`,
  64 KiB UTF-8-safe cap, manifest/events only); export remains separate and no
  upload/share path is evidenced. Unit tests cover preview bounds/truncation.
  The generic Windows UIA catalog still marks `SupportPreview` as
  `Reachable = $false` (no generic-sweep dismissal/focus route). A dedicated
  disposable hosted witness (README screenshots run 50620108826, head
  `96c8059`, success) verified a 96-DPI owned popup: initial PageDown/PageUp at
  the opened size (before Tab/focus), then 480x520 and 480x330 client captures
  in both themes and modes. At the final 330-pixel height the witness also
  verified End/Home scroll and Escape after an attempt to focus the Close
  button, with restored owner focus. End/Home and Escape/focus-restore were
  verified only at that final 330-pixel height, not at both capture sizes. That
  witness is separate from the generic sweep and does not qualify other display
  scales, export, upload/share, live-provider/crash-path redaction, or speech.
  Cited runs: fixed native focus/persistence witness 50620108826, main
  CI 50628197199, README 50630106352, Pages 50630900435, Jira receipt 16160 (as
  recorded). This does not establish diagnostics/export parity or a flow-by-flow
  error inventory.

## Evidence rules

Every parity row must name an evidence type. **UI renders alone are never
sufficient evidence.** Acceptable evidence is one or more of:

| Evidence type | What it proves | What it does not prove |
| --- | --- | --- |
| Automated Rust tests | Named behavior/contracts in the crate or workspace test suite. | Visual polish, native OS integration, or real provider/gameplay qualification. |
| Scripted native check | A checked-in script exercised an accessibility tree, startup marker, or bounded native flow. | Full end-user parity or production qualification. |
| Manual native walkthrough | A dated run on named hardware/build SHA with captures/logs and explicit limits. | Reproducibility on other hosts unless repeated. |
| CI workflow evidence | A required workflow job ran a specific command/check. | Any flow not covered by that command/check. |
| Docs/code inspection | The implementation or gap is present on the inspected commit. | Runtime correctness by itself. |

Rows without sufficient evidence must be marked as a gap or partial and must not
claim parity.

## Shared backend crates

The GPUI launcher is expected to expose named operations over shared Rust
crates rather than owning install/account/execution/storage decisions. The main
backend crates relevant to this matrix are:

| Crate | Responsibility in parity scope |
| --- | --- |
| `crates/profiles` | Profile/library identity, settings, instance metadata, library modes/folders, and profile lifecycle contracts. |
| `crates/pack` | `.mrpack` review/import planning and reviewed import application. |
| `crates/setup` | Managed JDK/game-file setup planning, preparation, verification, and progress/cancel-aware work. |
| `crates/vanilla` | Vanilla metadata/client preparation and vanilla-specific install inputs. |
| `crates/runtime` | Runtime/JDK resolution and preparation support used by setup flows. |
| `crates/store` | Local content/store/cache primitives used by setup and install flows. |
| `crates/account` | Account/session state, Microsoft/device-code/play authorization boundaries, and account simulation test boundaries. |
| `crates/session` | Protected sample/session lifecycle, stop/drain state, and redacted run state exposed to the UI. |
| `crates/gpui-launcher` | GPUI presentation, input/focus/accessibility projection, command routing, and background-task UI state. |

## Parity matrix

Status meanings:

- **Present (limited):** Code/docs/tests exist for a meaningful slice on
  `e7a03d51`, but parity is not fully qualified across all environments or all
  legacy behaviors.
- **Partial:** A core slice exists, but one or more required subflows, error
  paths, or qualification evidence are missing.
- **Gap:** No adequate implementation or no adequate evidence for the flow.

| Flow | GPUI / shared-backend status on `e7a03d51` | Shared backend crates | Required evidence type | Current evidence anchors | Honest gaps / next evidence |
| --- | --- | --- | --- | --- | --- |
| Create | **Partial.** GPUI exposes profile/instance creation paths and dev fixtures can seed profiles, but this matrix does not establish full parity for every create/clone/validation/error case against historical Svelte behavior. | `profiles`, `gpui-launcher`, dev fixtures as test support | Automated Rust tests for profile/create validation; scripted/manual native walkthrough for create dialog, keyboard/focus, and persistence; CI workspace tests. | `crates/gpui-launcher/src/main.rs` has profile creation/seed flows; `crates/gpui-launcher/src/dev_fixtures/mod.rs` has fixture tests; `crates/profiles/src/library.rs` has profile/library tests; `docs/gpui.md` documents seeded review/dev fixture modes. | Missing a checked flow-by-flow create parity checklist with named automated/manual evidence for create, clone, validation failures, and post-create selection/persistence. UI render alone is insufficient. |
| Import `.mrpack` | **Present (limited).** GPUI has native pack picker/review/import surfaces and `carbon-pack` has reviewed import logic/tests. Remote dependency/loaders and full legacy parity remain constrained. | `pack`, `profiles`, `gpui-launcher` | Automated Rust tests for review/import identity, bounds, and error cases; manual native walkthrough for picker, review window, confirm/retry/cancel, and resulting profile state. | `crates/gpui-launcher/src/main.rs` `review_pack`/`pack_imported`; `crates/gpui-launcher/src/popup.rs` import popup; `crates/pack/src/lib.rs` review/import tests including repeated import identity and failure path; `docs/gpui.md` describes reviewed `.mrpack` import. | No row-level evidence here for remote dependency resolution, required-loader completion, or every import error state. Need scripted/manual native evidence on a named build with synthetic `.mrpack` fixtures and explicit unsupported-case coverage. |
| Review/Prepare | **Present (limited).** GPUI exposes review/prepare actions and setup diagnostics; shared setup/runtime/vanilla/store crates own planning and preparation. Full parity is limited by environment and unqualified provider/gameplay paths. | `setup`, `vanilla`, `runtime`, `store`, `profiles`, `gpui-launcher` | Automated Rust tests for plan/prepare/verification contracts; scripted/manual native walkthrough for review, prepare, offline verify, and cache migration; logs/captures with build SHA. | `crates/gpui-launcher/src/main.rs` `review_launch_inputs`, `prepare_jdk`, `prepare_files`; `crates/setup/src/lib.rs` and `crates/setup/src/java.rs` tests; `crates/runtime/src/tests.rs`; `docs/gpui.md` documents review/setup diagnostics and prepare-from-cache behavior. | Missing consolidated evidence for full managed JDK + game-file review parity, offline verification UX, and prepare-from-cache across supported hosts. No production gameplay qualification claim. |
| Progress | **Partial.** GPUI has task/progress UI state and setup flows expose progress; sustained responsiveness under active work is not fully qualified. | `setup`, `store`, `runtime`, `gpui-launcher` | Automated tests for progress state transitions where possible; scripted/manual responsiveness measurements during active jobs; CI/build checks only as supporting evidence. | `crates/gpui-launcher/src/main.rs` task/activity/progress wiring; `crates/gpui-launcher/src/progress.rs` and `view.rs` render progress; `docs/gpui.md` records Windows comparison observations; CDESK-63 tracks missing sustained-load qualification. | No deterministic sustained-load harness/evidence on `e7a03d51`. Progress visuals alone are not evidence; need first-key/scroll/cancel/progress responsiveness measurements under active work. |
| Cancellation | **Partial.** Cancel controls and cancellation flags exist for launcher tasks and protected sample stop paths; parity is not fully proven across every long-running flow. | `setup`, `session`, `gpui-launcher` | Automated tests for cancel/state transitions; scripted/manual native walkthrough verifying cancel acknowledgment, terminal state, and no corrupted target state. | `crates/gpui-launcher/src/main.rs` `cancel_task`, `stop_sample*`; task activity carries `cancel`; `docs/gpui.md` mentions cancellation in comparisons/walkthroughs. | Missing explicit per-flow cancellation matrix (JDK prepare, files prepare, import, review tasks, sample stop) with named evidence and post-cancel integrity checks. |
| Retry | **Partial.** Some retry behavior exists (e.g., pack import idempotence/retry path in pack tests, retry UI strings/actions in launcher), but there is no complete user-facing retry parity matrix. | `pack`, `setup`, `profiles`, `gpui-launcher` | Automated tests for idempotent/retry-safe backend operations; manual native walkthrough for user-visible retry actions and resulting state. | `crates/pack/src/lib.rs` test covers repeated import/retry identity; `crates/gpui-launcher/src/view.rs` includes retry action labels; `crates/setup/src/lib.rs` contains retry-oriented error messaging. | Missing explicit retry taxonomy: which failures are retryable, where retry is surfaced, and what evidence proves no duplicate/corrupt state. UI button presence is insufficient. |
| Error states | **Partial.** Error surfaces exist in launcher state/popups and backend crates return errors, but coverage is not enumerated as parity-complete. #428 adds a bounded read-only redacted support-bundle preview (manifest/events, 64 KiB UTF-8-safe cap, export separate, no upload/share) with diagnostics unit tests; it is not an error-inventory or export-parity claim. | all crates in scope, especially `pack`, `setup`, `account`, `profiles`, `session`, `diagnostics`, `gpui-launcher` | Automated tests for representative error contracts; manual/scripted native checks for visible recovery actions, accessibility names, and preserved state. | `crates/gpui-launcher/src/main.rs` has `error`/issue fields and message handling; `crates/gpui-launcher/src/popup.rs` formats import errors; `crates/gpui-launcher/src/popup/support_preview.rs` + `crates/diagnostics/src/export.rs` add bounded preview/export-preview evidence (#428, 43f2b9b); backend crates contain targeted failure tests; `docs/gpui.md`/`docs/gpui-accessibility.md` provide supporting context. | Missing a flow-by-flow error inventory with expected user recovery, redaction/safety checks, and evidence. Generic UIA sweep marks SupportPreview `Reachable = $false` (no generic-sweep route); dedicated 96-DPI disposable hosted witness 50620108826 (96c8059, PASS) covered a 96-DPI owned popup: initial PageDown/PageUp at the opened size (before Tab/focus), 480x520 and 480x330 client captures in both themes/modes, and at the final 330-pixel height End/Home scroll plus Escape after an attempt to focus the Close button with restored owner focus (End/Home and Escape/focus-restore only at that final 330-pixel height). Not a generic-sweep or other-scale/export/live-redaction/speech qualification. Preview is not export. No claim that all legacy error states are matched. |
| Settings | **Partial.** GPUI has settings/workspace controls and profile/library settings surfaces; parity against legacy settings breadth is not documented. | `profiles`, `gpui-launcher`, optionally `store`/path-related helpers | Automated tests for settings persistence/models; scripted/manual native walkthrough for settings navigation, persistence across restart, and accessibility. | `crates/gpui-launcher/src/main.rs` and `view.rs` include `Tab::Settings`, library mode/settings handling; `crates/profiles/src/library.rs` covers library mode/profile persistence; `docs/gpui.md` describes App settings/library modes. | Missing explicit parity list for every legacy setting, including unsupported/deferred settings with owner decisions and evidence. |
| Account | **Partial.** Account panel/mode exists in GPUI and `carbon-account` has substantial tests, but live Microsoft/provider parity and end-user qualification are intentionally constrained. | `account`, `session` boundaries where relevant, `gpui-launcher` | Automated tests for account state/storage/auth boundaries; scripted/manual checks for dev-simulation and UI states; separate manual provider qualification for live sign-in/play. | `crates/account/src/*tests*`, `crates/account/src/simulation.rs` tests; `crates/gpui-launcher/src/account_panel.rs` and account popup/panel wiring; `docs/account.md`, `docs/dev-account-simulation.md`, `docs/play-authorization.md`. | Live Microsoft sign-in, entitlement, and production play authorization are not qualified by this matrix. Any live-provider claim requires separate owner-controlled evidence. |
| Launch/Sample | **Partial.** GPUI has launch/sample task surfaces and protected sample/session wiring; real entitled Minecraft launch parity is not claimed. | `session`, `setup`, `runtime`, `vanilla`, `profiles`, `account`, `gpui-launcher` | Automated tests for session/state transitions and launch-precondition checks; scripted/manual native walkthrough for protected sample flow; separate native gameplay/provider qualification for real launch. | `crates/gpui-launcher/src/main.rs` contains sample run/stop/exit state and Play gating; `crates/session` and related docs cover protected sample/session boundaries; `docs/gpui.md` states Microsoft sign-in and entitled Minecraft game execution remain pending. | Real entitled launch is not parity-complete. Protected sample evidence must be separated from production gameplay/provider qualification. |

## Cross-launcher parity ledger and owner decisions

This ledger records dated cross-launcher comparisons required by `CDESK-68`.
It complements the flow-by-flow shared-backend matrix above: the matrix tracks
GPUI parity against shared Rust backend crates on `e7a03d51`, while this ledger
tracks external launcher references and owner decisions. It does not implement
parity, does not claim release readiness, and does not change the
`AGENTS.md` boundary that GPUI is the sole active frontend.

**State axes are independent.** `Discovered`, `Adopted`, `Deferred`, and
`Shipped` are recorded as separate columns on every dated row. A discovered
behavior is not adopted; an adopted behavior is not shipped; a deferred item
may still be discovered and unshipped. Owner decision is recorded separately
from all four state axes.

**Evidence rule.** Every row names an evidence type from [Evidence rules](#evidence-rules).
UI renders alone are never sufficient evidence. Rows based on desk review of
public docs are marked as docs/code inspection or desk-review evidence and do
not establish native runtime parity.

| Surface | Reference and comparison date | Discovered | Adopted | Deferred | Shipped | GPUI status / evidence type | Owner decision | Rationale; accessibility and safety impact | Follow-up |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Active frontend boundary | `AGENTS.md:3`; `docs/gpui-parity.md` Svelte/Tauri reconciliation; CDESK-59 comment `13153` (open wording question). Compared 2026-12-01 against `origin/main` `03bef540`. | Yes - historical Svelte/Tauri sources remain in tree while GPUI is the active frontend. | Yes - GPUI is the sole active frontend. | No - no second active frontend deferred as a shipping target. | Yes - GPUI launcher/workspace is the active frontend on `main`; Svelte/Tauri has no Desktop CI build step. | Present (limited). Evidence: docs/code inspection (`AGENTS.md`, `docs/implementation.md`, `.github/workflows/desktop-ci.yml` absence of Bun/Vite/Svelte/Tauri build, `docs/gpui.md`). | Open - CDESK-59 comment `13153` owner wording question remains unresolved; follow `AGENTS.md` until owner records a different decision. | Rationale: avoid split frontend ownership and duplicate release/CI surface. Accessibility: GPUI accessibility work must land in active frontend only. Safety: no retired webview runtime is reintroduced by parity docs. | Record owner wording decision before any implementation relies on a retained Svelte build. |
| Library/create/clone flow | Prism Launcher 11.1.1 release/docs; MultiMC/PolyMC lineage referenced by Prism migration docs; Modrinth App 0.23.5; XMCL 0.73.1. Desk review compared 2026-12-01; reference dates as recorded in `docs/discovery/README.md:11-38`. | Yes - references expose instance creation, grouping, copy/clone, and library organization patterns. | Partial - basic library/create/clone direction is accepted in discovery baseline; specific parity gaps are not blanket-adopted. | Yes - named groups/per-instance themes/fine-grained clone remain proposed/deferred pending owner selection. | Partial - GPUI has profile/instance creation and dev fixtures; full legacy-style create/clone parity is not shipped. | Partial. Evidence: docs/code inspection + automated Rust tests (`crates/gpui-launcher/src/main.rs`, `crates/gpui-launcher/src/dev_fixtures/mod.rs`, `crates/profiles/src/library.rs`, `docs/gpui.md`); no complete native create/clone parity walkthrough. | Open per surface - owner selects which library organization/clone controls are in scope; no pixel-perfect parity. | Rationale: preserve simple first-run create flow while evaluating advanced organization. Accessibility: create/clone dialogs need keyboard/focus/screen-reader evidence before shipped. Safety: clone/copy must preserve private saves/settings boundaries and avoid destructive overwrite. | Narrow create/import parity evidence ticket with named automated/manual checks. |
| Import/review `.mrpack` and exchange formats | Modrinth `.mrpack` format/support docs; Prism import; ATLauncher/packwiz tooling; MultiMC/PolyMC migration context. Desk review compared 2026-12-01; see `docs/discovery/README.md:11-38,127-129`. | Yes - `.mrpack`, launcher migration, and pack exchange workflows are discovered reference behaviors. | Partial - reviewed `.mrpack` import path is adopted as a bounded GPUI/shared-backend capability; broader format/provider parity is not blanket-adopted. | Yes - full multi-format/provider interchange, remote dependency completion, and migration breadth remain deferred/blocked pending evidence and owner decisions. | Partial - GPUI has native reviewed `.mrpack` picker/review/import; not all exchange formats or legacy parity cases are shipped. | Present (limited) for reviewed `.mrpack`. Evidence: automated Rust tests + docs/code inspection (`crates/pack/src/lib.rs`, `crates/gpui-launcher/src/main.rs`, `docs/gpui.md`); no full remote dependency/unsupported-case native matrix. | Owner decision required per format/provider - support only formats with explicit mapping, permission, and omission reporting. | Rationale: reviewed import reduces silent trust decisions. Accessibility: picker/review/confirm/retry flows need accessible names and focus restoration. Safety: imports are untrusted inputs; preserve private data opt-in, path validation, and explicit unsupported/omitted artifacts. | Add `.mrpack` unsupported-case/native evidence; separate tickets for additional formats/providers. |
| Review/prepare/progress/cancel/retry | Prism Java/Minecraft settings and launcher controls; Modrinth/XMCL install/update behaviors; official launcher install/version flows. Desk review compared 2026-12-01; see `docs/discovery/README.md:23-38,96-98`. | Yes - references expose prepare, progress, cancellation, retry, and repair patterns. | Partial - explicit review/prepare and fail-closed preparation boundaries are adopted; full parity for every long-running flow is not adopted. | Yes - deterministic sustained-load qualification and complete per-flow retry/cancel matrices are deferred pending evidence. | Partial - GPUI exposes review/prepare/progress/cancel surfaces; parity is not fully qualified. | Partial. Evidence: automated Rust tests + docs/code inspection (`crates/setup`, `crates/runtime`, `crates/store`, `crates/gpui-launcher`, `docs/gpui.md`); missing sustained-load and per-flow cancel/retry evidence. | Open - owner prioritizes which retry/cancel/progress cases block S1/S2 parity claims. | Rationale: make long-running work observable and interruptible. Accessibility: progress/cancel/retry controls require announcements, keyboard operation, and focus stability under active work. Safety: cancel/retry must not corrupt target state or bypass verification. | Create prepare/progress/cancel/retry evidence slice with post-cancel integrity checks. |
| Account/auth and launch/sample | Official launcher account/install flows; Prism/XMCL account surfaces; Modrinth/Pandora references. Desk review compared 2026-12-01; see `docs/discovery/README.md:23-38,93,131-133` and `docs/account.md`. | Yes - account selection, re-auth, and launch gating behaviors are discovered across references. | Partial - account boundaries, dev simulation, and protected sample boundaries are adopted; live provider parity is not adopted as shipped. | Yes - live Microsoft sign-in/entitlement, production play authorization, and real entitled launch parity remain deferred/blocked. | Partial - GPUI has account panel/modes and protected sample wiring; live provider-qualified launch is not shipped. | Partial. Evidence: automated Rust tests + docs/code inspection (`crates/account`, `crates/session`, `crates/gpui-launcher/src/account_panel.rs`, `docs/account.md`, `docs/dev-account-simulation.md`); no live provider qualification evidence in this matrix. | Owner-controlled - live sign-in/play evidence requires approved account/provider path and explicit qualification records. | Rationale: separate dev simulation/protected sample from real provider claims. Accessibility: account and launch state changes need clear labels/status announcements. Safety: credentials/tokens must remain in trusted boundaries; no live entitlement claim from UI-only evidence. | Keep live provider/gameplay qualification as separate owner-gated evidence; continue protected-sample/session tests. |
| Settings, diagnostics, worlds/saves, and storage reuse | Prism settings/worlds/screenshots; XMCL diagnostics/world tools; Pandora dedupe/log features. Desk review compared 2026-12-01; see `docs/discovery/README.md:23-38,96-98,102-112`. | Yes - settings breadth, diagnostics, save/backup/restore, and storage reuse patterns are discovered. | Partial - selected settings/diagnostics/storage safety contracts are adopted where backed by shared crates; broad parity is not adopted. | Yes - many advanced settings, world tools, and full dedupe qualification remain deferred pending owner prioritization and native evidence. | Partial - GPUI/shared crates expose limited settings, diagnostics, and storage foundations; parity is incomplete. #428 adds a bounded read-only redacted support-bundle preview (local, no upload/share, export separate). | Partial. Evidence: docs/code inspection + automated Rust tests where present (`crates/profiles/src/library.rs`, `crates/store`, `crates/diagnostics`, `crates/gpui-launcher`, `docs/storage.md`, `docs/gpui.md`, `docs/support-diagnostics.md`); #428 preview unit tests + cited witness/CI (see "Recent merged evidence"); native filesystem/allocation qualification is incomplete. | Open - owner selects which advanced settings/world tools ship; storage reuse claims require measured native evidence. | Rationale: expose high-value recovery and storage controls without overstating coverage. Accessibility: settings and diagnostics surfaces must remain keyboard/screen-reader operable. Safety: diagnostics must redact secrets; world/storage operations must preserve private data and avoid destructive rollback. | Split settings parity, diagnostics redaction/export evidence (including SupportPreview generic-sweep route/other-scale and native save-dialog qualification), and native storage-allocation qualification into separate tickets. |

### Saved multiplayer servers

[CDESK-131](https://carbonpanel.atlassian.net/browse/CDESK-131) tracks launcher-side
server management for ordinary instances. [Minecraft Java multiplayer](https://www.minecraft.net/en-us/article/how-play-minecraft-server)
documents named server entries and direct connection in the game.
[Prism Instance Copy](https://prismlauncher.org/wiki/help-pages/instance-copy/)
documents an option to copy server lists between instances.

| Dimension | Carbon behavior and remaining evidence |
| --- | --- |
| Find and manage servers | Targets opens the per-instance list with add, edit, select, copy address, and remove. Stable IDs distinguish identical entries. Search, reorder, and keyboard walkthroughs on large lists remain open. |
| Capacity and persistence | CDESK-131 removes the 64-entry ceiling in favor of the existing metadata byte limit. Existing IDs, selection, order, world labels and stale-edit protection are preserved. Rust fixtures exercise lists above both former limits. |
| Copy and import | Launcher destinations and Minecraft's server list use separate storage. Optional copying into a clone and reviewed game-list interchange remain open. See CDESK-32 and CDESK-44. |
| Connect and return | Local selection saves a destination. CDESK-26 and CDESK-27 cover authenticated join, compatibility and evidence of reaching the server. |
| Native qualification | Verify the full add, edit, copy and removal flow with keyboard, pointer and assistive technology across supported desktops. Record qualified platforms and scale separately from automated model tests. |

## Follow-up slices

The next implementation slices should be opened as narrow tickets with explicit
file ownership and evidence plans, for example:

1. **Create/import parity evidence slice** - add named automated/manual evidence
   for create, clone, `.mrpack` review/import confirmation, and unsupported
   import cases.
2. **Prepare/progress/cancel/retry slice** - define retryable failures and
   capture deterministic cancel/progress/resume evidence.
3. **Settings/account/launch parity slice** - separate dev-simulation/protected
   sample evidence from live provider/gameplay qualification.

All follow-up slices must preserve the `AGENTS.md` boundary: GPUI is the active
frontend; Svelte/Tauri remains historical/reference unless an owner decision
explicitly changes that policy.