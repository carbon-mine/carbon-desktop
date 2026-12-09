# Scaling, theme, localization and screen-reader qualification

This document records the residual qualification matrix for `CDESK-62` after the slices already merged to `main`. It is documentation only: it does not change the app, tests, build, or any other document. Its job is to replace loose "wider scope" wording with exact rows, evidence fields, and a clear distinction between work that is already covered and work that is still `Pending (Not Run)`.

Base for this matrix: `origin/main` `03bef54` (CDESK-45 portable export contract). The plan and anchors come from `CDESK-62` comment `13202`; merged evidence comes from comments `12484`, `12525`, `12543`, `12990`, `13008`, `13017`, `13071`, `13074`, `13080`, and `13090`.

## 1. Scope and status vocabulary

- **Covered** - a native or hosted run exists and is cited with its SHA, PR, or document.
- **Partial** - some automatable or single-scale evidence exists, but the full matrix cell has not been run.
- **Pending (Not Run)** - no run exists for that cell. This is the default for every hardware-gated cell until evidence is recorded.
- **Not applicable** - the cell is outside the current product or platform scope.

Rules carried from `CDESK-62`:

- No redesign of the visual language and no new feature surface.
- No re-litigation of merged slices, including the `ScrollPattern` decision recorded in comment `13090`.
- No accessibility compliance claim from automation alone. A green hosted or virtual CI run is build, test, and lint evidence only.
- Hosted or virtual runs never replace physical hardware/provider qualification.
- Disposable synthetic fixture libraries only. No account, real save, personal data, licensed media, or game process in captures.

## 2. Verified anchors

These are the code and document locations the matrix and future fixes should cite. Line ranges were verified against the checkout at `03bef54`.

| Anchor | Location | What it supports |
| --- | --- | --- |
| Accessibility action set and frame publishing | `crates/gpui-launcher/src/accessibility.rs:401-460` | `frame(blocked)`, `within_scroller`, and the action set including `ScrollIntoView`. |
| Linux action filter | `crates/gpui-launcher/src/accessibility.rs:147` | The filter that also gates `ScrollIntoView` on Linux. |
| Theme preference and palette application | `crates/gpui-launcher/src/theme.rs` | `Preference::System/Light/Dark` and `Palette::read`/`Palette::apply`. |
| Windows DWM, caption text, dark mode, high contrast | `crates/gpui-launcher/src/shell/windows.rs` | `apply_frame`, `high_contrast`, and caption color handling. |
| DPI-aware work area and Linux scaling recovery | `crates/gpui-launcher/src/shell/work_area.rs` | Windows per-monitor DPI, X11 scale recovery, Wayland fallback. |
| Verification scripts and open items | `docs/gpui-accessibility.md:9-34` | UIA/AT-SPI scripts, shipped behavior, and the open-items list. |
| Fixed window sizing | `docs/gpui.md:7-15` | 1368x808 preferred layout, 1368x788 client at 96 DPI. |
| Native/manual verification boundary | `docs/ci.md:28` | Native play, OS credential stores, and interactive accessibility require their own verification. |
| Automation inputs | `scripts/check-gpui-uia.ps1`, `scripts/check-gpui-atspi.py`, `scripts/check-gpui-startup.py` | Disposable-library provider and startup checks. |

## 3. Already qualified (not re-run here)

These slices are merged and evidenced. They are listed so the residual matrix does not re-plan them.

| Slice | Evidence | Status |
| --- | --- | --- |
| Native progress meter | `CDESK-62` comments `12525`, `12543`; PR #12 | Covered |
| Home world/instance card accessibility text and metadata | Comments `13008`, `13017`, `13071`, `13074`; PR #68 (`f45ccff`) | Covered |
| Library row scroll items (`Action::ScrollIntoView`) | Comment `13090`; PR #71 (`69dc583`) | Covered |
| Mixed-DPI move at 175% (100% primary, 175% secondary) | Comment `13080`; PR #69 (`822f40b`) | Covered |
| Windows UIA provider smoke (100-row disposable library) | `docs/gpui-accessibility.md`; `scripts/check-gpui-uia.ps1` | Covered (hosted) |
| Linux AT-SPI action walkthrough (WSL X11) | `docs/gpui-accessibility.md`, `docs/gpui.md` | Covered (virtual) |
| Orca announcements on the focus-fixed Linux build | `docs/gpui-accessibility.md` line 32 (`0e4a458`) | Partial (single build) |

