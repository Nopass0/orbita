#!/usr/bin/env python3
"""Exercise concurrent user execution, six SDK windows, or a persistent override."""
import argparse
from contextlib import contextmanager, ExitStack
from dataclasses import dataclass
import json
import os
import socket
from pathlib import Path
import re
import runpy
import subprocess
import threading
import time

helpers = runpy.run_path(str(Path(__file__).with_name("qemu-native-app.py")))
Qmp, wait_for = helpers["Qmp"], helpers["wait_for"]
read_serial, read_ppm = helpers["read_serial"], helpers["read_ppm"]
APPS = {"calculator", "monitor", "about", "files", "images", "settings"}
WORKSPACES = {
    "terminal": (760, 460), "explorer": (860, 540), "editor": (760, 520),
    "calculator": (360, 420), "images": (640, 444), "preferences": (900, 600),
}


@dataclass(frozen=True)
class Viewport:
    """Separate logical placement and tablet input from physical GOP samples."""
    width: int = 1920
    height: int = 1080
    scale: float = 1.

    @classmethod
    def from_log(cls, log, expected, backend="gop"):
        if backend == "virgl-submit":
            modes = re.findall(r"Orbita OS: gui renderer = virgl GPU (\d+)x(\d+)", log)
            assert modes, "missing hardware renderer dimensions"
            w, h = map(int, modes[-1])
        else:
            match = re.search(r"Orbita OS: framebuffer (\d+)x(\d+) stride=", log)
            assert match, "missing firmware framebuffer dimensions"
            w, h = map(int, match.groups())
        mode = f"{w}x{h}"
        assert mode == expected, f"{backend} selected {mode}, requested {expected}"
        # Keep these two verified layouts explicit. A new scale needs its
        # own image samples and cascade test before measuring performance.
        scale = {"1920x1080": 1., "3440x1440": 1.5}[mode]
        return cls(w, h, scale)

    def physical(self, logical):
        return int(logical * self.scale + .5)

    def pointer(self, x, y):
        return [{"type": "abs", "data": {"axis": axis, "value": round(v * 32767 * self.scale / size)}}
                for axis, v, size in [("x", x, self.width), ("y", y, self.height)]]

    def cascade(self, index, photo):
        """Translate the initial native window layout to a draggable title point."""
        w, h = (640, 444) if photo else (360, 420)
        x = (self.width / self.scale - w) / 2 - 60 + index * 32
        y = (self.height / self.scale - h) / 2 - 40 + index * 28
        return x + (200 if photo else 100), y + 22

    def workspace(self, index, name):
        """Locate each new window with the same cascade wrap as Desktop.attach."""
        width, height = self.width / self.scale, self.height / self.scale
        w, h = WORKSPACES[name]
        x = max(20, (width - w) / 2 - 60)
        y = max(56, (height - h) / 2 - 40)
        available = max(0, int(min((width - x - w - 16) / 32, (height - y - h - 16) / 28)))
        n = index % (available + 1)
        # Keep Terminal's right title edge accessible between launches and
        # leave the image completely clear of the foreground window's shadow.
        target = {
            "terminal": (1100, height - 474),
            "explorer": (550, height - 560),
            "editor": (520, height - 540),
            "calculator": (860, height - 440),
            "images": (1264, 56),
            "preferences": (272, 68),
        }[name]
        anchor = 200 if name == "images" else 96
        return (x + n * 32 + anchor, y + n * 28 + 22), target, anchor

    def patch(self, rgb, where):
        x, y = where
        left, right = self.physical(x + 35), self.physical(x + 325)
        top, bottom = self.physical(y + 60), self.physical(y + 390)
        assert 0 <= left < right <= self.width and 0 <= top < bottom <= self.height
        return b"".join(rgb[(row * self.width + left) * 3:(row * self.width + right) * 3]
                        for row in range(top, bottom))


def intervals(log, backend="gop"):
    """Ignore a line that is still being written by the guest."""
    return re.findall(rf"gui timings backend={re.escape(backend)} frame_samples=\d+ frame_p95_ms=[\d.]+ "
                      r"input_samples=\d+ input_p95_ms=\d+\.\d+\r?(?=\n)", log)


def reports(log, *, details=False, backend="gop"):
    """Pair one complete display budget with its own timing samples."""
    result = []
    for chunk in log.split("gui budget ")[1:]:
        lines = intervals(chunk, backend)
        if not lines:
            continue
        head = chunk.splitlines()[0]
        data = dict(re.findall(r"(\w+)=([\d.]+)", head + " " + lines[0]))
        required = {"presented", "per_s", "over_60hz", "max_ms", "frame_samples",
                    "frame_p95_ms", "input_samples", "input_p95_ms"}
        if data.keys() >= required:
            entry = {k: float(v) if "." in v else int(v) for k, v in data.items()}
            if details and backend == "virgl-submit":
                queue = re.search(r"virgl queue ([^\n]+)\n", chunk)
                if not queue:
                    continue
                counters = {k: float(v) if "." in v else int(v)
                            for k, v in re.findall(r"(\w+)=([\d.]+)", queue[1])}
                if not {"guest_encode_ms", "guest_submit_ms", "guest_finish_ms", "frame_drains"} <= counters.keys():
                    continue
                entry["queue"] = counters
            elif details:
                raster = re.search(r"gui raster ([^\n]+)\n", chunk)
                phases = re.findall(r"gui phases (p95|slowest) ([^\n]+)\n", chunk)
                if not raster or {kind for kind, _ in phases} != {"p95", "slowest"}:
                    continue
                entry["raster"] = {k: int(v) for k, v in re.findall(r"(\w+)=(\d+)", raster[1])}
                for kind, timing in phases:
                    entry[kind] = {k: float(v) for k, v in re.findall(r"(\w+)=([\d.]+)", timing)}
            result.append(entry)
    return result


