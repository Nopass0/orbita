"""Disposable offline guest sessions of Telegram Desktop or Debian GDBus.

Only click verified welcome, Settings, close and optional dock controls.
Never type into Telegram.
The GDBus demo receives one Enter press to request a plain test message.
"""
from pathlib import Path
import re
import runpy
import time
import subprocess

FRAME = runpy.run_path(str(Path(__file__).with_name("frame_timing.py")))


# Number the permitted greens 102..205 as 1..104. A pixel is blue
# exactly when its green lies between the bounds imposed by red and
# blue. Invalid red/green map to 127, invalid blue to 0, so neither
# missing bound nor an invalid green can match.
_BLUE_LO = bytes(max(102, r + 33) - 101 if 4 <= r <= 120 else 127 for r in range(256))
_BLUE_G = bytes(g - 101 if 102 <= g <= 205 else 127 for g in range(256))
_BLUE_HI = bytes(min(205, b - 23) - 101 if b >= 170 else 0 for b in range(256))
# A button must span at least 74 pixels on a grid spaced three apart.
# Take maximal runs, including oversized ones, so no suffix can qualify.
_MIN_BLUE_RUN = b"\x80" * 25


def _blue_pixel(rgb, i):
    r, g, b = rgb[i:i+3]
    return 4 <= r <= 120 and 102 <= g <= 205 and 170 <= b <= 255 and b > g + 22 and g > r + 32


def _blue_flags(rgb, start, count, step):
    """Return 0x80 or 0 for each RGB triple at this byte stride."""
    end = start + (count - 1) * step + 3
    if type(rgb) not in (bytes, bytearray):
        return bytes(128 if _blue_pixel(rgb, i) else 0 for i in range(start, end, step))
    lo = int.from_bytes(rgb[start:end:step].translate(_BLUE_LO), "little")
    g = int.from_bytes(rgb[start+1:end:step].translate(_BLUE_G), "little")
    hi = int.from_bytes(rgb[start+2:end:step].translate(_BLUE_HI), "little")
    high = int.from_bytes(b"\x80" * count, "little")
    # 128 + a - b is always in 1..255 for 7-bit a and b. Byte lanes
    # cannot borrow or carry, and bit 7 records a >= b independently.
    return ((high + g - lo) & (high + hi - g) & high).to_bytes(count, "little")


def welcome_button(frame):
    """Detect the button, its surrounding panel and the wide blue header."""
    width, height, rgb = frame
    if (width < 260 or height < 160 or width > 3840 or height > 2160
            or len(rgb) != width * height * 3):
        return None

    def blue(x, y):
        if not (0 <= x < width and 0 <= y < height):
            return False
        return _blue_pixel(rgb, (y * width + x) * 3)

    def white(x, y):
        if not (0 <= x < width and 0 <= y < height):
            return False
        i = (y * width + x) * 3
        return min(rgb[i:i+3]) > 219

    samples = (width + 2) // 3
    for row in range(0, height, 4):
        flags = _blue_flags(rgb, row * width * 3, samples, 9)
        search = 0
        while (at := flags.find(_MIN_BLUE_RUN, search)) >= 0:
            limit = flags.find(b"\0", at + len(_MIN_BLUE_RUN))
            if limit < 0:
                limit = samples
            search = limit + 1
            left, col = 3 * at, 3 * limit
            size = col - left
            if not 74 <= size <= 520:
                continue
            # Sample the left part of the button away from the text.
            side = left + size // 5
            # Walk up to size // 4 + 1 neighbours on each side. The
            # centre itself can fall between horizontal samples.
            reach = size // 4 + 1
            first = max(0, row - reach)
            end = min(height, row + reach + 1)
            column = _blue_flags(rgb, (first * width + side) * 3, end - first, width * 3)
            top = first + column.rfind(b"\0", 0, row - first) + 1
            stop = column.find(b"\0", row - first + 1)
            bottom = (end if stop < 0 else first + stop) - 1
            if not 5.2 <= size / (bottom - top + 1) <= 8.8:
                continue
            x, y = (left + col) // 2, (top + bottom) // 2
            pad = max(3, size // 20)
            if not (white(left - pad, y) and white(col + pad, y)
                    and white(x, top - pad) and white(x, bottom + pad)):
                continue
            if not all(blue(x + int(size * dx), y - size)
                       for dx in (-1.15, -0.8, 0.8, 1.15)):
                continue
            return x, y, size
    return None


def transition(before, after, button):
    """Check change inside the window, ignoring the dock, clock and cursor."""
    width, height, rgb = before
    if after[:2] != before[:2] or len(after[2]) != len(rgb):
        raise ValueError("desktop dimensions changed during launch")
    x, y, size = button
    area = (max(0, x-size), max(0, y-size), min(width, x+size), min(height, y+size//2))
    count = changed = 0
    for row in range(area[1], area[3], 5):
        for col in range(area[0], area[2], 5):
            i = (row * width + col) * 3
            changed += sum(abs(rgb[j] - after[2][j]) for j in range(i, i+3)) > 80
            count += 1
    return changed / max(1, count)


def past_header(frame, button):
    """A partial slide already moves the CTA. Wait until the banner is gone."""
    width, height, rgb = frame
    x, y, size = button
    if (len(rgb) != width * height * 3 or size < 40 or x < size or y < 1.1 * size
            or x + size >= width or y >= height):
        return False
    pale = blue = total = 0
    for row in range(y - int(size * 1.1), y - int(size * .76), 3):
        for col in range(x - size, x + size, 3):
            i = (row * width + col) * 3
            r, g, b = rgb[i:i+3]
            pale += min(r, g, b) > 218
            blue += b > 164 and b > r + 72 and b > g + 18
            total += 1
    return total > 0 and pale > total * .54 and blue < total * .025


def _controls_region(frame, button):
    width, height, rgb = frame
    x, y, size = button
    return ((width, height) == (1920, 1080) and len(rgb) == width * height * 3
            and 886 <= x <= 988 and 550 <= y <= 665 and 210 <= size <= 253)


def client_buttons(frame):
    """Require Telegram's three neutral title glyphs in one light strip."""
    w, h, data = frame
    if (w, h) != (1920, 1080) or len(data) != w*h*3:
        return None
    # This check is strictly for the default compact desktop placement.
    # The OS titlebar has light glyphs on a dark backdrop and cannot match.
    points = set()
    for y in range(160, 362):
        for x in range(1120, 1390):
            at = (w*y+x)*3
            pixel = data[at:at+3]
            if min(pixel) >= 90 and max(pixel) <= 228 and max(pixel)-min(pixel) < 22:
                points.add((x, y))
    glyphs = []
    while points:
        seed = points.pop()
        group = {seed}
        stack = [seed]
        while stack:
            px, py = stack.pop()
            for dx in (-1,0,1):
                for dy in (-1,0,1):
                    other = px+dx, py+dy
                    if other in points:
                        group.add(other)
                        points.remove(other)
                        stack.append(other)
        if not 6 <= len(group) <= 125:
            continue
        xs, ys = zip(*group)
        x, y = min(xs), min(ys)
        width, height = max(xs)-x+1, max(ys)-y+1
        if not 6 <= width <= 16 or height > 16:
            continue
        cx, cy = (x+max(xs))//2, (y+max(ys))//2
        if any(min(data[i:i+3]) < 231
               for i in [3*(w*cy+x-3), 3*(w*cy+max(xs)+3)]):
            continue
        if height <= 3:
            kind = "min"
        elif abs(width-height) <= 2:
            middle = any(abs(px-cx) <= 1 and abs(py-cy) <= 1 for px, py in group)
            corners = sum((abs(px-cx) >= width*.22 and abs(py-cy) >= height*.22)
                          for px, py in group)
            if corners < 4:
                continue
            kind = "close" if middle else "max"
        else:
            continue
        glyphs.append((kind, cx, cy))
    rows = []
    for tag, cx, cy in glyphs:
        if tag != "close":
            continue
        for role, mx, my in glyphs:
            step = cx - mx
            if role == "max" and abs(my-cy) <= 2 and 20 <= step <= 48:
                for kind, x, y in glyphs:
                    if kind == "min" and abs(mx-x-step) <= 3 and 1 <= y-cy <= 8:
                        rows.append(((x,cy), (mx,my), (cx,cy)))
    return rows[0] if len(rows) == 1 else None


def login_controls(frame, button, title):
    """Recalibrate after the transition, never click a guessed coordinate.

    During a first configure the welcome surface can still be resampled
    by a few pixels. Require the complete, unique title row in the new
    frame before using *its* controls and independently verify Settings.
    """
    current = None
    if title is not None:
        current = client_buttons(frame)
        if (not current or len(title) != 3 or len(current) != 3
                or any(abs(x-u) > 3 or abs(y-v) > 3
                       for (x,y),(u,v) in zip(title, current))):
            return None
    link = settings_target(frame, button, current)
    outer = current[-1] if current else close_target(frame, button)
    return (link, outer, current) if link and outer else None


def settings_target(frame, button, title=None):
    # Only the short blue Settings label in the upper-right of the login page.
    # Do not inspect or click the header, login prompt, QR area or phone link.
    if not past_header(frame, button):
        return None
    x, y, _ = button
    width, _, rgb = frame
    if title is not None and title == client_buttons(frame):
        right, top = title[-1]
        xs = range(right-106, right+5)
        ys = range(top+13, top+68)
    elif _controls_region(frame, button) and title is None:
        xs, ys = range(x+264, x+355), range(y-311, y-248)
    else:
        return None
    points = []
    for row in ys:
        for col in xs:
            i = 3 * (row * width + col)
            r, g, b = rgb[i:i+3]
            if b > 176 and b > r + 49 and b > g + 26 and 110 < g < 221:
                points.append((col, row))
    if not 64 <= len(points) <= (558 if title else 355):
        return None
    xs, ys = zip(*points)
    if 39 <= max(xs)-min(xs) <= (87 if title else 66) and 6 <= max(ys)-min(ys) <= 15:
        return (min(xs)+max(xs))//2, (min(ys)+max(ys))//2
    return None


def panel_close(frame, button, title):
    """Find just the Settings card's grey X. Never click a preference row."""
    w, h, rgb = frame
    if not title or client_buttons(frame) != title:
        return None
    cx, _, _ = button
    if not 880 <= cx <= 988:
        return None
    top = title[-1][1]

    def pixel(x, y):
        at = (w*y+x)*3
        return rgb[at:at+3]

    def grey(x, y):
        p = pixel(x, y)
        return 90 <= min(p) and max(p) <= 224 and max(p)-min(p) < 16

    crosses = []
    for y in range(top+37, top+85):
        for x in range(cx+126, cx+191):
            if not grey(x, y):
                continue
            if (any(min(pixel(x+dx,y+dy)) < 236
                    for dx,dy in [(0,10),(0,-10),(10,0),(-10,0),(-35,0)])
                    or min(pixel(x+46,y)) > 180):
                continue
            if all(any(grey(x+dx*i, y+dy*i+j) for j in [-1, 0, 1])
                   for dx in (-1, 1) for dy in (-1, 1) for i in (2, 4)):
                crosses.append((x, y))
    if crosses:
        xs, ys = zip(*crosses)
        if max(xs)-min(xs) <= 3 and max(ys)-min(ys) <= 3:
            return (min(xs)+max(xs))//2, (min(ys)+max(ys))//2
    return None


def close_target(frame, button):
    """Require the distinctive 8×8 Orbita close glyph on a dark title bar."""
    if not _controls_region(frame, button):
        return None
    x, y, _ = button
    width, _, rgb = frame

    def light(col, row):
        i = 3 * (row * width + col)
        return min(rgb[i:i+3]) > 147

    targets = []
    for row in range(y - 392, y - 322):
        for col in range(x + 330, x + 350):
            if (light(col, row) and light(col+7, row)
                    and all(light(col+dx, row+dy) == (dx == dy or dx+dy == 7)
                            for dx in range(8) for dy in range(8))):
                targets.append((col+4, row+4))
    return targets[0] if len(targets) == 1 else None


def dock_indicator(frame):
    """Find one short active blue underline in the default Orbita dock."""
    w, h, data = frame
    if (w, h) != (1920, 1080) or len(data) != w*h*3:
        return None
    points = []
    for y in range(1058, 1066):
        for x in range(1010, 1410):
            i = (w*y+x)*3
            r, g, b = data[i:i+3]
            if b > 190 and b > g + 75 and 60 < g < 150 and r < 80:
                points.append((x, y))
    if not 25 <= len(points) <= 95:
        return None
    xs, ys = zip(*points)
    if 9 <= max(xs)-min(xs) <= 17 and 2 <= max(ys)-min(ys) <= 4:
        return ((min(xs)+max(xs))//2, 1028)
    return None


def move(qmp, x, y):
    qmp.call("input-send-event", events=[
        dict(type="abs", data=dict(axis=axis, value=round(v * 32767 / limit)))
        for axis, v, limit in (("x", x, 1920), ("y", y, 1080))
    ])


def click_edges(qmp, x, y, pause=time.sleep, hold=.9, *, before_release=None, hover=.35):
    """Timestamp both QMP requests, without sleeping after button up."""
    move(qmp, x, y)
    pause(hover)
    press = time.monotonic_ns()
    qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="left", down=True))])
    pause(hold)
    if before_release is not None:
        before_release()
    release = time.monotonic_ns()
    qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="left", down=False))])
    return press, release


def welcome_input(qmp, x, y, quick, pause=time.sleep):
    """Issue one click after two agreeing captures. No retries on a missed input."""
    if quick:
        return click_edges(qmp, x, y, pause, hover=.025, hold=.065)
    return click_edges(qmp, x, y, pause)


def click(qmp, x, y, pause=time.sleep, hold=.9):
    press, _ = click_edges(qmp, x, y, pause, hold)
    pause(.3)
    return press


