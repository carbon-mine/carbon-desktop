<!-- SPDX-License-Identifier: MPL-2.0 -->
# Performance and responsiveness qualification protocol (CDESK-66)

This protocol defines how Carbon Desktop measures and qualifies packaged launcher performance and responsiveness, plus the native gameplay and hardware gates that remain outside hosted CI. It extends the renderer-only and archive measurements in [performance.md](../performance.md), the GPUI-versus-Svelte comparison in [gpui.md](../gpui.md), the scenery pacing analysis in [scenery-frame-pacing.md](scenery-frame-pacing.md), and the storage workload in [README.md](README.md). It records method and status only; it does not claim results until evidence is captured for a tested commit.

## Scope and baseline distinction

| Surface | Process model | What this protocol covers | Status |
| --- | --- | --- | --- |
| Packaged GPUI launcher | Single-process GPUI application | Cold/warm startup, idle and peak memory, search/input responsiveness, responsiveness under active jobs, frame pacing, packaged scenery playback, memory/disk bounds | Pending native packaged runs |
| Historical Svelte/Tauri baseline | App process plus WebView2/helper child processes on Windows | Like-for-like comparison baseline only, when the same dataset, build profile, viewport, hardware, and measurement method are used | Historical/debug evidence in [gpui.md](../gpui.md#windows-comparison); not a shipped GPUI component |
| Native gameplay | Protected game process launched through the Carbon runner | Time to game window, input readiness, audio readiness, frame/input behavior, CPU/GPU/memory during play | Pending; hardware/provider gated |

The GPUI-versus-WebView2 distinction is a baseline comparison, not a required component of the shipped GPUI artifact. Every comparison must report process-tree scope explicitly: GPUI measurements use the single launcher process; Svelte/Tauri baseline measurements include the app and helper/WebView2 child processes.

## Measurement boundaries

Performance numbers are valid only within their declared boundary:

- **Renderer/frame feedback** measurements from [performance.md](../performance.md) measure DOM/layout response in a browser harness. They do not measure native OS input dispatch, actual pixel presentation, backend IPC, disk, cold startup, or packaged launcher behavior.
- **CI startup smoke** is build/lint/test/smoke evidence. The Windows x64 CI job opens a disposable native library and waits for its first usable frame through [scripts/check-gpui-startup.py](../../scripts/check-gpui-startup.py), and CI reports bundled scenery decode timing as a trend signal. These checks must never be reported as packaged launcher performance, native gameplay qualification, or hardware qualification. See [ci.md](../ci.md) and [desktop-ci.yml](../../.github/workflows/desktop-ci.yml).
- **Launcher performance** covers the packaged GPUI desktop app before protected game launch. It includes startup, memory, search, UI responsiveness while launcher jobs are active, and frame pacing for Home scenery.
- **Native gameplay performance** covers protected game execution on qualified physical hardware with an approved entitled test profile. It is separate from launcher startup smoke and separate from hosted CI.

## Environment and build requirements

Every measurement record must include:

| Field | Required value |
| --- | --- |
| Tested commit | Exact SHA, branch/tag context, dirty state, and build command or artifact identity |
| Build profile | `debug` or `release`; packaged artifact or development binary. Debug numbers cannot stand in for packaged release claims. |
| Dataset | Disposable fixture/library identity, profile count, selected instance, save/content state, and whether the data root was warm or freshly created |
| Viewport and display | Logical window/client size, DPI/scale factor, display mode, compositor/session details where relevant |
| Hardware and OS | Physical machine model or sanitized equivalent, CPU, RAM, GPU, driver version, OS build, filesystem, and power mode |
| Network and provider state | Online/offline state, provider dependencies, and whether any external service was involved; no personal credentials or private libraries |
| Run protocol | Warm-up runs discarded, measured run count, cold/warm definition, idle window, and percentile method |

Cold startup means a fresh process launch with no resident Carbon launcher process and a data-root/cache state declared in the record. Warm startup means a subsequent launch after the declared warm-up condition. The cold/warm cache policy must be stated explicitly because OS page cache and app caches materially affect results. Raw captures stay under ignored artifact paths; only sanitized metrics are summarized in docs or release records.

## Unit and synthetic checks versus pending native qualification

| Check | Where it runs | What it establishes | What it does not establish |
| --- | --- | --- | --- |
| Cargo unit/integration tests, Clippy, formatting | Hosted CI (six native targets) | Build, test, lint correctness on each target | Packaged performance, hardware qualification |
| CI startup smoke (disposable library, first usable frame) | Windows x64 CI via [scripts/check-gpui-startup.py](../../scripts/check-gpui-startup.py) | The launcher can paint a populated library within the timeout | Packaged startup performance, paint timing, sustained load |
| Bundled scenery decode timing | Hosted CI (all six targets) | Decoder trend signal per CPU architecture | Physical display presentation, hardware decode, sustained playback |
| Renderer feedback harness (headless Edge) | Local developer machine | DOM/layout response in a browser harness | Native OS input dispatch, pixel presentation, backend IPC, disk, cold startup |
| Archive parser benchmarks | Local developer machine (release build) | Parser p50/p95 refusal and preview timing | End-to-end import/install performance |
| WSL X11/AT-SPI checks | Local WSL session | Accessibility and window behavior under X11 | Native Linux display/hardware qualification |
| **Native packaged runs** | Physical hardware, manual | Packaged launcher startup, memory, search, frame pacing, scenery playback | — |
| **Native gameplay runs** | Physical hardware + entitled profile | Game window, input, audio, frame/input behavior, resource use | — |

Status vocabulary used throughout: `Run in CI (non-qualifying)` for hosted/virtual checks, `Pending (Not Run)` for native hardware or sustained-load qualification that has not been executed. No hosted, virtual, debug-build, or synthetic number may be reported as native gameplay or hardware qualification.

## Acceptance budgets

Budgets are initial calibration targets derived from existing observed values and discovery plan targets. They are not pass/fail release claims until a native packaged run on physical hardware records them for a tested SHA. Every budget below is `Pending (Not Run)` until that evidence exists.

### Startup

| Metric | Budget (calibration target) | Basis |
| --- | --- | --- |
| Cold startup ready-file marker, packaged Windows x64, 100-profile disposable library | Median <= 1.0 s; p95 <= 1.5 s | Observed packaged median 489 ms at `0867142` (single machine, debug-era comparison); CI smoke timeout 60 s is not a budget |
| Warm startup ready-file marker, same machine/profile/build | Median <= 0.6 s; p95 <= 0.9 s | Historical warm median 826 ms (debug) leaves headroom for release |
| On-screen populated library paint | Must be captured separately; ready-file marker alone is insufficient | [gpui.md](../gpui.md) and [scripts/check-gpui-startup.py](../../scripts/check-gpui-startup.py) |

### Frame pacing (Home scenery)

| Metric | Budget (calibration target) | Basis |
| --- | --- | --- |
| Steady playback missed authored deadlines | <= 5% of frames | [scenery-frame-pacing.md](scenery-frame-pacing.md) |
| p95 inter-frame gap during steady playback | <= 1.5x authored interval | [scenery-frame-pacing.md](scenery-frame-pacing.md) |
| Still poster CPU | <= 5% | [gpui.md](../gpui.md) packaged reader: 2.5% observed |
| Paused CPU | <= 1% | [gpui.md](../gpui.md) packaged reader: 0.5% observed |
| Playing CPU (2K packaged motion) | <= 200% (software decode) | [gpui.md](../gpui.md): 146-207% observed in release |
| Scene switch: poster visible | <= 0.3 s after previous view's last frame | [gpui.md](../gpui.md): 0.12-0.21 s observed |
| Scene switch: first motion frame | <= 0.5 s after poster | [gpui.md](../gpui.md): 0.2-0.35 s observed |
| Hardware-accelerated decode | Separate qualification; software path is the current budget | [gpui.md](../gpui.md) |

### Background task responsiveness

| Metric | Budget (calibration target) | Basis |
| --- | --- | --- |
| Search input to visible list change (wide and compact) | p95 <= 100 ms | Observed 95 ms GPUI / 77 ms Svelte at 100 profiles |
| Wheel/scroll input to visible change | p95 <= 125 ms | Observed 121 ms GPUI / 122 ms Svelte |
| Cancel to visible working feedback | p95 <= 100 ms (excluding backend delay) | Observed 6.2 ms renderer feedback |
| Cancel to completed update status (120 ms mock delay) | p95 <= 135 ms | Observed 130.8 ms |
| Activity/progress update cadence during active job | At least one visible update every 250 ms | [README.md](README.md) plan-scale targets |
| UI navigability during real download/install/import | No frozen interaction longer than 250 ms | [gpui.md](../gpui.md) observed both editions navigable |
| Responsiveness under active job | Must be measured with a real job, not mock delays | [performance.md](../performance.md) boundary |

### Memory and disk bounds

| Metric | Budget (calibration target) | Basis |
| --- | --- | --- |
| Idle private memory, single GPUI process | <= 100 MiB | Observed 87.9 MiB at `0867142` |
| Peak private memory during active job | <= 250 MiB | Calibration from plan-scale 100 profiles + two jobs |
| Process-tree scope | GPUI: single process; Svelte/Tauri: app + WebView2/helper children | [gpui.md](../gpui.md#windows-comparison) |
| Shared immutable mod bytes | No more than one verified stored object per digest across instances | [README.md](README.md) storage workload |
| Peak stage space during install | Recorded per run; must not exceed declared scratch bound | [README.md](README.md) storage workload |
| Backup allocation | Recorded per run; must be bounded and reversible | [README.md](README.md) storage workload |
| Private data isolation | Saves, settings, logs, backups remain per-instance; no cross-instance leakage | [README.md](README.md) adoption records |
| Disk allocation method | Windows: volume allocation + tool method + hardlink IDs; Linux: block allocation + extent-sharing accounting | [README.md](README.md) storage workload |

## Launcher measurement protocol

Launcher measurements use disposable fixture libraries and ignored artifact output under `.artifacts/` or another ignored local path. They must not use personal libraries, saves, credentials, or private game downloads.

| Metric | Method | Required report | Status |
| --- | --- | --- | --- |
| Cold startup | Launch packaged GPUI with a declared fresh data-root/cache state; record time to `CARBON_LIBRARY_READY <ms>` from `--ready-file` and an actual on-screen populated-library capture when qualifying paint. Run N >= 5 measured runs after warm-up policy is declared. | Median, p95 or spread, run count, warm-up/discard policy, dataset, viewport, build, hardware | Pending (Not Run) |
| Warm startup | Repeat launch after declared warm state on the same machine/profile/build. Use the same ready-file and on-screen capture rules. | Median, p95 or spread, run count, cache state | Pending (Not Run) |
| Idle memory | After the launcher reaches idle for a fixed window, sample private memory across the process tree. For GPUI record the single process; for historical Svelte/Tauri include app and WebView2/helper children. | Median private bytes, sample interval/count, idle window, process-tree scope | Pending (Not Run) |
| Search responsiveness | Measure input to visible list change for representative queries over a populated library in wide and compact layouts. Report whether measurement includes automation/capture overhead. | Median/p95, query set, record count, layout, input method | Pending (Not Run) |
| Responsiveness under active job | Measure scroll/search/input-to-visible-change while a real download/install/import job is active. Do not use mock delays as a substitute for packaged end-to-end evidence. | Median/p95, job type, progress state, visible evidence, capture overhead | Pending (Not Run) |
| Packaged scenery playback | Report decode/present timing, CPU/GPU usage, and whether playback used packaged OS decoder path or the separate local FFmpeg review path. Hardware-accelerated decode remains separately qualified. | fps or frame gap, CPU/GPU, decoder path, window size, artifact identity | Pending (Not Run); debug review evidence exists in [gpui.md](../gpui.md#package-home-scenery-beside-the-launcher) |

The `--ready-file` marker is an application-side timing signal. It is useful for comparable startup runs, but paint qualification requires an actual on-screen capture. External wall-clock capture/automation overhead must be included in the report when it cannot be isolated.

## Frame pacing protocol

Frame pacing for Home scenery follows [scenery-frame-pacing.md](scenery-frame-pacing.md). Summary of measurement obligations:

- Use the scene's authored frame rate as its clock; decode at most one upcoming image in the background; show the newest due image at the next available window frame; keep presenting the current image while the next one is late.
- Log authored deadline, decode start/end, ready frame ID, draw submission, and presentation timestamp where available.
- Report missed authored deadlines, repeated/skipped frames, p50/p95/p99 between visible changes, and peak retained frame bytes.
- Capture cold first paint separately from steady playback.
- Compare at 60 Hz and a higher refresh rate; record GPU, display, scaling, and power mode; repeat after resizing or moving the window.
- Verify scenery decoding and animation-triggered wakeups stop on Library, reduced motion, and a hidden or minimized Home. Application focus loss alone does not prove occlusion.
- Measure the launcher separately from any active game.
- Physical presentation measurements on Windows, macOS, and native Linux remain open; a WSLg run exercises a virtualized GUI pipeline and must be recorded separately from native Linux display measurements.

Status: `Pending (Not Run)` for physical presentation; decoder-only numbers from hosted CI are trend signals only.

## Background task responsiveness protocol

- Measure input-to-visible-change for search, wheel/scroll, cancel, and selection in both wide and compact layouts over a populated library.
- Repeat each measurement while a real launcher job (download, import, or repair) is active; do not substitute mock delays.
- Record whether the measurement includes automation and capture overhead.
- Report query set, record count, layout, input method, and job type/progress state.
- Use disposable fixture libraries; never personal data.

Status: `Pending (Not Run)` for packaged end-to-end evidence; renderer feedback numbers in [performance.md](../performance.md) are synthetic and non-qualifying.

## Memory and disk bounds protocol

Memory and disk measurements follow the storage workload in [README.md](README.md) (lines 72-83) and the adoption records:

- Use the reproducible storage workload: ten distinct 10 MiB payloads, install A, exact repeat into B, replace two of ten, and a 5 MiB small-update case against a 100 MiB baseline.
- Measure logical length, physical allocation per install and on the whole data root before and after each step, unique objects, peak stage space, and backup allocation.
- On Windows record volume allocation plus disk/storage tool method and hardlink IDs. On Linux record filesystem block allocation plus extent-sharing accounting or controlled volume deltas for reflinks.
- Sum unique objects or measure volume deltas to avoid counting the same blocks twice; report private-copy fallback, cache hit rates, and deduplicated disk savings separately.
- Change B's config and save marker; compare independent marker and blob hashes.
- Attempt shared writes through the native runner and verify denial.
- Corrupt a cache object through the host test harness; start simultaneous requests; verify a clean shared acquisition or an explicit integrity failure with no activation.
- Pause at verified staging and at the activation boundary using test barriers; stop the disposable process; reopen and reconcile. Repeat with a bounded scratch filesystem and network interruption.
- For the plan-scale native benchmark, use the same percentages with approximately 1 GiB, add authorized real overlapping mods in two independent instances on each default filesystem, and repeat for managed A/B when authoritative fixtures arrive. With 100 profiles and two jobs, measure search and Cancel response, cold/warm startup, launcher/runner peak and idle memory, and cached Play-to-window. Treat initial plan budgets as calibration targets.
- Keep credentials and player data outside evidence; use disposable host-side witness hashes.

Status: `Pending (Not Run)` for native filesystem and plan-scale measurements.

## Native gameplay measurement protocol

Native gameplay measurements are manual, hardware-gated runs. They must use disposable or approved entitled test profiles and must not publish private saves, credentials, or entitlement-bearing data.

| Metric | Method | Required report | Status |
| --- | --- | --- | --- |
| Time to game window | Measure from explicit launch action to first visible game window on physical hardware. Record whether Java/runtime/assets were already prepared. | Median/spread, run count, prepared/cold cache state, launch target | Pending (Not Run) |
| Input readiness | Measure from launch action or first window, as declared, to first accepted input in-game. Record the input probe used. | Median/spread, probe method, window/input timing basis | Pending (Not Run) |
| Audio readiness | Measure time until audio output is active or a declared audio-ready signal is observed. Record audio device/driver context. | Median/spread, observation method, audio stack | Pending (Not Run) |
| Frame/input behavior | Capture frame pacing and input responsiveness during a declared gameplay scenario. Use an external capture/profiler appropriate to the OS/GPU and report its overhead/limits. | Scenario, fps/frame-time summary, input latency or responsiveness notes, capture tool | Pending (Not Run) |
| Resource use during play | Sample CPU, GPU, memory, and relevant process-tree/resource metrics during the gameplay scenario. | Median/peak values, sample window, tool, process scope | Pending (Not Run) |
| Log/signal markers | Record Carbon runner/log markers used to correlate launcher actions with game startup and exit. Redact secrets and personal paths where needed. | Marker names, timestamps, redaction notes | Pending (Not Run) |

Gameplay evidence is never inferred from launcher startup smoke, renderer benchmarks, archive parser timings, or hosted CI success.

## Native hardware gate

Native hardware qualification is required before reporting gameplay performance or making hardware-dependent launcher claims. See [release-gates.md](../release-gates.md) manual gate registry.

- **Windows native hardware gate**: physical Windows machine, tested SHA, OS/driver/GPU details, display/compositor details where relevant, observed result, and unresolved limitations. Required for any Windows release claim that includes native gameplay or hardware-dependent behavior.
- **Linux native hardware gate**: physical Linux host, tested SHA, distro/compositor/session/driver details, observed result, and unresolved limitations. Required for any Linux release claim that includes native gameplay or hardware-dependent behavior.
- **macOS**: out of scope for this protocol's required native gameplay gate unless a later owner-approved protocol revision adds it; macOS release claims still follow [release-gates.md](../release-gates.md).
- **Provider/account gate**: required when a claim depends on Microsoft sign-in, entitlement, or protected game launch. Use an approved entitled test profile and redact sensitive evidence.

Hosted or virtual runs, including CI runners and WSL-based checks, never replace physical hardware or provider qualification gates. They may provide supporting smoke or development evidence when clearly labeled.

## Reporting and status

A performance report is promotable evidence only when it identifies the tested SHA and applicable gate status. Release claims follow [release-gates.md](../release-gates.md).

| Claim | Minimum evidence | Current status |
| --- | --- | --- |
| Historical GPUI vs Svelte/Tauri launcher comparison | Same dataset, viewport, build profile, hardware, and run protocol; process-tree scope declared | Historical debug evidence in [gpui.md](../gpui.md#windows-comparison); packaged release comparison pending |
| Packaged GPUI launcher startup/memory/search | Packaged artifact, physical hardware, declared cold/warm policy, N-run median/spread, artifact paths | Pending (Not Run) |
| Responsiveness during active launcher jobs | Real job under load, visible input-to-change measurement, declared capture overhead | Pending (Not Run) |
| Packaged scenery playback | Packaged artifact, decoder path, fps/frame-gap/resource measurements, hardware decode qualification stated separately | Pending (Not Run) |
| Native gameplay frame/input behavior | Physical Windows/Linux hardware gate, provider gate when required, gameplay scenario and capture method | Pending (Not Run) |
| CI startup smoke | Hosted CI run link and command/job identity; explicitly labeled non-qualifying smoke | Run in CI (non-qualifying) |
| Unit/synthetic checks (tests, Clippy, renderer harness, archive benchmarks, WSL) | Command or script identity and result; explicitly labeled non-qualifying | Run locally/CI (non-qualifying) |

Do not publish raw artifacts containing personal libraries, saves, credentials, tokens, private paths that reveal user identity, or proprietary game content. Store raw captures under ignored artifact paths and summarize sanitized metrics in docs or release records. Perf results become a release claim only with the tested SHA and gates in [release-gates.md](../release-gates.md).