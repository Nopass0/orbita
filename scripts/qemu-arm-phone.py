#!/usr/bin/env python3
"""Boot the freestanding AArch64 Image and exercise real input/scanout on QEMU virt."""
import argparse
import contextlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import runpy
import shutil
import socket
import subprocess
import tempfile
import time
import threading

from gui_fixture import gui, actions
from orbita_disk import create
from orbita_arm import peripheral_args

mobile = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
fraction, contrast = mobile["fraction"], mobile["contrast"]
GRID, DOCK = mobile["GRID"], mobile["DOCK"]


def arguments():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--qemu", default=os.environ.get("QEMU_ARM_BIN", "qemu-system-aarch64"))
    cli.add_argument("--image", default="target/orbita-phone-arm64.Image", type=Path)
    cli.add_argument("--out", type=Path, default=Path("target/qemu-arm-phone"))
    cli.add_argument("--cpus", type=int, choices=range(1, 5), default=1)
    cli.add_argument("--ram", type=int, choices=(384, 512, 768, 1024), default=768)
    cli.add_argument("--network", action="store_true",
                     help="Use user-mode networking for an HTTP fixture on the local host")
    cli.add_argument("--calls", action="store_true", help="Also test simulated power, SIM and calls")
    cli.add_argument("--ring-during-pull", action="store_true",
                     help="Receive a call during an active shade drag and verify input isolation")
    args = cli.parse_args()
    args.calls |= args.ring_during_pull
    return args


