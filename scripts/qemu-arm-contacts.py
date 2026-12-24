#!/usr/bin/env python3
"""Test phone contact edits, exact caller blocking and durable unblock.

Everything runs against a fresh, offline QEMU guest. The virtual AT modem
uses reserved fictitious North American numbers, never a SIM or the PSTN.
"""
from contextlib import contextmanager
from pathlib import Path
import runpy
import socket
import tempfile
import threading
import time

from arm_fixture import Guest, arm, arguments, parse, require
from orbita_arm import peripheral_args
from orbita_disk import create

radio = runpy.run_path(str(Path(__file__).with_name("qemu-devices.py")))
BOOK = "/home/user/.orbita-contacts"
NUMBER = "+12025550123"
OTHER = "+12125550123"   # Same local part, different area code.
NAME = "mira"
CALL = (97, 795, 389, 914)


def expected(star, blocked):
    return f"orbita-contacts-v1\n{NUMBER}\t{int(star)}\t{int(blocked)}\t{NAME}\n".encode()


@contextmanager
def handset(args, root, phase):
    station = radio["orbita_devices"].Modem()
    socket_path = str(root / f"{phase}.sock")
    devices = peripheral_args(root, f"socket,id=at,path={socket_path.replace(',', ',,')}")
    with socket.socket(socket.AF_UNIX) as listener:
        listener.bind(socket_path)
        listener.listen(1)
        listener.settimeout(45)
        worker = threading.Thread(target=radio["attach"], args=(listener, station), daemon=True)
        worker.start()
        with arm["boot"](args, root, phase, devices=devices) as phone:
            phone.wait_for("ARM64 modem response")
            phone.wait_for("sim=Ready")
            yield Guest(args, root, phone), station
            data = phone.log.read_text(errors="replace")
            require(data.count("Orbita Phone ARM64 EL1") == 1 and
                    not any(s in data for s in ("ARM64 fault", "panic", NUMBER, OTHER, NAME)),
                    "reboot, fault or contact data appeared in serial diagnostics")
        worker.join(timeout=5)
        require(not worker.is_alive(), "modem worker did not terminate")


def ring(phone, station, number):
    start = len(phone.log.read_text(errors="replace"))
    with station.lock:
        require(station.phase is None, "expected idle modem")
        station.requested.discard("AT+CHUP")
        messages = station.dial_in(number)
        require(messages, "virtual modem could not originate a call")
        station.send(messages)
    radio["marker"](phone, "call=Some(Incoming)", start)


def wait_declined(phone, station):
    until = time.monotonic() + 40
    while time.monotonic() < until:
        with station.lock:
            require("ATA" not in station.requested and "ATD" not in station.requested,
                    "a contact operation must never answer or dial")
            if station.phase is None and "AT+CHUP" in station.requested:
                return
        time.sleep(0.15)
    phone.frame("decline-timeout")
    raise TimeoutError("missing modem-confirmed AT+CHUP")


def manual(phone, station, number, label):
    ring(phone, station, number)
    colors = radio["colors"]
    phone.frame(label, lambda f: colors(f, CALL, 0, 1) > 3200 and colors(f, CALL, 1, 0) > 3200)
    with station.lock:
        require(station.phase == 4 and "AT+CHUP" not in station.requested,
                "an allowed number was declined")
    phone.tap(143, 851)
    wait_declined(phone, station)
    phone.settle()


def tap(phone, x, y, label):
    phone.tap(x, y)
    phone.settle()
    phone.frame(label)


def create_contact(s, station):
    p = s.phone
    manual(p, station, NUMBER, "allowed")
    tap(p, 161, 943, "recents")
    tap(p, 441, 176, "unknown")
    tap(p, 238, 733, "new")
    tap(p, 157, 356, "keyboard")
    for c in NAME:
        s.key(c)
    s.key("ret")
    s.key("ret")
    p.settle()
    p.frame("saved")
    s.expect(BOOK, lambda data: data == expected(False, False))
    tap(p, 389, 665, "favorite")
    s.expect(BOOK, lambda data: data == expected(True, False))
    tap(p, 240, 826, "block-prompt")
    require(s.read(BOOK) == expected(True, False), "no confirmation for blocking")
    tap(p, 345, 885, "blocked")
    s.expect(BOOK, lambda data: data == expected(True, True))
    tap(p, 41, 98, "contacts")
    tap(p, 400, 219, "blocked-list")


def verify_reboot(s, station):
    p = s.phone
    p.wait_for("ARM64 OrbitaFS restored=")
    require(s.read(BOOK) == expected(True, True), "profile missing on reboot")
    p.settle()
    home = p.frame("home")
    ring(p, station, NUMBER)
    wait_declined(p, station)
    p.settle()
    p.frame("screened", lambda f: arm["fraction"](f, home, arm["GRID"], 32) < 0.035)
    manual(p, station, OTHER, "allowed-same-suffix")
    tap(p, 240, 943, "contacts-restored")
    tap(p, 402, 219, "rules")
    tap(p, 115, 287, "contact")
    tap(p, 240, 826, "unblock-prompt")
    require(s.read(BOOK) == expected(True, True), "no confirmation for unblocking")
    tap(p, 345, 885, "unblocked")
    s.expect(BOOK, lambda data: data == expected(True, False))
    manual(p, station, NUMBER, "known-caller")


def main():
    args = parse(arguments(__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-contacts-") as directory:
        root = Path(directory)
        create(root / "phone.img", 32)
        with handset(args, root, "add") as (s, station):
            create_contact(s, station)
        with handset(args, root, "restart") as (s, station):
            verify_reboot(s, station)
    print("ARM64_CONTACTS_PASS favorite=1 persisted=1 auto-decline=1 suffix-allowed=1 unblock=1", flush=True)


if __name__ == "__main__":
    main()
