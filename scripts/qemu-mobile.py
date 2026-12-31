#!/usr/bin/env python3
"""Run the independent phone scanout and its absolute tablet on a private OrbitaFS disk."""
from pathlib import Path
import time

from gui_fixture import actions, arguments, gui, run

WIDTH, HEIGHT = 480, 1040
GRID = (12, 293, 468, 571)
CLOCK = (16, 11, 82, 39)
RIGHT = (390, 11, 469, 39)
DOCK = (36, 863, 445, 968)
# The stock portrait layout puts the brightness rail between y=369 and
# y=579. The sound profile tile ends at y=345 directly above that rail.
LEVEL_X = 296
LEVEL_MIDDLE = 475
LEVEL_ABOVE = 357
THEME_TILE = (72, 418)
# Avoid the percentage, sun glyph, rounded ends and moving fill boundary.
LEVEL_TOP = (271, 432, 319, 454)
LEVEL_BASE = (271, 499, 319, 515)
VOLUME_TOP = (385, 432, 430, 454)
PANEL_BACKDROP = (10, 840, 470, 975)
TERMINAL_TITLE = (204, 14, 279, 37)
TERMINAL_TEXT = (4, 106, 282, 147)
TERMINAL_KEYS = (4, 943, 471, 984)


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


def intensity(data, area):
    left, top, right, bottom = area
    total = sum(sum(data[3 * (WIDTH * y + left):3 * (WIDTH * y + right)])
                for y in range(top, bottom))
    return total / (3 * (right - left) * (bottom - top))


def brightness_at(data, *, dimmed):
    """Check the actual level fill and the independent sound rail."""
    top, base, volume = (intensity(data, area) for area in (LEVEL_TOP, LEVEL_BASE, VOLUME_TOP))
    # A featureless white page is not a pair of filled sliders.
    if base - intensity(data, PANEL_BACKDROP) < 22:
        return False
    # At 49%, the upper part of the brightness rail is empty. Its lower
    # half and the whole volume rail are filled but dimmed together.
    if dimmed:
        return top < base / 2 and 100 < base < 180 and abs(base - volume) < 18
    return min(top, base, volume) > 200 and max(top, base, volume) - min(top, base, volume) < 18


def terminal_content(data):
    return (contrast(data, TERMINAL_TITLE, 60) >= 200 and contrast(data, TERMINAL_TEXT, 60) >= 450
            and contrast(data, TERMINAL_KEYS, 60) >= 500)


def returned_to_terminal(data, reference):
    # The settings page and terminal can have identical blank dark centres.
    # Compare the toolbar, stable prompt lines and key row as well.
    return terminal_content(data) and all(
        fraction(data, reference, area, 24) < 0.025
        for area in (TERMINAL_TITLE, TERMINAL_TEXT, TERMINAL_KEYS, GRID)
    )


def verify_boot(log):
    if "PANIC:" in log or "Exception Type" in log or log.count("UEFI entry reached") != 1:
        raise RuntimeError("guest rebooted or failed")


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

    def swipe_home(self):
        """Lift and release in one report, with no stationary Recents hold."""
        self.move(236, 1035)
        self.button(True)
        self.settle()
        # A separate round trip and host-side sleep after the last motion
        # can outlast the 260 ms hold threshold on a busy runner.
        self.qmp.call("input-send-event", events=[
            dict(type="abs", data=dict(axis="x", value=round(237 * 32767 / WIDTH))),
            dict(type="abs", data=dict(axis="y", value=round(650 * 32767 / HEIGHT))),
            dict(type="btn", data=dict(button="left", down=False)),
        ])

    def frame(self, name, check=lambda frame: True, *, timeout=20):
        path = self.out / f"{name}.ppm"
        deadline = time.monotonic() + timeout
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


