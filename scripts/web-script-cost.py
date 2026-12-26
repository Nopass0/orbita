#!/usr/bin/env python3
"""Read fixed JS phase counters, or run a local capture in the browser test broker."""
import argparse
import os
from pathlib import Path
from statistics import median
import subprocess

from web_timings import SCRIPT_PHASES, script_profiles


def replay(directory, width):
    env = dict(os.environ, ORBITA_JS_CAPTURE=str(directory.resolve()), ORBITA_JS_WIDTH=str(width))
    result = subprocess.run(
        ["cargo", "test", "--locked", "--offline", "-p", "orbita-ui", "--lib",
         "--features", "web-timing", "--", "--ignored", "--nocapture", "--test-threads=1",
         "apps::browser::integration::script_profile::local_script_costs"],
        cwd=Path(__file__).resolve().parent.parent, env=env, stdout=subprocess.PIPE,
        timeout=1200, check=True, text=True)
    events = script_profiles(result.stdout)
    if len(events) != 1:
        raise RuntimeError("expected one complete initial batch in the local capture")
    return events[0]


def report(events):
    total = median(e["worker_ms"] for e in events)
    print(f"Document {events[0]['document']} · {len(events)} samples · worker {total:.3f} ms")
    print(f"{'phase':14} {'calls':>8} {'worker ms':>12} {'share':>9}")
    for name in SCRIPT_PHASES:
        stages = [e["phases"][name] for e in events]
        calls = median(s["calls"] for s in stages)
        cost = median(s["worker_ms"] for s in stages)
        share = f"{100 * cost / total:.1f}%" if total else "—"
        print(f"{name:14} {calls:8g} {cost:12.3f} {share:>9}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--trace", type=Path, help="serial.log from web-online-trace")
    source.add_argument("--capture", type=Path, help="directory with urls.json and numbered public files")
    parser.add_argument("--width", type=int, default=480, help="replay width in pixels")
    parser.add_argument("--runs", default=1, type=int, help="number of offline replays for medians")
    args = parser.parse_args()
    if args.trace:
        if args.runs != 1 or args.width != 480:
            parser.error("--runs and --width require --capture")
        with args.trace.open("rb") as f:
            records = script_profiles(f.read(8 * 1024 * 1024).decode(errors="replace"))
            if f.read(1):
                parser.error("trace exceeds 8 MiB")
        if not records:
            parser.error("no JavaScript cost samples in this trace")
        for entry in records:
            report([entry])
    else:
        if not 1 <= args.runs <= 9 or not 320 <= args.width <= 1920:
            parser.error("choose 1..9 runs and a width in 320..1920")
        report([replay(args.capture, args.width) for _ in range(args.runs)])


if __name__ == "__main__":
    main()
