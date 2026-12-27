#!/usr/bin/env python3
"""Run native Debian Weston clients as private desktop jobs.

Use import-linux for the selected client. Include the frame icons and fonts
with --resources when preparing weston-clickdot.
Each launch must open its own display, draw a changing buffer, survive input
and exit. The test QEMU instance has no network interface or host display.
"""
import json
import re
import time
from gui_fixture import actions, arguments, changed, gui, move_pointer, run, touch

NAME = "weston-simple-shm"
CLICK = "weston-clickdot"
SIZES = {NAME: (960, 600), CLICK: (1024, 664)}
POINTS = ((902, 525), (994, 602))
MAPPED = f"linux: Wayland mapped private root sdk=0 network=offline name={NAME} elapsed_ms="
BAD = ("PANIC:", "Exception Type", "unowned frame", "linux: Wayland stopped:",
       "desktop: load elf ", "[app] elf:", "linux: Telegram ", "desktop job wayland exit=139")
FIELDS = ("elapsed_ms", "calls", "timers", "enosys", "clients", "errors", "frames", "releases")
ROW = re.compile(r"^linux: Wayland stop elapsed_ms=(\d+) calls=(\d+) timers=(\d+) enosys=(\d+) "
                 r"clients=(\d+) protocol_errors=(\d+) frames=(\d+) releases=(\d+) notices=\d+ last=none\r?$", re.M)


COST_FIELDS = ("turns", "active_ms", "copy_ms", "commits", "replaced", "reused", "bytes", "copied_bytes", "partial_commits")
COSTS = re.compile(r"^linux: Wayland frame costs stop turns=(\d+) active_ms=(\d+) copy_ms=(\d+) "
                   r"commits=(\d+) replaced=(\d+) reused=(\d+) bytes=(\d+)"
                   r"(?: copied_bytes=(\d+) partial_commits=(\d+))?\r?$", re.M)


def check(log, count, program=NAME):
    """Match actual process IDs, private root, frame delivery and clean shutdown."""
    starts = re.findall(r"^desktop: load wayland pid=(\d+) mapping\+image=\d+ms sdk_pages=0\r?$", log, re.M)
    mounts = re.findall(r"^desktop: native window opened wayland pid=(\d+) ", log, re.M)
    exits = re.findall(r"^desktop job wayland exit=0 slices=\d+ pid=(\d+) ", log, re.M)
    frames = re.findall(r"^linux: Wayland view presented (\d+)x(\d+) elapsed_ms=(\d+)\r?$", log, re.M)
    rows = [dict(zip(FIELDS, map(int, m.groups()))) for m in ROW.finditer(log)]
    costs = [{k: int(v) for k, v in zip(COST_FIELDS, m.groups()) if v is not None}
             for m in COSTS.finditer(log)]
    mapped = MAPPED.replace(NAME, program)
    if (count < 1 or any(bad in log for bad in BAD) or log.count("UEFI entry reached") != 1
            or program not in SIZES or log.count(mapped) != count
            or len(set(starts)) != count or len(starts) != count or "0" in starts
            or ("linux: Wayland frame costs stop" in log and len(costs) != count)
            or log.count("desktop job wayland exit=") != count or starts != mounts or starts != exits
            or len(frames) != count or len(rows) != count
            or log.count("linux: Wayland desktop decorations negotiated") != count):
        raise ValueError(f"window lifecycle mismatch: {starts}, {mounts}, {exits}, {frames}, {rows}")
    for row, pid, (width, height, first) in zip(rows, starts, frames):
        if (row["enosys"] or row["errors"] or row["clients"] < 1 or row["frames"] < 3
                or not row["timers"] or not row["calls"] or not 0 < int(first) <= row["elapsed_ms"]
                or (int(width), int(height)) != SIZES[program]
                or (program == CLICK and row["releases"] < len(POINTS))):
            raise ValueError(f"invalid window counters: {row}, first={first} size={width}x{height}")
        row.update(pid=int(pid), first_ms=int(first), width=int(width), height=int(height))
    for row, cost in zip(rows, costs):
        if (not cost["turns"] or cost["commits"] < row["frames"] or cost["reused"] > row["frames"]
                or cost["replaced"] > cost["commits"] or cost["bytes"] < 4 * row["width"] * row["height"]):
            raise ValueError(f"invalid window frame counters: {cost}")
        if "copied_bytes" in cost:
            if (not 0 < cost["copied_bytes"] <= cost["bytes"]
                    or cost["partial_commits"] >= cost["commits"]
                    or bool(cost["partial_commits"]) != (cost["copied_bytes"] < cost["bytes"])):
                raise ValueError(f"invalid window damage counters: {cost}")
        row["render"] = cost
    return rows


def dot(image, xy):
    """Find the client's turquoise crosshair, excluding the white cursor and trail."""
    w, h, data = image
    x, y = xy
    pixels = []
    for j in range(max(y - 15, 0), min(h, y + 16)):
        for i in range(max(x - 15, 0), min(w, x + 16)):
            k = 3 * (w * j + i)
            r, g, b = data[k:k+3]
            if r < 75 and min(g, b) > 120 and abs(b - g) < 35:
                pixels.append((i, j))
    if not 30 <= len(pixels) <= 180:
        return None
    center = [round(sum(axis) / len(pixels), 2) for axis in zip(*pixels)]
    if any(abs(actual - target) > 2.5 for actual, target in zip(center, xy)):
        return None
    return dict(center=center, pixels=len(pixels))


def clicks(qmp, capture, first, index):
    """Require each click to move the crosshair, not just redraw the mouse."""
    if any(dot(first, point) for point in POINTS):
        raise RuntimeError("crosshair already at destination")
    readings = []
    for n, point in enumerate(POINTS):
        touch(qmp, *point)
        move_pointer(qmp, 300, 800)
        for attempt in range(1, 5):
            frame = capture(f"click-{index}-{n+1}-{attempt}")
            found = dot(frame, point)
            if found and not dot(frame, POINTS[1 - n]):
                readings.append(found)
                break
        else:
            raise RuntimeError(f"no crosshair at {point}")
    return {"clicks": readings}


def exercise(qmp, out, root, verifier, *, repeat, program=NAME):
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
        gui["type_console_text"](f"bg --window {program}", send)
        key("ret")
        wait("desktop: native window opened wayland pid=", i)
        first = capture(f"start-{i}")
        if program == CLICK:
            measurements.append(clicks(qmp, capture, first, i))
            key("esc")
        else:
            # Measure the actual desktop, ignoring the clock, panel and dock.
            ratio = 0
            for n in range(1, 5):
                later = capture(f"frame-{i}-{n}")
                ratio = max(ratio, changed(first, later, (280, 100, 1640, 946)))
                if ratio > .012:
                    break
            if ratio <= .012:
                raise RuntimeError(f"stationary surface: changed={ratio:.4f}")
            measurements.append({"changed_fraction": round(ratio, 5)})
            key("alt", "f4")
        log = wait("desktop job wayland exit=0 ", i)
        capture(f"closed-{i}")
        rows = check(log, i, program)
        for row, measure in zip(rows, measurements):
            row.update(measure, program=program)
        (out / "results.json").write_text(json.dumps(rows, indent=2) + "\n")
        print(rows[-1], flush=True)
    print("ORBITA_WAYLAND_WINDOW_PASS", repeat, flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--repeat", choices=range(1, 5), type=int, default=2)
    parser.add_argument("--program", choices=SIZES, default=NAME)
    opts = parser.parse_args()
    run(opts, lambda *args: exercise(*args, repeat=opts.repeat, program=opts.program),
        cpus=1, memory_mib=1536)