def dispatch_durations(times):
    """Host-side time between movement commands, including QMP and our own delays."""
    ordered = sorted((b - a) * 1000 for a, b in zip(times, times[1:]))
    if not ordered:
        return {}
    values = {f"dispatch_p{p}_ms": round(ordered[(p * len(ordered) - 1) // 100], 3)
              for p in (50, 95)}
    values["dispatch_max_ms"] = round(ordered[-1], 3)
    return values


def virgl_first_wall(log):
    """Wait for an acknowledged change and the matching GPU queue sample."""
    _, marker, tail = log.partition("Orbita OS: appearance theme=light")
    if marker:
        for line in tail.splitlines(keepends=True):
            if line.endswith("\n") and "virgl queue " in line and re.search(r"wall_(uploads|reuses)=[1-9]", line):
                return line.strip()


def runner_delays(wakeups, start, end):
    """Measure late wake-ups of the test process independently of QMP traffic."""
    delays = sorted(max(0., (b - a - .05) * 1000) for a, b in zip(wakeups, wakeups[1:])
                    if a < end and b > start)
    if not delays:
        return {}
    return {"samples": len(delays), "p95_ms": round(delays[(95 * len(delays) - 1) // 100], 3),
            "max_ms": round(delays[-1], 3)}


@contextmanager
def runner_clock(enabled):
    """A 20 Hz heartbeat reads only our clock. It never filters guest samples."""
    if not enabled:
        yield []
        return
    wakeups = [time.monotonic()]
    done = threading.Event()

    def tick():
        while not done.wait(.05):
            wakeups.append(time.monotonic())

    worker = threading.Thread(target=tick, daemon=True)
    worker.start()
    try:
        yield wakeups
    except Exception:
        # A QMP timeout before the first sampled interval would otherwise
        # lose our only independent observation of host scheduling delays.
        end = time.monotonic()
        print("runner wake-up delays on failure", runner_delays([*wakeups, end], 0., end), flush=True)
        raise
    finally:
        done.set()
        worker.join()


def prime_motion(previous, step, row_count, clock=time.monotonic):
    """Stay in motion while the previous report finishes on the serial worker."""
    start = next_poll = clock()
    n = 0
    while clock() - start < 30:
        step(n)
        n += 1
        now = clock()
        if now < next_poll:
            continue
        next_poll = now + .025
        seen = row_count()
        if seen > previous:
            return seen, n
    raise TimeoutError("no display interval while starting motion")


def visible_wallpaper(rgb, screen=Viewport()):
    """Sample the clear strip between desktop icons and the Settings shadow."""
    points = ((screen.physical(y) * screen.width + screen.physical(x)) * 3
              for y in range(150, 941, 40) for x in range(175, 236, 20))
    return [rgb[p:p + 3] for p in points]


def wallpaper_route(requested, trips):
    """Each round-trip returns to the requested wallpaper before the drag test."""
    other = "orbit" if requested == "lagoon" else "lagoon"
    return [requested] + [other, requested] * trips


def check_wallpaper_switch(history, value, previous, visible):
    """Visible samples must change on a switch and match every return exactly."""
    assert len(previous) == len(visible) > 0
    changed = sum(a != b for a, b in zip(previous, visible))
    assert changed > len(visible) // 2, f"no visible change for {value}"
    assert history.setdefault(value, visible) == visible, f"stale pixels on return to {value}"


def photo_samples(rgb, source, position, title_height=46, screen=Viewport()):
    """Compare rendered pixels in physical coordinates with the original 1280×720 image."""
    def axis(pixel, size, source_size):
        # Source positions are pixel-centred. Quantise the mixing weight
        # independently on both axes just like the software sampler.
        scaled = ((2 * pixel + 1) * source_size - size) * 128 // size
        index, weight = divmod(max(0, min(scaled, (source_size - 1) * 256)), 256)
        return index, min(index + 1, source_size - 1), weight

    def mix(a, b, weight):
        return (a * (256 - weight) + b * weight + 128) // 256

    left, top = map(screen.physical, position)
    top += screen.physical(title_height)
    width, height = screen.physical(640), screen.physical(360)
    checked = 0
    # Avoid rounded corners, include the first/last image rows and both sides.
    for x in [0, 1, *map(screen.physical, (36, 97, 173, 290, 439, 578, 607)), width-2, width-1]:
        for y in [0, 1, *map(screen.physical, (18, 53, 111, 171, 257, 307, 341)), height-2, height-1]:
            if min(x, width-1-x) < screen.physical(32) and min(y, height-1-y) < screen.physical(32):
                continue
            a, b, wx = axis(x, width, 1280)
            c, d, wy = axis(y, height, 720)
            pixels = (source[a, c], source[b, c], source[a, d], source[b, d])
            expected = bytes(mix(mix(a, b, wx), mix(c, d, wx), wy)
                             for a, b, c, d in zip(*pixels))
            start = 3 * ((top + y) * screen.width + left + x)
            actual = rgb[start:start + 3]
            assert actual == expected, (x, y, actual, expected)
            checked += 1
    return checked


def check_theme_panels(views):
    """Reject a stale panel or a theme change that only redrew a button."""
    dark, light = views["dark"], views["light"]
    assert len(dark) == len(light) > 0
    assert sum(light) - sum(dark) > 48 * len(light), "Settings did not change theme"


def check_deadlines(samples, changes=()):
    """60 Hz requires both timely frames and enough actual presentations during drag."""
    assert {"drag", "theme"} <= {row["scenario"] for row in samples}, samples
    for row in samples:
        assert row["input_samples"] and row["presented"], row
        assert row["over_60hz"] == 0, row
        if "inputs_over_one" in row:
            assert row["input_batches"] >= row["input_samples"] and row["inputs_over_one"] == 0, row
        if row["scenario"] in ("drag", "pointer"):
            assert row["per_s"] >= 60, row
            assert not row.get("boundary_late"), row
            if "gaps_over_60hz" in row:
                assert row["gap_samples"] and row["gaps_over_60hz"] == 0, row

    for event in changes:
        if event["kind"] == "theme":
            assert event["total_ms"] <= 1000 / 60, event


def displayed_changes(log):
    """Only the GOP completion marker closes a selection, never its saved preference."""
    pattern = (r"gui change kind=(theme|wallpaper) value=([a-z-]+) changed=(true|false) "
               r"prepare_ms=([\d.]+) display_ms=([\d.]+) total_ms=([\d.]+)\r?\n")
    return [
        {"kind": kind, "value": value, "changed": changed == "true", "prepare_ms": float(prepare),
         "display_ms": float(display), "total_ms": float(total)}
        for kind, value, changed, prepare, display, total in re.findall(pattern, log)
    ]


def appearance_changes(log):
    """Only complete, serialised snapshots count as published appearance events."""
    return [(theme, int(revision)) for theme, revision in re.findall(
        r"Orbita OS: appearance theme=(light|dark) lang=\w+ revision=(\d+)\r?\n", log)]


def check_appearance(changes, requested):
    """Every accepted switch must retain its own revision, including u32 wrap."""
    assert [mode for mode, _ in changes] == requested, (changes, requested)
    for (_, previous), (_, current) in zip(changes, changes[1:]):
        assert current == (previous + 1) % (1 << 32), (previous, current)


def drag_offset(i, diagonal=False):
    """Horizontal motion plus two vertical direction reversals per 120 moves."""
    dx = (60 - abs(i % 120 - 60)) * 2
    dy = (30 - abs(i % 60 - 30)) * 2 if diagonal else 0
    return dx, dy


def mixed_changes(log, count):
    """Require all four hotkeys per interval to have reached the GOP in order."""
    expected = ["light", "dark", "light", "dark"] * count
    check_appearance(appearance_changes(log), expected)
    events = displayed_changes(log)
    assert [(e["kind"], e["value"], e["changed"]) for e in events] == [
        ("theme", mode, True) for mode in expected], events
    return [dict(event, phase="drag") for event in events]


def check_markers(log, requested):
    """Smoke labels and preferences share the ordered diagnostics queue."""
    counts = [int(n) for n in re.findall(
        r"desktop: label updated updates [^\r\n]+? (\d+)\r?\n", log)]
    assert len(counts) >= 2 and counts == list(range(len(counts))), counts
    events = re.findall(
        r"(desktop: preference theme |Orbita OS: appearance theme=)(light|dark)"
        r"(?: lang=\w+ revision=\d+)?\r?\n", log)
    expected = [(prefix, mode) for mode in requested
                for prefix in ("desktop: preference theme ", "Orbita OS: appearance theme=")]
    # Boot may publish a restored setting. Our sample starts with the first
    # explicit application preference and includes every later snapshot.
    first = next((i for i, (name, _) in enumerate(events) if name.startswith("desktop:")), len(events))
    assert events[first:] == expected, (events[first:], expected)
    return len(counts)


def workspace_identity(log, name):
    """Require a real process and a successfully attached window."""
    if name in ("images", "calculator"):
        pattern = rf"desktop: native window opened {name} pid=(\d+) "
    else:
        pattern = rf"desktop: workspace {name} pid=(\d+) window=Some\((\d+)\)"
    match = re.search(pattern, log)
    return tuple(map(int, match.groups())) if match else None


def check_workspaces(log, identities):
    """Every distinct worker must survive the full timed interval."""
    assert identities.keys() == WORKSPACES.keys(), identities
    pids = [identity[0] for identity in identities.values()]
    windows = [identity[1] for identity in identities.values() if len(identity) > 1]
    assert min(pids) > 0 and len(set(pids)) == len(pids), identities
    assert len(set(windows)) == len(windows), identities
    assert not re.search(r"desktop: native window opened (?:monitor|about|settings|files) ", log), (
        "SDK demo was mounted during workspace measurement")
    for name, identity in identities.items():
        assert workspace_identity(log, name) == identity, (name, identity)
        assert f"desktop job {name} exit=" not in log, f"{name} exited during measurement"
    assert "native slot busy" not in log and "panic" not in log.lower()


def check_overlap(log):
    """Require intersecting user intervals and real timer stops on both workers."""
    match = re.search(
        r"desktop: ring3 overlap pid=(\d+) apic=(\d+) pid=(\d+) apic=(\d+) tsc=(\d+)", log)
    assert match, "no concurrent user intervals observed"
    a, cpu_a, b, cpu_b, ticks = map(int, match.groups())
    assert a != b and cpu_a != cpu_b and ticks >= 10000, match.group()
    tasks = {int(pid): int(count) for pid, count in re.findall(
        r"desktop job cpu-probe exit=0 slices=\d+ pid=(\d+) ap_ticks=(\d+)", log)}
    assert tasks.get(a, 0) and tasks.get(b, 0), tasks
    return match.group()


@contextmanager
def guest_qmp(argv, loopback=False):
    """Let QEMU dial a loopback-only listener to avoid slow Windows stdio polling."""
    with ExitStack() as stack:
        endpoint = "stdio"
        if loopback:
            listener = stack.enter_context(socket.socket(socket.AF_INET, socket.SOCK_STREAM))
            listener.bind(("127.0.0.1", 0))
            listener.listen(1)
            listener.settimeout(.2)
            endpoint = f"tcp:127.0.0.1:{listener.getsockname()[1]},server=off"
        pipe = subprocess.DEVNULL if loopback else subprocess.PIPE
        priority = getattr(subprocess, "BELOW_NORMAL_PRIORITY_CLASS", 0)
        with subprocess.Popen([*argv, "-qmp", endpoint], stdin=pipe, stdout=pipe,
                              creationflags=priority) as proc:
            try:
                if loopback:
                    deadline = time.monotonic() + 30
                    while True:
                        try:
                            channel, _ = listener.accept()
                            break
                        except socket.timeout:
                            if proc.poll() is not None or time.monotonic() >= deadline:
                                raise RuntimeError("QEMU did not connect to the local QMP socket")
                    listener.close()
                    stack.enter_context(channel)
                    channel.settimeout(45)
                    channel.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                    reader = stack.enter_context(channel.makefile("rb"))
                    writer = stack.enter_context(channel.makefile("wb"))
                else:
                    reader, writer = proc.stdout, proc.stdin
                yield Qmp(reader, writer)
            finally:
                if proc.poll() is None:
                    proc.terminate()


def exercise(qmp, serial, out, boot=None, smp=False, measure=False, load=False,
             wallpaper=None, count=1, strict=False, pointer=False, delay_ms=3, transport="stdio", photo_fit=False,
             wallpaper_roundtrips=0, resolution="1920x1080", workspaces=False, wakeups=(), virgl=False,
             diagonal=False, mixed=False):
    def wait(marker, offset=0):
        return wait_for(serial, 45, lambda log: marker in log[offset:], marker)

    def move(x, y, delay=.22):
        qmp.call("input-send-event", events=screen.pointer(x, y))
        if delay:
            time.sleep(delay)

    def button(down, delay=.22):
        qmp.call("input-send-event", events=[
            {"type": "btn", "data": {"button": "left", "down": down}}])
        if delay:
            time.sleep(delay)

    def click(x, y):
        move(x, y)
        button(True)
        button(False)

    def keys(*codes, delay=.11):
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        if delay:
            time.sleep(delay)

    def command(text, timed=False):
        for c in text:
            keys({" ": "spc", "/": "slash", ".": "dot", "-": "minus",
                  ";": "semicolon"}.get(c, c))
        start = time.monotonic()
        keys("ret", delay=0 if timed else .11)
        if not timed:
            time.sleep(.3)
        return start

    def capture(name):
        time.sleep(.45)
        path = (out / (name + ".ppm")).resolve()
        qmp.call("screendump", filename=str(path))
        width, height, rgb = read_ppm(path)
        assert (width, height) == (screen.width, screen.height), (name, width, height)
        return rgb

    backend = "virgl-submit" if virgl else "gop"
    log = wait(f"gui timings backend={backend}")
    screen = Viewport.from_log(log, resolution, backend)
    patch = screen.patch
    print(f"confirmed {backend} {resolution} at {screen.scale:g}×", flush=True)
    if smp:
        keys("ctrl", "alt", "t")
        time.sleep(.8)
        command("bg cpu-probe 1; bg cpu-probe 2")
        log = wait_for(serial, 45, lambda s: s.count("desktop job cpu-probe exit=") >= 2,
                       "completion of both CPU workloads")
        print(check_overlap(log))
        command("bg cpu-probe fault")
        log = wait("desktop job cpu-probe exit=139")
        command("bg cpu-probe 1")
        log = wait("desktop job cpu-probe exit=0", len(log))
        assert log.count("UEFI entry reached") == 1 and "panic" not in log.lower()
        print("concurrent ring3, preemption and fault recovery passed")
        return
    if boot is not None:
        # Use a normal kernel, a fresh writable disk and the real launcher.
        assert f"boots={boot} " in log
        assert "desktop: native window opened" not in log
        if boot == 1:
            wait("vfs sync wrote")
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

    # The very first timing line precedes the initial disk writeback.
    # Keep pointer edges separate from provisioning a fresh guest.
    wait("vfs sync wrote")
    time.sleep(.6)
    positions = {}
    identities = {}

    def focus_terminal():
        x, y = positions["terminal"]
        click(x + 560, y + 22)

    def place(initial, target, anchor):
        move(*initial)
        button(True)
        move(target[0] + anchor, target[1] + 22)
        button(False)

    if workspaces:
        assert "desktop: native window opened " not in log, "use a normal kernel without autorun windows"
        assert "pointer = virtio-tablet" in log, "absolute tablet required for workspace controls"
        for i, name in enumerate(WORKSPACES):
            offset = len(read_serial(serial))
            if name == "terminal":
                keys("ctrl", "alt", "t")
                wait("desktop: builtin terminal opened window=", offset)
                command("bg terminal")
            else:
                focus_terminal()
                command("bg " + name + (" appearance" if name == "preferences" else ""))
            log = wait_for(serial, 45, lambda s: workspace_identity(s[offset:], name),
                           f"process and visible {name} window")
            identities[name] = workspace_identity(log[offset:], name)
            if name == "images":
                wait("desktop: media image 1280x720", offset)
            time.sleep(.7)
            if name == "terminal":
                # The package was opened above the launch console. Close
                # only that first window and retain the package's own PID.
                keys("alt", "tab")
                time.sleep(.4)
                keys("alt", "f4")
                wait("desktop: builtin terminal closed window=", offset)
            initial, target, anchor = screen.workspace(i + int(name == "terminal"), name)
            positions[name] = target
            place(initial, target, anchor)
            print("mounted", name, identities[name], flush=True)
        check_workspaces(log, identities)
    else:
        order = re.findall(r"desktop: native window opened (\w+) pid=", log)
        assert len(order) == 6 and set(order) == APPS, order
        assert "native slot busy" not in log and "desktop job " not in log
        if not measure:
            assert re.search(r"gui parallel raster complete \([2-8] APs, \d+ bands\)", log)
        assert log.count("desktop: label updated updates ") >= 2
        assert "desktop: media image 1280x720" in log
        # Move the top window first so every title bar is reachable. Stage
        # About at the left edge to keep the centre of the cascade accessible.
        for i in reversed(range(6)):
            lower = min(533, int(screen.height / screen.scale) - 436)
            target = {"images": (1200, 68), "calculator": (1200, lower),
                      "settings": (360, 68), "files": (360, lower),
                      "monitor": (780, lower), "about": (0, 68)}[order[i]]
            positions[order[i]] = target
            photo = order[i] == "images"
            place(screen.cascade(i, photo), target, 200 if photo else 100)
        positions["about"] = (780, 68)
        place((100, 90), positions["about"], 100)
    if photo_fit:
        # The shadow of the last raised window reaches the two leftmost
        # columns of the photograph. Raise the viewer before comparing
        # its pixels, including the edge columns, with the source image.
        click(positions["images"][0] + 170, positions["images"][1] + 22)
        move(880, 90)
    print("windows", positions, flush=True)
    arranged = None if virgl else capture("arranged")
    original_background = None if virgl else visible_wallpaper(arranged, screen)
    checked = 0
    if photo_fit:
        from PIL import Image
        path = Path(__file__).resolve().parents[1] / "assets" / "wallpapers" / "alpine.png"
        with Image.open(path) as original:
            assert original.size == (1280, 720) and original.mode == "RGB"
            checked = photo_samples(arranged, original.load(), positions["images"], screen=screen)
            print(f"verified {checked} Alpine samples including edges", flush=True)
    del arranged
    if measure:
        changes = []
        timed = not virgl and "gap_samples=" in log
        if strict:
            assert timed, "strict measurement requires presentation gap telemetry"

        def confirm(start, offset, kind, value):
            # A receipt for the command or a disk write alone cannot prove
            # that the matching wallpaper reached the framebuffer.
            while time.monotonic() - start < 12:
                complete = displayed_changes(read_serial(serial)[offset:])
                if complete:
                    event, = complete
                    assert (event["kind"], event["value"], event["changed"]) == (kind, value, True), event
                    event["host_confirmation_ms"] = round((time.monotonic() - start) * 1000, 3)
                    changes.append(event)
                    return
                time.sleep(.005)
            raise AssertionError(f"no matching presentation of {kind}={value}")

        if virgl:
            # EGL headless has no QMP screenshot surface. Prove movement
            # with a real control outside the window's original right edge.
            x, y = positions["preferences"]
            place((x + 96, y + 22), (x + 120, y), 96)
            for mode, control in [("light", 800), ("dark", 685)]:
                offset = len(read_serial(serial))
                click(x + 120 + control, y + 46 + 478)
                wait(f"Orbita OS: appearance theme={mode}", offset)
                if mode == "light":
                    # The first procedural texture upload blocks the guest.
                    # Observe the actual completion before clicking again,
                    # and report the full cold frame outside warm samples.
                    cold = wait_for(serial, 15, lambda s: virgl_first_wall(s[offset:]),
                                    "VirGL cold wallpaper upload or reuse")
                    print("VirGL first light frame interval", virgl_first_wall(cold[offset:]),
                          flush=True)
            place((x + 216, y + 22), (x, y), 96)
            print("confirmed motion with relocated Settings controls", flush=True)

        if load or wallpaper:
            if workspaces:
                focus_terminal()
            else:
                builtin = len(read_serial(serial))
                keys("ctrl", "alt", "t")
                wait("desktop: builtin terminal opened window=", builtin)
            time.sleep(.9)
            if wallpaper:
                history = {}
                previous = original_background
                if wallpaper_roundtrips:
                    assert timed, "wallpaper round-trips require presentation telemetry"
                for i, value in enumerate(wallpaper_route(wallpaper, wallpaper_roundtrips)):
                    offset = len(read_serial(serial))
                    sent = command(f"wallpaper {value}", timed=timed)
                    if timed:
                        confirm(sent, offset, "wallpaper", value)
                    # Require the disk-backed desktop to commit each choice
                    # before starting either the readers or the sampled input.
                    wait(f"wallpaper saved={value}", offset)
                    if wallpaper_roundtrips:
                        visible = visible_wallpaper(capture(f"wallpaper-{i}-{value}"), screen)
                        check_wallpaper_switch(history, value, previous, visible)
                        previous = visible
                        print(f"wallpaper {value} displayed in {changes[-1]['total_ms']} ms", flush=True)
            if load:
                command("bg cpu-probe io; bg cpu-probe io")
                log = wait_for(serial, 15, lambda s: s.count("desktop: load cpu-probe pid=") >= 2,
                               "two concurrent file readers")
            if workspaces:
                if photo_fit:
                    click(positions["images"][0] + 170, positions["images"][1] + 22)
                click(positions["preferences"][0] + 96, positions["preferences"][1] + 22)
            else:
                keys("ctrl", "w")
                wait("desktop: builtin terminal closed window=", builtin)
            time.sleep(.7)
            assert "desktop job cpu-probe exit=" not in log
        # Start on a fresh reporting interval so launcher, boot and arranging
        # windows are excluded. Keep input flowing across interval boundaries.
        samples = []

        def complete_rows(log):
            return reports(log, details=True, backend=backend)

        def sample(label, step):
            previous = len(complete_rows(read_serial(serial)))
            n = 0
            if label == "theme":
                # Keep the first theme request in the recorded series.
                log = wait_for(serial, 30, lambda s: len(complete_rows(s)) > previous,
                               "start of a fresh timing interval")
                number = len(complete_rows(log))
            else:
                # Serial output can be delayed. Waiting without moving at
                # this boundary would count the tester's idle time as a gap.
                number, n = prime_motion(previous, step,
                                         lambda: len(complete_rows(read_serial(serial))))
            start = next_poll = interval_start = time.monotonic()
            dispatches = []
            steps = completed = toggles = 0
            while time.monotonic() - start < 30 + 5 * count:
                dispatches.append(time.monotonic())
                step(n)
                n += 1
                steps += 1
                # Keep the button down. Sending a key is asynchronous and
                # must never pause motion to wait for the new scene.
                if (mixed and label == "drag" and toggles < 4
                        and time.monotonic() - interval_start >= .35 + .7 * toggles):
                    keys("ctrl", "alt", "m", delay=0)
                    toggles += 1
                # Reading and reparsing a long UTF-8 serial log after every
                # mouse event can become the bottleneck on a busy host.
                now = time.monotonic()
                if now < next_poll:
                    continue
                next_poll = now + .025
                log = read_serial(serial)
                rows = complete_rows(log)
                if len(rows) > number:
                    assert len(rows) == number + 1, "missed an entire timing interval"
                    row = rows[number]
                    assert row["input_samples"] and "panic" not in log.lower(), row
                    result = dict(row, scenario=label, steps=steps, interval=completed + 1)
                    if mixed and label == "drag":
                        assert toggles == 4, f"timing interval ended after {toggles} theme hotkeys"
                        result["theme_hotkeys"] = toggles
                        toggles = 0
                    result["runner_wakeup_delay"] = runner_delays(wakeups, interval_start, now)
                    interval_start = now
                    if label != "theme":
                        durations = dispatch_durations(dispatches)
                        result.update(durations)
                        print(label, durations, flush=True)
                    if label == "pointer" and not virgl:
                        assert row["raster"].get("cursor_only", 0) > 0, row
                    if "gap_p95_ms" in result:
                        print(f"{label} gap p95={result['gap_p95_ms']} max={result['max_gap_ms']} "
                              f"over={result['gaps_over_60hz']}", flush=True)
                    dispatches.clear()
                    samples.append(result)
                    print(f"{label} steps={steps} {intervals(log, backend)[-1].strip()}", flush=True)
                    print(f"{label} gui budget presented={row['presented']} per_s={row['per_s']} "
                          f"over_60hz={row['over_60hz']} max_ms={row['max_ms']}", flush=True)
                    if "inputs_over_one" in row:
                        print(f"{label} over_two={row['frames_over_two']} over_three={row['frames_over_three']} "
                              f"input_late={row['inputs_over_one']}/{row['input_batches']} "
                              f"max_input_ms={row['max_input_ms']} coalesced={row['coalesced']}", flush=True)
                    steps = 0
                    number += 1
                    completed += 1
                    if completed == count:
                        return
            raise AssertionError(f"only {completed} complete timing intervals during {label}")

        sx, sy = positions["preferences" if workspaces else "settings"]
        stationary = None if virgl else capture("stationary")
        if wallpaper:
            visible = visible_wallpaper(stationary, screen)
            changed = sum(a != b for a, b in zip(original_background, visible))
            assert changed > len(visible) // 2, "saved wallpaper was not presented on screen"
        before_drag = None if virgl else patch(stationary, (sx, sy))
        del stationary
        move(sx + 96, sy + 21)
        button(True)
        move(sx + 216, sy + 21)
        if not virgl:
            shifted = capture("shifted")
            assert patch(shifted, (sx, sy)) != before_drag, "window stayed in place"
        move(sx + 96, sy + 21)
        mixed_start = len(read_serial(serial))

        def drag(i):
            dx, dy = drag_offset(i, diagonal)
            move(sx + 96 + dx, sy + 21 + dy, delay_ms / 1000)

        sample("drag", drag)
        if mixed:
            log = wait_for(serial, 8, lambda s: len(displayed_changes(s[mixed_start:])) >= count * 4,
                           "theme presentation during drag")
            events = mixed_changes(log[mixed_start:], count)
            changes.extend(events)
            print("switches during drag", [e["total_ms"] for e in events], flush=True)
        if (mixed or diagonal) and not virgl:
            # The chord must not cancel pointer capture. Require motion in
            # both directions after the sample, before releasing the button.
            move(sx + 96, sy + 21)
            home = patch(capture("drag-home"), (sx, sy))
            move(sx + 216, sy + 21 + (60 if diagonal else 0))
            assert patch(capture("drag-far"), (sx, sy)) != home, "lost title capture after motion"
        move(sx + 96, sy + 21)
        button(False)

        theme_start = len(read_serial(serial))
        requested = []

        def toggle(i):
            offset = len(read_serial(serial))
            mode = "dark" if i % 2 else "light"
            if workspaces:
                # Click the real Appearance segmented control. The worker
                # authorizes this change before the theme reaches the GOP.
                move(sx + (685 if i % 2 else 800), sy + 46 + 478, .12 if virgl else .045)
                button(True, .12 if virgl else .055)
                start = time.monotonic()
                button(False, 0)
            else:
                start = time.monotonic()
                keys("d" if i % 2 else "l", delay=0 if timed else .11)
            if timed:
                confirm(start, offset, "theme", mode)
            wait(("Orbita OS: appearance theme=" if workspaces else "desktop: preference theme ") + mode, offset)
            requested.append(mode)
            time.sleep(max(0., start + .30 - time.monotonic()) if timed else .18)

        sample("theme", toggle)
        log = wait_for(serial, 8, lambda s: len(appearance_changes(s[theme_start:])) >= len(requested),
                       "ordered snapshots of all requested themes")
        check_appearance(appearance_changes(log[theme_start:]), requested)
        if pointer:
            # This path never presses the mouse. It crosses the windows,
            # the empty wallpaper, and multiple software raster bands.
            sample("pointer", lambda i: move(150 + (180 - abs(i % 360 - 180)) * 9,
                                             125 + (90 - abs(i % 180 - 90)) * 8, delay_ms / 1000))
        if load:
            log = read_serial(serial)
            assert "desktop job cpu-probe exit=" not in log, "I/O workload ended too early"
            assert "desktop: parallel file operations" in log, "no overlap of worker I/O"
            print("two file readers active across both samples" if not pointer
                  else "two file readers active across all samples")
        visual_change = None
        if photo_fit:
            # Keep screenshots and the extra toggle out of every timing
            # interval. Verify a real panel change in both directions of
            # the colour scale while keeping the photograph unchanged.
            move(sx + 96, sy + 21)
            panels = {}
            for i in range(2):
                if i:
                    toggle(len(requested))
                    if timed:
                        visual_change = changes.pop()
                mode = requested[-1]
                snapshot = capture(f"theme-{mode}")
                panels[mode] = patch(snapshot, (sx, sy))
                with Image.open(path) as original:
                    assert photo_samples(snapshot, original.load(), positions["images"], screen=screen) == checked
                del snapshot
            check_theme_panels(panels)
            print("verified both Settings themes and photo edges", flush=True)
        log = read_serial(serial)
        assert log.count("UEFI entry reached") == 1
        if workspaces:
            check_workspaces(log, identities)
            check_appearance(appearance_changes(log[theme_start:]), requested)
            updates = None
            print(f"verified {len(identities)} active processes and {len(requested)} preference changes")
        else:
            updates = check_markers(log, requested)
            print(f"delivered {updates} monitor counters and {len(requested)} preference pairs")
        (out / "metrics.json").write_text(json.dumps({
            "resolution": resolution, "scale": screen.scale, "backend": backend,
            "wallpaper": wallpaper, "load": load, "delay_ms": delay_ms,
            "diagonal": diagonal, "switch_during_drag": mixed,
            "wallpaper_roundtrips": wallpaper_roundtrips,
            "qmp": transport, "samples": samples, "changes": changes,
            "monitor_updates": updates, "photo_samples": checked,
            "workspaces": identities, "runner_wakeup_delay": runner_delays(wakeups, 0., time.monotonic()),
            "visual_change": visual_change,
        }, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        for kind in ("theme", "wallpaper"):
            delays = sorted(e["total_ms"] for e in changes if e["kind"] == kind)
            if delays:
                print(f"{kind} request to GOP n={len(delays)} p95={delays[(95 * len(delays) - 1) // 100]} "
                      f"max={delays[-1]} ms", flush=True)
        if strict:
            check_deadlines(samples, changes)
        print("VirGL guest submission measurement passed" if virgl else "desktop measurement passed")
        return
    x, y = positions["calculator"]
    click(x + 96, y + 21)
    offset = len(read_serial(serial))
    keys("6")
    keys("shift", "8")
    keys("7")
    keys("ret")
    wait("desktop: label updated result 42", offset)
    move(1710, 910)
    dark = capture("desktop-dark")
    sx, sy = positions["settings"]
    click(sx + 90, sy + 23)
    keys("l")
    wait("desktop: preference theme light")
    move(1710, 910)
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
    wait("desktop: builtin terminal opened window=", offset)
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
    # The short name launches the full Preferences workspace. This part
    # of the SDK smoke deliberately exercises the compact test fixture.
    command("bg /apps/settings.orbpkg")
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
    click(x + 224, y + 380)
    log = wait("desktop: clipboard bytes=1", offset)
    assert log.count("UEFI entry reached") == 1
    assert "exit=139" not in log and "panic" not in log.lower()
    capture("after")
    # Reach the full SDK panels via registered actions in both compact apps.
    fx, fy = positions["files"]
    click(fx + 96, fy + 21)
    keys("e")
    wait("desktop: SDK open explorer", offset)
    wait("desktop: workspace explorer pid=", offset)
    capture("explorer-panel")
    keys("ctrl", "w")
    time.sleep(.6)
    keys("ctrl", "alt", "t")
    time.sleep(.7)
    offset = len(read_serial(serial))
    command("bg /apps/settings.orbpkg")
    wait("desktop: native window opened settings pid=", offset)
    time.sleep(.6)
    keys("i")
    wait("desktop: SDK open settings", offset)
    log = wait("desktop: workspace preferences pid=", offset)
    capture("settings-panel")
    assert "panic" not in read_serial(serial).lower()
    print("\n".join(line for line in log.splitlines() if "gui timings" in line))
    print("parallel desktop passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--resolution", choices=("1920x1080", "3440x1440"), default="1920x1080",
                        help="assert the actual firmware resolution and scale all input and pixel checks")
    parser.add_argument("--output", type=Path, required=True)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--measure", action="store_true",
                      help="measure continuous window movement and repeated theme changes separately")
    mode.add_argument("--smp", action="store_true",
                      help="verify two cpu-probe processes on a normal kernel")
    mode.add_argument("--load", action="store_true",
                      help="measure with two concurrent 64 KiB readers, use --workspace-smoke for workspaces")
    mode.add_argument("--persistence", action="store_true",
                        help="boot a normal kernel twice on the same disposable disk")
    parser.add_argument("--wallpaper", choices=("lagoon", "dawn", "orbit", "alpine"),
                        help="select a PNG via the guest terminal on a fresh disposable disk")
    parser.add_argument("--wallpaper-roundtrips", type=int, choices=range(5), default=0,
                        help="alternate two images and verify each return before starting the readers")
    parser.add_argument("--intervals", type=int, choices=range(1, 5), default=1,
                        help="consecutive five-second intervals for each measurement")
    parser.add_argument("--pointer", action="store_true",
                        help="also move the pointer across windows and require cursor-only redraws")
    parser.add_argument("--workspaces", action="store_true",
                        help="start the current six apps on a normal kernel and click real Settings controls")
    parser.add_argument("--diagonal", action="store_true",
                        help="cross raster bands while dragging the window")
    parser.add_argument("--switch-during-drag", action="store_true",
                        help="switch the theme four times in every GOP drag interval using Ctrl+Alt+M")
    parser.add_argument("--virgl-submit", action="store_true",
                        help="time VirGL command submission on an EGL headless device, requires --workspaces")
    parser.add_argument("--drag-delay-ms", type=int, choices=range(0, 21), default=3,
                        help="host delay after QMP moves, set to 0 to send as fast as QMP accepts")
    parser.add_argument("--strict-60", action="store_true",
                        help="require timely frames and continuous 60 Hz presentation during motion")
    parser.add_argument("--photo-fit", action="store_true",
                        help="compare photo pixels with Alpine and verify both Settings themes (needs Pillow)")
    parser.add_argument("--qmp-transport", choices=("stdio", "loopback"),
                        help="use a local socket for Windows timing runs, stdio otherwise")
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    if args.switch_during_drag and (not args.workspaces or args.virgl_submit):
        parser.error("--switch-during-drag requires --workspaces on a GOP desktop")
    if args.resolution != "1920x1080" and not (args.measure or args.load):
        parser.error("custom resolution requires --measure or --load")
    if args.virgl_submit and (not args.workspaces or args.photo_fit or args.wallpaper or args.strict_60):
        parser.error("--virgl-submit requires --workspaces without --photo-fit, --wallpaper or --strict-60")
    if args.wallpaper_roundtrips and not args.wallpaper:
        parser.error("--wallpaper-roundtrips requires --wallpaper")
    if args.photo_fit and (args.smp or args.persistence):
        parser.error("--photo-fit requires the six-window desktop")
    if args.load and args.pointer and args.intervals > 3:
        parser.error("at most three --pointer intervals fit within the I/O workload")
    if (args.wallpaper or args.strict_60 or args.pointer or args.workspaces or args.diagonal or args.drag_delay_ms != 3
            or args.intervals != 1) and not (args.load or args.measure):
        parser.error("measurement options require --load or --measure")
    args.output.mkdir(exist_ok=True, parents=True)
    timed = args.measure or args.load
    transport = args.qmp_transport or ("loopback" if os.name == "nt" and timed else "stdio")

    def run(boot=None):
        with runner_clock(timed) as wakeups, guest_qmp(args.qemu, transport == "loopback") as qmp:
            return exercise(qmp, args.serial, args.output, boot, args.smp, timed, args.load,
                            args.wallpaper, args.intervals, args.strict_60,
                            args.pointer, args.drag_delay_ms, transport, args.photo_fit,
                            args.wallpaper_roundtrips, args.resolution, args.workspaces, wakeups, args.virgl_submit,
                            args.diagonal, args.switch_during_drag)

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
