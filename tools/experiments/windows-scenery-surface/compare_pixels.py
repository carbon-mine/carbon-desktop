"""Compare two frozen, owned GPUI client captures with each other and a decoded source frame."""
# SPDX-License-Identifier: MPL-2.0
import argparse
import json
from pathlib import Path

import numpy as np
from PIL import Image


def rgb(path):
    with Image.open(path) as im:
        return np.array(im.convert("RGB"), dtype=np.int16)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("surface", type=Path)
    parser.add_argument("readback", type=Path)
    parser.add_argument("reference", type=Path, help="Reference frame at the selected timestamp, decoded to 960 by 540 RGB")
    args = parser.parse_args()
    a, b, reference = [rgb(p) for p in (args.surface, args.readback, args.reference)]
    if a.shape != b.shape or reference.shape != (540, 960, 3):
        raise SystemExit("Unexpected capture dimensions")
    # This witness runs at 96 DPI. Locate the opaque GPUI foreground swatch, which is anchored at 64,82.
    matching = np.all(a == [35, 70, 61], axis=2)
    swatch_pixels = int(np.count_nonzero(matching))
    if swatch_pixels < 8000:
        raise SystemExit("GPUI foreground missing")

    # Determine the rectangle edges from contiguous swatch rows instead of assuming text-shaped holes are filled.
    def swatch_span(axis, min_count):
        indices = np.flatnonzero(matching.sum(axis=axis) > min_count)
        if len(indices) == 0:
            raise ValueError("No contiguous GPUI swatch")
        return int(indices[0]), int(indices[-1]) + 1
    left, right = swatch_span(0, 20)
    top, bottom = swatch_span(1, 120)
    if right-left != 218 or bottom-top != 52:
        raise SystemExit(f"Expected the 218 by 52 GPUI swatch. Observed {right-left} by {bottom-top}")
    x, y = left - 40, top - 34
    content = a[y:y+510, x:x+930]
    other = b[y:y+510, x:x+930]
    if content.shape != (510,930,3):
        raise SystemExit("Expected the 930 by 510 visible video region")
    mask = np.ones((510,930), dtype=bool)
    mask[34:86,40:258] = False
    delta = content[mask] - reference[:510,:930][mask]
    mean_abs = float(np.abs(delta).mean())
    correlation = float(np.corrcoef(content[mask].ravel(), reference[:510,:930][mask].ravel())[0,1])
    edge_regions = [a[y:y+510,x+930:x+950], a[y+510:y+525,x:x+930]]
    clipped = all(np.all(edge == [24,33,40]) for edge in edge_regions)
    equal = bool(np.array_equal(content, other))
    print(json.dumps(dict(client=[a.shape[1],a.shape[0]], scene_origin=[x,y],
         swatch=[left,top,right,bottom],video_pixels_compared=int(mask.sum()),arms_identical=equal,
         opaque_clip_edges=clipped, mean_rgb_error_8bit=mean_abs, rgb_correlation=correlation),indent=2))
    if not equal or not clipped or mean_abs > 12 or correlation < 0.95:
        raise SystemExit("Frozen pixel witness did not meet its thresholds")


if __name__ == "__main__":
    main()
