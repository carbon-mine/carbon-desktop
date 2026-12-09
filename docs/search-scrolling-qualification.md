<!-- SPDX-License-Identifier: MPL-2.0 -->

# Search and scrolling qualification

This document defines the procedure for qualifying GPUI launcher search and
scrolling responsiveness while long-running work is active. It is a CDESK-63
Slice 4 procedure document, not evidence that sustained-load qualification is
complete. The GPUI parity matrix tracks that gap in
[`docs/gpui-parity.md`](gpui-parity.md): progress visuals alone are not
evidence; qualification needs first-key, scroll, cancel, and progress
responsiveness measurements under active work.

## Scope

The procedure covers the GPUI library/search surface in
[`crates/gpui-launcher/src/main.rs`](../crates/gpui-launcher/src/main.rs) and
[`crates/gpui-launcher/src/view.rs`](../crates/gpui-launcher/src/view.rs), with
[`scripts/check-gpui-responsiveness.ps1`](../scripts/check-gpui-responsiveness.ps1)
as the Windows harness for repeated app-marker measurements and
[`scripts/check-gpui-uia.ps1`](../scripts/check-gpui-uia.ps1) as a read-only
reference for the existing disposable-library UIA harness shape. It does not
qualify production gameplay, provider flows, release readiness, or native
hardware performance outside the named measurement setup.

## Measurement boundaries

Record the measurement boundary for every number. Do not mix boundaries in one
claim.

| Boundary | What it measures | Not evidence of |
| --- | --- | --- |
| App/input-to-visible-feedback time | Time from an injected or physical input reaching the GPUI app to the first visible state change caused by that input, such as search value/filter update, selected row reveal, or progress text change. | UIA round-trip time, OS compositor present time, or end-user perceived latency on another machine. |
| Frame/present boundary | A frame callback or presented-frame observation used only when the harness can prove it corresponds to the visible update being qualified. `request_animation_frame` in `view.rs` and `progress::Meter` is a render scheduling signal, not a display-present timestamp. | Input latency, UIA traversal cost, or Svelte renderer microbenchmarks. |
| UIA enumeration round-trip | Time for an external UI Automation client to traverse or query nodes, including provider/cross-process overhead. The CDESK-63 measurement comments record this as a separate boundary from app responsiveness. | GPUI search/filter latency, scroll latency, or frame time. |

CDESK-63 comment 12989 records the currently cited UIA figures: 19.9 ms median
idle UIA round-trip (17.9–40.8 ms) and a 225–327 ms UIA round-trip band while a
short review task was active; that run did not measure frame or present time.
Comments 12870, 13010, and 13091 establish scope, blockers, and the row-level
scroll provider. Any run that reports these numbers must cite the exact CDESK-63
comment, build SHA, machine, display scale, window size, library size, input
method, and whether the number is app-side, UIA round-trip, or frame/present.

## Fixed-window resize exclusion

Sustained-load responsiveness runs use a fixed window size and fixed DPI/scale.
Exclude window resize, maximize/restore, display changes, font/DPI changes, and
layout-mode transitions from search/scroll timing samples. If a resize occurs,
discard the affected sample and record the exclusion. Narrow-layout transitions
change which pane is visible and can move focus; they are separate layout
behavior, not search/scroll responsiveness evidence.

## Long-running work procedure

Use these command shapes as the reproducible baseline; adjust paths for the host
and keep evidence outside Git:

```powershell
# Seed a disposable 100-profile library without opening a window.
.\target\debug\carbon-desktop-gpui.exe --seed-fixtures large --seed-only --fixture-root <fixture-root>

# Launch the seeded fixture and wait for the app-side readiness handshake.
# The launcher prints/writes CARBON_LIBRARY_READY <milliseconds> after the
# first scheduled frame with the populated library and work area.
.\target\debug\carbon-desktop-gpui.exe --fixture-root <fixture-root> --ready-file <ready-file>

# Capture a disposable-library UIA tree/value smoke shape for reference.
pwsh -File scripts/check-gpui-uia.ps1 -Executable <carbon-desktop-gpui.exe> -EvidenceDirectory <evidence-dir>

# Seed, run idle and active interaction samples, and write
# responsiveness.csv plus summary.md under the ignored evidence directory.
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\check-gpui-responsiveness.ps1 `
  -Executable <carbon-desktop-gpui.exe> -EvidenceDirectory <evidence-dir>
