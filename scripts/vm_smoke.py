#!/usr/bin/env python3
"""Exercise real guest DHCP, DNS and TCP with a temporary disk and loopback peer.

Use only a trusted kernel. --host-loopback is explicitly enabled for this
test and is never enabled by the normal launcher.
"""
import argparse
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import queue
import secrets
import ssl
import subprocess
import sys
import tempfile
import threading
import time

DOMAIN = "host.orbita.test"
EFI = "x86_64-orbita-uefi/release/orbita-kernel.efi"
PROMPT = b"orbita$ "
ROOT = Path(__file__).resolve().parents[1]


def options(parser):
    parser.add_argument("--vm", type=Path, default=ROOT / "target/release/orbita-vm")
    parser.add_argument("--accel", choices=("auto", "software", "kvm", "whp"), default="auto")


class Console:
    """Read partial prompts on Windows pipes and on Unix."""
    def __init__(self, process):
        self.process = process
        self.pending = bytearray()
        self.lines = queue.Queue()
        self.thread = threading.Thread(target=self.pump, daemon=True)
        self.thread.start()

    def pump(self):
        while True:
            chunk = self.process.stdout.read1(8192)
            self.lines.put(chunk)
            if not chunk:
                return

    def wait(self, token, seconds=40):
        deadline = time.monotonic() + seconds
        while token not in self.pending:
            try:
                chunk = self.lines.get(timeout=max(0, deadline - time.monotonic()))
            except queue.Empty:
                raise TimeoutError(f"missing guest response {token!r}") from None
            if not chunk:
                raise RuntimeError(f"guest exited before {token!r}")
            sys.stdout.buffer.write(chunk)
            sys.stdout.buffer.flush()
            self.pending.extend(chunk)
            if len(self.pending) > 2**20:
                raise RuntimeError("excessive guest output")
        end = self.pending.index(token) + len(token)
        data = bytes(self.pending[:end])
        del self.pending[:end]
        return data

    def send(self, line):
        self.process.stdin.write(line.encode("ascii") + b"\n")
        self.process.stdin.flush()
        return self.wait(PROMPT).decode("utf-8", "replace")

    def fetch(self, url, wanted):
        started = self.send("fetch start " + url)
        if "HTTP download started" not in started:
            raise RuntimeError(started)
        deadline = time.monotonic() + 55
        while time.monotonic() < deadline:
            result = self.send("fetch poll")
            if wanted in result:
                return
            if "fetch:" in result or "HTTP 200 ready" in result:
                raise RuntimeError(result)
            time.sleep(0.12)
        raise TimeoutError("guest download did not finish")


@contextmanager
def fixture(body, tls=None, name="valid"):
    requests = []
    handshakes = []

    class Reply(BaseHTTPRequestHandler):
        def do_GET(self):
            requests.append((self.path, self.headers.get("Host")))
            if self.path != "/check":
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Content-Type", "text/plain")
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(body)
            if tls:
                handshakes.append((self.connection.version(), self.connection.selected_alpn_protocol()))

    with ThreadingHTTPServer(("127.0.0.1", 0), Reply) as server:
        if tls:
            context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            context.minimum_version = ssl.TLSVersion.TLSv1_3
            context.set_alpn_protocols(["http/1.1"])
            context.load_cert_chain(tls / (name + ".pem"), tls / (name + ".key"))
            server.socket = context.wrap_socket(server.socket, server_side=True)
            server.socket.settimeout(15)
        host = f"{DOMAIN}:{server.server_port}"
        url = ("https://" if tls else "http://") + host + "/check#not-sent"
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield url
        finally:
            server.shutdown()
            thread.join(timeout=20)
    if name == "wrong":
        if requests:
            raise AssertionError("the guest sent HTTP through a mismatched certificate")
    else:
        if requests != [("/check", host)]:
            raise AssertionError(f"unexpected guest request {requests!r}")
        if tls and handshakes != [("TLSv1.3", "http/1.1")]:
            raise AssertionError(f"unexpected TLS session {handshakes!r}")


def exercise(args, kernel, work, tls=None):
    disk = work / "direct.img"
    if disk.exists() or disk.is_symlink():
        raise FileExistsError(disk)
    token = ("orbita-" + secrets.token_hex(22)).encode("ascii")
    command = [args.vm.resolve(), "boot", kernel.resolve(), disk, "--network",
               "--host-loopback", "--accel=" + args.accel]
    env = dict(os.environ, QEMU_BIN=str(work / "no-reference-machine"))
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, env=env, cwd=work) as process:
        try:
            console = Console(process)
            boot = console.wait(b"Vulkan triangle verified in guest", 210)
            console.wait(PROMPT)
            for marker in (b"native VM direct entry", b"vendor=fffe device=0004",
                           b"last_sector_read=true", b"TLS entropy from Orbita VM host CSPRNG"):
                if marker not in boot:
                    raise AssertionError(f"missing {marker!r}")
            if b"dhcp bound ok" not in boot:
                console.wait(b"dhcp bound ok", 60)
            if tls:
                with fixture(token, tls, "wrong") as url:
                    console.fetch(url, "Имя сервера не соответствует сертификату")
                console.send("fetch cancel")
            with fixture(token, tls) as url:
                console.fetch(url, f"HTTP 200 ready bytes={len(token)}")
            if f"HTTP saved {len(token)} bytes" not in console.send("fetch save /vm-response.txt"):
                raise AssertionError("failed to store the guest response")
            if token.decode() not in console.send("cat /vm-response.txt"):
                raise AssertionError("stored bytes differ from the test body")
            process.stdin.close()
            console.wait(b"Orbita VM: guest shutdown", 60)
            if process.wait(timeout=10):
                raise RuntimeError("guest shutdown failed")
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
    print("\nDirect VM smoke passed", "TLS 1.3, wrong name rejected" if tls else "HTTP",
          "DHCP, DNS, Host header, body readback and shutdown", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    options(parser)
    parser.add_argument("--efi", type=Path, default=ROOT / "target" / EFI)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="orbita-direct-") as work:
        exercise(args, args.efi, Path(work).resolve())


if __name__ == "__main__":
    main()
