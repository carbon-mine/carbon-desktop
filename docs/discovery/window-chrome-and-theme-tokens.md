<!-- SPDX-License-Identifier: MPL-2.0 -->

# Window chrome and theme token acceptance contract (CDESK-84, CDESK-85, CDESK-89)

This is a **docs-only contract**. It defines what must be true of the user-visible
surfaces owned by three discovery stories and how that evidence may be recorded.
It changes no Rust code, tokens, lockfiles or application behavior, and it ran no
builds or tests in this PR. Passing a unit or palette check is necessary but is
**not** visual-parity evidence; the human and native checks at the end of this
document remain Pending (Not Run) until an owner records them.

The three stories own data and service contracts that are separate from this
visual contract:

| Story | Data contract (Jira) | User-visible surface in scope here |
| --- | --- | --- |
| [CDESK-84](https://carbonpanel.atlassian.net/browse/CDESK-84) | Persist a confirmed world visit per instance; a client-reported record is a preference, never authorization. | Library world-preview card, last-confirmed/empty state, native icon picker, destination controls. |
| [CDESK-85](https://carbonpanel.atlassian.net/browse/CDESK-85) | Read qualified offline map tiles, namespaced by instance/world/dimension; cache time never selects a world. | Read-only map-result presentation on the preview surface, including partial coverage and unobserved state. |
| [CDESK-89](https://carbonpanel.atlassian.net/browse/CDESK-89) | Authenticated self-profile by account ID; drop stale completions on switch/sign-out; read-only. | My Profile panel (name, canonical copyable UUID, bust viewer), signed-out sign-in entry point, switch behavior. |

"Window-chrome parity" in this document means parity with the platform window
decorations and the saved Carbon visual direction. GPUI is the sole active
frontend; the former Svelte/Tauri shell is a historical visual reference only,
so no Tauri↔GPUI parity claim is made here.

Sources: [design system guide](../../design-system/README.md), inherited
[tokens.css](../../design-system/inherited/tokens.css),
[M0 contrast and review record](../design/README.md),
[GPUI workspace](../design/gpui-workspace.md), and
[ADR 0001](../adr/0001-desktop-boundaries.md). Jira descriptions and comments
were read live for this contract; historical PR/test claims in those comments
are attributed, not re-run here.

## 1. Light/dark surface token contract

The root defaults to light. Set `data-carbon-theme="light"` or
`data-carbon-theme="dark"` on the root; for System, resolve the OS preference
and follow changes while System is selected. Apply one palette to the whole
window in a single commit — do not mix light tokens on a dark surface or carry a
stale palette across a theme change.

| Role | Light | Dark | Foreground pair | Foreground contrast (computed) |
| --- | --- | --- | --- | --- |
| Window/app surface `--background` / `--foreground` | `#ffffff` | `#161616` | `--foreground` | 18.10:1 light / 16.45:1 dark |
| Card `--card` / `--card-foreground` | `#f4f4f4` | `#262626` | `--card-foreground` | 16.45:1 / 13.76:1 |
| Popup `--popover` / `--popover-foreground` | `#ffffff` | `#393939` | `--popover-foreground` | 18.10:1 / 10.50:1 |
| Muted text `--muted` / `--muted-foreground` | `#f4f4f4` / `#525252` | `#262626` / `#a8a8a8` | `--muted-foreground` | 7.10:1 / 6.36:1 |
| Secondary control `--secondary` / `--secondary-foreground` | `#e0e0e0` / `#161616` | `#393939` / `#f4f4f4` | `--secondary-foreground` | 13.71:1 / 10.50:1 |
| Primary action `--primary` / `--primary-foreground` | `#0f62fe` / `#ffffff` | `#0f62fe` / `#ffffff` | `--primary-foreground` | 5.00:1 / 5.00:1 |
| Control boundary `--input` on `--background` | `#737373` | `#7d7d7d` | n/a (non-text) | 4.74:1 / 4.40:1 |
| Focus `--ring` | `#0f62fe` | `#ffffff` | n/a (non-text) | see §3 |

Ratios above are computed from the pinned token hex values with WCAG relative
luminance; they describe the palette, **not** a rendered measurement of a native
window. The already-recorded sketch measurements in
[`docs/design/README.md`](../design/README.md) are the visual reference.

Required token behavior for all three surfaces:

1. Use `--background`, `--card` and `--popover` for their named surface roles,
   always with the paired foreground role for text. Never hard-code a dark
   literal for a dialog header/footer or for one theme.
2. Use `--input` for meaningful control boundaries, and check it against the
   **actual adjacent surface**, not against the token's nominal base. Use a
   foreground-colored dialog control boundary where `--input` is too weak
   (see §3).
3. Use tag foreground/background pairs **and** an explicit text label for every
   state (unobserved, preparing, unsupported, unreadable, drawable, running,
   interrupted). Color alone never carries state.
4. Keep the inherited square geometry (`--radius: 0`), the 32/40/48/64 px
   control sizes with 40 px as the starting point, spacing from the tokens, a
   visible border for structure, and `--carbon-shadow-overlay` only for a
   modal. Motion stays proportional and honors reduced motion.
5. Use the light brand SVG against dark surfaces and the dark SVG against light
   ones, at original proportions, with empty alt when adjacent wordmark text
   already names the app.
6. In GPUI, these roles are provided by the built-in theme tokens in
   `crates/gpui-launcher/src/theme.rs`; appearance changes must preserve shell
   and settings legibility, focus visibility and Carbon identity. Custom
   semantic accent overrides stay deferred because of contrast and identity
   risk ([appearance packs](../design/appearance-packs.md)).

## 2. Modal/popup layering

Fixed layer order, lowest to highest:

1. **Base** — `--background` with `--foreground` (window body, Library,
   Activity, My Profile panel).
2. **Card** — `--card`/`--card-foreground` for grouped content such as the
   world-preview card and its destination/status rows.
3. **Popup** — `--popover`/`--popover-foreground` for owned overlays such as a
   map-result popup or a small menu.
4. **Modal** — a scrim over the base, then a named dialog on `--popover` with
   `--carbon-shadow-overlay`. The scrim dims the window but does not change the
   palette of the dialog.
5. **Native** — OS file pickers, sign-in browser and platform dialogs sit above
   owned app layers at the app boundary and use the OS theme, not a webview
   imitation.

Acceptance criteria for a layer:

- The surface uses its assigned token pair; no layer inherits a hard-coded
  literal from a different theme. A popup on a card reads as a popup, not as a
  second card with the same fill.
- A modal has one scrim and `--carbon-shadow-overlay`; a non-modal popup has no
  scrim and does not take `--carbon-shadow-overlay`. Stacking is stable at
  narrow width and 200% layout, with no inverted or doubled shadow.
- The dialog is named. Initial focus is on the safe action, or on the heading
  for a long review. Escape and Cancel return to the invoking control. If the
  opener is removed by applying the action, focus moves to the next valid
  control. Focus is not obscured at scroll edges and the focus ring has visible
  clearance from its control.
- Theme changes while a layer is open repaint every layer, including the
  scrim and native-adjacent controls, without losing focus or selection state.
- Forced colors and reduced motion are honored; no layer relies on animation
  alone to appear.

Ticket-specific layer checks: CDESK-84/85 verify the preview card, the
unobserved/empty state and any owned popup in both palettes, and the native
icon picker in light and dark appearance. CDESK-89 verifies the My Profile
panel in both palettes, the signed-out sign-in entry point and the distinct
"unavailable sign-in" / "unavailable registration" states; a switch updates
only My Profile and leaves Player Lookup on its independent result.

## 3. Contrast bounds

Bounds follow [WCAG 2.2](https://www.w3.org/TR/WCAG22/) and the M0 record:

| Criterion | Bound | Token pairs to check / recorded reference |
| --- | --- | --- |
| 1.4.3 Contrast (Minimum) | ≥ 4.5:1 for normal text, ≥ 3:1 for large text. | Body 18.10:1 light / 16.45:1 dark; muted on card 7.10:1 / 6.36:1; primary button label 5.00:1 in both. |
| 1.4.11 Non-text Contrast | ≥ 3:1 for UI component boundaries and meaningful graphics against adjacent colors. | Input border on card 4.31:1 light / 3.68:1 dark; focus ring on card 4.55:1 / 15.13:1. |
| 1.4.11 known exceptions | Do not ship the weak pair; use a foreground-colored boundary. | Dark primary fill on dark popover is 2.31:1 and the default input border on that surface is 2.81:1. Both the sketch and the review app use a foreground-colored dialog control boundary. |
| 1.4.1 Use of Color | State conveyed by label, not hue alone. | Tag pairs plus explicit state labels (§1). |
| 2.4.7 / 2.4.11 Focus Visible / Not Obscured | Visible focus with clearance from its control at every scroll edge. | `--ring` in both palettes; verified in a packaged native window, not only in the sketch. |
| 2.5.8 Target Size (Minimum) | ≥ 24×24 CSS px; Carbon baseline is 40 px. | Compact activity buttons and native controls need the packaged check. |
| 1.4.10 Reflow | No horizontal overflow at 320 px preview width in either theme. | Sketch checked wide/560/320 px; native zoom and long translation remain pending. |

Rules: measure each pair against the surface it actually touches, including
scrim-modified backgrounds and popup-on-card combinations; never infer a pass
from a token name. If a pair falls below its bound, change the boundary or
foreground role rather than accepting "close enough." Record the computed
ratio and the rendered observation separately — a computed pass does not close
the native observation.

## 4. Per-ticket acceptance mapping

| Story | Automated / palette checks (these can be run in CI) | Owner visual parity — Pending (Not Run) | Native OS theme qualification — Pending (Not Run) |
| --- | --- | --- | --- |
| CDESK-84 | Confirm last-record/empty rendering is token-driven; preview rows use card foreground; tag label present; computed text pairs meet §3. Jira comments record three synthetic regression scenarios (per-instance identity, dimensions/revisits, stale completions, passive selection) and a native Library fallback; those are historical claims, not re-run here. | Light/dark side-by-side of preview card, unobserved state and destination controls; focus/pointer behavior of the native icon picker; modal return path; narrow and 200% layout; forced colors. | Real confirmed-entry evidence in singleplayer and multiplayer on qualified versions/loaders; native picker appearance following Windows/macOS/Linux System theme changes while the app runs. |
| CDESK-85 | Partial coverage stays transparent; absent/corrupt tiles show the honest unobserved/unreadable state with a label; map popup uses popover tokens; bounded decode never renders unverified terrain; computed pairs meet §3. Jira comments record a read-only synthetic probe and synthetic fixture matrices; production permission-cleared tiles remain outstanding. | Light/dark popup over card; landmark legibility at 100%/200%; transparent coverage over both palettes; no cache-time selection surfaced as a visual "latest" cue. | Real permission-cleared JourneyMap tiles in singleplayer and multiplayer, negative coordinates and dimension identity, network unavailable and input hashes unchanged; OS theme follow on packaged builds. |
| CDESK-89 | Name/canonical UUID/copy action rendered with foreground tokens; bust viewer static fallback; signed-out CTA and distinct unavailable states use explicit labels; stale completion drop is a service test, not a visual pass. Jira comments record twelve Rust tests, a Windows fixture study and six hosted CI jobs on draft PR 21; those are historical claims, not re-run here. | Light/dark My Profile panel; switch updates only My Profile; keyboard rotate/reset; copy is an explicit action; no idle redraw; focus and label readability in both palettes. | Entitled account with the Carbon-approved app and authenticated `GET /minecraft/profile`; sign-in/registration-unavailable messaging where applicable in both desktop editions; native browser/sign-in flow and OS theme follow. |

## 5. Evidence boundary — explicit status

**Run / automatable here (unit and palette).** Token hex and pair arithmetic,
static rendering rules, synthetic fixtures and renderer theme regression are
the only checks that can close in CI. This docs PR ran none of them; it only
states the contract. A palette check proves the declared pair, not that a
native window used it.

**Pending (Not Run) — owner visual parity.** Human review in both palettes of
every surface in §4: layer assignment, scrim/shadow, initial focus, Escape and
opener restore, scroll-edge focus clearance, tag labels, narrow/200% layout,
forced colors and reduced motion. No capture or review verdict exists in this
PR.

**Pending (Not Run) — native OS theme qualification.** Packaged Windows,
macOS and Linux checks with platform decorations, native pickers/dialogs,
System preference resolved and changed while running, and Narrator/NVDA/Orca
where relevant. Live qualified game-entry output, permission-cleared map tiles
and an entitled self-profile are owner-gated with authorized private data
outside CI. WSL filesystem checks are not native theme evidence; synthetic
images qualify only a prototype.

Record each outcome with: issue key, build SHA, OS/build and desktop session,
theme source (Light/Dark/System), scaling, window size, the exact steps and
expected/observed result, and the capture or log reference. Keep credentials,
player saves and private evidence out of Git. Until such a record exists, the
visual and native rows above stay **Pending (Not Run)** regardless of unit or
palette results.
