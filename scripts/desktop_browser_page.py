"""Offline navigation on the pinned Yandex desktop through its address field."""
import hashlib
import re
import time

import desktop_browser_typing as key_replay
import frame_timing
from gui_fixture import move_pointer


# Percent-escape spaces inside the data URL. No external references or script.
URL = ("data:text/html,%3cbody%20bgcolor=teal%3e%3cpre%20style=background:gold;"
       "width:6em;height:2em;margin:0;font-size:56px%3eORBITA")
KEYS = {":": ("shift", "semicolon"), "/": ("slash",), ",": ("comma",),
        "%": ("shift", "5"), "=": ("equal",), ";": ("semicolon",), "-": ("minus",)}
ACTIONS = ("address", "focus", "navigate")
# The title in the middle and domain badge at the left can both say
# browser.yandex.ru. Pin both crops on the original 908, 936 and 968
# frames. Clicking the badge instead can initiate a fresh page load.
ADDRESS = (907, 313)
ADDRESS_SHA256 = "7d1932668c0dca1b9c497832f86ae6075a424f83b3d1fedb6c211958691aa1ac"
CENTER_SHA256 = "4e3b1c0aa145274af2517e0ef8a86dba3c27dda10b9025d89f139bf8399da059"
W, H = 1920, 1080
TEAL, GOLD = bytes((0, 128, 128)), bytes((255, 215, 0))


# The rounded grey badge and separate title in 968 were unchanged
# through all 124 characters. They can never authorize typing or Enter.
BADGE_SHA256 = "2d65cb6aa44168afb120bd3ede567e61bb625d8f19bf2410e9bc8cea5d282f56"
BADGE_CENTER_SHA256 = "4d0fdad0a79a14bdd2dcb3930b30a5f21b751af2e82fbe6318072600471567aa"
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
READ_TAG = "usb-first-read:"
READ_ROW = re.compile(re.escape(READ_TAG) + r" pid=([1-9][0-9]{0,9}) focused=([01])")
PROGRESS_TAG = "usb-strokes:"
PROGRESS_ROW = re.compile(
    r"usb-strokes: pid=([1-9][0-9]{0,9}) events=([1-9][0-9]{0,2}) delivered=(0|[1-9][0-9]{0,2})"
    r"(?: previous=([0-3]) focused=([01]) committed=([01]))?")
STAGES = (None, "queued", "sent", "drained")


def delivery(before, after, job):
    """Check one optional first read and ordered counts for the same owner."""
    first = keyboard(before, after, job)
    first_read = None
    if PROGRESS_TAG in before or READ_TAG in before:
        raise ValueError("unexpected earlier keyboard counts")
    rows = []
    seen = sent = 0
    started = False
    for line in after[len(before):].splitlines(keepends=True):
        if line.startswith(KEY_TAG):
            started = True
            seen, sent = 1, first["delivered"]
        if READ_TAG in line:
            match = READ_ROW.fullmatch(line.removesuffix("\n").removesuffix("\r"))
            if (not started or not sent or first_read is not None or rows
                    or not match or not line.endswith("\n") or int(match[1]) != job["pid"]):
                raise ValueError("invalid first keyboard read")
            first_read = dict(state="drained", focused=bool(int(match[2])))
            continue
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
        if first_read and not rows:
            prior = row.get("previous")
            if ("previous" not in row or prior and
                    (prior["state"] != "drained" or prior["focused"] != first_read["focused"])):
                raise ValueError("inconsistent first keyboard read")
        rows.append(row)
        seen, sent = total, delivered
    return dict(keyboard=first, keyboard_first_read=first_read, keyboard_progress=rows)


def progress(before, after, job):
    """Verify counts for this owner. They cannot prove text or navigation."""
    return delivery(before, after, job)["keyboard_progress"]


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


def _center_digest(frame):
    return hashlib.sha256(b"".join(_pixels(_rgb(frame), 845, 303, 133, 19))).hexdigest()


