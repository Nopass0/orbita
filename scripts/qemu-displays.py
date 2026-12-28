#!/usr/bin/env python3
"""Verify two independent virtio scanouts on a private display bus and a new temporary disk."""
import os
import re
import subprocess
import time
import zlib

from gui_fixture import actions, arguments, gui, run

SIZES = [(1280, 800), (1024, 768)]
LIVE = "virtio-2d presented 2 heads"


def connect(enabled, size=SIZES[1]):
    # This bus belongs to this test and contains no user's QEMU sessions.
    values = [500, 300, 1280, 0, *size] if enabled else [0] * 6
    until = time.monotonic() + 12
    while True:
        result = subprocess.run([
            "gdbus", "call", "--session", "--dest", "org.qemu",
            "--object-path", "/org/qemu/Display1/Console_1",
            "--method", "org.qemu.Display1.Console.SetUIInfo", *map(str, values),
        ], capture_output=True, timeout=4)
        if not result.returncode:
            return
        if time.monotonic() >= until:
            raise RuntimeError(f"cannot set virtual screen geometry: {result.stderr[:300]!r}")
        time.sleep(0.1)


def wait(log, marker, start=0, seconds=45):
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        text = log.read_text(errors="replace")
        if any(bad in text for bad in ("PANIC:", "Exception Type", "2D present failed", "2D retired")):
            raise RuntimeError(text[-800:])
        if marker in text[start:]:
            return text.index(marker, start) + len(marker)
        time.sleep(0.1)
    raise TimeoutError(f"missing {marker!r}\n{text[-650:]}")


class Screens:
    def __init__(self, qmp, out, root, verifier):
        self.qmp = qmp
        self.out = out
        self.key, self.command, _, self.persisted = actions(qmp, out, root, verifier, "screens")
        self.serial = root / "serial.log"
        connect(True)
        gui["wait_ready"](self.serial, "software", 100)
        wait(self.serial, LIVE)
        wait(self.serial, "pointer = virtio-tablet count=2 panel_mask=0x3")
        gui["wait_for_gui_cycles"](self.serial, 1)

    def offset(self):
        return len(self.serial.read_text(errors="replace"))

    def shot(self, label, port, size=None):
        path = self.out / f"{label}-{port + 1}.ppm"
        self.qmp.call("screendump", filename=str(path), device="video", head=port)
        picture = gui["read_ppm"](path)
        if picture[:2] != (size or SIZES[port]) or len(set(picture[2][::191])) < 30:
            raise RuntimeError(f"wrong size or empty scanout: {path} {picture[:2]}")
        print(f"{label} head {port + 1} {picture[:2]}", flush=True)
        return picture

    def event(self, head, *events):
        self.qmp.call("input-send-event", device="video", head=head, events=events)
        time.sleep(0.17)

    def move(self, head, x, y, delay=0.17, *, size=None):
        self.qmp.call("input-send-event", device="video", head=head, events=[
            dict(type="abs", data=dict(axis=k, value=round(v * 32767 / dim)))
            for k, v, dim in zip(("x", "y"), (x, y), size or SIZES[head])
        ])
        time.sleep(delay)

    def press(self, head, down):
        self.event(head, dict(type="btn", data=dict(button="left", down=down)))

    def click(self, head, x, y):
        self.move(head, x, y)
        self.press(head, True)
        self.press(head, False)
        time.sleep(0.3)

    def changed(self, start, expected, heads=2):
        seen = wait(self.serial, expected, start)
        offset = wait(self.serial, f"virtio-2d presented {heads} heads", seen)
        time.sleep(0.55)
        return offset

    def measure_limit(self):
        # Queue frequent cursor changes on this tablet without depending
        # on how many frames a particular host can render under TCG.
        start = self.offset()
        for n in range(75):
            self.move(1, 200 + 7 * n, 220 + n, 0.014)
        until = time.monotonic() + 12
        pattern = r"scanout 1 cap=24 submits=(\d+) pixels=(\d+) min_us=(\d+)"
        while time.monotonic() < until:
            text = self.serial.read_text(errors="replace")[start:]
            for frames, pixels, gap in re.findall(pattern, text):
                if int(frames) < 2:
                    continue
                if int(gap) < 1_000_000 // 24 or not int(pixels):
                    raise RuntimeError(f"invalid pacing: {frames=} {pixels=} {gap=}")
                print(f"24 FPS cap: {frames} submissions, shortest interval {gap} µs", flush=True)
                return
            time.sleep(0.1)
        raise TimeoutError(f"no repeated submissions on capped output: {text[-420:]}")

    def check(self):
        log = self.serial.read_text(errors="replace")
        if log.count("UEFI entry reached") != 1 or "panic" in log.lower():
            raise RuntimeError("unexpected reboot or panic")


