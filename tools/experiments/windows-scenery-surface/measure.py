"""Run alternating arms against the same local clip. Windows Python, Pillow for frozen captures."""
# SPDX-License-Identifier: MPL-2.0
import argparse
import csv
import ctypes as ct
from ctypes import wintypes as wt
import re
import subprocess
import time
from pathlib import Path

kernel = ct.WinDLL("kernel32", use_last_error=True)
user = ct.WinDLL("user32", use_last_error=True)
psapi = ct.WinDLL("psapi", use_last_error=True)
user.SetProcessDPIAware()
kernel.GetProcessTimes.argtypes = [wt.HANDLE] + [ct.POINTER(wt.FILETIME)] * 4
user.GetForegroundWindow.restype = wt.HWND
user.GetWindowThreadProcessId.argtypes = [wt.HWND, ct.POINTER(wt.DWORD)]
user.GetClientRect.argtypes = [wt.HWND, ct.POINTER(wt.RECT)]
user.ClientToScreen.argtypes = [wt.HWND, ct.POINTER(wt.POINT)]
user.WindowFromPoint.argtypes = [wt.POINT]
user.WindowFromPoint.restype = wt.HWND


class Memory(ct.Structure):
    _fields_ = [("cb", wt.DWORD), ("faults", wt.DWORD)] + [
        (k, ct.c_size_t) for k in ("peak_ws", "ws", "peak_paged", "paged", "peak_np", "np",
                                    "pagefile", "peak_pagefile", "private")
    ]


psapi.GetProcessMemoryInfo.argtypes = [wt.HANDLE, ct.POINTER(Memory), wt.DWORD]


def metrics(process):
    clocks = [wt.FILETIME() for _ in range(4)]
    if not kernel.GetProcessTimes(process._handle, *(ct.byref(t) for t in clocks)):
        raise ct.WinError(ct.get_last_error())
    cpu = sum((t.dwHighDateTime << 32) + t.dwLowDateTime for t in clocks[2:]) / 1e7
    memory = Memory()
    memory.cb = ct.sizeof(memory)
    if not psapi.GetProcessMemoryInfo(process._handle, ct.byref(memory), memory.cb):
        raise ct.WinError(ct.get_last_error())
    return cpu, memory.private / 1048576


def owned(hwnd, pid):
    owner = wt.DWORD()
    return hwnd and user.GetWindowThreadProcessId(hwnd, ct.byref(owner)) and owner.value == pid


def capture(process, path):
    from PIL import ImageGrab

    hwnd = user.GetForegroundWindow()
    if not owned(hwnd, process.pid):
        return False
    rect, origin = wt.RECT(), wt.POINT()
    if not user.GetClientRect(hwnd, ct.byref(rect)) or not user.ClientToScreen(hwnd, ct.byref(origin)):
        return False
    # Sample the interior of the owned foreground client. Never export desktop captures automatically.
    points = [(4, 4), (rect.right-5, 4), (4, rect.bottom-5), (rect.right-5, rect.bottom-5),
              (rect.right//2, rect.bottom//2)]
    if not all(owned(user.WindowFromPoint(wt.POINT(origin.x+x, origin.y+y)), process.pid) for x,y in points):
        return False
    box = (origin.x, origin.y, origin.x+rect.right, origin.y+rect.bottom)
    frame = ImageGrab.grab(bbox=box, all_screens=True)
    if user.GetForegroundWindow() != hwnd:
        return False
    frame.save(path)
    return True


def run(exe, clip, folder, mode, duration, frozen):
    folder.mkdir()
    args = [str(exe), str(clip), mode, str(duration)]
    if frozen:
        args.append(frozen)
    with (folder / "renderer.log").open("wb") as log:
        process = subprocess.Popen(args, stdout=log, stderr=log, creationflags=subprocess.CREATE_NO_WINDOW)
        start = time.perf_counter()
        samples = []
        captured = False
        try:
            while process.poll() is None:
                elapsed = time.perf_counter() - start
                if elapsed > duration + 18:
                    raise TimeoutError("Research window did not exit")
                if frozen and elapsed >= 4 and not captured:
                    captured = capture(process, folder / "client.png")
                try:
                    cpu, private = metrics(process)
                except OSError:
                    if process.poll() is not None:
                        break
                    raise
                samples.append((elapsed, cpu, private))
                time.sleep(0.25)
        finally:
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=8)
        if process.returncode != 0:
            raise ValueError(f"Research process exited {process.returncode}")
    log = (folder / "renderer.log").read_text(errors="replace")
    match = re.search(r"frames=(\d+) paints=(\d+) readbacks=(\d+)", log)
    if "surface_error" in log or not match or "DXGI NV12" not in log:
        raise ValueError(f"Surface not verified. Inspect {folder / 'renderer.log'}")
    frames, paints, mapped = map(int,match.groups())
    if frames < (1 if frozen else 5) or mapped != (frames if mode == "readback" else 0):
        raise ValueError("Unexpected decoded or mapped count")
    if frozen == "freeze" and "sample_pts_100ns=29999999" not in log and "sample_pts_100ns=30000000" not in log:
        raise ValueError("The frozen probe did not reach the qualified three-second fixture timestamp")
    if frozen == "freeze-first" and frames != 1:
        raise ValueError("Expected only the first returned sample")
    if frozen and not captured:
        raise ValueError("No owned foreground client capture")
    with (folder / "process.csv").open("w", newline="") as f:
        writer = csv.writer(f)
        writer.writerow(["elapsed_seconds", "process_cpu_seconds", "private_MiB"])
        writer.writerows(samples)
    print(folder.name, frames, paints, mapped, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable",type=Path)
    parser.add_argument("clip",type=Path)
    parser.add_argument("output",type=Path)
    options = parser.add_mutually_exclusive_group()
    options.add_argument("--frozen", dest="freeze_mode", action="store_const", const="freeze")
    options.add_argument("--first-sample", dest="freeze_mode", action="store_const", const="freeze-first")
    args = parser.parse_args()
    args.output.mkdir()
    arms = ["surface","readback"] if args.freeze_mode else ["surface","readback","readback","surface"]
    for i, mode in enumerate(arms):
        run(args.executable.resolve(), args.clip.resolve(), args.output/f"{i+1}-{mode}",
            mode, 8 if args.freeze_mode else 14, args.freeze_mode)
