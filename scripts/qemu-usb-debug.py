#!/usr/bin/env python3
"""Test the real guest xHCI rings using a private emulated FTDI serial sink."""
from pathlib import Path
import re
import runpy
import time

from gui_fixture import arguments, run

mobile = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
Phone = mobile["Phone"]
developer_page = mobile["developer_page"]
WIRE = re.compile(rb"ORB/1 t=(\d+) fps=(\d+) ui_us=(\d+) render_us=(\d+)\r\n")
PORT = "usb-serial,id=console,bus=debugusb.0,port=1,chardev=diag,always-plugged=on"
DEVICES = ["-device", "qemu-xhci,id=debugusb,p2=1,p3=0",
           "-chardev", "file,id=diag,path=usb-debug.log", "-device", PORT]


def reports(path):
    raw = path.read_bytes()
    if raw and (len(raw) > 16384 or b"".join(m[0] for m in WIRE.finditer(raw)) != raw):
        raise AssertionError("unexpected diagnostic data")
    return [int(m[1]) for m in WIRE.finditer(raw)]


def streaming(path, before=0):
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        samples = reports(path)[before:]
        if len(samples) >= 3:
            if any(b - a < 1000 for a, b in zip(samples, samples[1:])):
                raise AssertionError("diagnostics should be rate limited")
            print(f"verified {len(samples)} USB transfers, first t={samples[0]}", flush=True)
            return
        time.sleep(0.25)
    raise TimeoutError("FTDI serial data missing")


def silent(phone, path):
    phone.settle(2)
    before = reports(path)
    phone.settle(3)
    assert before and reports(path) == before, "diagnostic traffic after disable"
    return len(before)


def exercise(qmp, out, root, _):
    phone = Phone(qmp, out, root)
    path = root / "usb-debug.log"
    assert "driver xhci-debug bound" in phone.log.read_text(errors="replace")
    developer_page(phone, enable=True)
    assert not reports(path), "diagnostics activated by setting developer mode"
    phone.tap(418, 396)
    streaming(path)
    phone.frame("usb-connected")
    phone.tap(418, 396)
    n = silent(phone, path)
    phone.frame("usb-off")
    phone.tap(417, 396)
    streaming(path, n)
    phone.tap(417, 194)
    n = silent(phone, path)
    phone.frame("developer-disabled")
    phone.tap(417, 194)
    phone.settle(2)
    assert len(reports(path)) == n, "developer toggle restarted previous USB session"
    phone.tap(418, 396)
    streaming(path, n)
    phone.frame("usb-restarted")
    (out / "metrics.log").write_bytes(path.read_bytes())


def reboot(qmp, out, root, _):
    phone = Phone(qmp, out, root)
    path = root / "usb-debug.log"
    developer_page(phone, prefix="reboot-")
    assert not reports(path), "USB session leaked into a cold boot"
    phone.tap(416, 396)
    streaming(path)
    qmp.call("device_del", id="console")
    phone.settle(2)
    phone.frame("usb-unplugged")
    silent(phone, path)
    serial = phone.log.read_text(errors="replace")
    if "USB diagnostics Unplugged" not in serial or "PANIC:" in serial or "Exception Type" in serial:
        raise RuntimeError("unplug was not handled")
    print("PHONE_USB_DEBUG_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.set_defaults(efi=Path("target/orbita-vm-phone/x86_64-orbita-uefi/release/orbita-kernel.efi"))
    run(parser.parse_args(), exercise, devices=DEVICES, portrait=True, reboot=reboot)
