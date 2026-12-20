<!-- SPDX-License-Identifier: MPL-2.0 -->
# Tuscany Villas full-loop qualification

CDESK-66 · 10 December 2026 · Optional H.264 package · Windows x64

The [queued playback decision and native review viewer](windows-gpu-scenery-async.md) follow up on the synchronous rewind measured here.

**The complete candidate fixed the Intel opening and restarted on the correct image.** Two independent encodes produced the same 24-second file. Intel and NVIDIA decoded all 1,440 frames identically to the software decoder. In native Intel GPUI the image after wrapping matched the initial image pixel for pixel. Two costs remain for the product decision: the candidate adds **30.91 MiB** to the package, and a synchronous rewind took as long as **52.82 ms** between ready frames.

![Native-pixel crops of the last and restarted Tuscany pictures from the same GPUI window. A third panel amplifies per-channel differences twelve times, revealing mostly fine surface detail.](windows-gpu-scenery-loop.png)

The two native crops show the same 362 × 196 physical pixels without scaling. The difference image uses absolute RGB changes multiplied by twelve. Figure adapted from Tuscany Hills by Zynnphony (XML by zzuf), distributed under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). [World and capture credits](../../design-system/landscapes/NOTICE.md)

## Asset and package cost

The input was the existing optional 2,560 × 1,440 Tuscany Villas MP4 with the authored loop already applied. The experiment measures the additional loss of a transcode from this packaged source. The earlier 3,840 × 2,160 capture was outside this comparison. The source and candidate both contained exactly 1,440 distinct presentation timestamps at 60 fps over 24 seconds, with the same limited-range BT.709 matrix and primaries and sRGB transfer metadata.

| Measure | Existing optional source | Full candidate |
| --- | ---: | ---: |
| File bytes | 39,706,859 | 72,114,917 |
| File size | 37.87 MiB | 68.77 MiB |
| Largest compressed packet | 3,513,978 bytes | 1,530,232 bytes |
| Random-access pictures | 12, every 130 frames | 12, every 120 frames |
| Complete 21-file package | 332,541,543 bytes | 364,949,601 bytes |

A disposable copy of the complete package had the same manifest and 19 other media assets. Hash comparison identified Tuscany Villas as the only changed entry. The measured increase was 81.62% for this clip, 9.75% for the optional package. Both encodes used the same FFmpeg/x264 build and three encoding threads. They took 60.633 and 59.673 seconds and yielded SHA-256 `7c5af56ce83f6eef463ceddcf22ccae066eb27ea5cc7fd8a0ab66bfa04b618b1`. Reproducibility across other encoder builds or CPUs is unmeasured. [Complete measurements and fingerprints](../../tools/experiments/windows-scenery-surface/windows-loop-results.json)

## Picture quality and random access

