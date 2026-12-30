"""Offline navigation on the pinned Yandex desktop through its address field."""
import hashlib
import re
import time

import frame_timing
from gui_fixture import move_pointer


# Percent-escape spaces inside the data URL. No external references or script.
URL = ("data:text/html,%3cbody%20bgcolor=teal%3e%3cpre%20style=background:gold;"
       "width:6em;height:2em;margin:0;font-size:56px%3eORBITA")
KEYS = {":": ("shift", "semicolon"), "/": ("slash",), ",": ("comma",),
        "%": ("shift", "5"), "=": ("equal",), ";": ("semicolon",), "-": ("minus",)}
ACTIONS = ("address", "focus", "navigate")
# Exact browser.yandex.ru text crop shared by the original 829 and 835 captures.
# A different initial address, window position or scale disables pointer input.
ADDRESS = (702, 313)
ADDRESS_SHA256 = "7d1932668c0dca1b9c497832f86ae6075a424f83b3d1fedb6c211958691aa1ac"
W, H = 1920, 1080
TEAL, GOLD = bytes((0, 128, 128)), bytes((255, 215, 0))


# The inactive selection in the verified browser renders grey on grey.
# Match only the observed selected *text*, not all grey pixels in a toolbar.
SELECTED_SHA256 = "2d65cb6aa44168afb120bd3ede567e61bb625d8f19bf2410e9bc8cea5d282f56"
KEY_TAG = "usb-key:"
KEY_NAMES = ("pid", "queued", "shown", "receivers", "delivered", "frames", "parked", "protocol")
KEY_ROW = re.compile(re.escape(KEY_TAG) + "".join(
    rf" {key}=(0|[1-9][0-9]{{0,19}})" for key in KEY_NAMES))


def keyboard(before, after, job):
    """Read a single authenticated handoff after launch. Missing is inconclusive."""
    if not after.startswith(before) or KEY_TAG in before:
        raise ValueError("unexpected earlier keyboard receipt")
    tail = after[len(before):]
    if KEY_TAG not in tail:
        return None
    records = [row for row in tail.split("\n") if KEY_TAG in row]
    if len(records) != 1 or not tail.endswith("\n") and KEY_TAG in tail.rsplit("\n", 1)[-1]:
        raise ValueError("duplicate or incomplete keyboard receipt")
    match = KEY_ROW.fullmatch(records[0].removesuffix("\r"))
    if not match:
        raise ValueError("malformed keyboard receipt")
    fields = dict(zip(KEY_NAMES, map(int, match.groups()), strict=True))
    if (type(job.get("pid")) is not int or fields["pid"] != job["pid"]
            or "mount_ms" not in job or not 0 < fields["pid"] < 1 << 32
            or not 1 <= fields["queued"] <= 31 or not 1 <= fields["frames"] < 1 << 64
            or fields["protocol"] >= 1 << 64 or fields["parked"] > 1
            or not fields["delivered"] <= fields["receivers"] <= fields["shown"] <= 1):
        raise ValueError("inconsistent keyboard receipt")
    return fields


COUNTS = (2, 4, 8, 16, 32, 64, 124, 125, 126, 128)
PROGRESS_TAG = "usb-strokes:"
PROGRESS_ROW = re.compile(
    r"usb-strokes: pid=([1-9][0-9]{0,9}) events=([1-9][0-9]{0,2}) delivered=(0|[1-9][0-9]{0,2})"
    r"(?: previous=([0-3]) focused=([01]) committed=([01]))?")
STAGES = (None, "queued", "sent", "drained")


