"""Drive only the owned GPUI research HWND. Observe real pause, hide, minimize and restoration."""

# SPDX-License-Identifier: MPL-2.0
import argparse
import ctypes as ct
import json
import re
import subprocess
import time
from ctypes import wintypes as wt
from pathlib import Path

import numpy as np
from loop_pixels import rgb, score, values, visible
from measure import capture, metrics, owned, user

user.PostMessageW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM]
user.ShowWindow.argtypes = [wt.HWND, ct.c_int]
user.IsWindowVisible.argtypes = [wt.HWND]
user.IsIconic.argtypes = [wt.HWND]
user.SetForegroundWindow.argtypes = [wt.HWND]
POLICY = r"policy=(\w+) active=(\d+) epoch=(\d+) paused=(\d+) hidden=(\d+) minimized=(\d+) presented=(\d+) sequence=(\d+) decoded=(\d+) paints=(\d+)"


def run(exe, clip, folder):
    folder.mkdir()
    trace = folder / "renderer.log"
    out = []
    args = [str(exe.resolve()), str(clip.resolve()), "async", "32", "loop"]
    with trace.open("wb") as log:
        proc = subprocess.Popen(
            args, stdout=log, stderr=log, creationflags=subprocess.CREATE_NO_WINDOW
        )

        def wait(pattern, start=0):
            deadline = time.monotonic() + 6
            while time.monotonic() < deadline:
                text = trace.read_text(errors="replace")
                match = re.search(pattern, text[start:])
                if match:
                    return match
                if proc.poll() is not None or "surface_error" in text:
                    break
                time.sleep(0.025)
            raise RuntimeError(f"Missing {pattern}. Inspect {trace}")

        def mark():
            return len(trace.read_text(errors="replace"))

        def space():
            if not owned(hwnd, proc.pid):
                raise ValueError("Lost HWND ownership")
            if not user.PostMessageW(hwnd, 0x100, 0x20, 0) or not user.PostMessageW(
                hwnd, 0x101, 0x20, 0xC0000001
            ):
                raise OSError("Space input failed")

        def state_at(start, active):
            pattern = POLICY.replace("active=(\\d+)", f"active=({active})")
            m = wait(pattern, start)
            return dict(
                zip(
                    (
                        "reason",
                        "active",
                        "epoch",
                        "paused",
                        "hidden",
                        "minimized",
                        "presented",
                        "sequence",
                        "decoded",
                        "paints",
                    ),
                    [m[1], *[int(x) for x in m.groups()[1:]]],
                    strict=True,
                )
            )

        def suspend(kind):
            pos = mark()
            if not owned(hwnd, proc.pid):
                raise ValueError("Lost HWND ownership")
            if kind == "paused":
                space()
            else:
                user.ShowWindow(hwnd, 0 if kind == "hidden" else 6)
            state = state_at(pos, 0)
            retired = wait(
                r"retired=(\d+) decoded=(\d+) presented=(\d+) queued=(\d+)", pos
            )
            if int(retired[4]) != 0:
                raise AssertionError("Queue retained during suspension")
            if kind == "hidden" and user.IsWindowVisible(hwnd):
                raise AssertionError("Window stayed visible")
            if kind == "minimized" and not user.IsIconic(hwnd):
                raise AssertionError("Window did not minimize")
            time.sleep(0.25)
            sample0 = metrics(proc)
            t0 = time.perf_counter()
            if kind == "paused" and not capture(proc, folder / "paused-a.png"):
                raise ValueError("Paused client unavailable")
            time.sleep(2)
            sample1 = metrics(proc)
            elapsed = time.perf_counter() - t0
            if kind == "paused":
                if not capture(proc, folder / "paused-b.png"):
                    raise ValueError("Paused client unavailable")
                if not np.array_equal(
                    rgb(folder / "paused-a.png"), rgb(folder / "paused-b.png")
                ):
                    raise AssertionError("Paused display changed")
            pos = mark()
            started = time.perf_counter()
            if kind == "paused":
                space()
            else:
                user.ShowWindow(hwnd, 5 if kind == "hidden" else 9)
                user.SetForegroundWindow(hwnd)
            restored = state_at(pos, 1)
            resume = wait(r"resume=(\d+) sequence=(\d+) queued=(\d+)", pos)
            elapsed_resume = (time.perf_counter() - started) * 1000
            if (
                int(resume[2]) != state["sequence"] + 1
                or int(resume[1]) != restored["epoch"]
            ):
                raise AssertionError(f"Stale or skipped restored frame in {kind}")
            if restored["decoded"] != int(retired[2]) or restored["presented"] != int(
                retired[3]
            ):
                raise AssertionError(
                    "Decoder or source-frame presentation advanced while suspended"
                )
            row = {
                "condition": kind,
                "suspended": state,
                "restored": restored,
                "retired_worker_epoch": int(retired[1]),
                "next_presented_sequence": int(resume[2]),
                "extra_decoded_while_suspended": 0,
                "interval_s": elapsed,
                "idle_cpu_cores": (sample1[0] - sample0[0]) / elapsed,
                "private_idle_MiB": sample1[1],
                "resume_observation_ms": elapsed_resume,
            }
            out.append(row)
            time.sleep(0.35)

        try:
            wait(r"resume=1 sequence=0")
            hwnd = user.GetForegroundWindow()
            if not owned(hwnd, proc.pid):
                raise ValueError("Research window does not own foreground")
            # Put restoration beyond the first source GOP.
            time.sleep(4)
            for kind in ("paused", "hidden", "minimized"):
                suspend(kind)
            # Fast visibility reversals exercise a retired producer finishing after a newer epoch.
            rapid_start = mark()
            for _ in range(5):
                user.ShowWindow(hwnd, 0)
                time.sleep(0.014)
                user.ShowWindow(hwnd, 5)
                time.sleep(0.014)
            user.SetForegroundWindow(hwnd)
            events = list(
                re.finditer(POLICY, trace.read_text(errors="replace")[rapid_start:])
            )
            if not events or int(events[-1][2]) != 1:
                raise RuntimeError("Rapid restore did not end active")
            last_epoch = int(events[-1][3])
            last_sequence = int(events[-1][8])
            rapid = wait(rf"resume={last_epoch} sequence=(\d+)", rapid_start)
            if int(rapid[1]) != last_sequence + 1:
                raise AssertionError("Stale rapid-restore frame")
            time.sleep(0.35)
            # Freeze the actual restored sequence and compare its displayed pixels to the candidate.
            pos = mark()
            space()
            paused = state_at(pos, 0)
            wait(r"retired=(\d+)", pos)
            time.sleep(0.3)
            if not capture(proc, folder / "restored.png"):
                raise RuntimeError("Restored pixels unavailable")
            index = paused["sequence"] % 1440
            ref = folder / "restored-source.png"
            # Half a millisecond before the selected 60 Hz frame avoids timestamp rounding to its successor.
            at = max(0, index / 60 - 0.0005)
            subprocess.run(
                [
                    "ffmpeg",
                    "-nostdin",
                    "-v",
                    "error",
                    "-ss",
                    str(at),
                    "-i",
                    str(clip),
                    "-frames:v",
                    "1",
                    "-vf",
                    "scale=960:540:flags=bilinear,format=rgb24",
                    "-update",
                    "1",
                    "-n",
                    str(ref),
                ],
                check=True,
            )
            restored = score(
                values(visible(rgb(folder / "restored.png"))), values(rgb(ref))
            )
            if restored["MAE"] > 12 or restored["correlation"] < 0.95:
                raise AssertionError("Restored image failed source oracle")
            space()
            proc.wait(timeout=35)
            if proc.returncode != 0:
                raise RuntimeError("Window exited unexpectedly")
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=8)
    result = {
        "suspensions": out,
        "restored_source_index": index,
        "restored_pixels": restored,
        "paused_snapshots_equal": True,
        "rapid_hide_show_pairs": 5,
        "final_rapid_epoch": last_epoch,
    }
    (folder / "results.json").write_text(
        json.dumps(result, indent=2) + "\n", encoding="utf-8"
    )
    print(
        "Pause, hide and minimize restored exact successor sequence. Frozen restored pixels matched source."
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("clip", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    run(args.exe, args.clip, args.output)
