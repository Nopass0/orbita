"""Optional offline interaction with the pinned Discord 1.0.177 Setup window.

All four Linux downloads use an updater, including the tarball. See the
publisher's https://discord.com/blog/discord-linux-a-year-of-upgrades .
This probe requests Retry, observes the compositor and cancels installation.
It never tests a download, reaches a server or verifies the desktop client.
"""
import hashlib
import re

from gui_fixture import move_pointer, touch


UPDATE = "linux: Wayland view updated after pointer input"
REPAINT = re.compile("^" + re.escape(UPDATE) + r"\r?$", re.M)
STEPS = ("paused", "retry", "repaint", "paused_again", "cancel")
# The English pause message and the two labels on the pinned launcher's
# 960x600 client surface. Hash the glyph masks, not the desktop, clock,
# wallpaper, pointer or window position. A new UI must be reviewed first.
STATUS = "400ec098aee12e6204877574461a9a3cba493c1e7cbcdc255955ab5487065f9c"
LABELS = "e9916ea9187d2e373dfa0773306584f496645509ddc6b2dff4160d87c455eeb0"
STATUS_BOX = ((-154, -133, 154, -65),)
LABEL_BOXES = ((-82, -6, -34, 6), (37, -6, 77, 6))
MASK = bytes(i >= 170 for i in range(256))
BLUE = bytes((88, 101, 242)) * 102
GRAY = bytes((60, 63, 70)) * 102


def fingerprint(rgb, anchor, boxes):
    x, y = anchor
    digest = hashlib.sha256()
    for left, top, right, bottom in boxes:
        for line in range(y + top, y + bottom):
            start = 3 * (line * 1920 + x + left)
            digest.update(rgb[start:start + 3 * (right - left):3].translate(MASK))
    return digest.hexdigest()


def locate(image):
    """Locate a unique pair of idle controls before synthesizing any input."""
    width, height, rgb = image
    if (width, height) != (1920, 1080) or len(rgb) != width * height * 3:
        return None
    found = None
    offset = 0
    # Each button has several matching scanlines. Bound work on a solid
    # screen and only consider rows with space for the full client area.
    for _ in range(96):
        i = rgb.find(BLUE, offset)
        if i < 0:
            return found
        offset = i + len(BLUE)
        row, col = divmod(i // 3, width)
        x, y = col - 6, row + 12
        if (i % 3 or not 480 <= x <= width - 480 or not 450 <= y <= height - 150
                or rgb[i - 3 * 114:i - 3 * 12] != GRAY):
            continue
        anchor = x, y
        if (fingerprint(rgb, anchor, LABEL_BOXES) == LABELS
                and fingerprint(rgb, anchor, STATUS_BOX) == STATUS):
            if found is not None:
                return None
            found = anchor
    return None


def pointer(image, target, y):
    """Check the desktop cursor over a blank area to the right of a label."""
    width, height, rgb = image
    if (width, height) != (1920, 1080) or len(rgb) != width * height * 3:
        return False
    light = dark = 0
    for line in range(y - 3, y + 12):
        start = 3 * (line * width + target - 3)
        for i in range(start, start + 3 * 18, 3):
            pixel = rgb[i:i + 3]
            light += min(pixel) > 205
            dark += max(pixel) < 33
    return light >= 16 and dark >= 6


def request(qmp, capture, read_log, wait, stopped, initial, steps):
    """Only request Cancel after a post-release redraw and a fresh pause."""
    anchor = locate(initial)
    if anchor is None:
        return False
    x, y = anchor
    steps.append("paused")

    def click(name, target, prior):
        move_pointer(qmp, target, y)
        hover = capture(name)
        log = read_log()
        if (stopped(log) or log.count(UPDATE) != prior
                or not pointer(hover, target, y)
                or fingerprint(hover[2], anchor, STATUS_BOX) != STATUS):
            return False
        touch(qmp, target, y)
        steps.append(name)
        return True

    if not click("retry", x + 86, 0):
        return False
    log = wait(UPDATE, 40)
    if stopped(log) or log.count(UPDATE) != 1 or not REPAINT.search(log):
        return False
    steps.append("repaint")
    # Moving off both controls restores the idle colours before recognition.
    move_pointer(qmp, x + 220, y - 190)
    for _ in range(4):
        again = capture("paused-again")
        if stopped(read_log()):
            return False
        if locate(again) == anchor:
            steps.append("paused_again")
            return click("cancel", x - 28, 1)
    return False


def confirmed(log, row, first, opened, stop):
    updates = list(REPAINT.finditer(log))
    return (row.get("network") == "offline" and row.get("recorded") is True
            and row.get("setup_actions") == list(STEPS)
            and (row["width"], row["height"]) == (960, 600)
            and first["releases"] == 0 and row["releases"] == 2
            and 1 <= len(updates) == log.count(UPDATE) <= 2
            and row["frames"] >= len(updates) + 1
            and all(opened < m.start() < stop for m in updates))
