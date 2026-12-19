"""Run the native GPUI loop with normal scheduling or held frames for owned screenshots."""

# SPDX-License-Identifier: MPL-2.0
import argparse
import json
import re
import statistics
import subprocess
import time
from pathlib import Path

from measure import capture, metrics

MARK = re.compile(r"loop=(\d+) index=(\d+) pts=(\d+) ready_ms=([\d.]+) gap_ms=([\d.]+)")


def run(exe, clip, out, held, asynchronous=False):
    out.mkdir()
    mode, seconds = ("loop-witness", 31) if held else ("loop", 53)
    trace = out / "renderer.log"
    targets = (
        {(0, 0): "opening", (0, 1439): "closing", (1, 0): "restarted"} if held else {}
    )
    seen, captured = {}, set()
    samples = []
    with trace.open("wb") as log:
        process = subprocess.Popen(
            [
                str(exe.resolve()),
                str(clip.resolve()),
                "async" if asynchronous else "surface",
                str(seconds),
                mode,
            ],
            stdout=log,
            stderr=log,
            creationflags=subprocess.CREATE_NO_WINDOW,
        )
        begin = time.monotonic()
        try:
            while process.poll() is None:
                now = time.monotonic()
                if now - begin > seconds + 12:
                    raise TimeoutError("Loop probe did not exit")
                elapsed = now - begin
                if 3 <= elapsed < seconds - 1:
                    try:
                        samples.append((elapsed, *metrics(process)))
                    except OSError:
                        if process.poll() is not None:
                            break
                        raise
                if held:
                    for cycle, frame, *_ in MARK.findall(
                        trace.read_text(errors="replace")
                    ):
                        mark = (int(cycle), int(frame))
                        if mark not in targets or mark in captured:
                            continue
                        first_seen = seen.setdefault(mark, now)
                        age = now - first_seen
                        if age > 0.85:
                            raise RuntimeError("Missed the owned landmark screenshot")
                        if age > 0.22 and capture(
                            process, out / (targets[mark] + ".png")
                        ):
                            captured.add(mark)
                time.sleep(0.05 if held else 0.2)
        finally:
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=8)
    text = trace.read_text(errors="replace")
    done = re.search(r"frames=(\d+) paints=(\d+) readbacks=(\d+)", text)
    if process.returncode or "surface_error" in text or not done or int(done[3]):
        raise RuntimeError(
            f"Native loop did not complete on the direct path. Inspect {trace}"
        )
    records = [
        {
            "cycle": int(c),
            "index": int(i),
            "pts_100ns": int(p),
            "ready_ms": float(t),
            "gap_ms": float(g),
        }
        for c, i, p, t, g in MARK.findall(text)
    ]
    marks = {(row["cycle"], row["index"]) for row in records}
    loops = 1 if held else 2
    for c in range(loops):
        if not {(c, 1438), (c, 1439), (c + 1, 0), (c + 1, 1)} <= marks:
            raise RuntimeError("A required loop boundary was missing")
    if set(targets) != captured:
        raise RuntimeError("A held native screenshot is missing")
    result = {
        "mode": mode,
        "duration_seconds": seconds,
        "total_frames": int(done[1]),
        "gpui_paints": int(done[2]),
        "cpu_readbacks": int(done[3]),
        "landmarks": records,
    }
    if samples:
        duration = samples[-1][0] - samples[0][0]
        result["steady_cpu_cores"] = (samples[-1][1] - samples[0][1]) / duration
        result["steady_private_MiB"] = statistics.median(row[2] for row in samples)
    result["asynchronous"] = asynchronous
    (out / "landmarks.json").write_text(
        json.dumps(result, indent=2) + "\n", encoding="utf-8"
    )
    print(
        f"{mode} completed {loops} observed boundary/boundaries across {done[1]} frames"
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("clip", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--held", action="store_true")
    parser.add_argument("--asynchronous", action="store_true")
    args = parser.parse_args()
    run(args.exe, args.clip, args.out, args.held, args.asynchronous)
