"""Qualify the 24-second 1440p60 Tuscany loop against its 1440p package source on Windows."""

# SPDX-License-Identifier: MPL-2.0
import argparse
import csv
import hashlib
import json
import re
import subprocess
from fractions import Fraction
from pathlib import Path

import numpy as np

COUNT = 1440
FF = ["ffmpeg", "-nostdin", "-hide_banner", "-v", "error", "-xerror", "-threads", "2"]


def metadata(path):
    doc = json.loads(
        subprocess.check_output(
            [
                "ffprobe",
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name,width,height,color_range,color_space,color_transfer,color_primaries,r_frame_rate,time_base,nb_frames,duration:packet=pts,size,flags",
                "-show_streams",
                "-show_packets",
                "-of",
                "json",
                str(path),
            ]
        )
    )
    [s] = doc["streams"]
    packets = sorted(doc["packets"], key=lambda p: int(p["pts"]))
    timebase = Fraction(s["time_base"])
    if (
        s["codec_name"],
        s["width"],
        s["height"],
        s["r_frame_rate"],
        float(s["duration"]),
        len(packets),
    ) != ("h264", 2560, 1440, "60/1", 24.0, COUNT):
        raise ValueError("Unexpected input geometry/cadence or stream count")
    if any(int(p["pts"]) * timebase != Fraction(i, 60) for i, p in enumerate(packets)):
        raise ValueError("Missing or repeated source PTS")
    keys = [i for i, p in enumerate(packets) if "K" in p["flags"]]
    with path.open("rb") as file:
        fingerprint = hashlib.file_digest(file, "sha256").hexdigest()
    return {
        "bytes": path.stat().st_size,
        "sha256": fingerprint,
        "keys": keys,
        "largest_packet_bytes": max(int(p["size"]) for p in packets),
        "color": {
            k: s[k]
            for k in ["color_range", "color_space", "color_transfer", "color_primaries"]
        },
    }


def rgb_motion(clip):
    raw = subprocess.check_output(
        FF
        + [
            "-i",
            str(clip),
            "-an",
            "-vf",
            "scale=160:90:flags=area,format=rgb24",
            "-filter_threads",
            "2",
            "-fps_mode",
            "passthrough",
            "-f",
            "rawvideo",
            "-",
        ]
    )
    frames = np.frombuffer(raw, np.uint8).reshape(COUNT, 90, 160, 3)
    return [
        float(np.abs(frames[i].astype(np.int16) - frames[i - 1]).mean())
        for i in range(COUNT)
    ]


def frame_hashes(clip, vendor=None, at=None):
    hw = []
    filt = "format=nv12"
    if vendor:
        hw = [
            "-init_hw_device",
            f"d3d11va=qa:,vendor_id={vendor}",
            "-hwaccel",
            "d3d11va",
            "-hwaccel_device",
            "qa",
            "-hwaccel_output_format",
            "d3d11",
        ]
        filt = "hwdownload,format=nv12"
    seek = ["-ss", f"{at / 60:.6f}"] if at is not None else []
    limit = ["-frames:v", "1"] if at is not None else []
    text = subprocess.check_output(
        FF
        + hw
        + seek
        + ["-i", str(clip), "-an", "-vf", filt, "-filter_threads", "2"]
        + limit
        + ["-fps_mode", "passthrough", "-f", "framemd5", "-"],
        text=True,
    )
    return [
        line.rsplit(",", 1)[1].strip()
        for line in text.splitlines()
        if line and not line.startswith("#")
    ]


def compare(source, candidate, out):
    cmd = [
        "ffmpeg",
        "-nostdin",
        "-hide_banner",
        "-v",
        "info",
        "-threads",
        "2",
        "-i",
        str(source),
        "-threads",
        "2",
        "-i",
        str(candidate),
        "-filter_complex_threads",
        "2",
        "-filter_complex",
        (
            "[0:v]split[o1][o2];[1:v]split[c1][c2];[o1][c1]ssim=stats_file=ssim.txt:shortest=1[s];"
            "[o2][c2]psnr=stats_file=psnr.txt:stats_version=2:shortest=1[p]"
        ),
        "-map",
        "[s]",
        "-map",
        "[p]",
        "-f",
        "null",
        "-",
    ]
    log = subprocess.run(
        cmd, cwd=out, capture_output=True, text=True, check=True
    ).stderr
    a = [
        float(re.search(r"All:([\d.]+)", line)[1])
        for line in (out / "ssim.txt").read_text().splitlines()
    ]
    b = [
        float(re.search(r"psnr_avg:([\d.]+)", line)[1])
        for line in (out / "psnr.txt").read_text().splitlines()[1:]
    ]
    if len(a) != COUNT or len(b) != COUNT:
        raise ValueError("Full-resolution comparison did not cover all frames")
    aggregate = {
        "ssim": float(re.search(r"SSIM Y:.*?All:([\d.]+)", log)[1]),
        "psnr_dB": float(re.search(r"PSNR y:.*?average:([\d.]+)", log)[1]),
        "worst_ssim": min(a),
        "worst_ssim_frame": a.index(min(a)),
        "worst_psnr_dB": min(b),
        "worst_psnr_frame": b.index(min(b)),
    }
    return a, b, aggregate


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("new_output", type=Path)
    args = parser.parse_args()
    src, clip, out = (
        args.source.resolve(),
        args.candidate.resolve(),
        args.new_output.resolve(),
    )
    out.mkdir()
    result = {"source": metadata(src), "candidate": metadata(clip)}
    if result["source"]["color"] != result["candidate"]["color"]:
        raise ValueError("Candidate no longer carries the source color metadata")
    a, b, result["quality"] = compare(src, clip, out)
    source_motion, candidate_motion = rgb_motion(src), rgb_motion(clip)
    for tag, d in [("source", source_motion), ("candidate", candidate_motion)]:
        result[tag]["motion"] = {
            "seam": d[0],
            "adjacent_median": float(np.median(d[1:])),
            "adjacent_p95": float(np.percentile(d[1:], 95)),
            "before": d[-1],
            "after": d[1],
            "seam_percentile": 100 * sum(v <= d[0] for v in d[1:]) / (COUNT - 1),
        }
    with (out / "frames.csv").open("w", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(
            ["source_frame", "ssim", "psnr_dB", "source_change", "candidate_change"]
        )
        w.writerows(
            (i, a[i], b[i], round(source_motion[i], 6), round(candidate_motion[i], 6))
            for i in range(COUNT)
        )
    reference = frame_hashes(clip)
    if len(reference) != COUNT:
        raise ValueError("Incomplete software decode")
    result["frame_hashes_sha256"] = hashlib.sha256(
        ("\n".join(reference) + "\n").encode()
    ).hexdigest()
    result["hardware"] = {}
    for name, vendor in [("intel", "0x8086"), ("nvidia", "0x10de")]:
        frames = frame_hashes(clip, vendor)
        if frames != reference:
            raise ValueError(f"{name} full-sequence NV12 pixels failed")
        keys = result["candidate"]["keys"]
        for i in keys:
            if frame_hashes(clip, vendor, i) != [reference[i]]:
                raise ValueError(f"{name} cold access failed at frame {i}")
        result["hardware"][name] = {
            "matching_frames": len(frames),
            "matching_cold_starts": len(keys),
        }
    (out / "results.json").write_text(
        json.dumps(result, indent=2) + "\n", encoding="utf-8"
    )
    print(json.dumps(result["hardware"]))


if __name__ == "__main__":
    main()
