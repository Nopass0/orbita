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
# Stock 480×1040 control grid. The airplane tile is the upper left
# quadrant of the radio group. The compact rails occupy the next row.
AIRPLANE = (82, 194)
BRIGHTNESS_RAIL = (314, 544)
FLIGHT_TILE = (46, 158, 118, 230)
CELLULAR_TILE = (137, 158, 209, 230)


def marker(phone, value, start=0):
    end = time.monotonic() + getattr(phone, "serial_timeout", 22)
    while time.monotonic() < end:
        log = phone.log.read_text(errors="replace")
        if value in log[start:]:
            return
        if any(x in log for x in ("PANIC:", "Exception Type", "ARM64 panic", "ARM64 fault")):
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
    verify_devices(phone, station, args.calls)
    log = phone.log.read_text(errors="replace")
    if "PANIC:" in log or "Exception Type" in log or log.count("UEFI entry reached") != 1:
        raise RuntimeError("guest rebooted or failed")


def verify_devices(phone, station, with_calls):
    """Exercise both phone architectures using exactly the same touch targets."""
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
    # The upper grid changes before the trailing edge of the panel arrives.
    # On a busy TCG host the same intermediate frame can last multiple samples.
    def expanded(f):
        # Check the lower end of the new short rail and the white airplane
        # glyph. A dim overlay on top of the grid is not sufficient.
        x, y = BRIGHTNESS_RAIL
        rail = 3 * (y * 480 + x)
        return (min(f[rail:rail+3]) > 195
                and contrast(f, (61, 172, 104, 215)) > 100
                and fraction(f, initial, mobile["GRID"]) > 0.3)
    controls = phone.frame("devices", expanded)
    phone.settle()
    start = len(phone.log.read_text(errors="replace"))
    phone.tap(*AIRPLANE)
    marker(phone, "airplane=true", start)
    # The status glyph updates before the tile crossfade finishes. Observe
    # both tiles, otherwise a broken or stale grid could pass the test.
    plane = phone.frame("flight", lambda f: fraction(f, controls, status) > 0.028
                        and colors(f, FLIGHT_TILE, 0, 1) > 2800
                        and colors(f, CELLULAR_TILE, 1, 0) < 120)
    with station.lock:
        assert station.airplane and "AT+CFUN=4" in station.requested
    start = len(phone.log.read_text(errors="replace"))
    phone.tap(*AIRPLANE)
    marker(phone, "mode=4G", start)
    phone.frame("online", lambda f: fraction(f, plane, status) > 0.028
                and colors(f, CELLULAR_TILE, 1, 0) > 2800
                and colors(f, FLIGHT_TILE, 0, 1) < 120)
    with station.lock:
        assert not station.airplane and "AT+CFUN=1" in station.requested
    phone.swipe(239, 1027, 238, 462)
    phone.settle()
    if with_calls:
        # A completed scanout separates the control toggles from the call test.
        phone.frame("call-home", lambda f: fraction(f, initial, mobile["GRID"]) < 0.035)
        if getattr(phone, "call_during_panel", False):
            # Interrupt a pull before the finger comes up. The modem event
            # must clear both the capture and the half-open panel.
            phone.move(416, 13)
            phone.button(True)
            phone.move(394, 526)
            phone.settle()
            # Confirm both sides of the live edge. With the finger down the
            # rail is bright at y=427 but still clipped below the touch.
            def half_open(f):
                high, low = 3 * (427 * 480 + 320), 3 * (645 * 480 + 320)
                return (min(f[high:high+3]) > 195 and min(f[low:low+3]) < 130
                        and fraction(f, initial, (45, 70, 405, 340)) > 0.28)
            phone.frame("ring-pull", half_open)
        calls(phone, station)


