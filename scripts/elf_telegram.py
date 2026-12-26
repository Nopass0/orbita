"""Disposable offline guest sessions of Telegram Desktop or Debian GDBus.

Only click the welcome button in Telegram. Never type into that client.
The GDBus demo receives one Enter press to request a plain test message.
"""
from pathlib import Path
import re
import runpy
import time


def welcome_button(frame):
    """Detect the button, its surrounding panel and the wide blue header."""
    width, height, rgb = frame
    if (width < 260 or height < 160 or width > 3840 or height > 2160
            or len(rgb) != width * height * 3):
        return None

    def blue(x, y):
        if not (0 <= x < width and 0 <= y < height):
            return False
        i = (y * width + x) * 3
        r, g, b = rgb[i:i+3]
        return 4 <= r <= 120 and 102 <= g <= 205 and 170 <= b <= 255 and b > g + 22 and g > r + 32

    def white(x, y):
        if not (0 <= x < width and 0 <= y < height):
            return False
        i = (y * width + x) * 3
        return min(rgb[i:i+3]) > 219

    for row in range(0, height, 4):
        start = None
        for col in range(0, width + 3, 3):
            if blue(col, row):
                if start is None:
                    start = col
                continue
            if start is None:
                continue
            left, start = start, None
            size = col - left
            if not 74 <= size <= 520:
                continue
            # Sample the left part of the button away from the text.
            side = left + size // 5
            top = bottom = row
            while row - top <= size // 4 and blue(side, top - 1):
                top -= 1
            while bottom - row <= size // 4 and blue(side, bottom + 1):
                bottom += 1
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


def desktop_command(profile, stats=False):
    # Only these fixed offline commands may receive generated keyboard input.
    if profile == "gdbus" and not stats:
        return "bg elf --bundle gdbus"
    if profile == "telegram":
        return "bg elf --stats --bundle telegram" if stats else "bg elf --bundle telegram"
    raise ValueError("unknown desktop profile or unsupported diagnostic")


def desktop(qmp, out: Path, serial: Path, helper, timeout, profile="telegram",
            *, timings=None, stats=False):
    launch_command = desktop_command(profile, stats)
    gui = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))
    until = time.monotonic() + timeout

    def wait(marker, max_s):
        def reached(log):
            if (profile == "gdbus" and "[app] elf: gdbus exit=" in log
                    and "[app] elf: gdbus exit=0 notifications=1" not in log):
                raise ValueError("GDBus did not obtain an accepted notification")
            if "desktop job elf exit=" in log or "kernel fault" in log:
                raise ValueError("ELF job exited before completing desktop proof")
            return marker in log

        return helper["wait_for"](serial, min(until - time.monotonic(), max_s), reached, marker)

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

    def note(name, since):
        # Includes QMP dispatch, scheduling and host-side serial log polling.
        elapsed_ms = (time.monotonic_ns() - since) / 1_000_000
        if timings is not None:
            timings[name] = round(elapsed_ms, 3)
        print(f"host monotonic {profile} {name} ms={elapsed_ms:.3f}", flush=True)

    def capture(name):
        path = out / (name + ".ppm")
        qmp.call("screendump", filename=str(path))
        frame = helper["read_ppm"](path)
        if frame[:2] != (1920, 1080):
            raise ValueError("expected a single 1920x1080 guest output")
        return frame

    wait("gui first frame", 180)
    gui["wait_for_gui_cycles"](serial, 2)
    key("ctrl", "alt", "t")
    helper["wait_for"](serial, 90, lambda log: any(marker in log for marker in
        ("desktop: workspace terminal ", "desktop: builtin terminal opened ")), "terminal")
    gui["wait_for_gui_cycles"](serial, 1)
    install = command("pkg install elf")
    wait("pkg install finished Ok(100)", 95)
    note("install_to_ready", install)
    gui["wait_for_gui_cycles"](serial, 1)
    launch = command(launch_command)
    wait("desktop: load elf pid=", 180)
    note("launch_to_load", launch)
    wait("desktop: native window opened elf pid=", timeout)
    note("launch_to_open", launch)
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

    wait("[app] elf: Wayland view presented ", timeout)
    note("launch_to_frame", launch)
    for _ in range(8):
        gui["wait_for_gui_cycles"](serial, 2)
        before = capture("welcome")
        button = welcome_button(before)
        if button:
            break
    else:
        raise ValueError("no unambiguous Start Messaging button in the visible guest window")

    x, y, _ = button
    qmp.call("input-send-event", events=[
        dict(type="abs", data=dict(axis=axis, value=round(v * 32767 / limit)))
        for axis, v, limit in (("x", x, 1920), ("y", y, 1080))
    ])
    time.sleep(.35)
    press = time.monotonic_ns()
    for down in (True, False):
        qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="left", down=down))])
        time.sleep(.3)
    log = wait("[app] elf: Wayland view updated after pointer input", 140)
    note("press_to_repaint", press)
    complete = 0
    for _ in range(40):
        gui["wait_for_gui_cycles"](serial, 2)
        after = capture("after-click")
        change = transition(before, after, button)
        if change >= .15 and past_header(after, button):
            complete += 1
            if complete >= 3 and not welcome_button(after):
                break
        else:
            complete = 0
    else:
        raise ValueError("welcome animation did not finish after the first click")
    if (log.count("UEFI entry reached") != 1 or log.count("desktop: load elf pid=") != 1
            or not re.search(r"elf: Wayland view presented \d{1,4}x\d{1,4}", log)):
        raise ValueError("inconsistent standalone desktop proof")
    print(f"Welcome button at {x},{y}, changed fraction {change:.3f}", flush=True)
    return log
