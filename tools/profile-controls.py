"""Summarize Plico frame.complete traces from profile-controls.sh."""

from collections import Counter
from itertools import groupby
import json
from pathlib import Path
import re
from statistics import median, quantiles
import sys


def summarize(path, glass):
    with open(path, encoding="utf-8") as trace:
        frames = [
            (e["ts"] / 1000, e["args"])
            for e in json.load(trace)
            if e.get("args", {}).get("message") == "frame.complete"
            and e["args"].get("presented") == "true"
        ]
    # The controls are removed after the fade. Infer the two steady layouts
    # from this run, so adding buttons doesn't invalidate the benchmark.
    layouts = Counter(int(f["node_count"]) for _, f in frames)
    if len(layouts) < 2:
        raise SystemExit("No control visibility changes found")
    hidden, visible = sorted(n for n, _ in layouts.most_common(2))
    groups = {"visible": [], "hidden": [], "transition": []}
    previous = None
    for nodes, run in groupby(frames, lambda row: int(row[1]["node_count"])):
        run = list(run)
        # Keep the interval crossing the visibility change itself.
        before, previous = previous, run[-1]
        if nodes not in (visible, hidden) or run[-1][0] - run[0][0] < 800:
            continue
        for index, (now, frame) in enumerate(run):
            prior = run[index - 1] if index else before
            if prior is None:
                continue
            prev = prior[0]
            # GPU queries are asynchronous. Exclude the ends from steady samples.
            if now < frames[0][0] + 1300:
                continue
            phase = "visible" if nodes == visible else "hidden"
            if min(now - run[0][0], run[-1][0] - now) < 220:
                if run[-1] == frames[-1] and run[-1][0] - now < 220:
                    continue
                phase = "transition"
            groups[phase].append((now - prev, frame))

    log = Path(path).with_suffix(".log").read_text(errors="replace")
    counts = re.search(r"video rendered=(\d+) skipped_late=(\d+)", log)
    if not counts:
        raise SystemExit("No video counters at shutdown")
    result = {
        "whole_session": {
            "rendered": int(counts[1]),
            "skipped_late": int(counts[2]),
            "vulkan_video": "FFmpeg Vulkan decode" in log,
        }
    }
    for phase, samples in groups.items():
        if len(samples) < 10:
            raise SystemExit(f"Not enough {phase} frames for comparison")
        gpu = [float(f["gpu_ms"]) for _, f in samples if "gpu_ms" in f]
        if len(gpu) < 2:
            raise SystemExit("No GPU timestamps. Check adapter timestamp support.")
        reads = median(int(f["backdrop_copies"]) for _, f in samples)
        if phase != "transition" and bool(reads) != (glass and phase == "visible"):
            raise SystemExit(f"Unexpected backdrop copies in {phase}: {reads}")
        result[phase] = {
            "samples": len(samples),
            "gpu_median_ms": round(median(gpu), 4),
            "gpu_p95_ms": round(quantiles(gpu, n=20)[18], 4),
            "interval_p95_ms": round(quantiles([t for t, _ in samples], n=20)[18], 3),
            "intervals_over_16ms": sum(t > 16 for t, _ in samples),
            "backdrop_copies": reads,
        }
    return result


if __name__ == "__main__":
    print(json.dumps({
        "solid": summarize(sys.argv[1], False),
        "glass": summarize(sys.argv[2], True),
    }, indent=2))
