<!-- SPDX-License-Identifier: MPL-2.0 -->

# Theme contrast and icon parity contract

Status: docs-only acceptance contract for CDESK-90 and CDESK-91. Both stories are
recorded as Done on the Desktop board, with owner verification captured on
[merged PR 18](https://github.com/carbon-mine/carbon-desktop/pull/18)
(`cdc8d61d`, settings hierarchy, named/rounded Play icon, 360 px version chooser,
light and dark themes) and
[merged PR 17](https://github.com/carbon-mine/carbon-desktop/pull/17)
(`6c9db965`, GPUI as the sole delivery target behind the six-target gate). This
document defines the *contract* those changes must keep. It does not reopen the
stories, claim native parity, or close the separate rendering qualification in
CDESK-62. This change adds no Rust, lockfile, implementation, or other doc
content and runs no Cargo command.

## Scope and non-goals

- GPUI is the sole active frontend and CI delivery target (CDESK-91). The former
  Svelte/Tauri shell is a historical visual reference only; it is not an active
  parity target or verification surface.
- The contract covers the launcher shell, Settings, Library, Play control,
  instance artwork, native pickers/popups, dialogs, menus and Activity strip in
  light, dark, System and OS high-contrast appearances, at normal and narrow
  widths and at fractional display scaling.
- No production UI change, no asset replacement, no pack/theme adoption and no
  release are authorized here. Appearance-pack and third-party artwork work
  stays under the separate owner hold recorded in
  [appearance packs](../design/appearance-packs.md).
- A recorded `Pending (Not Run)` cell is neither a pass nor a failure. It means
  this contract has no observed result for that combination yet.

## Verified anchors

| Anchor | Why it matters |
| --- | --- |
| [Design system](../../design-system/README.md) | Light/dark token roles, `data-carbon-theme`, System following the OS while selected, per-surface pair rules, brand SVG light/dark use, focus clearance, shared GPUI SVG icon set and instance-icon behavior. |
| [WCAG 2.2 targets and measurements](../design/README.md#wcag-22-targets-and-measurements) | Sketch contrast computations made with WCAG relative luminance in Edge 158.0.4370.33. These are web-sketch values, not GPUI native evidence. |
| [GPUI rendering clarity](gpui-rendering-clarity.md) | Source-level differences and the paired native review protocol for text, control artwork, scaling and OS high contrast. |
| [GPUI accessibility](../gpui-accessibility.md) | UIA/AT-SPI exposure and the explicit note that high-contrast behavior remains open. |
| [Appearance packs](../design/appearance-packs.md) | Stable built-in icon IDs/fallback, local offline asset rules and the legibility/high-contrast constraints for any future appearance work. |
| `crates/gpui-launcher/src/theme.rs`, `crates/gpui-launcher/src/icons.rs`, `crates/profiles/src/icons.rs` | Native palette and icon selection implementation surfaces named in the existing reviews; changed only by a separate approved implementation PR. |
| CDESK-90 / CDESK-91 (Desktop project, read live) | Source of the review scope, the six-target gate, and the retained native UI review requirement. |

## Theme-aware icon and asset parity

| ID | Acceptance requirement | Automated unit/palette check | Owner / native qualification |
| --- | --- | --- | --- |
| IP-1 | Light brand SVG on dark surfaces and dark brand SVG on light ones. Original proportions and opening are preserved; adjacent wordmark text supplies the accessible name when the SVG is decorative. | Asset-selection unit: resolved theme → expected brand SVG for each surface. | `Pending (Not Run)` — owner visual review in light and dark. |
| IP-2 | The 16 built-in instance icons show the same colored artwork in light and dark. Built-in IDs stay stable; a missing or newer ID falls back to the automatic icon while preserving the stored preference. No implicit profile metadata rewrite. | Unit: ID→asset table, empty/missing-ID fallback, preference retained. | `Pending (Not Run)` — owner review in Library, detail header and native picker. |
| IP-3 | Command glyphs use the shared GPUI SVG set: 16-unit grid, rounded stroke ends and joins, softly rounded filled Play silhouette, shell foreground color. Every icon-bearing control has visible text or an accessible control name. | Unit: icon inventory/grid metadata and named-control assertions. | `Pending (Not Run)` — review beside existing controls at actual size and fractional scale. |
| IP-4 | System selection resolves the OS preference and follows changes while selected; a theme change repaints text, control boundaries, focus, dialogs and icons together, with no stale light asset on a dark surface. | Unit: theme-resolution state transitions and asset-pair assertions. | `Pending (Not Run)` — native OS preference change on each supported desktop. |
| IP-5 | In OS high contrast or forced colors, text, control boundaries, focus and icons remain visible. App-drawn fills must not override the system palette into invisibility; platform-native controls use the platform provider. | No numeric palette assertion; system palette governs. | `Pending (Not Run)` — native OS high-contrast qualification. |
| IP-6 | Provenance, license and source credit for inherited brand art and instance icons are preserved. No Microsoft font file is bundled; portable fallback paths remain for non-Windows systems. Include only reviewed, synthetic or deliberately selected screenshots in evidence. | Unit: asset/notice inventory and absence checks for bundled font files. | `Pending (Not Run)` — owner review of captured evidence before it is stored. |

Parity surfaces for IP-1 through IP-4 are the Library list, instance detail header,
Settings hierarchy and rows, the named Play control, the compact version
picker/popup at 360 px, dialogs and menus, and the Activity strip. Compare light,
dark and System at normal and narrow widths and at 100%, 125% and 150% scaling,
following the paired-review protocol in
[GPUI rendering clarity](gpui-rendering-clarity.md). Owner judgment decides
legibility; bounding boxes and pixel crops only locate differences.

## WCAG contrast ratios

The numeric targets below apply to the app-drawn light and dark palettes. An OS
high-contrast palette is governed by the platform, so it is qualified visually
rather than against these fixed numbers.

| Criterion | Numeric acceptance target | Status |
| --- | --- | --- |
| 1.4.3 Contrast (Minimum), normal text | ≥ 4.5:1 against the adjacent surface | Recorded in the web sketch only; GPUI native `Pending (Not Run)` |
| 1.4.3 Contrast (Minimum), large text (≥ 18 pt or ≥ 14 pt bold) | ≥ 3:1 against the adjacent surface | Recorded in the web sketch only; GPUI native `Pending (Not Run)` |
| 1.4.11 Non-text Contrast, control boundary, focus and meaningful graphic | ≥ 3:1 against adjacent colors | Recorded in the web sketch only; GPUI native `Pending (Not Run)` |
| 1.4.1 Use of Color | Status is also named in text, never conveyed by color alone | Unit/state-label test in the sketch; GPUI native `Pending (Not Run)` |
| OS high contrast / forced colors | No palette-specific ratio; nothing essential is lost against the system palette | `Pending (Not Run)` — native OS qualification |

Recorded sketch measurements, recomputed with WCAG relative luminance on the
inherited tokens and documented in
[the design review](../design/README.md#wcag-22-targets-and-measurements):
body text 18.10:1 light and 16.45:1 dark; muted text on card 7.10:1 and 6.36:1;
white primary button label 5.00:1 in both; ready/running/interrupted/default
tags 5.94:1 through 8.75:1; input border on card 4.31:1 light and 3.68:1 dark;
focus ring on card 4.55:1 and 15.13:1. The known weak pairs are the dark primary
fill on a dark popover at 2.31:1 and the default input border on that surface at
2.81:1; the sketch uses a foreground-colored dialog control boundary there. These
values are inputs to the unit/palette check, **not** evidence that the GPUI
native palette meets the same ratios. GPUI tokens must be measured from their own
resolved values for light, dark and System before any native cell is marked as
run, and the weak-pair treatment must be rechecked in each native popup.

## Focus-ring visibility acceptance criteria

| ID | Criterion | Verification |
| --- | --- | --- |
| FR-1 | Every focused control has a visible outline that encloses it or matches the platform focus convention, in light, dark, System and OS high contrast. | Unit: focus style present for each control role. Owner visual: `Pending (Not Run)`. |
| FR-2 | The outline has ≥ 3:1 contrast against the adjacent surface (WCAG 1.4.11). The sketch values 4.55:1 light and 15.13:1 dark are not native evidence; the GPUI palette must be measured. | Unit/palette: required after GPUI token values are fixed. Native: `Pending (Not Run)`. |
| FR-3 | The ring keeps visible clearance around its control inside scroll regions and is not clipped by the header, Activity strip or scroll edge (WCAG 2.4.11). | Owner visual on native builds: `Pending (Not Run)`. |
| FR-4 | Focus is distinct from selection and hover: selection uses the accent rail, hover/press a subtle fill, and focus a semantic outline. A low-alpha halo alone does not satisfy FR-1. | Unit: state-style assertions. Owner visual: `Pending (Not Run)`. |
| FR-5 | Keyboard traversal covers the Settings hierarchy, the named/rounded Play control and the compact version picker at normal and narrow widths; focus lands on the next valid control or the instance heading when an opener is removed, and Escape returns to the same launcher. | Scripted keyboard check plus owner review; native result `Pending (Not Run)` for this contract. |
| FR-6 | Focus and visible bounds are exposed through UIA on Windows and AT-SPI on Linux, with a text/accessible name for icon-bearing controls (CDESK-91 retains native UI review). | Provider assertions exist in the native scripts; speech and high-contrast walkthrough `Pending (Not Run)`. |

## Verification split: what is tested versus what is qualified

Automatable, deterministic checks (`Unit/Palette test`):

- Token-pair contrast computation from the resolved palette using WCAG relative
  luminance, with the numeric thresholds above and the weak-pair cases
  explicitly reported.
- Theme→asset selection, icon inventory/grid and stable-ID fallback, decorative
  versus named icon treatment, and status text labels.
- Focus-style presence, distinctness from selection/hover, and named-control
  assertions. These run without the owner, a native OS palette or a screen
  reader.

Human and platform qualification (`Pending (Not Run)` until recorded):

- **Owner visual parity:** light, dark and System at normal/narrow widths and
  100%/125%/150% scaling on the native GPUI app, for every parity surface above.
  Reader judgment, not a bounding box, decides legibility (CDESK-90).
- **Native OS high-contrast qualification:** Windows High Contrast/Contrast
  Themes, a representative Linux high-contrast theme and macOS increased
  contrast, with forced colors enabled where the platform exposes them. No
  app-drawn color may make text, boundaries, focus or icons disappear.
- **Assistive-technology walkthrough:** Narrator/NVDA on Windows and Orca on a
  native Linux desktop, including focus return after a picker or dialog and
  announcement of one meaningful phase change at a time (CDESK-91).

Record each observation with the date, build commit and dirty state, OS/build,
compositor/display session, theme and scaling, exact steps, expected and
observed outcomes, and the evidence location. Keep captures containing personal
libraries, saves, credentials or machine configuration out of source control;
use synthetic fixtures and deliberately selected, reviewed screenshots only.
Distinguish automated tests, WSL/headless checks, and native gameplay when
reporting support. Until an owner records those results, the corresponding
cells stay `Pending (Not Run)` even though CDESK-90 and CDESK-91 are Done.

## Contract acceptance

- Theme-aware icon/asset parity, contrast thresholds and focus visibility are
  stated as testable requirements for both stories.
- Unit/palette checks are separated from `Pending (Not Run)` owner visual parity
  and native OS high-contrast qualification; no unrun result is claimed as a
  pass.
- The GPUI-only delivery boundary and the retained native UI review requirement
  are preserved, with no code, lockfile or release change in this PR.
