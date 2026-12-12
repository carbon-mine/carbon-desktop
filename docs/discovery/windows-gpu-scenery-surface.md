<!-- SPDX-License-Identifier: MPL-2.0 -->
# Presenting H.264 scenery in the Windows GPUI compositor

10 December 2026 · CDESK-66 · Carbon base `aeb2ee8` · GPUI 0.2.2

**A native Windows GPUI window displayed Tuscany Villas directly from a D3D11 decoder texture, with its own foreground and clipping intact.** The three-second frame matched the readback control pixel for pixel. The original video's first returned samples were visibly corrupt on this path. Keep first-frame validity and the poster transition as release gates.

![Captured GPUI window. Tuscany Villas is clipped to the rectangular inset beneath a separate green GPUI foreground control.](windows-gpu-scenery-surface.png)

The screenshot is a cropped/downscaled adaptation of Tuscany Hills by Zynnphony (XML by zzuf), from the Tuscany Villas render. The screenshot is distributed under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). See the [world, shader and capture credits](../../design-system/landscapes/NOTICE.md).

## Where decoded surfaces enter GPUI

The [startup and resource-lifetime follow-up](windows-gpu-scenery-startup.md) pins the first correct original Intel frame to source index 130, shows why a lower-burst derivative opened correctly, and compares both GPUs with software decoding. It also corrects the 33.3333 ms source-reader timestamp offset in the absolute reference alignment below.

The earlier FFmpeg experiment sent D3D11 frames to a null sink. It proved little about compositing in a real launcher window. In GPUI 0.2.2 the Windows surface batch returns without drawing, and the public surface element accepts CVPixelBuffer on macOS only. This experiment patches a disposable copy of the locked crate, preserving its Apache 2.0 notice. The Rust example links the launcher's actual GPUI dependency in a separate executable. No shared registry, launcher package or dependency lock changes are required. [Earlier Home study](https://github.com/carbon-mine/carbon-desktop/blob/c690c81433b3b8d5ec6f20b3ab38c8349707304c/docs/discovery/combined-home-library-playback.md) · [GPUI surface element](https://docs.rs/crate/gpui/0.2.2/source/src/elements/surface.rs) · [Windows renderer](https://docs.rs/crate/gpui/0.2.2/source/src/platform/windows/directx_renderer.rs)