def progress(before, after, job):
    """Verify counts for this owner. They cannot prove text or navigation."""
    first = keyboard(before, after, job)
    if PROGRESS_TAG in before:
        raise ValueError("unexpected earlier keyboard counts")
    rows = []
    seen = sent = 0
    started = False
    for line in after[len(before):].splitlines(keepends=True):
        if line.startswith(KEY_TAG):
            started = True
            seen, sent = 1, first["delivered"]
        if PROGRESS_TAG not in line:
            continue
        match = PROGRESS_ROW.fullmatch(line.removesuffix("\n").removesuffix("\r"))
        if not started or not match or not line.endswith("\n") or len(rows) >= len(COUNTS):
            raise ValueError("invalid keyboard count row")
        pid, total, delivered = map(int, match.groups()[:3])
        if (pid != job["pid"] or total != COUNTS[len(rows)]
                or not 0 <= delivered - sent <= total - seen):
            raise ValueError("inconsistent keyboard counts")
        row = dict(events=total, delivered=delivered)
        # Accept old runs without inspection, never a mix within one boot.
        if rows and ("previous" in rows[0]) != (match[4] is not None):
            raise ValueError("inconsistent keyboard progress format")
        if match[4] is not None:
            previous, focused, committed = map(int, match.groups()[3:])
            if ((not previous and focused) or (committed and previous != 3)
                    or previous and (delivered < 2 or delivered - sent < min(2, total - seen))):
                raise ValueError("inconsistent previous keyboard delivery")
            row["previous"] = (dict(state=STAGES[previous], focused=bool(focused),
                                    committed=bool(committed)) if previous else None)
        rows.append(row)
        seen, sent = total, delivered
    return rows


def _rgb(frame):
    w, h, rgb = frame
    if (w, h) != (W, H) or len(rgb) != 3*W*H:
        raise ValueError("invalid Yandex capture")
    return rgb


def _pixels(rgb, x, y, width, height):
    for j in range(y, y+height):
        p = (W*j+x)*3
        for i in range(p, p+3*width, 3):
            yield rgb[i:i+3]


def _ink(rgb, *box):
    return sum(max(p) < 176 for p in _pixels(rgb, *box))


def _chrome(rgb):
    # Orbita title and dark side gutters, the active tab, its close
    # control and the separate tab strip of the 900x563 browser surface.
    return (150 <= sum(min(p) > 238 for p in _pixels(rgb, 494, 215, 202, 24)) <= 540
            and all(max(p) < 54 for x in (466, 1396)
                    for p in _pixels(rgb, x, 332, 2, 460))
            and sum(min(p) > 235 for p in _pixels(rgb, 547, 261, 186, 29)) > 3100
            and 8 <= _ink(rgb, 708, 267, 19, 16) <= 65
            and sum(b > r+44 and g > r+23 for r, g, b in
                    _pixels(rgb, 790, 263, 300, 12)) > 3100)


def browser(frame):
    """Require the Yandex icon, current address, Alice control and download glyph."""
    rgb = _rgb(frame)
    return (_chrome(rgb) and 48 <= _ink(rgb, 534, 301, 27, 24) <= 165
            and 110 <= _ink(rgb, 640, 301, 135, 21) <= 420
            and 100 <= sum(r > 222 and 45 < g < 150 and 98 < b < 200 for r, g, b in
                           _pixels(rgb, 1216, 302, 23, 23)) <= 260
            and 170 <= _ink(rgb, 1240, 301, 77, 23) <= 480
            and 22 <= _ink(rgb, 1349, 300, 22, 24) <= 115
            and all(min(p) > 228 for x, y in ((524, 358), (937, 537), (1248, 720))
                    for p in _pixels(rgb, x, y, 25, 8)))


def _address_digest(frame):
    return hashlib.sha256(b"".join(_pixels(_rgb(frame), 642, 303, 122, 19))).hexdigest()


def original(frame):
    """Only the exact startup address may receive a pointer press."""
    return browser(frame) and _address_digest(frame) == ADDRESS_SHA256


def focused(frame):
    """Require a bounded selection covering the address, including its middle."""
    rgb = _rgb(frame)
    if not _chrome(rgb):
        return False
    if _address_digest(frame) == SELECTED_SHA256:
        return True
    # Exclude the app icon and the Alice badge. A cursor alone cannot
    # produce multiple long rows of highlighted address text.
    rows = 0
    for y in range(294, 333):
        line = [max(p)-min(p) >= 16 or max(p) <= 205
                for p in _pixels(rgb, 603, y, 390, 1)]
        rows = rows+1 if 84 <= sum(line) <= 345 and sum(line[72:127]) >= 38 else 0
        if rows >= 7:
            return True
    return False


def _address_after_click(frame):
    # Some clients select the URL on the first click. A second click would
    # collapse that selection. Only allow Ctrl+A on a stable known state.
    if original(frame):
        return "original"
    return "selected" if focused(frame) else None


def _click_address(qmp):
    move_pointer(qmp, *ADDRESS)

    def button(down):
        qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="left", down=down))])

    button(True)
    try:
        time.sleep(.15)
    finally:
        button(False)
    move_pointer(qmp, 1540, 840)


