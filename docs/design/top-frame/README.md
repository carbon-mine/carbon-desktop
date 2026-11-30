<!-- SPDX-License-Identifier: MPL-2.0 -->

# CDESK-113 Slice 1 — shared top frame review captures

Owner visual review set for the frame foundation. This is not a merge approval:
CDESK-113 requires owner approval of the Slice 1 composition before merge, and
Slices 3–5 (drawn captions, macOS traffic-light inset, Linux CSD) remain
separately gated.

## Build

- Branch `codex/cdesk113-frame-foundation`, commit `4ba9dcf`, based on
  `origin/main` `e281acb`.
- Native window decorations on every platform. Window bounds, minimum size, DPI
  policy and the Windows File/View menu are unchanged.
- One shared non-wrapping frame row for Home and Library, rendered above the
  body. Home keeps Scenery/Pause/Shuffle in one hero row; the duplicate hero
  brand, switcher, Back and account controls are removed.

## Captures

All images are the real native GPUI launcher on Windows 11 at 100% scale,
captured from a disposable synthetic fixture library (`--seed-fixtures default`
plus `CARBON_README_SCREENSHOT=1`, which permits forcing the window size). No
real account, save, library or licensed media was opened. Each image is the full
window via DWM extended frame bounds and passed the capture script's stability
and non-uniformity checks.

| File | Surface | Client size (logical px) | Breakpoint | Appearance |
| --- | --- | --- | --- | --- |
| `home-wide.png` | Home | 1080 × 801 | Wide (≥1040) | Dark |
| `home-compact.png` | Home | 506 × 801 | Narrow (<560) | Dark |
| `library-wide.png` | Library | 1080 × 801 | Wide (≥1040) | Dark |
| `library-compact.png` | Library | 506 × 801 | Narrow (<560) | Dark |
| `home-wide-light.png` | Home | 1080 × 801 | Wide (≥1040) | Light |
| `home-compact-light.png` | Home | 506 × 801 | Narrow (<560) | Light |
| `library-wide-light.png` | Library | 1080 × 801 | Wide (≥1040) | Light |
| `library-compact-light.png` | Library | 506 × 801 | Narrow (<560) | Light |

At narrow widths the labels drop: the Home/Library tabs become `H`/`L`
monograms with unchanged accessible names, roles and selected state, and every
other control stays inline at 32 px. No overflow popup is added in Slice 1
(Slice 2 owns it).

Measured glyph/chip contrast (WCAG 2.x, pixel-sampled from these captures):
Home selected 13.68:1, Home unselected 15.38–17.33:1, Library selected
9.43–13.45:1, Library unselected 12.70–17.04:1, at 400, 480, 506, 560, 620,
736, 900, 1040 and 1080 client px in both appearances. The only sub-4.5:1 value
is the *disabled* Home-unselected tab in light appearance while an owned modal
dims the frame (4.23:1, exempt under WCAG 1.4.3); its glass token belongs to
CDESK-111.

## Known limits of this evidence

- Windows x64 only. Windows ARM64 and Linux are covered by hosted build/test;
  no ARM64, X11, Wayland or macOS runtime capture exists here.
- On Linux the frame additionally carries File and View buttons, which the plan
  folds into one menu in Slice 2. At narrow widths (below roughly 490 px) that
  combination is expected to clip; it is unverified on hardware and recorded as
  a Slice 2 item rather than claimed as covered.
- The "Carbon Desktop" wordmark now appears in the native title bar only; the
  client frame keeps the brand mark. The Home frame band stays a dark glass
  band in light appearance. Both are owner judgement calls.
- UIA tree verified with `scripts/check-gpui-uia.ps1`; AT-SPI, Narrator/VoiceOver
  journeys and non-100% display scaling remain open under CDESK-62.