def same_window(log):
    """The dock must restore the original client with no second launch."""
    _, load, _ = launch_tags(log)
    started = re.findall("^" + load + r"(\d+) ", log, re.M)
    opened = re.findall(r"^desktop: native window opened telegram pid=(\d+) ", log, re.M)
    if (len(started) != 1 or started != opened or "desktop job telegram exit=" in log
            or log.count("linux: Telegram mapped private root") != 1
            or log.count("linux: Wayland view presented ") != 1):
        raise ValueError("dock did not retain the original Telegram process and window")
    return int(started[0])


def restored_button(before, current):
    """Allow a late Wayland configure, never a partial dock transition."""
    if current is None:
        return False
    x, y, width = before
    left, top, size = current
    return abs(x - left) <= 4 and abs(y - top) <= 4 and abs(width - size) <= 6


def first_picture(capture, name, ready, deadline):
    """Keep both QMP intervals, even if decoding or recognition takes longer."""
    previous = None
    while time.monotonic() < deadline:
        frame, sample = capture(name, timed=True)
        if ready(frame):
            return frame, previous, sample
        previous = sample
        time.sleep(.05)
    raise TimeoutError(f"no verified {name} frame")


def publish_frames(report, events, *, timings="host_timings_ms"):
    """Keep full nanoseconds alongside the existing, rounded millisecond observations."""
    if events:
        FRAME["add"](report, events)
        FRAME["checked"](dict(report, host_timings_ms=report[timings]), events, milliseconds=True)


def visual_samples(count, cold, deadline, wait_cycles):
    """Cold checks sample the framebuffer independently of GUI statistics.

    Never count an observation after the shared deadline. Keep the existing
    pacing and frame budget for recordings, dock restores and legacy tests.
    """
    if not cold:
        for i in range(count):
            wait_cycles()
            yield i
        return
    expires = min(deadline, time.monotonic() + 120)
    i = 0
    while time.monotonic() < expires:
        if i:
            time.sleep(.075)
            if time.monotonic() >= expires:
                return
        yield i
        i += 1


def record_click(qmp, capture, out, before, button, *, name="welcome", target=None, done=None):
    """Use only actual guest pixels. Hold the most recent frame through delays."""
    fps, cap = 10, 18
    movie = out / f"{name}-click.mp4"
    cmd = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-nostdin", "-n",
           "-f", "rawvideo", "-pix_fmt", "rgb24", "-s:v", "1920x1080",
           "-framerate", str(fps), "-i", "pipe:0", "-an", "-c:v", "libx264",
           "-preset", "ultrafast", "-threads", "1", "-crf", "18",
           "-pix_fmt", "yuv420p", "-movflags", "+faststart", str(movie)]
    written = samples = settled = 0
    previous = before
    with subprocess.Popen(cmd, stdin=subprocess.PIPE) as process:
        start = time.monotonic()

        def pause(seconds):
            nonlocal written, samples, previous, settled
            until = time.monotonic() + seconds
            while time.monotonic() < until:
                if written >= fps * cap:
                    time.sleep(max(0, until - time.monotonic()))
                    break
                now = time.monotonic()
                if now < start + written / fps:
                    time.sleep(min(until, start + written / fps) - now)
                    continue
                while written < fps * cap and start + written / fps <= now:
                    process.stdin.write(previous[2])
                    written += 1
                previous = capture("record")
                samples += 1
                if (done(previous) if done else
                        past_header(previous, button) and transition(before, previous, button) >= .15):
                    settled += 1
                else:
                    settled = 0

        pause(.45)
        press = click(qmp, *(target or button[:2]), pause=pause)
        while written < fps * cap and settled < 5:
            pause(.2)
        process.stdin.close()
        if process.wait(timeout=40):
            raise RuntimeError("ffmpeg could not finish the offline screen recording")
    print(f"Offline click capture {samples} snapshots, {written} frames at {fps} fps", flush=True)
    return press


def desktop_command(profile, stats=False, direct=False, tcp=False):
    if tcp and not direct:
        raise ValueError("TCP requires a native process")
    if direct:
        if profile != "telegram" or stats:
            raise ValueError("the direct desktop requires Telegram and no diagnostic flags")
        return "bg telegram --tcp" if tcp else "bg telegram"
    # Only these fixed offline commands may receive generated keyboard input.
    if profile == "gdbus" and not stats:
        return "bg elf --bundle gdbus"
    if profile == "telegram":
        return "bg elf --stats --bundle telegram" if stats else "bg elf --bundle telegram"
    raise ValueError("unknown desktop profile or unsupported diagnostic")


REQUEST = "desktop: launcher requested telegram"
LOAD = "desktop: load telegram pid="
GRANT = "desktop: launcher granted telegram public TCP once"
TG_REQUEST = "TG1 request"
TG_LOAD = "TG1 pid="
TG_GRANT = "TG1 TCP once"


def launch_tags(log):
    """Match the actual wire markers, without changing offsets in a live serial file."""
    return (TG_REQUEST, TG_LOAD, TG_GRANT) if "TG1 " in log else (REQUEST, LOAD, GRANT)


NATIVE_CHECKS = [
    "linux: Telegram desktop table pinned", LOAD,
    "linux: ORBIMG programs=4 libraries=384 source_files=0",
    "linux: verified profile=telegram ", "linux: Telegram mapped private root sdk=0 network=offline ",
    "desktop: native window opened telegram pid=", "linux: Wayland view presented ",
    "linux: Wayland view updated after pointer input",
]


PAGING_TAG = "linux: Telegram paging "
WINDOW_TAG = "linux: Telegram window "
CLUSTER_TAG = "linux: Telegram cluster "
REUSE_TAG = "linux: Telegram reuse "
BORROW_TAG = "linux: Telegram borrow "
READONLY_TAG = "linux: Telegram readonly "
PRIMARY_TAG = "linux: Telegram primary "
DEMAND_TAG = "linux: Telegram demand "
SECTOR_TAG = "linux: Telegram sector "
DEMAND_CHECKS = [LOAD, *(DEMAND_TAG + phase + " " for phase in
                        ("inventory", "loading", "mapped", "first", "stop")), *NATIVE_CHECKS[4:]]


PAGING_FIELDS = ("blocks", "repeated", "reread_bytes", "read_us", "verify_us",
                 "publish_us", "fault_us", "peak_fault_us")
WINDOW_FIELDS = ("active_blocks", "peak_blocks", "released_blocks", "trim_us")
CLUSTER_FIELDS = ("batches", "pages", "max_pages")
REUSE_FIELDS = ("faults", "pages")
BORROW_FIELDS = ("faults", "pages", "joined")


def cost_row(lines, at, tag, phase, keys):
    line = lines[at] if at < len(lines) else ""
    pattern = re.escape(tag + phase) + "".join(" " + key + r"=([0-9]{1,18})" for key in keys)
    match = re.fullmatch(pattern, line)
    if not match:
        raise ValueError("expected paging totals at the matching launch phase")
    return dict(zip(keys, map(int, match.groups())))


def verify_costs(cost, previous, observed, requests, total, clustered, reused=False, *,
                 window=False, visible=False, borrowed=False, block=False):
    """Times are nested, never sum page publication and its containing device wait."""
    if block and not (window and reused and clustered and borrowed):
        raise ValueError("digest spans require the direct reader")
    # Telegram 7.5.4 starts halfway through a page. At most 63 full
    # pages fit inside one authenticated 256 KiB block.
    limit = 63 if block else 16
    prior = previous or {}
    def checked(row, fields, last):
        if (not isinstance(row, dict) or set(row) != set(fields)
                or any(type(row[k]) is not int or row[k] < last.get(k, 0) for k in fields)):
            raise ValueError("invalid cumulative paging counter")
    expected = {"paging", "cluster"} if clustered else {"paging"}
    if window:
        expected.add("window")
    if reused:
        expected.add("reuse")
    if borrowed:
        expected.add("borrow")
    if not isinstance(cost, dict) or set(cost) != expected:
        raise ValueError("unexpected paging profile")
    row = cost["paging"]
    checked(row, PAGING_FIELDS, prior.get("paging", {}))
    repeated, reread = row["repeated"], row["reread_bytes"]
    faults = observed["read_faults"] + observed["fetch_faults"]
    if (row["blocks"] + 1 != requests or repeated > row["blocks"]
            or not repeated * 512 <= reread <= min(total, repeated * ((256 << 10) + 512))
            or reread % 512 or row["peak_fault_us"] > row["fault_us"]
            or (not faults and row["fault_us"])):
        raise ValueError("paging samples disagree with the disk or fault count")
    if window:
        # Active buffers decrease at the first accepted surface, never at a
        # timer sample. A small launch may reach that point with <256 blocks.
        sample = cost["window"]
        last = prior.get("window", {})
        checked(sample, WINDOW_FIELDS, {k: v for k, v in last.items() if k != "active_blocks"})
        active, peak, released, trim = (sample[k] for k in WINDOW_FIELDS)
        if (not 1 <= peak <= min(512, requests)
                or active != (min(peak, 256) if visible else peak)
                or released != peak - active or (not visible and trim)
                or (last.get("released_blocks", 0) and
                    (released, trim) != (last["released_blocks"], last["trim_us"]))):
            raise ValueError("invalid demand window size or release milestone")
    if not clustered:
        return
    cluster = cost["cluster"]
    checked(cluster, CLUSTER_FIELDS, prior.get("cluster", {}))
    batches, pages, peak = (cluster[key] for key in CLUSTER_FIELDS)
    if (batches > faults or (not batches and (pages or peak))
            or (batches and not 2 <= peak <= min(limit, pages))
            or (block and visible and peak <= 16)
            or not 2 * batches <= pages <= peak * batches
            or pages + faults - batches > observed["pages"]):
        raise ValueError("impossible cluster size or number of installed pages")
    if reused:
        copy = cost["reuse"]
        checked(copy, REUSE_FIELDS, prior.get("reuse", {}))
        if (copy["faults"] > faults or not copy["faults"] <= copy["pages"] <= limit * copy["faults"]
                or copy["pages"] > observed["pages"]):
            raise ValueError("impossible number of reused pages or faults")
    if borrowed:
        direct = cost["borrow"]
        checked(direct, BORROW_FIELDS, prior.get("borrow", {}))
        count, direct_pages, joined = (direct[key] for key in BORROW_FIELDS)
        shared = cost.get("reuse", {})
        # A crossing page is joined in a checked scratch buffer and counted once.
        # Reused pages and freshly installed pages must be disjoint.
        if (not count <= direct_pages <= limit * count
                or count + joined + shared.get("faults", 0) > faults
                or direct_pages + joined + shared.get("pages", 0) > observed["pages"]):
            raise ValueError("impossible total of directly published pages or faults")


def check_readonly_coverage(pages, distinct, prior_pages, prior_distinct):
    """One file offset may be installed once per image after re-exec."""
    if (type(distinct) is not int or not prior_distinct <= distinct <= min(pages, 23_427)
            or bool(pages) != bool(distinct)
            or distinct - prior_distinct > pages - prior_pages):
        raise ValueError("impossible distinct read-only page count")


def primary_pages(log, rows, *, readonly=False, clustered=False, reused=False,
                  window=False, borrowed=False, costs=None, block=False):
    """Pair each primary snapshot with the sector record from the same guest milestone."""
    lines = log.splitlines()
    history = (0, 0, 0, 0)
    data_history = (0, 0)
    prior_distinct = 0
    previous_cost = None
    if (window or reused or borrowed) and not clustered:
        raise ValueError("the selected paging profile requires clusters")
    measured = PAGING_TAG in log or clustered
    base = rows["loading"]["requested_bytes"]
    result = {}
    seen = 0
    for i, line in enumerate(lines):
        if not line.startswith(PRIMARY_TAG):
            continue
        match = re.fullmatch(
            r"(loading|mapped|running|first|stop) pages=([0-9]{1,18}) "
            r"read_faults=([0-9]{1,18}) fetch_faults=([0-9]{1,18}) requested_bytes=([0-9]{1,18})",
            line.removeprefix(PRIMARY_TAG))
        if not match or not i or not lines[i - 1].startswith(DEMAND_TAG + match[1] + " "):
            raise ValueError("primary counters require the matching disk record")
        phase = match[1]
        # library_reads has already checked the preceding record and reconciled it with QMP.
        total = int(re.search(r" requested_bytes=(\d+) ", lines[i - 1])[1])
        now = tuple(map(int, match.groups()[1:]))
        pages, reads, fetches, issued = now
        if (any(n < last for n, last in zip(now, history)) or issued % 512 or issued > total - base
                or (phase == "loading" and any(now))
                or (phase != "loading" and (not issued or pages < 2 + reads + fetches))
                or (phase == "mapped" and (reads or fetches))
                or (phase in ("first", "stop") and not fetches)):
            raise ValueError("inconsistent primary fault or sector counters")
        item = dict(pages=pages, read_faults=reads, fetch_faults=fetches, requested_bytes=issued)
        if readonly:
            extra = lines[i + 1] if i + 1 < len(lines) else ""
            suffix = r" distinct=([0-9]{1,18})" if block else ""
            data = re.fullmatch(re.escape(READONLY_TAG + phase) +
                                r" pages=([0-9]{1,18}) read_faults=([0-9]{1,18})" + suffix, extra)
            if not data:
                raise ValueError("expected read-only counters after each primary snapshot")
            ro_pages, ro_reads = map(int, data.groups()[:2])
            if block:
                distinct = int(data[3])
                check_readonly_coverage(ro_pages, distinct, data_history[0], prior_distinct)
                item["readonly_distinct"] = prior_distinct = distinct
            if (ro_pages < data_history[0] or ro_reads < data_history[1]
                    or ro_reads > min(ro_pages, reads) or (not block and ro_pages > 23_427)
                    or (phase in ("loading", "mapped") and ro_pages)
                    or (phase in ("first", "stop") and not ro_reads)
                    or (phase != "loading" and pages < ro_pages + 2 + fetches)):
                raise ValueError("inconsistent read-only data fault counters")
            data_history = (ro_pages, ro_reads)
            item.update(readonly_pages=ro_pages, readonly_faults=ro_reads)
        if measured:
            at = i + 1 + int(readonly)
            cost = dict(paging=cost_row(lines, at, PAGING_TAG, phase, PAGING_FIELDS))
            if window:
                at += 1
                cost["window"] = cost_row(lines, at, WINDOW_TAG, phase, WINDOW_FIELDS)
            if clustered:
                cost["cluster"] = cost_row(lines, at + 1, CLUSTER_TAG, phase, CLUSTER_FIELDS)
            if reused:
                cost["reuse"] = cost_row(lines, at + 2, REUSE_TAG, phase, REUSE_FIELDS)
            if borrowed:
                cost["borrow"] = cost_row(lines, at + 2 + int(reused), BORROW_TAG, phase, BORROW_FIELDS)
            requests = int(re.search(r" requests=(\d+) ", lines[i - 1])[1])
            verify_costs(cost, previous_cost, item, requests, total, clustered, reused,
                         window=window, visible=phase == "first" or "first" in result,
                         borrowed=borrowed, block=block)
            if window and "first" in result and (
                    cost["window"]["trim_us"] != previous_cost["window"]["trim_us"]
                    or cost["window"]["released_blocks"] != previous_cost["window"]["released_blocks"]):
                raise ValueError("demand window was released more than once")
            if costs is not None and phase != "running":
                costs[phase] = cost
            previous_cost = cost
        history = now
        seen += 1
        if phase != "running":
            result[phase] = item
    if (seen != log.count(PRIMARY_TAG) or seen + 1 != log.count(DEMAND_TAG)
            or log.count(READONLY_TAG) != (seen if readonly else 0)
            or log.count(PAGING_TAG) != (seen if measured else 0)
            or log.count(WINDOW_TAG) != (seen if window else 0)
            or log.count(CLUSTER_TAG) != (seen if clustered else 0)
            or log.count(REUSE_TAG) != (seen if reused else 0)
            or log.count(BORROW_TAG) != (seen if borrowed else 0)
            or list(result) != ["loading", "mapped", "first", "stop"]):
        raise ValueError("incomplete primary fault milestones")
    return result