FFmpeg compared the full-resolution decoded YUV source and candidate at every frame. Aggregate SSIM was **0.989034**, and PSNR was **42.327 dB**. Frame 1,439 was the lowest-scoring picture for both metrics, at 0.968522 SSIM and 37.71 dB. These results describe fidelity to the existing MP4; they cannot establish subjective equivalence to the capture master. [Per-frame measurements](../../tools/experiments/windows-scenery-surface/windows-loop-frame-quality.csv) · [FFmpeg filter definitions](https://ffmpeg.org/ffmpeg-filters.html#ssim)

Each full Intel Iris Xe and NVIDIA RTX 3050 Ti Laptop D3D11VA decode matched the software decoder's entire 5,529,600-byte NV12 frame payload by digest on all 1,440 frames. A fresh decoder process also started at each of the 12 candidate keyframes on each adapter. Every cold result matched that frame in the software sequence. The original Intel path had failed for the first 130 frames. [Opening diagnosis](windows-gpu-scenery-startup.md) · [Frame comparison method](https://ffmpeg.org/ffmpeg-formats.html#framemd5)

## The native boundary

The same Windows 11 host, 96-DPI 1,024 × 608 client, Intel adapter and direct GPUI presentation path from the earlier study were used. The research-only loop option seeks the existing Media Foundation reader to zero on end-of-stream and verifies the complete 1,440-frame cycle. The renderer retains its device and output texture. GPU presentation performed zero application CPU readbacks. A native window on NVIDIA was outside this test.

| Native witness | First wrap | Second wrap | Observation |
| --- | ---: | ---: | --- |
| 53 s continuous | 17.83 ms | 29.44 ms | 3,172 decoded frames. A separate decoder qualification task overlapped the start and first wrap. |
| 53 s repeat after that task finished | 27.50 ms | 52.82 ms | 3,172 decoded frames. The next frames arrived after 8.07 and 3.90 ms. |
| Separate held-frame capture | — | — | Held the initial, final and restarted frames for owned screenshots. Dwell times are excluded from timing. |

Each gap runs from completion of one decode/conversion to the next. These are application frame-ready intervals; physical scanout was unmeasured. A 60 fps frame occupies 16.67 ms. Correct pixels survived the seek, but the synchronous path did not consistently meet one frame interval. A queued head frame or asynchronous rewind is a separate implementation experiment.

The first and restarted native video rectangles matched **exactly**, including the GPUI foreground control. At 462,964 unobscured pixels, the native first and last frames had correlations of 0.9970 and 0.9971 to their own candidate software references. Across the seam, mean absolute native RGB change was 1.59 per 8-bit channel, and the 99th percentile channel change was six. The same visible rectangle in software gave 1.60 for the candidate and 0.66 for the original. [Pixel check](../../tools/experiments/windows-scenery-surface/loop_pixels.py)

For a whole-loop comparison, every frame was also area-reduced to 160 × 90 before calculating adjacent-frame mean RGB change. The candidate seam was 0.568, at the 44.75th percentile of its ordinary frame changes, compared with 0.209 at the original seam. The candidate frames immediately before and after the seam changed by only 0.024 and 0.056. The result preserves the camera composition while increasing the local change in fine detail at the wrap. The image and metrics support review of that tradeoff independently from the scheduling gap.

## Reproduce

Use the [Windows renderer study build](windows-gpu-scenery-surface.md#reproduction), the [original MP4 fingerprint](windows-gpu-scenery-startup.md), FFmpeg build `cebe0b577e` with libx264/D3D11VA, Python with NumPy/Pillow and fresh temporary paths. The full-quality probe checks both adapters and assumes a 24-second, 1440p60 source.

```powershell
$study = (Resolve-Path tools/experiments/windows-scenery-surface).Path
foreach ($output in $first, $repeat) {
    ffmpeg -nostdin -v error -threads 2 -i $source -map 0:v:0 -an -c:v libx264 -threads 3 -preset fast -crf 18 -maxrate 65M -bufsize 65M -g 120 -sc_threshold 0 -pix_fmt yuv420p -n $output
    if ($LASTEXITCODE) { throw 'Encode failed' }
}
Get-FileHash $first,$repeat
python "$study/loop_quality.py" $source $first $newQualityFolder
python "$study/loop_window.py" $exe $first $newTimingFolder
python "$study/loop_window.py" $exe $first $newHeldFolder --held
```

For each clip, extract the opening with `ffmpeg -ss 0 -i input.mp4 -frames:v 1 -vf "scale=960:540:flags=bilinear,format=rgb24" -update 1 opening.png` and the last picture with `-ss 23.98`. Pass the resulting PNG paths to `loop_pixels.py HELD_DIR CANDIDATE_OPEN CANDIDATE_LAST SOURCE_OPEN SOURCE_LAST`. Use separate fresh output directories for the continuous repeat. [Quality and seek harness](../../tools/experiments/windows-scenery-surface/loop_quality.py) · [Native window harness](../../tools/experiments/windows-scenery-surface/loop_window.py)

**Decision:** the candidate is suitable for a Windows visual review. Before choosing a shipping encode, weigh the 30.91 MiB increase against the repaired opening and compare a smaller recipe from the original render if available. The native scheduler still needs a frame-budgeted wrap. Integrated hide/restore and late-callback testing remain separate from this asset qualification. The product media, manifest and playback defaults were untouched.
