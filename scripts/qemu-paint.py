#!/usr/bin/env python3
"""Exercise Orbita Paint with real pointer events on a disposable disk."""
import re
import struct
import time
import zlib

from gui_fixture import actions, arguments, gui, move_pointer, run, touch


def layers(data):
    """Independently read the on-disk project, including every layer checksum."""
    if not data.startswith(b"ORBPAINT\x01\x02\x01"):
        raise ValueError("expected two layers and the foreground selected")
    offset = 11
    for _ in range(2):
        size, = struct.unpack_from("<I", data, offset)
        offset += 4
        raw = zlib.decompress(data[offset:offset+size])
        if len(raw) != 2 + 640*416*4 or raw[:2] != b"\x01\xff":
            raise ValueError("bad layer or opacity")
        offset += size
        yield raw[2:]
    if offset != len(data):
        raise ValueError("unexpected project trailer")


def drawing_origin(frame):
    """Locate the white board at the stock window size, without its cursor."""
    w, h, rgb = frame
    for y in range(h):
        row = rgb[3*w*y:3*w*(y+1)]
        m = re.search(b"\xff{1440,}", row)
        if m and m.end() - m.start() <= 1560:
            return m.start() // 3, y, (m.end() - m.start()) / (3*640)
    raise RuntimeError("no board in the frame")