def verify_sector(phase, row, prior):
    """One hardware completion per requested span, without changing profile traffic."""
    commands, size, wide = (row[k] for k in ("packages_reads", "completed_bytes", "extended"))
    if (phase != "inventory" and row.get("requests") != commands
            or any(type(value) is not int for value in (commands, size, wide))):
        raise ValueError("inconsistent 513-sector command counts")
    # The pinned table, initial files and entry pages are deterministic.
    fixed = {"inventory": (136, 35_425_280, 32), "loading": (203, 52_965_888, 35),
             "mapped": (204, 53_228_544, 36)}
    if phase in fixed and (commands, size, wide) != fixed[phase]:
        raise ValueError("unexpected initial 513-sector transfer")
    if phase in fixed:
        return
    n = commands - prior.get("packages_reads", 0)
    extra = wide - prior.get("extended", 0)
    # After mapping, every ordinary command is a full block or the last
    # block, whose first sector may already belong to the preceding read.
    block = 256 << 10
    short = block - profile_geometry()[0] % block
    missing = n * block + extra * 512 - (size - prior.get("completed_bytes", 0))
    tails = (missing + short - 1) // short
    if (not 0 <= extra <= n or missing < 0 or tails > n - extra or tails * (short - 512) > missing
            or (phase in ("first", "stop") and wide <= fixed["mapped"][2])):
        raise ValueError("inconsistent extended and ordinary sector completions")


def library_reads(log, medium):
    """Reconcile guest file sectors with QMP before and after the first client surface."""
    if medium.get("device") != "p" or medium.get("mode") != "demand-libraries":
        raise ValueError("select the AHCI library experiment explicitly")
    _, length, full = profile_geometry()
    request, load, _ = launch_tags(log)
    path = f"linux: Telegram package read path=/pkg/telegram.ready bytes={length}"
    marks = ["linux: Telegram launch source registered", request, load,
             "linux: Telegram progress visible", path, DEMAND_TAG + "inventory ",
             DEMAND_TAG + "loading ", DEMAND_TAG + "mapped ",
             "linux: Telegram mapped private root", DEMAND_TAG + "first ",
             "linux: Telegram first elapsed_ms=", DEMAND_TAG + "stop ", "linux: Telegram stop elapsed_ms=",
             "desktop job telegram exit=0 "]
    offsets = [log.find(marker) for marker in marks]
    if (any(log.count(marker) != 1 for marker in marks) or sorted(offsets) != offsets
            or log.count("linux: Telegram package read ") != 1 or any(tag in log for tag in (
                "linux: Telegram desktop table pinned", "linux: Telegram first sectors ",
                "linux: Telegram pinned RX ", "linux: Telegram verified ",
                "linux: verified profile=telegram ", "linux: Telegram verification blocks=",
                "linux: Telegram file check visible", "linux: Telegram body ",
                "linux: Telegram AHCI body ", "linux: Telegram USB body ",
                "linux: Telegram DMA verification ", "linux: Telegram read verification ",
                "linux: library inventory failed", "linux: library desktop failed",
                "usb: reading TELEGRAM.ORB"))):
        raise ValueError("mixed or out-of-order library demand launch")

    sector = medium.get("demand_sector", False)
    block = medium.get("demand_block", False)
    if type(sector) is not bool or type(block) is not bool:
        raise ValueError("invalid direct reader flag")
    if (block or sector) and not all(medium.get(k) is True for k in (
            "demand_primary", "demand_readonly", "demand_cluster", "demand_reuse",
            "demand_window512", "demand_borrow")):
        raise ValueError("expected the direct reader")
    raw = log.splitlines()
    lines = [(i, s.removeprefix(DEMAND_TAG)) for i, s in enumerate(raw) if s.startswith(DEMAND_TAG)]
    if len(lines) != log.count(DEMAND_TAG) or log.count(SECTOR_TAG) != (len(lines) if sector else 0):
        raise ValueError("invalid library demand records")
    rows = {}
    phases = []
    previous = (0, 0, 0)
    prior = {}
    for index, line in lines:
        match = re.fullmatch(
            r"(inventory|loading|mapped|first|running|stop) "
            r"(?:requests=([1-9]\d{0,18}) requested_bytes=([1-9]\d{0,18}) )?"
            r"packages_reads=([1-9]\d{0,18}) completed_bytes=([1-9]\d{0,18})", line)
        if not match or (match[1] == "inventory") != (match[2] is None):
            raise ValueError("invalid library sector record")
        phase = match[1]
        requests, requested, commands, done = map(int, match.groups(default="0")[1:])
        row = dict(packages_reads=commands, completed_bytes=done)
        if requests:
            row.update(requests=requests, requested_bytes=requested)
        if sector:
            proof = re.fullmatch(re.escape(SECTOR_TAG + phase) + r" extended=([1-9][0-9]{0,17})", raw[index-1])
            if not index or not proof:
                raise ValueError("missing extended sectors for the matching launch phase")
            row["extended"] = int(proof[1])
            verify_sector(phase, row, prior)
            prior = row
        if (done % 512 or (not sector and not commands * 512 <= done <= commands * (256 << 10))
                or (requests and (not requests <= commands <= requests * 2
                                  or requested != done or done > requests * ((256 << 10) + 512)))
                or any(a < b for a, b in zip((requests, commands, done), previous))):
            raise ValueError("inconsistent completed library sectors")
        previous = (requests, commands, done)
        phases.append(phase)
        if phase != "running":
            rows[phase] = row
    if (phases[:3] != ["inventory", "loading", "mapped"] or phases[-1:] != ["stop"]
            or [phase for phase in phases[3:-1] if phase != "running"] != ["first"]):
        raise ValueError("unexpected phase for library sectors")

    before = medium["before_enter"]
    after = medium["after_read"]
    total = rows["stop"]["completed_bytes"]
    inventory = rows["inventory"]["completed_bytes"]
    base = rows["loading"]["completed_bytes"]
    if (before != medium["before_menu"] or not 0 <= before < full
            or not 0 < inventory < base < full or rows["first"]["completed_bytes"] <= base
            or not before + inventory <= medium["after_inventory"] <= medium["after_loading"] <= after
            or medium["after_loading"] < before + base
            or not 0 <= after - before - total < (8 << 20)):
        raise ValueError("library totals disagree with independent block counters")
    if medium.get("demand_primary"):
        costs = {}
        medium["primary_pages"] = primary_pages(
            log, rows, readonly=bool(medium.get("demand_readonly")),
            clustered=bool(medium.get("demand_cluster")), reused=bool(medium.get("demand_reuse")),
            window=bool(medium.get("demand_window512")), borrowed=bool(medium.get("demand_borrow")),
            costs=costs, block=block)
        if costs:
            medium["primary_costs"] = costs
    elif (any(tag in log for tag in (PRIMARY_TAG, READONLY_TAG, PAGING_TAG, WINDOW_TAG, CLUSTER_TAG, REUSE_TAG, BORROW_TAG))
          or medium.get("demand_readonly") or medium.get("demand_window512")
          or medium.get("demand_cluster") or medium.get("demand_reuse") or medium.get("demand_borrow")):
        raise ValueError("primary executable demand was not selected")
    medium.update(file_bytes=length, full_transfer_bytes=full, read_bytes=after - before,
                  metadata_bytes=after - before - total, phases=rows)
    return rows


def native_checks(tcp=False, *, compact=False, demand=False):
    markers = DEMAND_CHECKS if demand else NATIVE_CHECKS
    checks = [TG_LOAD if compact and s == LOAD else s for s in markers]
    if tcp:
        return [s.replace("network=offline", "network=tcp") for s in checks]
    return checks


def syscall_ranking(raw, limit):
    """Validate the eight slots emitted by Counters::ranking for counts or time."""
    pairs = [(int(nr), int(value)) for nr, value in
             re.findall(r"\(([0-9]{1,3}), ([0-9]{1,20})\)", raw)]
    top = [(nr, value) for nr, value in pairs if value]
    expected = sorted(top, key=lambda pair: (-pair[1], pair[0]))
    if (len(pairs) != 8 or repr(expected + [(0, 0)] * (8 - len(top))) != raw
            or len(dict(top)) != len(top) or any(nr > 511 for nr, _ in top)
            or sum(value for _, value in top) > limit):
        raise ValueError("inconsistent syscall ranking")
    return top


def scheduled(log, phase, calls):
    """Read the fixed-size scheduler histogram without storing syscall arguments."""
    prefix = f"linux: Telegram scheduled {phase} "
    rows = [line[len(prefix):] for line in log.splitlines() if line.startswith(prefix)]
    if not rows:
        return None  # Older firmware did not collect a ranking.
    match = re.fullmatch(r"local=([0-9]{1,20}) top=(.{1,256})", rows[0])
    if len(rows) != 1 or not match:
        raise ValueError(f"invalid scheduler record for {phase}")
    local = int(match[1])
    top = syscall_ranking(match[2], calls - local)
    return dict(local=local, stops=calls-local,
                top=[dict(number=nr, count=count) for nr, count in top])


def desktop_intervals(log, intervals, phase=""):
    """Where the desktop spent time between scheduling turns, if reported."""
    prefix = f"linux: Telegram {phase}gaps "
    lines = [line for line in log.splitlines() if line.startswith(prefix)]
    if not lines:
        return None
    keys = ("polls", "draw", "service", "network", "disk", "display", "keyboard",
            "pointer", "poll", "bridge", "changes", "layout", "idle")
    pattern = prefix + "us " + " ".join(key + r"=(\d+)" for key in keys)
    match = re.fullmatch(pattern, lines[0])
    if not intervals or len(lines) != 1 or not match:
        raise ValueError("invalid or duplicate Telegram desktop intervals")
    row = dict(zip(keys, map(int, match.groups())))
    if (row["polls"] < intervals["turns"]
            or sum(row[key] for key in keys[1:]) != intervals["outside"]):
        raise ValueError("inconsistent Telegram desktop intervals")
    return row


def draw_intervals(log, gaps, phase=""):
    """Count clean builds separately from updates submitted by the desktop."""
    prefix = f"linux: Telegram {phase}draw "
    lines = [line for line in log.splitlines() if line.startswith(prefix)]
    if not lines:
        return None
    keys = ("submitted", "build", "render", "clean", "clean_build", "clean_render", "quiet")
    pattern = prefix + "us " + " ".join(key + r"=(\d+)" for key in keys)
    match = re.fullmatch(pattern, lines[0])
    if not gaps or len(lines) != 1 or not match:
        raise ValueError("invalid or duplicate Telegram frame statistics")
    row = dict(zip(keys, map(int, match.groups())))
    if (row["quiet"] > row["submitted"] + row["clean"]
            or not row["submitted"] and (row["build"] or row["render"])
            or not row["clean"] and (row["clean_build"] or row["clean_render"])):
        raise ValueError("inconsistent Telegram frame statistics")
    return row


