#!/usr/bin/env python3
"""Test six SDK windows or a persistent override on a 1920x1080 guest."""
import argparse
from pathlib import Path
import re
import runpy
import subprocess
import time

helpers = runpy.run_path(str(Path(__file__).with_name("qemu-native-app.py")))
Qmp, wait_for = helpers["Qmp"], helpers["wait_for"]
read_serial, read_ppm = helpers["read_serial"], helpers["read_ppm"]
APPS = {"calculator", "monitor", "about", "files", "images", "settings"}


def exercise(qmp, serial, out, boot=None):
    def wait(marker, offset=0):
        return wait_for(serial, 45, lambda log: marker in log[offset:], marker)

    def move(x, y):
        qmp.call("input-send-event", events=[
            {"type": "abs", "data": {"axis": axis, "value": round(v * 32767 / size)}}
            for axis, v, size in [("x", x, 1920), ("y", y, 1080)]])
        time.sleep(.13)

    def button(down):
        qmp.call("input-send-event", events=[
            {"type": "btn", "data": {"button": "left", "down": down}}])
        time.sleep(.13)

    def click(x, y):
        move(x, y)
        button(True)
        button(False)

    def keys(*codes):
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        time.sleep(.11)

    def command(text):
        for c in text:
            keys({" ": "spc", "/": "slash", ".": "dot", "-": "minus"}.get(c, c))
        keys("ret")
        time.sleep(.3)

    def capture(name):
        time.sleep(.45)
        path = (out / (name + ".ppm")).resolve()
        qmp.call("screendump", filename=str(path))
        width, height, rgb = read_ppm(path)
        assert (width, height) == (1920, 1080)
        return rgb

    def patch(rgb, where):
        x, y = map(int, where)
        return b"".join(rgb[(i * 1920 + x + 35) * 3:(i * 1920 + x + 325) * 3]
                        for i in range(y + 60, y + 390))

    log = wait("gui timings backend=gop")
    if boot is not None:
        # Use a normal kernel, a fresh writable disk and the real launcher.
        assert f"boots={boot} " in log
        assert "desktop: native window opened" not in log
        keys("ctrl", "spc")
        time.sleep(.8)
        command("calculator")
        wait("desktop: native window opened calculator pid=")
        move(1550, 955)
        time.sleep(.8)
        before = patch(capture(f"boot-{boot}"), (720, 290))
        keys("ctrl", "alt", "t")
        time.sleep(.9)
        if boot == 1:
            command("ui edit calculator")
            command("write ui/apps/calculator/style.css")
        else:
            command("ui reset calculator")
        keys("ctrl", "w")
        time.sleep(.9)
        after = patch(capture(f"changed-{boot}"), (720, 290))
        assert after != before, "the visible design did not change"
        # Let an entire periodic writeback pass finish before stopping QEMU.
        time.sleep(6)
        log = read_serial(serial)
        assert "vfs sync wrote" in log and log.count("UEFI entry reached") == 1
        assert "panic" not in log.lower()
        return before, after

    order = re.findall(r"desktop: native window opened (\w+) pid=", log)
    assert len(order) == 6 and set(order) == APPS, order
    assert "native slot busy" not in log and "desktop job " not in log
    assert "gui parallel raster complete (2 AP bands)" in log
    assert log.count("desktop: label updated updates ") >= 2
    assert "desktop: label updated size 96 × 60" in log
    positions = {}
    # Move the top window first so every title bar is reachable.
    for i, target in zip(reversed(range(6)), [
        (1200, 68), (1200, 533), (360, 68), (360, 533), (780, 533), (780, 68)
    ]):
        positions[order[i]] = target
        move(720 + 32 * i + 100, 290 + 28 * i + 22)
        button(True)
        move(target[0] + 100, target[1] + 22)
        button(False)
    print("windows", positions, flush=True)
    capture("arranged")
    x, y = positions["calculator"]
    click(x + 96, y + 21)
    offset = len(read_serial(serial))
    keys("6")
    keys("shift", "8")
    keys("7")
    keys("ret")
    wait("desktop: label updated result 42", offset)
    move(1550, 955)
    dark = capture("desktop-dark")
    sx, sy = positions["settings"]
    click(sx + 90, sy + 23)
    keys("l")
    wait("desktop: preference theme light")
    move(1550, 955)
    light = capture("desktop-light")
    assert patch(dark, (x, y)) != patch(light, (x, y))
    keys("d")
    wait("desktop: preference theme dark")
    # The settings window closes, the monitor and calculator remain usable.
    offset = len(read_serial(serial))
    keys("ctrl", "w")
    wait("desktop job settings exit=0", offset)
    wait("desktop: label updated updates ", offset)
    keys("ctrl", "alt", "t")
    time.sleep(.6)
    # Move the terminal out of the calculator's bounds. Five native
    # windows remain, so this is the sixth cascading window.
    move(780, 432)
    button(True)
    move(1700 if x < 1120 else 135, 430)
    button(False)
    move(1630, 957)
    command("ui edit calculator")
    base = patch(capture("before-edit"), (x, y))
    command("write ui/apps/calculator/style.css invalid")
    assert patch(capture("invalid-edit"), (x, y)) == base
    # Empty CSS is legal and visibly switches to the OV01 defaults.
    command("write ui/apps/calculator/style.css")
    assert patch(capture("valid-edit"), (x, y)) != base
    command("ui reset calculator")
    assert patch(capture("restored"), (x, y)) == base
    command("lang en")
    wait("lang=en", offset)
    command("run hello")
    wait("app hello exited with code 0", offset)
    command("bg settings")
    wait("desktop: native window opened settings pid=", offset)
    capture("reopened")
    keys("ctrl", "w")
    time.sleep(.4)
    keys("ctrl", "w")
    time.sleep(.6)
    click(x + 96, y + 21)
    for key in ("c", "8", "minus", "3", "ret"):
        keys(key)
    wait("desktop: label updated result 5", offset)
    log = wait("2/16", offset)
    assert log.count("UEFI entry reached") == 1
    assert "exit=139" not in log and "panic" not in log.lower()
    capture("after")
    print("\n".join(line for line in log.splitlines() if "gui timings" in line))
    print("parallel desktop passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--persistence", action="store_true",
                        help="boot a normal kernel twice on the same disposable disk")
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    args.output.mkdir(exist_ok=True, parents=True)
    def run(boot=None):
        with subprocess.Popen([*args.qemu, "-qmp", "stdio"],
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
            try:
                return exercise(Qmp(proc.stdout, proc.stdin), args.serial, args.output, boot)
            finally:
                proc.terminate()

    if args.persistence:
        stock, personal = run(1)
        args.serial.rename(args.output / "serial-boot-1.log")
        restored, reset = run(2)
        assert restored == personal, "the personal design changed after reboot"
        assert reset == stock, "reset did not restore the original design"
        print("persistent desktop design passed")
    else:
        run()


if __name__ == "__main__":
    main()