def original(frame):
    """Require the known address AND the exact target of the single click."""
    return (browser(frame) and _address_digest(frame) == ADDRESS_SHA256
            and _center_digest(frame) == CENTER_SHA256)


def _editing(frame):
    return (_chrome(_rgb(frame))
            and _address_digest(frame) not in (ADDRESS_SHA256, BADGE_SHA256)
            and _center_digest(frame) not in (CENTER_SHA256, BADGE_CENTER_SHA256))


def _long_selection(frame):
    """Recognize the browser's selected URL extending past the center title."""
    # The full URL can fill the old 390px probe, including its right edge.
    # Require selection paint at both ends, light text cutouts in between
    # and the solid upper and lower margins. A solid bar is not an address.
    fill = bytes((51, 144, 255))
    rgb = frame[2]
    counts = []
    for y in range(300, 326):
        row = list(_pixels(rgb, 638, y, 600, 1))
        if fill not in row[:36] or fill not in row[445:]:
            counts.append(0)
        else:
            counts.append(row.count(fill))
    for top, painted in enumerate(counts):
        if painted < 445:
            continue
        for end in range(top + 11, min(top + 21, len(counts))):
            middle = counts[top + 1:end]
            if (counts[end] >= 445 and min(middle) >= 32
                    and sum(n < 310 for n in middle) >= 4):
                return True
    return False


def focused(frame):
    """Require selection after the separate badge and title have disappeared."""
    if not _editing(frame):
        return False
    # Exclude the app icon and the Alice badge. A cursor alone cannot
    # produce multiple long rows of highlighted address text.
    rows = 0
    for y in range(294, 333):
        line = [max(p)-min(p) >= 16 or max(p) <= 205
                for p in _pixels(frame[2], 603, y, 390, 1)]
        rows = rows+1 if 84 <= sum(line) <= 345 and sum(line[72:127]) >= 38 else 0
        if rows >= 7:
            return True
    return _long_selection(frame)


def _address_after_click(frame):
    # Never click again. If the display still has the known badge and
    # title, use the browser's location shortcut rather than Select All.
    if original(frame):
        return "original"
    if (_chrome(_rgb(frame)) and _address_digest(frame) == BADGE_SHA256
            and _center_digest(frame) == BADGE_CENTER_SHA256):
        return "badge"
    return "selected" if focused(frame) else None


def _typed(frame):
    """An edited address spans the field, beyond the old badge and title."""
    return (_editing(frame) and not focused(frame)
            and _ink(frame[2], 618, 298, 539, 31) >= 460
            and all(_ink(frame[2], x, 298, 110, 31) >= 60 for x in (656, 844, 1032)))


def _click(qmp, target, *, measure=False):
    move_pointer(qmp, *target)

    def button(down):
        qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="left", down=down))])

    button(True)
    try:
        time.sleep(.15)
    finally:
        # Bracket the actual QMP release, excluding pointer travel and
        # the deliberate button hold from the second latency estimate.
        release = time.monotonic_ns() if measure else None
        button(False)
    move_pointer(qmp, 1540, 840, delay=0 if measure else .15)
    return release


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


def _glyphs(ink):
    # The browser may use a proportional fallback font. Neighbouring
    # capitals such as T and A can overlap in x without touching.
    remaining = set(ink)
    glyphs = []
    while remaining:
        if len(glyphs) == 6:
            return []
        glyph = {remaining.pop()}
        todo = list(glyph)
        while todo:
            x, y = todo.pop()
            for i in range(x-1, x+2):
                for j in range(y-1, y+2):
                    cell = i, j
                    if cell in remaining:
                        remaining.remove(cell)
                        glyph.add(cell)
                        todo.append(cell)
        glyphs.append(glyph)
    return sorted(glyphs, key=min)


