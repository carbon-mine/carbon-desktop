# True OS caption bar decision record (CDESK-113)

Status: docs-only decision record; not implementation approval. No Rust, Cargo,
UI, CI or other document is changed by this file, and no build or test was run.

- Base for every anchor in this record: `origin/main`
  `2d80d7abff754028d9fd82e687d232867e5215e0` (read with
  `git show origin/main:<path>`). See [Verified anchors](#verified-anchors).
- Live Jira sources read for this record: CDESK-113 (description; Stage 1
  comment `13089`, Stage 2 comment `13101`, owner correction `13104`, clean-up
  `13109`), CDESK-114 (`13105`, `13210`) and CDESK-115/116/117 wave-4 comments
  `13411`/`13412`/`13413` (2026-12-02).
- The wave-4 comments used a read-only checkout `99ff780`. Several line numbers
  quoted there (and in the older issue descriptions) no longer resolve to the
  same content on current main; those historical anchors are deliberately not
  reused here. Each anchor below was re-read on the base above.

## Decision 1 — Concept A is withdrawn; the shipped Home hero and Library workspace are preserved

Stage 1 (`13089`) researched the GPUI frame contract, and Stage 2 (`13101`)
froze "Concept A (Calm Identity & Navigation)" as a caption carrying brand,
`Home / Library`, Back and account. The owner correction of 2026-12-01
(CDESK-113 `13104`, CDESK-114 `13105`) rejects that reading: **"top bar" means
the OS caption bar**, not the in-app Home/Library command bar. The owner asked
that the shipped composition be restored, using the `origin/main` capture
`media_1796044716554_a6547474.jpg`.

Therefore:

- **Concept A and the workspace relocation are withdrawn** from CDESK-113 and
  CDESK-114. There is no "duplicate" identity/nav/account row to remove; no
  `+ New instance`, `Import`, `Find`, `Settings` or Activity control is moved
  out of the surface header, and nothing is added to an empty state.
- `codex/cdesk113-frame-foundation` (PR #75, `ec0e255`, `4ba9dcf`, `f9f08b1`)
  is rejected and closed unmerged (`13109`); no commit, pill tweak or screenshot
  from it is carried forward.
- **Home is frozen exactly as shipped:** the `home_hero` header region
  `crates/gpui-launcher/src/home.rs:289-461`, with the brand and `Carbon Desktop`
  at `crates/gpui-launcher/src/home.rs:298-304`, the `Home | Library` switcher at
  `crates/gpui-launcher/src/home.rs:184-221` and
  `crates/gpui-launcher/src/home.rs:306-309`, Back at
  `crates/gpui-launcher/src/home.rs:310-322`, `Scenery` / `Pause` / `Shuffle` at
  `crates/gpui-launcher/src/home.rs:324-364`, the account at
  `crates/gpui-launcher/src/home.rs:365-373`, utilities at
  `crates/gpui-launcher/src/home.rs:376-388`, the heading at
  `crates/gpui-launcher/src/home.rs:389-406` and the translucent shade at
  `crates/gpui-launcher/src/home.rs:407-424`. Its first gradient stop
  `rgba(0x0d11146e)` is at `crates/gpui-launcher/src/home.rs:409`; a later
  caption band may reuse that colour only to continue the same scrim, never to
  replace the header.
- **Library is frozen exactly as shipped:** the bar at
  `crates/gpui-launcher/src/view.rs:2917-3015` (brand
  `crates/gpui-launcher/src/view.rs:2926-2934`, tabs
  `crates/gpui-launcher/src/view.rs:2935`, Back
  `crates/gpui-launcher/src/view.rs:2936-2950`, `+ New instance`
  `crates/gpui-launcher/src/view.rs:2952-2960`, `App settings`
  `crates/gpui-launcher/src/view.rs:2961-2969`, Linux `File` / `View`
  `crates/gpui-launcher/src/view.rs:2970-2989`, account
  `crates/gpui-launcher/src/view.rs:2991-3014`), the rail search at
  `crates/gpui-launcher/src/view.rs:211-244` (input
  `crates/gpui-launcher/src/view.rs:233-244`) and the `OpenFile` / `OpenView`
  action entry points at `crates/gpui-launcher/src/view.rs:2872-2876`.
- Hard invariant for every later slice:
  `git diff --stat origin/main -- crates/gpui-launcher/src/home.rs` must be
  empty, and the Home and Library surfaces must still match the owner capture
  with only the caption strip added above them.

## Decision 2 — the shared chrome seam belongs to CDESK-114, not to a surface redesign

Ownership is split into two layers:

1. The **OS caption bar** (new `caption.rs`) owns window chrome only:
   `[Menu] ——— drag ——— [Min][Close]`. It carries no brand, no `Home | Library`
   tabs, no Back, no account, no `Settings`, no workspace actions and no
   `Find`, so it can never rebuild the rejected design.
2. The **surface header** (the frozen regions above) keeps identity,
   navigation, Back, scenery controls, account, `+ New instance`,
   `App settings` and Linux `File` / `View`.

CDESK-114 is re-scoped from "Concept A trim and workspace relocation" to this
shared seam:

- `CaptionKind { Native, DrawnButtons { min, close }, NativeTrafficLights { inset } }`,
  caption reserves `0/0`, `0/100`, `86/0`, drag minimums `48 / 32 / 24`, and
  `Launcher::caption()`. `CaptionKind::Native` renders nothing, reserves
  nothing and adds no accessibility node.
- Exactly one render insertion in `view.rs`: `.child(self.caption(p, window, cx))`
  as the first child of the `launcher-frame` column at
  `crates/gpui-launcher/src/view.rs:2814-2819`, before the existing Library
  block at `crates/gpui-launcher/src/view.rs:2917`. `main.rs` adds only
  `mod caption;`.
- No window-option or menu change in the seam: the current options are
  `crates/gpui-launcher/src/main.rs:2377-2404` (no `appears_transparent` or
  `traffic_light_position`; `is_resizable` at
  `crates/gpui-launcher/src/main.rs:2388`, `WindowDecorations::Server` at
  `crates/gpui-launcher/src/main.rs:2399`), the native menu is installed at
  `crates/gpui-launcher/src/main.rs:609`, the close guard is at
  `crates/gpui-launcher/src/main.rs:2414-2416`, and the frame constants at
  `crates/gpui-launcher/src/shell.rs:190-191` stay.
  `crates/gpui-launcher/src/caption.rs` does not exist on `origin/main`.
- `docs/gpui-shell.md:3`, `docs/gpui-shell.md:16`, `docs/gpui-shell.md:18`,
  `docs/gpui-shell.md:22-26` and `docs/window-conventions.md:124-125`,
  `docs/window-conventions.md:168-169` are the prose baseline for native menu,
  decoration, provider and evidence boundaries; the seam adds no unmeasured
  metrics.

PR [#81](https://github.com/carbon-mine/carbon-desktop/pull/81) (head
`c4223028`) implements the re-scoped seam. CDESK-114 comment `13210` records a
green six-target matrix and Desktop CI Gate, two independent read-only PASS
reviews, and CodeRabbit NEUTRAL. **PR #81 still awaits the owner visual-parity
sign-off** that Home and Library look identical to
`media_1796044716554_a6547474.jpg`; that is a look-at-the-window confirmation,
not new implementation. CDESK-115/116/117 remain blocked on owner sign-off and
merge of the seam. Those PR results are reported from Jira only; they were not
re-run for this docs-only record.

## Decision 3 — ordered platform adoption gates

Order is fixed: **owner visual-parity sign-off and merge of CDESK-114 → CDESK-115
(Windows) → CDESK-116 (Linux CSD/SSD) → CDESK-117 (macOS)**. Each platform slice
is opt-in and independently revertible, and each needs owner visual approval,
independent review, CodeRabbit, six-target CI plus **Desktop CI Gate**, and
native-host evidence before merge. A merged seam is not approval for any
platform slice. Host-gated checks must be reported as not run, not inferred.

### Gate 1 — CDESK-115, Windows drawn caption (comment `13411`)

- One 40 px app-drawn caption: one leading `Menu`, an uninterrupted drag strip,
  trailing 46 × 32 `Min` and `Close`; no `Maximize` (the Win32 subclass already
  filters `SC_MAXIMIZE` / `SC_SIZE` at
  `crates/gpui-launcher/src/shell/windows.rs:49`, inside
  `crates/gpui-launcher/src/shell/windows.rs:29-61`).
- Drawn mode sets `appears_transparent` and skips `NativeMenu::install`
  (`crates/gpui-launcher/src/main.rs:609`); the two are mutually exclusive
  because GPUI's `WM_NCCALCSIZE` reserves no space for the Win32 menu. Keep
  `WindowDecorations::Server` (`crates/gpui-launcher/src/main.rs:2399`) and
  `GPUI_DISABLE_DIRECT_COMPOSITION=1`
  (`crates/gpui-launcher/src/shell/windows.rs:23-26`) until the menu-free
  caption is proven.
- The in-caption `Menu` must carry exactly the native command set in
  `crates/gpui-launcher/src/shell/windows.rs:118-226`, mapped at
  `crates/gpui-launcher/src/shell/windows.rs:174-184` (`new`, `import`, `close`,
  `find`, `activity`, and the three appearance choices). `Close` uses the OS
  path `crates/gpui-launcher/src/main.rs:2414-2416` → `allow_close`; there is no
  second click handler.
- Drag hitboxes go on inert spacer/padding only, never around buttons. High
  Contrast keeps `high_contrast()`
  (`crates/gpui-launcher/src/shell/windows.rs:101-116`) as the single detector,
  uses system window colours, and makes `apply_frame`
  (`crates/gpui-launcher/src/shell/windows.rs:70-99`) inert in drawn mode.
  Home's shade stop at `crates/gpui-launcher/src/home.rs:409` may continue under
  the caption; the hero itself is untouched.
- Native evidence: wide and narrow, 100/150/200 % and 100→150 % monitor move
  with `CARBON_FRAME_METRICS=1`, drag, no double-click maximize, `Alt+Space`
  system menu, minimize/restore, close guard, UIA names, contrast on bright and
  dim scenes, and a Windows ARM64 hosted build. Native ARM64 walkthrough is
  host-gated. Comment `13411` itself ran no build, test, UIA pass or capture.

### Gate 2 — CDESK-116, Linux CSD/SSD branching (comment `13412`)

- Resolve `window.window_decorations()` every frame; never infer CSD from
  `cfg!`. Client mode draws `[Menu] — drag — [Min][Close]` with reserve 100,
  `set_client_inset(8)` and `start_window_move`; Server/SSD mode draws no app
  buttons, no inset and no duplicate titlebar, leaving the drag strip only.
- The single combined `Menu` replaces the Linux-only `File` / `View` buttons at
  `crates/gpui-launcher/src/view.rs:2970-2989`, reached from `OpenFile` /
  `OpenView` at `crates/gpui-launcher/src/view.rs:2872-2876`. `Alt+F` / `Alt+V`
  bindings live at `crates/gpui-launcher/src/shell/linux.rs:14-26`; command
  lists at `crates/gpui-launcher/src/shell/linux.rs:45-61`, menu opening,
  parent capture and focus restore at
  `crates/gpui-launcher/src/shell/linux.rs:36-130` (notably
  `crates/gpui-launcher/src/shell/linux.rs:62-64` and
  `crates/gpui-launcher/src/shell/linux.rs:94-102`), and `Role::MenuItem`
  rendering at `crates/gpui-launcher/src/shell/linux.rs:131-204`
  (`crates/gpui-launcher/src/shell/linux.rs:183-196`).
- X11 fixed-size hints are written in
  `crates/gpui-launcher/src/shell/fixed_platform.rs:145-171`; CSD frame extents
  must not double-reserve against them. Wayland takes the early return at
  `crates/gpui-launcher/src/shell/fixed_platform.rs:73-84` and remains an
  explicit evidence gap.
- Four separate evidence tiers: Xvfb/Openbox SSD fallback, X11 compositing CSD,
  native Wayland, and Linux ARM64 hosted build. X11 evidence is never presented
  as Wayland qualification, and hosted ARM64 is not a native walkthrough.
  Extend `scripts/check-gpui-atspi.py` for presence in CSD and absence in SSD.
  Comment `13412` ran no build, test, AT-SPI pass or capture.

### Gate 3 — CDESK-117, macOS transparent titlebar (comment `13413`)

- Native traffic lights stay authoritative in an 86 px leading inset; the
  global menu bar is the only menu surface. No in-window `File` / `View`, no
  drawn `Menu`, no app-drawn `Close` / `Minimize`, and no surface content in the
  caption. Today's window options
  (`crates/gpui-launcher/src/main.rs:2377-2404`) have neither
  `appears_transparent` nor `traffic_light_position`.
- Keep native fullscreen and zoom disabled:
  `crates/gpui-launcher/src/shell/fixed_platform.rs:15-55`, with
  `FullScreenNone` at `crates/gpui-launcher/src/shell/fixed_platform.rs:47-48`
  and the zoom button disabled at
  `crates/gpui-launcher/src/shell/fixed_platform.rs:52-54`. An AppKit
  `performWindowDragWithEvent:` bridge is added only if the residual native
  drag band is insufficient on a real host.
- `crates/gpui-launcher/src/accessibility.rs:52-58` lists Windows and Linux
  adapters only; there is no macOS adapter, so drawn window controls would be
  invisible to VoiceOver. The VoiceOver limitation is recorded under CDESK-62
  and is never claimed closed.
- Native verification on Intel and Apple Silicon at 1× and 2×: transparent
  titlebar and inset, traffic lights enabled, Zoom and fullscreen disabled,
  drag not overlapping the lights, no double-click zoom, Home composition
  unchanged, plus owner approval of both captures. Without hosts the slice
  stays unmerged and the missing hosts are recorded. Comment `13413` ran no
  build, test, host run or capture.

## Acceptance Matrix

This is a docs-only slice. Every platform row below is unrun here, so its
status is `Pending (Not Run)`. PR #81's green results are attributed above to
CDESK-114 comment `13210`; they are not reproduced by this record.

| Scope | Check | Evidence required | Status |
| --- | --- | --- | --- |
| CDESK-114 seam | `CaptionKind::Native` renders nothing; empty `home.rs` diff; UIA/AT-SPI trees unchanged | PR #81 diff and scripts (reported in `13210`, not re-run here) | Pending (Not Run) |
| CDESK-114 seam | Owner confirms Home and Library visually identical to `media_1796044716554_a6547474.jpg` | Owner visual-parity sign-off on PR #81 | Pending (Not Run) |
| CDESK-115 Windows | One row at 1368/1040/900/620/560/400, drag ≥ 48/32/24 | Native captures + metrics log | Pending (Not Run) |
| CDESK-115 Windows | UIA names and every former native-menu command reachable | Extended UIA script | Pending (Not Run) |
| CDESK-115 Windows | No Maximize; `SC_MAXIMIZE`/`SC_SIZE` still filtered; fixed size | Native interaction | Pending (Not Run) |
| CDESK-115 Windows | Close refused while picker/popup/protected session open | `crates/gpui-launcher/src/main.rs:2414-2416` guard, native interaction | Pending (Not Run) |
| CDESK-115 Windows | Empty `git diff --stat origin/main -- crates/gpui-launcher/src/home.rs` | PR diff | Pending (Not Run) |
| CDESK-115 Windows | High Contrast system colours at ≥ 4.5:1 | Capture + sample | Pending (Not Run) |
| CDESK-115 Windows | fmt / clippy / test / seed green locally and on six targets | CI + Desktop CI Gate | Pending (Not Run) |
| CDESK-115 Windows | Owner approves wide, narrow, Home, Library, Light, Dark and High Contrast | Owner review | Pending (Not Run) |
| CDESK-116 Linux | Client: app Min/Close, `Menu`, inset 8, drag ≥ 48/32/24 | AT-SPI + capture | Pending (Not Run) |
| CDESK-116 Linux | Server: no app buttons, no inset, no duplicate titlebar, no dead controls | AT-SPI absence assertions | Pending (Not Run) |
| CDESK-116 Linux | `Alt+F`/`Alt+V` still open File/View; items keep `MenuItem` role and keyboard reach | Native interaction | Pending (Not Run) |
| CDESK-116 Linux | Empty `git diff --stat origin/main -- crates/gpui-launcher/src/home.rs` | PR diff | Pending (Not Run) |
| CDESK-116 Linux | Four evidence tiers reported separately; X11 never claimed as Wayland | Verification record | Pending (Not Run) |
| CDESK-116 Linux | fmt / clippy / test / seed green locally and on six targets | CI + Desktop CI Gate | Pending (Not Run) |
| CDESK-116 Linux | Owner approves CSD and SSD captures separately | Owner review | Pending (Not Run) |
| CDESK-117 macOS | Transparent titlebar and 86 px inset on macOS only; other platforms unchanged | Host capture + diff | Pending (Not Run) |
| CDESK-117 macOS | One row at 1368/1040/900/620/560/400, drag ≥ 48/32/24 after inset | Host capture | Pending (Not Run) |
| CDESK-117 macOS | Native lights stay the only controls; Zoom and fullscreen disabled | Native interaction | Pending (Not Run) |
| CDESK-117 macOS | Global menu bar unchanged; no in-window File/View or surface content | Native capture | Pending (Not Run) |
| CDESK-117 macOS | VoiceOver limitation recorded under CDESK-62, not closed | Verification record | Pending (Not Run) |
| CDESK-117 macOS | fmt / clippy / test / seed green locally and on six targets | CI + Desktop CI Gate | Pending (Not Run) |
| CDESK-117 macOS | Owner approves Intel and Apple Silicon captures | Owner review | Pending (Not Run) |

## Verified anchors

All anchors were checked with `git show origin/main:<path>` against base
`2d80d7abff754028d9fd82e687d232867e5215e0`; ranges are inclusive.

| Anchor | Verified content |
| --- | --- |
| `crates/gpui-launcher/src/home.rs:184-221` | `surface_tabs` and `surface_tab`: `Home` / `Library` pills, `Role::Tab`. |
| `crates/gpui-launcher/src/home.rs:289-461` | `home_hero` region; header frozen end to end. |
| `crates/gpui-launcher/src/home.rs:298-304` | Brand mark and `Carbon Desktop`. |
| `crates/gpui-launcher/src/home.rs:306-309` | Navigation row and `surface_tabs`. |
| `crates/gpui-launcher/src/home.rs:310-322` | `Back` command. |
| `crates/gpui-launcher/src/home.rs:324-364` | `Scenery`, `Pause`/`Resume`, `Shuffle`. |
| `crates/gpui-launcher/src/home.rs:365-373` | Account command. |
| `crates/gpui-launcher/src/home.rs:376-388` | Utilities row. |
| `crates/gpui-launcher/src/home.rs:389-406` | Heading composition. |
| `crates/gpui-launcher/src/home.rs:407-424` | 124/146 px translucent shade; first stop `rgba(0x0d11146e)` at `crates/gpui-launcher/src/home.rs:409`. |
| `crates/gpui-launcher/src/view.rs:211-244` | Library rail and its search input (`crates/gpui-launcher/src/view.rs:233-244`). |
| `crates/gpui-launcher/src/view.rs:2814-2819` | `launcher-frame` column, first-child insertion point for the seam. |
| `crates/gpui-launcher/src/view.rs:2872-2876` | `OpenFile` / `OpenView` action entry points. |
| `crates/gpui-launcher/src/view.rs:2917-3015` | Library bar: brand `crates/gpui-launcher/src/view.rs:2926-2934`, tabs `crates/gpui-launcher/src/view.rs:2935`, Back `crates/gpui-launcher/src/view.rs:2936-2950`, `+ New instance` `crates/gpui-launcher/src/view.rs:2952-2960`, `App settings` `crates/gpui-launcher/src/view.rs:2961-2969`, Linux `File`/`View` `crates/gpui-launcher/src/view.rs:2970-2989`, account `crates/gpui-launcher/src/view.rs:2991-3014`. |
| `crates/gpui-launcher/src/main.rs:609` | `shell::NativeMenu::install` under `cfg(windows)`. |
| `crates/gpui-launcher/src/main.rs:2377-2404` | Window options: `is_resizable` `crates/gpui-launcher/src/main.rs:2388`, `WindowDecorations::Server` `crates/gpui-launcher/src/main.rs:2399`, no transparent titlebar or traffic-light option. |
| `crates/gpui-launcher/src/main.rs:2414-2416` | `on_window_should_close` → `allow_close` guard. |
| `crates/gpui-launcher/src/shell.rs:190-191` | `NATIVE_FRAME_WIDTH` / `NATIVE_FRAME_HEIGHT`. |
| `crates/gpui-launcher/src/shell/windows.rs:23-26` | `configure_renderer` sets `GPUI_DISABLE_DIRECT_COMPOSITION`. |
| `crates/gpui-launcher/src/shell/windows.rs:29-61` | `configure_fixed_window`; `SC_MAXIMIZE`/`SC_SIZE` filter at `crates/gpui-launcher/src/shell/windows.rs:49`. |
| `crates/gpui-launcher/src/shell/windows.rs:70-99` | `apply_frame` DWM caption/text colours. |
| `crates/gpui-launcher/src/shell/windows.rs:101-116` | `high_contrast()` detector. |
| `crates/gpui-launcher/src/shell/windows.rs:118-226` | `muda` `NativeMenu`; command mapping `crates/gpui-launcher/src/shell/windows.rs:174-184`. |
| `crates/gpui-launcher/src/shell/linux.rs:14-26` | `Alt+F` / `Alt+V` and menu key bindings. |
| `crates/gpui-launcher/src/shell/linux.rs:36-130` | `open`: parent/owner capture `crates/gpui-launcher/src/shell/linux.rs:62-64`, focus restore `crates/gpui-launcher/src/shell/linux.rs:94-102`. |
| `crates/gpui-launcher/src/shell/linux.rs:45-61` | File and View command lists. |
| `crates/gpui-launcher/src/shell/linux.rs:131-204` | `MenuWindow::render`; `Role::MenuItem` at `crates/gpui-launcher/src/shell/linux.rs:183-196`. |
| `crates/gpui-launcher/src/shell/fixed_platform.rs:15-55` | macOS AppKit `configure`: `FullScreenNone` `crates/gpui-launcher/src/shell/fixed_platform.rs:47-48`, zoom disabled `crates/gpui-launcher/src/shell/fixed_platform.rs:52-54`. |
| `crates/gpui-launcher/src/shell/fixed_platform.rs:73-84` | X11 `configure` early return on Wayland. |
| `crates/gpui-launcher/src/shell/fixed_platform.rs:145-171` | `WM_NORMAL_HINTS` min == max. |
| `crates/gpui-launcher/src/shell/fixed_platform.rs:190-192` | No native policy on other targets. |
| `crates/gpui-launcher/src/accessibility.rs:52-58` | UIA (Windows) and AT-SPI (Linux) adapters; no macOS adapter. |
| `docs/gpui-shell.md:3`, `docs/gpui-shell.md:16`, `docs/gpui-shell.md:18`, `docs/gpui-shell.md:22-26` | Native menu/caption, close routes, platform limits and verification record. |
| `docs/window-conventions.md:124-125`, `docs/window-conventions.md:168-169` | Provider set and CDESK-113..117 caption-bar ownership. |
