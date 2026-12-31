# Static Library artwork

The ten WebP files are adaptations of the six community maps credited in [the landscape notice](../../design-system/landscapes/NOTICE.md). Each is shared under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). The source repository is [OvercastCommunity/CommunityMaps](https://github.com/OvercastCommunity/CommunityMaps). See views.json for authorship, selected seconds and SHA-256 hashes per view.

The source for each image was the matching 2560 × 1440, 60 fps BT.709 local H.264 render identified in tools/scenic-capture/presets.json. Selection used 3, 7, 11, 15 and 19 second contact sheets. A second sequential decode verified the full-range RGB24 hash at the chosen second. FFmpeg scaled the lossless sample to 1920 × 1080 using Lanczos and encoded WebP at quality 88. Banner crops use 50% horizontal and 22% vertical focus. The original footage and legacy GPUI frame packs remain unchanged.
