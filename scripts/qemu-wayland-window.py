#!/usr/bin/env python3
"""Run the unmodified Debian weston-simple-shm client as a private desktop job.

The input disk must include weston-simple-shm.orbimg prepared by import-linux.
Each launch must open its own display, draw a changing buffer, survive input
and exit. The test QEMU instance has no network interface or host display.
"""
import json
import re
import time
from gui_fixture import actions, arguments, changed, gui, run

NAME = "weston-simple-shm"
MAPPED = f"linux: Wayland mapped private root sdk=0 network=offline name={NAME} elapsed_ms="
BAD = ("PANIC:", "Exception Type", "unowned frame", "linux: Wayland stopped:",
       "desktop: load elf ", "[app] elf:", "linux: Telegram ", "desktop job wayland exit=139")
FIELDS = ("elapsed_ms", "calls", "timers", "enosys", "clients", "errors", "frames", "releases")
ROW = re.compile(r"^linux: Wayland stop elapsed_ms=(\d+) calls=(\d+) timers=(\d+) enosys=(\d+) "
                 r"clients=(\d+) protocol_errors=(\d+) frames=(\d+) releases=(\d+) notices=\d+ last=none\r?$", re.M)


def check(log, count):
    """Match actual process IDs, private root, frame delivery and clean shutdown."""
    starts = re.findall(r"^desktop: load wayland pid=(\d+) mapping\+image=\d+ms warm=0 sdk_pages=0\r?$", log, re.M)
    mounts = re.findall(r"^desktop: native window opened wayland pid=(\d+) ", log, re.M)
    exits = re.findall(r"^desktop job wayland exit=0 slices=\d+ pid=(\d+) ", log, re.M)
    frames = re.findall(r"^linux: Wayland view presented (\d+)x(\d+) elapsed_ms=(\d+)\r?$", log, re.M)
    rows = [dict(zip(FIELDS, map(int, m.groups()))) for m in ROW.finditer(log)]
    if (count < 1 or any(bad in log for bad in BAD) or log.count("UEFI entry reached") != 1
            or log.count(MAPPED) != count or len(set(starts)) != count or len(starts) != count
            or log.count("desktop job wayland exit=") != count or starts != mounts or starts != exits
            or len(frames) != count or len(rows) != count
            or log.count("linux: Wayland desktop decorations negotiated") != count):
        raise ValueError(f"window lifecycle mismatch: {starts}, {mounts}, {exits}, {frames}, {rows}")
    for row, pid, (width, height, first) in zip(rows, starts, frames):
        if (row["enosys"] or row["errors"] or row["clients"] < 1 or row["frames"] < 3
                or not row["timers"] or not row["calls"] or not 0 < int(first) <= row["elapsed_ms"]
                or (int(width), int(height)) != (960, 600)):
            raise ValueError(f"invalid window counters: {row}, first={first} size={width}x{height}")
        row.update(pid=int(pid), first_ms=int(first), width=int(width), height=int(height))
    return rows


def exercise(qmp, out, root, verifier, *, repeat):
    serial = root / "serial.log"
    key, _, capture, _ = actions(qmp, out, root, verifier, "wayland")

    def send(*codes, hold):
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                 **{"hold-time": hold})

    def wait(marker, count, timeout=100):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            text = serial.read_text(errors="replace")
            if any(bad in text for bad in BAD):
                break
            if text.count(marker) >= count:
                return text
            if text.count("desktop job wayland exit=") >= count:
                break
            time.sleep(.25)
        raise RuntimeError(f"missing {marker} #{count}, see serial.log")

    gui["wait_ready"](serial, "software", 300)
    key("ctrl", "alt", "t")
    capture("terminal")
    measurements = []
    for i in range(1, repeat + 1):
        gui["type_console_text"](f"bg --window {NAME}", send)
        key("ret")
        wait("desktop: native window opened wayland pid=", i)
        first = capture(f"start-{i}")
        # Measure the actual desktop, ignoring the clock, panel and dock.
        ratio = 0
        for n in range(1, 5):
            later = capture(f"frame-{i}-{n}")
            ratio = max(ratio, changed(first, later, (280, 100, 1640, 946)))
            if ratio > .012:
                break
        if ratio <= .012:
            raise RuntimeError(f"stationary surface: changed={ratio:.4f}")
        measurements.append(round(ratio, 5))
        key("alt", "f4")
        log = wait("desktop job wayland exit=0 ", i)
        capture(f"closed-{i}")
        rows = check(log, i)
        for row, measure in zip(rows, measurements):
            row["changed_fraction"] = measure
        (out / "results.json").write_text(json.dumps(rows, indent=2) + "\n")
        print(rows[-1], flush=True)
    print("ORBITA_WAYLAND_WINDOW_PASS", repeat, flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--repeat", choices=range(1, 5), type=int, default=2)
    opts = parser.parse_args()
    run(opts, lambda *args: exercise(*args, repeat=opts.repeat), cpus=1, memory_mib=1536)
