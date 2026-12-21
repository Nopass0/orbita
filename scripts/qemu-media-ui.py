#!/usr/bin/env python3
"""Exercise both media processes on a fresh 1920x1080 desktop, normal kernel."""
import argparse
from pathlib import Path
import runpy
import subprocess
import time

parallel = runpy.run_path(str(Path(__file__).with_name("qemu-parallel-ui.py")))
Qmp, wait_for = parallel["Qmp"], parallel["wait_for"]
read_serial, read_ppm = parallel["read_serial"], parallel["read_ppm"]
VIDEO = (680, 540, (70, 92, 610, 365))
PHOTO = (640, 444, (60, 91, 580, 392))


def picture(rgb, width, height, bounds):
    """Crop inside the opaque picture, excluding title, controls and terminal."""
    x = (1920 - width) // 2 - 60 + 32
    y = (1080 - height) // 2 - 40 + 28
    left, top, right, bottom = bounds
    return b"".join(rgb[(row * 1920 + x + left) * 3:(row * 1920 + x + right) * 3]
                    for row in range(y + top, y + bottom))


def changed(a, b):
    """Count visibly changed RGB components, ignoring rounding noise."""
    assert a and len(a) == len(b)
    return sum(abs(x - y) > 8 for x, y in zip(a, b))


def exercise(qmp, serial, out):
    def wait(marker, offset=0):
        return wait_for(serial, 45, lambda log: marker in log[offset:], marker)

    def keys(*codes):
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        time.sleep(.11)

    def launch(name):
        offset = len(read_serial(serial))
        for c in "bg " + name:
            keys("spc" if c == " " else c)
        keys("ret")
        wait(f"desktop: native window opened {name} pid=", offset)
        if name == "images":
            wait("desktop: media image 640x400", offset)
        time.sleep(.9)

    def move(x, y):
        qmp.call("input-send-event", events=[
            {"type": "abs", "data": {"axis": axis, "value": round(pos * 32767 / limit)}}
            for axis, pos, limit in (("x", x, 1920), ("y", y, 1080))])
        time.sleep(.18)

    def close(name):
        offset = len(read_serial(serial))
        keys("ctrl", "w")
        wait(f"desktop job {name} exit=0", offset)
        time.sleep(.7)

    def capture(name, photo=False):
        parallel["helpers"]["check_panic"](read_serial(serial))
        path = (out / (name + ".ppm")).resolve()
        qmp.call("screendump", filename=str(path))
        width, height, rgb = read_ppm(path)
        assert (width, height) == (1920, 1080)
        return picture(rgb, *(PHOTO if photo else VIDEO))

    def motion(name):
        first = capture(name)
        assert max(first) - min(first) > 80, f"{name}: empty picture"
        for _ in range(6):
            time.sleep(.5)
            delta = changed(first, capture(name + "-moving"))
            if delta > len(first) // 200:
                print(name, delta, "changed components", flush=True)
                return
        raise AssertionError(f"{name}: no motion in the video surface")

    def still(name):
        # Allow a final in-flight decode to reach the display.
        time.sleep(.5)
        first = capture(name)
        for _ in range(4):
            time.sleep(.65)
            second = capture(name + "-stable")
            if first == second:
                return first
            first = second
        raise AssertionError(f"{name}: playback did not stop")

    log = wait("gui timings backend=gop")
    assert "boots=1 " in log, "use a fresh disposable disk"
    move(1480, 852)
    keys("ctrl", "alt", "t")
    time.sleep(.9)
    launch("video")
    motion("video")
    keys("spc")
    paused = still("paused")
    # Two 5s steps put the 8s demo at the start, regardless of boot speed.
    keys("left")
    keys("left")
    start = still("start")
    keys("right")
    forward = still("forward")
    assert changed(start, forward) > len(paused) // 200, "Right did not change the picture"
    keys("left")
    backward = still("backward")
    assert backward == start, "Left did not restore the first frame"
    # Halfway along the timeline, still paused. Exclude the controls from
    # the image comparison so the focus ring cannot count as a seek.
    move(932, 725)
    for down in (True, False):
        qmp.call("input-send-event", events=[
            {"type": "btn", "data": {"button": "left", "down": down}}])
        time.sleep(.18)
    move(1480, 852)
    middle = still("timeline")
    assert changed(start, middle) > len(start) // 200, "timeline click did not seek"
    keys("spc")
    time.sleep(.5)
    motion("resumed")
    close("video")

    launch("images")
    photo = capture("images", photo=True)
    assert max(photo) - min(photo) > 80, "empty photo"
    time.sleep(.6)
    assert capture("images-stable", photo=True) == photo, "unexpected change in still image"
    close("images")
    log = read_serial(serial)
    assert log.count("UEFI entry reached") == 1
    assert "exit=139" not in log and "panic" not in log.lower()
    print("media windows, motion, pause, seek, resume and clean exits passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    args.output.mkdir(exist_ok=True, parents=True)
    with subprocess.Popen([*args.qemu, "-qmp", "stdio"],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        try:
            exercise(Qmp(proc.stdout, proc.stdin), args.serial, args.output)
        finally:
            proc.terminate()


if __name__ == "__main__":
    main()
