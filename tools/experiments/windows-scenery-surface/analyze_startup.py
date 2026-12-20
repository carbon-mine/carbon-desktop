"""Check Media Foundation's compressed input and frame sequence against a software decode.

Run after startup.exe packets/software/surface against one 1440p60 source.
"""

# SPDX-License-Identifier: MPL-2.0
import argparse
import csv
import json
import re
import subprocess
from pathlib import Path

import numpy as np
from PIL import Image

W, H = 160, 90


def ffmpeg(clip, *options):
    return [
        "ffmpeg",
        "-nostdin",
        "-v",
        "error",
        "-threads",
        "3",
        "-i",
        str(clip),
        "-an",
        "-filter_threads",
        "2",
        *options,
    ]


def scores(left, right):
    a, b = left.astype(np.float64).ravel(), right.astype(np.float64).ravel()
    return float(np.abs(a - b).mean()), float(np.corrcoef(a, b)[0, 1])


def rows(path):
    with path.open() as f:
        return list(csv.DictReader(f))


def native_packet_check(clip, folder):
    meta = rows(folder / "source.csv")
    packets = json.loads(
        subprocess.check_output(
            [
                "ffprobe",
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-read_intervals",
                f"%+#{len(meta)}",
                "-show_entries",
                "packet=pts_time,pos,size",
                "-of",
                "json",
                str(clip),
            ]
        )
    )["packets"]
    if len(packets) != len(meta):
        raise ValueError("Reference packet count mismatch")
    first_offset = int(meta[0]["pts_100ns"]) / 1e7 - float(packets[0]["pts_time"])
    first_vcl = 0
    with clip.open("rb") as original, (folder / "native.bin").open("rb") as native:
        for idx, (ref, row) in enumerate(zip(packets, meta)):
            original.seek(int(ref["pos"]))
            data = original.read(int(ref["size"]))
            mp4 = []
            offset = 0
            while offset < len(data):
                size = int.from_bytes(data[offset : offset + 4], "big")
                offset += 4
                if not 0 < size <= len(data) - offset:
                    raise ValueError("Expected the reviewed MP4's four-byte NAL length")
                mp4.append(data[offset : offset + size])
                offset += size
            annex = re.split(rb"\x00\x00(?:\x00)?\x01", native.read(int(row["bytes"])))
            vcl = lambda units: [
                unit for unit in units if unit and 1 <= (unit[0] & 31) <= 5
            ]
            actual, expected = vcl(annex), vcl(mp4)
            if not actual or actual != expected:
                raise ValueError(f"Compressed VCL mismatch at packet {idx}")
            if (
                abs(int(row["pts_100ns"]) / 1e7 - float(ref["pts_time"]) - first_offset)
                > 0.00001
            ):
                raise ValueError(f"PTS alignment changed at packet {idx}")
            if idx == 0:
                first_vcl = sum(map(len, actual))
        if native.read(1):
            raise ValueError("Unexpected trailing packet data")
    return first_offset, first_vcl, len(meta)


def reference_luma(clip, count):
    command = ffmpeg(
        clip,
        "-frames:v",
        str(count),
        "-vf",
        "extractplanes=y",
        "-pix_fmt",
        "gray",
        "-fps_mode",
        "passthrough",
        "-f",
        "rawvideo",
        "-",
    )
    samples = []
    with subprocess.Popen(command, stdout=subprocess.PIPE) as process:
        for _ in range(count):
            frame = process.stdout.read(2560 * 1440)
            y = np.frombuffer(frame, dtype=np.uint8).reshape(1440, 2560)
            samples.append(y[::16, ::16].copy())
        if process.wait() != 0:
            raise ValueError("Reference luma decode failed")
    return np.array(samples)


def sequence(label, frames, meta, refs, offset, table):
    passed = []
    for frame, row in zip(frames, meta, strict=True):
        index = round((int(row["pts_100ns"]) / 1e7 - offset) * 60)
        if not 0 <= index < len(refs):
            raise ValueError("Source frame outside reference buffer")
        error, corr = scores(frame, refs[index])
        ok = error <= 12 and corr >= 0.95
        passed.append(ok)
        table.writerow(
            [label, index, row["pts_100ns"], round(error, 4), round(corr, 6), int(ok)]
        )
    first = next((i for i, ok in enumerate(passed) if ok), None)
    return {
        "count": len(passed),
        "first_pass": first,
        "failed_count": passed.count(False),
        "all_pass_after_first": (all(passed[first:]) if first is not None else False),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("clip", type=Path)
    parser.add_argument("folder", type=Path)
    parser.add_argument("poster", type=Path)
    args = parser.parse_args()
    clip, folder = args.clip, args.folder
    offset, vcl, count = native_packet_check(clip, folder / "packets")
    command = ffmpeg(
        clip,
        "-frames:v",
        str(count),
        "-vf",
        "scale=960:540:flags=bilinear,format=rgb24",
        "-fps_mode",
        "passthrough",
        "-f",
        "rawvideo",
        "-",
    )
    with subprocess.Popen(command, stdout=subprocess.PIPE) as process:
        frames = []
        for _ in range(count):
            frame = np.frombuffer(process.stdout.read(960 * 540 * 3), np.uint8).reshape(
                540, 960, 3
            )
            frames.append(frame[::6, ::6].copy())
        if process.wait() != 0:
            raise ValueError("Reference RGB decode failed")
    rgb = np.array(frames)
    luma = reference_luma(clip, count)
    info = {
        "checked_VCL_packets": count,
        "first_VCL_bytes": vcl,
        "MF_PTS_offset_seconds": offset,
    }
    with (folder / "frame-scores.csv").open("w", newline="") as f:
        table = csv.writer(f, lineterminator="\n")
        table.writerow(
            [
                "path",
                "source_frame",
                "mf_pts_100ns",
                "mean_abs_error",
                "correlation",
                "passed",
            ]
        )
        software = np.fromfile(folder / "software/sampled-luma.bin", np.uint8).reshape(
            -1, H, W
        )
        info["MF_CPU_luma"] = sequence(
            "MF CPU luma",
            software,
            rows(folder / "software/source.csv"),
            luma,
            offset,
            table,
        )
        for name in ("cold", "reopened"):
            rgba = np.fromfile(folder / f"surface/{name}.bgra", np.uint8).reshape(
                -1, H, W, 4
            )
            frames = rgba[..., 2::-1]
            info[name] = sequence(
                name, frames, rows(folder / f"surface/{name}.csv"), rgb, offset, table
            )
            if name == "cold":
                with Image.open(args.poster) as im:
                    poster = np.array(
                        im.convert("RGB").resize((960, 540), Image.Resampling.BILINEAR)
                    )[::6, ::6]
                first = info[name]["first_pass"]
                if first is not None:
                    info["poster_MAE_correlation"] = {
                        "vs_source_first": scores(poster, rgb[0]),
                        "vs_first_MF_output": scores(poster, frames[0]),
                        "vs_first_valid_MF_output": scores(poster, frames[first]),
                    }
    print(json.dumps(info, indent=2))


if __name__ == "__main__":
    main()
