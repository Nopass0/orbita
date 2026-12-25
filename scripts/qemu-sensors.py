#!/usr/bin/env python3
"""Exercise the virtual phone's sensor channel and policies in a real x86 guest."""
from pathlib import Path
import runpy
import socket
import struct
import subprocess
import tempfile
import threading
import time
import zlib

from gui_fixture import arguments, run
import orbita_devices
import orbita_sensors

radio = runpy.run_path(str(Path(__file__).with_name("qemu-devices.py")))
Phone, fraction, marker = radio["Phone"], radio["fraction"], radio["marker"]
station = orbita_devices.Modem()
sensors = orbita_sensors.Sensors()


def feed(text):
    if not sensors.update(text):
        raise AssertionError(f"invalid test input {text!r}")


def record(root, verifier, flags, disk):
    prefix = b"OSPR\x01" + bytes([flags, 0, 0])
    expected = prefix + struct.pack("<I", zlib.crc32(prefix))
    end = time.monotonic() + 18
    while time.monotonic() < end:
        result = subprocess.run([verifier, "read", root / disk, "/home/user/.orbita-sensors"],
                                capture_output=True, timeout=5)
        if result.returncode == 0 and result.stdout == expected:
            print(f"sensor preferences verified mask={flags}", flush=True)
            return
        time.sleep(0.20)
    raise AssertionError(f"sensor options did not reach disk: {result.stdout[:12]!r}")


def mean(frame):
    # A number of unoccupied cards and labels keeps this independent of
    # subpixel text rendering. We only need the direction and size of the change.
    sample = frame[::173]
    return sum(sample) / len(sample)


def tilt(phone, pose, angle):
    start = len(phone.log.read_text(errors="replace"))
    feed(f"pose {pose}")
    marker(phone, f" rot={angle} ", start)
    geometry = "1040x480" if angle in (90, 270) else "480x1040"
    marker(phone, f"phone scanout={geometry} presented", start)
    phone.settle()
    print(f"rotation={angle} canvas={geometry}", flush=True)


def side_controls(p, readings):
    # A right turn rotates logical (x,y) into tablet (479-y,x). Drag from
    # the top right, then operate the upper-left radio tile in landscape.
    # Test both the guest's physical scanout and the virtual modem.
    flight = (299, 68, 367, 136)
    cell = (299, 188, 367, 256)
    colors = radio["colors"]
    p.swipe(466, 930, 131, 917)
    p.settle(2)
    rect = (44, 26, 340, 963)
    # A single slow intermediate frame can look stable to settle(). Wait
    # for the bottom edge and the lower half of the brightness fader too.
    controls = p.frame("side-controls", lambda f: (
        fraction(f, readings, (3, 200, 20, 930), 30) > 0.96 and
        sum(f[3 * (y * 480 + x) + 1] > 176
            for y in range(622, 670) for x in range(80, 115)) > 1000 and
        colors(f, cell, 1, 0) > 1550 and
        radio["contrast"](f, flight) > 90 and
        fraction(f, readings, rect, 30) > 0.45))
    for enabled in (True, False):
        start = len(p.log.read_text(errors="replace"))
        p.tap(479 - 147, 102)
        marker(p, "airplane=true" if enabled else "mode=4G", start)
        p.settle()
        with station.lock:
            assert station.airplane == enabled, "incorrect switch after rotating"
            assert ("AT+CFUN=4" if enabled else "AT+CFUN=1") in station.requested
        if enabled:
            p.frame("side-flight", lambda f: colors(f, flight, 0, 1) > 1550
                    and colors(f, cell, 1, 0) < 100)
        else:
            p.frame("side-online", lambda f: colors(f, cell, 1, 0) > 1550
                    and colors(f, flight, 0, 1) < 100
                    and fraction(f, controls, flight, 24) < 0.05)
    p.tap(402, 986)
    p.settle(2)
    p.frame("side-dismissed", lambda f: fraction(f, readings, (348, 90, 430, 450), 24) < 0.06)
    print("rotated shade, modem, and dismissal verified", flush=True)


def near_call(p):
    # Proximity must not hide a ringing call.
    feed("proximity 12")
    start = len(p.log.read_text(errors="replace"))
    assert station.control("ring 5550100")
    marker(p, "call=Some(Incoming)", start)
    p.settle()
    incoming = p.frame("incoming", lambda f: radio["colors"](f, (260, 780, 405, 920), 1, 0) > 2400)
    p.tap(336, 851)
    marker(p, "call=Some(Active)", start)
    p.frame("covered", lambda f: not any(f))
    p.tap(238, 851)
    p.settle()
    with station.lock:
        assert station.phase == 0, "covered screen transferred hangup"
    feed("proximity 54")
    p.settle()
    p.frame("held", lambda f: not any(f))
    # Keep a finger on End while waking. Neither the press nor release should fire.
    p.move(238, 851)
    p.button(True)
    feed("proximity 150")
    p.settle()
    p.frame("awake", lambda f: fraction(f, incoming, (80, 790, 400, 910), 30) > 0.16)
    p.button(False)
    p.settle()
    with station.lock:
        assert station.phase == 0, "stale press escaped at wake"
    start = len(p.log.read_text(errors="replace"))
    p.tap(238, 851)
    marker(p, "call=None", start)
    print("proximity hysteresis and blocked release verified", flush=True)