def launch_intervals(log, phase=""):
    """Time spent running, entering and leaving the client after mapping."""
    prefix = f"linux: Telegram {phase}launch "
    lines = [line for line in log.splitlines()
             if line.startswith(prefix) and line != prefix + "source registered"]
    if not lines:
        return None  # Older firmware and non-instrumented builds.
    match = re.fullmatch(
        prefix + r"us=(\d+) turns=(\d+) outside=(\d+) enter=(\d+) inside=(\d+) "
                 r"leave=(\d+) max_gap=(\d+)", lines[0])
    if len(lines) != 1 or not match:
        raise ValueError("invalid or duplicate Telegram launch intervals")
    intervals = dict(zip(("total", "turns", "outside", "enter", "inside", "leave", "max_gap"),
                         map(int, match.groups())))
    total = sum(intervals[key] for key in ("outside", "enter", "inside", "leave"))
    # A transfer can finish in one slice, without returning to the desktop.
    if (not intervals["turns"] and (phase != "reading " or intervals["inside"] != total)
            or not total or intervals["total"] != total
            or intervals["max_gap"] > intervals["outside"]
            or intervals["max_gap"] * intervals["turns"] < intervals["outside"]):
        raise ValueError("inconsistent Telegram launch intervals")
    return intervals


def enter_profile(log, timers, scheduled_row, runtime):
    """Reconcile execution stops without retaining thread IDs or addresses."""
    tag = "linux: Telegram enter "
    if tag not in log:
        return None
    samples = log.find("linux: Telegram timer samples first ")
    stop = log.find("linux: Telegram stop elapsed_ms=")
    if (runtime is None or scheduled_row is None or samples < 0 or log.count(tag) != 6
            or samples >= log.index(tag) or (stop != -1 and stop <= log.rindex(tag))):
        raise ValueError("incomplete or misplaced execution breakdown")
    names = ("zero", "zero_us", "partial", "partial_us", "full", "full_us",
             "local", "compared", "same")
    fields = " ".join(name + r"=(0|[1-9][0-9]{0,19})" for name in names)
    lines = iter(line for line in log.splitlines() if line.startswith(tag))
    groups = {}
    elapsed = local = 0
    for reason, expected in (("timer", timers), ("syscall", scheduled_row["stops"])):
        count = 0
        groups[reason] = {}
        for role in ("main", "worker", "child"):
            pattern = f"{tag}first {reason} {role} {fields}"
            match = re.fullmatch(pattern, next(lines, ""))
            if not match:
                raise ValueError("invalid or out-of-order execution breakdown")
            row = dict(zip(names, map(int, match.groups())))
            stops = row["zero"] + row["partial"] + row["full"]
            tail = row["local"] - 64 * row["full"]
            if (any(n >= 1 << 64 for n in row.values())
                    or any(row[k] == 0 and row[k + "_us"] for k in ("zero", "partial", "full"))
                    or not row["partial"] <= tail <= 63 * row["partial"]
                    or not row["same"] <= row["compared"] <= stops
                    or (reason == "syscall" and row["compared"])):
                raise ValueError("inconsistent thread counters")
            groups[reason][role] = row
            elapsed += row["zero_us"] + row["partial_us"] + row["full_us"]
            count += stops
            local += row["local"]
        if count != expected:
            raise ValueError("inconsistent execution stop count")
    if elapsed != runtime["enter"] or local != scheduled_row["local"]:
        raise ValueError("execution breakdown differs from runtime totals")
    return groups


def worker_wait_profile(log, result, runtime):
    """Attribute worker time to the leader state at entry, without double-counting it."""
    tag = "linux: Telegram peer first "
    if tag not in log:
        return
    prefix = "linux: Telegram Wayland phase first "
    kinds = ("queued", "futex", "poll", "io", "sleep", "other", "missing")
    fields = kinds + ("queued_full", "main_ready")
    pattern = " ".join(key + r"=(0|[1-9][0-9]{0,19})" for key in fields)
    if log.count(tag) != len(result):
        raise ValueError("incomplete Telegram peer profile")
    lines = iter(log.splitlines())
    full = 0
    for phase, row in result.items():
        # Keep each row paired with its phase, including empty phases.
        if not any(line.startswith(prefix + phase + " ") for line in lines):
            raise ValueError("misplaced Telegram peer profile")
        match = re.fullmatch(f"{tag}{phase} {pattern}", next(lines, ""))
        if not match:
            raise ValueError("invalid Telegram peer counters")
        counts = dict(zip(fields, map(int, match.groups())))
        main_ready = counts.pop("main_ready")
        queued_full = counts.pop("queued_full")
        if (sum(counts.values()) != row["worker_us"] or queued_full > counts["queued"]
                or main_ready > row["main_us"]):
            raise ValueError("inconsistent Telegram peer counters")
        full += queued_full
        row.update(worker_wait_us=counts, queued_full_us=queued_full,
                   main_with_ready_peer_us=main_ready)
    if full > sum(group["worker"]["full_us"] for group in runtime["by_stop"].values()):
        raise ValueError("Telegram queued batches exceed worker time in full batches")


def leader_timer_profile(log, result, main):
    """Partition zero-reply leader timers, including any untimed paired stops."""
    tag = "linux: Telegram burst "
    if tag not in log:
        return
    if not result or log.count(tag) != len(result):
        raise ValueError("incomplete Telegram leader timer profile")
    fields = ("paired", "runs", "redirected", "longest_us", "block_us")
    kinds = ("exact", "block", "page", "cross")
    number = r"(0|[1-9][0-9]{0,19})"
    triple = r"\[" + ", ".join([number] * 3) + r"\]"
    pattern = " ".join([key + "=" + number for key in fields]
                       + [key + "=" + triple for key in kinds])
    count = elapsed = 0
    lines = iter(log.splitlines())
    for phase, row in result.items():
        peer = f"linux: Telegram peer first {phase} "
        if not any(line.startswith(peer) for line in lines):
            raise ValueError("missing peer row for Telegram leader timers")
        match = re.fullmatch(f"{tag}first {phase} {pattern}", next(lines, ""))
        if not match or any(int(v) >= 1 << 64 for v in match.groups()):
            raise ValueError("invalid Telegram leader timers")
        values = iter(map(int, match.groups()))
        info = dict(zip(fields, values))
        n = us = ready = 0
        for kind in kinds:
            samples, duration, queued = next(values), next(values), next(values)
            if queued > duration or (not samples and duration):
                raise ValueError("inconsistent Telegram leader timer group")
            info[kind] = dict(count=samples, us=duration, ready_us=queued)
            n += samples
            us += duration
            ready += queued
        runs, paired = info["runs"], info["paired"]
        longest, block = info["longest_us"], info["block_us"]
        nearby = info["exact"]["us"] + info["block"]["us"]
        nearby_count = info["exact"]["count"] + info["block"]["count"]
        waiting = row["main_with_ready_peer_us"]
        if (runs > n or bool(runs) != bool(n) or info["redirected"] > max(0, runs - 1)
                or not longest <= us <= runs * longest or block > longest
                or not block <= nearby <= nearby_count * block
                or n + paired > row["timers"] or n + 2 * paired > row["timers"] + row["syscalls"]
                or ready > waiting or us - ready > row["main_us"] - waiting):
            raise ValueError("inconsistent Telegram leader timer runs")
        row["leader_timers"] = info
        count += n + paired
        elapsed += us
    if count != main["zero"] or elapsed != main["zero_us"]:
        raise ValueError("leader timers differ from zero-reply totals")