def compare_mirror(image, primary):
    width, height, raw = image
    w, h, actual = primary
    painted = height * w // h
    left = (width - painted) // 2
    different = 0
    total = 0
    for y in range(5, height - 5, 7):
        row = y * width
        if any(raw[row * 3:(row + left) * 3]) or any(raw[(row + left + painted) * 3:(row + width) * 3]):
            raise RuntimeError("mirror did not clear side bars")
        for x in range(4, painted - 4, 7):
            i = (row + left + x) * 3
            j = (int((y + 0.5) * h / height) * w + int((x + 0.5) * w / painted)) * 3
            different += sum(abs(raw[i + k] - actual[j + k]) for k in range(3)) > 58
            total += 1
    if different / total > 0.025:
        raise RuntimeError(f"mirror mismatch: {different}/{total}")
    print(f"mirror matches within tolerance for {total - different}/{total} samples", flush=True)


def profile(test):
    record = test.persisted(".orbita-displays")
    if not record.startswith(b"ORBDISP1") or zlib.crc32(record[:-4]) != int.from_bytes(record[-4:], "little"):
        raise RuntimeError("incomplete display configuration")
    if len(record) != 74 or record[8:10] != b"\1\2" or record[10 + 30 + 24] != 24:
        raise RuntimeError(f"missing confirmed primary or cap: {record.hex()}")
    return record


def exercise(qmp, out, root, verifier):
    t = Screens(qmp, out, root, verifier)
    t.key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](t.serial, 1)
    t.command("open settings display")
    gui["wait_for_gui_cycles"](t.serial, 2)
    t.shot("settings", 0)
    other = t.shot("extended", 1)
    t.click(0, 936, 391)
    time.sleep(0.35)
    badge = t.shot("identify", 1)
    # Numbers must also appear on the independent second surface.
    samples = sum(
        sum(abs(other[2][i + k] - badge[2][i + k]) for k in range(3)) > 60
        for y in range(74, 132)
        for x in range(34, 110)
        for i in [(y * 1024 + x) * 3]
    )
    if samples < 1000:
        raise RuntimeError(f"identification badge not visible ({samples})")
    t.move(0, 827, 282)
    start = t.offset()
    t.press(0, True)
    for x in range(805, 414, -39):
        t.move(0, x, 282)
    t.press(0, False)
    t.changed(start, "head 0 Extend 1280x800 at 1024,0")
    t.shot("arrange", 0)
    t.key("ctrl", "ret")
    time.sleep(0.75)
    t.click(0, 905, 445)
    time.sleep(0.65)
    t.shot("roles", 0)
    start = t.offset()
    t.click(0, 890, 493)
    t.changed(start, "primary=1 canvas=2304x800")
    t.shot("confirm", 1)
    # Confirm using the other tablet on its own surface.
    start = t.offset()
    t.click(1, 709, 88)
    wait(t.serial, "vfs sync wrote", start)
    t.key("alt", "f4")
    gui["wait_for_gui_cycles"](t.serial, 1)
    start = t.offset()
    t.command("display 2 fps 24")
    t.changed(start, "head 1 Extend 1024x768 at 0,0 rot=0 scale=100 cap=24")
    start = t.offset()
    t.key("ctrl", "ret")
    wait(t.serial, "vfs sync wrote", start)
    saved = profile(t)
    t.measure_limit()

    # Resize the existing console in place, without a matching saved profile.
    # Its left edge, primary role and frame cap must survive the new timing.
    start = t.offset()
    connect(True, (1600, 900))
    wait(t.serial, "desktop outputs=2 primary=1 canvas=2880x900", start)
    wait(t.serial, "head 0 Extend 1280x800 at 1600,0", start)
    t.changed(start, "head 1 Extend 1600x900 at 0,0 rot=0 scale=100 cap=24")
    t.shot("resized-primary", 1, (1600, 900))
    t.shot("resized-secondary", 0)
    if profile(t) != saved:
        raise RuntimeError("an automatic resize overwrote the confirmed configuration")
    start = t.offset()
    connect(True)
    wait(t.serial, "head 0 Extend 1280x800 at 1024,0", start)
    t.changed(start, "head 1 Extend 1024x768 at 0,0 rot=0 scale=100 cap=24")

    start = t.offset()
    t.command("display 2 mode 1280x720")
    start = t.changed(start, "head 1 Extend 1280x720")
    t.shot("trial", 1, (1280, 720))
    # Deliberately do not acknowledge the preview.
    t.changed(start, "head 1 Extend 1024x768 at 0,0 rot=0 scale=100 cap=24")
    t.shot("rollback", 1)
    start = t.offset()
    t.command("display 1 mirror")
    t.changed(start, "head 0 Mirror 1280x800")
    compare_mirror(t.shot("mirrored", 0), t.shot("mirrored", 1))
    start = t.offset()
    # Use the mirrored copy of Revert. Its X coordinate accounts for
    # the bars and the 1066:1024 mapping of the image.
    t.click(0, 720, 90)
    t.changed(start, "head 0 Extend 1280x800 at 1024,0")
    for action, expected, x, y in [
        ("rotate 90", "rot=90 scale=100", 937, 461),
        ("scale 125", "rot=0 scale=125", 608, 107),
    ]:
        start = t.offset()
        t.command("display 2 " + action)
        t.changed(start, expected + " cap=24")
        t.shot(action.split()[0], 1)
        start = t.offset()
        t.click(1, x, y)
        t.changed(start, "head 1 Extend 1024x768 at 0,0 rot=0 scale=100 cap=24")
    start = t.offset()
    connect(False)
    t.changed(start, "desktop outputs=1 primary=0 canvas=1280x800", 1)
    t.shot("unplug", 0)
    start = t.offset()
    connect(True)
    t.changed(start, "head 1 Extend 1024x768 at 0,0 rot=0 scale=100 cap=24")
    t.shot("reconnected", 1)
    if profile(t) != saved:
        raise RuntimeError("a trial or a hotplug overwrote the confirmed configuration")
    t.check()


