#!/usr/bin/env python3
"""Drive a trusted Orbita VM desktop or phone on a private Xvfb display and a fresh disk.

Requires Linux, Xvfb, xfwm4, XTest, xprop, xwininfo, ImageMagick import,
Pillow and a Vulkan ICD. Software Vulkan is sufficient. The host display is
never selected. The output directory must be new and retains the guest log
and original-size screenshots.
"""
import argparse
from contextlib import contextmanager
import ctypes as c
import os
from pathlib import Path
import re
import runpy
import shutil
import signal
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
DESKTOP = (1280, 800)
PHONE = (480, 1040)
# Leave room for native 1:1 launch even with a 72px caption. Both virtual
# monitors stay within the guest's 2 Mi-pixel limit in fullscreen.
MONITORS = {1: (1920, 1080), 2: (1728, 1152)}


def geometry(info):
    """Parse only client coordinates, not the WM's reparenting frame."""
    values = []
    for field in ("Absolute upper-left X", "Absolute upper-left Y", "Width", "Height"):
        match = re.search(rf"^\s*{field}:\s+(-?\d+)\s*$", info, re.M)
        if not match:
            raise ValueError(f"missing xwininfo field {field}")
        values.append(int(match[1]))
    return tuple(values)


def guest_size(client, scale, *, maximized=False, fullscreen=False):
    width, height = client
    if fullscreen:
        return client
    rim = 0 if maximized else scale * 4
    return width - 2 * rim, height - 36 * scale - rim


def composed(log, size, cpu_ui=False):
    """Distinguish Vulkan composition from uploading CPU frames to Vulkan."""
    if "PANIC:" in log or "native VM composition declined" in log or "canvas resize failed" in log:
        return False
    submitted = re.findall(
        r"Orbita VM: Vulkan UI submitted (\d+)x(\d+) layers=[1-9]\d* scene=[1-9]\d* textures=[1-9]\d*",
        log)
    if cpu_ui:
        return "gui first frame (software)" in log and not submitted
    return (submitted == [tuple(map(str, size))]
            and "gui first frame on Vulkan (Orbita VM)" in log
            and "gui first frame (software)" not in log)


def confirmed(log, title, expected):
    """Require a guest commit, a real submitted frame and the native caption."""
    width, height = expected
    size = f"{width}x{height}"
    for prefix in ("Orbita OS: native VM display resized to ", "Orbita VM: guest frame "):
        suffix = " after resize" if prefix.startswith("Orbita VM:") else ""
        modes = re.findall(re.escape(prefix) + r"(\d+x\d+)\b" + suffix, log)
        if not modes or modes[-1] != size:
            return False
    return f"{width}×{height}" in title.split()


def wait(process, description, check, seconds=15):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"process exited with {process.returncode} before {description}")
        result = check()
        if result:
            return result
        time.sleep(0.09)
    raise TimeoutError(f"timed out waiting for {description}")


def bind(lib, name, restype, *argtypes):
    func = getattr(lib, name)
    func.restype, func.argtypes = restype, argtypes
    return func


class Input:
    """XTest dispatch is bound to the new display, including focus and restore."""

    def __init__(self, name):
        xlib = c.CDLL("libX11.so.6")
        xtest = c.CDLL("libXtst.so.6")
        ptr, integer, word = c.c_void_p, c.c_int, c.c_ulong
        self.close = bind(xlib, "XCloseDisplay", integer, ptr)
        self.sync = bind(xlib, "XSync", integer, ptr, integer)
        self.focus = bind(xlib, "XSetInputFocus", integer, ptr, word, integer, word)
        self.raise_window = bind(xlib, "XMapRaised", integer, ptr, word)
        self.keycode = bind(xlib, "XKeysymToKeycode", c.c_ubyte, ptr, word)
        self.key = bind(xtest, "XTestFakeKeyEvent", integer, ptr, c.c_uint, integer, word)
        self.motion = bind(xtest, "XTestFakeMotionEvent", integer, ptr, integer, integer, integer, word)
        self.press = bind(xtest, "XTestFakeButtonEvent", integer, ptr, c.c_uint, integer, word)
        self.display = bind(xlib, "XOpenDisplay", ptr, c.c_char_p)(name.encode("ascii"))
        if not self.display:
            raise RuntimeError("cannot open the private Xvfb display")

    def flush(self):
        self.sync(self.display, 0)

    def chord(self, second):
        keys = [self.keycode(self.display, sym) for sym in (0xffe4, second)]  # Right Ctrl
        for down, sequence in [(True, keys), (False, reversed(keys))]:
            for key in sequence:
                if not key or not self.key(self.display, key, down, 0):
                    raise RuntimeError("XTest keyboard dispatch failed")
        self.flush()

    def move(self, x, y):
        if not self.motion(self.display, 0, x, y, 0):
            raise RuntimeError("XTest pointer dispatch failed")
        self.flush()
        time.sleep(0.06)

    def button(self, down):
        if not self.press(self.display, 1, down, 0):
            raise RuntimeError("XTest button dispatch failed")
        self.flush()
        time.sleep(0.05)

    def click(self):
        self.button(True)
        self.button(False)


