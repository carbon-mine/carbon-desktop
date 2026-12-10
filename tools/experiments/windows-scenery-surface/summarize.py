"""Summarize the steady interval of the four alternating runs produced by measure.py."""
# SPDX-License-Identifier: MPL-2.0
import csv
import re
import statistics
import sys
from pathlib import Path

writer = csv.writer(sys.stdout, lineterminator="\n")
writer.writerow(["run", "elapsed_sample_s", "cpu_cores", "private_MiB_median", "frames",
                 "paints", "readbacks", "logical_transfer_MiB", "max_decode_start_gap_ms"])
for folder in sorted(Path(sys.argv[1]).iterdir()):
    with (folder / "process.csv").open(newline="") as handle:
        samples = [row for row in csv.DictReader(handle) if 3 <= float(row["elapsed_seconds"]) < 12]
    first, last = samples[0], samples[-1]
    seconds = float(last["elapsed_seconds"]) - float(first["elapsed_seconds"])
    cores = (float(last["process_cpu_seconds"]) - float(first["process_cpu_seconds"])) / seconds
    values = re.search(
        r"frames=(\d+) paints=(\d+) readbacks=(\d+) logical_transfer_bytes=(\d+) max_decode_start_gap_ms=([\d.]+)",
        (folder / "renderer.log").read_text()
    )
    if not values or seconds < 8:
        raise ValueError(f"Incomplete measurement in {folder.name}")
    frames, paints, reads, size, gap = values.groups()
    private = statistics.median(float(row["private_MiB"]) for row in samples)
    writer.writerow([folder.name, round(seconds, 3), round(cores, 3), round(private, 1),
                     frames, paints, reads, round(int(size) / 1048576, 1), gap])
