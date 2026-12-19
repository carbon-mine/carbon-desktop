"""Sample the same process/GPU counters on visible, hidden and restored sync and async windows."""

# SPDX-License-Identifier: MPL-2.0
import argparse
import json
import subprocess
import time
from pathlib import Path

import win32pdh as pdh
from async_lifecycle import owned, user
from measure import metrics


def sample_memory(pid):
    query = pdh.OpenQuery()
    try:
        handles = {
            key: pdh.AddEnglishCounter(query, rf"\GPU Process Memory(*)\{counter}")
            for key, counter in [
                ("gpu_local_bytes", "Local Usage"),
                ("gpu_nonlocal_bytes", "Non Local Usage"),
            ]
        }
        pdh.CollectQueryData(query)
        result = {}
        for key, handle in handles.items():
            values = pdh.GetFormattedCounterArray(handle, pdh.PDH_FMT_LARGE)
            matches = [
                v
                for name, v in values.items()
                if name.lower().startswith(f"pid_{pid}_")
            ]
            if not matches:
                raise ValueError("Missing process-specific GPU memory counter")
            result[key] = sum(matches)
        return result
    finally:
        pdh.CloseQuery(query)


def run(exe, clip, out, mode):
    out.mkdir()
    results = []
    trace = out / "renderer.log"
    with trace.open("wb") as log:
        proc = subprocess.Popen(
            [str(exe.resolve()), str(clip.resolve()), mode, "16", "loop"],
            stdout=log,
            stderr=log,
            creationflags=subprocess.CREATE_NO_WINDOW,
        )
        try:
            time.sleep(3)
            hwnd = user.GetForegroundWindow()
            if not owned(hwnd, proc.pid):
                raise ValueError("Expected the owned foreground client")
            for phase in ("visible", "hidden", "restored"):
                if phase == "hidden":
                    user.ShowWindow(hwnd, 0)
                elif phase == "restored":
                    user.ShowWindow(hwnd, 5)
                    user.SetForegroundWindow(hwnd)
                time.sleep(0.60)
                if bool(user.IsWindowVisible(hwnd)) != (phase != "hidden"):
                    raise ValueError("Wrong visibility")
                first, _ = metrics(proc)
                start = time.perf_counter()
                time.sleep(2)
                last, private = metrics(proc)
                elapsed = time.perf_counter() - start
                results.append(
                    {
                        "phase": phase,
                        "interval_s": elapsed,
                        "cpu_cores": (last - first) / elapsed,
                        "private_MiB": private,
                        **sample_memory(proc.pid),
                    }
                )
            proc.wait(timeout=12)
            if proc.returncode or "surface_error" in trace.read_text(errors="replace"):
                raise ValueError("Renderer failed")
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=8)
    (out / "results.json").write_text(
        json.dumps(results, indent=2) + "\n", encoding="utf-8"
    )
    print(mode, "visible/hidden/restored counters recorded")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("clip", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("mode", choices=("surface", "async"))
    args = parser.parse_args()
    run(args.exe, args.clip, args.out, args.mode)