def _word(ink, em):
    if not ink or len(ink) < em*em*.32 or len(ink) > em*em*1.8:
        return False
    advance = (max(x for x, _ in ink)+2)/6
    if not .54*em <= advance <= .67*em:
        return False
    # O, R, B, I, T, A have distinct closed areas. Reject a generic line,
    # a blank rectangle and arbitrary character counts.
    glyphs = _glyphs(ink)
    if len(glyphs) != 6:
        return False
    heights = []
    for i, expected in enumerate((1, 1, 2, 0, 0, 1)):
        glyph = glyphs[i]
        xs, ys = zip(*glyph)
        x0, y0 = min(xs), min(ys)
        w, h = max(xs)-x0+1, max(ys)-y0+1
        if not (.06*em <= w <= .78*em and .49*em <= h <= .87*em and y0 < .5*em):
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


def _key(qmp, *codes, fast=False):
    # send-key can leave delayed releases and later presses in QEMU's
    # timer queue. Always issue both edges, even for the fast trial.
    def keys(down):
        qmp.call("input-send-event", events=[
            dict(type="key", data=dict(down=down, key=dict(type="qcode", data=code)))
            for code in (codes if down else reversed(codes))])

    keys(True)
    try:
        time.sleep(key_replay.HOLD_MS / 1000 if fast else .055)
    finally:
        keys(False)
    time.sleep(key_replay.GAP_MS / 1000 if fast else .105)