def reboot(qmp, out, root, verifier):
    t = Screens(qmp, out, root, verifier)
    wait(t.serial, "desktop outputs=2 primary=1 canvas=2304x800")
    wait(t.serial, "head 1 Extend 1024x768 at 0,0 rot=0 scale=100 cap=24")
    wait(t.serial, "head 0 Extend 1280x800 at 1024,0")
    t.shot("restored", 0)
    t.shot("restored", 1)
    profile(t)
    t.check()
    print("verified arrangement, two input devices, pacing, live resize, timeout, mirror, "
          "rotation, scaling, hotplug and cold restore")


def ultrawide(qmp, out, root, verifier):
    """Resize the live second console, then switch away and back from the guest."""
    t = Screens(qmp, out, root, verifier)
    wide = (5120, 1440)
    narrow = (1280, 720)
    start = t.offset()
    connect(True, wide)
    wait(t.serial, "desktop outputs=2 primary=0 canvas=6400x1440 scanout=virtio-2d", start)
    t.changed(start, "head 1 Extend 5120x1440 at 1280,0")
    t.shot("wide-primary", 0)
    before = t.shot("wide-host", 1, wide)

    # Check a partial transfer and tablet input beyond column 4095.
    x, y = 4920, 920
    t.move(1, x, y, size=wide)
    gui["wait_for_gui_cycles"](t.serial, 1)
    after = t.shot("wide-pointer", 1, wide)
    changed = sum(
        sum(abs(before[2][i + k] - after[2][i + k]) for k in range(3)) > 60
        for row in range(y - 8, y + 40)
        for col in range(x - 8, x + 40)
        for i in [(row * wide[0] + col) * 3]
    )
    if changed < 40:
        raise RuntimeError(f"cursor missing on the far side of the wide scanout ({changed})")

    t.key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](t.serial, 1)
    start = t.offset()
    t.command("display 2 mode 1280x720")
    t.changed(start, "head 1 Extend 1280x720 at 1280,0")
    t.shot("wide-reduced", 1, narrow)
    start = t.offset()
    t.key("ctrl", "ret")
    wait(t.serial, "vfs sync wrote", start)
    start = t.offset()
    t.command("display 2 mode native")
    t.changed(start, "head 1 Extend 5120x1440 at 1280,0")
    t.shot("wide-native", 1, wide)
    t.shot("wide-independent", 0)
    start = t.offset()
    t.key("esc")
    t.changed(start, "head 1 Extend 1280x720 at 1280,0")
    t.shot("wide-reverted", 1, narrow)
    t.check()
    print(f"verified 5120x1440, {changed} changed cursor pixels, mode switching and rollback")


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--single", action="store_true", help="compose without AP workers")
    parser.add_argument("--ultrawide", action="store_true", help="exercise a 5120x1440 second scanout")
    args = parser.parse_args()
    with subprocess.Popen(["dbus-daemon", "--session", "--nofork", "--print-address=1"],
                          stdout=subprocess.PIPE, text=True) as bus:
        try:
            address = bus.stdout.readline().strip()
            if not address:
                raise RuntimeError("no private display bus")
            os.environ["DBUS_SESSION_BUS_ADDRESS"] = address
            cpus = 1 if args.single else 4
            if args.ultrawide:
                run(args, ultrawide, displays=2, memory_mib=2048, cpus=cpus)
            else:
                run(args, exercise, displays=2, reboot=reboot, cpus=cpus)
        finally:
            bus.terminate()
            bus.wait(timeout=10)