def wayland_profile(log, first, runtime):
    """Split the same execution stops at milestones of the private display."""
    tag = "linux: Telegram Wayland phase "
    if tag not in log:
        if "linux: Telegram peer first " in log or "linux: Telegram burst " in log:
            raise ValueError("Telegram timer or peer rows without execution phases")
        return None  # Older profiles ended after the execution breakdown.
    phases = ("connect", "configure", "snapshot", "accept")
    last_entry = log.rfind("linux: Telegram enter first ")
    stop = log.find("linux: Telegram stop elapsed_ms=")
    if (runtime is None or "by_stop" not in runtime or "scheduled" not in first
            or log.count(tag) != len(phases) or not 0 <= last_entry < log.index(tag)
            or (stop != -1 and stop <= log.rindex(tag))):
        raise ValueError("incomplete or misplaced Wayland execution phases")
    expected = {}
    for role in ("main", "worker", "child"):
        expected[role + "_us"] = sum(
            group[role][key] for group in runtime["by_stop"].values()
            for key in ("zero_us", "partial_us", "full_us"))
    expected.update(timers=first["timers"], syscalls=first["scheduled"]["stops"],
                    local=first["scheduled"]["local"], client=runtime["timer_samples"]["client"])
    fields = " ".join(key + r"=(0|[1-9][0-9]{0,19})" for key in expected)
    lines = iter(line for line in log.splitlines() if line.startswith(tag))
    result = {}
    for phase in phases:
        match = re.fullmatch(f"{tag}first {phase} {fields}", next(lines, ""))
        if not match:
            raise ValueError("invalid or out-of-order Wayland execution phase")
        row = dict(zip(expected, map(int, match.groups())))
        stops = row["timers"] + row["syscalls"]
        times = (row["main_us"], row["worker_us"], row["child_us"])
        if (any(n >= 1 << 64 for n in row.values()) or row["client"] > row["timers"]
                or row["local"] > 64 * stops or sum(t > 0 for t in times) > stops):
            raise ValueError("inconsistent Wayland phase counters")
        result[phase] = dict(row, enter_us=sum(times))
    expected["enter_us"] = runtime["enter"]
    if any(sum(row[key] for row in result.values()) != n for key, n in expected.items()):
        raise ValueError("Wayland phases differ from first-frame execution totals")
    # Only the main thread may extend its timer, and only between the
    # first accepted connection and the first top-level configure.
    main = runtime["by_stop"]["timer"]["main"]
    turns = first.get("leader_turns", 0)
    if turns > min(result["configure"]["timers"], sum(main[k] for k in ("zero", "partial", "full"))):
        raise ValueError("leader turns exceed preconfigure or main-thread timers")
    # A worker can yield at most once per complete run followed by a
    # successful syscall, and only before the first configure.
    handoffs = first.get("batch_handoffs", 0)
    if handoffs > min(runtime["by_stop"]["syscall"]["worker"]["full"],
                      result["configure"]["syscalls"], result["configure"]["local"] // 64):
        raise ValueError("batch handoffs exceed full preconfigure worker entries")
    worker_wait_profile(log, result, runtime)
    leader_timer_profile(log, result, main)
    return result


def runtime_profile(log, intervals, when, timers):
    """Read the optional test-kit profile of the first accepted surface."""
    tags = tuple("linux: Telegram " + name for name in ("runtime", "dispatch", "timer samples"))
    if not any(tag in log for tag in tags):
        return None
    if intervals is None or any(log.count(tag) != 1 for tag in tags):
        raise ValueError("missing or duplicate Telegram runtime measurements")
    start, ranking, end = map(log.index, tags)
    stop = log.find("linux: Telegram stop elapsed_ms=")
    if not when < start < ranking < end or (stop != -1 and end > stop):
        raise ValueError("misplaced Telegram first-frame profile")

    def counters(label, keys):
        fields = " ".join(key + r"=(0|[1-9][0-9]{0,19})" for key in keys)
        match = re.search("^" + label + " " + fields + r"\r?$", log, re.M)
        if not match:
            raise ValueError(f"invalid counters for {label}")
        values = dict(zip(keys, map(int, match.groups())))
        if any(value >= 1 << 64 for value in values.values()):
            raise ValueError(f"overflow in {label}")
        return values

    parts = ("enter", "dispatch", "service", "rotate_timer", "rotate_syscall", "parked")
    times = counters(tags[0] + " us first", (*parts, "local_reply"))
    top = re.search("^" + tags[1] + r" us first top=([^\r\n]{1,256})\r?$", log, re.M)
    samples = counters(tags[2] + " first",
                       ("client", "linker", "libc", "qt", "text", "wayland", "other"))
    # Local replies are timed within enter. Copying the surface and other
    # work inside a desktop turn are outside these six measured intervals.
    if (not top or times["local_reply"] > times["enter"]
            or sum(times[key] for key in parts) > intervals["inside"]
            or sum(samples.values()) != timers):
        raise ValueError("inconsistent Telegram runtime profile")
    ranked = syscall_ranking(top[1], times["dispatch"])
    return dict(times, top=[dict(number=nr, us=us) for nr, us in ranked], timer_samples=samples)


def surface_costs(log, phase, frames):
    """Count traffic from shared client memory independently of GOP scanout."""
    tag = "linux: Telegram frame costs " + phase + " "
    if tag not in log:
        return None
    samples = list(re.finditer(
        "^" + re.escape(tag) + r"turns=(\d+) active_ms=(\d+) copy_ms=(\d+) "
        r"commits=(\d+) replaced=(\d+) reused=(\d+) bytes=(\d+)"
        r"(?: copied_bytes=(\d+) partial_commits=(\d+))?\r?$", log, re.M))
    if len(samples) != 1 or log.count(tag) != 1:
        raise ValueError("ambiguous surface counters")
    keys = ("turns", "active_ms", "copy_ms", "commits", "replaced", "reused", "bytes",
            "copied_bytes", "partial_commits")
    row = {k: int(v) for k, v in zip(keys, samples[0].groups()) if v is not None}
    if (row["commits"] < frames or row["replaced"] > row["commits"]
            or row["reused"] > row["commits"] or not row["bytes"]):
        raise ValueError("invalid surface counters")
    if "copied_bytes" in row:
        if (not 0 < row["copied_bytes"] <= row["bytes"]
                or row["partial_commits"] >= row["commits"]
                or bool(row["partial_commits"]) != (row["copied_bytes"] < row["bytes"])):
            raise ValueError("invalid partial surface copy")
    return row


PRIVATE_FORK = ("pages", "user_copy", "user_promote", "kernel_copy", "kernel_promote")


def fork_counters(log, stop):
    """A single family releases its mappings after stop and before successful exit."""
    label = "private fork: "
    if label not in log:
        return None
    pattern = "^" + label + " ".join(key + r"=(0|[1-9][0-9]{0,19})" for key in PRIVATE_FORK)
    rows = list(re.finditer(pattern + r"\r?$", log, re.M))
    if (len(rows) != 1 or log.count(label) != 1
            or not stop < rows[0].start() < rows[0].end() < log.find("desktop job telegram exit=0 ")):
        raise ValueError("invalid private fork record or order")
    counts = dict(zip(PRIVATE_FORK, map(int, rows[0].groups())))
    private_totals(counts)
    return counts


def private_totals(counts):
    """One forked leaf can cause a copy, then a last writer can regain access."""
    if (not isinstance(counts, dict) or counts.keys() != set(PRIVATE_FORK)
            or any(type(v) is not int or not 0 <= v < 1 << 64 for v in counts.values())):
        raise ValueError("invalid private fork counters")
    copies = counts["user_copy"] + counts["kernel_copy"]
    promotes = counts["user_promote"] + counts["kernel_promote"]
    if not counts["pages"] or max(copies, promotes) > counts["pages"]:
        raise ValueError("inconsistent private fork totals")
    return copies, promotes


def pinned_code(log, mounted, first):
    """A successful seal belongs between verification and mapping of this process."""
    prefix = "linux: Telegram pinned RX "
    if prefix not in log:
        return None
    rows = list(re.finditer("^" + prefix + r"bytes=([1-9]\d*)\r?$", log, re.M))
    mapped = log.find("linux: Telegram mapped private root")
    if (log.count(prefix) != 1 or len(rows) != 1
            or not mounted < rows[0].start() < rows[0].end() < mapped < first):
        raise ValueError("invalid pinned code record or order")
    size = int(rows[0][1])
    if size % (2 << 20) or size > profile_geometry()[0]:
        raise ValueError("invalid pinned executable range")
    return size


def process_phases(log, mounted_ms, frame_ms):
    """Split guest times from session creation through the first real surface."""
    volume = list(re.finditer(
        r"^linux: Telegram desktop table pinned bytes=(\d+) elapsed_ms=(\d+)\r?$", log, re.M))
    mapped = list(re.finditer(
        r"^linux: Telegram mapped private root sdk=0 network=(?:offline|tcp) elapsed_ms=(\d+)\r?$",
        log, re.M))
    if not volume:
        # A second launch has no transfer. Earlier firmware could also
        # omit this timestamp. Never manufacture phases for these logs.
        return None
    if len(volume) != 1 or len(mapped) != 1 or volume[0].end() >= mapped[0].start():
        raise ValueError("missing, duplicate or reversed mapping observations")
    length, transferred = map(int, volume[0].groups())
    mapped_ms = int(mapped[0][1])
    if not length or not transferred <= mounted_ms <= mapped_ms <= frame_ms:
        raise ValueError("inconsistent time from volume transfer to first surface")
    return dict(to_volume=transferred, verify_and_mount=mounted_ms - transferred,
                open_process=mapped_ms - mounted_ms, run_until_frame=frame_ms - mapped_ms)


def profile_geometry():
    """Pinned logical and physical byte counts, including the block table."""
    pin = Path(__file__).resolve().parents[1] / "crates/orbita-linux-abi/profiles/telegram-desktop.lock"
    body = int(pin.read_text().split()[0])
    length = body + 48 + ((body + 262143) // 262144) * 32
    return body, length, ((length + 511) // 512) * 512


BODY_US = "linux: Telegram body us "
READING = "linux: Telegram reading "


def reading_intervals(log, body, after, before):
    """Separate desktop, context changes and reader work between device calls."""
    if READING not in log:
        return {}
    tags = [READING + item for item in ("draw ", "gaps ", "launch ")]
    offsets = [log.find(tag) for tag in tags]
    if (log.count(READING) != 3 or not after < offsets[0] < offsets[1] < offsets[2] < before):
        raise ValueError("incomplete or misplaced reading profile")
    times = launch_intervals(log, "reading ")
    gaps = desktop_intervals(log, times, "reading ")
    frames = draw_intervals(log, gaps, "reading ")
    if (not times or not gaps or not frames or (body is not None and times["total"] != body["elapsed"])
            or not times["turns"] and (any(gaps.values()) or any(frames.values()))
            or (body is not None and times["inside"] < body["stream"])
            or any(n >= 1 << 64 for row in (times, gaps, frames) for n in row.values())):
        raise ValueError("inconsistent reading profile")
    # A block-at-a-time source has no aggregate stream clock to subtract.
    if body is not None:
        times["reader"] = times["inside"] - body["stream"]
    return {"reading_us": times,
            "reading_gaps_us": gaps, "reading_draw_us": frames}


def body_times(log, commands, after, pinned):
    """Partition all stream calls, from the first request to the last return."""
    if BODY_US not in log:
        if READING in log:
            raise ValueError("reading profile without body timings")
        return {}
    names = ("requests", "work_calls", "receive_calls", "elapsed",
             "stream", "work", "receive", "transport")
    fields = " ".join(name + r"=(0|[1-9][0-9]{0,19})" for name in names)
    row = re.search("^" + BODY_US + fields + r"\r?$", log, re.M)
    checked = log.find("linux: Telegram DMA verification ")
    if (not row or log.count(BODY_US) != 1 or row.start() <= after
            or row.end() >= pinned.start() or 0 <= checked < row.end()):
        raise ValueError("invalid Telegram body timing order")
    v = dict(zip(names, map(int, row.groups())))
    if (any(n >= 1 << 64 for n in v.values())
            or v["receive_calls"] != commands or not 0 < v["requests"] <= commands
            or v["work_calls"] > v["requests"] or (not v["work_calls"] and v["work"])
            or v["work"] + v["receive"] + v["transport"] != v["stream"]
            or v["stream"] > v["elapsed"] or v["elapsed"] > (int(pinned[1]) + 1) * 1000):
        raise ValueError("inconsistent Telegram body timing counters")
    before = checked if checked >= 0 else pinned.start()
    return {"body_us": dict(v, between=v["elapsed"] - v["stream"]),
            **reading_intervals(log, v, row.end(), before)}


def valid_ahci_commands(total, commands, pairs, quads):
    """One DMA window for the whole stream, with a separate final block."""
    block = 256 << 10
    singles = (total + block - 1) // block
    small = (total + 65535) // 65536
    before_tail = singles - 1
    full_pairs = before_tail // 2
    full_quads, leftover = divmod(before_tail, 4)
    tail_pairs = leftover // 2
    return (commands, pairs, quads) in (
        (full_quads + tail_pairs + leftover % 2 + 1, tail_pairs, full_quads),
        (singles - full_pairs, full_pairs, 0), (singles, 0, 0), (small, 0, 0))


def body_transfers(log):
    """Count hardware completions, excluding the initial table sectors."""
    ahci, usb = "linux: Telegram AHCI body ", "linux: Telegram USB body "
    if ahci in log and usb in log:
        raise ValueError("conflicting Telegram transfer devices")
    tag = usb if usb in log else ahci
    if tag not in log:
        if BODY_US in log or READING in log:
            raise ValueError("Telegram body timings without a device")
        return {}
    body, length, physical = profile_geometry()
    first = ((length - body + 511) // 512) * 512
    sector = "linux: Telegram first sectors "
    pinned = "linux: Telegram desktop table pinned "
    middle = r" paired=(\d+)(?: quads=(\d+))?" if tag == ahci else ""
    hits = list(re.finditer("^" + tag + r"commands=(\d+)" + middle + r" bytes=(\d+)\r?$", log, re.M))
    start = re.search("^" + sector + rf"bytes={first}\r?$", log, re.M)
    end = re.search("^" + pinned + rf"bytes={length} elapsed_ms=(\d+)\r?$", log, re.M)
    if (len(hits) != 1 or any(log.count(key) != 1 for key in (sector, tag, pinned))
            or not start or not end or not start.end() < hits[0].start() < end.start()):
        raise ValueError("invalid Telegram body transfer order")
    total = physical - first
    small = (total + 65535) // 65536
    if tag == usb:
        commands, count = map(int, hits[0].groups())
        if count != total or commands != small:
            raise ValueError("inconsistent USB command or sector totals")
        return {"usb": dict(commands=commands, bytes=count),
                **body_times(log, commands, hits[0].end(), end)}
    commands, pairs, quads, count = map(int, hits[0].groups(default="0"))
    if count != total or not valid_ahci_commands(total, commands, pairs, quads):
        raise ValueError("inconsistent AHCI command or sector totals")
    ahci_counts = dict(commands=commands, paired=pairs, bytes=count)
    if quads:
        ahci_counts["quads"] = quads
    return {"ahci": ahci_counts, **body_times(log, commands, hits[0].end(), end)}


ADMISSION_FIELDS = ("identity", "request_log", "session", "root", "job", "load_log", "publish", "grant_log")


def vector_state(log):
    """Decode the boot CPU decision. Absence identifies a pre-vector log."""
    tag = "Orbita OS: user vector state "
    if tag not in log:
        return None
    row = re.search("^" + tag + r"avx=(true|false) avx2=(true|false) xcr0=(off|7)\r?$", log, re.M)
    if not row or log.count(tag) != 1 or 0 <= log.find(launch_tags(log)[0]) < row.start():
        raise ValueError("malformed, late or duplicate vector mode")
    avx, avx2, xcr0 = row.groups()
    if (avx == "true") != (xcr0 == "7") or (avx == "false" and avx2 == "true"):
        raise ValueError("inconsistent vector mode")
    return {"avx": avx == "true", "avx2": avx2 == "true", "xcr0": 7 if xcr0 == "7" else 0}


def serial_mode(log):
    """Accept older logs without a mode, but never infer a path from the CPU model."""
    prefix = "Orbita OS: COM1 tx_batch="
    if prefix not in log:
        return None
    row = re.search("^" + prefix + r"(1|16)(?: tx_mode=(byte|rep|kvm-out))?\r?$", log, re.M)
    if not row or log.count(prefix) != 1:
        raise ValueError("malformed or duplicate COM1 mode")
    size, mode = row.groups()
    if (mode is not None and ((size == "1") != (mode == "byte"))
            or 0 <= log.find(launch_tags(log)[0]) < row.start()):
        raise ValueError("inconsistent COM1 mode")
    return mode


def compact_admission(log, launcher, tcp):
    """TG1 is one synchronous record per event. Keep the PID, range and order checks."""
    if not launcher or any(old in log for old in (
            REQUEST, LOAD, GRANT, "desktop: admitted telegram ", "desktop: admission telegram ")):
        raise ValueError("mixed or unexpected Telegram launcher records")
    rows = list(re.finditer(r"^TG1 [^\r\n]*\r?$", log, re.M))
    n = 2 + int(tcp)
    if (len(rows) not in (n, n + 1) or len(rows) != log.count("TG1 ")
            or rows[0][0].rstrip("\r") != TG_REQUEST
            or (tcp and rows[2][0].rstrip("\r") != TG_GRANT)):
        raise ValueError("missing, duplicate or malformed TG1 launcher record")
    later = ("linux: Telegram progress visible", "linux: Telegram package read ",
             "linux: Telegram first sectors ", "linux: Telegram desktop table pinned",
             "linux: Telegram file check visible", "linux: verified profile=telegram ",
             "linux: Telegram mapped private root")
    if any(0 <= log.find(tag) < rows[-1].end() for tag in later):
        raise ValueError("TG1 launcher event after application activity")

    def numbers(row, prefix, count):
        match = re.fullmatch(prefix + " ".join([r"([0-9]{1,20})"] * count) + r"\r?", row[0])
        if not match or any(int(value) >= 1 << 64 for value in match.groups()):
            raise ValueError("invalid TG1 numeric record")
        return tuple(map(int, match.groups()))

    pid, mapping_ms, pages = numbers(rows[1], TG_LOAD, 3)
    if not 0 < pid < 1 << 32 or pages:
        raise ValueError("invalid TG1 PID or unexpected SDK pages")
    result = dict(admission_format="TG1", mapping_ms=mapping_ms, sdk_pages=pages)
    if len(rows) == n:  # Release image, no clock samples.
        return result
    job, request, trigger, *spans = numbers(rows[-1], "TG1 ns ", 3 + len(ADMISSION_FIELDS))
    parts = dict(zip(ADMISSION_FIELDS, spans))
    if (job != pid or not request or (trigger and trigger < request)
            or sum(spans) != request or (not tcp and parts["grant_log"])):
        raise ValueError("inconsistent TG1 launcher timings")
    result.update(admission_ns=dict(request=request, input=trigger or None), admission_parts_ns=parts)
    return result


def admission_timings(log, launcher, tcp):
    """Split the launcher request only. Input polling may have begun earlier."""
    if "TG1 " in log:
        return compact_admission(log, launcher, tcp)
    stamp = "desktop: admitted telegram "
    detail = "desktop: admission telegram "
    if stamp not in log and detail not in log:
        return {}
    times = re.search("^" + stamp + r"pid=(\d+) request_ns=(\d+) input_ns=(\d+)\r?$", log, re.M)
    if not times or log.count(stamp) != 1:
        raise ValueError("invalid or duplicate admission timestamp")
    job, request, trigger = map(int, times.groups())
    load = "desktop: load telegram pid="
    if (not launcher or not job or not request or (trigger and trigger < request)
            or re.findall("^" + load + r"(\d+)", log, re.M) != [str(job)]):
        raise ValueError("admission timestamp for the wrong window")
    result = dict(admission_ns=dict(request=request, input=trigger or None))
    if detail not in log:
        return result
    fields = ADMISSION_FIELDS
    pattern = r"pid=(\d+) ns" + "".join(rf" {field}=(\d+)" for field in fields)
    row = re.search("^" + detail + pattern + r"\r?$", log, re.M)
    later = ("linux: Telegram progress visible", "linux: Telegram package read ",
             "linux: Telegram desktop table pinned", "linux: verified profile=telegram ")
    if (not row or log.count(detail) != 1 or int(row[1]) != job
            or not log.index(load) < times.start() < row.start()
            or any(0 <= log.find(marker) < row.end() for marker in later)):
        raise ValueError("invalid Telegram admission breakdown or order")
    parts = dict(zip(fields, map(int, row.groups()[1:])))
    if sum(parts.values()) != request or (not tcp and parts["grant_log"]):
        raise ValueError("inconsistent Telegram admission intervals")
    result["admission_parts_ns"] = parts
    return result


PAIR_KEYS = ("attempts", "completed", "overlap", "peer_syscalls", "peer_timers", "failures")


def pair_counts(sample, snapshot):
    """Validate a joined pair of native stops against the containing job."""
    if set(sample) != set(PAIR_KEYS) or any(
            type(n) is not int or not 0 <= n < 1 << 64 for n in sample.values()):
        raise ValueError("invalid native pair counters")
    attempted, done, overlap, requests, timers, failed = (sample[k] for k in PAIR_KEYS)
    if (failed or not overlap <= done <= attempted or requests + timers != done
            or requests > snapshot["calls"] or timers > snapshot["timers"]
            or done * 2 > snapshot["calls"] + snapshot["timers"]):
        raise ValueError("inconsistent native pair counters")


def validate_pairs(samples, first, final):
    if set(samples) != {"first", "stop"}:
        raise ValueError("missing native pair snapshot")
    pair_counts(samples["first"], first)
    pair_counts(samples["stop"], final)
    delta = {k: samples["stop"][k] - samples["first"][k] for k in PAIR_KEYS}
    pair_counts(delta, {k: final[k] - first[k] for k in ("calls", "timers")})


def parallel_counts(log, first_at, stop_at, first, final):
    """No signal is expected from a kernel without parallel-quantum."""
    tag = "linux: Telegram parallel "
    if tag not in log:
        return None
    expr = "^" + tag + "(first|stop) " + " ".join(
        k + r"=(0|[1-9][0-9]{0,19})" for k in PAIR_KEYS) + r"\r?$"
    rows = list(re.finditer(expr, log, re.M))
    if (log.count(tag) != 2 or [r[1] for r in rows] != ["first", "stop"]
            or not first_at < rows[0].start() < stop_at < rows[1].start()
            < log.find("desktop job telegram exit=0 ")):
        raise ValueError("invalid native pair report order")
    samples = {r[1]: dict(zip(PAIR_KEYS, map(int, r.groups()[1:]))) for r in rows}
    validate_pairs(samples, first, final)
    return samples


def frame_submission(log, first, admission):
    """First changed scene submitted after the client buffer, on the BSP clock."""
    tag = "linux: Telegram submit "
    if tag not in log:
        return None  # Older kernels and the terminal path have no desktop clock.
    field = r"(0|[1-9][0-9]{0,19})"
    names = ("to_surface", "wait_scene", "scene", "total")
    row = re.search("^" + tag + "ns " + " ".join(k + "=" + field for k in names) + r"\r?$", log, re.M)
    stop = log.find("linux: Telegram stop ")
    if (not row or log.count(tag) != 1 or row.start() <= first
            or 0 <= stop < row.end() or admission is None):
        raise ValueError("missing direct launch or invalid submission order")
    elapsed = dict(zip(names, map(int, row.groups())))
    if (elapsed["to_surface"] < admission["request"] or not elapsed["wait_scene"]
            or elapsed["total"] >= 1 << 64
            or elapsed["total"] != sum(elapsed[k] for k in names[:-1])):
        raise ValueError("inconsistent submission times")
    return elapsed


def native_measurements(log, closed, launcher=False, tcp=False, keyboard=False, *, repeat=False, demand_medium=None):
    """Check the origin of the window independently of its pixels."""
    if tcp and (not closed or repeat):
        raise ValueError("TCP test requires a single launch and a clean close")
    request, load, grant = launch_tags(log)
    if log.count(grant) != int(tcp and launcher):
        raise ValueError("missing, duplicate or unexpected launcher TCP grant")
    if tcp and launcher and not (log.find(request)
                                 < log.find(grant) < log.find("linux: Telegram mapped private root")):
        raise ValueError("misordered launcher TCP grant")
    if log.count("linux: Telegram mapped private root sdk=0 network=") != 1:
        raise ValueError("expected exactly one Telegram network decision")
    if keyboard and not closed:
        raise ValueError("keyboard proof requires a clean close")
    if not tcp and "linux: Telegram tcp " in log:
        raise ValueError("unexpected network grant on an offline launch")
    if repeat and (not closed or not launcher or any(s in log for s in (
            "UEFI entry reached", NATIVE_CHECKS[0], "linux: Telegram verified ",
            "linux: Telegram verification blocks=", "linux: Telegram idle ",
            "linux: Telegram package read "))):
        raise ValueError("a warm launch must reuse the already verified boot volume")
    demand = demand_medium is not None
    if demand:
        if not (closed and launcher and not tcp and not repeat):
            raise ValueError("library demand requires one cold offline session")
        library_reads(log, demand_medium)
    elif any(tag in log for tag in (SECTOR_TAG, DEMAND_TAG, PRIMARY_TAG, READONLY_TAG, PAGING_TAG, WINDOW_TAG, CLUSTER_TAG, REUSE_TAG, BORROW_TAG)):
        raise ValueError("unexpected library demand firmware")
    checks = native_checks(tcp, compact=load == TG_LOAD, demand=demand)
    if repeat:
        checks = checks[1:]
    if any(key not in log for key in checks) or any(
            key in log for key in ("desktop: load elf pid=", "pkg install finished",
                                  "[app] elf:", "kernel fault", "linux: Telegram stopped:")):
        raise ValueError("unexpected Telegram launch path")
    if launcher and (log.count(request) != 1
                     or any(key in log for key in ("desktop: load terminal pid=",
                                                  "desktop: builtin terminal opened ",
                                                  "desktop: workspace terminal "))):
        raise ValueError("unexpected terminal or missing Telegram launcher request")
    if demand:
        loaded = re.search(r"^linux: Telegram mapped private root sdk=0 network=offline "
                           r"elapsed_ms=(\d+)\r?$", log, re.M)
    else:
        loaded = re.search(r"verified profile=telegram files=(\d+) mount_ms=(\d+)", log)
    if not loaded or (not demand and int(loaded[1]) < 1):
        raise ValueError("missing verified Telegram profile")

    loaded_ms = int(loaded[1] if demand else loaded[2])

    def snapshot(phase):
        records = list(re.finditer(
            rf"^linux: Telegram {phase} elapsed_ms=(\d+) calls=(\d+) timers=(\d+) enosys=(\d+) "
            r"clients=(\d+) protocol_errors=(\d+) frames=(\d+) releases=(\d+) ", log, re.M))
        if len(records) != 1:
            raise ValueError(f"expected exactly one Telegram {phase} snapshot")
        row = dict(zip(("elapsed_ms", "calls", "timers", "enosys", "clients",
                        "protocol_errors", "frames", "releases"), map(int, records[0].groups())))
        if (row["enosys"] or row["protocol_errors"] or not row["calls"]
                or not row["clients"] or row["elapsed_ms"] < loaded_ms):
            raise ValueError(f"incomplete Telegram {phase} snapshot: {row}")
        if "linux: Telegram leader " in log:
            tag = f"linux: Telegram leader {phase} "
            fields = (r"turns=(\d+)(?: batches=(\d+)"
                      r"(?: limit=(128|256)(?: batch_turns=(\d+))?)?)?\r?$")
            markers = list(re.finditer("^" + tag + fields, log, re.M))
            if (len(markers) != 1 or log.count(tag) != 1 or markers[0].start() <= records[0].start()
                    or int(markers[0][1]) > min(512, row["timers"])):
                raise ValueError(f"invalid Telegram {phase} leader turns")
            row["leader_turns"] = int(markers[0][1])
            if markers[0][2] is not None:
                handoffs = int(markers[0][2])
                if markers[0][3] is not None:
                    row["batch_limit"] = int(markers[0][3])
                if handoffs > min(row.get("batch_limit", 128), row["calls"] // 65):
                    raise ValueError(f"invalid Telegram {phase} batch handoffs")
                row["batch_handoffs"] = handoffs
                if markers[0][4] is not None:
                    extra = int(markers[0][4])
                    # Each extra turn follows one ordinary extension and
                    # consumes a distinct completed worker handoff.
                    if row["batch_limit"] != 128 or extra > min(handoffs, row["leader_turns"] // 2):
                        raise ValueError(f"invalid Telegram {phase} batch turns")
                    row["batch_turns"] = extra
        if (counts := scheduled(log, phase, row["calls"])) is not None:
            row["scheduled"] = counts
        if (cost := surface_costs(log, phase, row["frames"])) is not None:
            row["surface"] = cost
        return records[0].start(), row

    when, first = snapshot("first")
    if when < loaded.end() or first["frames"] != 1:
        raise ValueError("inconsistent Telegram first frame")
    result = dict(first)
    if demand:
        result["library_reads"] = demand_medium["phases"]
        if demand_medium.get("demand_primary"):
            result["primary_pages"] = demand_medium["primary_pages"]
            if "primary_costs" in demand_medium:
                result["primary_costs"] = demand_medium["primary_costs"]
        result["library_mapped_ms"] = loaded_ms
    else:
        result.update(files=int(loaded[1]), mount_ms=int(loaded[2]))
    cpus = re.findall(r"^Orbita OS: smp AP bring-up started_cpus=(\d+) firmware_aps=\d+\r?$", log, re.M)
    if len(cpus) == 1:
        result["online_cpus"] = int(cpus[0])
    result["first_frame_ms"] = result.pop("elapsed_ms")
    if (pinned := pinned_code(log, loaded.end(), when)) is not None:
        result["pinned_rx_bytes"] = pinned
    if not demand and (phases := process_phases(log, result["mount_ms"], result["first_frame_ms"])) is not None:
        result["phases_ms"] = phases
    if (intervals := launch_intervals(log)) is not None:
        result["native_launch_us"] = intervals
    if (profile := runtime_profile(log, intervals, when, first["timers"])) is not None:
        result["runtime_us"] = profile
    if (entries := enter_profile(log, first["timers"], first.get("scheduled"), profile)) is not None:
        result["runtime_us"]["by_stop"] = entries
    if (wayland := wayland_profile(log, first, profile)) is not None:
        result["runtime_us"]["by_wayland"] = wayland
    if (gaps := desktop_intervals(log, intervals)) is not None:
        result["desktop_gaps_us"] = gaps
    if (frames := draw_intervals(log, gaps)) is not None:
        result["desktop_draw_us"] = frames
    proofs = re.findall(r"^linux: Telegram verification blocks=(\d+) main=(\d+) "
                        r"offloaded=(\d+) workers=(\d+)\r?$", log, re.M)
    if "linux: Telegram verification blocks=" in log:
        if len(proofs) != 1:
            raise ValueError("missing or repeated parallel verification totals")
        blocks, main, other, workers = map(int, proofs[0])
        if not blocks or not workers or not main or main + other != blocks:
            raise ValueError("inconsistent parallel verification totals")
        result["verification"] = dict(blocks=blocks, main=main, offloaded=other, workers=workers)
    prefix_tag = "linux: Telegram read verification "
    if prefix_tag in log:
        matches = list(re.finditer(
            "^" + prefix_tag + r"prefix=(\d+) blocks=(\d+)(?: main=(\d+))?\r?$", log, re.M))
        finish = log.find("linux: Telegram verification blocks=")
        if (len(matches) != 1 or log.count(prefix_tag) != 1 or "verification" not in result
                or not matches[0].end() < finish < loaded.start()):
            raise ValueError("invalid ordering of verification during disk read")
        early, count, inline = map(int, matches[0].groups(default="0"))
        proof = result["verification"]
        # The last block always remains for the post-read verifier. Only
        # contiguous successes count, including any inline checks.
        if (count != proof["blocks"] or not 0 < early < count
                or not 0 <= early - inline <= proof["offloaded"]
                or inline >= proof["main"] or (matches[0][3] and not inline)):
            raise ValueError("inconsistent read verification prefix")
        proof["during_read"] = early
        if inline:
            proof["main_during_read"] = inline
    if demand:
        result.update(reading_intervals(log, None, log.index(DEMAND_TAG + "inventory "),
                                        log.index(DEMAND_TAG + "loading ")))
    elif transfers := body_transfers(log):
        if repeat:
            raise ValueError("unexpected application transfer on relaunch")
        result.update(transfers)
    dma_tag = "linux: Telegram DMA verification "
    if dma_tag in log:
        hits = list(re.finditer("^" + dma_tag + r"prefix=(\d+)\r?$", log, re.M))
        finish = log.find("linux: Telegram verification blocks=") if proofs else loaded.start()
        if (len(hits) != 1 or log.count(dma_tag) != 1 or prefix_tag in log
                or not hits[0].end() < finish):
            raise ValueError("invalid DMA verification order")
        checked = int(hits[0][1])
        if checked < 1 or (proofs and checked > result["verification"]["main"]):
            raise ValueError("inconsistent main CPU verification prefix")
        result["dma_verified_blocks"] = checked
    if any(token in log for token in ("linux: Telegram idle ", "linux: Telegram prepared in dock",
                                        "linux: Telegram left standby")):
        raise ValueError("the launch must not use background preparation")
    result.update(admission_timings(log, launcher, tcp))
    if (elapsed := frame_submission(log, when, result.get("admission_ns"))) is not None:
        result["submission_ns"] = elapsed
    if (mode := serial_mode(log)) is not None:
        result["serial_mode"] = mode
    if (vectors := vector_state(log)) is not None:
        result["vectors"] = vectors
    if closed:
        stop, final = snapshot("stop")
        if (counters := fork_counters(log, stop)) is not None:
            result["private_fork"] = counters
        if "leader_turns" in first and (
                first["leader_turns"] != final["leader_turns"]
                or first.get("batch_handoffs") != final.get("batch_handoffs")
                or first.get("batch_limit") != final.get("batch_limit")
                or first.get("batch_turns") != final.get("batch_turns")
                or log.count("linux: Telegram leader ") != 2
                or log.index("linux: Telegram leader first ") >= stop
                or log.index("linux: Telegram leader stop ") >= log.find("desktop job telegram exit=")):
            raise ValueError("the Telegram leader budget changed after first frame")
        jobs = re.findall(r"^desktop job telegram exit=(-?\d+) ", log, re.M)
        if jobs != ["0"] or log.find("desktop job telegram exit=0 ") < stop:
            raise ValueError("the Telegram job did not close normally")
        if (stop <= when or final["frames"] < 2 or final["releases"] < 4
                or any(final[key] < first[key] for key in
                       ("elapsed_ms", "calls", "timers", "releases"))):
            raise ValueError("inconsistent Telegram shutdown counters")
        if keyboard:
            keys = re.findall(r"^linux: Telegram keyboard stop strokes=(\d+)\r?$", log, re.M)
            if keys != ["1"] or final["releases"] < 5:
                raise ValueError("expected one delivered Escape and a second Settings visit")
            final["keys"] = 1
        if ("scheduled" in first) != ("scheduled" in final) or (
                "scheduled" in first and any(final["scheduled"][key] < first["scheduled"][key]
                                           for key in ("local", "stops"))):
            raise ValueError("inconsistent scheduler snapshots")
        result["stop"] = final
        if (pairs := parallel_counts(log, when, stop, first, final)) is not None:
            result["parallel"] = pairs
        if wayland and "leader_timers" in wayland["connect"]:
            paired = sum(row["leader_timers"]["paired"] for row in wayland.values())
            if paired != (pairs["first"]["peer_timers"] if pairs else 0):
                raise ValueError("paired leader timers differ from parallel report")
    if tcp:
        for phase in ("first", "stop"):
            matches = re.findall(
                rf"^linux: Telegram tcp {phase} started=(\d+) connected=(\d+) sent=(\d+) "
                r"received=(\d+) denied=(\d+)\r?$", log, re.M)
            if len(matches) != 1:
                raise ValueError(f"missing or repeated TCP counters for {phase}")
            fields = ("started", "connected", "sent", "received", "denied")
            counts = dict(zip(fields, map(int, matches[0])))
            if counts["connected"] > counts["started"] or (
                    not counts["connected"] and (counts["sent"] or counts["received"])):
                raise ValueError(f"inconsistent TCP counters for {phase}")
            if phase == "stop" and (not counts["started"] or any(
                    counts[f] < result["tcp_first"][f] for f in fields)):
                raise ValueError("TCP test did not observe a connection attempt or lost counters")
            result["tcp_" + phase] = counts
        options = re.findall(
            r"^linux: Telegram ip stop stream=(\d+) dgram=\d+ netlink=\d+ interface=\d+ "
            r"connect=(\d+) bind_errors=(\d+) option_errors=(\d+) ", log, re.M)
        if len(options) != 1:
            raise ValueError("missing or repeated socket option totals")
        streams, attempts, binds, errors = map(int, options[0])
        if not streams or attempts < counts["started"] or binds or errors:
            raise ValueError(f"incomplete IP setup or unsupported socket options: {options[0]}")
        result["ip_stop"] = dict(streams=streams, attempts=attempts, bind_errors=binds,
                                 option_errors=errors)
    return result


def relaunch_measurements(initial, again, *, keyboard=False):
    """Prove one boot, a cold mount and two independent, clean process lifetimes."""
    if (initial.count("UEFI entry reached") != 1 or initial.count(NATIVE_CHECKS[0]) != 1
            or initial.count("linux: Telegram verified 100%") != 1):
        raise ValueError("missing first boot or cold verification")
    first = native_measurements(initial, True, launcher=True, keyboard=keyboard)
    second = native_measurements(again, True, launcher=True, keyboard=keyboard, repeat=True)

    def process(part):
        _, load, _ = launch_tags(part)
        runs = re.findall("^" + load + r"(\d+)\b", part, re.M)
        opened = re.findall(r"^desktop: native window opened telegram pid=(\d+)\b", part, re.M)
        exited = re.findall(r"^desktop job telegram exit=0 .*?\bpid=(\d+)\b", part, re.M)
        if (len(runs) != 1 or runs != opened or runs != exited or not int(runs[0])
                or part.count("linux: verified profile=telegram ") != 1):
            raise ValueError("inconsistent Telegram process identity or mounts")
        return int(runs[0])

    cold, warm = process(initial), process(again)
    if cold == warm or second["files"] != first["files"]:
        raise ValueError("expected a new process with the same profile")
    return dict(first_pid=cold, second_pid=warm, guest_timings=second,
                mount_saved_ms=first["mount_ms"] - second["mount_ms"],
                first_frame_saved_ms=first["first_frame_ms"] - second["first_frame_ms"])


def read_counts(qmp, device):
    """Cumulative backend I/O, independent of the guest's serial messages."""
    rows = [r["stats"] for r in qmp.call("query-blockstats") if r.get("device") == device]
    if len(rows) != 1 or rows[0]["wr_bytes"] or rows[0]["wr_operations"]:
        raise ValueError(f"missing, ambiguous or modified application medium {device}")
    return rows[0]["rd_bytes"]


def check_direct_source(log, native, demand=False):
    """Identify the selected source before accepting a client picture."""
    if demand:
        markers = [DEMAND_TAG + name + " " for name in ("inventory", "loading", "mapped")]
        markers += ["linux: Telegram mapped private root sdk=0 network=offline ",
                    "linux: Wayland view presented "]
        if (not native or any(log.count(tag) != 1 for tag in markers[:-1])
                or not all(log.find(a) < log.find(b) for a, b in zip(markers, markers[1:]))
                or "linux: verified profile=" in log or "[app] elf: ready profile=" in log
                or "linux: Telegram desktop table pinned " in log or "pkg install finished" in log):
            raise ValueError("missing direct launch from the library source")
    else:
        prepared = "linux: verified profile=" if native else "[app] elf: ready profile="
        if (prepared + "telegram " not in log or "pkg install finished" in log or DEMAND_TAG in log):
            raise ValueError("missing direct launch from the prepared disk")


def opening_events(log, transfer):
    """The first disk read may precede the attachment of the system window."""
    marks = {"open": "desktop: native window opened telegram pid=",
             "first_read": "linux: Telegram package read "}
    if transfer:
        marks["first_transfer"] = "linux: Telegram first sectors bytes="
    return [name for pos, name in sorted((log.find(s), k) for k, s in marks.items()) if pos >= 0]


def on_demand(log, medium):
    """Require one complete on-demand read between kernel admission and mapping."""
    device = medium["device"]
    path = {"live": "/TELEGRAM.ORB", "p": "/pkg/telegram.ready"}[device]
    body, length, expected = profile_geometry()
    medium.update(body_transfers(log))
    request, load, grant = launch_tags(log)
    if load == TG_LOAD:
        compact_admission(log, True, grant in log)
    markers = (
        "linux: Telegram launch source registered",
        request, load,
        "linux: Telegram progress visible",
        f"linux: Telegram package read path={path} bytes={length}",
        f"linux: Telegram desktop table pinned bytes={length} elapsed_ms=",
        "linux: Telegram file check visible", "linux: Telegram verified 100%",
        "linux: Telegram mapped private root",
    )
    positions = [log.find(key) for key in markers]
    if (positions != sorted(positions) or any(log.count(key) != 1 for key in markers)
            or log.count("linux: Telegram package read ") != 1
            or log.count("linux: Telegram desktop table pinned") != 1
            or "usb: reading TELEGRAM.ORB" in log):
        raise ValueError("invalid cold-read sequence or early application activity")
    # Non-instrumented firmware omits the first successful transfer record.
    if "linux: Telegram first sectors " in log:
        received = re.findall(r"^linux: Telegram first sectors bytes=(\d+)\r?$", log, re.M)
        pos = log.index("linux: Telegram first sectors ")
        if (len(received) != 1 or log.count("linux: Telegram first sectors ") != 1
                or int(received[0]) != ((length - body + 511) // 512) * 512
                or not positions[4] < pos < positions[5]):
            raise ValueError("unexpected first application read")
        medium["first_bytes"] = int(received[0])
        events = opening_events(log, True)
        if "open" in events:
            if events == ["first_read", "first_transfer", "open"]:
                medium["header_before_open"] = True
            elif events != ["open", "first_read", "first_transfer"]:
                raise ValueError("window opened inside the initial synchronous transfer")
    before = medium["before_enter"]
    delta = medium["after_read"] - before
    # Allow FAT metadata but never enough slack for a second copy.
    if (not 0 <= before < expected or before != medium["before_menu"]
            or not expected <= delta < expected + (8 << 20)):
        raise ValueError(f"unexpected backend read counts for launch: {medium}")
    medium.update(read_bytes=delta, file_bytes=length, metadata_bytes=delta - expected)
    print(f"ON_DEMAND_READ_PASS device={device} before={before} delta={delta} file={length}", flush=True)


def desktop(qmp, out: Path, serial: Path, helper, timeout, profile="telegram",
            *, timings=None, stats=False, settings=False, record=False, preview=False, direct=False,
            native=False, launcher=False, tcp=False, keyboard=False, offset=0, restore=False, medium=None,
            require_cold=False, quick_input=False, folder=False, frame_events=None):
    program = "telegram" if native else "elf"
    prefix = "linux:" if native else "[app] elf:"
    direct = direct or native
    if (settings or record or preview) and profile != "telegram":
        raise ValueError("settings proof is only available for offline Telegram")
    if tcp and (not native or not settings or offset or restore or preview or record):
        raise ValueError("TCP proof needs one native launch, Settings and clean shutdown")
    if offset and not (native and launcher and settings and offset > 0):
        raise ValueError("relaunch needs the native launcher and teardown checks")
    if restore and not (profile == "telegram" and native and launcher and settings
                        and not tcp and not record):
        raise ValueError("dock proof needs an offline native launcher and Settings test")
    cold = (profile == "telegram" and native and launcher and settings
            and not (offset or restore or preview or record))
    demand = medium is not None and medium.get("mode") == "demand-libraries"
    if demand and (not require_cold or tcp or medium.get("device") != "p"):
        raise ValueError("library demand requires the cold offline application disk")
    if quick_input and not require_cold:
        raise ValueError("short input requires instrumented cold launch")
    if require_cold and not (cold and medium is not None):
        raise ValueError("first transfer timing needs an instrumented cold boot")
    launch_command = desktop_command(profile, stats, direct, tcp)
    if folder:
        if (profile != "telegram" or not native or not settings or launcher or tcp or offset
                or restore or medium or require_cold or preview or record or stats or keyboard or quick_input):
            raise ValueError("a folder needs one separate offline Telegram session")
        launch_command = "bg --window-home /home/user/orbdata telegram"
    gui = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))
    until = time.monotonic() + timeout

    def wait(marker, max_s, alternate=None):
        def reached(log):
            log = log[offset:]
            if (profile == "gdbus" and "[app] elf: gdbus exit=" in log
                    and "[app] elf: gdbus exit=0 notifications=1" not in log):
                raise ValueError("GDBus did not obtain an accepted notification")
            if f"desktop job {program} exit=" in log or "kernel fault" in log:
                raise ValueError(f"{program} exited before completing desktop proof")
            return marker in log or (alternate is not None and alternate in log)

        return helper["wait_for"](serial, min(until - time.monotonic(), max_s), reached, marker,
                                  interval=.01 if cold else .20)[offset:]

    def key(*names, hold=145):
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in names],
                 **{"hold-time": hold})

    def command(value):
        gui["type_console_text"](value, key)
        # Flush the text before Return. The command completion markers
        # below also cover long mount times with no intervening GUI frame.
        gui["wait_for_gui_cycles"](serial, 1)
        t = time.monotonic_ns()
        key("ret")
        return t

    def note(name, since, observed=None):
        # Includes QMP dispatch, scheduling and host-side serial log polling.
        elapsed_ms = ((time.monotonic_ns() if observed is None else observed) - since) / 1_000_000
        if timings is not None:
            timings[name] = round(elapsed_ms, 3)
        print(f"host monotonic {profile} {name} ms={elapsed_ms:.3f}", flush=True)

    def picture_note(name, since, previous, sample):
        if frame_events is not None:
            frame_events[name] = FRAME["bounds"](since, previous, sample)
        note(name, since, sample.finish)

    def timed_click(target, name, ready):
        press, release = click_edges(qmp, *target)
        _, previous, sample = first_picture(
            capture, "first-" + name, ready, min(until, time.monotonic() + 120))
        picture_note("release_to_" + name, release, previous, sample)
        return press

    def capture(name, *, timed=False):
        path = out / (name + ".ppm")
        sample = FRAME["screendump"](qmp, path, timed=timed)
        frame = helper["read_ppm"](path)
        if frame[:2] != (1920, 1080):
            raise ValueError("expected a single 1920x1080 guest output")
        return (frame, sample) if timed else frame

    if not offset:
        wait("gui first frame", 180)
    else:
        # The last click ended on the old window's close glyph. Clear
        # its hover before the second window is placed in the same slot.
        move(qmp, 1440, 833)
    gui["wait_for_gui_cycles"](serial, 2)
    if launcher:
        if not native:
            raise ValueError("unregistered desktop launcher")
        if medium is not None:
            medium["before_menu"] = read_counts(qmp, medium["device"])
        key("meta_l")
        gui["wait_for_gui_cycles"](serial, 2)
        gui["type_console_text"]("telegram", key)
        gui["wait_for_gui_cycles"](serial, 2)
        capture("launcher")
        if not offset:
            prior = serial.read_text(errors="replace")
            if any(mark in prior for mark in ("TG1 ", REQUEST, LOAD, "linux: Telegram idle ",
                                               "linux: Telegram verified ", "linux: Telegram prepared in dock",
                                               "linux: Telegram package read ", "linux: Telegram desktop table pinned",
                                               "usb: reading TELEGRAM.ORB", "linux: Telegram file check visible",
                                               "linux: Telegram mapped private root", "desktop: admitted telegram ")):
                raise RuntimeError("Telegram activity before launcher confirmation")
        def before_confirm():
            if medium is not None:
                medium["before_enter"] = read_counts(qmp, medium["device"])

        if tcp:
            # Centre of the explicit one-shot action at 1920x1080, stock grid.
            # Compare sectors through button-down, then time from release.
            _, launch = click_edges(qmp, 1140, 398, hold=.25, before_release=before_confirm)
        else:
            before_confirm()
            launch = time.monotonic_ns()
            key("ret")
    else:
        key("ctrl", "alt", "t")
        helper["wait_for"](serial, 90, lambda log: any(marker in log for marker in
            ("desktop: workspace terminal ", "desktop: builtin terminal opened ")), "terminal")
        gui["wait_for_gui_cycles"](serial, 1)
        if not direct:
            install = command("pkg install elf")
            wait("pkg install finished Ok(100)", 95)
            note("install_to_ready", install)
            gui["wait_for_gui_cycles"](serial, 1)
        if folder:
            command("mkdir orbdata")
            gui["wait_for_gui_cycles"](serial, 2)
            command("echo orbita > orbdata/seed")
            gui["wait_for_gui_cycles"](serial, 2)
            capture("folder")
        launch = command(launch_command)
    wait(f"desktop: load {program} pid=", 180, TG_LOAD if native and launcher else None)
    note("launch_to_load", launch)
    if medium is None:
        opened = wait(f"desktop: native window opened {program} pid=", timeout)
        note("launch_to_open", launch)
    else:
        # Poll both markers together so neither timestamp is charged with
        # waiting for the other. Marks first observed in one poll share time.
        observed = set()

        def opened_and_read(text):
            segment = text[offset:]
            if "desktop job telegram exit=" in segment or "kernel fault" in segment:
                raise ValueError("client stopped during initial disk read")
            seen = time.monotonic_ns()
            events = opening_events(segment, require_cold and not demand)
            if demand:
                if "linux: Telegram desktop table pinned " in segment:
                    raise ValueError("firmware did not enable library demand")
                if DEMAND_TAG + "inventory " in segment:
                    events.append("inventory")
            for mark in events:
                if mark not in observed:
                    observed.add(mark)
                    note("launch_to_" + mark, launch, seen)
            return len(observed) == 2 + int(require_cold)

        opened = helper["wait_for"](serial, min(until - time.monotonic(), timeout),
                                    opened_and_read, "system window and first disk request",
                                    interval=.01 if cold else .20)[offset:]
        capture("reading")
        if demand:
            medium["after_inventory"] = read_counts(qmp, medium["device"])
            wait(DEMAND_TAG + "loading ", timeout)
            note("launch_to_base_files", launch)
            medium["after_loading"] = read_counts(qmp, medium["device"])
        else:
            wait("linux: Telegram desktop table pinned bytes=", timeout)
            note("launch_to_volume", launch)
            medium["after_read"] = read_counts(qmp, medium["device"])
    if native and ("linux: Telegram progress visible" in opened or medium is not None):
        # Verification and waiting are system surfaces. Neither counts as
        # a frame from Telegram.
        # Status screenshots are evidence only. Do not wait for a periodic
        # multi-second statistics line before looking for actual client output.
        if not cold:
            gui["wait_for_gui_cycles"](serial, 1)
        capture("preparing")
        mapped = wait("linux: Telegram mapped private root", timeout)
        note("launch_to_mapped", launch)
        if demand:
            if DEMAND_TAG + "mapped " not in mapped:
                raise ValueError("missing library mapping counters")
        elif medium is not None:
            on_demand(mapped, medium)
        if "linux: Wayland view presented " not in mapped:
            if not cold:
                gui["wait_for_gui_cycles"](serial, 1)
            capture("opening")
    if profile == "gdbus":
        wait("[app] elf: gdbus ready", 60)
        note("launch_to_ready", launch)
        gui["wait_for_gui_cycles"](serial, 2)
        capture("gdbus-ready")
        send = time.monotonic_ns()
        key("ret")
        log = wait("[app] elf: gdbus exit=0 notifications=1", 120)
        note("send_to_exit", send)
        gui["wait_for_gui_cycles"](serial, 1)
        capture("gdbus-sent")
        if log.count("UEFI entry reached") != 1 or log.count("desktop: load elf pid=") != 1:
            raise ValueError("inconsistent GDBus proof")
        return log

    log = wait(f"{prefix} Wayland view presented ", timeout)
    client = f"{prefix} Wayland client decorations negotiated" in log
    note("launch_to_frame", launch)
    if direct:
        check_direct_source(log, native, demand or (folder and DEMAND_TAG in log))

    def settled():
        # Shell placement and the client's first configure can arrive on
        # different frames. Use only a repeated, freshly calibrated target.
        previous = prior = None
        for _ in range(80 if cold else 8):
            if cold:
                time.sleep(.05)
            else:
                gui["wait_for_gui_cycles"](serial, 1)
            frame, stamp = capture("welcome", timed=True)
            candidate = welcome_button(frame)
            buttons = client_buttons(frame) if client else None
            if candidate and (not client or buttons) and previous == (candidate, buttons):
                if cold:
                    picture_note("launch_to_stable_controls", launch, prior, stamp)
                return frame, candidate, buttons
            previous, prior = (candidate, buttons), stamp
        raise ValueError("no stable Start Messaging button and title controls")

    if restore or cold:
        _, prior, stamp = first_picture(capture, "first-visible", welcome_button, min(until, time.monotonic() + 90))
        picture_note("launch_to_visible", launch, prior, stamp)
    before, button, title = settled()
    if restore:
        owner = same_window(log)
        target = dock_indicator(before)
        if not target:
            raise ValueError("ambiguous active dock indicator")
        _, released = click_edges(qmp, *target)
        hidden, prior, stamp = first_picture(
            capture, "minimized",
            lambda f: transition(before, f, button) > .70 and not welcome_button(f),
            min(until, time.monotonic() + 90))
        picture_note("release_to_minimized", released, prior, stamp)
        move(qmp, 1440, 833)
        gui["wait_for_gui_cycles"](serial, 1)
        if same_window(serial.read_text(errors="replace")[offset:]) != owner:
            raise ValueError("lost minimized process")
        _, released = click_edges(qmp, *target)
        _, prior, stamp = first_picture(
            capture, "restored",
            lambda f: transition(hidden, f, button) > .70 and transition(before, f, button) < .08
            and restored_button(button, welcome_button(f)),
            min(until, time.monotonic() + 90))
        picture_note("release_to_restored", released, prior, stamp)
        move(qmp, 1440, 833)
        original = button
        before, button, title = settled()
        if not restored_button(original, button):
            raise ValueError("restored near the target but settled on a different welcome")
        if same_window(serial.read_text(errors="replace")[offset:]) != owner:
            raise ValueError("new process after dock restore")
        print(f"TELEGRAM_RESTORE_PASS pid={owner} same process, visible welcome", flush=True)
    if preview:
        target = dock_indicator(before)
        if not target:
            raise ValueError("ambiguous active dock indicator")
        move(qmp, *target)
        gui["wait_for_gui_cycles"](serial, 3)
        capture("dock")
        move(qmp, 1440, 833)
        before, button, title = settled()
    x, y, _ = button
    if record:
        record_click(qmp, capture, out, before, button)
    else:
        press, release = welcome_input(qmp, x, y, quick_input)
        if cold:
            note("launch_to_input_down", launch, press)
            note("launch_to_input_up", launch, release)
    log = wait(f"{prefix} Wayland view updated after pointer input", 140)
    # A movie deliberately samples frames before checking the serial marker.
    if not record:
        observed = time.monotonic_ns()
        note("press_to_repaint", press, observed)
        note("release_to_repaint", release, observed)
        if cold:
            note("launch_to_input_repaint", launch, observed)
            _, prior, stamp = first_picture(
                capture, "first-login",
                lambda frame: (transition(before, frame, button) >= .15 and past_header(frame, button)
                               and not welcome_button(frame) and login_controls(frame, button, title)),
                min(until, time.monotonic() + 120))
            picture_note("release_to_login", release, prior, stamp)
            picture_note("launch_to_login", launch, prior, stamp)
    def samples(count):
        return visual_samples(count, cold, until, lambda: gui["wait_for_gui_cycles"](serial, 2))

    complete = 0
    controls = None
    for _ in samples(40):
        after = capture("after-click")
        change = transition(before, after, button)
        if change >= .15 and past_header(after, button):
            complete += 1
            if complete >= 3 and not welcome_button(after):
                if not settings:
                    break
                calibrated = login_controls(after, button, title)
                if calibrated and calibrated == controls:
                    break
                controls = calibrated
            else:
                controls = None
        else:
            complete = 0
            controls = None
    else:
        if settings and complete >= 3:
            raise ValueError("missing stable Settings and outer close controls")
        raise ValueError("welcome animation did not finish after the first click")
    load = launch_tags(log)[1] if native else f"desktop: load {program} pid="
    if (log.count("UEFI entry reached") != int(not offset)
            or log.count(load) != 1
            or not re.search(re.escape(prefix) + r" Wayland view presented \d{1,4}x\d{1,4}", log)):
        raise ValueError("inconsistent standalone desktop proof")
    print(f"Welcome button at {x},{y}, changed fraction {change:.3f}", flush=True)
    if settings:
        if not controls:
            raise ValueError("missing distinct Settings and outer close controls")
        link, outer, title = controls

        def open_panel(again=False):
            if restore or (cold and client):
                press = timed_click(
                    link, "reopened" if again else "settings",
                    lambda f: client_buttons(f) == title and transition(after, f, button) > .12
                    and panel_close(f, button, title) and not settings_target(f, button, title))
            elif record and not again:
                press = record_click(
                    qmp, capture, out, after, button, name="settings", target=link,
                    done=lambda f: transition(after, f, button) > .25)
            else:
                press = click(qmp, *link)
            complete = 0
            previous = None
            for _ in samples(20):
                panel, stamp = capture("settings-reopened" if again else "settings", timed=True)
                current = client_buttons(panel) if client else close_target(panel, button)
                if (not settings_target(panel, button, title) and transition(after, panel, button) > .12
                        and current == (title or outer)):
                    complete += 1
                    if complete >= 2:
                        break
                else:
                    complete = 0
                previous = stamp
            else:
                raise ValueError("Settings did not open")
            picture_note("reopen_to_panel" if again else "settings_to_panel", press, previous, stamp)
            return panel

        panel = open_panel()
        if keyboard:
            if not client or not panel_close(panel, button, title):
                raise ValueError("no focused Settings panel for keyboard proof")
            press = time.monotonic_ns()
            key("esc", hold=75)
            prior = None
            for _ in samples(24):
                escaped, stamp = capture("escaped", timed=True)
                if (client_buttons(escaped) == title and settings_target(escaped, button, title)
                        and transition(after, escaped, button) < .04):
                    break
                prior = stamp
            else:
                raise ValueError("Escape did not dismiss Settings")
            picture_note("escape_to_login", press, prior, stamp)
            panel = open_panel(again=True)
        if client:
            dismiss = panel_close(panel, button, title)
            if not dismiss:
                raise ValueError("could not identify the Settings card close glyph")
            if restore or cold:
                press = timed_click(
                    dismiss, "returned",
                    lambda f: client_buttons(f) == title and settings_target(f, button, title)
                    and transition(after, f, button) < .04)
            elif record:
                press = record_click(
                    qmp, capture, out, panel, button, name="dismiss", target=dismiss,
                    done=lambda f: transition(after, f, button) < .04)
            else:
                press = click(qmp, *dismiss)
            prior = None
            for _ in samples(15):
                returned, stamp = capture("returned", timed=True)
                if (client_buttons(returned) == title
                        and settings_target(returned, button, title)
                        and transition(after, returned, button) < .04):
                    break
                prior = stamp
            else:
                raise ValueError("Settings did not close")
            picture_note("dismiss_to_login", press, prior, stamp)
        if restore or (cold and client):
            press = timed_click(
                outer, "closed",
                lambda f: not client_buttons(f) and transition(after, f, button) > .70
                and transition(panel, f, button) > .27)
        elif record:
            press = record_click(
                qmp, capture, out, after, button, name="close", target=outer,
                done=lambda f: transition(after, f, button) > .70)
        else:
            press = click(qmp, *outer)
        prior = None
        for _ in samples(12):
            closed, stamp = capture("closed", timed=True)
            current = client_buttons(closed) if client else close_target(closed, button)
            if (not current and transition(after, closed, button) > .70
                    and transition(panel, closed, button) > .27):
                break
            prior = stamp
        else:
            raise ValueError("Orbita window did not close")
        picture_note("close_to_desktop", press, prior, stamp)
        if native:
            def stopped(txt):
                return re.search(r"^desktop job telegram exit=.*\n", txt[offset:], re.M)

            log = helper["wait_for"](serial, 120, stopped, "Telegram process teardown")[offset:]
            if demand:
                medium["after_read"] = read_counts(qmp, medium["device"])
    return log