class Page:
    """Require two fresh observations at every transition and use each gesture once."""

    actions = ACTIONS
    url = URL

    def __init__(self, start, *, ready=None, fast_typing=False):
        self.ready = ready
        self.replay = key_replay.Replay(start) if fast_typing else None
        self.start = self.after = start
        self.owner = self.first = self.pending = self.missing = None
        self.report = dict(rendered=False, presses=[], seen=[], characters=len(self.url),
                           url_sha256=hashlib.sha256(self.url.encode("ascii")).hexdigest())

    def detect(self, step, frame):
        return (original, _address_after_click, focused, rendered)[step](frame)

    def confirm(self, step, actual, first, sample):
        if step == len(self.actions):
            self.report.update(rendered=True, panel=list(actual), text="ORBITA",
                               page=frame_timing.bounds(self.start, self.missing, first),
                               confirmed_ns=sample.finish-self.start)
            return True
        return False

    def observe(self, job, frame, sample):
        if self.pending is not None or sample.start < self.after or sample.finish <= sample.start:
            raise ValueError("stale page capture or outstanding gesture")
        self.after = sample.finish
        if "exit" in job or "failure" in job or "window_stop" in job or "mount_ms" not in job:
            self.first = None
            return None
        pid = job.get("pid")
        if type(pid) is not int or pid <= 0 or self.owner not in (None, pid):
            raise ValueError("browser owner changed")
        self.owner = pid
        step = len(self.report["presses"])
        actual = self.detect(step, frame)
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
        if self.confirm(step, actual, first, sample):
            return None
        if self.actions[step] == "focus":
            self.shortcut = "a" if actual == "selected" else "l"
        self.pending = self.actions[step]
        return self.pending

    def _block(self, reason, when):
        self.report.update(input_blocked=True, blocked_ns=when-self.start)
        if self.replay:
            self.replay.stopped = reason

    def press(self, qmp, name, capture, *, current_job=None):
        index = len(self.report["presses"])
        if index >= len(self.actions) or name != self.actions[index] or self.pending != name:
            raise ValueError("unexpected browser navigation gesture")
        if name == "activate":
            if not callable(current_job):
                raise ValueError("missing live browser owner")
            live = current_job()
            if (live.get("pid") != self.owner or "mount_ms" not in live
                    or any(k in live for k in ("exit", "failure", "window_stop"))):
                raise ValueError("browser no longer active")
        self.pending = "sent"  # A failed or interrupted gesture must not be retried.
        if name == "activate" and self.replay and self.ready(self.owner, len(self.url) + 2) is not True:
            self._block("enter_unconfirmed", time.monotonic_ns())
            return
        start = time.monotonic_ns()
        anchor = start
        if start < self.after:
            raise ValueError("invalid page input time")
        if name == "address":
            self.report["address_target"] = "center"
            _click(qmp, ADDRESS)
        elif name == "focus":
            self.report["focus_shortcut"] = "Ctrl+" + self.shortcut.upper()
            _key(qmp, "ctrl", self.shortcut)
        elif name == "activate":
            anchor = _click(qmp, self.target, measure=True)
            if type(anchor) is not int or anchor < start:
                raise ValueError("invalid button release")
            self.report["release_ns"] = anchor-self.start
        else:
            marks = {len(self.url)*n//4 for n in (1, 2, 3)}
            self.report["progress_ns"] = []
            last = start
            if self.replay and (not callable(self.ready) or self.ready(self.owner, 1) is not True):
                self._block("focus_unconfirmed", time.monotonic_ns())
                return
            for index, c in enumerate(self.url, 1):
                codes = ("shift", c.lower()) if "A" <= c <= "Z" else KEYS.get(c, (c,))
                if self.replay:
                    # Check the owner at the start of each run between screenshots.
                    if (index == 1 or index - 1 in marks) and not key_replay.live(current_job, self.owner):
                        self._block("owner_changed", time.monotonic_ns())
                        return
                    before = time.monotonic_ns()
                    if before < last:
                        raise ValueError("stale rapid typing sample")
                    _key(qmp, *codes, fast=True)
                    end = time.monotonic_ns()
                    self.replay.record(before, end, len(codes))
                    last = end
                else:
                    _key(qmp, *codes)
                if index in marks:
                    _, sample = capture(None)
                    if sample.start < last or sample.finish <= sample.start:
                        raise ValueError("stale typing progress capture")
                    last = sample.finish
                    self.report["progress_ns"].append(last-self.start)
            # One shortcut and one stroke per character. Confirm the
            # current owner before both pictures and again before Enter.
            wanted = 1 + len(self.url)
            complete = self.ready is not None and self.ready(self.owner, wanted) is True
            self.report["delivery_confirmed"] = complete
            for label in ("typed", None):
                if label is None:
                    time.sleep(.16)
                typed, sample = capture(label)
                if sample.start < last or sample.finish <= sample.start:
                    raise ValueError("stale typed address capture")
                last = sample.finish
                if not _typed(typed):
                    # Preserve the recording and numeric reports. Never send
                    # Enter on a remaining selection or an unconfirmed field.
                    self._block("address_unconfirmed", last)
                    return
            if not complete or self.ready(self.owner, wanted) is not True:
                self.report["delivery_confirmed"] = False
                self._block("delivery_unconfirmed", last)
                return
            self.report["typed_ns"] = sample.finish-self.start
            anchor = time.monotonic_ns()
            if anchor < sample.finish:
                raise ValueError("stale typed address")
            self.report["enter_ns"] = anchor-self.start
            _key(qmp, "ret")
        shot, sample = capture(name)
        if sample.start <= anchor or sample.finish <= sample.start:
            raise ValueError("stale post-input capture")
        self.pending = None
        self.missing = None
        self.report["presses"].append(dict(action=name, start_ns=start-self.start,
                                           capture_ns=sample.finish-self.start))
        if name == "activate":
            # Consume the labelled screenshot as the first observation
            # only. The next independent live frame must still confirm it.
            self.after = anchor
            self.observe(current_job(), shot, sample)
        else:
            self.after = sample.finish

    def result(self, job):
        if "exit" in job or "failure" in job or "window_stop" in job:
            return "browser_exited"
        if (self.report["rendered"] and job.get("pid") == self.owner
                and "mount_ms" in job and len(self.report["presses"]) == len(self.actions)):
            return "offline_page_rendered"
        if self.report.get("input_blocked"):
            return "address_input_unconfirmed"
        return "offline_page_unconfirmed"