```

The responsiveness harness seeds its own disposable `large` fixture, launches
with `--fixture-activity`, sets `CARBON_RESPONSIVENESS=1`, and writes one CSV
row per sample. It requires an executable built with the CDESK-63 S1
`CARBON_INTERACTION <phase> <milliseconds>` markers; the harness fails with an
explicit message when the markers are absent. Run it from an interactive
desktop session: the search path uses physical key injection and refuses to
continue when the disposable window cannot reach the foreground. Keep its
output directory outside Git. The app-marker column and the UIA observation
columns are separate boundaries: the marker is app-side elapsed time, while
`uia_action_ms` and `uia_observed_ms` include injected input and UIA provider
discovery.

The default run is 3 rounds x 6 samples, so every phase needs at least 18
app-side samples. Its pass criteria are p95 <= 50 ms for `search-idle`, <= 100
ms for `search-loaded` and `selection`, <= 150 ms for `scroll`, <= 250 ms for
`progress-repaint`, and <= 500 ms for `cancel-ack`. The harness records every
observed sample, including outliers, and exits non-zero when a phase has too
few samples or exceeds its budget; the summary keeps observed numbers separate
from those criteria.

The `CARBON_LIBRARY_READY <milliseconds>` marker is an application-side timing
signal, not a frame-present or UIA round-trip measurement. The UIA smoke script
is a read-only harness shape reference; it does not by itself qualify
sustained-load search/scroll responsiveness.

1. **Use a disposable fixture.** Start from a synthetic large library fixture
   (the existing 100-profile comparison fixture shape used by GPUI accessibility
   checks is the baseline). Do not use personal profiles, accounts, saves,
   licensed content, or game processes.
2. **Fix the environment.** Record build SHA, OS version, CPU/GPU, power mode,
   display scale, window bounds, theme, reduced-motion state, and whether the
   run is native hardware or virtualized. Hosted/virtual runs are supporting
   diagnostics only; they do not replace native hardware qualification.
3. **Establish idle baseline.** Before starting long-running work, measure the
   same search and scroll actions with no active task. The idle baseline is the
   control for the sustained-load run; do not compare against unrelated
   historical renderer numbers.
4. **Start long-running work.** Use a deterministic, cancellable launcher task
   that exercises real progress updates, such as managed JDK/game-file
   preparation or another reviewed synthetic long-running task. The opt-in
   `--fixture-activity` task in [`dev-fixtures.md`](dev-fixtures.md) is one
   synthetic option: it publishes fixed progress for 24 seconds and uses the
   normal **Cancel** command. Record the task kind, whether it emits transfer
   updates, and whether cancellation was requested.
5. **Measure first-key search responsiveness.** With work active, focus search
   (`Find an instance` / `Find a world`) and inject or type a query that changes
   the filtered library. Measure from first key/input dispatch to visible search
   value and filtered result update. Record whether focus moved, whether the
   query was set through UIA ValuePattern or keyboard input, and the resulting
   selected/filtered row count.
6. **Measure scrolling under load.** While the same work remains active, scroll
   the library through the supported paths being qualified: mouse wheel,
   keyboard/focus reveal, and assistive-technology ScrollIntoView where
   available. Record the path used, the target row, and the visible result. Do
   not treat a passed wheel test as proof that UIA scrolling works, or vice
   versa.
7. **Measure cancel/progress responsiveness.** If the task is cancellable,
   request cancel during the run and record time to visible cancel
   acknowledgment and terminal state. Keep progress updates and cancel state
   separate from search/scroll measurements unless the run is explicitly
   measuring combined interaction.
8. **Capture evidence.** Save raw logs, UIA tree dumps when relevant, screen
   captures or frame traces, and the exact command lines. Keep evidence outside
   Git. Report the boundary, sample count, percentile or raw samples, and any
   discarded samples.

## UIA and scroll-pattern boundaries

The Windows accessibility provider exposes row-level scroll actions, not a
container `ScrollPattern`. `Semantic::within_scroller` in
[`crates/gpui-launcher/src/accessibility.rs`](../crates/gpui-launcher/src/accessibility.rs)
advertises `Action::ScrollIntoView` and reveals rows by adjusting the GPUI
scroll offset. Library rows and dialog target rows use this path; the
accessibility tree can expose `ScrollItemPattern`/ScrollIntoView behavior for
rows when the platform adapter supports it.

Do not claim container-level `ScrollPattern` support for `Local instances` or
other GPUI scroll containers unless a current build exposes it through UIA and
the evidence is recorded. CDESK-63 comment 13091 and CDESK-62 PR #71 record the
row-level `ScrollItemPattern` / container `ScrollPattern` distinction; cite the
current build evidence when making this claim.

UIA enumeration cost is not app scroll latency. The `check-gpui-uia.ps1` script
saves tree dumps and performs focused control/value checks; a slow
`FindAll`/tree walk measures provider traversal and cross-process round-trip,
not the time for GPUI to render a scrolled row.

## Evidence exclusions

- **Do not cite `docs/performance.md` Svelte numbers as GPUI evidence.**
  [`docs/performance.md`](performance.md) measures the historical Svelte
  renderer/library benchmark harness. Its search, selection, cancel, and archive
  timings are not GPUI launcher measurements and must not be reused as GPUI
  search/scroll responsiveness evidence.
- Do not cite progress-bar animation, meter interpolation, or reduced-motion
  behavior as sustained-load responsiveness proof.
- Do not cite a single lead-operated observation as deterministic qualification.
  The `docs/gpui.md` note about search and ordinary library scrolling during a
  real JDK transfer is context only unless reproduced with recorded boundaries
  and raw evidence.
- Do not generalize from one host, scale factor, window size, or input path to
  all supported platforms.

## Reporting checklist

A qualification report should include:

- CDESK-63 ticket/comment references and build SHA.
- Fixture/library size and whether the window was fixed-size.
- Active long-running task, progress mode, and cancel outcome.
- Measurement boundary for every number: app/input, frame/present, or UIA
  round-trip.
- Search first-key path, scroll path, and any discarded samples.
- For `responsiveness.csv`, the phase (`search-idle`, `search-loaded`,
  `selection`, `scroll`, `progress-repaint`, `cancel-ack`), sample count,
  median/p95, and whether the figure came from `app_marker_ms` or the UIA
  observation columns.
- Explicit statement when a claim is not qualified.
