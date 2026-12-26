"""Native QMP interaction checks for two read-only browser scenarios.

Frames are ordinary PPM triplets from gui-smoke. Detect controls by their
own color bands before sending input. Only the in-page field is targeted.
The query is not submitted. Do not activate sign-in, package links or downloads.
"""
from pathlib import Path
import time

CRATES = "https://crates.io/"
PYPI = "https://pypi.org/project/requests/"


def viewport(frame):
    if frame[:2] == (480, 1040):
        return 0, 48, 480, 868
    if frame[:2] == (1920, 1080):
        return 482, 314, 900, 524
    raise ValueError("unexpected guest viewport")


def pixel(frame, x, y):
    i = 3 * (y * frame[0] + x)
    return frame[2][i:i+3]


def search_line(frame):
    """Locate the amber submit button, then point to its neighboring input."""
    x, y, w, _ = viewport(frame)
    lines = []
    end = x + w - (24 if w == 480 else (w - 600)//2)
    for row in range(y + 130, y + 336):
        band = frame[2][3*(row*frame[0] + end - 44):3*(row*frame[0] + end - 4)]
        if band.count(b"\xff\xc9\x33") >= 20:
            lines.append(row)
    if not 26 <= len(lines) <= 53 or lines[-1] - lines[0] > 56:
        raise ValueError("no crates.io search control")
    cy = (lines[0] + lines[-1]) // 2
    # The strip immediately to the left of the button is blank in both
    # the short and long placeholders. Reject a dark loading surface.
    paper = pixel(frame, end - 80, cy)
    if paper not in (b"\x31\x30\x30", b"\xff\xff\xff"):
        raise ValueError("crates.io input background missing")
    return (x + w//2, cy), (2*x+w-end + 8, cy - 10, x + w//2 - 16, cy + 11)


def pypi_line(frame, files):
    """Locate the selected underline without matching a blue masthead."""
    x, y, w, _ = viewport(frame)
    mobile = w == 480
    target = ((50, 407 + (118 if files else 0), 380) if mobile else
              (190 if files else 50, 370, 84))
    ox, oy, length = target
    for row in range(y + oy - 18, y + oy + 19):
        # On a mouse hover the link tooltip casts a soft shadow across
        # the neutral strip. Keep the full continuous blue rule below.
        paper = pixel(frame, x + ox, row - 5)
        if min(paper) < 215 or max(paper) > 241 or max(paper) - min(paper) > 3:
            continue
        below = pixel(frame, x + ox, row + 5)
        if below[0] < 160 or max(below) - min(below) > 10:
            continue
        i = 3 * (frame[0]*row + x + ox)
        band = frame[2][i:i + length*3]
        if all(r < 42 and 102 <= g <= 142 and 162 <= b <= 194
               for r, g, b in zip(band[0::6], band[1::6], band[2::6])):
            return row
    return None


def controls_visible(url, frame):
    """The first script publication may precede rendering of a client route."""
    if url == CRATES:
        try:
            search_line(frame)
        except ValueError:
            return False
        return True
    if url == PYPI:
        return (pypi_line(frame, False) is not None and pypi_line(frame, True) is None
                and frame[2].count(b"\x00\x6d\xad") >= 6000)
    return False


def complete(elapsed, timeout, scripts_stop, wait_controls, visible):
    """Wait for both the JS handoff and paint, bounded by --seconds."""
    if elapsed >= timeout:
        return True
    if scripts_stop is None or elapsed < scripts_stop:
        return False
    # Avoid typing into a control that has just replaced a loading screen.
    return not wait_controls or visible is not None and elapsed >= visible + 1


def delta(before, after, box):
    if before[:2] != after[:2]:
        raise ValueError("guest viewport changed during interaction")
    left, top, right, bottom = box
    count = 0
    for y in range(top, bottom):
        i = 3 * (y * before[0] + left) + 1
        end = i + 3*(right - left)
        count += sum(abs(a-b) > 22 for a, b in zip(before[2][i:end:3], after[2][i:end:3]))
    return count


def probe(url, out: Path, snap, tap, key, *, archive=None):
    """Keep the guest's actual frames and fail on a missing state change."""
    def wait(name, ready, *, project=False):
        next_home = 0
        until = time.monotonic() + (52 if archive else 24)
        path = out / f"online-{name}.ppm"
        while time.monotonic() < until:
            time.sleep(.35)
            frame = snap(path)
            # A fragment link can scroll to the newly activated section.
            # Return to the page top before testing the selected underline.
            if project and frame[2].count(b"\x00\x6d\xad") < 6000:
                if time.monotonic() >= next_home:
                    key("home")
                    next_home = time.monotonic() + 1.5
                continue
            if ready(frame):
                return frame
        raise RuntimeError(f"browser action {name} did not update its target")

    before = snap(out/"online-before-action.ppm")
    x, y, w, _ = viewport(before)
    if url == CRATES:
        point, box = search_line(before)
        tap(*point)
        for c in "serde":
            key(c)
        typed = wait("query", lambda frame: delta(before, frame, box) >= 75)
        changed = delta(before, typed, box)
        key("ctrl", "a")
        key("backspace")
        restored = wait("query-cleared", lambda frame: delta(before, frame, box) * 2 < changed)
        return dict(action="search-edit", changed=changed,
                    remaining=delta(before, restored, box), point=point)
    if url != PYPI:
        raise ValueError("unsupported interaction URL")
    line = pypi_line(before, False)
    if not controls_visible(url, before):
        raise RuntimeError("PyPI description tab not selected")
    mobile = w == 480
    point = (x + 106, line + 90) if mobile else (x + 233, line - 26)
    panel = (x+24, y+655, x+456, y+802) if mobile else (x+54, y+396, x+790, y+498)
    tap(*point)
    opened = wait("files", lambda frame: pypi_line(frame, True) is not None
                  and pypi_line(frame, False) is None and delta(before, frame, panel) > 250,
                  project=True)
    if archive is not None:
        return archive()
    # Warehouse pushes a history entry and focuses the selected section.
    # Its late scroll can put an archive link under the original tab, so
    # never click the old coordinates a second time. Use the native Back
    # command, which also exercises popstate and viewport restoration.
    if mobile:
        # The permanent toolbar sits outside the scrollable page. A touch
        # on the actual Back button does not assume a physical keyboard.
        tap(43, 955)
    else:
        key("alt", "left")
    closed = wait("description", lambda frame: pypi_line(frame, False) is not None
                  and pypi_line(frame, True) is None and delta(opened, frame, panel) > 250,
                  project=True)
    return dict(action="project-tabs", opened=delta(before, opened, panel),
                restored=delta(opened, closed, panel), point=point)
