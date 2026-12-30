"""Offline, visual checks for the original pinned Discord Setup window at 1920x1080.

A Wayland mount, a running parent or a generic changed rectangle cannot
satisfy this test. Send gestures only to the observed paused installer.
"""
import time

import frame_timing
from gui_fixture import move_pointer


SLATE = bytes((40, 43, 48))
CANCEL = bytes((60, 63, 70))
RETRY = bytes((88, 101, 242))


def paused(frame):
    """Locate adjacent 102×32 buttons in the actual client area, including both labels."""
    w, h, rgb = frame
    if (w, h) != (1920, 1080) or len(rgb) != 3*w*h:
        raise ValueError("invalid setup capture")
    # The right-hand control has uninterrupted fill on either side of
    # its label. Locate the left edge using the gap between the buttons.
    needle = SLATE*10 + RETRY*90
    stride = 3*w

    def row(y, x, n):
        i = y*stride + 3*x
        return rgb[i:i+3*n]

    def ink(cx, cy, dx, dy, width, height):
        result = 0
        for y in range(cy+dy, cy+dy+height):
            pixels = row(y, cx+dx, width)
            result += sum(min(pixels[i:i+3]) >= 126 for i in range(0, len(pixels), 3))
        return result

    checked = set()
    for y in range(580, 821):
        start = y*stride + 3*670
        pos = rgb.find(needle, start, y*stride + 3*1320)
        if pos < 0 or pos % 3:
            continue
        cx = (pos % stride)//3 + 4
        if not 680 <= cx <= 1200:
            continue
        # Count rows at an unlabelled, unrounded interior column.
        top = y
        while y-top < 33 and row(top-1, cx+14, 1) == RETRY:
            top -= 1
        cy = top+16
        if (cx, cy) in checked:
            continue
        checked.add((cx, cy))
        if (row(top-1, cx+14, 1) != SLATE or row(top+32, cx+14, 1) != SLATE
                or any(row(yy, cx-105, 96) != CANCEL*96 or row(yy, cx+9, 96) != RETRY*96
                       or row(yy, cx-6, 12) != SLATE*12 for yy in (top+5, top+26))):
            continue
        if any(row(cy+dy, cx+dx, 24) != SLATE*24 for dx, dy in
               ((-440, -230), (405, -230), (-440, 80), (405, 80))):
            continue
        boxes = [(-48, -333, 96, 20, 120, 460), (-42, -256, 84, 60, 1800, 3200),
                 (-75, -132, 150, 24, 250, 650), (-160, -98, 320, 34, 690, 1500),
                 (-84, -10, 55, 20, 40, 250), (28, -10, 55, 20, 40, 240)]
        if all(low <= ink(cx, cy, x, y, width, height) <= high for x, y, width, height, low, high in boxes):
            return cx, cy
    return None


def returned(selected, frame, center):
    """Ignore the cursor and panel. Require the original Files content behind the client."""
    if frame[:2] != (1920, 1080) or selected[:2] != frame[:2] or paused(frame) is not None:
        return False
    x, y = center
    for j in range(y-300, y-100, 3):
        pos = (j*1920 + x-110)*3
        if frame[2][pos:pos+660] != selected[2][pos:pos+660]:
            return False
    return True


class Setup:
    """Two agreeing screenshots before either action. Never issue a second click on failure."""

    def __init__(self, selected, start):
        self.selected = selected
        self.start = start
        self.center = None
        self.previous = None
        self.first = None
        self.missing = None
        self.report = dict(presses=[], returned=False)

    def observe(self, job, frame, sample):
        presses = self.report["presses"]
        if "exit" in job:
            if (len(presses) == 2 and sample.start >= self.start + presses[-1]["up_ns"]
                    and returned(self.selected, frame, self.center)):
                self.report.update(returned=True, return_upper_ns=sample.finish-self.start)
            return None
        if len(presses) >= 2 or "mount_ms" not in job:
            return None
        pos = paused(frame)
        if pos is None:
            if not presses:
                self.missing = sample
            self.previous = self.first = None
            return None
        if self.center is not None and self.center != pos:
            raise ValueError("setup window moved between gestures")
        if pos != self.previous:
            self.first = sample
            self.previous = pos
            return None
        self.center = pos
        self.previous = None
        if not presses:
            self.report.update(paused=frame_timing.bounds(self.start, self.missing, self.first),
                               confirmed_ns=sample.finish-self.start)
            return "retry"
        if self.first.start < self.start + presses[0]["up_ns"]:
            raise ValueError("stale installer frame after retry")
        self.report.update(retry_seen_ns=self.first.start-self.start,
                           retry_confirmed_ns=sample.finish-self.start)
        return "cancel"

    def press(self, qmp, name, capture):
        presses = self.report["presses"]
        if not self.center or len(presses) >= 2 or name != ("retry", "cancel")[len(presses)]:
            raise ValueError("unexpected setup gesture")
        x, y = self.center
        move_pointer(qmp, x + (57 if name == "retry" else -57), y)

        def button(down):
            stamp = time.monotonic_ns()
            qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="left", down=down))])
            return stamp

        down = button(True)
        try:
            time.sleep(.15)
            if capture is not None:
                capture(name)
        finally:
            up = button(False)
        presses.append(dict(action=name, down_ns=down-self.start, up_ns=up-self.start))
        move_pointer(qmp, 1540, 840)

    def observed_cancel(self, job):
        """Confirm only the offline gesture sequence and the pinned vendor exit pair."""
        r = self.report
        if (not r["returned"] or not self.center or "mount_ms" not in job or "failure" in job
                or job.get("exit") != 2 or [p["action"] for p in r["presses"]] != ["retry", "cancel"]):
            return False
        # wait4 delivered a normal exit of 130, not a death from signal 2.
        # Keep the launcher's own exit_group(2) in the exported receipt.
        expected = dict(error=0, children=0, protocol=0, exit_call=231, reaped=1,
                        api=1, copied=1, exec=1, status=130 << 8, child_exit=130)
        if job.get("wait") != expected:
            return False
        retry, cancel = r["presses"]
        return (0 < r["paused"]["upper_ns"] <= r["confirmed_ns"] <= retry["down_ns"]
                < retry["up_ns"] <= r.get("retry_seen_ns", 0) < r.get("retry_confirmed_ns", 0)
                <= cancel["down_ns"] < cancel["up_ns"] < r["return_upper_ns"])

    def result(self, job):
        if self.observed_cancel(job):
            return "installer_cancel_observed"
        if self.report["returned"] and job.get("exit") == 0 and "failure" not in job:
            return "installer_cancelled"
        if "exit" in job:
            return "installer_exited" if self.center else "exited"
        return "installer_unconfirmed"
