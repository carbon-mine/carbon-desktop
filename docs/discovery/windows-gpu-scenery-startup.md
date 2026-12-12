<!-- SPDX-License-Identifier: MPL-2.0 -->
# Why Tuscany Villas opened on a corrupt frame

CDESK-66 · Native Windows x64 · 10 December 2026 · Follow-up to the [GPUI compositor experiment](windows-gpu-scenery-surface.md)

**The optional Tuscany Villas H.264 opening exceeded what the Intel hardware path could submit.** The native decoder received the correct compressed picture. Software decoding and the NVIDIA hardware decoder both showed the correct opening. On Intel Iris Xe, the first acceptable picture was source frame **130**, 2.166667 seconds into the scene. A short, lower-burst 1440p60 derivative opened correctly on the same Intel adapter and GPUI executable. This supports qualifying the encoded media before switching the launcher to hardware presentation.

![Three matching crops of Tuscany Villas. The package poster and the derivative's native GPUI first frame show the village. The original first frame on Intel is gray and corrupt.](windows-gpu-scenery-startup.png)

The left image is the optional package's JPEG. The other two are the same crop from independently captured native client windows. The green label is a GPUI overlay. This comparison is a cropped and annotated adaptation of Tuscany Hills by Zynnphony (XML by zzuf), licensed [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). [Capture and world credits](../../design-system/landscapes/NOTICE.md)

## Which media is affected

The ordinary offline distribution contains ten JPEG posters and ten JPEG frame packs. All ten bundled openings matched their own poster exactly at 14,400 sampled RGB locations. The optional 1440p60 H.264 package is a separate input. Its ten opening posters gave mean absolute errors of 2.14–2.71 per 8-bit RGB channel against their respective software-decoded videos.

FFmpeg software and D3D11VA were then asked to decode each optional clip's first frame with hard failure on decoder errors. Nine of ten Intel results and all ten NVIDIA results matched the software reference exactly at the sampled grid. Only Tuscany Villas failed on Intel. Its first packet was 3,513,978 bytes. The largest passing opening was Tuscany Hills at 3,125,936 bytes. These observations bound two examples on these drivers. They do not define a universal limit. [Per-scene hashes and results](../../tools/experiments/windows-scenery-surface/startup-catalog.csv)

## Source, decoder and renderer

The machine and software match the original Windows study. The Intel adapter was Iris Xe 8086:46a6, driver 32.0.101.7088. The second adapter was GeForce RTX 3050 Ti Laptop 10de:25a0, driver 32.0.16.2124. Each headless hardware run requested that physical adapter and the same D3D11 conversion code as GPUI. The separate native GPUI witness used the Intel adapter selected by the launcher dependency.

1. **Compressed source.** The Media Foundation MPEG-4 reader returned the same coded slice bytes as the MP4 for all 185 inspected original packets, including the first IDR. The first compressed sample contained SPS, PPS, SEI and one 3,513,229-byte IDR slice. All presentation times matched after accounting for the source reader's constant +33.3333 ms offset. Its first output timestamp, 33.3333 ms, therefore represents source frame zero. The prior report’s unadjusted three-second cross-check was about two source frames apart. Its exact equality between GPUI arms remains valid. [Media Foundation sequence headers](https://learn.microsoft.com/en-us/windows/win32/medfound/mf-mt-mpeg-sequence-header-attribute) · [Packet and frame oracle](../../tools/experiments/windows-scenery-surface/analyze_startup.py)
2. **Software reference.** With DXVA and hardware transforms disabled, Media Foundation's sampled NV12 luma matched FFmpeg software luma exactly for all 185 source frames. This excludes a missing first access unit in the inspected demuxed stream.
3. **Hardware submission.** FFmpeg build `cebe0b577e`, forced onto Intel D3D11VA, reported `Failed to build bitstream` on the original opening. In that build the diagnostic is emitted when the next slice plus its start code exceeds the remaining decoder bitstream buffer. The NVIDIA run succeeded. This pins the FFmpeg failure to submission capacity. The same first-frame pattern and passing derivative implicate the hardware-input path for Media Foundation. Its internal transform did not expose an equivalent specific error in this probe. [FFmpeg’s exact buffer-size check](https://github.com/FFmpeg/FFmpeg/blob/cebe0b577e/libavcodec/dxva2_h264.c#L339-L342)
4. **Presentation.** Each hardware frame was converted to the same 960 × 540 SDR BGRA output as the native renderer. A 160 × 90 grid from that output was compared to the same grid of the timestamp-aligned software decode. The pre-existing thresholds were mean absolute error ≤12 and correlation ≥0.95. Each reopened run released the reader and video textures, shut down Media Foundation and reopened on the retained renderer device. [Native sampler](../../tools/experiments/windows-scenery-surface/startup.cpp) · [Per-frame scores](../../tools/experiments/windows-scenery-surface/startup-frame-scores.csv)

| Input and decoder | First valid source frame | Cold and reopened results |
| --- | ---: | --- |
| Original, Intel Media Foundation D3D11 | 130 at 2.166667 s | Frames 0–129 failed. Frames 130–184 passed on both runs. Frame 129 had mean error 91.63, frame 130 had 3.41. |
| Original, NVIDIA Media Foundation D3D11 | 0 | All 185 passed twice. |
| Lower-burst derivative, Intel Media Foundation D3D11 | 0 | All 160 passed twice. The independent native GPUI capture also passed at first presentation. |

Holding the poster until original Intel frame 130 would conceal the corruption but create a visible camera jump. Poster-to-first-valid mean RGB error was 20.85 with correlation 0.8505. The derivative's first Intel frame gave 3.07 and 0.9972 against the same original poster. Its full clipped first-frame GPUI witness was identical in both presentation arms and reached 3.68 mean RGB error and 0.9970 correlation against its own independently decoded source over 462,964 visible pixels.

The design-time FFmpeg/libx264 trial re-encoded the first 195 original frames at the same dimensions and frame rate. It reduced the first coded slice from 3,513,229 to 1,529,483 bytes. SSIM over all 195 full-size frames was 0.987706 against the original software decode. Several encoder settings changed together. The measured improvement belongs to this tested derivative; a single 65 Mbit/s setting cannot guarantee a particular frame size. This short derivative did not exercise a complete loop or validate the other nine clips at every keyframe.

## What remained after release

The [complete 24-second candidate qualification](windows-gpu-scenery-loop.md) now covers all 1,440 decoded frames, cold starts at every keyframe, native wrap timing, full-size image quality and measured optional package cost.

Two release/reopen cycles retained the same D3D11 renderer device, then released that device. The reference harness intentionally mapped frames to score them. It recorded whole-process private commit and DXGI's per-process local/nonlocal segment usage. No decode or paint was requested during each two-second idle interval. Both original GPU cases registered zero additional process CPU ticks during those four between-cycle idle intervals. Short counters cannot establish long-duration power consumption. [Raw lifecycle snapshots](../../tools/experiments/windows-scenery-surface/startup-lifecycle.csv) · [DXGI process usage](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_4/nf-dxgi1_4-idxgiadapter3-queryvideomemoryinfo)

| Original, first cycle | Private MiB after decode → two seconds after media release | DXGI local / nonlocal MiB after decode → after media release | After final device release |
| --- | ---: | ---: | --- |
| Intel | 232.8 → 213.3 | 139.0 / 0 → 20.0 / 0 | DXGI 0 / 0 MiB, private 156.2 MiB |
| NVIDIA | 245.5 → 231.7 | 89.5 / 65.0 → 84.0 / 53.4 | DXGI 0 / 0 MiB, private 175.8 MiB |

Closing the media reader allowed substantially different amounts of graphics memory to return on the two drivers. Releasing the renderer device brought the tracked graphics usage to zero in these isolated processes. The launcher needs its device for its own window. These measurements argue for measuring hidden/paused Home with the device alive. They do not identify which residual pages belong to the driver, runtime or process allocator. This test exercised explicit teardown/reopen. The actual GPUI hidden-window/visibility transition and late asynchronous callbacks remain integration checks.

## Recommended next experiment

Keep the bundled poster/frame pack available offline. Qualify each candidate full loop at packaging time using a software reference, the exact opening, every random-access point and the seam. Include Intel and NVIDIA Windows paths, then native Linux, macOS and ARM64. If a clip or decoder is unqualified, keep the poster or the qualified frame pack. In a future frame-ready GPUI implementation, change the visual only after the qualified provider has successfully presented its first eligible frame. The validation threshold here belongs in the test harness, outside the runtime paint loop.

| Approach | Evidence and next decision |
| --- | --- |
| Keep MF/D3D11 and revise authored assets | The derivative worked in the existing native GPUI executable. Trial a full loop and compare detail, size and power before selecting an export recipe. This adds no runtime media package. |
| FFmpeg/libavcodec software fallback | Independently produced a correct source reference. Test sustained CPU, power and surface upload only if the existing JPEG pack cannot meet the product requirement. This machine's FFmpeg was an external design tool. Bundling libraries requires checking the chosen build and notices. [FFmpeg licensing and configurations](https://ffmpeg.org/legal.html) |
| FFmpeg D3D11VA or GStreamer D3D11 | FFmpeg reproduced the Intel submission error. GStreamer documents a D3D11 NV12 output and adapter identity; it was not installed or exercised here. A different wrapper still needs a first-frame hardware witness. [GStreamer D3D11 H.264 decoder](https://gstreamer.freedesktop.org/documentation/d3d11/d3d11h264dec.html) |

## Reproduce

The commands below use an x64 VS Developer PowerShell, Windows SDK, FFmpeg/ffprobe with libx264 and D3D11VA, and Python with Pillow/NumPy. Use fresh output directories outside Git and the original package fingerprint from the catalog CSV. The diagnostic starts from a regular seekable local MP4. This research executable and all derived clips are separate from the product workspace build.

```powershell
$study = (Resolve-Path tools/experiments/windows-scenery-surface).Path
$bundle = (Resolve-Path design-system/landscapes).Path
$clip = Join-Path $package 'tuscany-villas.mp4'
$poster = Join-Path $package 'tuscany-villas.jpg'
New-Item -ItemType Directory $scratch
Push-Location $scratch
cl.exe /nologo /std:c++17 /EHsc /O2 /MD /DNOMINMAX "$study/startup.cpp" /link mfplat.lib mfreadwrite.lib mfuuid.lib ole32.lib d3d11.lib dxgi.lib
New-Item -ItemType Directory original
foreach ($mode in 'packets','software','surface') {
    ./startup.exe $mode $clip "original/$mode" 185 8086 46a6
    if ($LASTEXITCODE) { throw "Failed $mode" }
}
python "$study/analyze_startup.py" $clip original $poster
python "$study/catalog_startup.py" $bundle $package
ffmpeg -nostdin -v error -threads 2 -i $clip -map 0:v:0 -an -frames:v 195 -c:v libx264 -threads 3 -preset fast -crf 18 -maxrate 65M -bufsize 65M -g 120 -sc_threshold 0 -pix_fmt yuv420p -n limited.mp4
Pop-Location
```

For the NVIDIA run, use vendor/device `10de 25a0` in a fresh result directory. For the derivative use `limited.mp4` and 160 samples. Reuse the [existing GPUI study executable and pixel checker](windows-gpu-scenery-surface.md#reproduction) with `measure.py --first-sample` and a frame-zero FFmpeg reference. The original Intel case is an expected negative control. The Windows desktop and heavy linker are unnecessary for the headless packet/lifecycle probes.
