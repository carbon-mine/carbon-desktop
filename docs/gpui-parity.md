# GPUI primary launcher parity matrix

This document records the Slice 1 docs-only parity matrix for the GPUI primary
launcher on `origin/main` at `e7a03d51` (`CDESK-60: add the pure staged-split
layout contract (#76)`). It is a status and evidence map, not a gameplay,
provider, release, or production-qualification claim.

## Scope

- **In scope:** flow-by-flow parity status for the GPUI launcher against the
  shared Rust backend crates; required evidence type per row; honest gaps; and
  the Svelte/Tauri historical-reference reconciliation note.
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
| Error states | **Partial.** Error surfaces exist in launcher state/popups and backend crates return errors, but coverage is not enumerated as parity-complete. | all crates in scope, especially `pack`, `setup`, `account`, `profiles`, `session`, `gpui-launcher` | Automated tests for representative error contracts; manual/scripted native checks for visible recovery actions, accessibility names, and preserved state. | `crates/gpui-launcher/src/main.rs` has `error`/issue fields and message handling; `crates/gpui-launcher/src/popup.rs` formats import errors; backend crates contain targeted failure tests; `docs/gpui.md`/`docs/gpui-accessibility.md` provide supporting context. | Missing a flow-by-flow error inventory with expected user recovery, redaction/safety checks, and evidence. No claim that all legacy error states are matched. |
| Settings | **Partial.** GPUI has settings/workspace controls and profile/library settings surfaces; parity against legacy settings breadth is not documented. | `profiles`, `gpui-launcher`, optionally `store`/path-related helpers | Automated tests for settings persistence/models; scripted/manual native walkthrough for settings navigation, persistence across restart, and accessibility. | `crates/gpui-launcher/src/main.rs` and `view.rs` include `Tab::Settings`, library mode/settings handling; `crates/profiles/src/library.rs` covers library mode/profile persistence; `docs/gpui.md` describes App settings/library modes. | Missing explicit parity list for every legacy setting, including unsupported/deferred settings with owner decisions and evidence. |
| Account | **Partial.** Account panel/mode exists in GPUI and `carbon-account` has substantial tests, but live Microsoft/provider parity and end-user qualification are intentionally constrained. | `account`, `session` boundaries where relevant, `gpui-launcher` | Automated tests for account state/storage/auth boundaries; scripted/manual checks for dev-simulation and UI states; separate manual provider qualification for live sign-in/play. | `crates/account/src/*tests*`, `crates/account/src/simulation.rs` tests; `crates/gpui-launcher/src/account_panel.rs` and account popup/panel wiring; `docs/account.md`, `docs/dev-account-simulation.md`, `docs/play-authorization.md`. | Live Microsoft sign-in, entitlement, and production play authorization are not qualified by this matrix. Any live-provider claim requires separate owner-controlled evidence. |
| Launch/Sample | **Partial.** GPUI has launch/sample task surfaces and protected sample/session wiring; real entitled Minecraft launch parity is not claimed. | `session`, `setup`, `runtime`, `vanilla`, `profiles`, `account`, `gpui-launcher` | Automated tests for session/state transitions and launch-precondition checks; scripted/manual native walkthrough for protected sample flow; separate native gameplay/provider qualification for real launch. | `crates/gpui-launcher/src/main.rs` contains sample run/stop/exit state and Play gating; `crates/session` and related docs cover protected sample/session boundaries; `docs/gpui.md` states Microsoft sign-in and entitled Minecraft game execution remain pending. | Real entitled launch is not parity-complete. Protected sample evidence must be separated from production gameplay/provider qualification. |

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