## 4. Display scale and DPI matrix

| Cell | Host | Expected evidence | Status |
| --- | --- | --- | --- |
| 100% single display (96 DPI) baseline geometry | Windows x64 | 1368x788 client, no overflow | Covered (comment `13080` baseline; `docs/gpui.md`) |
| 125% single display | Windows x64 | No clipping or overlap in Library, Settings, popups; scaled geometry recorded | Pending (Not Run) |
| 150% single display | Windows x64 | Same as above | Pending (Not Run) |
| 175% single display | Windows x64 | Geometry and node containment at 175% | Covered (175% geometry recorded in the mixed-DPI run, comment `13080`) |
| 200% single display | Windows x64 | No clipping or overlap; scaled geometry | Pending (Not Run) |
| Real 200% clamp on a 1440p primary | Windows x64 | Window remains within the clamp; no overflow | Pending (Not Run) (only a 200%-equivalent logical view was exercised in comment `13080`) |
| 200%-equivalent 1250x624 logical view | Windows x64 | No overflow at both scales | Covered (comment `13080`) |
| Mixed-DPI move 100% to 175% and back (3 round trips) | Windows x64 | Fixed size stays 1384x847 / 2422x1482 outer; no growth | Covered (comment `13080`) |
| Dark and light at both scales during the move | Windows x64 | Zero UIA nodes outside the window at either scale | Covered (comment `13080`) |
| Wide/compact/narrow widths 1200/560/320 | Windows x64 | No overflow; 115 compact vs 140 wide nodes | Covered (comment `13080`) |
| Linux X11 at 96 and 144 DPI | Linux x64 (WSL) | 125 AT-SPI nodes, action walkthrough | Covered (`docs/gpui.md`) |
| Linux X11 integer scales 125/150/200 | Linux x64 native | Separate run with compositor and DPI details | Pending (Not Run) |
| Linux Wayland scaling | Linux native Wayland | Separate record; never inferred from X11 | Pending (Not Run) |
| macOS Retina or mixed-DPI | macOS (if in scope) | Separate record | Pending (Not Run) |

## 5. Theme and contrast matrix

| Cell | Host | Expected evidence | Status |
| --- | --- | --- | --- |
| System theme | Windows x64 | Follows `WindowAppearance`; captions follow selection | Partial (code path in `theme.rs` and `shell/windows.rs`; light/dark captures exist) |
| Light theme | Windows x64 | Captures and keyboard/focus review | Partial (captures exist; full matrix cell not recorded) |
| Dark theme | Windows x64 | Captures and keyboard/focus review | Partial (captures exist; full matrix cell not recorded) |
| Windows High Contrast / forced colors | Windows x64 | Focus ring, labels, and state text verified; no decorative-color-only dependence | Pending (Not Run) |
| Linux forced colors / high contrast | Linux native | Separate record | Pending (Not Run) |
| Live theme switching (System/Light/Dark) | Windows x64 | Menu and caption update without restart | Partial (code path exists; full run not recorded) |

Notes:

- `shell/windows.rs` detects high contrast with `SPI_GETHIGHCONTRAST` and uses `DWMWA_COLOR_DEFAULT` for caption colors in that case, while `theme.rs` still applies the System/Light/Dark palette. Whether that combination preserves focus rings, labels, and state text under forced colors is unverified.
- High contrast must not depend on decorative colour alone. Verify focus ring, labels, and state text explicitly.

## 6. Screen-reader journey matrix

### Windows (Narrator)

