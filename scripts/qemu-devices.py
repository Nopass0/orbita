#!/usr/bin/env python3
"""Exercise a named VirtIO serial port, power, service and calls on a private guest."""
from pathlib import Path
import runpy
import socket
import tempfile
import threading
import time

from gui_fixture import arguments, run
import orbita_devices

mobile = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
Phone = mobile["Phone"]
fraction = mobile["fraction"]
contrast = mobile["contrast"]
status = (301, 9, 471, 43)


def marker(phone, value, start=0):
    end = time.monotonic() + 22
    while time.monotonic() < end:
        log = phone.log.read_text(errors="replace")
        if value in log[start:]:
            return
        if "PANIC:" in log or "Exception Type" in log:
            raise RuntimeError(log[-900:])
        time.sleep(0.12)
    raise TimeoutError(f"missing {value}: {log[-700:]}")


def attach(listener, station):
    conn, _ = listener.accept()
    with conn, conn.makefile("rb") as reader, conn.makefile("wb") as writer:
        try:
            station.serve(reader, writer)
        except OSError:
            pass


def exercise(qmp, out, root, _verifier):
    phone = Phone(qmp, out, root)
    marker(phone, "device port Some(SimulatedModem)")
    marker(phone, "radio sim=Ready mode=4G")
    marker(phone, "battery Some(Battery { percent: 87")
    initial = phone.frame("status", lambda f: contrast(f, status) >= 200)
    with station.lock:
        assert {"AT+CBC", "AT+CPIN?", "AT+COPS?", "AT+CSQ"} <= station.requested
        station.battery = (12, True)
        station.sim = "3g"
        station.send([station.power(), *station.radio().values()])
    marker(phone, "radio sim=Ready mode=3G")
    marker(phone, "percent: 12, direction: Charging")
    charging = phone.frame("charging", lambda f: fraction(f, initial, status) > 0.065)
    with station.lock:
        station.sim = "none"
        station.battery = None
        station.send([station.power(), station.radio()["AT+CPIN?"]])
    marker(phone, "battery None")
    marker(phone, "radio sim=Absent")
    empty = phone.frame("empty-slot", lambda f: fraction(f, charging, status) > 0.09)
    with station.lock:
        station.sim = "4g"
        station.battery = (87, False)
        station.send([station.power(), *station.radio().values()])
    phone.frame("reinserted", lambda f: fraction(f, empty, status) > 0.06
                and fraction(f, initial, status) < 0.012)
    phone.swipe(423, 14, 420, 540)
    phone.settle()
    controls = phone.frame("devices", lambda f: fraction(f, initial, mobile["GRID"]) > 0.3)
    start = len(phone.log.read_text(errors="replace"))
    phone.tap(109, 765)
    marker(phone, "airplane=true", start)
    plane = phone.frame("flight", lambda f: fraction(f, controls, status) > 0.028)
    with station.lock:
        assert station.airplane and "AT+CFUN=4" in station.requested
    start = len(phone.log.read_text(errors="replace"))
    phone.tap(110, 766)
    marker(phone, "mode=4G", start)
    phone.frame("online", lambda f: fraction(f, plane, status) > 0.028)
    with station.lock:
        assert not station.airplane and "AT+CFUN=1" in station.requested
    phone.swipe(239, 1027, 238, 462)
    phone.settle()
    if args.calls:
        calls(phone)
    log = phone.log.read_text(errors="replace")
    if "PANIC:" in log or "Exception Type" in log or log.count("UEFI entry reached") != 1:
        raise RuntimeError("guest rebooted or failed")


def calls(phone):
    start = len(phone.log.read_text(errors="replace"))
    with station.lock:
        station.send(station.dial_in("5550100"))
    marker(phone, "call=Some(Incoming)", start)
    phone.settle()
    phone.frame("incoming")


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--calls", action="store_true", help="also exercise the phone call UI")
    parser.set_defaults(efi=Path("target/orbita-vm-phone/x86_64-orbita-uefi/release/orbita-kernel.efi"))
    args = parser.parse_args()
    station = orbita_devices.Modem()
    with tempfile.TemporaryDirectory(prefix="orbita-radio-") as folder, socket.socket(socket.AF_UNIX) as server:
        path = str(Path(folder) / "port.sock")
        server.bind(path)
        server.listen(1)
        server.settimeout(30)
        service = threading.Thread(target=attach, args=(server, station), daemon=True)
        service.start()
        run(args, exercise, portrait=True,
            devices=orbita_devices.arguments(f"socket,id=at,path={path.replace(',', ',,')}"))
        service.join(timeout=5)
        if service.is_alive():
            raise RuntimeError("unclosed virtual serial port")
