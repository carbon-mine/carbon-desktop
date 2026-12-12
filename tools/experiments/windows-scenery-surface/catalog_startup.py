"""Compare the bundled poster/frame-pack start and the optional H.264 package on this Windows host."""

# SPDX-License-Identifier: MPL-2.0
import argparse
import csv
import hashlib
import io
import json
import struct
import subprocess
import sys
from pathlib import Path

import numpy as np
from analyze_startup import scores
from PIL import Image


def image_grid(file):
    with Image.open(file) as im:
        return np.array(
            im.convert("RGB").resize((960, 540), Image.Resampling.BILINEAR)
        )[::6, ::6]


def first_jpeg(file):
    with file.open("rb") as f:
        count, first, second = struct.unpack("<III", f.read(12))
        if (
            not 2 <= count <= 1024
            or first
            or not 0 < second <= file.stat().st_size - (count + 2) * 4
        ):
            raise ValueError("Unexpected local frame-pack header")
        f.seek((count + 2) * 4)
        return image_grid(io.BytesIO(f.read(second)))


def first_rgb(clip, vendor):
    prefix = [
        "ffmpeg",
        "-nostdin",
        "-hide_banner",
        "-v",
        "error",
        "-xerror",
        "-threads",
        "2",
    ]
    filters = "scale=960:540:flags=bilinear,format=rgb24"
    if vendor:
        prefix += [
            "-init_hw_device",
            f"d3d11va=probe:,vendor_id={vendor}",
            "-hwaccel",
            "d3d11va",
            "-hwaccel_device",
            "probe",
            "-hwaccel_output_format",
            "d3d11",
        ]
        filters = "hwdownload,format=nv12," + filters
    result = subprocess.run(
        prefix
        + [
            "-i",
            str(clip),
            "-an",
            "-frames:v",
            "1",
            "-vf",
            filters,
            "-filter_threads",
            "2",
            "-f",
            "rawvideo",
            "-",
        ],
        check=False,
        capture_output=True,
    )
    if result.returncode:
        if b"Failed to build bitstream" in result.stderr:
            return None, "bitstream buffer fit error"
        raise ValueError(result.stderr.decode(errors="replace"))
    return np.frombuffer(result.stdout, np.uint8).reshape(540, 960, 3)[
        ::6, ::6
    ], "decoded"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("package", type=Path)
    args = parser.parse_args()
    optional = {
        v["id"]: v
        for v in json.loads(
            (args.package / "manifest.json").read_text(encoding="utf-8-sig")
        )["views"]
    }
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(
        [
            "id",
            "mp4_sha256",
            "first_packet_bytes",
            "bundled_poster_to_first_MAE",
            "bundled_poster_to_first_corr",
            "packaged_poster_to_source_MAE",
            "intel_state",
            "intel_first_MAE",
            "nvidia_state",
            "nvidia_first_MAE",
        ]
    )
    for view in json.loads(
        (args.bundle / "manifest.json").read_text(encoding="utf-8-sig")
    )["views"]:
        package = optional[view["id"]]
        clip = args.package / package["motion"]
        with clip.open("rb") as stream:
            fingerprint = hashlib.file_digest(stream, "sha256").hexdigest()
        packet = subprocess.check_output(
            [
                "ffprobe",
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-read_intervals",
                "%+#1",
                "-show_entries",
                "packet=size",
                "-of",
                "csv=p=0",
                str(clip),
            ],
            text=True,
        ).strip()
        poster = image_grid(args.bundle / view["poster"])
        jpeg = first_jpeg(args.bundle / view["frames"])
        reference, _ = first_rgb(clip, None)
        scene = [
            view["id"],
            fingerprint,
            packet,
            *[round(x, 4) for x in scores(poster, jpeg)],
            round(
                scores(image_grid(args.package / package["poster"]), reference)[0], 4
            ),
        ]
        for vendor in ("0x8086", "0x10de"):
            frame, status = first_rgb(clip, vendor)
            scene.extend(
                [
                    status,
                    round(scores(frame, reference)[0], 4) if frame is not None else "",
                ]
            )
        writer.writerow(scene)


if __name__ == "__main__":
    main()
