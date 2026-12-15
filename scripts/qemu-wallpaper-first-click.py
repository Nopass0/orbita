#!/usr/bin/env python3
"""Time real QMP input to the first qualifying Settings frame at 1920×1080."""
import argparse
import json
from pathlib import Path
import runpy
import shutil
import subprocess
import os
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gui-smoke", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--preset", choices=("alpine", "cloud-castle", "glacier-arc"), default="alpine")
    parser.add_argument("--direct-card", action="store_true",
                        help="use the current Appearance grid's Alpine card, not the older dropdown")
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    if args.direct_card and args.preset != "alpine":
        parser.error("--direct-card requires --preset alpine")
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
            result = trace(out, serial, helper, qmp, args.preset, args.direct_card)
            (out / "result.json").write_text(json.dumps(result, indent=2) + "\n")
            print(json.dumps(result), flush=True)
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


def trace(out, serial, helper, qmp, preset="alpine", direct_card=False):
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
    # Calculate the references before injecting the first measured event.
    ref = {}
    offsets = tuple((y * 1920 + x) * 3 for y in range(280, 770, 15)
                    for x in range(1530, 1820, 11))
    for name in (preset,):
        asset = Path(os.environ["ORBITA_PHOTO_ROOT"]) / f"{name}.png"
        reference = out / f"ref-{name}.ppm"
        subprocess.run(["convert", str(asset), "-filter", "Triangle", "-resize", "1920x1080^",
                        "-gravity", "center", "-extent", "1920x1080", "-depth", "8",
                        f"PPM:{reference}"], check=True)
        width, height, raw = helper["read_ppm"](reference)
        assert (width, height) == (1920, 1080)
        ref[name] = tuple(raw[i:i+3] for i in offsets)

    def score(raw, name):
        return sum(sum(abs(x-y) for x, y in zip(raw[i:i+3], expected)) <= 30
                   for i, expected in zip(offsets, ref[name])) / len(offsets)

    def settle():
        tick()
        tick()
        return snap()

    def wait_applied(name, observed, old, case):
        # Only time screenshot sampling and injection, never asset decoding by the host.
        start = time.monotonic()
        event(False)
        while time.monotonic() - start < 24:
            frame = snap()
            elapsed = time.monotonic() - start
            if score(frame, name) >= 0.95 and menu_diff(menu(frame), observed) > 0.10:
                shutil.copyfile(shot, out / f"applied-{case}.ppm")
                return {"ms": round(elapsed * 1000, 2), "match": round(score(frame, name), 4),
                        "before_match": round(old, 4)}
            time.sleep(0.06)
        shutil.copyfile(shot, out / f"failed-{case}.ppm")
        raise TimeoutError((case, name, score(frame, name), menu_diff(menu(frame), observed)))

    desktop = window(snap())
    press_at(1095, 1034)
    report = {"settings_open_ms": measure(lambda: event(False),
            lambda f: difference(window(f), desktop) >= 0.65, "opened"), "rows": []}
    if direct_card:
        if preset != "alpine":
            raise AssertionError("direct-card fixture is calibrated only for Alpine")
        name = "alpine"
        case = "first-alpine"
        # From the actual 1920x1080 Settings frame: fourth tile of second row.
        # This build uses visible wallpaper cards in lieu of the old dropdown.
        move_to(1239, 453)
        observed = settle()
        before = score(observed, name)
        assert before < 0.95, (case, before)
        shutil.copyfile(shot, out / "before-alpine.ppm")
        event(True)
        tick()
        row = wait_applied(name, menu(observed), before, case)
        row.update(case=case, control="direct-card")
        report["rows"].append(row)
        print(json.dumps(row), flush=True)
        return report
    for case, name, y, expected_before in [
            (f"first-{preset}", preset, {"alpine": 404, "cloud-castle": 548, "glacier-arc": 584}[preset], False),
    ]:
        move_to(1196, 590)
        closed = settle()
        before = score(closed, name)
        assert (before >= 0.95) == expected_before, (case, before)
        press_at(1196, 590)
        dropdown_ms = measure(lambda: event(False),
            lambda f: menu_diff(menu(f), menu(closed)) > 0.11, f"menu-{case}")
        move_to(1196, y)
        observed = settle()
        shutil.copyfile(shot, out / f"menu-stable-{case}.ppm")
        event(True)
        tick()
        row = wait_applied(name, menu(observed), before, case)
        row.update(case=case, dropdown_ms=dropdown_ms)
        report["rows"].append(row)
        (out / "partial.json").write_text(json.dumps(report, indent=2) + "\n")
        print(json.dumps(row), flush=True)
    return report


if __name__ == "__main__":
    main()
