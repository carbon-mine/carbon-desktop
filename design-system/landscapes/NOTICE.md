# Home landscape credits and licence

<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

The ten bundled Home views are rendered footage of six community Minecraft
worlds published by [OvercastCommunity/CommunityMaps]. The world builds are
licensed [CC BY-SA 4.0]. The bundled posters (`<id>.jpg`) and motion packs
(`<id>.frames`) are adaptations of that world material and are distributed under
the same [CC BY-SA 4.0] licence, not the MPL-2.0 licence that covers the Carbon
Desktop source code. `manifest.json`, `README.md` and this notice are product
metadata and remain under the repository licence.

Every published view was rendered, edited, downscaled and re-encoded. The change
notice is: captured at 3840x2160 in Fabric 1.21.1, supersampled down to a
2560x1440 H.264 60 fps 1,440-frame loop, then reduced to the bundled 960x540
JPEG frame pack (240 frames at 10 fps, 24 s) with a cosine tail crossfade for a
seamless loop and a matching JPEG poster. ShareAlike therefore applies to these
bundled images: if you redistribute or adapt them, credit the creators, link the
licence, indicate your changes and license your adaptation under CC BY-SA 4.0.
The launcher code is separate and remains MPL-2.0.

## Worlds

| World | Recorded authors and contributors | Views | Source |
| --- | --- | --- | --- |
| Tuscany Hills | Zynnphony (XML by zzuf) | Tuscany Villas, Tuscany Vineyards | [CommunityMaps] |
| Cherry City | minuyo and Alphaboy98yt (XML by Eliminate) | Cherry Blossom Plaza, Cherry Blossom Avenue | [CommunityMaps] |
| Kingdom | MCFilms and dennisbuilds | Kingdom North Keep, Kingdom Twilight Keep | [CommunityMaps] |
| Mistral Bay | Juiceswl (XML by _Pear) | Mistral Bay Canyon, Mistral Lagoon Overlook | [CommunityMaps] |
| Nordic Village | killtrixy, k6ren, and Tundren (XML by Javg_) | Nordic Fjord Harbor | [CommunityMaps] |
| Hobbit Hill | Kurbi_ (with samschaap, Cazadorian, and Technodono) | Hobbit Hill Gorge | [CommunityMaps] |

## Rendering stack

The capture preset records the actual shader for every viewpoint. These are the
published views, not the worlds' preset defaults:

| View | World | Rendering |
| --- | --- | --- |
| Tuscany Villas | Tuscany Hills | Photon Shader v1.4 |
| Tuscany Vineyards | Tuscany Hills | Complementary Unbound r5.10 + Euphoria Patches 1.11.2 |
| Cherry Blossom Plaza | Cherry City | Complementary Unbound r5.10 + Euphoria Patches 1.11.2 |
| Cherry Blossom Avenue | Cherry City | Photon Shader v1.4 |
| Kingdom North Keep | Kingdom | Photon Shader v1.4 |
| Kingdom Twilight Keep | Kingdom | Complementary Unbound r5.10 + Euphoria Patches 1.11.2 |
| Mistral Bay Canyon | Mistral Bay | Complementary Unbound r5.10 + Euphoria Patches 1.11.2 |
| Mistral Lagoon Overlook | Mistral Bay | Photon Shader v1.4 |
| Nordic Fjord Harbor | Nordic Village | Photon Shader v1.4 |
| Hobbit Hill Gorge | Hobbit Hill | Complementary Unbound r5.10 + Euphoria Patches 1.11.2 |

All views also used Fabric 1.21.1 with Sodium, Iris, Falling Leaves, Subtle
Effects, Particular and Better Leaves. Mistral Bay Canyon, Mistral Lagoon
Overlook and Nordic Fjord Harbor also used Wakes. Bliss v2.1.2 is the preset's
world default, but every published viewpoint requested Complementary Unbound and
Euphoria instead, so Hobbit Hill Gorge is a Complementary render.

[Photon Shader v1.4][Photon] (SixthSurge) and [Complementary Unbound r5.10][Complementary]
(EminGT) permit recorded gameplay footage; [Euphoria Patches 1.11.2][Euphoria]
(SpacEagle17) is the patcher applied on top and is MPL-2.0. [Subtle Effects][Subtle]
(MincraftEinstein) permits video and stream use with project credit; it is
credited here, and its mod assets are not redistributed. No shader pack or mod
archive is included in this repository.

Minecraft is a trademark of Mojang Studios. Carbon Desktop is not affiliated
with or endorsed by Mojang or Microsoft.

[OvercastCommunity/CommunityMaps]: https://github.com/OvercastCommunity/CommunityMaps
[CommunityMaps]: https://github.com/OvercastCommunity/CommunityMaps
[CC BY-SA 4.0]: https://creativecommons.org/licenses/by-sa/4.0/
[Photon]: https://modrinth.com/shader/photon-shader/version/BnGklH5y
[Complementary]: https://modrinth.com/shader/complementary-unbound/version/QJiYQisE
[Euphoria]: https://modrinth.com/mod/euphoria-patches/version/i5Yuafoq
[Subtle]: https://github.com/MincraftEinstein/SubtleEffects
