#!/usr/bin/env python3
"""Run the independent phone scanout and its absolute tablet on a private OrbitaFS disk."""
from pathlib import Path
import time

from gui_fixture import arguments, gui, run

WIDTH, HEIGHT = 480, 1040
GRID = (12, 293, 468, 571)
CLOCK = (16, 11, 82, 39)
RIGHT = (390, 11, 469, 39)
DOCK = (36, 863, 445, 968)


def fraction(first, second, area, threshold=55):
    l, t, r, b = area
    changed = 0
    for y in range(t, b):
        for x in range(l, r):
            p = 3 * (WIDTH * y + x)
            if sum(abs(first[p + i] - second[p + i]) for i in range(3)) >= threshold:
                changed += 1
    return changed / ((r - l) * (b - t))


def contrast(data, area, delta=80):
    """Count high-contrast pixels relative to each scanline's background."""
    l, t, r, b = area
    total = 0
    for y in range(t, b):
        start = 3 * (WIDTH * y + l)
        total += sum(abs(data[start + x * 3 + 1] - data[start + 1]) > delta for x in range(r - l))
    return total


class Phone:
    def __init__(self, qmp, out, root):
        self.qmp = qmp
        self.out = out
        self.log = root / "serial.log"
        gui["wait_ready"](self.log, "software", 100)
        self.settle()
        boot = self.log.read_text(errors="replace")
        for marker in ("phone shell ready", "phone scanout=480x1040 presented",
                       "virtio-2d presented 1 heads", "pointer = virtio-tablet count=1"):
            if marker not in boot:
                raise RuntimeError(f"phone did not reach {marker}")

    def settle(self, count=1):
        gui["wait_for_gui_cycles"](self.log, count)

    def move(self, x, y):
        self.qmp.call("input-send-event", events=[
            dict(type="abs", data=dict(axis=axis, value=round(v * 32767 / limit)))
            for axis, v, limit in (("x", x, WIDTH), ("y", y, HEIGHT))
        ])
        time.sleep(0.14)

    def button(self, down):
        self.qmp.call("input-send-event", events=[
            dict(type="btn", data=dict(button="left", down=down))
        ])
        time.sleep(0.14)

    def tap(self, x, y):
        self.move(x, y)
        self.button(True)
        self.button(False)

    def swipe(self, x, y, xx, yy):
        self.move(x, y)
        self.button(True)
        self.move(xx, yy)
        self.button(False)

    def frame(self, name, check=lambda frame: True):
        path = self.out / f"{name}.ppm"
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            time.sleep(0.28)
            self.qmp.call("screendump", filename=str(path))
            w, h, data = gui["read_ppm"](path)
            if (w, h) != (WIDTH, HEIGHT):
                raise RuntimeError(f"wrong scanout size {w}x{h}")
            if check(data):
                print(f"verified {name} {w}x{h}", flush=True)
                return data
        raise TimeoutError(f"phone did not reach {name}")


def indicator(data):
    """Only count white pixels in the designated home indicator band."""
    return sum(data[3*(WIDTH*y+x):3*(WIDTH*y+x)+3] == b"\xff\xff\xff"
               for y in range(1008, 1035) for x in range(139, 341))


def developer_page(phone, *, enable=False, prefix=""):
    """Navigate by touch. Exercise both the index and persisted switches."""
    phone.tap(294, 924)
    phone.settle()
    settings = phone.frame(prefix + "settings")
    phone.tap(173, 782)
    phone.settle()
    dev = phone.frame(prefix + "developer", lambda f: fraction(f, settings, (40, 139, 440, 504), 28) > 0.10)
    if not enable:
        return dev
    phone.tap(405, 195)
    phone.settle()
    return phone.frame(prefix + "developer-on",
                       lambda f: fraction(f, dev, (381, 164, 457, 226)) > 0.10)


