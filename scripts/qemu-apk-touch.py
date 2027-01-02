#!/usr/bin/env python3
"""Draw with an actual virtual tablet through MotionEvent and deferred onDraw."""
import apk_canvas_trace as canvas
from apk_canvas_trace import near

DIGEST = "c2af85f2123fec007de2e2650c302f1209cff4aec846cb1877a432e3fc2b7296"
DOWN = ((79, 168),)
MOVE = ((88, 186),)
STEPS = (
    ("initial", 944, "idle", "center", ((2, 2), (130, 234))),
    ("press", (110, 486), "down", "active", DOWN),
    ("vertical", (110, 609), "drag", "active", MOVE),
    ("corner", (350, 609), "bend", "active", MOVE),
    ("release", (350, 609), "line", "ended", ((27, 40), (63, 147))),
    ("clear", (310, 706), "idle", "center", ((13, 19), (55, 136))),
    ("repeat", (110, 486), "down", "active", DOWN),
    ("cancel", (310, 706), "idle", "center", ((73, 171),)),
)
PAPER = (27, 48, 78)
INK = (145, 166, 255)
ACTIVE = (69, 229, 192)
IDLE = (255, 203, 120)


def perform(phone, name, x, y):
    if name in ("initial", "clear"):
        canvas.trace.tap(phone, x, y, 2)
        return
    if name != "release":
        phone.move(x, y)
    if name in ("press", "repeat"):
        phone.button(True)
    elif name in ("release", "cancel"):
        if name == "cancel":
            # Cross the boundary with the pointer still down, then release
            # over Clear. That button must not receive a tap.
            phone.settle(2)
        phone.button(False)
        phone.move(26, 823)
    phone.settle(2)


def visible(frame, screen, status, previous):
    left, top, width, height = 43, 418, 394, 252
    if not all(near(frame, x, y, PAPER, 3)
               for x in (left + 3, left + width - 4)
               for y in (top + 3, top + height - 4)):
        return None
    x, y = {
        "idle": (240, 544),
        "down": (110, 486),
        "drag": (110, 609),
        "bend": (350, 609),
        "line": (350, 609),
    }[screen]
    held = status == "active"
    # The GOP guest draws a 30px system contact ring until pointer up.
    # Its center is the app's mint dot under 22% white. Check both the
    # ring and its tinted center, independently of the surrounding ink.
    ring = {(xx, yy) for xx in range(x - 17, x + 17) for yy in range(y - 17, y + 17)
            if near(frame, xx, yy, (255, 255, 255), 34)}
    color = ACTIVE if held else IDLE
    if ring:
        if not held or not 105 <= len(ring) <= 142:
            return None
        cx = sum(xx for xx, _ in ring) / len(ring)
        cy = sum(yy for _, yy in ring) / len(ring)
        if abs(cx - x) > 2 or abs(cy - y) > 2:
            return None
        if not all(10**2 < (xx - cx)**2 + (yy - cy)**2 < 16**2 for xx, yy in ring):
            return None
        color = (110, 235, 206)
    dot = {(xx, yy) for xx in range(x - 10, x + 11) for yy in range(y - 10, y + 11)
           if near(frame, xx, yy, color, 15)}
    if not 100 <= len(dot) <= 225:
        return None
    if (abs(sum(xx for xx, _ in dot) / len(dot) - x) > 2
            or abs(sum(yy for _, yy in dot) / len(dot) - y) > 2):
        return None
    vertical = sum(near(frame, 110, yy, INK, 22) for yy in range(510, 584))
    horizontal = sum(near(frame, xx, 609, INK, 22) for xx in range(140, 317))
    if (vertical >= 70) != (screen in ("drag", "bend", "line")):
        return None
    if (horizontal >= 171) != (screen in ("bend", "line")):
        return None
    if held:
        # Only a held frame can have that system overlay. Compare every
        # unobscured RGB byte, dropping exactly 34x34 at this contact.
        rows = []
        for yy in range(top, top + height):
            start = 3 * (480 * yy + left)
            row = frame[start:start + 3 * width]
            if y - 17 <= yy < y + 17:
                row = row[:3 * (x - left - 17)] + row[3 * (x - left + 17):]
            rows.append(row)
        pixels = b"".join(rows)
        if len(pixels) != 3 * (width * height - 34 * 34):
            return None
        if previous.get(("bitmap", screen), pixels) != pixels:
            return None
    else:
        pixels = canvas.capture(frame, (left, top, width, height), screen, previous)
        if pixels is None:
            return None
    return {status: dot, ("bitmap", screen): pixels}


if __name__ == "__main__":
    canvas.main(__doc__, "Touch", DIGEST, STEPS, visible, perform=perform, compare_pair=(0, 4))
