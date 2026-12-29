"""Observe the pinned Yandex first-run page on Orbita's offline 1920x1080 display.

The host may only turn options off, once each. It may press OK only after
two fresh, matching frames with both boxes visibly clear. No launch flags,
injected code or changes to the application profile.
"""
import time

from gui_fixture import move_pointer


# Slot positions in the captured, unscaled 960x600 client, excluding its title bar.
ACTIONS = ("statistics-off", "default-off", "continue")
POINTS = ((476, 315), (476, 280), (1340, 821))
STATES = ((True, True), (True, False), (False, False))
LABELS = ("choices", "statistics-disabled", "both-disabled")


def choices(frame):
    """Require the client geometry, both labels, the link, OK and both checkbox interiors."""
    w, h, rgb = frame
    if (w, h) != (1920, 1080) or len(rgb) != 3*w*h:
        raise ValueError("invalid browser capture")

    def pixels(x, y, width, height):
        for row in range(y, y + height):
            pos = (w*row+x)*3
            for i in range(pos, pos+3*width, 3):
                yield rgb[i], rgb[i+1], rgb[i+2]

    def option(y):
        box = list(pixels(468, y, 16, 16))
        blue = sum(b > 145 and b > r+75 and g < 166 for r, g, b in box)
        if blue >= 185 and sum(min(p) > 178 for p in box) >= 5:
            return True
        if (blue < 6 and sum(max(p) < 221 for p in box) >= 20
                and all(min(p) > 220 for p in pixels(472, y+4, 8, 8))):
            return False
        return None

    # Never rely on a generic bright rectangle or a title alone.
    if any(min(p) < 225 for x, y in ((462, 264), (1378, 264), (720, 518), (1032, 821))
           for p in pixels(x, y, 12, 4)):
        return None
    if not all(330 <= sum(max(p) < 174 for p in pixels(494, y, 191, 19)) <= 1000
               for y in (270, 305)):
        return None
    if not 40 <= sum(b-r > 60 and b > 130 for r, g, b in pixels(466, 810, 73, 19)) <= 365:
        return None
    ok = list(pixels(1284, 807, 112, 28))
    if (sum(r >= 218 and 154 <= g < 231 and b < 80 for r, g, b in ok) < 2690
            or not 25 <= sum(max(p) < 150 for p in pixels(1324, 811, 32, 20)) <= 195):
        return None
    options = option(272), option(307)
    return None if None in options else options


class FirstRun:
    """Act only on two independently captured frames after the preceding release."""

    def __init__(self, start):
        self.start = start
        self.after = start
        self.pending = None
        self.first = None
        self.report = dict(presses=[], seen=[], dismissed=False)

    def observe(self, job, frame, sample):
        if self.pending is not None or sample.start < self.after or sample.finish <= sample.start:
            raise ValueError("unconsumed gesture or stale browser capture")
        self.after = sample.finish
        if "exit" in job or "failure" in job or "mount_ms" not in job:
            self.first = None
            return None
        actual = choices(frame)
        index = len(self.report["presses"])
        if index == 3:
            if actual is not None:
                self.first = None
                self.report["dismissed"] = False
            elif self.first is None:
                self.first = sample
            elif not self.report["dismissed"]:
                self.report.update(dismissed=True, changed_ns=self.first.finish-self.start,
                                   confirmed_ns=sample.finish-self.start)
            return None
        if actual != STATES[index]:
            self.first = None
            return None
        if self.first is None:
            self.first = sample
            return None
        self.report["seen"].append(dict(default=actual[0], statistics=actual[1],
                                        first_ns=self.first.finish-self.start,
                                        confirmed_ns=sample.finish-self.start))
        self.pending = ACTIONS[index]
        self.first = None
        return self.pending

    def press(self, qmp, name, capture):
        index = len(self.report["presses"])
        if index >= len(ACTIONS) or name != ACTIONS[index] or self.pending != name:
            raise ValueError("unexpected browser gesture")
        self.pending = None
        move_pointer(qmp, *POINTS[index])

        def button(down):
            stamp = time.monotonic_ns()
            qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="left", down=down))])
            return stamp

        down = button(True)
        try:
            time.sleep(.15)
            capture(name)
        finally:
            up = button(False)
        if down < self.after or up <= down:
            raise ValueError("invalid browser gesture time")
        self.after = up
        self.report["presses"].append(dict(action=name, down_ns=down-self.start, up_ns=up-self.start))
        move_pointer(qmp, 1540, 840)

    def result(self, job):
        if "exit" in job or "failure" in job:
            return "browser_exited"
        if len(self.report["presses"]) == 3 and self.report["dismissed"]:
            return "first_run_dismissed"
        return "first_run_unconfirmed"
