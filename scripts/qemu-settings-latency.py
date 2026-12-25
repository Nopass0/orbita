#!/usr/bin/env python3
"""Time real QMP input to the first qualifying Settings frame at 1920×1080."""
import argparse
import json
from pathlib import Path
import runpy
import shutil
import subprocess
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gui-smoke", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    out = args.output.resolve()
    serial = out / "serial.log"
    out.mkdir(parents=True, exist_ok=True)
    if serial.exists():
        parser.error("use a fresh output directory")
    helper = runpy.run_path(str(args.gui_smoke))
    cmd = [x.replace("{serial}", str(serial)) for x in args.qemu]
    with (out / "qemu.stderr").open("wb") as stderr:
        proc = subprocess.Popen([*cmd, "-qmp", "stdio"], stdin=subprocess.PIPE,
                                stdout=subprocess.PIPE, stderr=stderr)
        try:
            qmp = helper["Qmp"](proc.stdout, proc.stdin)
            helper["wait_ready"](serial, "software", 90)
            result = trace(out, serial, helper, qmp)
            (out / "result.json").write_text(json.dumps(result, indent=2) + "\n")
            print(json.dumps(result), flush=True)
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


def trace(out, serial, helper, qmp):
    shot = out / "sample.ppm"

    def snap():
        qmp.call("screendump", filename=str(shot))
        w, h, raw = helper["read_ppm"](shot)
        if (w, h) != (1920, 1080):
            raise AssertionError((w, h))
        return raw

    def roi(raw, x0, y0, x1, y1):
        return [raw[i:i+3] for y in range(y0, y1, 8)
                for x in range(x0, x1, 8) for i in [(y * 1920 + x) * 3]]

    def difference(a, b):
        return sum(sum(abs(x-y) for x, y in zip(p, q)) >= 36
                   for p, q in zip(a, b)) / len(a)

    def event(down):
        qmp.call("input-send-event", events=[
            {"type": "btn", "data": {"down": down, "button": "left"}}])

    def tick():
        helper["wait_for_gui_cycles"](serial, count=1, timeout=30)

    def move_to(x, y):
        qmp.call("input-send-event", events=[
            {"type": "abs", "data": {"axis": axis, "value": round(v * 32767 / n)}}
            for axis, v, n in (("x", x, 1920), ("y", y, 1080))])

    def press_at(x, y):
        move_to(x, y)
        tick()
        event(True)
        tick()

    def send_key(*keys):
        qmp.call("send-key", keys=[{"type": "qcode", "data": k} for k in keys],
                 **{"hold-time": 100})

    def measure(action, accept, name):
        start = time.monotonic()
        action()
        while time.monotonic() - start < 22:
            frame = snap()
            t = time.monotonic()
            if accept(frame):
                shutil.copyfile(shot, out / f"{name}.ppm")
                return round((t - start) * 1000, 2)
            time.sleep(max(0, 0.08 - (time.monotonic() - t)))
        raise TimeoutError(name)

    tick()
    if "pointer = virtio-tablet" not in serial.read_text(errors="replace"):
        raise RuntimeError("expected virtio-tablet")
    window = lambda raw: roi(raw, 550, 250, 1290, 730)
    menu = lambda raw: (roi(raw, 1090, 310, 1300, 545), roi(raw, 1090, 633, 1300, 938))
    menu_diff = lambda a, b: max(difference(x, y) for x, y in zip(a, b))
    desktop = window(snap())
    report = {"open_ms": [], "dropdown_ms": [], "close_ms": []}
    for i in range(2):
        press_at(1095, 1034)  # last of six pinned dock buttons
        report["open_ms"].append(measure(lambda: event(False),
            lambda f: difference(window(f), desktop) >= 0.65, f"open-{i}"))
        move_to(1196, 590)  # clear any dock hover preview before differencing
        tick()
        tick()
        settings = menu(snap())
        shutil.copyfile(shot, out / f"stable-{i}.ppm")
        press_at(1196, 590)
        report["dropdown_ms"].append(measure(lambda: event(False),
            lambda f: menu_diff(menu(f), settings) > 0.11, f"menu-{i}"))
        measure(lambda: send_key("esc"), lambda f: menu_diff(menu(f), settings) < 0.04,
                f"menu-dismissed-{i}")
        report["close_ms"].append(measure(lambda: send_key("ctrl", "w"),
            lambda f: difference(window(f), desktop) < 0.035, f"closed-{i}"))
        tick()
    return report


if __name__ == "__main__":
    main()
