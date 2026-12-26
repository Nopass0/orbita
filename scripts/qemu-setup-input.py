"""Through scripts/qemu-setup.py --case input. No physical USB devices."""
import re
import time


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def pointer(frame):
    """Verify the actual clipped firmware cursor shape, not a trace marker."""
    w, h, rgb = frame
    ink = bytes((18, 26, 48))
    white = bytes((248, 251, 255))
    i = rgb.find(ink + white * 8 + ink)
    require(i > 0 and i % 3 == 0, f"no pointer in {w}x{h} frame")
    y, x = divmod(i // 3, w)
    y -= 8
    require(0 <= x < w - 14 and 0 <= y < h - 22, f"clipped cursor at {x},{y}")
    for row in (1, 3, 6, 13):
        offset = 3 * (w * (y + row) + x)
        require(rgb[offset:offset + 3 * (row + 2)] == ink + white * row + ink,
                "firmware cursor contour mismatch")
    return x, y


def relative(session, dx, dy):
    if session.receiver:
        session.receiver.report(dx, dy)
        time.sleep(.2)
        return
    session.q.call("input-send-event", events=[
        {"type": "rel", "data": {"axis": a, "value": delta}}
        for a, delta in (("x", dx), ("y", dy)) if delta
    ])
    time.sleep(.20)


def button(session, down):
    if session.receiver:
        session.receiver.report(left=down)
        time.sleep(.2)
        return
    session.q.call("input-send-event", events=[
        {"type": "btn", "data": {"button": "left", "down": down}},
    ])
    time.sleep(.18)


def require_usb(session):
    mice = session.q.call("query-mice")
    mouse = next((m for m in mice if not m["absolute"] and
                  m["name"] in ("QEMU HID Mouse", "QEMU USB Mouse")), None)
    require(mouse is not None, f"missing QEMU USB mouse: {mice}")
    session.q.call("human-monitor-command", **{"command-line": f"mouse_set {mouse['index']}"})
    current = next((m for m in session.q.call("query-mice") if m["current"]), None)
    require(current and current["index"] == mouse["index"],
            f"QEMU did not select a relative USB mouse: {mice}")


def exercise(session, helpers, *, mouse):
    def frame(name):
        return helpers["read_ppm"](session.screen(name))

    session.wait("orbita-setup: view Home Demo")
    initial = frame("home")
    w, h = initial[:2]
    stats = session.counters()
    session.enter("f7", "Home Demo")
    session.enter("f5", "Home Demo")
    inspector = frame("devices")
    require(initial != inspector, "missing USB device inspector")
    if mouse:
        if session.receiver:
            session.receiver.report(vendor=True)
            require(frame("vendor") == inspector, "unrelated vendor HID report moved the pointer")
        else:
            require_usb(session)
        offset = len(helpers["read_serial"](session.log))
        relative(session, 56, 44)
        log = session.wait("input signal=", offset, timeout=12)
        session.wait("orbita-setup: view Home Demo", offset, timeout=20)
        require(re.search(r"input signal=(Usb|Mouse)", log), "no mouse input source")
        if session.receiver:
            require("input signal=Usb" in log, "composite receiver did not use descriptor fallback")
        if "input signal=Usb" in log:
            require("hid poll=SUCCESS" in log, "missing direct USB transfer timing")
        x, y = pointer(frame("movement"))
        require(x > w // 2 and y > h // 2, f"unexpected gain or direction {x},{y}")
        offset = len(helpers["read_serial"](session.log))
        button(session, True)
        session.wait("orbita-setup: view Home Demo", offset, timeout=20)
        down = frame("pressed")
        offset = len(helpers["read_serial"](session.log))
        button(session, False)
        session.wait("orbita-setup: view Home Demo", offset, timeout=20)
        up = frame("released")
        require(down != up and pointer(down) == pointer(up), "primary button not reflected")
        session.enter("esc", "Home Demo")
        # Aim for the non-destructive language page using the observed gain.
        scale = min(w / 930, h / 624, 1.65)
        gain_x, gain_y = (x - w // 2) / 56, (y - h // 2) / 44
        dx = max(1, min(100, round((w / 2 + scale * 142 - x) / gain_x)))
        dy = min(100, round((h / 2 + scale * 58 - y) / gain_y))
        offset = len(helpers["read_serial"](session.log))
        relative(session, dx, dy)
        session.wait("orbita-setup: view Home Demo", offset, timeout=20)
        mx, my = pointer(frame("target"))
        require(-96 < (mx - w / 2) / scale < 380 and 14 < (my - h / 2) / scale < 102,
                f"refusing to click outside setup row {mx},{my}")
        button(session, True)
        button(session, False)
        session.wait("orbita-setup: view Locale", offset, timeout=35)
        frame("locale-mouse")
        session.enter("esc", "Home Demo")
    else:
        session.enter("esc", "Home Demo")
    session.enter("f8", "Home Demo")
    new_mode = frame("mode")[:2]
    require(new_mode != (w, h), "F8 did not switch modes on standard QEMU VGA")
    session.enter("f6", "Home Demo")
    for _ in range(4):
        session.press("down")
    time.sleep(.45)
    x, y = pointer(frame("keys"))
    require(x == new_mode[0] // 2 and y > new_mode[1] // 2, f"keyboard pointer {x},{y}")
    session.enter("ret", "Locale")
    frame("locale-keys")
    session.enter("esc", "Locale")
    session.enter("esc", "Home Demo")
    after = session.counters()
    for drive in ("install", "sata", "nv", "vblk"):
        require(stats[drive] == after[drive], f"input inspector touched {drive}")
    session.check()
    log = session.log.read_text(errors="replace")
    idle = re.findall(r"input idle direct=(\d+) us=(\d+)", log)
    require(idle, "idle input timing is missing")
    if not mouse:
        require(all(direct == "0" for direct, _ in idle), "phantom HID source")
    print("setup input idle (active HID count, µs)", idle, flush=True)
    for sample in re.findall(r"hid poll=\w+ us=\d+", log):
        print(sample, flush=True)
    if mouse:
        print("SETUP_USB_MOUSE_PASS", flush=True)
    print(f"SETUP_KEYBOARD_POINTER_PASS {w}x{h} -> {new_mode}", flush=True)