1. A GPUI canvas inserts a surface primitive into the scene at its own draw order. The renderer hook receives GPUI's D3D11 device, immediate context, swap-chain backbuffer, pixel bounds and effective clip. The device enables video support and multithread protection. GPUI retains responsibility for window presentation. [Research patch](../../tools/experiments/windows-scenery-surface/patch-gpui.py) · [Example window](../../tools/experiments/windows-scenery-surface/window.rs)
2. Media Foundation’s Source Reader receives the same device through an IMFDXGIDeviceManager. Every returned sample must expose an IMFDXGIBuffer, same-device NV12 texture and valid subresource index. The probe selects the actual decoder array slice and uses D3D11 video processing to convert limited-range BT.709 NV12 to full-range SDR BGRA at 960 × 540. [Device-manager contract](https://learn.microsoft.com/en-us/windows/win32/medfound/mf-source-reader-d3d-manager) · [DXGI resource and subresource](https://learn.microsoft.com/en-us/windows/win32/api/mfobjects/nf-mfobjects-imfdxgibuffer-getsubresourceindex) · [Video processor blit](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11videocontext-videoprocessorblt)
3. The **surface arm** copies a clipped rectangle directly from the conversion texture to the GPUI backbuffer. The **readback arm** stages the same converted frame, maps it for CPU access, uploads the mapped pixels to a second texture, then performs the identical backbuffer copy. Both draw later GPUI primitives over the footage and present through the window's existing swap chain. This isolates the CPU round trip after conversion. The shipping reader also performs CPU color conversion and uses GPUI's image atlas. [Two-arm implementation](../../tools/experiments/windows-scenery-surface/surface.cpp) · [GPU region copy](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11devicecontext-copysubresourceregion)

## Native pixel and performance evidence

The Windows 11 Pro 26300 x64 host had an i9-12900HK (20 logical processors). GPUI chose Intel Iris Xe PCI 8086:46a6, driver 32.0.101.7088. An RTX 3050 Ti Laptop GPU was also installed. The owned client measured 1,024 × 608 physical pixels at 96 DPI on an SDR desktop under the High performance power plan. The Rust/GPUI executable used the workspace development profile. MSVC compiled the C++ hook with /O2. Each run used one visible trial window and the same local 2,560 × 1,440, 60 fps, 24-second H.264 High clip.

At the three-second landmark, both arms returned PTS 2.9999999 s from the original video. Their entire clipped video rectangles matched exactly, including the separate opaque label. The right and bottom masked strips contained only the expected background color. Against FFmpeg’s independently decoded, bilinear-scaled RGB reference the check compared 462,964 unobscured pixels. Mean absolute error was 4.23 per 8-bit channel and RGB correlation was 0.9954. Scaling and color conversion may differ between FFmpeg and the video processor. [Pixel check](../../tools/experiments/windows-scenery-surface/compare_pixels.py)

Four independent processes ran in surface → readback → readback → surface order. The sampler read whole-process kernel/user CPU time and committed private bytes every 250 ms, then summarized seconds 3 to 12. One core means one CPU-second per wall-second. Frame counts, map counts and maximum inter-decode-start gap cover the full 14-second run, including startup. These gaps are application observations, not scanout timing or input latency.

| Run | CPU cores | Median private MiB | Frames / GPUI paints | CPU readbacks | Logical round trip MiB | Max decode-start gap |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Surface 1 | 0.287 | 283.8 | 832 / 2,286 | 0 | 0 | 49.14 ms |
| Readback 2 | 0.314 | 266.0 | 827 / 2,269 | 827 | 3,270.8 | 89.84 ms |
| Readback 3 | 0.294 | 264.0 | 831 / 2,281 | 831 | 3,286.7 | 86.85 ms |
| Surface 4 | 0.230 | 275.9 | 832 / 2,286 | 0 | 0 | 49.30 ms |

Each mapped frame costs two logical passes across a 960 × 540 × 4-byte buffer, equivalent to 237.3 MiB/s at 60 fps. The direct arm eliminated those application-level transfers. Both arms processed about 59–60 source frames per second. The direct runs used slightly less CPU and **more** private committed memory in this sample. These four short runs do not establish a general CPU or RAM saving. They do establish that the visible path needs no application CPU mapping, color conversion or upload. Driver-internal copying, physical memory traffic, GPU allocations, energy and battery were unmeasured. [Per-run results](../../tools/experiments/windows-scenery-surface/windows-x64-results.csv) · [Sampled process counters](../../tools/experiments/windows-scenery-surface/windows-x64-process.csv)

In a separate 16-second direct run, six one-second Windows GPU Engine samples for this process averaged 22.58% on VideoDecode engine 1, 22.21% on VideoProcessing and 14.61% on 3D. The second VideoDecode engine and dedicated Copy engine registered zero. The nonzero video-decode counter adds hardware-activity evidence to the same-device NV12 check. Engine percentages have separate denominators. A zero dedicated Copy counter does not rule out a GPU region copy on another engine. [Per-engine samples](../../tools/experiments/windows-scenery-surface/windows-x64-engines.csv)

A continuously repainting GPUI example makes compositor work visible. It requested animation frames at the display cadence even when reusing the last texture. The frozen runs serve as pixel witnesses. Production Home's earlier cold/static and active playback measurements used a different viewport, controls, scheduler, decoder and color conversion. Compare each trial with its own control. [Production Home measurements](https://github.com/carbon-mine/carbon-desktop/blob/c690c81433b3b8d5ec6f20b3ab38c8349707304c/docs/discovery/combined-home-library-playback.md)

## Two startup failures

* Opening the Source Reader during GPUI paint on the window's STA reentered the renderer. The native panic stack went through Media Foundation transform enumeration, COM message dispatch, another window paint and GPUI’s already-borrowed renderer. A persistent MTA worker now owns MF startup, source creation, reads and release. The drawing hook waits for the worker in this study. Production should receive a frame-ready notification and draw the latest eligible frame without waiting in paint.
* The first same-device NV12 surface from the original file held visibly corrupt gray imagery beneath the correct foreground control. The image remained corrupt at one second. At three seconds the reference check passed. The first MP4 keyframe has PTS zero and DTS −33.333 ms. The next keyframe is at 2.166667 s. Seeking to zero before the first read or after initial type negotiation did not correct the opening capture. The probe also had to handle the initial output-media-type notification and check its format, geometry and cadence. [Source Reader flags](https://learn.microsoft.com/en-us/windows/win32/api/mfreadwrite/ne-mfreadwrite-mf_source_reader_flag) · [Source Reader seeking](https://learn.microsoft.com/en-us/windows/win32/api/mfreadwrite/nf-mfreadwrite-imfsourcereader-setcurrentposition)

A lossless container remux shifted the first packet from PTS/DTS 0/−33.333 ms to 33.333/0 ms. Both files had identical Annex B H.264 payload SHA-256 `170d7c1a495d6e4a932eae08f710f2e7250aaaa0e49c4c7ad7a59b36ae9e81ac`. On both files the decoder gave the probe a first sample at 33.333 ms and both presentation arms showed the same corrupt pixels. Compared with the expected first source image, mean absolute channel error was 91.08 and correlation was −0.195. The remux did not correct startup. The evidence does not identify the responsible transform, source-reader behavior or driver. Test the selected decoder and first compressed access units separately before qualifying a poster-to-video transition.

To reproduce the startup diagnostic, use the same executable with `measure.py --first-sample` on the original and remuxed clips. Remove `-ss 3` from the reference decode to select the first source frame. The pixel check is expected to fail for this observed adapter/input combination. Create the diagnostic remux with `ffmpeg -i input.mp4 -map 0:v:0 -c copy -avoid_negative_ts make_zero -use_editlist 0 output.mp4`.

## Reproduction

Use native Windows x64, a 96 DPI SDR display, x64 Visual Studio Developer PowerShell 7.4+, Python with NumPy/Pillow and FFmpeg. Set the paths below to fresh output directories, the locally cached locked GPUI crate and the trusted optional Tuscany Villas MP4. Its SHA-256 is `17a0e7f670163736f8c6ea53820a53dbdfc12dd6a95f46821765fee9a227ca6e`. The video is distributed separately. The timed trials finish before the 24-second loop boundary.

```powershell
$study = './tools/experiments/windows-scenery-surface'
cargo fetch --locked
& "$study/build.ps1" -Scratch $newBuildFolder -GpuiSource $cachedGpui022
$exe = Join-Path $newBuildFolder surface-study.exe
python "$study/measure.py" $exe $clip $newFrozenFolder --frozen
ffmpeg -nostdin -v error -ss 3 -i $clip -frames:v 1 -vf 'scale=960:540:flags=bilinear,format=rgb24' -update 1 $referencePng
python "$study/compare_pixels.py" "$newFrozenFolder/1-surface/client.png" "$newFrozenFolder/2-readback/client.png" $referencePng
python "$study/measure.py" $exe $clip $newTimingFolder
python "$study/summarize.py" $newTimingFolder
& "$study/sample_engines.ps1" -Exe $exe -Clip $clip -OutputDir $newEngineFolder
```

## Next engineering gate

Keep the current playback defaults while trialling an opt-in, poster-first provider. Use an asynchronous producer with bounded GPU texture ownership, frame-ready presentation and an explicit late-frame policy. Gate the first frame and loop seam on decoded-image evidence. Verify frame lifetime and resource release through pause, hide, minimize, resize, device loss and restoration. Then compare release-profile Home against the existing launcher with the same input, viewport and cadence. Measure input latency, process/GPU memory and energy separately.

This probe covers one opaque rectangular SDR video plane and one Windows x64 adapter. Rounded clipping, transforms, opacity, glass blur, HDR, mixed DPI, adapter migration and untrusted content need separate qualification. Linux, macOS and Windows ARM64 need native device and compositor trials. The Home layout remains an independent owner decision.