| Cell | Expected evidence | Status |
| --- | --- | --- |
| Initial UIA tree and search focus/value | 122 descendants initially; search focus and value changes | Covered (`docs/gpui-accessibility.md`) |
| Filter and select instance 099 | Instance 099 selected | Covered (`docs/gpui-accessibility.md`) |
| Open Create window, validation, save, persisted record | Validation alert, save, one disposable profile | Covered (`docs/gpui-accessibility.md`) |
| Home world card eyebrow, title, metadata, actions | Title as heading; metadata as text node | Covered (comment `13074`, PR #68) |
| Library row scroll into view | `ScrollItemPattern` present; `ScrollIntoView` moves row | Covered (comment `13090`, PR #71) |
| Full Narrator speech journey (focus order, announcements, state text) | Physical Windows session; speech output recorded | Pending (Not Run) |
| Narrow/wide/scaled popup journeys | Separate runs at 560/320 widths and scaled DPI | Pending (Not Run) |

### Linux (Orca)

| Cell | Expected evidence | Status |
| --- | --- | --- |
| X11 selected library row announcement | Orca announces selected row | Partial (comment 32 of `docs/gpui-accessibility.md`, build `0e4a458`) |
| X11 search field announcement | Orca announces search field | Partial (same as above) |
| X11 focused Minecraft version choice announcement | Orca announces `26.3` choice | Partial (same as above) |
| X11 full Orca journey (Library, Settings, popups) | Physical or qualified X11 session; speech output recorded | Pending (Not Run) |
| X11 scroll item announcements | AT-SPI `ScrollTo` reaches the shared route | Partial (code path in comment `13090`; native Orca run not recorded) |
| Wayland full Orca journey | Separate Wayland record | Pending (Not Run) |

### macOS (VoiceOver)

| Cell | Expected evidence | Status |
| --- | --- | --- |
| VoiceOver journey, if macOS is in scope | Physical macOS session | Pending (Not Run) |

## 7. Localization matrix

No localization framework or translated string catalog is present in `crates/gpui-launcher`; user-facing strings are English literals. That is a baseline observation, not a qualification result.

| Cell | Expected evidence | Status |
| --- | --- | --- |
| English source strings | Baseline | Covered (source) |
| Localized UI strings / locale switching | Locale selection and translated surfaces | Pending (Not Run) |
| Right-to-left / bidirectional layout | Mirrored layout and focus order | Pending (Not Run) |
| Date, number, and measurement formatting | Locale-correct formatting | Pending (Not Run) |
| Screen-reader announcements in a non-English locale | Narrator/Orca output in that locale | Pending (Not Run) |

## 8. Layout surface matrix

| Surface | 100% | 125% | 150% | 175% | 200% | Narrow (560/320) |
| --- | --- | --- | --- | --- | --- | --- |
| Library | Covered (baseline) | Pending (Not Run) | Pending (Not Run) | Covered (comment `13080`) | Pending (Not Run) | Covered (comment `13080`) |
| Settings | Partial (hosted smoke) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| Popups and dialogs | Partial (hosted smoke) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| Home world card | Covered (comment `13074`) | Pending (Not Run) | Pending (Not Run) | Covered (comment `13080`) | Pending (Not Run) | Covered (comment `13080`) |

## 9. Keyboard and focus matrix

| Cell | Expected evidence | Status |
| --- | --- | --- |
| Focus visible in light and dark | Focus ring visible on keyboard navigation | Partial (existing walkthroughs and focus ring code) |
| Focus order correct in Library and Settings | Tab/arrow order matches visual order | Partial (hosted UIA/AT-SPI scripts) |
| Focus restored after dialog close | Owner focus returns; actions re-enabled | Covered (blocking dialog behavior in `accessibility.rs`) |
| Keyboard-only operation of disclosures and folders | Enter/Space, arrows, F2, Ctrl+Up/Down | Partial (documented in `docs/gpui.md`; full run pending) |
| Focus survival across scale/theme changes | Focus stays on the same control | Pending (Not Run) |

## 10. Packaging matrix

| Cell | Expected evidence | Status |
| --- | --- | --- |
| Installer plumbing smoke | Silent install, launch, close, uninstall on a disposable directory | Covered (unsigned local NSIS artifact, `docs/gpui.md`) |
| Packaged artifact at 100% | Accessibility tree and layout on the installed build | Pending (Not Run) |
| Packaged artifact at 125/150/175/200% | Scaling on the installed build | Pending (Not Run) |
| Packaged artifact under Narrator/Orca | Screen-reader journey on the installed build | Pending (Not Run) |
| Packaged artifact high contrast | Forced-color behavior on the installed build | Pending (Not Run) |

This overlaps `CDESK-75`. The installer smoke is not a substitute for these cells.

## 11. Preserved decision: `ScrollPattern` on the Library container

This decision from `CDESK-62` comment `13090` is preserved and must not be re-litigated by this matrix.

- The `Local instances` container does not expose a UIA `ScrollPattern`. `accesskit_windows` 0.35.2 implements only `UIA_ScrollItemPatternId` from `Action::ScrollIntoView`; it has no UIA `ScrollPattern` provider.
- The supported mechanism is row-level scroll items: `Semantic::within_scroller` advertises `Action::ScrollIntoView` and routes it to a minimal reveal scroll.
- The delta math is shared with the existing focus reveal (`reveal_delta`) and is unit tested.
- Library rows and dialog target rows use `.within_scroller(&self.library_scroll)`; blocking dialogs remove the action alongside Focus/Click/SetValue.
- The Linux action filter accepts `ScrollIntoView`, so AT-SPI `ScrollTo` reaches the same route.
- Repeated requests are idempotent: the route translates painted bounds by how far the scroller moved since that paint, and a row at least as tall as the viewport aligns its top.
- Qualification must therefore probe `ScrollItemPattern` on rows, not `ScrollPattern` on the container. Absence of the container pattern is expected and is not a regression.

## 12. Safety and fixture rules

- Use disposable 100-instance libraries and the actual launcher binary, as in `docs/gpui-accessibility.md`.
- Leave desktop accounts, ordinary profiles, and game saves alone.
- No secrets or personal data in captures.
- Record the tested commit SHA, OS, display, DPI, theme, assistive technology, fixture, and artifact paths.
- A green hosted CI run is never a substitute for a hardware cell.

## 13. Evidence capture template

Future runs should record at least:

| Field | Example |
| --- | --- |
| Tested commit | Exact SHA and branch |
| Host | Windows 11 x64, build, GPU/driver |
| Display | Resolution, scale percentage, mixed-DPI layout |
| Theme | System / Light / Dark / High Contrast |
| Assistive technology | Narrator / Orca / VoiceOver version |
| Fixture | Disposable 100-instance library path (synthetic only) |
| Commands | `cargo build`, UIA/AT-SPI script, evidence directory |
| Observed geometry | Client/outer sizes, node counts, overflow count |
| Result | Pass / Fail / Pending (Not Run) |
| Artifact paths | Local evidence directory (not committed) |

## 14. Pending (Not Run) summary

The following cells still require hardware or a qualified native session before any claim can be made:

- 125%, 150%, and 200% single-display scales on Windows.
- Real 200% clamp on a 1440p primary.
- Windows High Contrast / forced colors.
- Full Narrator speech journey on Windows.
- Full Orca journeys on Linux X11 and Wayland.
- Linux X11 integer scales 125/150/200.
- Linux Wayland scaling.
- macOS Retina or mixed-DPI, if macOS is in scope.
- VoiceOver journey, if macOS is in scope.
- Localization, right-to-left, and locale formatting.
- Packaged-artifact accessibility and scaling cells.
- Settings and popup layout matrices beyond the existing hosted smoke.
- Focus survival across scale and theme changes.

Until these are recorded, `CDESK-62` remains In Progress and no release claim may depend on them.