def calls(phone, station):
    start = len(phone.log.read_text(errors="replace"))
    with station.lock:
        station.send(station.dial_in("5550100"))
    marker(phone, "call=Some(Incoming)", start)
    if getattr(phone, "call_during_panel", False):
        # Keep the original pointer held, then release over the answer target.
        phone.frame("interrupted", lambda f: colors(f, (97, 795, 389, 914), 0, 1) > 3200
                    and max(f[3*(480*97+252):3*(480*97+252)+3]) < 48)
        phone.move(336, 851)
        phone.button(False)
    phone.settle()
    incoming = phone.frame("incoming", lambda f: colors(f, (97, 795, 389, 914), 0, 1) > 3200
                           and colors(f, (97, 795, 389, 914), 1, 0) > 3200)
    with station.lock:
        if "ATA" in station.requested or "AT+CHUP" in station.requested:
            raise AssertionError("a previous gesture answered or declined this call")
    phone.tap(336, 851)
    marker(phone, "call=Some(Active)", start)
    phone.settle()
    hangup = (193, 808, 287, 900)
    answer = phone.frame("answer", lambda f: colors(f, hangup, 0, 1) > 3200
                         and fraction(f, incoming, (90, 800, 393, 909)) > 0.28)
    with station.lock:
        assert station.phase == 0 and station.incoming and "ATA" in station.requested
    phone.swipe(246, 1028, 244, 605)
    phone.settle()
    phone.frame("on-call-home", lambda f: fraction(f, answer, mobile["GRID"]) > 0.65
                and colors(f, mobile["CLOCK"], 1, 0) > 570)
    phone.tap(40, 25)
    phone.settle()
    phone.frame("resumed", lambda f: colors(f, hangup, 0, 1) > 3200
                and fraction(f, answer, mobile["GRID"]) < 0.02)
    phone.tap(100, 850)
    phone.settle()
    phone.frame("keypad", lambda f: fraction(f, answer, (66, 338, 410, 757)) > 0.25)
    phone.tap(239, 494)
    until = time.monotonic() + 12
    while time.monotonic() < until:
        with station.lock:
            if "AT+VTS" in station.requested:
                break
        time.sleep(0.10)
    else:
        raise AssertionError("in-call keyboard failed")
    phone.settle()
    start = len(phone.log.read_text(errors="replace"))
    phone.tap(240, 851)
    marker(phone, "call=None", start)
    phone.settle()
    idle = phone.frame("dialer", lambda f: colors(f, hangup, 0, 1) < 80
                       and fraction(f, answer, (66, 338, 410, 757)) > 0.25)
    with station.lock:
        assert station.phase is None and "AT+CHUP" in station.requested
    phone.tap(164, 943)
    phone.settle()
    history = phone.frame("history", lambda f: fraction(f, idle, (66, 338, 410, 757)) > 0.25
                          and contrast(f, (44, 132, 413, 206)) > 215)
    phone.tap(175, 164)
    phone.settle()
    phone.frame("review", lambda f: fraction(f, idle, (55, 167, 416, 261), 30) > 0.044)
    with station.lock:
        assert station.phase is None and "ATD" not in station.requested
    start = len(phone.log.read_text(errors="replace"))
    phone.tap(241, 843)
    for step in ("Dialing", "Alerting", "Active"):
        marker(phone, f"call=Some({step})", start)
    phone.settle()
    phone.frame("outgoing", lambda f: colors(f, hangup, 0, 1) > 3200)
    with station.lock:
        assert station.phase == 0 and not station.incoming and station.peer == "5550100"
    start = len(phone.log.read_text(errors="replace"))
    phone.tap(239, 850)
    marker(phone, "call=None", start)
    phone.settle()
    with station.lock:
        station.send(station.dial_in("5550123"))
    marker(phone, "call=Some(Incoming)", start)
    phone.settle()
    start = len(phone.log.read_text(errors="replace"))
    with station.lock:
        station.phase = station.peer = None
        station.send(["NO CARRIER"])
    marker(phone, "call=None", start)
    phone.settle()
    phone.tap(160, 943)
    phone.settle()
    phone.frame("missed", lambda f: fraction(f, history, (36, 132, 390, 379), 25) > 0.03
                and colors(f, (29, 145, 300, 203), 0, 1) > 180)
    if "5550100" in phone.log.read_text(errors="replace") or "5550123" in phone.log.read_text(errors="replace"):
        raise AssertionError("private numbers in serial output")


def colors(frame, bounds, first, second):
    x0, y0, x1, y1 = bounds
    return sum(frame[i + first] - frame[i + second] > 70
               for y in range(y0, y1) for i in range(3 * (480 * y + x0), 3 * (480 * y + x1), 3))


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