class Handset(mobile["Phone"]):
    # A TCG virtual second can take several wall seconds under load.
    # The guest deadlines stay unchanged.
    serial_timeout = 85

    def __init__(self, qmp, out, root, proc):
        self.qmp, self.out, self.log, self.proc = qmp, out, root / "serial.log", proc
        self.wait_for("ARM64 first frame 480x1040")
        for marker in ("Orbita Phone ARM64 EL1", "virtio-gpu 480x1040", "WFI=true", "abs=true", "abs=false"):
            self.wait_for(marker)

    def wait_for(self, marker, count=1):
        until = time.monotonic() + self.serial_timeout
        while time.monotonic() < until:
            text = self.log.read_text(errors="replace") if self.log.exists() else ""
            if "ARM64 fault" in text or "panic" in text or self.proc.poll() is not None:
                raise RuntimeError(f"the guest stopped before {marker}\n{text[-2048:]}")
            if text.count(marker) >= count:
                return
            time.sleep(0.08)
        self.qmp.call("screendump", filename=str(self.out / "timeout.ppm"))
        raise TimeoutError(f"waiting for {marker}\n{text[-2048:]}")

    def settle(self, count=1):
        # A stable scanout is required. The timer alone can advance in TCG
        # while the CPU is still working on the previous frame.
        target = self.out / "sample.ppm"
        last, stable = None, 0
        deadline = time.monotonic() + 40
        while time.monotonic() < deadline:
            time.sleep(0.32)
            self.qmp.call("screendump", filename=str(target))
            w, h, rgb = gui["read_ppm"](target)
            if (w, h) != (480, 1040):
                raise RuntimeError(f"wrong ARM scanout {w}x{h}")
            settled = last == rgb
            if not settled and last is not None and "call=Some(" in self.log.read_text(errors="replace"):
                # The incoming-call rings never stop. Require the rest of
                # the layout to settle, and check the call targets separately.
                changes = sum(abs(a - b) > 18 for a, b in zip(last[1::21], rgb[1::21]))
                settled = changes * 100 < (w * h // 7) * 2
            stable = stable + 1 if settled else 0
            if stable >= count + 1:
                return
            last = rgb
        raise TimeoutError("no stable scanout")


class Portal(BaseHTTPRequestHandler):
    """A private web test. JS issues an independent request after loading."""

    def do_GET(self):
        page = """<!doctype html><html lang="en">
        <meta name="viewport" content="width=device-width,initial-scale=1">
        <title>Orbita Radio</title>
        <style>body{background:#f3f9ff;margin:0;color:#18305d}
        header{background:#087688;color:white;padding:26px;height:204px}
        h1{font-size:31px;margin:21px 0 6px}section{padding:26px}
        div{background:#6edac8;border-radius:18px;height:8px;width:114px}
        </style><body>
        <header><b>ORBITA  /  01</b><h1>Coast forecast</h1>
        <div></div><p>North Pacific</p></header>
        <section><h2>Fresh breeze</h2><p>Wind 16 km/h from west</p></section>
        <script>fetch("/arm-ready")</script></body></html>"""
        if self.path == "/arm-ready":
            self.server.ready.set()
        data = page.encode() if self.path == "/" else b"ok"
        self.send_response(200)
        self.send_header("Content-Type", "text/html" if self.path == "/" else "text/plain")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


@contextlib.contextmanager
def network(enabled):
    if not enabled:
        yield None
        return
    with ThreadingHTTPServer(("127.0.0.1", 0), Portal) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        server.ready = threading.Event()
        thread.start()
        try:
            yield server
        finally:
            server.shutdown()
            thread.join(timeout=3)


def probe_site(phone, server, root):
    key, command, _, _ = actions(phone.qmp, phone.out, root, None, "arm")
    phone.wait_for("ARM64 DHCP bound")
    key("ctrl", "l")
    time.sleep(0.9)
    command(f"http://10.0.2.2:{server.server_port}/")
    phone.wait_for("ARM64 HTTP status=200")
    if not server.ready.wait(35):
        phone.frame("page-timeout")
        raise RuntimeError("the page script did not fetch its resource")
    phone.settle()
    phone.frame("forecast", lambda data: data.count(bytes((8, 118, 136))) >= 20000)


@contextlib.contextmanager
def boot(args, root, name, server=None, devices=(), *, rng=True, readonly=False):
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    log = root / "serial.log"
    command = [
        args.qemu, "-machine", "virt,gic-version=2,highmem=off", "-accel", "tcg",
        "-cpu", "cortex-a72", "-smp", str(getattr(args, "cpus", 1)), "-m", str(args.ram), "-nodefaults",
        "-global", "virtio-mmio.force-legacy=false", "-no-reboot",
        "-kernel", str(args.image.resolve(strict=True)),
        "-display", "none", "-device", "virtio-gpu-device,xres=480,yres=1040",
        "-device", "virtio-tablet-device", "-device", "virtio-keyboard-device",
        "-drive", "if=none,file=phone.img,format=raw,id=phone" + (",readonly=on" if readonly else ""),
        "-device", "virtio-blk-device,drive=phone",
        *(["-device", "virtio-rng-device"] if rng else []),
        "-nic", "none", "-serial", "file:serial.log", "-monitor", "none", "-qmp", "stdio",
    ]
    if server is not None:
        index = command.index("-nic")
        command[index:index+2] = [
            # A static guestfwd TCP chardev supplies only one stream at startup.
            "-netdev", "user,id=phone_net",
            "-device", "virtio-net-device,netdev=phone_net",
        ]
    command.extend(devices)
    if os.path.dirname(args.qemu):
        command[0] = str(Path(args.qemu).resolve(strict=True))
    with subprocess.Popen(command, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        try:
            qmp = gui["Qmp"](proc.stdout, proc.stdin)
            guest = Handset(qmp, out, root, proc)
            if hasattr(args, "cpus"):
                guest.wait_for(f"ARM64 CPUs online={args.cpus}")
            yield guest
            qmp.call("quit")
            proc.wait(timeout=8)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            if log.exists():
                shutil.copyfile(log, out / f"{name}.log")


def calls(args, root):
    radio = runpy.run_path(str(Path(__file__).with_name("qemu-devices.py")))
    station = radio["orbita_devices"].Modem()
    path = str(root / "modem.sock")
    args_modem = peripheral_args(root, f"socket,id=at,path={path.replace(',', ',,')}")
    with socket.socket(socket.AF_UNIX) as listener:
        listener.bind(path)
        listener.listen(1)
        listener.settimeout(30)
        worker = threading.Thread(target=radio["attach"], args=(listener, station), daemon=True)
        worker.start()
        with boot(args, root, "modem", devices=args_modem) as phone:
            phone.wait_for("ARM64 modem response")
            phone.call_during_panel = args.ring_during_pull
            radio["verify_devices"](phone, station, True)
            log = phone.log.read_text(errors="replace")
            if log.count("Orbita Phone ARM64 EL1") != 1 or "ARM64 fault" in log or "panic" in log:
                raise RuntimeError("ARM64 call guest rebooted or failed")
        worker.join(timeout=5)
        if worker.is_alive():
            raise RuntimeError("unclosed ARM64 modem")
    print("ARM64_CALLS_PASS", flush=True)


def exercise(args, root):
    with network(args.network) as site, boot(args, root, "arm64", site) as phone:
        phone.wait_for("ARM64 virtio-rng online=true")
        if args.calls:
            # This is the same disk, freshly populated by the modem session.
            # A clean boot requires no additional writes.
            phone.wait_for("ARM64 OrbitaFS restored=")
            boot_log = phone.log.read_text(errors="replace")
            if "OrbitaFS restored=0 " in boot_log or "failed=0" not in boot_log:
                raise RuntimeError(f"modem session was not restored cleanly\n{boot_log}")
        else:
            phone.wait_for("ARM64 OrbitaFS batch=")
        phone.settle()
        home = phone.frame("home", lambda f: contrast(f, mobile["CLOCK"]) >= 64 and
                           contrast(f, GRID) > 1500 and mobile["indicator"](f) == 0)
        phone.move(240, 1026)
        phone.button(True)
        phone.move(240, 1002)
        phone.frame("indicator", lambda f: 240 <= mobile["indicator"](f) <= 720)
        phone.button(False)
        phone.frame("rested", lambda f: mobile["indicator"](f) == 0 and fraction(f, home, GRID) < 0.03)
        phone.tap(74, 337)
        phone.frame("browser", lambda f: fraction(f, home, GRID) > 0.50)
        phone.settle()
        phone.frame("browser-ready")
        if site is not None:
            probe_site(phone, site, root)
        phone.swipe(238, 1031, 240, 602)
        phone.frame("back", lambda f: fraction(f, home, GRID) < 0.025 and fraction(f, home, DOCK) < 0.03)
        phone.swipe(448, 12, 433, 654)
        phone.wait_for("ARM64 panel visible=true")
        phone.settle()
        controls = phone.frame("controls", lambda f: fraction(f, home, GRID, 25) > 0.60)
        phone.tap(103, 395)
        phone.settle()
        phone.frame("light", lambda f: fraction(f, controls, GRID) > 0.58)
        phone.swipe(242, 1026, 242, 524)
        phone.wait_for("ARM64 panel visible=false")
        phone.settle()
        light = phone.frame("light-home")
        phone.swipe(37, 12, 49, 703)
        phone.wait_for("ARM64 panel visible=true", 2)
        phone.settle()
        phone.frame("notices")
        phone.qmp.call("send-key", keys=[dict(type="qcode", data="esc")], **{"hold-time": 100})
        phone.wait_for("ARM64 panel visible=false", 2)
        phone.settle()
        phone.frame("escaped")
        if "panic" in phone.log.read_text(errors="replace"):
            raise RuntimeError("guest reported a panic")
        if "incomplete" in phone.log.read_text(errors="replace"):
            raise RuntimeError("ARM64 disk flush failed")
    with boot(args, root, "reboot") as phone:
        phone.wait_for("ARM64 restored theme=light")
        phone.settle()
        phone.frame("restored", lambda f: fraction(f, light, GRID) < 0.025)
    # An unsupported disk is not an invitation to format it.
    unknown = b"unknown volume" + bytes((2 << 20) - 14)
    (root / "phone.img").write_bytes(unknown)
    with boot(args, root, "unmounted") as phone:
        phone.wait_for("ARM64 disk not mounted, no writes")
        phone.settle()
    if (root / "phone.img").read_bytes() != unknown:
        raise RuntimeError("unknown volume was modified")
    print("ARM64_PHONE_PASS", flush=True)


if __name__ == "__main__":
    options = arguments()
    with tempfile.TemporaryDirectory(prefix="orbita-arm-phone-") as tmp:
        folder = Path(tmp)
        create(folder / "phone.img", 32)
        if options.calls:
            calls(options, folder)
        exercise(options, folder)
