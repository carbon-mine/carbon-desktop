<!-- SPDX-License-Identifier: MPL-2.0 -->

# Caption-bar platform acceptance matrices (CDESK-115..117)

**Status:** Desk-review acceptance plan only. Every check below is **Pending (Not Run)**. No native OS qualification has been run or claimed in this document, and no build, test, accessibility script, capture or owner review was executed while authoring it.

This packet records the per-platform acceptance criteria for the three true-caption slices of [CDESK-113](../gpui-shell.md): Windows [CDESK-115](https://carbonpanel.atlassian.net/browse/CDESK-115), Linux [CDESK-116](https://carbonpanel.atlassian.net/browse/CDESK-116) and macOS [CDESK-117](https://carbonpanel.atlassian.net/browse/CDESK-117). It is a review aid, not an implementation plan and not evidence of shipped behavior. It changes no Rust, Cargo, window-option or surface-header code; the shared seam, window chrome and surface header remain the property of their own tickets.

## Gate before any platform work

All platform implementation work in these matrices stays **gated behind [CDESK-114](https://carbonpanel.atlassian.net/browse/CDESK-114)** and its owner visual-parity sign-off on [PR #81](https://github.com/carbon-mine/carbon-desktop/pull/81). CDESK-114 is the shared `CaptionKind` / reserves / `drag_min` / `Launcher::caption()` seam; the three slices may not build on anything else, and the withdrawn `cdesk113-frame-foundation` branch (PR #75) is not an input.

Recorded state of that gate, taken from the CDESK-114 Jira record (comment `13210`), not re-verified here: PR #81 head `c4223028` implements the inert seam, the six-target matrix and **Desktop CI Gate** are green on that head, two independent read-only reviews returned PASS with nits only, and CodeRabbit returned NEUTRAL from its free-quota limit with no findings. The one remaining gate is the owner's look-at-the-window confirmation that Home and Library match the reference capture `media_1796044716554_a6547474.jpg`. Until PR #81 merges with that confirmation, CDESK-115, CDESK-116 and CDESK-117 remain blocked; a green CI run on the seam is not owner visual parity.

The matrices below describe what must be observed *after* that gate opens. Nothing in them is qualified by this docs-only change. Per AGENTS.md, the required aggregate check for each future PR is **Desktop CI Gate**, independent review and CodeRabbit findings must be addressed, user-visible changes must be verified in the native app, and release publication needs a separate approval.

## How to read the matrices

- **Status** is always `Pending (Not Run)` unless an observation is recorded with machine, OS/build, steps and outcome. An unrun check must never be rewritten as a pass, a partial result or a platform-wide claim.
- **Evidence** names the artefact a future verifier must produce. A plan, a code anchor or a hosted build is not native evidence.
- The caption is **window chrome only** in all three slices: `[Menu] ——— drag ——— [Min][Close]` (Windows), `[Menu] ——— drag ——— [Min][Close]` in Client mode and `[Menu] ——— drag ———` in Server mode (Linux), and an 86 px traffic-light band plus drag (macOS). It never carries `Carbon Desktop`, `Home | Library`, Back, the account chip, `+ New instance`, `Import`, `Find`, `Settings/Appearance` or an Activity pill. Those live in the surface header already.
- Frozen in every slice: [home.rs](../gpui-shell.md) Home hero header and the Library bar. `git diff --stat origin/main -- crates/gpui-launcher/src/home.rs` must be empty. The sole intended content delta in the whole programme is the Linux-only replacement of the Library bar's `File` / `View` buttons with the caption `Menu` (CDESK-116).
- The window is fixed-size (CDESK-98). There is no Maximize, no resize edge work and no obligation to implement snap layouts; the acceptance is that native maximize/snap/resize affordances stay out of the caption and cannot be triggered by it.

## Windows — CDESK-115 (custom caption, hit-testing, Snap Layouts, DPI)

Opt-in, independently revertible drawn caption behind `CARBON_DRAWN_CAPTION=1`; the default build stays `Native`. Drawn mode sets `TitlebarOptions { appears_transparent: true, ..Default::default() }`, skips `NativeMenu::install`, keeps `window_decorations: Server`, and uses a 100 px trailing reserve (46 + 46 + 8). Native mode keeps the `muda` menu band and the four existing `shell.rs` sizing tests unchanged.

| Check | Evidence | Expected result / pass condition | Status |
| --- | --- | --- | --- |
| Drawn caption composition | Native wide and narrow captures, Home and Library, Light and Dark | One 40 px row `[Menu] ——— drag ——— [Min][Close]`; no brand, tabs, Back, account, workspace actions or `Settings/Appearance`; no control beside Close; no second row or seam against the Home hero scrim (`rgba(0x0d11146e)`) and Library `p.frame` border | Pending (Not Run) |
| Hit-testing and drag | Native pointer interaction on empty caption space and all caption buttons | `Div::window_control_area(WindowControlArea::Drag)` only on the inert flexible spacer and inert padding; Min/Close are 46 × 32 with `WindowControlArea::Min` / `Close` and `Role::Button`; drag works on empty space and every button still clicks; no button is wrapped in a drag area | Pending (Not Run) |
| Win32 system menu | Native interaction | `Alt+Space` and right-click on the drag region open the system menu; the system menu is not displaced by the in-caption `Menu` | Pending (Not Run) |
| Snap Layouts / maximize | Native interaction and message filtering | No Maximize button; `SC_MAXIMIZE` / `SC_SIZE` remain filtered; no snap flyout or top-edge snap from the caption; double-click on the drag region does **not** maximize. If it does, filter `WM_NCLBUTTONDBLCLK` next to `WM_SYSCOMMAND`; fixed size preserved | Pending (Not Run) |
| Minimize behavior | Native interaction | Minimize restores the same fixed bounds; `NATIVE_FRAME_WIDTH/HEIGHT` and frame thickness policy unchanged | Pending (Not Run) |
| Close guard | Native interaction with picker, popup and protected session open | Close uses the single OS path `WM_CLOSE` → `on_window_should_close` → `allow_close`; no second click handler; refusal is observed for each protected state | Pending (Not Run) |
| Menu and accessibility parity | Extended `scripts/check-gpui-uia.ps1` run | UIA exposes `Application menu`, `Minimize window`, `Close window`; every former native-menu command is reachable with unchanged state: New vanilla (`Ctrl+N`), Import (`Ctrl+O`), Close (`Ctrl+W`), Find (`Ctrl+F`), Activity (`F6`), Appearance System/Light/Dark as checked items; `shell_command` stays the only dispatcher and no `Command` variant is added. **Hard stop:** if command parity cannot be proven, the native menu stays and the slice does not merge | Pending (Not Run) |
| High Contrast | Native capture plus sampled contrast | `high_contrast()` remains the single detector; `system_window_colors()` uses `GetSysColor(COLOR_WINDOW)` / `COLOR_WINDOWTEXT`; drawn caption uses those colours; `apply_frame` is inert in drawn mode; ink contrast ≥ 4.5:1 | Pending (Not Run) |
| DPI and frame metrics | `CARBON_FRAME_METRICS=1` log plus native captures at 100 / 150 / 200 % and during a 100 → 150 % monitor move | Compare `window.bounds()` with `window.viewport_size()`; log outer size, viewport size, inferred `frame_thickness`, rendered row height and measured drag width; report only measured reclaim, never an estimate | Pending (Not Run) |
| Contrast on scene backgrounds | Samples from real captures, Light and Dark, `mistral-lagoon` and `hobbit-gorge` | `Menu` and `Min` / `Close` remain legible over bright and dim scenery; deficits are filed to CDESK-111 and no new colour token is introduced | Pending (Not Run) |
| Width sweep | Native captures at 1368 / 1040 / 900 / 620 / 560 / 400 | One row, no wrap, drag width at or above 48 / 32 / 24 respectively, no surface content in the strip | Pending (Not Run) |
| Renderer composition guard | Source diff and native verification | `GPUI_DISABLE_DIRECT_COMPOSITION=1` stays in place until the menu-free caption is proven without the GDI menu; removal requires recorded evidence | Pending (Not Run) |
| Surface preservation | Empty `git diff --stat origin/main -- crates/gpui-launcher/src/home.rs` and owner comparison with `media_1796044716554_a6547474.jpg` | Home composition identical with only the caption strip added above it; Library bar unchanged | Pending (Not Run) |
| Hosted checks | CI on all six hosted targets | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --locked --workspace`, `python design-system/verify_seed.py` and **Desktop CI Gate** green, including the Windows ARM64 hosted target; a native ARM64 walkthrough is recorded as host-gated if no ARM64 host exists | Pending (Not Run) |
| Owner approval | Review record | Owner approves native wide and narrow, Home and Library, Light and Dark, and High Contrast captures | Pending (Not Run) |

## Linux — CDESK-116 (CSD vs SSD fallback, Wayland + X11 drag/resize)

Opt-in, runtime-branched and host-gated. Decoration ownership is negotiated at runtime: Wayland requests `zxdg_toplevel_decoration_v1`, X11 sets `_MOTIF_WM_HINTS` and can silently fall back to Server, and tiling WMs or fullscreen can change it. The caption must re-read `window.window_decorations()` every frame and must never infer CSD from `cfg!`. `WindowControlArea` hit-testing is Windows-only; X11, Wayland and macOS are no-ops, so Linux drag uses `window.start_window_move()`.

| Check | Evidence | Expected result / pass condition | Status |
| --- | --- | --- | --- |
| Runtime decoration branch | Frame-by-frame observation on each evidence tier | `Decorations::Client` selects app-drawn controls; `Decorations::Server` selects none; no compile-time assumption and no stale mode after a compositor change | Pending (Not Run) |
| Client mode (CSD) | AT-SPI run plus native capture | `[Menu] ——— drag ——— [Min][Close]`; trailing reserve 100; `set_client_inset(px(8.))`; app Min/Close present; drag at or above 48 / 32 / 24; one row with no surface content | Pending (Not Run) |
| Server mode (SSD) fallback | AT-SPI absence assertions plus native capture | No app window buttons, no client inset, no duplicate titlebar, no dead controls; AT-SPI asserts `Application menu`, `Minimize window`, `Close window` are **absent** in the SSD run | Pending (Not Run) |
| Wayland negotiation | Native Wayland session record (tier 3) | Negotiated decoration mode is observed and reported as seen; it may resolve to SSD. Only the observed result is claimed; otherwise the tier is reported unverified. X11 evidence is never presented as Wayland qualification | Pending (Not Run) |
| X11 negotiation | Xvfb + Openbox run (tier 1) and compositing-WM run (tier 2) | Tier 1 resolves `Server` with a clean SSD strip; tier 2 resolves `Client` with CSD buttons, `start_window_move` drag and AT-SPI names; tiers are recorded separately | Pending (Not Run) |
| Drag ownership | Native pointer interaction in both modes | `.on_mouse_down(MouseButton::Left, ...)` on the inert spacer calls `start_window_move()` in Client mode only; Server mode leaves dragging to the server titlebar and adds no app drag handler | Pending (Not Run) |
| Resize and frame pinning | Native capture and X11 property inspection | Window stays fixed-size; no resize edges are added; `WM_NORMAL_HINTS` min == max pinning does not double-reserve with CSD borders; `_GTK_FRAME_EXTENTS` is written only in Client mode; no double frame or inset in SSD | Pending (Not Run) |
| Single menu surface | Native interaction and source diff | Library bar's Linux-only `File` / `View` buttons are replaced by the one caption `Menu` (the one allowed content-layer delta); `Alt+F` and `Alt+V` still open `Page::File` and `Page::View`; combined command list carries exactly the Windows commands; items keep `Role::MenuItem` and Up/Down/Tab/Enter/Space/Escape and focus restore still work | Pending (Not Run) |
| Surface preservation | Empty `git diff --stat origin/main -- crates/gpui-launcher/src/home.rs` and owner comparison | Home still renders the `media_1796044716554_a6547474.jpg` composition; the rest of the Library bar is unchanged | Pending (Not Run) |
| Accessibility script | Extended `scripts/check-gpui-atspi.py` run | Presence asserted in the CSD run, absence asserted in the SSD run, and all menu commands reachable by keyboard | Pending (Not Run) |
| Evidence tiers | Verification record | Tier 1 (Xvfb/Openbox, no compositor), tier 2 (X11 compositing WM), tier 3 (native Wayland) and tier 4 (Linux ARM64) reported separately; tier 4 is hosted only unless a native ARM64 host exists | Pending (Not Run) |
| Hosted checks | CI on all six hosted targets | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --locked --workspace`, `python design-system/verify_seed.py` and **Desktop CI Gate** green | Pending (Not Run) |
| Owner approval | Review record | Owner approves CSD and SSD captures **separately** | Pending (Not Run) |

## macOS — CDESK-117 (traffic-light inset, fullscreen, titlebar double-click)

Opt-in and host-gated: without both macOS Intel and Apple Silicon verification the slice must not merge. The caption is a hard 86 px leading band (78 px cluster end + 8 px gap) for the native traffic lights followed by an uninterrupted drag region. Native traffic lights and the global menu bar stay authoritative; no in-window `File` / `View`, no `Menu` button and no app-drawn window controls, because the codebase has no macOS accessibility adapter and drawn buttons would be invisible to VoiceOver. That gap stays open under CDESK-62.

| Check | Evidence | Expected result / pass condition | Status |
| --- | --- | --- | --- |
| Traffic-light inset | Host capture with measured geometry | `CaptionKind::NativeTrafficLights { inset: 86 }` is a hard leading inset; content starts at the measured inset; the brand is never under a traffic light; nothing interactive is placed under the lights and the drag region does not overlap the inset | Pending (Not Run) |
| Transparent titlebar | Host capture and cross-platform diff | `appears_transparent = true` and `traffic_light_position` on macOS only; the starting values `point(px(14.), px(12.))` are measured on host and adjusted from the capture, not treated as verified; every other platform stays byte-identical | Pending (Not Run) |
| Native window controls | Native interaction | Traffic lights remain native and enabled; Close and Minimize work; the green Zoom button stays disabled (`FullScreenNone` plus disabled zoom) and fullscreen stays disabled; native lights are the only window controls | Pending (Not Run) |
| Titlebar double-click | Native interaction | Double-click on the titlebar/drag region does not zoom; no custom double-click handler is added | Pending (Not Run) |
| Drag path | Native interaction and shipped-path record | Drag works; there is no GPUI `start_window_move` or `WindowControlArea` on macOS, so drag comes from the residual native titlebar band unless an AppKit `performWindowDragWithEvent:` bridge is added only because the band proved insufficient on host; the path actually shipped is documented | Pending (Not Run) |
| Menu surface | Native capture | Global menu bar unchanged; no in-window `File` / `View`, no `Menu` button and no surface content in the caption | Pending (Not Run) |
| Accessibility finding | Verification record | VoiceOver exposes only the `NSView`, with no per-control NSAccessibility tree; the finding is recorded explicitly and remains open under CDESK-62, never claimed closed | Pending (Not Run) |
| Width sweep and displays | Host captures at 1368 / 1040 / 900 / 620 / 560 / 400 on 1× and 2× displays, Intel and Apple Silicon | One row, no wrap, drag at or above 48 / 32 / 24 after the 86 px inset | Pending (Not Run) |
| Surface preservation | Host capture plus empty `git diff --stat origin/main -- crates/gpui-launcher/src/home.rs` | Home renders the `media_1796044716554_a6547474.jpg` composition with only the caption strip above it; under `NSFullSizeContentView` the lights sit inside the 40 px strip, so `home.rs` needs no inset and no edit | Pending (Not Run) |
| Host availability | Verification record | If macOS hosts are unavailable, the slice stays unmerged and the record names the exact missing host and the commands a future verifier must run; hosted CI alone is not native qualification | Pending (Not Run) |
| Hosted checks | CI on all six hosted targets | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --locked --workspace`, `python design-system/verify_seed.py` and **Desktop CI Gate** green | Pending (Not Run) |
| Owner approval | Review record | Owner approves captures from both Intel and Apple Silicon | Pending (Not Run) |

## Out of scope for these matrices

These matrices do not qualify the command palette (CDESK-60/33), the colour system (CDESK-111), the macOS accessibility adapter (CDESK-62), release/packaging, or any instance, world, account or storage behavior. They add no in-caption `Find`, `New`, task dot or context label. They do not change the design seed, lockfiles, window bounds policy or the Home hero and Library surface headers.

## Verification of this document

- Documentation only: one file added under `docs/discovery/`; no Rust, lockfile, `home.rs`, window-option or other documentation file is touched.
- No Cargo command was run for this packet. No native Windows, X11, Wayland or macOS session, accessibility script, capture or owner review was run; every matrix row remains `Pending (Not Run)`.
- Jira state for CDESK-114..117 was read live from `jira-carbonpanel` while authoring; that reading is provenance for the gate note only, not native evidence.
