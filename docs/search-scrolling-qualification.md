<!-- SPDX-License-Identifier: MPL-2.0 -->

# Search and scrolling qualification

This procedure measures GPUI launcher search and scrolling while work is
active. CDESK-63 tracks coverage and host results. The
[GPUI parity matrix](gpui-parity.md) tracks sustained-load qualification.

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

| Boundary | Recorded observation |
| --- | --- |
| App-side marker | Search runs from the first nonempty query change through the app render that consumes it. Selection measures the app action handler. Progress measures the meter-update callback. Cancel runs from the app request through completion handling. |
| Scroll spacing | The app samples offset changes during render. Within a burst, the marker records the interval between two changes. The wheel sequence starts after a settling interval, and the resulting spacing depends in part on posted event cadence. |
| Post-action UIA observation | An external provider poll after the action block has returned. It stops when the expected UIA state is found. For progress, this includes waiting for the bar and its first observed value change. |
| Display presentation | Requires a separate correlation of input and display presentation. The harness measures no compositor or display-present timestamps. |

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
  -Executable <carbon-desktop-gpui.exe> -EvidenceDirectory <evidence-dir> `
  -BuildCommit <40-character-binary-source-commit> -BuildProfile debug
```

The harness seeds a fresh synthetic `large` fixture per run and selects
Instances mode inside that disposable root. It launches with
`--fixture-activity` and `CARBON_RESPONSIVENESS=1`. The app must emit
`CARBON_INTERACTION <phase> <milliseconds>` markers. Run on an interactive
Windows desktop so the disposable window can receive physical search input.
The harness checks the executable SHA-256 before and after the run. The
summary records that hash and the optional supplied build commit and build
profile separately from the harness checkout.

In `responsiveness.csv`, `app_marker_ms` is the app's whole-millisecond
marker value. `uia_action_ms` measures the action block, including its
input injection, UIA calls and any intentional action delays.
`uia_observed_ms` starts after that block and ends when the provider first
exposes the expected result. Before each wheel sequence or fallback, the
harness waits 1.1 s and checks the leading visible row stayed settled.
Each scroll sample records whether it used the wheel or `ScrollIntoView`.

Scroll rows also carry four append-only input columns: `input_kind`
(`wheel` or `scroll-into-view`), `input_posted_ms` (run-watch time of the
first posted input of the recorded attempt), `input_to_marker_ms`
(marker parse time minus that posted time) and `wheel_events` (posted
wheel count; fallback rows record 0). `input_to_marker_ms` is a
cross-process upper bound: it includes the wheel cadence, the 20 ms
marker poll and harness scheduling, and it excludes compositor present
and display time. The harness throws when the value would be negative
instead of clamping it.

The summary keeps the official first-gap table and its budgets unchanged
and adds a diagnostic table below it: startup `CARBON_LIBRARY_READY`
(an absent ready file prints n/a), the scroll input-to-first-marker
upper bound, and all emitted scroll gaps per burst, including markers
parsed when the burst is cleared. The all-gaps row is
still censored by the app's 1 s `SCROLL_SAMPLE_WINDOW`; diagnostic rows
never change the exit code and are never compared with a budget.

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
   the filtered library. Record the app first-query marker and the separate
   post-action UIA observation of the value and filtered result. Record
   whether focus moved, whether the query used UIA ValuePattern or keyboard
   input, and the resulting selected or filtered row count.
6. **Measure scrolling under load.** While the same work remains active, scroll
   the library through the supported paths being qualified: mouse wheel,
   keyboard/focus reveal, and assistive-technology ScrollIntoView where
   available. Record the path used, the target row, and the visible result. Do
   not treat a passed wheel test as proof that UIA scrolling works, or vice
   versa.
7. **Measure cancel/progress responsiveness.** If the task is cancellable,
   request cancel during the run and record app completion plus the separate
   post-action UIA observation of the restored Start command. Keep progress
   updates and cancellation separate from search and scroll measurements
   unless the run measures combined interaction.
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
