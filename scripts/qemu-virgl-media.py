#!/usr/bin/env python3
"""Verify pixels, guest Servo JS sizes and live F11/F12 on a 3440x1440 VirGL guest.

Use an opt-in virgl-readback-smoke kernel, 150% scaling, an empty disposable
disk and a test delivery containing /pkg/servo.tgz. The HTTP fixture and QMP
helpers are shared with qemu-browser-servo.py. No host browser is involved.
"""
import argparse
import http.server
from pathlib import Path
import re
import runpy
import subprocess
import threading
import time


servo = runpy.run_path(str(Path(__file__).with_name("qemu-browser-servo.py")))
ui = servo["ui"]
PROOF = re.compile(
    r"virgl proof page=(\d+)x(\d+) bg=(\d+) css=(\d+) js=(\d+) "
    r"card=(\d+)x(\d+) source=(\d+)x(\d+)\b"
)


def verify_pixels(report, css):
    """Reject blank, stale, mis-scaled or metadata-only scene reports."""
    w, h, bg, card, script, card_w, card_h, src_w, src_h = map(int, report)
    if not (0 < w <= 3440 and 0 < h <= 1440 and min(bg, card, script) > 1000):
        return False
    # On this fixed ultrawide profile both maximized states must occupy
    # the whole monitor width, even though Servo renders at 1920 pixels.
    if css[0] == 1920 and w != 3440:
        return False
    if css[0] != 1920 and abs(css[0] - w) > 1:
        return False
    if abs(w - card_w) > 1 or abs(h - card_h) > 1:
        return False
    fit = min(1., 1920 / w, 1080 / h)
    return (src_w, src_h) == css and all(
        abs(d - p * fit) <= 1 for d, p in zip(css, (w, h))
    )


def exercise(qmp, server, serial):
    def keys(*codes):
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        time.sleep(.13)

    def check(log):
        for error in ("gpu frame error", "virgl proof error", "exit=139", "backend=gop"):
            if error in log:
                raise AssertionError((error, log[-1200:]))
        if log.count("UEFI entry reached") > 1:
            raise AssertionError("guest rebooted")

    def wait(marker, timeout=45):
        def reached(log):
            check(log)
            return marker in log and log.count("UEFI entry reached") == 1
        ui["wait_for"](serial, timeout, reached, marker)

    wait("gui renderer = virgl GPU 3440x1440", 120)
    wait("gui timings backend=virgl-submit")
    keys("ctrl", "alt", "t")
    wait("desktop: workspace terminal pid=")
    time.sleep(1)
    command = f"bg browser --servo-live-fixture http://10.0.2.2:{server.server_port}/servo.html"
    for char in command:
        keys(*servo["KEYS"].get(char, (char,)))
    keys("ret")
    wait("desktop: workspace browser pid=")
    seen = 0
    size_count = 0

    def measure(name, expected, timeout=85):
        nonlocal seen, size_count
        started = time.monotonic()
        result = None

        def ready(log):
            nonlocal result
            check(log)
            if "desktop job browser exit=" in log or server.loads > 1:
                raise AssertionError((name, server.loads, log[-1200:]))
            if not set(servo["FILES"]) <= server.paths or len(server.sizes) <= size_count:
                return False
            css = server.sizes[-1]
            reports = PROOF.findall(log)
            if len(reports) <= seen or not expected(*css):
                return False
            report = reports[-1]
            if not verify_pixels(report, css):
                return False
            result = len(reports), len(server.sizes), css, report
            return True

        try:
            ui["wait_for"](serial, timeout, ready, name)
        except TimeoutError:
            reports = PROOF.findall(ui["read_serial"](serial))
            print(name, "requested", server.paths, "DOM sizes", server.sizes,
                  "GPU reports", reports[-3:], flush=True)
            raise
        seen, size_count, css, report = result
        print(name, "inner", css, "painted", tuple(map(int, report[:2])),
              "bg/css/js", tuple(map(int, report[2:5])),
              "seconds", round(time.monotonic() - started, 1), flush=True)
        return css

    original = measure("servo-native", lambda w, h: 1440 < w < 1920 and 855 < h <= 1080, 155)
    keys("f11")
    wide = measure("servo-max", lambda w, h: w == 1920 and 640 <= h <= 1080)
    keys("f12")
    measure("servo-inspector", lambda w, h: w == wide[0] and 0 < h < wide[1])
    keys("f12")
    measure("servo-restored-inspector", lambda w, h: (w, h) == wide)
    keys("f11")
    measure("servo-restored", lambda w, h: (w, h) == original)
    keys("ctrl", "w")
    wait("desktop job browser exit=0")
    if server.loads != 1:
        raise AssertionError(("resizing replayed navigation", server.loads))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    if not args.qemu or args.serial.exists():
        parser.error("provide a QEMU command with a fresh serial path")
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), servo["Site"]) as server:
        server.paths = set()
        server.media = False
        server.resize = True
        server.sizes = []
        server.loads = 0
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            with subprocess.Popen([*args.qemu, "-qmp", "stdio"],
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  creationflags=getattr(subprocess, "BELOW_NORMAL_PRIORITY_CLASS", 0)) as proc:
                try:
                    exercise(ui["Qmp"](proc.stdout, proc.stdin), server, args.serial)
                finally:
                    proc.terminate()
        finally:
            server.shutdown()


if __name__ == "__main__":
    main()
