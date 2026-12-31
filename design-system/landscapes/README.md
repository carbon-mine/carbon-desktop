# Native Home landscapes

> Historical record. The GPUI launcher, playback assets and associated review tools were retired after [585d54ae](https://github.com/carbon-mine/carbon-desktop/tree/585d54aec305c4884335397a062d98531d87892c). Paths and commands below refer to that revision. Use the [current runbook](https://github.com/carbon-mine/carbon-desktop/blob/main/docs/implementation.md) for Tauri.


Carbon Home ships ten finished views of six community Minecraft worlds: Tuscany
Hills, Cherry City, Kingdom, Mistral Bay, Nordic Village and Hobbit Hill. Each
view has a bundled 960 × 540 JPEG poster and a 240-frame, 10 fps (24 s) JPEG
frame pack. That bundled pack is the portable fallback: it needs no movie
decoder and plays on Windows, Linux and macOS.

The owner also keeps a separate 2560 × 1440 H.264 60 fps, 1,440-frame package for
the same ten IDs. It is staged beside a launcher as the optional packaged scenery
described in [the GPUI guide](../../docs/gpui.md#package-home-scenery-beside-the-launcher)
and is not committed here, so the same footage is not stored twice at high
quality. Windows decodes that package in-process through Media Foundation; Linux
and macOS keep the bundled JPEG motion until an in-process decoder is qualified
there.

Attribution, the source worlds and their CC BY-SA 4.0 terms, the preset shader
selection for each view, the change notice and the ShareAlike position are in
[NOTICE.md](NOTICE.md). The credit pill on Home shows the world line from each
manifest entry; the build rejects an entry without attribution.

## Views

| View | Family | World | Preset shader |
| --- | --- | --- | --- |
| Tuscany Villas | Tuscany Hills | Tuscany Hills | Photon v1.4 |
| Tuscany Vineyards | Tuscany Hills | Tuscany Hills | Complementary r5.10 + Euphoria |
| Cherry Blossom Plaza | Cherry City | Cherry City | Complementary r5.10 + Euphoria |
| Cherry Blossom Avenue | Cherry City | Cherry City | Photon v1.4 |
| Kingdom North Keep | Kingdom | Kingdom | Photon v1.4 |
| Kingdom Twilight Keep | Kingdom | Kingdom | Complementary r5.10 + Euphoria |
| Mistral Bay Canyon | Mistral Bay | Mistral Bay | Complementary r5.10 + Euphoria |
| Mistral Lagoon Overlook | Mistral Bay | Mistral Bay | Photon v1.4 |
| Nordic Fjord Harbor | Nordic Village | Nordic Village | Photon v1.4 |
| Hobbit Hill Gorge | Hobbit Hill | Hobbit Hill | Complementary r5.10 + Euphoria (Bliss is the world default) |

The catalog order is the chooser order. `Landscape::ALL` is generated from
[manifest.json](manifest.json) at compile time, so the selector, shuffle,
automatic rotation and the first-entry default all follow the same list. No Rust
file names a view.

## Playback measurements

These renderer measurements were taken on the previous seven authored CC0 packs
and are retained as historical evidence for the JPEG frame-pack path. They were
not re-measured for the ten imported packs. Each row covers ten seconds in the
development profile. The probe sampled changed pixels through Win32 PrintWindow
with approximately 12–18 ms capture resolution. CPU came from a separate
four-second interval and includes the probe's command poll.

| Client pixels | Baseline fps | 30 fps pack observed fps | Baseline interval p50 / p95 | Updated interval p50 / p95 | CPU before / after, % of one core |
| --- | ---: | ---: | --- | --- | --- |
| 704 × 445 | 4.4 | 29.9 | 230 / 255 ms | 36 / 49 ms | 64 / 32 |
| 960 × 540 | 4.1 | 30.0 | 243 / 279 ms | 36 / 48 ms | 68 / 26 |
| 1368 × 720 | 4.0 | 29.4 | 243 / 291 ms | 36 / 54 ms | 68 / 52 |

Paused captures stayed pixel-stable, including after minimizing and restoring.
Resuming advanced the image again. At the widest size, 48 fps and 60 fps authored
Riverside packs yielded 42.9 and 52.1 observed changes per second respectively.
Source cadence, window capture cadence and physical display presentation are
distinct measurements.

## Rebuilding the scenery

The checked-in views are imported finished assets. They carry no `bake` entry,
so the authored-scene baker never overwrites them and `npm run bake` in
`tools/landscapes` is a clean no-op for the current catalog. The authored voxel
sources remain available for Carbon-original scenes. [Materials, source links and
reuse terms for those authored assets](../../tools/landscapes/assets/ASSETS.md).

The ten-view package is rebuilt from a licensed capture set with the scenic
recorder and encoder under `tools/scenic-capture`. The encoder crossfades the tail
overlap into the opening frames, writes the 2560 × 1440 H.264 loop and poster, and
emits the stride-6 960 × 540 JPEG pack and matching poster that are committed
here:

```sh
python tools/scenic-capture/encode_scenery.py \
  --config tools/scenic-capture/presets.json \
  --avc-dir <avc1440_dir> --bundled-dir design-system/landscapes \
  --encoder x264 --crf 24 --bundled-quality 62
node tools/landscapes/check-loop.mjs <avc1440_dir>/<id>.mp4
python scripts/stage-scenery-package.py --source <avc1440_dir> --output <exe_output_dir> --fps 60 --frames 1440
```

`check-loop.mjs` records adjacent-frame RGB error on a 384 × 216 image, including
the highest 24 × 18 block error at the join, and fails when the join exceeds the
95th percentile for the full clip. The staging script copies `<id>.mp4` and
`<id>.jpg` for every catalog view, prints each SHA-256 and writes the version 1
package manifest. It does not render, encode or download anything.

For the JPEG playback path, each `.frames` file starts with a little-endian
32-bit frame count followed by `count + 1` little-endian 32-bit offsets relative
to the first byte of the JPEG payload. Each successive pair defines one
independent image, including the terminal offset. Playback needs only the current
frame and one decoded successor. JPEGs are decoded on demand. The desktop does
not need Chrome, Three.js or an online service to show these scenes.

The `bake` authoring path still supports Carbon-original scenes. `--size
WIDTHxHEIGHT` and `--view ID` re-author a bundled poster and frame pack in place,
and the AVC exporter can write a new external directory. Those commands do not
apply to the imported views, which omit `bake` and are never overwritten.

## Add a bundled view

Add its offline JPEG poster, optional frame pack and an entry in
[manifest.json](manifest.json). Each view has a stable lowercase ID, a stable
family shared by the perspectives of one world, a human-readable name and
attribution. Keep IDs stable across visual revisions so saved choices reopen. A
single-angle scene needs one entry. A second angle gets another entry in the same
family. The order in the manifest is the chooser order.

Include both `frames` and `fps` for motion. Omit both for poster-only artwork. The
build accepts 1–60 frames per second. Carbon ships the current ten views at 10
with `"playback":"loop"`. Forward loops continue through the last-to-first seam
in sequence. Omitting the field preserves the original back-and-forth playback
for existing assets. The build requires regular local assets and rejects
duplicate IDs, missing attribution, unsafe filenames and unsupported manifest
versions. Initial display and motion-decoding recovery use the checked-in poster.
Pausing retains the current camera frame. Each frame pack is decoded off the UI
thread, one image at a time. The previous atlas image is retired after painting.
Hidden and reduced-motion behavior is controlled by the Home view's playback
state. A saved ID that is no longer in the catalog resolves to `None` and the
next launch draws a fresh pick, so an old stored scene name cannot block Home.

Run `cargo test --locked -p carbon-desktop-gpui --lib`. The build also compiles a
test-only catalog with an additional scenic-only perspective. The test locates it
through the same catalog scan, checks its family, opens its packaged poster and
motion stream, selects it with the production shuffle algorithm, and confirms it
stays outside the shipped chooser. Ordinary builds use the assets directly and
skip the artist's bake. Forks can provide their own compatible poster and frame
pack without changing the native renderer or launcher UI.

The optional `bake` object identifies an explicit authoring source and camera, for
example `{"source":"farmland","camera":"overhead"}`. Stable view IDs can be
renamed independently of this binding. The authoring source registry maps names
to actual local geometry modules and camera vectors. The build rejects unknown
sources and cameras. Imported finished assets omit `bake` and are never
overwritten by the baker.
