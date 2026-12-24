#!/usr/bin/env python3
"""Exercise three concurrent simulated peripherals on the ARM64 handset.

Needs Pillow, FFmpeg and gui_workflow_disk. All input arrives through private
local sockets. Neither a real camera, modem nor the host network is opened.
"""
from contextlib import ExitStack
from pathlib import Path
import runpy
import socket
from tempfile import TemporaryDirectory
from threading import Thread

from arm_fixture import Guest, arguments, arm, parse, require
from orbita_arm import peripheral_args
from orbita_camera import PORT
from orbita_disk import create
from orbita_port import Channel


def exercise(args, root):
    views = runpy.run_path(str(Path(__file__).with_name("qemu-sensors.py")))
    photos = runpy.run_path(str(Path(__file__).with_name("qemu-camera.py")))
    sensors = views["sensors"]
    source = photos["Source"]()
    camera = Channel("camera", "cam", 3, PORT)
    create(root / "phone.img", 64)
    with ExitStack() as stack:
        modem = stack.enter_context(socket.socket(socket.AF_UNIX))
        modem.bind(str(root / "modem.sock"))
        modem.listen(1)
        modem.settimeout(60)
        stack.callback(sensors.close)
        stack.callback(camera.close)
        devices = peripheral_args(root, "socket,id=at,path=modem.sock", sensors, camera)
        camera.listener.settimeout(60)
        peers = [Thread(target=views["radio"]["attach"], args=(modem, views["station"]), daemon=True),
                 Thread(target=source.serve, args=(camera.listener,), daemon=True)]
        for peer in peers:
            peer.start()
        with arm["boot"](args, root, "peripherals", devices=devices) as phone:
            sensors.start(phone.proc)
            guest = Guest(args, root, phone)
            p = guest.phone
            for marker in ("ARM64 sensor samples available=true", "ARM64 camera connected=true",
                           "ARM64 radio sim=Ready mode=4G"):
                p.wait_for(marker)
            p.settle()
            if not args.camera_only:
                views["verify_display"](p, root, guest.verifier, guest.disk.name)
                print("ARM64_SENSORS_PASS", flush=True)

            def persisted(file, expected=None):
                return guest.expect("/home/user/" + file, lambda data: bool(data) and
                                    (expected is None or data == expected))

            photos["verify_portrait"](p, source, persisted, p.out, arm["mobile"])
            trace = p.log.read_text(errors="replace")
            for forbidden in ("panic", "ARM64 fault", "incomplete", "11000027", "179640001"):
                require(forbidden not in trace, f"unexpected {forbidden!r} in guest log")
            require(trace.count("Orbita Phone ARM64 EL1") == 1, "guest rebooted")
            require(sensors.count > 10 and not source.error, "peripheral service failed")
        for peer in peers:
            peer.join(timeout=5)
            require(not peer.is_alive(), "peripheral did not disconnect")
    print("ARM64_CAMERA_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--camera-only", action="store_true", help="skip interactive sensor checks")
    options = parse(parser)
    with TemporaryDirectory(prefix="orbita-arm-devices-") as folder:
        exercise(options, Path(folder))
