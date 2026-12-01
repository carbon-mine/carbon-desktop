<!-- SPDX-License-Identifier: MPL-2.0 -->

# GPUI launcher and native gameplay performance protocol

This protocol defines how Carbon Desktop measures packaged GPUI launcher performance and native gameplay performance. It extends the renderer-only and archive measurements in [performance.md](performance.md) and the historical comparison notes in [gpui.md](gpui.md). It records measurement method and status; it does not claim results until evidence is captured for a tested commit.

## Scope and baseline distinction

| Surface | Process model | What this protocol covers | Status |
| --- | --- | --- | --- |
| Packaged GPUI launcher | Single-process GPUI application | Cold/warm startup, idle memory, search/input responsiveness, responsiveness under active jobs, packaged scenery playback | Unmeasured for packaged release artifacts; historical debug-build comparison only |
| Historical Svelte/Tauri baseline | App process plus WebView2/helper child processes on Windows | Like-for-like comparison baseline only, when the same dataset, build profile, viewport, hardware, and measurement method are used | Historical/debug evidence in [gpui.md](gpui.md#windows-comparison); not a shipped GPUI component |
| Native gameplay | Protected game process launched through the Carbon runner | Time to game window, input readiness, audio readiness, frame/input behavior, CPU/GPU/memory during play | Unmeasured; hardware/provider gated |

The GPUI/WebView2 distinction is a baseline comparison, not a required component of the shipped GPUI artifact. Any comparison must report process-tree scope explicitly: GPUI measurements use the single launcher process; Svelte/Tauri baseline measurements include the app and helper/WebView2 child processes.

## Measurement boundaries

Performance numbers are valid only within their declared boundary:

- **Renderer/frame feedback** measurements from [performance.md](performance.md) measure DOM/layout response in a browser harness. They do not measure native OS input dispatch, actual pixel presentation, backend IPC, disk, cold startup, or packaged launcher behavior.
- **CI startup smoke** is build/lint/test/smoke evidence. The Windows x64 CI job opens a disposable native library and waits for its first usable frame through [`scripts/check-gpui-startup.py`](../scripts/check-gpui-startup.py), and CI reports bundled scenery decode timing as a trend signal. These checks must not be reported as packaged launcher performance, native gameplay qualification, or hardware qualification. [Desktop CI](ci.md) and [desktop-ci.yml](../.github/workflows/desktop-ci.yml) define the hosted checks.
- **Launcher performance** covers the packaged GPUI desktop app before protected game launch. It includes startup, memory, search, and UI responsiveness while launcher jobs are active.
- **Native gameplay performance** covers protected game execution on qualified physical hardware with an approved entitled test profile. It is separate from launcher startup smoke and separate from hosted CI.

## Environment and build requirements

Every measurement record must include:

| Field | Required value |
| --- | --- |
| Tested commit | Exact SHA, branch/tag context, dirty state, and build command or artifact identity |
| Build profile | `debug` or `release`, packaged artifact or development binary; debug numbers cannot stand in for packaged release claims |
| Dataset | Disposable fixture/library identity, profile count, selected instance, save/content state, and whether the data root was warm or freshly created |
| Viewport and display | Logical window/client size, DPI/scale factor, display mode, compositor/session details where relevant |
| Hardware and OS | Physical machine model or sanitized equivalent, CPU, RAM, GPU, driver version, OS build, filesystem, and power mode |
| Network and provider state | Online/offline state, provider dependencies, and whether any external service was involved; no personal credentials or private libraries |
| Run protocol | Warm-up runs discarded, measured run count, cold/warm definition, idle window, and percentile method |

Cold startup means a fresh process launch with no resident Carbon launcher process and a data-root/cache state declared in the record. Warm startup means a subsequent launch after the declared warm-up condition. The cold/warm cache policy must be stated explicitly because OS page cache and app caches materially affect results.

## Launcher measurement protocol

Launcher measurements use disposable fixture libraries and ignored artifact output under `.artifacts/` or another ignored local path. They must not use personal libraries, saves, credentials, or private game downloads.

| Metric | Method | Required report | Status |
| --- | --- | --- | --- |
| Cold startup | Launch packaged GPUI with a declared fresh data-root/cache state; record time to `CARBON_LIBRARY_READY <ms>` from `--ready-file` and an actual on-screen populated-library capture when qualifying paint. Run N >= 5 measured runs after warm-up policy is declared. | Median, p95 or spread, run count, warm-up/discard policy, dataset, viewport, build, hardware | Pending native packaged runs |
| Warm startup | Repeat launch after declared warm state on the same machine/profile/build. Use the same ready-file and on-screen capture rules. | Median, p95 or spread, run count, cache state | Pending native packaged runs |
| Idle memory | After the launcher reaches idle for a fixed window, sample private memory across the process tree. For GPUI record the single process; for historical Svelte/Tauri include app and WebView2/helper children. | Median private bytes, sample interval/count, idle window, process-tree scope | Pending native packaged runs |
| Search responsiveness | Measure input to visible list change for representative queries over a populated library in wide and compact layouts. Report whether measurement includes automation/capture overhead. | Median/p95, query set, record count, layout, input method | Pending native packaged runs |
| Responsiveness under active job | Measure scroll/search/input-to-visible-change while a real download/install/import job is active. Do not use mock delays as a substitute for packaged end-to-end evidence. | Median/p95, job type, progress state, visible evidence, capture overhead | Pending native packaged runs |
| Packaged scenery playback | Report decode/present timing, CPU/GPU usage, and whether playback used packaged OS decoder path or the separate local FFmpeg review path. Hardware-accelerated decode remains separately qualified. | fps or frame gap, CPU/GPU, decoder path, window size, artifact identity | Pending packaged qualification; debug review evidence exists in [gpui.md](gpui.md#package-home-scenery-beside-the-launcher) |

The `--ready-file` marker is an application-side timing signal. It is useful for comparable startup runs, but paint qualification requires an actual on-screen capture. External wall-clock capture/automation overhead must be included in the report when it cannot be isolated.

## Native gameplay measurement protocol

Native gameplay measurements are manual, hardware-gated runs. They must use disposable or approved entitled test profiles and must not publish private saves, credentials, or entitlement-bearing data.

| Metric | Method | Required report | Status |
| --- | --- | --- | --- |
| Time to game window | Measure from explicit launch action to first visible game window on physical hardware. Record whether Java/runtime/assets were already prepared. | Median/spread, run count, prepared/cold cache state, launch target | Pending |
| Input readiness | Measure from launch action or first window, as declared, to first accepted input in-game. Record the input probe used. | Median/spread, probe method, window/input timing basis | Pending |
| Audio readiness | Measure time until audio output is active or a declared audio-ready signal is observed. Record audio device/driver context. | Median/spread, observation method, audio stack | Pending |
| Frame/input behavior | Capture frame pacing and input responsiveness during a declared gameplay scenario. Use an external capture/profiler appropriate to the OS/GPU and report its overhead/limits. | Scenario, fps/frame-time summary, input latency or responsiveness notes, capture tool | Pending |
| Resource use during play | Sample CPU, GPU, memory, and relevant process-tree/resource metrics during the gameplay scenario. | Median/peak values, sample window, tool, process scope | Pending |
| Log/signal markers | Record Carbon runner/log markers used to correlate launcher actions with game startup and exit. Redact secrets and personal paths where needed. | Marker names, timestamps, redaction notes | Pending |

Gameplay evidence is never inferred from launcher startup smoke, renderer benchmarks, archive parser timings, or hosted CI success.

## Native hardware gate

Native hardware qualification is required before reporting gameplay performance or making hardware-dependent launcher claims:

- **Windows native hardware gate**: physical Windows machine, tested SHA, OS/driver/GPU details, display/compositor details where relevant, observed result, and unresolved limitations. Required for any Windows release claim that includes native gameplay or hardware-dependent behavior, per [release-gates.md](release-gates.md).
- **Linux native hardware gate**: physical Linux host, tested SHA, distro/compositor/session/driver details, observed result, and unresolved limitations. Required for any Linux release claim that includes native gameplay or hardware-dependent behavior.
- **macOS**: out of scope for this protocol's required native gameplay gate unless a later owner-approved protocol revision adds it; macOS release claims still follow [release-gates.md](release-gates.md).
- **Provider/account gate**: required when a claim depends on Microsoft sign-in, entitlement, or protected game launch. Use an approved entitled test profile and redact sensitive evidence.

Hosted or virtual runs, including CI runners and WSL-based checks, never replace physical hardware or provider qualification gates. They may provide supporting smoke or development evidence when clearly labeled.

## Reporting and status

A performance report is promotable evidence only when it identifies the tested SHA and applicable gate status. Release claims follow [release-gates.md](release-gates.md).

| Claim | Minimum evidence | Current status |
| --- | --- | --- |
| Historical GPUI vs Svelte/Tauri launcher comparison | Same dataset, viewport, build profile, hardware, and run protocol; process-tree scope declared | Historical debug evidence recorded in [gpui.md](gpui.md#windows-comparison); packaged release comparison pending |
| Packaged GPUI launcher startup/memory/search | Packaged artifact, physical hardware, declared cold/warm policy, N-run median/spread, artifact paths | Pending |
| Responsiveness during active launcher jobs | Real job under load, visible input-to-change measurement, declared capture overhead | Pending |
| Packaged scenery playback | Packaged artifact, decoder path, fps/frame-gap/resource measurements, hardware decode qualification stated separately | Pending |
| Native gameplay frame/input behavior | Physical Windows/Linux hardware gate, provider gate when required, gameplay scenario and capture method | Pending/unmeasured |
| CI startup smoke | Hosted CI run link and command/job identity; explicitly labeled non-qualifying smoke | Active as smoke only |

Do not publish raw artifacts containing personal libraries, saves, credentials, tokens, private paths that reveal user identity, or proprietary game content. Store raw captures under ignored artifact paths and summarize sanitized metrics in docs or release records.
