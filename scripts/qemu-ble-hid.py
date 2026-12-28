#!/usr/bin/env python3
"""Exercise a dedicated synthetic BLE H4 controller and relative mouse, with no host radio.

Requires a desktop test-kit EFI. The negative --no-lab test may use
an ordinary desktop. No network, radio, passthrough or absolute pointer.
"""
import argparse
from contextlib import closing
import os
from pathlib import Path
import runpy
import select
import shutil
import subprocess
import tempfile
import time

from bluetooth_hci_mouse import Controller, PORT

fixture = runpy.run_path(str(Path(__file__).with_name("qemu-usb-hid.py")))
ui = fixture["ui"]
desktop_baseline = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))["desktop_baseline"]


def exercise(qmp, serial, out, controller, mode):
    def wait(marker, offset=0):
        text = ui["wait_for"](serial, 100, lambda data: marker in data[offset:], marker)
        print(next(s for s in text[offset:].splitlines() if marker in s), flush=True)
        return text

    def presented():
        return wait("gui timings backend=gop", len(ui["read_serial"](serial)))

    def key(*codes):
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes], **{"hold-time": 55})
        time.sleep(.21)

    def hold(down, *codes):
        qmp.call("input-send-event", events=[
            dict(type="key", data=dict(down=down, key=dict(type="qcode", data=k))) for k in codes])
        time.sleep(.3)

    def capture(name):
        time.sleep(.7)
        path = out / f"{name}.ppm"
        qmp.call("screendump", filename=str(path.resolve()))
        w, h, rgb = ui["read_ppm"](path)
        if (w, h) != (1920, 1080):
            raise AssertionError(f"unexpected resolution {w}x{h}")
        return rgb

    def strip(rgb, dx=0):
        # Inside the terminal body. Exclude pointer, title bar, dock and caret.
        return b"".join(rgb[(row * 1920 + 520 + dx) * 3:(row * 1920 + 735 + dx) * 3]
                        for row in range(312, 665))

    def translated(name, before, origin, distance):
        deadline = time.monotonic() + 25
        while True:
            frame = capture(name)
            before_alignment = ui["changed"](before, strip(frame, origin))
            aligned = strip(frame, origin + distance)
            after_alignment = ui["changed"](before, aligned)
            if before_alignment > 10000 and after_alignment < 3000:
                print(f"{name}: {distance} px, {before_alignment} changed RGB components, "
                      f"{after_alignment} after alignment", flush=True)
                return aligned
            if time.monotonic() >= deadline:
                raise AssertionError(f"{name}: expected {distance} px, "
                                     f"{before_alignment} changes, {after_alignment} after alignment")

    def no_mouse(log):
        if "Bluetooth LE mouse (virtual)" in log:
            raise AssertionError("pointer enabled without a subscription")

    if mode == "no-lab":
        controller.child.close()
        wait("pointer = keyboard fallback")
        for _ in range(2):
            log = presented()
            no_mouse(log)
        if "virtual H4 mouse" in log or select.select([controller.host], [], [], .2)[0]:
            raise AssertionError("unexpected HCI traffic in ordinary desktop")
        print("X86_64_BLE_HID_DISABLED_PASS", flush=True)
        return
    controller.serve(deny=mode == "deny")
    if mode == "deny":
        wait("virtual H4 mouse Closed")
        wait("pointer = keyboard fallback")
        no_mouse(presented())
        if select.select([controller.host], [], [], .2)[0]:
            raise AssertionError("unexpected HCI traffic after authorization denial")
        print("X86_64_BLE_HID_DENIED_PASS", flush=True)
        return

    log = wait("pointer = Bluetooth LE mouse (virtual) count=1 panel_mask=0x0 usb_mice=0")
    for marker in ("test-kit ready", "virtual H4 mouse Scanning", "virtual H4 mouse Connecting",
                   "virtual H4 mouse Discovering", "virtual H4 mouse Ready"):
        if marker not in log:
            raise AssertionError(f"missing controller state {marker!r}")
    presented()
    # The first GOP timing report can describe the boot logo. Drag
    # alignment needs the wallpaper and terminal in the same viewport.
    desktop = strip(desktop_baseline(
        lambda label: (1920, 1080, capture(label)), "desktop", timeout=70
    )[2])
    key("ctrl", "alt", "t")
    wait("desktop: builtin terminal opened window=")
    presented()
    before = strip(capture("terminal"))
    if ui["changed"](before, desktop) < 10000:
        raise AssertionError("terminal not visible")
    # The virtual mouse must move from (960, 540) to the terminal title.
    # One unrelated notification looks like a click and must be ignored.
    controller.move(100, 500, True, handle=7)
    controller.move(0, -247)
    time.sleep(.4)
    controller.move(left=True)
    time.sleep(.4)
    for _ in range(16):
        controller.move(10, 0, True)
    dragged = translated("virtual-ble", before, 0, 160)

    # No release sent. Closing the controller must release the held button,
    # keep the final cursor position and return control to Ctrl+Alt.
    offset = len(ui["read_serial"](serial))
    if mode == "detach":
        qmp.call("device_del", id="mouse")
        wait("virtual H4 mouse attached=false", offset)
    else:
        controller.disconnect()
        wait("virtual H4 mouse Closed", offset)
    wait("pointer = keyboard fallback (Ctrl+Alt) count=0", offset)
    key("ctrl", "alt", "right")
    not_dragged = strip(capture("released"), 160)
    if ui["changed"](not_dragged, dragged) >= 3000:
        raise AssertionError("button remained pressed after disconnect")
    key("ctrl", "alt", "left")
    # QEMU's timed send-key chord must finish releasing Ctrl and Alt
    # before starting the independent keyboard drag under a loaded TCG.
    presented()
    hold(True, "ctrl", "alt", "ret")
    try:
        for _ in range(3):
            key("right")
        translated("keyboard", not_dragged, 160, 72)
    finally:
        hold(False, "ret", "alt", "ctrl")
    key("ctrl", "w")
    log = wait("desktop: builtin terminal closed window=")
    if log.count("UEFI entry reached") != 1 or any(
            bad in log.lower() for bad in ("panic", "exit=139", "completion timeout", "exception type")):
        raise AssertionError("guest did not finish cleanly")
    print("X86_64_BLE_HID_PASS " + mode, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path, help="desktop BOOTX64.EFI")
    parser.add_argument("code", type=Path)
    parser.add_argument("variables", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--desktop-packages", type=Path, required=True)
    parser.add_argument("--qemu", default="qemu-system-x86_64")
    parser.add_argument("--fragmented", action="store_true",
                        help="send split LE ACL replies and three fragments per mouse report")
    profile = parser.add_mutually_exclusive_group()
    profile.add_argument("--deny", action="store_true", help="require ATT authorization refusal")
    profile.add_argument("--detach", action="store_true", help="unplug the entire named port")
    profile.add_argument("--no-lab", action="store_true", help="prove that an ordinary EFI ignores H4")
    args = parser.parse_args()
    if args.fragmented and args.no_lab:
        parser.error("--fragmented requires an active virtual controller")
    if os.name != "posix":
        parser.error("requires anonymous POSIX socket pairs")
    mode = "deny" if args.deny else "detach" if args.detach else "no-lab" if args.no_lab else "disconnect"
    inputs = (args.image, args.code, args.variables, args.desktop_packages)
    if not all(p.is_file() and "," not in str(p) for p in inputs) or "," in str(args.output):
        parser.error("provide regular input files and paths without commas")
    out = args.output
    out.mkdir(parents=True, exist_ok=False)
    log = out / "serial.log"
    with (tempfile.TemporaryDirectory(prefix="orbita-ble-") as tmp,
          closing(Controller(fragmented=args.fragmented)) as controller):
        if "," in tmp:
            parser.error("unsupported temporary path")
        root = Path(tmp)
        shutil.copyfile(args.variables, root / "vars.fd")
        fd = controller.child.fileno()
        command = [
            args.qemu, "-machine", "q35,i8042=off", "-accel", "tcg", "-cpu", "max", "-m", "768M", "-smp", "4",
            "-vga", "std", "-fw_cfg", "opt/ovmf/XResolution,string=1920", "-fw_cfg", "opt/ovmf/YResolution,string=1080",
            "-drive", f"if=pflash,format=raw,readonly=on,file={args.code}",
            "-drive", f"if=pflash,format=raw,file={root}/vars.fd",
            *fixture["media"](args, root),
            "-device", "qemu-xhci,id=keys",
            "-device", "usb-kbd,bus=keys.0,port=2,id=keyboard",
            "-device", "virtio-serial-pci,id=lab,max_ports=2",
            "-chardev", f"socket,id=hci,fd={fd}",
            "-device", f"virtserialport,id=mouse,bus=lab.0,nr=1,name={PORT},chardev=hci",
            "-nic", "none", "-device", "virtio-rng-pci", "-display", "none",
            "-serial", f"file:{log}", "-no-reboot", "-qmp", "stdio",
        ]
        with subprocess.Popen(command, pass_fds=(fd,), stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
            try:
                qmp = ui["Qmp"](proc.stdout, proc.stdin)
                exercise(qmp, log, out, controller, mode)
                if args.fragmented:
                    print("X86_64_BLE_HID_FRAGMENTED_PASS " + mode, flush=True)
            finally:
                if proc.poll() is None:
                    proc.terminate()


if __name__ == "__main__":
    main()
