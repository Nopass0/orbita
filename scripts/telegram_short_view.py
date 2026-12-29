"""Offline Telegram control geometry for the optional short-input experiment.

Use the selected client's own welcome surface as the reference. No image
templates, text recognition, QR pixels or access to user-entered data.
"""
from typing import NamedTuple

import elf_telegram as tg


class Box(NamedTuple):
    x: int
    y: int
    left: int
    right: int
    top: int


def valid(frame):
    w, h, rgb = frame
    return (w, h) == (1920, 1080) and len(rgb) == w * h * 3


def pixel(frame, x, y):
    at = 3 * (y * frame[0] + x)
    return frame[2][at:at + 3]


def surface(frame, button):
    """Infer panel edges and banner top from the observed welcome frame."""
    if not button or not valid(frame):
        return None
    x, y, span = button
    if not (265 <= span <= 320 and 540 <= x <= 1380 and 455 < y < 900):
        return None

    def edge(sign):
        for n in range(175, 520):
            if min(pixel(frame, x + sign*n, y - 55)) < 218:
                return x + sign*(n - 1)
        return None

    left, right = edge(-1), edge(1)
    if (left is None or right is None or not 670 <= right - left <= 990
            or abs(left + right - 2*x) > 8):
        return None
    tops = []
    for col in (x - 185, x + 185):
        for row in range(y - 300, y - 440, -1):
            r, g, b = pixel(frame, col, row)
            if not (b > 160 and g > 100 and b > r + 65):
                tops.append(row + 1)
                break
    if len(tops) != 2 or abs(tops[0] - tops[1]) > 3 or not 368 <= y - tops[0] <= 425:
        return None
    return Box(x, y, left, right, tops[0])


_INK = bytes(128 if i < 151 else 0 for i in range(256))


def marks(frame, left, right, start, end, *, blue=False):
    """Bounds and count of dark ink (low blue channel) or blue link pixels."""
    width, height, rgb = frame
    if not (0 <= left < right <= width and 0 <= start < end <= height):
        return None
    lo, hi, top, bottom, count = right, 0, end, 0, 0
    for row in range(start, end):
        at = (width*row + left)*3
        n = right - left
        bits = (tg._blue_flags(rgb, at, n, 3) if blue
                else rgb[at+2:at+3*n:3].translate(_INK))
        if (first := bits.find(b"\x80")) >= 0:
            lo, hi = min(lo, left + first), max(hi, left + bits.rfind(b"\x80"))
            top, bottom = min(top, row), row
            count += bits.count(b"\x80")
    return (lo, hi, top, bottom, count) if count else None


def arrow(frame, left, y):
    # Require the grey Back glyph on the opposite side of the same row.
    def grey(x, row):
        p = pixel(frame, x, row)
        return 100 <= min(p) and max(p) < 222 and max(p) - min(p) < 20
    for cy in range(y - 2, y + 4):
        for edge in range(left + 15, left + 27):
            if (all(any(grey(edge + i, cy + j) for j in (-1, 0, 1)) for i in (1, 5, 10))
                    and all(any(grey(edge + i, cy + sign*i + j) for j in (-1, 0, 1))
                            for sign in (-1, 1) for i in (3, 5))):
                return True
    return False


def navigation(frame, box):
    """A new Back/Settings row identifies navigation, even while sliding."""
    if not valid(frame):
        return None
    _, _, left, right, top = box
    # Exclude blue strips wider than a text label and all dark backgrounds.
    rows = []
    for y in range(top + 10, top + 157):
        if min(pixel(frame, right - 108, y)) < 233:
            continue
        bits = marks(frame, right - 99, right - 10, y, y + 1, blue=True)
        if bits and bits[4] >= 3:
            rows.append(bits)
    if not rows:
        return None
    a, b = min(r[0] for r in rows), max(r[1] for r in rows)
    start, end = rows[0][2], rows[-1][3]
    middle = (start + end) // 2
    if (48 <= b - a <= 78 and 6 <= end - start <= 15
            and 80 <= sum(r[4] for r in rows) <= 495 and arrow(frame, left, middle)):
        return (a + b) // 2, middle
    return None


def form(frame, box):
    """Require stable controls, heading, three instruction lines and phone link.

    The animated center logo and connection status never enter this test.
    No click is made on the instructions, the phone link or the login area.
    """
    top = box.top
    target = navigation(frame, box)
    if not target or not 20 <= target[1] - top <= 34:
        return None
    body = instructions(frame, box)
    return (target, *body) if body else None


def instructions(frame, box):
    x, y, _, _, top = box
    # Reject both the welcome banner and the wide Start button.
    if any(min(pixel(frame, x + dx, top + 40)) < 235 for dx in (-165, 165)):
        return None
    if marks(frame, x - 150, x + 150, y-20, y+21, blue=True):
        return None
    heading = marks(frame, x-153, x+153, y-123, y-87)
    if not heading or heading[1] - heading[0] < 228 or heading[4] < 540:
        return None
    for lo, hi, span in ((-78, -53, 155), (-50, -30, 185), (-9, 14, 114)):
        text = marks(frame, x-150, x+149, y+lo, y+hi)
        if not text or text[1] - text[0] < span or text[4] < 155:
            return None
    link = marks(frame, x-138, x+138, y+36, y+73, blue=True)
    if (not link or not 130 <= link[1] - link[0] <= 185
            or not 6 <= link[3] - link[2] <= 17 or link[4] < 120):
        return None
    return heading, link


def pointer(frame, x, y):
    """The default Orbita arrow has a dark outline around a light fill."""
    def dark(i, j):
        return max(pixel(frame, x+i, y+j)) < 96

    shaft = any(sum(dark(i, j) for j in range(6, 18)) >= 9 for i in range(-3, 3))
    if not shaft:
        return False
    edge = sum(any(dark(i, j) for i in range(j-3, j+5)) for j in range(5, 14))
    fill = sum(min(pixel(frame, x+i, y+j)) > 207 for i in range(2, 5) for j in range(7, 14))
    tail = sum(dark(i, j) for i in range(5, 14) for j in range(17, 24))
    return edge >= 6 and fill >= 15 and tail >= 4


def cursor(before, after, box, anchor):
    """Require departure from Start and arrival over Settings on one form."""
    if not valid(before) or not valid(after):
        return False
    x, y = anchor[0]
    if (not pointer(before, box.x, box.y) or pointer(after, box.x, box.y)
            or pointer(before, x, y) or not pointer(after, x, y)):
        return False
    # Hover can recolor the label. Its outer strokes, the opposite Back
    # arrow and the stable controls must remain after the pointer arrives.
    return (arrow(after, box.left, y) and instructions(after, box) == anchor[1:]
            and all(marks(after, x+a, x+b, y-9, y+10, blue=True)
                    for a, b in ((-34, -11), (19, 36))))


def panel(frame, box):
    """Require a centered white settings sheet, dim sides and populated rows."""
    if not valid(frame):
        return None
    x, _, _, _, top = box
    for side in (-1, 1):
        for offset in (104, 225, 310):
            dark = pixel(frame, x + side*248, top + offset)
            light = pixel(frame, x + side*182, top + offset)
            if (not 95 <= min(dark) <= max(dark) <= 172 or max(dark) - min(dark) > 20
                    or min(light) < 218):
                return None
    label = marks(frame, x - 178, x - 24, top+24, top+108)
    values = marks(frame, x + 10, x + 182, top+52, top+237, blue=True)
    if (label and values and label[4] > 155 and values[4] > 135
            and 28 <= values[3] - values[2] <= 161):
        return label, values
    return None
