#!/usr/bin/env python3
"""A Live xHCI test without i8042, PS/2, virtio input or an absolute pointer."""
import argparse
from pathlib import Path
import runpy
import shutil
import subprocess
import time

ui = runpy.run_path(str(Path(__file__).with_name("qemu-workspaces.py")))


def exercise(q, log, out, hub):
    def wait(marker, offset=0):
        text = ui["wait_for"](log, 70, lambda s: marker in s[offset:], marker)
        print(next(line for line in text[offset:].splitlines() if marker in line), flush=True)
        return text

    def key(*codes):
        q.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes], **{"hold-time": 60})
        time.sleep(.18)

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
        # Terminal's left edge and contents, far from the pointer.
        return b"".join(rgb[(row * w + 500) * 3:(row * w + 735) * 3] for row in range(312, 665))

    boot = wait("gui timings backend=gop")
    if hub:
        assert "usb: Hub port=" in boot and boot.count(" downstream=") >= 2
    for marker in ("usb: Keyboard port=", "usb: Mouse port=", "usb: Storage port=",
                   "pointer = USB HID mouse"):
        assert marker in boot, [s for s in boot.splitlines() if "usb:" in s or "pointer =" in s]
    key("ctrl", "alt", "t")
    wait("usb: Keyboard first input")
    wait("desktop: workspace terminal pid=")
    before = capture("terminal")
    # Relative pointer begins at (960,540), the title bar is at y=270..316.
    for y in (-85, -85, -77):
        move(0, y)
    wait("usb: Mouse first input")
    button(True)
    move(96, 0)
    move(64, 0)
    button(False)
    moved = capture("dragged")
    diff = ui["changed"](before, moved)
    print("USB mouse terminal drag changed", diff, "components", flush=True)
    assert diff > 10000, "USB drag did not move the terminal"
    command("usb devices")
    capture("inventory")
    command("bg calculator")
    wait("desktop: native window opened calculator pid=")
    capture("calculator")
    key("ctrl", "w")
    wait("desktop job calculator exit=0")
    time.sleep(.7)

    offset = len(ui["read_serial"](log))
    q.call("device_del", id="mouse")
    wait("usb: detach port=", offset)
    time.sleep(.5)
    q.call("device_add", driver="usb-mouse", bus="xhci.0", id="mouse2", port="2.2" if hub else "3")
    wait("usb: Mouse port=", offset)
    move(45, 0)
    wait("usb: Mouse first input", offset)
    key("ctrl", "w")
    result = wait("desktop job terminal exit=0")
    assert result.count("UEFI entry reached") == 1
    for forbidden in ("panic", "exit=139", "completion timeout", "interrupt endpoint stopped"):
        assert forbidden not in result.lower(), forbidden
    print("USB keyboard, mouse drag, unplug and reconnect passed", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("code", type=Path)
    parser.add_argument("variables", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--qemu", default="qemu-system-x86_64")
    parser.add_argument("--accel", default="tcg")
    parser.add_argument("--hub", action="store_true", help="place both input devices behind a USB hub")
    args = parser.parse_args()
    out = args.output
    if not all(p.is_file() and "," not in str(p) for p in [args.image, args.code, args.variables]):
        parser.error("use regular input files, without commas")
    if "," in str(out):
        parser.error("invalid output path")
    out.mkdir(parents=True, exist_ok=False)
    shutil.copyfile(args.variables, out / "vars.fd")
    log = out / "serial.log"
    qemu = [
        args.qemu, "-machine", "q35,i8042=off", "-accel", args.accel, "-m", "768M", "-smp", "4",
        "-vga", "std", "-fw_cfg", "opt/ovmf/XResolution,string=1920", "-fw_cfg", "opt/ovmf/YResolution,string=1080",
        "-drive", f"if=pflash,format=raw,readonly=on,file={args.code}",
        "-drive", f"if=pflash,format=raw,file={out}/vars.fd",
        "-device", "qemu-xhci,id=xhci", "-drive", f"file={args.image},format=raw,if=none,readonly=on,id=live",
        "-device", "usb-storage,bus=xhci.0,port=1,drive=live,bootindex=1",
        *(["-device", "usb-hub,bus=xhci.0,port=2,id=hub"] if args.hub else []),
        "-device", f"usb-kbd,bus=xhci.0,port={'2.1' if args.hub else '2'},id=keyboard",
        "-device", f"usb-mouse,bus=xhci.0,port={'2.2' if args.hub else '3'},id=mouse",
        "-netdev", "user,id=net", "-device", "e1000,netdev=net", "-display", "none",
        "-serial", f"file:{log}", "-boot", "strict=on", "-no-reboot", "-qmp", "stdio",
    ]
    with subprocess.Popen(qemu, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        try:
            exercise(ui["Qmp"](proc.stdout, proc.stdin), log, out, args.hub)
        finally:
            if proc.poll() is None:
                proc.terminate()


if __name__ == "__main__":
    main()