def exercise(qmp, out, root, verifier):
    p = Phone(qmp, out, root)
    marker(p, "sensor samples available=true")
    marker(p, "radio sim=Ready mode=4G")
    verify_display(p, root, verifier, "disk.img")
    near_call(p)
    trace = p.log.read_text(errors="replace")
    for forbidden in ("PANIC:", "Exception Type", "5550100", "11000027", "179640001"):
        assert forbidden not in trace
    assert trace.count("UEFI entry reached") == 1 and sensors.count > 10
    print("SENSOR_HUB_PASS", flush=True)


def verify_display(p, root, verifier, disk):
    """Check reflection, luminance, rotated input and retained policy."""
    feed("location -11.000027 179.640001 43")
    feed("steps 6458")
    feed("light 14000")
    home = p.frame("home")
    region = radio["mobile"]["DOCK"]
    feed("tilt 42 24")
    p.settle(2)
    p.frame("reflected", lambda f: fraction(f, home, region, 15) > 0.004)
    feed("pose portrait")
    p.settle(2)
    p.frame("restored", lambda f: fraction(f, home, region, 4) < 0.001)
    print("lens reflection reacts to tilt and returns to rest", flush=True)
    p.tap(292, 473)
    # A healthy live graph need never stop changing, even in portrait.
    # Wait for the actual series and disappearance of the app grid.
    chart = p.frame("activity", lambda f: radio["colors"](f, (32, 171, 440, 282), 1, 0) > 400
                    and radio["colors"](f, (42, 70, 176, 335), 2, 0) < 1500)
    p.tap(248, 79)
    p.settle(2)
    day = p.frame("readings", lambda f: radio["colors"](f, (400, 364, 453, 451), 2, 0) > 600
                  and fraction(f, chart, (35, 125, 444, 738), 22) > 0.038)
    feed("button up")
    p.frame("volume", lambda f: fraction(f, day, (9, 313, 45, 516), 80) > 0.14)
    p.tap(423, 333)
    p.settle(2)
    record(root, verifier, 7, disk)
    feed("light 0")
    dark = p.frame("night", lambda f: mean(f) < mean(day) * 0.60)
    feed("light 14000")
    p.frame("day", lambda f: mean(f) > mean(dark) * 1.65)
    tilt(p, "right", 90)
    wide = p.frame("right")
    side_controls(p, wide)
    # The touch at (79, 79) in logical coordinates lands on Activity
    # after mapping it to the rotated physical tablet.
    # The live CPU chart updates continuously. Wait for its data pixels
    # instead of requiring two identical captures of a moving graph.
    p.tap(400, 79)
    # A changed frame alone is insufficient. A spurious Control Center
    # opened by an unrotated tablet also changes most pixels in the panel.
    p.frame("side-activity", lambda f: radio["colors"](f, (180, 65, 294, 780), 1, 0) > 350
            and fraction(f, wide, (30, 20, 360, 900), 22) > 0.015)
    p.tap(400, 247)
    p.settle(2)
    tilt(p, "left", 270)
    p.frame("left")
    p.tap(79, 960)
    p.frame("left-activity", lambda f: radio["colors"](f, (185, 260, 300, 975), 1, 0) > 350)
    p.tap(79, 792)
    p.settle(2)
    tilt(p, "portrait", 0)
    p.frame("upright")
    p.tap(423, 383)
    p.settle(2)
    record(root, verifier, 5, disk)
    previous = p.log.read_text(errors="replace").count(" rot=")
    feed("pose left")
    p.settle(2)
    assert p.log.read_text(errors="replace").count(" rot=") == previous, "rotation lock ignored"
    feed("pose portrait")
    feed("location off")
    p.swipe(235, 1028, 234, 496)
    p.settle(2)
    p.frame("after-rotation", lambda f: fraction(f, home, region, 35) < 0.05)


def sensor_server(listener):
    client, _ = listener.accept()
    with client, client.makefile("rwb", buffering=0) as port:
        try:
            sensors.serve(port)
        except (BrokenPipeError, ConnectionResetError):
            pass


def main():
    parser = arguments(__doc__)
    parser.set_defaults(efi=Path("target/orbita-vm-phone/x86_64-orbita-uefi/release/orbita-kernel.efi"))
    args = parser.parse_args()
    if not args.verifier.is_file():
        parser.error("Build gui_workflow_disk for the preference check")
    with tempfile.TemporaryDirectory(prefix="orbita-sensors-") as folder, \
            socket.socket(socket.AF_UNIX) as modem, socket.socket(socket.AF_UNIX) as hub:
        paths = [str(Path(folder) / name) for name in ("modem", "sensors")]
        for listener, path in zip((modem, hub), paths):
            listener.bind(path)
            listener.listen(1)
            listener.settimeout(30)
        workers = [threading.Thread(target=radio["attach"], args=(modem, station), daemon=True),
                   threading.Thread(target=sensor_server, args=(hub,), daemon=True)]
        for worker in workers:
            worker.start()
        ports = orbita_devices.arguments(f"socket,id=at,path={paths[0].replace(',', ',,')}")
        ports += ["-chardev", f"socket,id=sensor,path={paths[1].replace(',', ',,')}",
                  "-device", "virtserialport,bus=handset.0,nr=2,name=org.orbita.sensors.v1,chardev=sensor"]
        run(args, exercise, portrait=True, devices=ports)
        for worker in workers:
            worker.join(timeout=5)
            if worker.is_alive():
                raise RuntimeError("serial port still in use")


if __name__ == "__main__":
    main()