@contextmanager
def private_display(work, out, scale, phone=False, *, manager=True):
    tools = ("Xvfb", "xprop", "xwininfo", "import")
    if manager:
        tools += ("xfwm4", "dbus-run-session")
    for tool in tools:
        if not shutil.which(tool):
            raise RuntimeError(f"{tool} is required")
    width, height = (1920, 1440) if phone else MONITORS[scale]
    server = ["Xvfb", "-screen", "0", f"{width}x{height}x24", "-displayfd", "1", "-nolisten", "tcp"]
    with subprocess.Popen(server, stdout=subprocess.PIPE) as xvfb:
        try:
            number = xvfb.stdout.readline().strip().decode("ascii")
            if not number.isdecimal():
                raise RuntimeError("Xvfb did not allocate a display")
            env = dict(os.environ, DISPLAY=":" + number, GDK_BACKEND="x11", LC_ALL="C.UTF-8",
                       WINIT_UNIX_BACKEND="x11", WINIT_X11_SCALE_FACTOR=str(scale),
                       HOME=str(work), XDG_RUNTIME_DIR=str(work), XDG_CONFIG_HOME=str(work),
                       XDG_CACHE_HOME=str(work), XDG_STATE_HOME=str(work))
            for key in ("WAYLAND_DISPLAY", "SESSION_MANAGER", "DBUS_SESSION_BUS_ADDRESS",
                        "DESKTOP_AUTOSTART_ID"):
                env.pop(key, None)
            if not manager:
                # A single-window boot test needs no host desktop session.
                controls = Input(env["DISPLAY"])
                try:
                    yield controls, env
                finally:
                    controls.close(controls.display)
                return
            cmd = ["dbus-run-session", "--", "xfwm4", "--compositor=off", "--sm-client-disable"]
            with (out / "wm.log").open("wb") as log:
                wm = subprocess.Popen(cmd, env=env, start_new_session=True, stdout=log, stderr=log)
                try:
                    prop = ["xprop", "-root", "_NET_SUPPORTING_WM_CHECK"]
                    wait(wm, "xfwm4", lambda: "window id" in subprocess.check_output(
                        prop, env=env, text=True, timeout=4))
                    controls = Input(env["DISPLAY"])
                    try:
                        yield controls, env
                    finally:
                        controls.close(controls.display)
                finally:
                    if wm.poll() is None:
                        os.killpg(wm.pid, signal.SIGTERM)
                    wm.wait(timeout=10)
        finally:
            xvfb.terminate()


