#!/usr/bin/env python3
"""Test real Explorer moves and fixed-size Calculator on a clean 1920x1080 guest."""
import argparse
from pathlib import Path
import runpy
import secrets
import subprocess
import time

helpers = runpy.run_path(str(Path(__file__).with_name("qemu-workspaces.py")))
Qmp, wait_for = helpers["Qmp"], helpers["wait_for"]
read_serial, read_ppm, changed = helpers["read_serial"], helpers["read_ppm"], helpers["changed"]
KEYS = {**helpers["KEYS"], "-": ("minus",), "!": ("shift", "1")}


def crop(rgb, rect):
    x, y, w, h = rect
    return b"".join(rgb[(i * 1920 + x) * 3:(i * 1920 + x + w) * 3] for i in range(y, y + h))


def exercise(qmp, serial, out):
    def wait(text, offset=0):
        log = wait_for(serial, 45, lambda s: text in s[offset:], text)
        print(next(line for line in log[offset:].splitlines() if text in line), flush=True)
        return log

    def move(x, y):
        qmp.call("input-send-event", events=[
            {"type": "abs", "data": {"axis": a, "value": round(p * 32767 / size)}}
            for a, p, size in [("x", x, 1920), ("y", y, 1080)]])
        time.sleep(.16)

    def button(down, delay=.17):
        qmp.call("input-send-event", events=[
            {"type": "btn", "data": {"button": "left", "down": down}}])
        time.sleep(delay)

    def key(*codes):
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        time.sleep(.11)

    def command(line):
        for c in line:
            key(*KEYS.get(c, (c,)))
        key("ret")
        time.sleep(.4)

    def shot(name):
        time.sleep(.6)
        path = (out / f"{name}.ppm").resolve()
        qmp.call("screendump", filename=str(path))
        w, h, rgb = read_ppm(path)
        assert (w, h) == (1920, 1080)
        return rgb

    def drag(start, end, preview=None, cancel=False):
        move(*start)
        button(True)
        move(*(round((a + b) / 2) for a, b in zip(start, end)))
        move(*end)
        if preview:
            shot(preview)
        if cancel:
            key("esc")
        button(False)
        move(1550, 865)

    def compare(first, second, rect, different, message):
        count = changed(crop(first, rect), crop(second, rect))
        print(f"{message} | {count} changed components", flush=True)
        assert (count > 1800 if different else count < 350), message

    def close(app):
        offset = len(read_serial(serial))
        key("ctrl", "w")
        wait(f"desktop job {app} exit=0", offset)
        time.sleep(.65)

    log = wait("gui timings backend=gop")
    assert "pointer = virtio-tablet" in log and "boots=1 " in log, "use a fresh disk and virtio tablet"
    key("ctrl", "alt", "t")
    wait("desktop: builtin terminal opened window=")
    time.sleep(.65)
    suffix = secrets.token_hex(2)
    origin = "/home/user/demo" + suffix
    folder = "box" + suffix
    target = "/home/user/" + folder
    print("test paths", origin, target, flush=True)
    command(f"mkdir {origin}/{folder}")
    command(f"write {origin}/note.txt dragok")
    command(f"bg explorer {origin}")
    wait("desktop: workspace explorer pid=")
    move(1550, 865)
    before = shot("before")

    # The second window is 860x540 at (502,258). Its tiles have a 116 px pitch.
    directory, note, desktop = (786, 372), (902, 372), (364, 625)
    drag(note, directory, "file-drag", cancel=True)
    cancelled = shot("cancelled")
    drag(note, directory)
    after = shot("file-moved")
    compare(cancelled, after, (854, 324, 96, 98), True, "file entered directory")
    # The selected state changes on an aborted drag. The unselected folder stays.
    compare(before, cancelled, (740, 328, 91, 80), False, "Escape preserved directory")
    drag(directory, desktop, "folder-drag")
    on_desktop = shot("on-desktop")
    compare(after, on_desktop, (319, 579, 90, 90), True, "folder appeared on desktop")
    drag(desktop, directory, "return-drag")
    back = shot("returned")
    compare(on_desktop, back, (741, 327, 90, 90), True, "folder returned to Explorer")
    drag(directory, desktop)
    shot("final-desktop")
    close("explorer")

    # Verify actual path and file contents in a separate process. Only the
    # shell's successful read and absence checks may start Calculator.
    command(f"test ! -d {origin}/{folder} && test ! -f {origin}/note.txt && "
            f"test $(cat {target}/note.txt) = dragok && bg calculator")
    wait("desktop: native window opened calculator pid=")
    body = (780, 385, 302, 330)
    blank = shot("calculator-zero")
    key("6")
    key("shift", "8")
    key("7")
    key("ret")
    answer = shot("calculator")
    compare(blank, answer, (780, 380, 302, 115), True, "calculator processed 6 * 7")
    # 360x420 at (752,318), with the terminal as the only other window.
    drag((1108, 734), (1240, 836))
    resized = shot("calculator-grip")
    compare(answer, resized, body, False, "resize grip inactive")
    move(846, 340)
    for _ in range(2):
        button(True, .075)
        button(False, .075)
    move(1550, 865)
    compare(answer, shot("calculator-double"), body, False, "double-click cannot maximize")
    close("calculator")
    close("terminal")
    log = read_serial(serial)
    assert log.count("UEFI entry reached") == 1 and "exit=139" not in log and "panic" not in log.lower()
    print("guest drag/drop, readback and fixed window checks passed", flush=True)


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