def palette_visible(frame):
    """Ignore the launcher's temporary surface and the previous application."""
    width, height, rgb = frame
    if width < 8 or height < 1 or len(rgb) != 3 * width * height:
        return False
    for tint in ("233554", "8764de", "3758d7", "ffbd2c"):
        strip = bytes.fromhex(tint) * 8
        offset = rgb.find(strip)
        while offset >= 0 and (offset % 3 or (offset // 3) % width > width - 8):
            offset = rgb.find(strip, offset + 1)
        if offset < 0:
            return False
    return True


def mounted(serial, count, capture, name, timeout=90):
    """Wait for a new process to publish its window and draw its swatches."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        log = serial.read_text(errors="replace")
        if any(fatal in log for fatal in ("PANIC:", "Exception Type", "kernel fault")):
            raise RuntimeError("guest stopped while opening Paint")
        owners = re.findall(r"^desktop: native window opened paint pid=(\d+)\b", log, re.M)
        if len(owners) > count or len(set(owners)) != len(owners):
            raise RuntimeError("unexpected number or identity of Paint windows")
        if log.count("desktop job paint exit=") >= count:
            raise RuntimeError("Paint exited before opening a window")
        if len(owners) == count:
            frame = capture(name)
            if palette_visible(frame):
                return frame
        else:
            time.sleep(.1)
    raise TimeoutError(f"Paint window {count} did not present a palette")


def exercise(qmp, out, root, verifier):
    serial = root / "serial.log"
    key, command, capture, persisted = actions(qmp, out, root, verifier, "paint")
    gui["wait_ready"](serial, "software", 140)
    gui["wait_for_gui_cycles"](serial, 1)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 1)
    command("bg paint")
    blank = mounted(serial, 1, capture, "blank")
    ox, oy, scale = drawing_origin(blank)

    def xy(x, y):
        return round(ox + x * scale), round(oy + y * scale)

    def button(x, y):
        touch(qmp, *xy(x-22, y-142))
        time.sleep(0.35)

    def canvas(x, y):
        touch(qmp, *xy(x, y))
        time.sleep(0.60)

    def stroke(start, *points):
        move_pointer(qmp, *xy(*start))
        for down in (True, False):
            qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="left", down=down))])
            time.sleep(0.25)
            if down:
                for point in points:
                    move_pointer(qmp, *xy(*point))
                    time.sleep(0.12)
        time.sleep(0.35)

    def color(shot, x, y):
        px, py = xy(x, y)
        i = 3 * (shot[0]*py + px)
        return shot[2][i:i+3].hex()

    def check(frame, x, y, expected):
        got = color(frame, x, y)
        if got != expected:
            raise RuntimeError(f"({x},{y}) expected #{expected}, got #{got}")

    button(715, 150)  # Midnight sky
    button(426, 100)
    canvas(30, 50)
    button(786, 187)
    button(340, 100)
    stroke((212, 62), (322, 190), (452, 302))
    button(426, 100)
    canvas(330, 160)
    button(852, 245)  # Separate mountain layer
    button(61, 104)
    button(825, 150)
    stroke((3, 322), (93, 248), (150, 265), (235, 182), (357, 270),
           (424, 218), (484, 276), (530, 248), (637, 335))
    button(426, 100)
    canvas(325, 360)
    button(61, 104)
    landscape = capture("layers")
    check(landscape, 80, 52, "233554")
    check(landscape, 325, 155, "ffbd2c")
    check(landscape, 325, 365, "8764de")
    check(landscape, 235, 207, "8764de")
    check(landscape, 424, 239, "8764de")
    button(251, 35)
    check(capture("undo"), 325, 365, "233554")
    button(395, 35)
    check(capture("redo"), 325, 365, "8764de")
    button(889, 286)
    check(capture("hidden"), 325, 365, "233554")
    button(889, 286)
    def readback(file):
        # The guest can sync an empty entry after create_new but before
        # write_all. Wait for the owner's close and byte-for-byte readback.
        until = time.monotonic() + 45
        while not re.search(r"\[app\] paint: (save|export) " + re.escape(file) + r"\s",
                            serial.read_text(errors="replace")):
            if time.monotonic() > until:
                raise TimeoutError(f"Paint did not finish writing {file}")
            time.sleep(0.25)
        gui["wait_for_gui_cycles"](serial, 1)
        return persisted(file)

    button(702, 36)
    project = readback("Drawing-001.orbpaint")
    sky, peak = layers(project)
    if not (sky[3] == 255 and peak[3] == 0 and peak[4*(640*365+325)+3] == 255):
        raise RuntimeError("foreground has incorrect alpha on disk")
    # The disc is solid after filling, including the antialiased inner edge.
    gold = b"\xff\xbd\x2c\xff"
    for y in range(72, 292):
        for x in range(222, 442):
            if (x - 332)**2 + (y - 182)**2 < 110**2:
                p = (640*y + x) * 4
                if sky[p:p+4] != gold:
                    raise RuntimeError(f"unfilled pixel inside disc at {x},{y}")
    button(872, 36)
    png = readback("Drawing-001.png")
    if not png.startswith(b"\x89PNG\r\n\x1a\n") or struct.unpack_from(">II", png, 16) != (640, 416):
        raise RuntimeError("bad export")
    (out / "Drawing-001.orbpaint").write_bytes(project)
    (out / "Drawing-001.png").write_bytes(png)
    check(capture("saved"), 325, 365, "8764de")
    key("alt", "f4")
    gui["wait_for_gui_cycles"](serial, 1)
    for c in "bg paint /home/user/Drawing-001.orbpaint":
        key(*{" ": ("spc",), "-": ("minus",), "D": ("shift", "d"),
              "/": ("slash",), ".": ("dot",)}.get(c, (c,)))
    key("ret")
    reopened = mounted(serial, 2, capture, "reopened")
    check(reopened, 325, 365, "8764de")
    check(reopened, 325, 155, "ffbd2c")
    if serial.read_text(errors="replace").count("native window opened paint") != 2:
        raise RuntimeError("expected two independent Paint windows")
    print("PAINT_LAYERS_PASS", flush=True)


def shortcuts(qmp, out, root, verifier):
    """Use the real launcher, edit through the keyboard, then open from Files."""
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "paint")
    gui["wait_ready"](serial, "software", 140)
    gui["wait_for_gui_cycles"](serial, 1)
    key("meta_l")
    gui["wait_for_gui_cycles"](serial, 1)
    for c in "paint":
        key(c)
    capture("launcher")
    key("ret")
    ox, oy, scale = drawing_origin(mounted(serial, 1, capture, "new"))

    def pixel(image):
        i = 3 * ((oy + round(100*scale))*1920 + ox + round(150*scale))
        return image[2][i:i+3].hex()

    # Input goes to the currently focused window. G picks the fill tool.
    key("ctrl", "n")
    key("g")
    gui["wait_for_gui_cycles"](serial, 1)
    touch(qmp, ox + round(80*scale), oy + round(60*scale))
    if pixel(capture("filled")) != "3758d7":
        raise RuntimeError("keyboard-selected fill did not cover the layer")
    key("ctrl", "z")
    if pixel(capture("undo")) != "ffffff":
        raise RuntimeError("Ctrl+Z did not undo the fill")
    key("ctrl", "shift", "z")
    if pixel(capture("redo")) != "3758d7":
        raise RuntimeError("Ctrl+Shift+Z did not restore the layer")
    key("ctrl", "s")
    gui["wait_for_gui_cycles"](serial, 3)
    saved = persisted("Drawing-001.orbpaint")
    base, top = layers(saved)
    if any(base) or top != bytes.fromhex("3758d7ff") * (640*416):
        raise RuntimeError("Ctrl+S did not save two independent layers")
    key("alt", "f4")
    gui["wait_for_gui_cycles"](serial, 1)
    key("ctrl", "shift", "n")
    gui["wait_for_gui_cycles"](serial, 1)
    key("ctrl", "f")
    for c in "orbpaint":
        key(c)
    capture("explorer")
    key("ret")
    if pixel(mounted(serial, 2, capture, "from-files")) != "3758d7":
        raise RuntimeError("Explorer did not reopen the selected drawing")
    if serial.read_text(errors="replace").count("native window opened paint") != 2:
        raise RuntimeError("expected a fresh window from Files")
    print("PAINT_KEYBOARD_PASS", flush=True)


def pressure_widths(foreground):
    """Count non-transparent pixels across each saved brush segment."""
    if len(foreground) != 640 * 416 * 4:
        raise ValueError("wrong Paint layer size")
    def width(x, y):
        return sum(foreground[4 * (640 * row + x) + 3] != 0 for row in range(y - 48, y + 49))
    sizes = [[width(x, y) for x in (100, 310, 500)] for y in (70, 190, 310)]
    if (sizes[0][0] != 3 or not 17 <= sizes[0][1] <= 23 or sizes[0][2] != 37
            or sizes[1:] != [[37, 37, 37], [37, 37, 37]]):
        raise AssertionError(f"unexpected pen, disabled and mouse widths {sizes}")
    # A stale endpoint after exit or disconnect must not join the lines.
    for y in (130, 250):
        if any(foreground[y * 640 * 4 + 3:(y + 1) * 640 * 4:4]):
            raise AssertionError("stray marks between strokes")
    return sizes


def pen(qmp, out, root, verifier, *, receiver):
    """Exercise measured USB pressure, disable it and detach during contact."""
    receiver.start()
    serial = root / "serial.log"
    key, command, capture, persist = actions(qmp, out, root, verifier, "pen")
    gui["wait_ready"](serial, "software", 140)
    gui["wait_for_gui_cycles"](serial, 1)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 1)
    command("bg paint")
    ox, oy, scale = drawing_origin(mounted(serial, 1, capture, "blank"))
    receiver.attach()
    if not receiver.interrupt.wait(45):
        raise RuntimeError("guest did not subscribe to pen endpoint") from receiver.failure
    gui["wait_for_gui_cycles"](serial, 1)
    if "interface=1 report_id=14 bytes=10 x_bits=16 y_bits=16" not in serial.read_text(errors="replace"):
        raise RuntimeError("missing USB pen layout")

    def xy(x, y):
        return round(ox + x * scale), round(oy + y * scale)

    def contact(x, y, pressure=None):
        px, py = xy(x, y)
        dx, dy = px - receiver.position[0], py - receiver.position[1]
        receiver.report(dx, dy, left=pressure is not None, pressure=pressure)
        time.sleep(.25)

    key("ctrl", "n")
    key("5")
    gui["wait_for_gui_cycles"](serial, 1)
    contact(60, 70)
    contact(60, 70, 0)
    contact(170, 70, 0)
    contact(450, 70, 4095)
    contact(560, 70, 4095)
    receiver.report(leave=True)
    capture("pressure")
    # Normal -> light -> firm -> disabled. The selected size stays at 36.
    for _ in range(3):
        key("p")
    gui["wait_for_gui_cycles"](serial, 1)
    contact(60, 190)
    contact(60, 190, 0)
    contact(560, 190, 0)
    gui["wait_for_gui_cycles"](serial, 1)
    qmp.call("device_del", id="pen")
    gui["wait_for_gui_cycles"](serial, 2)
    if "usb: detach port=" not in serial.read_text(errors="replace"):
        raise RuntimeError("missing disconnect while drawing")
    # Return to normal pressure mode and use the plain virtio pointer.
    key("p")
    move_pointer(qmp, *xy(60, 310))
    for down in [True, False]:
        qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="left", down=down))])
        time.sleep(.25)
        if down:
            move_pointer(qmp, *xy(560, 310))
    capture("released")
    key("ctrl", "s")
    filename = "Drawing-001.orbpaint"
    deadline = time.monotonic() + 45
    while "[app] paint: save " + filename not in serial.read_text(errors="replace"):
        if time.monotonic() >= deadline:
            raise TimeoutError("Paint did not confirm project readback")
        time.sleep(.2)
    gui["wait_for_gui_cycles"](serial, 1)
    project = persist(filename)
    base, top = layers(project)
    if any(base):
        raise AssertionError("background layer changed")
    widths = pressure_widths(top)
    (out / filename).write_bytes(project)
    print("PAINT_USB_PRESSURE_PASS", widths, flush=True)


def paste(qmp, out, root, verifier):
    """Capture a real desktop region and paste it as a new layer with undo and redo."""
    import json
    from paint_capture import check_capture

    serial = root / "serial.log"
    key, _, capture, persist = actions(qmp, out, root, verifier, "paste")
    gui["wait_ready"](serial, "software", 150)
    gui["wait_for_gui_cycles"](serial, 2)

    def wait_for(marker, timeout=60):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            log = serial.read_text(errors="replace")
            if any(fatal in log for fatal in gui["GUEST_FAILURES"]) or "exit=139" in log:
                raise RuntimeError("guest failed during capture or paste")
            if marker in log:
                return log
            time.sleep(.12)
        raise TimeoutError(marker)

    def button(down):
        qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="left", down=down))])
        time.sleep(.65)

    def frozen(name):
        path = out / f"paste-{name}.ppm"
        qmp.call("screendump", filename=str(path))
        return gui["read_ppm"](path)

    move_pointer(qmp, 455, 368)
    gui["wait_for_gui_cycles"](serial, 1)
    qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in ("ctrl", "shift", "f12")],
             **{"hold-time": 140})
    wait_for("screenshot preview armed")
    source = frozen("frozen")
    button(True)
    move_pointer(qmp, 1415, 908)
    time.sleep(.8)
    frozen("selection")
    button(False)
    log = wait_for("screenshot pilot copied PNG to memory")
    sizes = re.findall(r"screenshot preview selected (\d+)x(\d+)", log)
    if len(sizes) != 1:
        raise RuntimeError(f"expected exactly one selected image, got {sizes}")
    size = tuple(map(int, sizes[0]))
    move_pointer(qmp, 98, 212)
    gui["wait_for_gui_cycles"](serial, 2)
    key("meta_l")
    gui["wait_for_gui_cycles"](serial, 1)
    for letter in "paint":
        key(letter)
    gui["wait_for_gui_cycles"](serial, 1)
    key("ret")
    blank = mounted(serial, 1, capture, "blank", timeout=150)
    ox, oy, scale = drawing_origin(blank)

    def center(frame):
        i = 3 * ((oy + round(198 * scale)) * 1920 + ox + round(315 * scale))
        return frame[2][i:i+24]

    def expect(name, predicate):
        deadline = time.monotonic() + 100
        while time.monotonic() < deadline:
            sample = center(capture(name))
            if predicate(sample):
                return sample
        raise RuntimeError(f"canvas did not reach expected state for {name}")

    white = b"\xff" * 24
    if center(blank) != white:
        raise RuntimeError("paint did not open a clean board")
    key("ctrl", "v")
    if center(capture("text-only")) != white:
        raise RuntimeError("ordinary Ctrl+V inserted the screenshot")
    key("ctrl", "shift", "v")
    sample = expect("layer", lambda p: p != white)
    key("ctrl", "z")
    expect("undo", lambda p: p == white)
    key("ctrl", "shift", "z")
    expect("redo", lambda p: p == sample)
    key("ctrl", "s")
    path = "Drawing-001.orbpaint"
    log = wait_for("[app] paint: save " + path, timeout=120)
    if log.count("UEFI entry reached") != 1 or log.count("native window opened paint") != 1:
        raise RuntimeError("unexpected reboot or different Paint process")
    gui["wait_for_gui_cycles"](serial, 1)
    project = persist(path)
    (out / path).write_bytes(project)
    result = check_capture(*layers(project), source, size)
    # Validate the same file with a second application instance. Search
    # through Files instead of trusting the profile decoder in this test.
    key("alt", "f4")
    gui["wait_for_gui_cycles"](serial, 2)
    key("ctrl", "shift", "n")
    gui["wait_for_gui_cycles"](serial, 2)
    key("ctrl", "f")
    for c in "orbpaint":
        key(c)
    capture("explorer")
    key("ret")
    reopened = mounted(serial, 2, capture, "reopened", timeout=150)
    ox, oy, scale = drawing_origin(reopened)
    if center(reopened) != sample:
        raise RuntimeError("reopening the saved capture did not restore the pasted layer")
    log = serial.read_text(errors="replace")
    if log.count("UEFI entry reached") != 1 or log.count("native window opened paint") != 2:
        raise RuntimeError("expected a fresh Paint process without reboot")
    if persist(path) != project:
        raise RuntimeError("reopening changed the saved project")
    result.update(source=list(size), undo=True, redo=True, reopened=True, bytes=len(project))
    (out / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print("PAINT_CAPTURE_LAYER_PASS", result, flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--shortcuts", action="store_true", help=shortcuts.__doc__)
    mode.add_argument("--pen", action="store_true", help=pen.__doc__)
    mode.add_argument("--paste", action="store_true", help=paste.__doc__)
    args = parser.parse_args()
    if args.paste:
        run(args, paste, memory_mib=1024, cpus=2)
    elif args.pen:
        from contextlib import closing
        from functools import partial
        from usb_hid_receiver import Receiver
        with closing(Receiver(pen=True)) as receiver:
            fd = receiver.child.fileno()
            run(args, partial(pen, receiver=receiver), memory_mib=1024, cpus=3,
                pass_fds=(fd,), devices=(
                    "-device", "qemu-xhci,id=kit",
                    "-chardev", f"socket,id=stylus,fd={fd}",
                    "-device", "usb-redir,chardev=stylus,id=pen,bus=kit.0,port=2",
                ))
    else:
        run(args, shortcuts if args.shortcuts else exercise, memory_mib=1024, cpus=3)
