#!/usr/bin/env python3
"""Check partial USB binding and removal in the desktop test-kit inspector."""
from functools import partial
import re
import runpy
from pathlib import Path

from gui_fixture import actions, arguments, gui, run
from test_kit_fixture import Kit, MODE
from usb_hid_receiver import Receiver

changed = runpy.run_path(str(Path(__file__).with_name("qemu-hardware.py")))["changed"]
FIRST = (365, 222, 960, 272)
SECOND = (365, 298, 960, 350)


def check_report(raw, *, attached):
    rows = raw.decode("utf-8").splitlines()
    if attached:
        required = (
            r"port=\d+\.3\.2 slot=\d+ speed=1 1209:0069 Mouse Keyboard#13 if=1 report-id .*id=11 bytes=8 XY=12/12",
            r"unbound port=\d+\.3\.2 speed=1 1209:0069 if=0 class=03:01:01 reason=boot-stall",
            r"unbound port=\d+\.5 speed=1 0403:6001 if=0 class=ff:[\da-f:]+ reason=class",
        )
    else:
        required = (r"port=\d+\.5 slot=\d+ speed=1 0627:0001 Mouse",)
        if any("1209:0069" in line or "0403:6001" in line for line in rows):
            raise AssertionError("removed device identity retained in inventory")
    for pattern in required:
        if sum(bool(re.search(pattern, line)) for line in rows) != 1:
            raise AssertionError(f"unexpected inventory for {pattern!r}: {rows!r}")
    if any("disk=" in line for line in rows):
        raise AssertionError("desktop activated USB storage")


def exercise(qmp, out, root, verifier, *, receiver):
    receiver.start()
    kit = Kit(qmp, out, root)
    persist = actions(qmp, out, root, verifier, "usb")[-1]

    def inventory(name):
        kit.key("ctrl", "alt", "t")
        kit.cycles()
        kit.text(f"usb devices > /home/user/{name}")
        kit.key("ret")
        kit.cycles()
        report = persist(name)
        kit.key("ctrl", "w")
        kit.cycles()
        return report

    def search(query):
        kit.key("ctrl", "f")
        kit.text(query)

    kit.wait("test-kit ready")
    kit.wait("gui first frame")
    gui["desktop_baseline"](kit.capture, "home", timeout=70)
    kit.click(60, 660, twice=True)
    kit.capture("devices")
    search("1209")
    empty = kit.capture("empty")
    receiver.attach()
    log = kit.wait("interface=1 keyboard_id=13")
    assert log.count("vid=0403 pid=6001") == 1
    kit.cycles()
    connected = kit.capture("partial")
    for area in (FIRST, SECOND):
        if changed(empty, connected, area) < 1000:
            raise AssertionError("working and rejected interfaces need separate rows")
    kit.click(525, 320)
    kit.move(60, 660)
    details = kit.capture("details")
    if changed(connected, details, (370, 357, 940, 397)) < 350:
        raise AssertionError("rejected interface details did not expand")
    check_report(inventory("usbbefore"), attached=True)

    offset = len(kit.serial.read_text(errors="replace"))
    # Unplug the receiver plus its parent hub between two guest scans.
    qmp.call("stop")
    try:
        qmp.call("device_del", id="receiver")
        qmp.call("device_del", id="hub2")
    finally:
        qmp.call("cont")
    kit.wait(" downstream=3 slot=", offset)
    kit.cycles()
    removed = kit.capture("removed")
    for area in (FIRST, SECOND):
        if changed(empty, removed, area) > 100:
            raise AssertionError("stale receiver information after detaching the branch")

    search("0403")
    serial = kit.capture("unbound")
    if changed(empty, serial, FIRST) < 1000:
        raise AssertionError("unbound USB serial adapter is missing")
    offset = len(kit.serial.read_text(errors="replace"))
    qmp.call("stop")
    try:
        qmp.call("device_del", id="unsupported")
        qmp.call("device_add", driver="usb-mouse", bus="kit.0", port="2.5", id="replacement")
    finally:
        qmp.call("cont")
    kit.wait("vid=0627 pid=0001", offset)
    kit.cycles()
    new = kit.capture("replaced")
    if changed(empty, new, FIRST) > 100:
        raise AssertionError("unsupported USB adapter still visible after replacement")
    check_report(inventory("usbafter"), attached=False)
    print("X86_64_USB_DIAGNOSTICS_PASS", flush=True)


if __name__ == "__main__":
    args = arguments(__doc__).parse_args()
    if not args.verifier.is_file():
        raise FileNotFoundError("build gui_workflow_disk")
    # A refusal of Boot alone is recoverable with a valid Report descriptor.
    rx = Receiver(combo=True, unreadable_keys=True)
    try:
        fd = rx.child.fileno()
        run(args, partial(exercise, receiver=rx), desktop_mode=MODE, pass_fds=(fd,), devices=(
            "-device", "qemu-xhci,id=kit",
            "-device", "usb-hub,bus=kit.0,port=2,id=hub1",
            "-device", "usb-hub,bus=kit.0,port=2.3,id=hub2",
            "-chardev", f"socket,id=rx,fd={fd}",
            "-device", "usb-redir,chardev=rx,id=receiver,bus=kit.0,port=2.3.2",
            "-chardev", "null,id=unused",
            "-device", "usb-serial,chardev=unused,always-plugged=on,bus=kit.0,port=2.5,id=unsupported",
        ))
    finally:
        rx.close()
