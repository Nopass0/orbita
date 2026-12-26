"""Pin the release and its published sdist hash. No execution or installation.

This scenario uses only guest network traffic. Compare the selected source
link, download shelf, save notification, exact disk bytes and original page.
"""
import hashlib
import time

from web_actions import delta, viewport
from web_timings import REPLY, timings

PROJECT = "https://pypi.org/project/requests/2.34.2/"
SIZE = 142856
SHA256 = "f288924cae4e29463698d6d60bc6a4da69c89185ad1e0bcc4104f584e960b9ed"


def release_link(frame):
    """Require the sdist underline, width and normal padding.

    The project documentation wraps differently. A wheel has a longer
    first line. Never use a blind coordinate if the public layout changes.
    """
    x, y, w, h = viewport(frame)
    start = x + (23 if w == 480 else 38)

    def rule(row, left, width):
        i = (row*frame[0] + start + left)*3
        band = frame[2][i:i+width*3]
        return all(b - r > 32 and b > g > r and g > 94
                   for r, g, b in zip(band[0::6], band[1::6], band[2::6]))

    for bottom in range(y + 75, y + h - 88):
        # The responsive mobile table stacks the columns, so one line
        # holds the entire sdist name. There is a gap between its icon
        # and underline. Reject the longer wheel and solid blue banners.
        if (w == 480 and rule(bottom, 25, 152) and not rule(bottom, 7, 16)
                and not rule(bottom, 182, 12)
                and any(rule(row, 8, 3) for row in range(bottom-12, bottom-3))):
            return start + 9, bottom - 8
        if not rule(bottom, 2, 82) or rule(bottom, 94, 8):
            continue
        for top in range(bottom - 25, bottom - 19):
            if rule(top, 25, 64) and not rule(top, 99, 18):
                return start + 9, top - 8
    return None


def shelf(frame):
    """Detect native progress tracks and the enabled button separately."""
    x, y, w, h = viewport(frame)
    left = x + max(0, w - 664)//2 + 6
    right = 2*x + w - left
    center = y + h - 34

    def blue(row, begin, end):
        i = 3 * (row*frame[0] + begin)
        band = frame[2][i:i + 3*(end-begin)]
        return sum(b > 167 and b - g > 45 and g - r > 20
                   for r, g, b in zip(band[0::3], band[1::3], band[2::3]))

    rows = [row for row in range(center-26, center+26)
            if blue(row, right-146, right-45) > 53]
    if 23 <= len(rows) <= 38 and 24 <= rows[-1]-rows[0] <= 37:
        return (right - 90, (rows[0]+rows[-1])//2), 0
    spans = [blue(row, left+55, right-49) for row in range(center+10, center+33)]
    # Reject blue page backgrounds behind the floating phone toolbar.
    return None, max(spans) if 1 <= sum(n >= 9 for n in spans) <= 5 else 0


def verify(out, snap, click, scroll, persisted, serial, pointer_out=None):
    def wait(name, check, seconds=18):
        path = out / f"online-{name}.ppm"
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            time.sleep(.22)
            frame = snap(path)
            if check(frame):
                return frame
        raise RuntimeError(f"archive check failed at {name}")

    # The caller brings the selected tab back into view first. Wait for two
    # equal positions after the gesture before touching anything.
    scroll()
    before = wait("archive-link", release_link)
    link = release_link(before)

    def stationary(frame):
        nonlocal link
        previous, link = link, release_link(frame)
        return link is not None and link == previous

    time.sleep(1.6)
    before = wait("archive-before", stationary)
    x, y, w, h = viewport(before)
    box = (x + 6, y + 8, x + w - 8, y + h - 76)
    banner = (94, 3, 374, 45) if w == 480 else (1600, 48, 1890, 117)
    print("PyPI source link", link, flush=True)
    stamp = time.monotonic()
    click(*link)
    stop = stamp + 55
    track = 0
    point = None
    path = out / "online-archive-probe.ppm"
    while time.monotonic() < stop:
        frame = snap(path)
        point, progress = shelf(frame)
        if point is not None:
            path.replace(out / "online-archive-ready.ppm")
            break
        if progress > track:
            track = progress
            path.replace(out / "online-archive-progress.ppm")
            print("PyPI progress track", track, flush=True)
        time.sleep(.035)
    if point is None:
        raise RuntimeError("no enabled save button for the selected sdist")
    ready = round(time.monotonic() - stamp, 3)
    log = serial.read_text(errors="replace")
    transfers = [int(ticket) for ticket, status, size, name, _ in REPLY.findall(log)
                 if name == "files.pythonhosted.org" and int(status) == 200 and int(size) == SIZE]
    if len(transfers) != 1:
        raise RuntimeError("expected one matching PyPI file response from the guest")
    transaction = timings(log)[transfers[0]]

    def on_link(f):
        current = release_link(f)
        return current is not None and current[0] == link[0] and abs(current[1]-link[1]) <= 1

    if pointer_out is not None:
        # A real desktop click leaves a URL tooltip and hand over the
        # selected link. Move the pointer outside the window before the
        # pixel comparison. The save button must remain in place.
        pointer_out()
        frame = wait("archive-ready", lambda f: shelf(f)[0] == point
                     and on_link(f) and delta(before, f, box) <= 3500)
    if not on_link(frame) or delta(before, frame, box) > 3500:
        raise RuntimeError("the source page moved while awaiting confirmation")

    print("PyPI Save", point, flush=True)
    click(*point)
    # Keep the actual banner after its entrance animation.
    time.sleep(.35)
    notice = wait("archive-notice",
                  lambda f: shelf(f) == (None, 0) and delta(before, f, banner) > 1200)
    data = persisted("Загрузки/requests-2.34.2.tar.gz")
    digest = hashlib.sha256(data).hexdigest()
    if len(data) != SIZE or digest != SHA256:
        raise RuntimeError("disk bytes differ from the published PyPI sdist")
    restored = wait("archive-restored", lambda f: on_link(f)
                    and delta(before, f, banner) < 300 and shelf(f) == (None, 0), seconds=35)
    remaining = delta(before, restored, box)
    if remaining > 3500:
        raise RuntimeError("original scrolled page not preserved after Save")
    if track == 0:
        raise RuntimeError("no progress bar sampled before transfer completion")
    report = dict(action="archive", bytes=len(data), sha256=digest, link=link, save=point,
                  ready_by_s=ready, progress_pixels=track, transfer=transaction,
                  notice_pixels=delta(before, notice, banner), page_changed_pixels=remaining)
    print("BROWSER_ONLINE_ARCHIVE_PASS", report, flush=True)
    return report