def search(qmp, out, root, verifier):
    """Open the glass field, test filtering, erase, cancel, and launch."""
    phone = Phone(qmp, out, root)
    key, _, _, _ = actions(qmp, out, root, verifier, "find")
    home = phone.frame("find-home", lambda f: contrast(f, CLOCK) >= 70 and not indicator(f))
    # Verify the opened page by comparison with the same app launched
    # directly from the grid, independently of the keyboard screenshot.
    phone.tap(74, 337)
    phone.settle(2)
    browser = phone.frame("find-reference", lambda f: fraction(f, home, GRID) > 0.50)
    phone.swipe(236, 1035, 237, 650)
    def returned(frame):
        return fraction(frame, home, GRID) < 0.02 and fraction(frame, home, DOCK) < 0.02
    phone.frame("find-return", returned)
    phone.tap(240, 845)
    phone.settle(2)
    keys = (30, 757, 452, 957)
    listings = (32, 163, 442, 590)
    results = phone.frame("find-open", lambda f: fraction(f, home, keys) > 0.54
                          and fraction(f, browser, GRID) > 0.16)
    for letter in "brow":
        key(letter)
    phone.settle()
    single = phone.frame("find-browser", lambda f: fraction(f, results, listings, 24) > 0.28
                         and fraction(f, results, keys) < 0.024)
    phone.tap(374, 705)
    phone.settle()
    phone.frame("find-clear", lambda f: fraction(f, results, listings) < 0.024)
    phone.tap(436, 705)
    phone.frame("find-closed", returned)
    phone.tap(240, 845)
    phone.settle()
    phone.frame("find-repeat", lambda f: fraction(f, results, keys) < 0.024)
    for letter in "brow":
        key(letter)
    phone.frame("find-confirm", lambda f: fraction(f, single, listings) < 0.036)
    phone.tap(162, 107)
    phone.settle(2)
    phone.frame("find-launched", lambda f: fraction(f, browser, GRID) < 0.056
                and fraction(f, browser, DOCK) < 0.058)
    verify_boot(phone.log.read_text(errors="replace"))
    print("PHONE_SEARCH_PASS", flush=True)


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
    terminal = phone.frame("terminal", lambda f: terminal_content(f) and fraction(f, home, GRID) > 0.5
                           and fraction(f, about, GRID) > 0.05)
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
    phone.frame("terminal-return", lambda f: returned_to_terminal(f, terminal))
    phone.swipe(449, 9, 452, 430)
    phone.settle()
    right = phone.frame("controls", lambda f: brightness_at(f, dimmed=False)
                        and fraction(f, left, (275, 350, 444, 547)) > 0.42)
    phone.tap(LEVEL_X, LEVEL_MIDDLE)
    phone.settle()
    phone.frame("dim", lambda f: brightness_at(f, dimmed=True))
    # Capture the level control first, then drag to its upper limit.
    # An isolated tap above the rail opens the sound settings instead.
    phone.swipe(LEVEL_X, LEVEL_MIDDLE, LEVEL_X, LEVEL_ABOVE)
    phone.settle()
    phone.frame("bright", lambda f: brightness_at(f, dimmed=False) and fraction(f, right, GRID) < 0.02)
    phone.tap(*THEME_TILE)
    phone.settle(2)
    phone.frame("controls-light", lambda f: fraction(f, right, GRID) > 0.58
                and brightness_at(f, dimmed=False) and intensity(f, PANEL_BACKDROP) > 150)
    phone.tap(*THEME_TILE)
    phone.settle(2)
    phone.frame("controls-dark", lambda f: brightness_at(f, dimmed=False) and fraction(f, right, GRID) < 0.02)
    phone.swipe(237, 1025, 236, 590)
    phone.frame("controls-dismissed", lambda f: returned_to_terminal(f, terminal))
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
    phone.frame("lift-reversed", lambda f: returned_to_terminal(f, terminal)
                and fraction(f, terminal, DOCK) < 0.02)
    verify_boot(phone.log.read_text(errors="replace"))
    print("PHONE_CONTROLS_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.set_defaults(efi=Path("target/orbita-vm-phone/x86_64-orbita-uefi/release/orbita-kernel.efi"))
    parser.add_argument("--find", action="store_true", help="exercise the glass search field and result launch")
    args = parser.parse_args()
    run(args, search if args.find else exercise, portrait=True)
