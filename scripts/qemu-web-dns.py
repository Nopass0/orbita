#!/usr/bin/env python3
"""Browse a loopback .test site via a DNS chain on a fresh QEMU disk.

The first UDP datagram is dropped. Retry resolves to a canonical name,
whose forwarder rejects EDNS then requires a length-prefixed TCP answer.
The rendered button and the HTTP paths prove that navigation, JavaScript
and a real click kept the original host. No external DNS service is used.
"""
from contextlib import ExitStack, contextmanager
from http.server import ThreadingHTTPServer
from pathlib import Path
import runpy
import socketserver
import struct
import subprocess
import threading
import time

from gui_fixture import actions, arguments, enable_developer, gui, run, touch

web = runpy.run_path(str(Path(__file__).with_name("qemu-web.py")))
NAME = b"\x04lake\x04test\0"
TARGET = b"\x06willow\x04test\0"
CLASS_A = b"\x00\x01\x00\x01"


class Scenario:
    def __init__(self):
        self.trace = []

    def answer(self, packet, tcp):
        # Only the two fixed hostnames and A questions used in this test.
        if len(packet) < 12 or packet[4:10] != b"\0\1\0\0\0\0":
            return
        name = next((value for value in (NAME, TARGET)
                     if packet[12:].lower().startswith(value + CLASS_A)), None)
        if not name:
            return
        edns = packet[10:12] == b"\0\1"
        self.trace.append((name, tcp, edns))
        if len(self.trace) == 1:
            return
        flags = 0x8180
        record = b""
        if name == NAME:
            target = TARGET.upper()
            record = b"\xc0\x0c" + struct.pack(">HHIH", 5, 1, 15, len(target)) + target
        elif edns:
            flags |= 1  # FORMERR
        elif not tcp:
            flags |= 0x0200  # TC
        else:
            record = b"\xc0\x0c" + struct.pack(">HHIH", 1, 1, 15, 4) + bytes([10, 0, 2, 2])
        header = struct.pack(">HHHHH", flags, 1, int(bool(record)), 0, 0)
        return packet[:2] + header + name.upper() + CLASS_A + record


class UDP(socketserver.BaseRequestHandler):
    def handle(self):
        packet, sock = self.request
        if answer := self.server.scenario.answer(packet, False):
            sock.sendto(answer, self.client_address)


class TCP(socketserver.StreamRequestHandler):
    timeout = 4

    def handle(self):
        size = int.from_bytes(self.rfile.read(2), "big")
        if not 12 <= size <= 512:
            return
        if answer := self.server.scenario.answer(self.rfile.read(size), True):
            self.wfile.write(len(answer).to_bytes(2, "big") + answer)


class Site(web["Site"]):
    def serve(self):
        if self.headers.get_all("Host") != [f"lake.test:{self.server.server_port}"]:
            self.server.wrong_host.append((self.path, self.headers.get_all("Host")))
            return self.send_error(400)
        super().serve()


@contextmanager
def serving(server):
    worker = threading.Thread(target=server.serve_forever, daemon=True)
    worker.start()
    try:
        yield
    finally:
        server.shutdown()
        worker.join(timeout=5)


def exercise(qmp, out, root, reader, dns, http):
    serial = root / "serial.log"
    key, command, capture, _ = actions(qmp, out, root, reader, "dns")
    gui["wait_ready"](serial, "software", 100)
    gui["wait_for_gui_cycles"](serial, 1)
    if "phone shell ready" in serial.read_text(errors="replace"):
        enable_developer(qmp, serial)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    profile = f"nameserver 10.0.2.2:{dns.server_address[1]}"
    command(f"write /etc/resolv.conf {profile}")
    # Confirm the configuration inside the guest's disposable disk before
    # asking the browser to resolve a name. A failed edit must not fall back
    # to a query on the host network.
    deadline = time.monotonic() + 35
    while time.monotonic() < deadline:
        check = subprocess.run([reader, "read", root / "disk.img", "/etc/resolv.conf"],
                               capture_output=True, timeout=5)
        if check.returncode == 0 and check.stdout.strip() == profile.encode("ascii"):
            break
        time.sleep(0.2)
    else:
        raise RuntimeError(f"DNS profile not saved: {check.stderr[:250]!r} {check.stdout[:80]!r}")
    command("open browser")
    gui["wait_for_gui_cycles"](serial, 3)
    key("ctrl", "l")
    gui["wait_for_gui_cycles"](serial, 1)
    command(f"http://lake.test:{http.server_port}/inspector")
    web["wait_for"](http, "/mounted", serial)
    screen = capture("article")
    web["require_area"](screen, (48, 90, 145), 4200)
    touch(qmp, *web["button_center"](screen, (48, 90, 145), covered=True))
    web["wait_for"](http, "/clicked", serial)
    if http.wrong_host or http.seen != ["/inspector", "/mounted", "/clicked"]:
        raise RuntimeError(f"Bad HTTP host or paths: {http.wrong_host!r}, {http.seen!r}")
    expected = [(NAME, False, True), (NAME, False, False),
                (TARGET, False, True), (TARGET, False, False), (TARGET, True, False)]
    if dns.scenario.trace[:len(expected)] != expected:
        raise RuntimeError(f"Unexpected DNS sequence: {dns.scenario.trace!r}")
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest restarted")
    print(f"BROWSER_DNS_PASS dns={len(dns.scenario.trace)} http={http.seen} host=lake.test")


def offline(qmp, out, root, reader):
    """Reach a real error page with no network device or resolver config."""
    serial = root / "serial.log"
    key, command, capture, _ = actions(qmp, out, root, reader, "dns")
    gui["wait_ready"](serial, "software", 100)
    gui["wait_for_gui_cycles"](serial, 1)
    log = serial.read_text(errors="replace")
    if "network inventory pci_nics=0" not in log:
        raise RuntimeError("expected a guest with no Ethernet adapter")
    if "phone shell ready" in log:
        enable_developer(qmp, serial)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    command("open browser")
    gui["wait_for_gui_cycles"](serial, 3)
    key("ctrl", "l")
    gui["wait_for_gui_cycles"](serial, 1)
    command("http://lake.test/")
    gui["wait_for_gui_cycles"](serial, 4)
    capture("offline")
    print("Captured browser diagnostics with no network adapter")


def main():
    parser = arguments(__doc__)
    parser.add_argument("--offline", action="store_true", help="capture the disconnected browser page")
    args = parser.parse_args()
    if args.offline:
        return run(args, offline, network=False)
    with ExitStack() as cleanup:
        loop = ("127.0.0.1", 0)
        udp = cleanup.enter_context(socketserver.UDPServer(loop, UDP))
        tcp = cleanup.enter_context(socketserver.TCPServer(udp.server_address, TCP))
        udp.scenario = tcp.scenario = Scenario()
        site = cleanup.enter_context(ThreadingHTTPServer(loop, Site))
        web["prepare"](site, False, inspect=True)
        site.wrong_host = []
        for server in (udp, tcp, site):
            cleanup.enter_context(serving(server))
        try:
            run(args, lambda qmp, out, root, reader: exercise(qmp, out, root, reader, udp, site),
                network=True)
        finally:
            print(f"DNS packets (name, TCP, EDNS): {udp.scenario.trace!r}", flush=True)


if __name__ == "__main__":
    main()