def _holes(points, width, height):
    """Count enclosed counters in a single high-contrast capital glyph."""
    empty = {(x, y) for y in range(-1, height+1) for x in range(-1, width+1)} - points
    holes = 0
    while empty:
        todo = [empty.pop()]
        size = 0
        edge = False
        while todo:
            x, y = todo.pop()
            size += 1
            edge |= x == -1 or y == -1
            for cell in ((x-1, y), (x+1, y), (x, y-1), (x, y+1)):
                if cell in empty:
                    empty.remove(cell)
                    todo.append(cell)
        if not edge and size >= 4:
            holes += 1
    return holes


def _word(ink, em):
    if not ink or len(ink) < em*em*.32 or len(ink) > em*em*1.8:
        return False
    advance = (max(x for x, _ in ink)+2)/6
    if not .54*em <= advance <= .67*em:
        return False
    # O, R, B, I, T, A have distinct closed areas. Reject a generic line,
    # a blank rectangle and arbitrary character counts.
    heights = []
    for i, expected in enumerate((1, 1, 2, 0, 0, 1)):
        glyph = [(x, y) for x, y in ink if i*advance <= x < (i+1)*advance]
        if not glyph:
            return False
        xs, ys = zip(*glyph)
        x0, y0 = min(xs), min(ys)
        w, h = max(xs)-x0+1, max(ys)-y0+1
        if not (.06*em <= w <= .68*em and .49*em <= h <= .87*em and y0 < .5*em):
            return False
        points = {(x-x0, y-y0) for x, y in glyph}
        if _holes(points, w, h) != expected:
            return False
        heights.append(h)
        if i == 0 and any(x < w*.07 and y < h*.07 for x, y in points):
            return False
        if i == 1 and not any(x > w*.68 and y > h*.82 for x, y in points):
            return False
        if i == 5 and any(.39*w < x < .61*w and y > h*.84 for x, y in points):
            return False
        if i in (3, 4):
            stem = [x for x, y in points if .31*h <= y <= .40*h]
            if not stem or not .31*w < sum(stem)/len(stem) < .69*w:
                return False
            top = sum(y < h*.22 for _, y in points)
            foot = sum(y >= h*.78 for _, y in points)
            if (i == 3 and not .5*foot <= top <= 2*foot) or (i == 4 and top <= 1.5*foot):
                return False
    return max(heights)-min(heights) <= .1*em


def rendered(frame):
    """Return the measured gold panel bounds only after validating the page and text."""
    rgb = _rgb(frame)

    def pixel(x, y):
        i = 3*(W*y+x)
        return rgb[i:i+3]

    if not _chrome(rgb) or pixel(1032, 609) != TEAL:
        return None
    # The left and top offsets are the body's 8 CSS pixel margin. Infer
    # the raster scale from the lower, unlettered part of the gold panel.
    for y in range(363, 564):
        p = (W*y+483)*3
        loc = rgb.find(GOLD*128, p, p+3*160)
        if loc < 0 or loc % 3:
            continue
        x = 483 + (loc-p)//3
        right = x+128
        while right < 1330 and pixel(right, y) == GOLD:
            right += 1
        em = (right-x)/6
        if not 28 <= em <= 114 or abs(x-482-em/7) > 3:
            continue
        # Probe beyond the word, where all rows must reach the same edge.
        mid = right-int(em)
        top = bottom = y
        while top > 330 and pixel(mid, top-1) == GOLD:
            top -= 1
        while bottom < 605 and pixel(mid, bottom) == GOLD:
            bottom += 1
        if abs(bottom-top-2*em) > 4 or abs(top-335-em/7) > 4:
            continue
        if any(pixel(i, j) != TEAL for j in range(340, 816, 13) for i in range(487, 1376, 13)
               if not (x-2 <= i <= right+2 and top-2 <= j <= bottom+2)):
            return None
        ink = []
        for j in range(top+2, bottom-2):
            for i in range(x+2, right-2):
                r, g, b = pixel(i, j)
                if b > 80 or abs(215*r-255*g) > 11500:
                    return None
                if r < 158 and g < 145:
                    ink.append((i-x, j-top))
        if _word(ink, em):
            return (x, top, right-x, bottom-top)
        return None
    return None


