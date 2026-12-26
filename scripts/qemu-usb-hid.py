#!/usr/bin/env python3
"""A Live xHCI test without i8042, PS/2, virtio input or an absolute pointer."""
import argparse
from pathlib import Path
import runpy
import shutil
import subprocess
import time

ui = runpy.run_path(str(Path(__file__).with_name("qemu-workspaces.py")))


def exercise(q, log, out, hub, dma32, same_poll):
    def wait(marker, offset=0):
        text = ui["wait_for"](log, 70, lambda s: marker in s[offset:], marker)
        print(next(line for line in text[offset:].splitlines() if marker in line), flush=True)
        return text

    def key(*codes):
        q.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes], **{"hold-time": 60})
        time.sleep(.18)

    def hold(down, *codes, delay=.3):
        q.call("input-send-event", events=[
            {"type": "key", "data": {"down": down, "key": {"type": "qcode", "data": code}}}
            for code in codes])
        time.sleep(delay)

    def command(line):
        for c in line:
            key("spc" if c == " " else c)
        key("ret")

    def move(x, y):
        q.call("input-send-event", events=[
            {"type": "rel", "data": {"axis": axis, "value": v}}
            for axis, v in [("x", x), ("y", y)] if v])
        time.sleep(.23)

    def button(down):
        q.call("input-send-event", events=[
            {"type": "btn", "data": {"button": "left", "down": down}}])
        time.sleep(.25)

    def capture(name):
        time.sleep(.55)
        path = out / f"{name}.ppm"
        q.call("screendump", filename=str(path.resolve()))
        w, h, rgb = ui["read_ppm"](path)
        assert (w, h) == (1920, 1080)
        return rgb

    def strip(rgb, dx=0):
        # The terminal opens at x=520 on this 1920x1080 desktop. Sample
        # its opaque body, away from the pointer and wallpaper.
        return b"".join(rgb[(row * 1920 + 520 + dx) * 3:(row * 1920 + 735 + dx) * 3]
                        for row in range(312, 665))

    def settled_view(name, origin, hidden):
        # The shell reports opening before the first composited frame.
        # Wait for both a visible change and two matching frames.
        deadline = time.monotonic() + 12
        previous = hidden
        while True:
            current = strip(capture(name), origin)
            if ui["changed"](hidden, current) > 10000 and ui["changed"](previous, current) < 3000:
                return current
            if time.monotonic() >= deadline:
                raise AssertionError(f"{name}: scene did not change and settle")
            previous = current

    def check_drag(name, before, origin, distance):
        # A repaint alone changes pixels. Require the content to follow the
        # motion, allowing for a blinking caret and a changing focus ring.
        deadline = time.monotonic() + 10
        while True:
            moved = capture(name)
            diff = ui["changed"](before, strip(moved, origin))
            translated = strip(moved, origin + distance)
            aligned = ui["changed"](before, translated)
            if diff > 10000 and aligned < 3000:
                print(name, distance, "px,", diff, "changes,", aligned, "after alignment", flush=True)
                return translated
            if time.monotonic() >= deadline:
                raise AssertionError(f"{name} did not move the terminal by {distance} px: "
                                     f"{diff} changes, {aligned} after alignment")

    boot = wait("gui timings backend=gop")
    if dma32:
        assert "usb: DMA32 pool pages=" in boot
        assert "dma64=false dma32_pool=true" in boot
    if hub:
        assert "usb: Hub port=" in boot and boot.count(" downstream=") >= 2
    for marker in ("usb: Keyboard port=", "usb: Mouse port=", "usb: Storage port=",
                   "pointer = USB HID mouse count=1"):
        assert marker in boot, [s for s in boot.splitlines() if "usb:" in s or "pointer =" in s]
    background = strip(capture("desktop"))
    key("ctrl", "alt", "t")
    wait("usb: Keyboard first input")
    wait("desktop: builtin terminal opened window=")
    before = settled_view("terminal", 0, background)
    # Relative pointer begins at (960,540), the title bar is at y=270..316.
    for y in (-85, -85, -77):
        move(0, y)
    wait("usb: Mouse first input")
    button(True)
    steps = (96, 64)
    for dx in steps:
        move(dx, 0)
    button(False)
    origin = sum(steps)
    check_drag("dragged", before, 0, origin)
    command("usb devices")
    inventory = strip(capture("inventory"), origin)
    # Hold Shift while detaching. The old slot must publish its own break
    # event or the next lower-case command will be typed in upper case.
    offset = len(ui["read_serial"](log))
    hold(True, "shift", delay=.4)
    # With the VM paused, the guest cannot observe the disconnected
    # state. It must retire the old slot based on the latched change.
    if same_poll:
        q.call("stop")
    try:
        q.call("device_del", id="keyboard")
        if not same_poll:
            wait("usb: detach port=", offset)
        q.call("device_add", driver="usb-kbd", bus="xhci.0", id="keyboard2",
               port="2.1" if hub else "2")
    finally:
        if same_poll:
            q.call("cont")
    if same_poll:
        wait("usb: detach port=", offset)
    wait("usb: Keyboard port=", offset)
    command("bg calculator")
    wait("usb: Keyboard first input", offset)
    wait("desktop: native window opened calculator pid=")
    calculator = settled_view("calculator", origin, inventory)
    key("ctrl", "w")
    wait("desktop job calculator exit=0")
    time.sleep(.7)

    offset = len(ui["read_serial"](log))
    q.call("device_del", id="mouse")
    wait("usb: detach port=", offset)
    wait("pointer = keyboard fallback (Ctrl+Alt) count=0", offset)
    # The keyboard must inherit the pointer on the title bar. Reconnect
    # the mouse while dragging; releasing at screen centre jumps the window.
    fallback = settled_view("fallback", origin, calculator)
    hold(True, "ctrl", "alt", "ret")
    try:
        for _ in range(3):
            hold(True, "right")
            hold(False, "right")
        distance = 3 * 24
        held = check_drag("keyboard-drag", fallback, origin, distance)
        offset = len(ui["read_serial"](log))
        q.call("device_add", driver="usb-mouse", bus="xhci.0", id="mouse2", port="2.2" if hub else "3")
        wait("usb: Mouse port=", offset)
        wait("pointer = USB HID mouse count=1", offset)
    finally:
        hold(False, "ret", "alt", "ctrl")
    move(45, 0)
    wait("usb: Mouse first input", offset)
    released = strip(capture("reconnected"), origin + distance)
    residual = ui["changed"](held, released)
    assert residual < 3000, f"terminal jumped when the mouse connected: {residual} changes"
    print("Terminal kept its position across USB reconnect", residual, "changes", flush=True)
    key("ctrl", "w")
    result = wait("desktop: builtin terminal closed window=")
    assert result.count("UEFI entry reached") == 1
    for forbidden in ("panic", "exit=139", "completion timeout", "interrupt endpoint stopped"):
        assert forbidden not in result.lower(), forbidden
    print("USB keyboard with held modifier, mouse drag, unplug and reconnect passed", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("code", type=Path)
    parser.add_argument("variables", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--qemu", default="qemu-system-x86_64")
    parser.add_argument("--accel", default="tcg")
    parser.add_argument("--controller", choices=("qemu-xhci", "nec-usb-xhci"), default="qemu-xhci")
    parser.add_argument("--hub", action="store_true", help="place both input devices behind a USB hub")
    parser.add_argument("--bridge", action="store_true", help="use an xHCI controller behind PCIe")
    parser.add_argument("--same-poll", action="store_true", help="swap the held keyboard while all vCPUs are paused")
    parser.add_argument("--dma32", action="store_true", help="require an xhci-dma32 build with 4 GiB RAM")
    args = parser.parse_args()
    out = args.output
    if not all(p.is_file() and "," not in str(p) for p in [args.image, args.code, args.variables]):
        parser.error("use regular input files, without commas")
    if "," in str(out):
        parser.error("invalid output path")
    out.mkdir(parents=True, exist_ok=False)
    shutil.copyfile(args.variables, out / "vars.fd")
    log = out / "serial.log"
    controller = (["-device", "pcie-root-port,id=usbroot,bus=pcie.0,chassis=1,slot=1",
                   "-device", f"{args.controller},id=xhci,bus=usbroot,addr=0x0"]
                  if args.bridge else ["-device", f"{args.controller},id=xhci"])
    qemu = [
        args.qemu, "-machine", "q35,i8042=off", "-accel", args.accel, "-cpu", "max", "-m", "4096M" if args.dma32 else "768M", "-smp", "4",
        "-vga", "std", "-fw_cfg", "opt/ovmf/XResolution,string=1920", "-fw_cfg", "opt/ovmf/YResolution,string=1080",
        "-drive", f"if=pflash,format=raw,readonly=on,file={args.code}",
        "-drive", f"if=pflash,format=raw,file={out}/vars.fd",
        *controller, "-drive", f"file={args.image},format=raw,if=none,readonly=on,id=live",
        "-device", "usb-storage,bus=xhci.0,port=1,drive=live,bootindex=1",
        *(["-device", "usb-hub,bus=xhci.0,port=2,id=hub"] if args.hub else []),
        "-device", f"usb-kbd,bus=xhci.0,port={'2.1' if args.hub else '2'},id=keyboard",
        "-device", f"usb-mouse,bus=xhci.0,port={'2.2' if args.hub else '3'},id=mouse",
        "-netdev", "user,id=net", "-device", "e1000,netdev=net", "-display", "none",
        "-serial", f"file:{log}", "-boot", "strict=on", "-no-reboot", "-qmp", "stdio",
    ]
    with subprocess.Popen(qemu, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        try:
            exercise(ui["Qmp"](proc.stdout, proc.stdin), log, out, args.hub, args.dma32, args.same_poll)
        finally:
            if proc.poll() is None:
                proc.terminate()


if __name__ == "__main__":
    main()
