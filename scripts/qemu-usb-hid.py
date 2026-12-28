#!/usr/bin/env python3
"""A desktop EFI or Live USB xHCI test without i8042, PS/2 or virtio input."""
import argparse
from contextlib import ExitStack
from pathlib import Path
import re
import runpy
import shutil
import subprocess
import tempfile
import time

ui = runpy.run_path(str(Path(__file__).with_name("qemu-workspaces.py")))


def hubs(depth):
    """Each additional hub is on port 3. The keyboard stays on the first."""
    return ["2" + ".3" * level for level in range(depth)]


def pointer_port(depth):
    return "2" + ".3" * (depth - 1) + ".2" if depth else "3"


def check_branch_detach(log, root, depth):
    # The port prefix is anchored at the root hub, not QEMU's bus number.
    paths = re.findall(r"usb: detach port=\d+ downstream=\d+ slot=\d+ path=([\d.]+)", log)
    sub = [root + ".3" * i for i in range(1, depth)]
    expected = [sub[-1] + ".2", *reversed(sub)]
    if paths != expected:
        raise AssertionError(f"unexpected USB slots retired: {paths}, expected {expected}")


def exercise(q, log, out, args, receiver):
    hub, dma32, same_poll = args.hub, args.dma32, args.same_poll
    mouse_bus = "point.0" if args.split else "xhci.0"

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

    pressed = False

    def move(x, y):
        if receiver:
            receiver.report(x, y, pressed)
            time.sleep(.23)
            return
        q.call("input-send-event", events=[
            {"type": "rel", "data": {"axis": axis, "value": v}}
            for axis, v in [("x", x), ("y", y)] if v])
        time.sleep(.23)

    def button(down):
        nonlocal pressed
        if receiver:
            pressed = down
            receiver.report(left=pressed)
            time.sleep(.25)
            return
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
        # Two host screendumps can repeat a half-transparent animation frame
        # under CPU contention. Wait for a new guest compositor interval
        # before checking for a visible change and matching frames.
        wait("gui timings backend=gop", len(ui["read_serial"](log)))
        deadline = time.monotonic() + 20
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
        deadline = time.monotonic() + 20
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
        depth = args.hub_depth
        assert boot.count("usb: Hub port=") == depth, [
            s for s in boot.splitlines() if s.startswith("usb:")]
        assert boot.count(" downstream=") >= depth + int(not receiver)
        root = re.search(r"usb: Hub port=(\d+)", boot).group(1)
        if args.unsupported:
            # An unbound USB serial adapter must not be reset on each hub
            # interrupt. Replacing it on the same port should still work.
            skipped = f"usb: hub port={root} downstream=5 skipped (no supported interface)"
            boot = wait("gui timings backend=gop", len(boot))
            if boot.count(skipped) != 1:
                raise AssertionError(f"unbound USB function enumerated {boot.count(skipped)} times")
            offset = len(boot)
            q.call("stop")
            try:
                q.call("device_del", id="unsupported")
                q.call("device_add", driver="usb-mouse", bus=mouse_bus, id="replacement", port="2.5")
            finally:
                q.call("cont")
            count = 1 if receiver else 2
            wait(f"pointer = USB HID mouse count={count}", offset)
            after = wait(f"usb: hub port={root} downstream=5 slot=", offset)
            q.call("device_del", id="replacement")
            wait(f"usb: detach port={root} downstream=5 slot=", len(after))
            if receiver:
                boot = wait("pointer = keyboard fallback (Ctrl+Alt) count=0", len(after))
            else:
                boot = wait("pointer = USB HID mouse count=1", len(after))
            assert boot.count(skipped) == 1
            print("USB unsupported peer skipped once and replaced on the same port", flush=True)
    if args.split:
        assert "usb: xHCI candidates=2 active=2" in boot
    if args.desktop_packages:
        assert "usb: Storage port=" not in boot
    else:
        assert "usb: Storage port=" in boot
    if receiver:
        assert "pointer = keyboard fallback (Ctrl+Alt) count=0" in boot
        receiver.attach()
        offset = len(boot)
        layout = ("interface=1 report_id=11 bytes=8 x_bits=12 y_bits=12" if args.packed_receiver
                  else "interface=1 report_id=7 bytes=9 x_bits=16 y_bits=16")
        if args.pen_receiver:
            layout = "interface=1 report_id=14 bytes=10 x_bits=16 y_bits=16"
        for marker in ("vid=1209 pid=0069", "usb: HID STALL recovered", layout,
                       "pointer = USB HID mouse count=1"):
            boot = wait(marker, offset)
        if args.high_speed:
            assert any("usb: Mouse port=" in s and "speed=3" in s and "vid=1209 pid=0069" in s
                       for s in boot[offset:].splitlines()), "USB High Speed receiver was not enumerated"
    for marker in ("usb: Keyboard port=", "usb: Mouse port=", "pointer = USB HID mouse count=1"):
        assert marker in boot, [s for s in boot.splitlines() if "usb:" in s or "pointer =" in s]
    if hub and depth > 1:
        route = root + ".3" * (depth - 1) + ".2"
        wait(f"path={route} tt=0x0")
    background = strip(capture("desktop"))
    if args.combo_receiver:
        # Ctrl+Alt+T must be delivered by the same interrupt IN as
        # pointer movement. The sibling keyboard stays idle here.
        assert "interface=1 keyboard_id=13" in boot
        offset = len(ui["read_serial"](log))
        receiver.keyboard(0x05, 0x17)
        time.sleep(.12)
        receiver.keyboard()
        event = wait("usb: Keyboard first input", offset)
        assert "ep=5 interface=1 bytes=9" in event[offset:]
    else:
        key("ctrl", "alt", "t")
        wait("usb: Keyboard first input")
    wait("desktop: builtin terminal opened window=")
    before = settled_view("terminal", 0, background)
    # The synthetic devices start at (960,540), the title bar is at y=270..316.
    offset = len(ui["read_serial"](log))
    if receiver:
        # Ignore the vendor ID even though its contents look like pressed
        # buttons. Send a single large relative move or absolute pen hover.
        receiver.report(vendor=True)
        move(0, -247)
    else:
        for y in (-85, -85, -77):
            move(0, y)
    first = wait("usb: Mouse first input", offset)
    if receiver:
        report = "interface=1 bytes=8" if args.packed_receiver else "interface=1 bytes=9"
        if args.pen_receiver:
            report = "interface=1 bytes=10"
        assert any("usb: Mouse first input" in s and report in s for s in first[offset:].splitlines())
    button(True)
    if args.packed_receiver or args.pen_receiver:
        receiver.report(vendor=True)  # another ID must not end this drag
    steps = (160,) if receiver else (96, 64)
    if args.burst:
        steps = (10,) * 16
        for dx in steps:
            receiver.report(dx, 0, left=True)
    else:
        for dx in steps:
            move(dx, 0)
    if args.pen_receiver:
        # The keyboard drag below must inherit the last valid pen position.
        receiver.report(leave=True)
        pressed = False
        time.sleep(.25)
    else:
        button(False)
    origin = sum(steps)
    check_drag("dragged", before, 0, origin)
    if args.combo_receiver:
        key("ctrl", "minus")
    if hub and depth > 1 and receiver:
        # Fit the full dotted USB path and both axis widths in the
        # 760-pixel terminal, using its own Ctrl+- shortcut.
        key("ctrl", "minus")
    command("usb devices")
    wait("gui timings backend=gop", len(ui["read_serial"](log)))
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

    if args.combo_receiver:
        # ID 12 holds the mouse. ID 13 holds Shift. ID 11 confirms the
        # drag is still active after the keyboard report. Do not send any
        # release reports before detaching this receiver.
        restored = settled_view("combo-restored", origin, calculator)
        button(True)
        receiver.keyboard(0x02)
        time.sleep(.16)
        move(32, 0)
        check_drag("combo-held", restored, origin, 32)
        origin += 32
    offset = len(ui["read_serial"](log))
    q.call("device_del", id="mouse")
    receiver = None
    wait("usb: detach port=", offset)
    wait("pointer = keyboard fallback (Ctrl+Alt) count=0", offset)
    # The keyboard must inherit the pointer on the title bar. Reconnect
    # the mouse while dragging; releasing at screen centre jumps the window.
    fallback = settled_view("fallback", origin, calculator)
    if args.combo_receiver:
        # Moving the fallback cursor must not drag the terminal. The
        # sibling keyboard must still type an exact lower-case command.
        key("ctrl", "alt", "right")
        after = strip(capture("combo-released"), origin)
        assert ui["changed"](fallback, after) < 3000, "mouse button still held after unplug"
        key("ctrl", "alt", "left")
        offset = len(ui["read_serial"](log))
        command("bg calculator")
        wait("desktop: native window opened calculator pid=", offset)
        calculator = settled_view("combo-calculator", origin, fallback)
        key("ctrl", "w")
        wait("desktop job calculator exit=0", offset)
        fallback = settled_view("combo-fallback", origin, calculator)
        print("USB combo keyboard and pointer released on unplug", flush=True)
    hold(True, "ctrl", "alt", "ret")
    try:
        # A host-scheduled keyup can arrive after the 450 ms guest
        # repeat threshold under TCG contention. Schedule each release
        # in QEMU virtual time, independently of the held drag chord.
        for _ in range(3):
            key("right")
        distance = 3 * 24
        held = check_drag("keyboard-drag", fallback, origin, distance)
        offset = len(ui["read_serial"](log))
        q.call("device_add", driver="usb-mouse", bus=mouse_bus, id="mouse2",
               port=pointer_port(args.hub_depth))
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
    if hub and depth > 1:
        # Simulate one unplug of a populated branch. Remove the virtual
        # leaves first, with all guest CPUs stopped. The OS cannot process
        # leaf interrupts before seeing the outer hub's connection change.
        offset = len(ui["read_serial"](log))
        q.call("stop")
        try:
            q.call("device_del", id="mouse2")
            for index in range(depth, 1, -1):
                q.call("device_del", id=f"hub{index}")
        finally:
            q.call("cont")
        removed = wait("pointer = keyboard fallback (Ctrl+Alt) count=0", offset)
        check_branch_detach(removed[offset:], root, depth)
        offset = len(removed)
        for index, port in enumerate(hubs(depth)[1:], 2):
            q.call("device_add", driver="usb-hub", bus=mouse_bus, id=f"newhub{index}", port=port)
        q.call("device_add", driver="usb-mouse", bus=mouse_bus, id="mouse3",
               port=pointer_port(depth))
        wait(f"path={route} tt=0x0", offset)
        wait("pointer = USB HID mouse count=1", offset)
        move(-12, 0)
        wait("usb: Mouse first input", offset)
        # Ctrl+W from the sibling keyboard must still reach the terminal.
        print("USB branch retired and reattached", route, flush=True)
    key("ctrl", "w")
    result = wait("desktop: builtin terminal closed window=")
    assert result.count("UEFI entry reached") == 1
    for forbidden in ("panic", "exit=139", "completion timeout", "interrupt endpoint stopped"):
        assert forbidden not in result.lower(), forbidden
    print("USB keyboard with held modifier, mouse drag, unplug and reconnect passed", flush=True)