def exercise(qmp, out, root, _verifier):
    phone = Phone(qmp, out, root)
    # Width/height and both status regions are sampled on the actual scanout.
    home = phone.frame("home", lambda f: contrast(f, CLOCK) >= 70 and contrast(f, RIGHT) >= 45
                       and indicator(f) == 0)
    phone.move(243, 1027)
    phone.button(True)
    phone.move(242, 1001)
    phone.frame("handle", lambda f: 240 <= indicator(f) <= 720)
    phone.button(False)
    phone.frame("faded", lambda f: indicator(f) == 0 and fraction(f, home, GRID) < 0.02)
    phone.tap(74, 337)
    phone.settle()
    page = phone.frame("browser", lambda f: fraction(f, home, GRID) > 0.50
                       and contrast(f, CLOCK) >= 64 and contrast(f, RIGHT) >= 42)
    phone.swipe(236, 1035, 237, 650)
    phone.frame("home-again", lambda f: fraction(f, home, GRID) < 0.02 and fraction(f, home, DOCK) < 0.02)
    # Verify the bottom-right dock tile and rightmost grid column. A 1920-wide
    # viewport offset, a mirrored tablet or a retained desktop scale all fail.
    phone.tap(398, 905)
    phone.settle()
    about = phone.frame("about", lambda f: fraction(f, home, GRID) > 0.5 and fraction(f, page, GRID) > 0.07)
    phone.swipe(250, 1024, 248, 630)
    phone.frame("return", lambda f: fraction(f, home, GRID) < 0.02)
    developer_page(phone, enable=True)
    phone.tap(175, 298)
    phone.settle()
    terminal = phone.frame("terminal", lambda f: fraction(f, home, GRID) > 0.5 and fraction(f, about, GRID) > 0.05)
    # Hold the pointer part-way down. The changing seam must follow it
    # before release. With the old tap-only center both tests fail.
    phone.move(44, 14)
    phone.button(True)
    phone.move(45, 327)
    phone.settle()
    one = phone.frame("pull-30", lambda f: fraction(f, terminal, (12, 65, 469, 270), 25) > 0.6
                      and fraction(f, terminal, (15, 504, 465, 910), 60) < 0.10)
    phone.move(45, 694)
    phone.settle()
    phone.frame("pull-65", lambda f: fraction(f, one, (16, 397, 470, 621), 25) > 0.6)
    phone.button(False)
    phone.settle()
    left = phone.frame("notifications", lambda f: fraction(f, terminal, (11, 680, 468, 982), 25) > 0.60)
    phone.swipe(238, 1024, 240, 536)
    phone.frame("terminal-return", lambda f: fraction(f, terminal, GRID) < 0.02)
    phone.swipe(449, 9, 452, 430)
    phone.settle()
    right = phone.frame("controls", lambda f: fraction(f, left, (275, 350, 444, 547)) > 0.42)
    phone.tap(296, 475)
    phone.settle()
    dim = phone.frame("dim", lambda f: fraction(f, right, (290, 360, 322, 455)) > 0.6)
    phone.tap(301, 342)
    phone.settle()
    phone.frame("bright", lambda f: fraction(f, dim, (290, 360, 322, 455)) > 0.6)
    phone.tap(105, 396)
    phone.settle(2)
    phone.frame("controls-light", lambda f: fraction(f, right, GRID) > 0.58)
    phone.tap(103, 399)
    phone.settle(2)
    phone.swipe(237, 1025, 236, 590)
    phone.frame("controls-dismissed", lambda f: fraction(f, terminal, GRID) < 0.025)
    # The live app lifts above the home screen, which becomes visible
    # underneath. Dragging back close to the origin cancels the gesture.
    phone.move(239, 1027)
    phone.button(True)
    phone.move(240, 643)
    phone.settle()
    phone.frame("lift", lambda f: fraction(f, terminal, DOCK) > 0.6
                and fraction(f, home, (76, 266, 397, 565)) > 0.5)
    phone.move(240, 1000)
    phone.button(False)
    phone.settle()
    phone.frame("lift-reversed", lambda f: fraction(f, terminal, GRID) < 0.02
                and fraction(f, terminal, DOCK) < 0.02)
    log = phone.log.read_text(errors="replace")
    if "PANIC:" in log or "Exception Type" in log or log.count("UEFI entry reached") != 1:
        raise RuntimeError("guest rebooted or failed")


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.set_defaults(efi=Path("target/orbita-vm-phone/x86_64-orbita-uefi/release/orbita-kernel.efi"))
    run(parser.parse_args(), exercise, portrait=True)
