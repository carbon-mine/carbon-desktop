"""Validate a held native GPUI loop's first, last and restarted displayed pixels at 96 DPI."""

# SPDX-License-Identifier: MPL-2.0
import argparse
import json
from pathlib import Path

import numpy as np
from PIL import Image


def rgb(file):
    with Image.open(file) as image:
        return np.array(image.convert("RGB"), dtype=np.int16)


def visible(frame):
    if frame.shape != (608, 1024, 3):
        raise ValueError("Expected the qualified 1,024 by 608 client")
    if not (
        np.all(frame[48:558, 954:974] == [24, 33, 40])
        and np.all(frame[558:573, 24:954] == [24, 33, 40])
    ):
        raise ValueError("Unexpected content beyond the GPUI clip")
    if np.all(frame[82:134, 64:282] == [35, 70, 61], axis=2).sum() < 8000:
        raise ValueError("Missing opaque GPUI foreground")
    return frame[48:558, 24:954]


def values(frame):
    mask = np.ones((510, 930), dtype=bool)
    mask[34:86, 40:258] = False
    return frame[:510, :930][mask]


def score(a, b):
    delta = np.abs(a - b)
    return {
        "MAE": float(delta.mean()),
        "p99_channel_error": float(np.percentile(delta, 99)),
        "correlation": float(np.corrcoef(a.ravel(), b.ravel())[0, 1]),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("held", type=Path)
    parser.add_argument("candidate_first", type=Path)
    parser.add_argument("candidate_last", type=Path)
    parser.add_argument("source_first", type=Path)
    parser.add_argument("source_last", type=Path)
    args = parser.parse_args()
    captures = {
        n: visible(rgb(args.held / f"{n}.png"))
        for n in ("opening", "closing", "restarted")
    }
    candidate_first, candidate_last, source_first, source_last = [
        values(rgb(f))
        for f in (
            args.candidate_first,
            args.candidate_last,
            args.source_first,
            args.source_last,
        )
    ]
    result = {}
    for n, ref in [
        ("opening", candidate_first),
        ("closing", candidate_last),
        ("restarted", candidate_first),
    ]:
        result[n] = score(values(captures[n]), ref)
        if result[n]["MAE"] > 12 or result[n]["correlation"] < 0.95:
            raise ValueError(f"{n} failed the independent source check: {result[n]}")
    result["first_and_restarted_identical"] = bool(
        np.array_equal(captures["opening"], captures["restarted"])
    )
    if not result["first_and_restarted_identical"]:
        raise ValueError("Native displayed first frame changed on restart")
    result["visible_video_pixels"] = len(candidate_first)
    result["seam"] = {
        "source": score(source_last, source_first),
        "candidate": score(candidate_last, candidate_first),
        "native": score(values(captures["closing"]), values(captures["restarted"])),
    }
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