def _key(qmp, *codes):
    qmp.call("send-key", keys=[dict(type="qcode", data=c) for c in codes], **{"hold-time": 55})
    time.sleep(.16)


class Page:
    """Require two fresh observations at every transition and use each gesture once."""

    def __init__(self, start):
        self.start = self.after = start
        self.owner = self.first = self.pending = self.missing = None
        self.report = dict(rendered=False, presses=[], seen=[], characters=len(URL),
                           url_sha256=hashlib.sha256(URL.encode("ascii")).hexdigest())

    def observe(self, job, frame, sample):
        if self.pending is not None or sample.start < self.after or sample.finish <= sample.start:
            raise ValueError("stale page capture or outstanding gesture")
        self.after = sample.finish
        if "exit" in job or "failure" in job or "mount_ms" not in job:
            self.first = None
            return None
        pid = job.get("pid")
        if type(pid) is not int or pid <= 0 or self.owner not in (None, pid):
            raise ValueError("browser owner changed")
        self.owner = pid
        step = len(self.report["presses"])
        actual = (original, _address_after_click, focused, rendered)[step](frame)
        if not actual:
            self.first = None
            self.missing = sample
            self.report["rendered"] = False
            return None
        if self.first is None or self.first[0] != actual:
            self.first = actual, sample
            return None
        if self.report["rendered"]:
            return None
        first = self.first[1]
        self.report["seen"].append(dict(first_ns=first.finish-self.start,
                                        confirmed_ns=sample.finish-self.start))
        self.first = None
        if step == len(ACTIONS):
            self.report.update(rendered=True, panel=list(actual), text="ORBITA",
                               page=frame_timing.bounds(self.start, self.missing, first),
                               confirmed_ns=sample.finish-self.start)
            return None
        self.pending = ACTIONS[step]
        return self.pending

    def press(self, qmp, name, capture):
        index = len(self.report["presses"])
        if index >= len(ACTIONS) or name != ACTIONS[index] or self.pending != name:
            raise ValueError("unexpected browser navigation gesture")
        self.pending = "sent"  # A failed or interrupted gesture must not be retried.
        start = time.monotonic_ns()
        anchor = start
        if start < self.after:
            raise ValueError("invalid page input time")
        if name == "address":
            _click_address(qmp)
        elif name == "focus":
            _key(qmp, "ctrl", "a")
        else:
            marks = {len(URL)*n//4 for n in (1, 2, 3)}
            self.report["progress_ns"] = []
            last = start
            for index, c in enumerate(URL, 1):
                _key(qmp, *(("shift", c.lower()) if "A" <= c <= "Z" else KEYS.get(c, (c,))))
                if index in marks:
                    _, sample = capture(None)
                    if sample.start < last or sample.finish <= sample.start:
                        raise ValueError("stale typing progress capture")
                    last = sample.finish
                    self.report["progress_ns"].append(last-self.start)
            typed, sample = capture("typed")
            if sample.start < last or sample.finish <= sample.start:
                raise ValueError("stale typed address capture")
            if (not _chrome(_rgb(typed))
                    or _address_digest(typed) in (ADDRESS_SHA256, SELECTED_SHA256)
                    or _ink(typed[2], 618, 298, 539, 31) < 460):
                # Preserve the film and the numeric owner reports even if
                # the client did not process the input. Never send Enter.
                self.report.update(input_blocked=True, blocked_ns=sample.finish-self.start)
                return
            self.report["typed_ns"] = sample.finish-self.start
            anchor = time.monotonic_ns()
            if anchor < sample.finish:
                raise ValueError("stale typed address")
            self.report["enter_ns"] = anchor-self.start
            _key(qmp, "ret")
        _, sample = capture(name)
        if sample.start <= anchor or sample.finish <= sample.start:
            raise ValueError("stale post-input capture")
        self.after = sample.finish
        self.pending = None
        self.missing = None
        self.report["presses"].append(dict(action=name, start_ns=start-self.start,
                                           capture_ns=sample.finish-self.start))

    def result(self, job):
        if "exit" in job or "failure" in job:
            return "browser_exited"
        if (self.report["rendered"] and job.get("pid") == self.owner
                and "mount_ms" in job and len(self.report["presses"]) == len(ACTIONS)):
            return "offline_page_rendered"
        if self.report.get("input_blocked"):
            return "address_input_unconfirmed"
        return "offline_page_unconfirmed"
