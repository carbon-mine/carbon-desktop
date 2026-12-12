<!-- SPDX-License-Identifier: MPL-2.0 -->
# Tuscany scenery playback decision

CDESK-66 · 10 December 2026 · Native Windows x64 · Research viewer

**Adopt a bounded GPU-frame queue for the next Windows integration prototype. Keep the production playback default pending faster restore and a test in the launcher.** On the same Tuscany input, four loop transitions took 17.85–18.11 ms with the queue and 23.27–26.76 ms with synchronous decoding. The opening, closing and restarted images were pixel-identical between the two implementations. Hiding the queued viewer released 144.2 MiB of process-local GPU memory. Restoring motion took 568–683 ms.

**One owner decision:** Is this 24-second scene worth an additional **30.91 MiB** in the optional scenery package? To judge it, open the native review viewer, watch the camera cross the 24-second mark, then press Space twice or minimize and restore. The viewer uses the actual H.264 file and GPUI compositor. The green foreground rectangle tests drawing order. The pictured control and separate viewer are research fixtures. [Launch instructions](#try-the-native-viewer) · [Asset quality and package comparison](windows-gpu-scenery-loop.md)

![Last and restarted pictures from native Tuscany playback, with a twelve-times-amplified difference crop at right.](windows-gpu-scenery-loop.png)

The earlier capture above shows the qualified seam. This trial independently captured both paths again and compared the entire visible rectangles. Figure adapted from Tuscany Hills by Zynnphony (XML by zzuf), licensed under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). [Capture and world credits](../../design-system/landscapes/NOTICE.md)

## What happened at the wrap

Four native processes ran sequentially on the same Windows 11 x64 host, Intel Iris Xe 8086:46a6, SDR, 96 DPI and 1,024 × 608 physical client. All used the same locked GPUI 0.2.2 development executable, MSVC /O2 native hook, 2,560 × 1,440 at 60 fps input, 960 × 540 GPU conversion and clipped blit into the GPUI backbuffer. Only the scheduling argument changed. Each process played through two wraps in 53 seconds. Encoding, image extraction and held captures ran separately. [Executable and media fingerprints, run order and raw counters](../../tools/experiments/windows-scenery-surface/windows-async-results.json)

| Run, in execution order | First wrap | Second wrap | Selected frames / GPUI paints | CPU cores | Private MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Queued 1 | 18.043 ms | 17.852 ms | 3,171 / 8,719 | 0.239 | 287.2 |
| Synchronous 1 | 23.269 ms | 24.186 ms | 3,173 / 8,723 | 0.272 | 268.7 |
| Synchronous 2 | 24.084 ms | 26.760 ms | 3,174 / 8,725 | 0.277 | 268.5 |
| Queued 2 | 18.107 ms | 17.852 ms | 3,173 / 8,724 | 0.264 | 287.5 |

The interval starts with the last frame and ends with frame zero, at the point each is available to paint. The synchronous marker follows its blocking decode/conversion submission. The queued marker records selection of an already-submitted texture just before the common clipped blit. Physical scanout and GPU completion timing are unmeasured. CPU is process CPU-seconds per wall-second from seconds 3–52. Private memory is the median committed process memory over that interval.

The queued wrap intervals fell below their runs' 95th-percentile ordinary selection intervals of 18.49 and 18.52 ms. Neither run exhausted the primed queue at a due paint. The largest CPU-side selection-and-blit duration in the two runs was 0.36 and 2.12 ms respectively. The 60 fps source interval is 16.67 ms. Both viewers requested about 165 GPUI paints/s while visible, including repaints of the same texture. The earlier synchronous repeat reached 52.82 ms at a wrap. These eight new observations support removing a rewind stall from the GUI thread. A longer present trace across refresh rates is still needed to qualify frame pacing. [Previous full-loop trial](windows-gpu-scenery-loop.md#the-native-boundary)

