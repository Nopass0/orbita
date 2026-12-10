#!/usr/bin/env python3
"""Select all built-in Orbita PNG wallpapers in a fresh QEMU guest and compare GOP pixels."""

import argparse
import json
from pathlib import Path
import runpy
import subprocess
import time

HERE = Path(__file__).resolve().parent
SHARED = runpy.run_path(str(HERE / "gui-smoke.py"))
Qmp = SHARED["Qmp"]
read_ppm = SHARED["read_ppm"]
wait_ready = SHARED["wait_ready"]
wait_for_gui_cycles = SHARED["wait_for_gui_cycles"]
type_console_text = SHARED["type_console_text"]


def compare_photo(screenshot, asset, reference_path):
    """Checks an unobstructed screen region against an independent decoder."""
    width, height, rendered = screenshot
    subprocess.run(
        ["convert", str(asset), "-filter", "Triangle", "-resize", f"{width}x{height}^",
         "-gravity", "center", "-extent", f"{width}x{height}", "-depth", "8",
         f"PPM:{reference_path}"],
        check=True,
    )
    rw, rh, reference = read_ppm(reference_path)
    if (rw, rh) != (width, height):
        raise AssertionError("reference size does not match screenshot")
    total = 0
    close = 0
    for y in range(height * 25 // 100, height * 72 // 100, 15):
        for x in range(width * 79 // 100, width * 95 // 100, 11):
            offset = (y * width + x) * 3
            delta = sum(abs(rendered[offset + k] - reference[offset + k]) for k in range(3))
            close += delta <= 30
            total += 1
    if total == 0:
        raise AssertionError("no screenshot pixels sampled")
    return close / total


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--only", choices=("alpine", "rainforest", "rice-terraces", "pixel-castle", "cloud-castle"))
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True,
                        help="QEMU executable and arguments (last option)")
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    assets = HERE.parent / "assets" / "wallpapers"
    proc = subprocess.Popen([*args.qemu, "-qmp", "stdio"], stdin=subprocess.PIPE,
                            stdout=subprocess.PIPE)
    try:
        qmp = Qmp(proc.stdout, proc.stdin)
        wait_ready(args.serial, "software", 110)

        def send(*names, hold=120):
            qmp.call("send-key", keys=[{"type": "qcode", "data": name} for name in names],
                     **{"hold-time": hold})

        def step(*names):
            send(*names)
            wait_for_gui_cycles(args.serial, count=1)

        result = {}
        for number, name in [(7, "alpine"), (8, "rainforest"),
                             (9, "rice-terraces"), (10, "pixel-castle"), (11, "cloud-castle")]:
            if args.only and args.only != name:
                continue
            step("ctrl", "alt", "t")
            type_console_text(f"wallpaper {number}", send)
            wait_for_gui_cycles(args.serial, count=1)
            step("ret")
            step("ctrl", "w")
            shot = (args.output / f"{name}.ppm").resolve()
            reference = (args.output / f"ref-{name}.ppm").resolve()
            deadline = time.monotonic() + 35
            score = 0.0
            while time.monotonic() < deadline:
                qmp.call("screendump", filename=str(shot))
                score = compare_photo(read_ppm(shot), assets / f"{name}.png", reference)
                if score >= 0.95:
                    break
                time.sleep(0.3)
            if score < 0.95:
                raise AssertionError(f"{name}: saw {score:.1%} matching desktop pixels")
            result[name] = {"source_pixel_match": round(score, 4),
                            "screenshot": shot.name}
        (args.output / "wallpaper-result.json").write_text(json.dumps(result, indent=2) + "\n")
        print(json.dumps(result))
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


if __name__ == "__main__":
    main()