def exercise(process, controls, env, log, out, scale, timeout, phone=False):
    from PIL import Image, ImageChops

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=8)

    def locate():
        tree = run("xwininfo", "-root", "-tree")
        found = re.search(r'^\s*(0x[0-9a-fA-F]+)\s+"Orbita VM[^"]*"', tree, re.M)
        return found[1] if found else None

    wid = wait(process, "the native VM window", locate, timeout)
    handle = int(wid, 16)

    def prop(key="_NET_WM_NAME"):
        return run("xprop", "-notype", "-id", wid, key)

    def mapped():
        return "Map State: IsViewable" in run("xwininfo", "-id", wid)

    def rect():
        return geometry(run("xwininfo", "-id", wid))

    def capture(tag):
        path = out / (tag + ".png")
        run("import", "-silent", "-window", wid, "-depth", "8",
            "-define", "png:compression-level=1", str(path))
        with Image.open(path) as image:
            return image.convert("RGB")

    def header(image):
        mark = image.crop((8 * scale, 7 * scale, 30 * scale, 29 * scale))
        pixels = mark.get_flattened_data() if hasattr(mark, "get_flattened_data") else mark.getdata()
        return sum(b > r + 60 and b > 145 and b > g for r, g, b in pixels) > 75 * scale * scale

    def desktop(image):
        # On a slow CPU the first submitted frame can still be the dark
        # boot splash. Sample the guest area only and wait for the wallpaper.
        body = image.crop((4 * scale, 36 * scale, image.width - 4 * scale, image.height - 4 * scale))
        colours = body.resize((40, 24), Image.Resampling.BOX).getcolors(960)
        return len(colours) > 100

    def changed(before, after, left, right):
        area = (left, 0, right, 36 * scale)
        delta = ImageChops.difference(before.crop(area), after.crop(area)).convert("L")
        return sum(delta.histogram()[10:])

    def target(index):
        x, y, w, _ = rect()
        controls.move(x + w - scale * (21 + 42 * index), y + 18 * scale)

    def ready_for(tag, offset, *, maximized=False, fullscreen=False):
        client = rect()[2:]
        expected = guest_size(client, scale, maximized=maximized, fullscreen=fullscreen)

        def proof():
            with log.open("rb") as stream:
                stream.seek(offset)
                return confirmed(stream.read().decode(errors="replace"), prop(), expected)

        wait(process, f"{tag} guest and Vulkan frame at {expected}", proof, timeout)
        controls.move(2, screen[1] - 1)
        time.sleep(.25)
        def presented():
            image = capture(tag)
            if image.size == client and desktop(image) and (fullscreen or header(image)):
                return image

        image = wait(process, f"visible {tag} at {client}", presented, timeout)
        print(tag, client, prop().strip(), flush=True)
        return image

    def close():
        target(0)
        controls.click()
        if process.wait(timeout=timeout) or b"Orbita VM: guest shutdown" not in log.read_bytes():
            raise RuntimeError("close did not complete a guest shutdown")

    screen = MONITORS[scale]
    controls.focus(controls.display, handle, 2, 0)
    controls.flush()
    wait(process, "first frame", lambda: "Ctrl" in prop(), timeout)
    x, y, width, height = rect()
    if phone:
        if guest_size((width, height), scale) != PHONE or "480×1040" not in prop():
            raise RuntimeError(f"expected an unscaled phone viewport, got {rect()} / {prop()}")
        wait(process, "phone session", lambda: b"phone shell ready" in log.read_bytes(), timeout)
        # Share the pixel checks with the tablet test. Input here is sent
        # through X11 and the direct VM, with no QMP or reference process.
        mobile = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
        left, top = 4 * scale, 36 * scale
        def frame(tag, check):
            def captured():
                image = capture(tag)
                data = image.crop((left, top, left + PHONE[0], top + PHONE[1])).tobytes()
                return data if header(image) and check(data) else None

            data = wait(process, tag, captured, timeout)
            print(tag, prop().strip(), flush=True)
            return data

        def at(px, py):
            controls.move(x + left + px, y + top + py)

        def swipe(px, py, end_y):
            at(px, py)
            controls.button(True)
            for step in range(1, 5):
                at(px, py + (end_y - py) * step // 4)
            controls.button(False)
            controls.move(2, 2)

        contrast, fraction = mobile["contrast"], mobile["fraction"]
        grid, dock = mobile["GRID"], mobile["DOCK"]
        status = lambda f: (contrast(f, mobile["CLOCK"]) >= 70
                            and contrast(f, mobile["RIGHT"]) >= 45)
        home = frame("phone", lambda f: status(f) and mobile["indicator"](f) == 0)
        at(74, 337)
        controls.click()
        frame("browser", lambda f: status(f) and fraction(f, home, grid) > .5)
        returned = lambda f: fraction(f, home, grid) < .025 and fraction(f, home, dock) < .025
        swipe(236, 1035, 650)
        frame("home", returned)
        swipe(449, 9, 430)
        frame("controls", lambda f: mobile["brightness_at"](f, dimmed=False)
              and fraction(f, home, grid) > .45)
        swipe(237, 1025, 590)
        frame("dismissed", returned)
        close()
        return
    if guest_size((width, height), scale) != DESKTOP:
        raise RuntimeError(f"expected native launch dimensions for {DESKTOP}, got {rect()}")
    controls.move(2, screen[1] - 1)
    def started():
        image = capture("native")
        if header(image) and desktop(image):
            return image

    first = wait(process, "visible caption and desktop", started, timeout)
    controls.chord(ord("h"))
    wait(process, "shortcut help", lambda: "1:1" in prop() and
         changed(first, capture("help"), 0, width - 126 * scale) > 120)
    controls.chord(ord("h"))
    wait(process, "closing help", lambda: "Enter" not in prop())

    target(0)
    wait(process, "close hover", lambda: changed(
        first, capture("hover"), width - 42 * scale, width) > 300 * scale * scale)
    hover = capture("hover")
    controls.button(True)
    wait(process, "close pressed", lambda: changed(
        hover, capture("pressed"), width - 42 * scale, width) > 100 * scale * scale)
    target(1)
    controls.button(False)
    if rect()[2:] != (width, height):
        raise RuntimeError("releasing over another button changed the window state")

    # Initiate the drag just past the threshold before moving the WM cursor.
    controls.move(x + width // 2, y + 18 * scale)
    controls.button(True)
    controls.move(x + width // 2 + 9, y + 18 * scale + 2)
    time.sleep(.15)
    controls.move(x + width // 2 + 65, y + 18 * scale + 55)
    controls.button(False)
    wait(process, "caption drag", lambda: rect()[:2] != (x, y))

    offset = log.stat().st_size
    target(1)
    controls.click()
    wait(process, "maximize", lambda: rect() == (0, 0, *screen))
    ready_for("maximized", offset, maximized=True)

    offset = log.stat().st_size
    controls.move(screen[0] // 2, 18 * scale)
    controls.click()
    controls.click()
    wait(process, "double click restore", lambda: rect()[2:] == (width, height))
    ready_for("double-restore", offset)

    for corner, label in [(True, "corner"), (False, "edge")]:
        x, y, w, h = rect()
        offset = log.stat().st_size
        top = y + (h - 1 if corner else h // 2)
        controls.move(x + w - 1, top)
        controls.button(True)
        time.sleep(.15)
        controls.move(x + w - 91 if corner else x + w + 26, top - 77 if corner else top)
        time.sleep(.16)
        controls.button(False)

        def resized():
            new_w, new_h = rect()[2:]
            return new_w < w and new_h < h if corner else new_w > w and new_h == h

        wait(process, "dragging " + label, resized)
        ready_for(label, offset)

    target(2)
    controls.click()
    wait(process, "minimize", lambda: not mapped())
    controls.raise_window(controls.display, handle)
    controls.flush()
    wait(process, "reopening the minimized window", mapped)
    controls.focus(controls.display, handle, 2, 0)
    controls.flush()
    original = rect()[2:]
    offset = log.stat().st_size
    controls.chord(0xff0d)  # Right Ctrl + Enter
    wait(process, "fullscreen", lambda: "_NET_WM_STATE_FULLSCREEN" in prop("_NET_WM_STATE")
         and rect() == (0, 0, *screen))
    full = ready_for("fullscreen", offset, fullscreen=True)
    if changed(first, full, 0, 90 * scale) < 100:
        raise RuntimeError("the host caption still covers the fullscreen guest")
    offset = log.stat().st_size
    controls.chord(0xff0d)
    wait(process, "exit fullscreen", lambda: rect()[2:] == original)
    ready_for("restored", offset)
    close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--vm", type=Path, default=ROOT / "target/release/orbita-vm")
    parser.add_argument("--efi", type=Path, default=ROOT / "target/x86_64-orbita-uefi/release/orbita-kernel.efi")
    parser.add_argument("--accel", choices=("auto", "software", "kvm"), default="auto")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--scale", type=int, choices=MONITORS, default=1)
    parser.add_argument("--cpu-ui", action="store_true", help="force and verify the software compositor")
    parser.add_argument("--phone", action="store_true", help="use a phone EFI and verify taps and swipes")
    parser.add_argument("--timeout", type=int, default=240)
    args = parser.parse_args()
    if not args.vm.is_file() or not args.efi.is_file():
        parser.error("provide the trusted window build of Orbita VM and the matching EFI")
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    log = out / "guest.log"
    with tempfile.TemporaryDirectory(prefix="orbita-window-") as directory:
        work = Path(directory).resolve()
        cmd = [args.vm, "boot", args.efi, work / "disk.img", "--window", "--accel=" + args.accel]
        if args.phone:
            cmd.append("--phone")
        if args.cpu_ui:
            cmd.append("--cpu-ui")
        with private_display(work, out, args.scale, args.phone) as (controls, env), log.open("wb") as stdout:
            with subprocess.Popen(cmd, env=env, stdin=subprocess.DEVNULL,
                                  stdout=stdout, stderr=stdout) as process:
                try:
                    exercise(process, controls, env, log, out, args.scale, args.timeout, args.phone)
                    output = log.read_text(errors="replace")
                    if not composed(output, PHONE if args.phone else DESKTOP, args.cpu_ui):
                        raise RuntimeError("guest and host did not confirm the requested UI renderer")
                    print("CPU_UI_PASS" if args.cpu_ui else "VULKAN_UI_PASS", flush=True)
                    print("NATIVE_PHONE_WINDOW_PASS" if args.phone else "NATIVE_WINDOW_CHROME_PASS",
                          flush=True)
                finally:
                    if process.poll() is None:
                        process.kill()


if __name__ == "__main__":
    main()