def media(args, root):
    if not args.desktop_packages:
        return [
            "-drive", f"file={args.image},format=raw,if=none,readonly=on,id=live",
            "-device", "usb-storage,bus=xhci.0,port=1,drive=live,bootindex=1",
            "-boot", "strict=on",
        ]
    # Desktop EFI uses a clean 32 MiB home and a disposable package copy.
    # Never let QEMU open the original image or the real package set for write.
    boot = root / "esp" / "EFI" / "BOOT"
    boot.mkdir(parents=True)
    shutil.copyfile(args.image, boot / "BOOTX64.EFI")
    shutil.copyfile(args.desktop_packages, root / "packages.img")
    runpy.run_path(str(Path(__file__).with_name("orbita_disk.py")))["create"](root / "disk.img", 32)
    return [
        "-drive", f"file={root}/disk.img,format=raw,if=none,id=d",
        "-device", "ich9-ahci,id=storage",
        "-device", "ide-hd,drive=d,bus=storage.0",
        "-drive", f"file={root}/packages.img,format=raw,if=none,id=p",
        "-device", "ide-hd,drive=p,bus=storage.1",
        "-drive", f"format=raw,file=fat:rw:{root}/esp",
    ]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path, help="Live USB .img or desktop BOOTX64.EFI with --desktop-packages")
    parser.add_argument("--desktop-packages", type=Path, help="run desktop EFI with this package image")
    parser.add_argument("--receiver", action="store_true", help="USB composite HID via a private usbredir socket")
    parser.add_argument("--packed-receiver", action="store_true",
                        help="use 12-bit Y/X axes, wide vendor data and a separate button report")
    parser.add_argument("--combo-receiver", action="store_true",
                        help="send keyboard and packed mouse reports over the same interrupt IN")
    parser.add_argument("--pen-receiver", action="store_true",
                        help="send absolute USB Digitizers / Pen reports with tilt, pressure and proximity loss")
    parser.add_argument("--burst", action="store_true",
                        help="deliver 16 consecutive 10-pixel moves before releasing the mouse")
    parser.add_argument("--high-speed", action="store_true",
                        help="attach the selected synthetic receiver at USB High Speed (direct only)")
    parser.add_argument("--cpus", type=int, choices=range(1, 9), default=4)
    parser.add_argument("--split", action="store_true", help="place the mouse on a second xHCI controller")
    parser.add_argument("code", type=Path)
    parser.add_argument("variables", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--qemu", default="qemu-system-x86_64")
    parser.add_argument("--accel", default="tcg")
    parser.add_argument("--controller", choices=("qemu-xhci", "nec-usb-xhci"), default="qemu-xhci")
    topology = parser.add_mutually_exclusive_group()
    topology.add_argument("--hub", dest="hub_depth", action="store_const", const=1, default=0,
                          help="place both input devices behind one USB 2.0 hub")
    topology.add_argument("--hub-depth", type=int, choices=range(1, 6), default=0,
                          help="cascade USB 2.0 hubs and replug the pointer branch")
    parser.add_argument("--unsupported", action="store_true",
                        help="put an unbound USB serial adapter on the first hub, then replace it")
    parser.add_argument("--bridge", action="store_true", help="use an xHCI controller behind PCIe")
    parser.add_argument("--same-poll", action="store_true", help="swap the held keyboard while all vCPUs are paused")
    parser.add_argument("--dma32", action="store_true", help="require an xhci-dma32 build with 4 GiB RAM")
    args = parser.parse_args()
    args.hub = bool(args.hub_depth)
    args.packed_receiver = args.packed_receiver or args.combo_receiver
    if args.pen_receiver and args.packed_receiver:
        parser.error("--pen-receiver requires a separate profile from packed or combo mice")
    args.receiver = args.receiver or args.packed_receiver or args.pen_receiver
    out = args.output
    if args.burst and not args.receiver:
        parser.error("--burst requires a synthetic receiver")
    if args.high_speed and (not args.receiver or args.hub):
        parser.error("--high-speed requires a direct receiver without QEMU Full Speed hubs")
    if args.unsupported and not args.hub:
        parser.error("--unsupported requires a hub")
    if args.hub and args.split:
        parser.error("--hub and --split select different physical configurations")
    files = [args.image, args.code, args.variables]
    if args.desktop_packages:
        files.append(args.desktop_packages)
    if not all(p.is_file() and "," not in str(p) for p in files):
        parser.error("use regular input files, without commas")
    if "," in str(out):
        parser.error("invalid output path")
    out.mkdir(parents=True, exist_ok=False)
    shutil.copyfile(args.variables, out / "vars.fd")
    with tempfile.TemporaryDirectory(prefix="orbita-usb-") as root:
        if "," in root:
            parser.error("invalid temporary directory")
        run(args, out, Path(root))


def run(args, out, root):
    log = out / "serial.log"
    mouse_bus = "point.0" if args.split else "xhci.0"
    controller = (["-device", "pcie-root-port,id=usbroot,bus=pcie.0,chassis=1,slot=1",
                   "-device", f"{args.controller},id=xhci,bus=usbroot,addr=0x0"]
                  if args.bridge else ["-device", f"{args.controller},id=xhci"])
    with ExitStack() as stack:
        receiver = None
        fds = ()
        port = pointer_port(args.hub_depth)
        if args.receiver:
            from usb_hid_receiver import Receiver
            receiver = Receiver(packed=args.packed_receiver, combo=args.combo_receiver,
                                high_speed=args.high_speed, pen=args.pen_receiver)
            stack.callback(receiver.close)
            fds = (receiver.child.fileno(),)
            mouse = ["-chardev", f"socket,id=rx,fd={fds[0]}",
                     "-device", f"usb-redir,chardev=rx,id=mouse,bus={mouse_bus},port={port}"]
        else:
            mouse = ["-device", f"usb-mouse,bus={mouse_bus},port={port},id=mouse"]
        qemu = [
            args.qemu, "-machine", "q35,i8042=off", "-accel", args.accel, "-cpu", "max", "-m", "4096M" if args.dma32 else "768M", "-smp", str(args.cpus),
            "-vga", "std", "-fw_cfg", "opt/ovmf/XResolution,string=1920", "-fw_cfg", "opt/ovmf/YResolution,string=1080",
            "-drive", f"if=pflash,format=raw,readonly=on,file={args.code}",
            "-drive", f"if=pflash,format=raw,file={out}/vars.fd",
            *controller,
            *(["-device", "nec-usb-xhci,id=point"] if args.split else []),
            *media(args, root),
            *(part for index, path in enumerate(hubs(args.hub_depth), 1)
              for part in ("-device", f"usb-hub,bus=xhci.0,port={path},id=hub{index}")),
            "-device", f"usb-kbd,bus=xhci.0,port={'2.1' if args.hub else '2'},id=keyboard",
            *mouse,
            *(["-chardev", "null,id=unused", "-device",
               "usb-serial,chardev=unused,always-plugged=on,bus=xhci.0,port=2.5,id=unsupported"]
              if args.unsupported else []),
            "-nic", "none", "-device", "virtio-rng-pci", "-display", "none",
            "-serial", f"file:{log}", "-no-reboot", "-qmp", "stdio",
        ]
        with subprocess.Popen(qemu, pass_fds=fds, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
            try:
                if receiver:
                    receiver.start()
                exercise(ui["Qmp"](proc.stdout, proc.stdin), log, out, args, receiver)
            finally:
                if proc.poll() is None:
                    proc.terminate()


if __name__ == "__main__":
    main()