Separate native captures held each landmark for 1.1 seconds. Opening, closing and restarted images had **zero differing pixels** across each 930 × 510 rectangle between paths. The opening also matched the restarted frame exactly within each path. Across 462,964 unobscured pixels, opening and closing correlated 0.9970 and 0.9971 with their software-decoded candidate references. The native last-to-first mean absolute RGB change was 1.59 per 8-bit channel. The asset and its complete-loop SSIM of 0.989034 are shared by both arms. Timing runs used no holds or CPU pixel readbacks. [Pixel oracle](../../tools/experiments/windows-scenery-surface/loop_pixels.py) · [Full-source comparison](windows-gpu-scenery-loop.md#picture-quality-and-random-access)

## Pause, hide and restore

The queued viewer retains the last displayed texture while retiring its reader, decoder and remaining textures on a worker thread. A change of playback state invalidates queued and late frames. On return, the worker seeks back to a qualified keyframe, checks presentation timestamps and primes four slots from the exact successor. Space changed pause state on the owned native window. Hide and minimize used real Win32 window messages, and the harness verified the visible or iconic state. [Lifecycle witness](../../tools/experiments/windows-scenery-surface/async_lifecycle.py) · [Window visibility](https://learn.microsoft.com/en-us/windows/win32/winmsg/wm-showwindow) · [Minimization notification](https://learn.microsoft.com/en-us/windows/win32/winmsg/wm-size)

| Condition | Last sequence → first after return | Extra decode after retirement during 2 s observation | Time to observe resumed selection |
| --- | --- | ---: | ---: |
| Paused | 241 → 242 | 0 | 568 ms |
| Hidden | 264 → 265 | 0 | 603 ms |
| Minimized | 286 → 287 | 0 | 683 ms |

Two full paused client captures were identical. Five further hide/show pairs 14 ms apart restored the successor from the final generation. A frozen capture after that stress test matched software-decoded source index 331 with mean absolute channel error 3.42 and correlation 0.9977. Resume latency includes opening the reader, seeking, preroll, queue fill and observation with a 25 ms polling interval. A decoder operation already in flight at suspension may finish before retirement.

A separate pair of fresh processes used the same Windows per-PID GPU counters in both arms. Each sample settled for 0.6 seconds and observed about two seconds of the indicated state. Local GPU usage on this integrated adapter is a process allocation measure. It should not be added to private committed bytes as a physical RAM total. Non-local GPU usage was zero in these snapshots. [Memory harness](../../tools/experiments/windows-scenery-surface/window_retention.py)

| Viewer | Visible private / GPU-local MiB | Hidden private / GPU-local MiB | Restored private / GPU-local MiB | Hidden CPU cores |
| --- | ---: | ---: | ---: | ---: |
| Synchronous control | 278.3 / 165.4 | 278.3 / 165.4 | 265.8 / 165.4 | 0.008 |
| Queued with retirement | 297.5 / 184.3 | 263.9 / 40.1 | 321.1 / 207.4 | 0.000 |

The bounded queue increased steady private memory by about 19 MiB in the continuous runs. The restored snapshot exceeded the initial visible allocation. One lifecycle cannot establish steady-state retention across repeated resumes. The synchronous comparison is the isolated GPU viewer. Measurements of the shipping launcher and poster-only baseline are in the [Home and Library investigation](https://github.com/carbon-mine/carbon-desktop/pull/314).

## Integration boundary

The worker makes blocking Media Foundation reads on one MTA thread with a protected D3D11 context. The paint path consumes prepared textures; it never waits for the reader's next sample. Four ready frames plus one displayed frame use five reusable 960 × 540 BGRA output textures, about 9.89 MiB before alignment. A prior-generation displayed texture can coexist briefly with the new pool. Driver surfaces and the decoder's NV12 array are additional allocations. Both arms use the same decoder, color conversion and compositor. This is an application-owned producer using synchronous source-reader semantics. [Scheduler source](../../tools/experiments/windows-scenery-surface/async_scheduler.h) · [Microsoft source-reader modes](https://learn.microsoft.com/en-us/windows/win32/medfound/using-the-source-reader-in-asynchronous-mode) · [Direct3D 11 threading](https://learn.microsoft.com/en-us/windows/win32/direct3d11/overviews-direct3d-11-render-multi-thread-intro)

| Production decision | Evidence or next gate |
| --- | --- |
| Integrate the bounded producer behind an opt-in Windows path | It removes the seek from GUI paint, preserves exact sequence and passes the source-pixel comparison. Keep the still poster visible through cold start and restoration. |
| Improve restore and redraw before enabling it | Try the closest verified keyframe and presenting the first valid successor before all four slots fill. Compare restore latency and underruns at several GOP positions. Schedule source deadlines instead of requesting every display refresh. |
| Qualify the integration in the actual Home window | Trace present cadence while interacting, switching scenes, hiding, restoring and moving between monitors. Exercise repeated cycles, long idle, full occlusion, resize, device loss, cancellation of a stalled read, and poster fallback. Measure CPU, GPU-local/private memory and power on AC and battery. |
| Keep capability and asset choices independent | The result covers the Intel Windows x64 prototype with this known 60 Hz clip and 120-frame GOP. Derive cadence/keyframes from media in a general player. Windows ARM64, a native NVIDIA presentation window, Linux and macOS need their own native qualification. |

## Try the native viewer

Use the [Windows study build instructions](windows-gpu-scenery-surface.md#reproduction) from this branch with the trusted optional Tuscany Villas source. PowerShell 7.4+ and the FFmpeg/libx264 build identified in the [asset report](windows-gpu-scenery-loop.md#reproduce) are required. Building and running the study uses temporary files. The review script verifies the original and regenerated SHA-256 and deletes its candidate on exit.

```powershell
$study = (Resolve-Path tools/experiments/windows-scenery-surface).Path
& "$study/review_async.ps1" -StudyExe $exe -SourceClip $source
```

To reproduce the measurements, encode the [same candidate](windows-gpu-scenery-loop.md#reproduce) once. Use fresh output paths and an unobstructed 96-DPI native window. The harnesses require Python with NumPy, Pillow and pywin32. Run timing, held captures and lifecycle witnesses sequentially.

```powershell
python "$study/loop_window.py" $exe $candidate $queued1 --asynchronous
python "$study/loop_window.py" $exe $candidate $sync1
python "$study/loop_window.py" $exe $candidate $sync2
python "$study/loop_window.py" $exe $candidate $queued2 --asynchronous
python "$study/loop_window.py" $exe $candidate $heldQueued --asynchronous --held
python "$study/loop_window.py" $exe $candidate $heldSync --held
foreach ($held in $heldQueued, $heldSync) {
    python "$study/loop_pixels.py" $held $candidateFirst $candidateLast $sourceFirst $sourceLast
}
python "$study/async_lifecycle.py" $exe $candidate $lifecycle
python "$study/window_retention.py" $exe $candidate $syncMemory surface
python "$study/window_retention.py" $exe $candidate $queuedMemory async
```
