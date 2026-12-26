#!/usr/bin/env python3
"""Exercise the native HTTP service via e1000 and the local COM1 shell, without GOP."""
import argparse
import gzip
import hashlib
import http.client
import os
from pathlib import Path
from orbita_disk import create as create_orbitafs
import select
import shutil
import socket
import ssl
import subprocess
import time


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").digest()


def exercise(vm, port, log, remote, tls_dir, peers, entropy="auto"):
    def receive(marker, timeout=15):
        end = time.monotonic() + timeout
        data = bytearray()
        while marker not in data:
            remaining = end - time.monotonic()
            if remaining <= 0 or not select.select([vm.stdout], [], [], remaining)[0]:
                raise TimeoutError(f"Waiting for {marker!r}: {data[-500:]!r}")
            chunk = os.read(vm.stdout.fileno(), 65536)
            if not chunk:
                raise RuntimeError(f"VM exited: {data[-500:]!r}")
            data.extend(chunk)
            log.write(chunk)
            log.flush()
        return data

    def command(line, expected):
        # Receiving is a valid intermediate state. A relay or an extra
        # TLS record can put one more tick between sendall and HTTP data.
        end = time.monotonic() + 8
        while True:
            for b in (line + "\r").encode():
                vm.stdin.write(bytes([b]))
                vm.stdin.flush()
                time.sleep(0.002)
            output = receive(b"orbita> ")
            if expected in output:
                return
            if (line != "fetch poll" or b"HTTP receiving " not in output
                    or time.monotonic() >= end):
                raise AssertionError((line, output))

    def fetch(path, status, body, method="GET"):
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=7)
        try:
            conn.request(method, path)
            response = conn.getresponse()
            assert response.status == status, (response.status, status)
            assert int(response.getheader("Content-Length")) == len(body)
            data = response.read()
            assert data == (b"" if method == "HEAD" else body), data[:200]
        finally:
            conn.close()

    boot = receive(b"orbita> ", 100)
    for marker in (b"server profile (GOP skipped)", b"e1000 up", b"vfs bridge up",
                   b"server ready (COM1, HTTP stopped)"):
        assert marker in boot, marker
    for marker in (b"GUI desktop build active", b"gui starting", b"selected GOP mode",
                   b"framebuffer scene", b"autorun3 ", b"[app]"):
        assert marker not in boot, marker
    if b"dhcp bound ok (server)" not in boot:
        receive(b"dhcp bound ok (server)")
    command("server status", b"HTTP stopped")
    command("server start 8080 lan", b"http://10.0.2.15:8080/")
    fetch("/", 200, b"Orbita OS\n")
    fetch("/health", 200, b"ok\n")
    fetch("/etc/orbita.conf", 404, b"404 Not Found")
    page = b"published-from-COM1"
    command("write /home/user/page.txt " + page.decode(), b"wrote ")
    command("server publish /home/user/page.txt", f"bytes={len(page)}".encode())
    fetch("/", 200, page)
    fetch("/", 200, page, "HEAD")
    command("server status", b"responses=5")
    # Use the same cooperative client as the desktop browser. The literal
    # address designates the guest's own NIC. No host route is needed here.
    command("fetch start http://10.0.2.15:8080/", b"download started")
    command("fetch poll", b"HTTP 200 ready bytes=19")
    command("fetch save /home/user/page.txt", b"choose a new path")
    command("fetch save /home/user/copy.txt", b"HTTP saved 19 bytes")
    command("cat /home/user/copy.txt", page)
    command("server status", b"responses=6")
    command("fetch start http://127.0.0.1:8088/", b"download started")
    command("fetch cancel", b"download cleared")
    command("server stop", b"HTTP stopped")
    command("server start 8080 lan", b"responses=0")
    fetch("/", 200, b"Orbita OS\n")
    command("server stop", b"HTTP stopped")

    # Explicit guest route to an isolated HTTP origin. Verify the outgoing
    # request itself, not just the application's interpretation of its status.
    command("fetch start http://10.0.2.100/probe?q=1#never-sent", b"download started")
    with remote.accept()[0] as peer:
        peer.settimeout(5)
        request = bytearray()
        while b"\r\n\r\n" not in request:
            chunk = peer.recv(2048)
            assert chunk and len(request) < 4096, request
            request.extend(chunk)
        assert request.startswith(b"GET /probe?q=1 HTTP/1.1\r\nHost: 10.0.2.100\r\n"), request
        peer.sendall(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n"
                     b"Content-Type: text/plain\r\n\r\n5\r\nhello\r\n")
        command("fetch poll", b"HTTP receiving 5/?")
        peer.sendall(b"6\r\n-world\r\n0\r\n\r\n")
        command("fetch poll", b"HTTP 200 ready bytes=11")
        command("fetch save /home/user/remote.txt", b"HTTP saved 11 bytes")
        command("cat /home/user/remote.txt", b"hello-world")

    # Redirect from the first host to a different HTTP port. Use a
    # well-known host encoder to check the guest's bounded gzip decoder.
    command("fetch start http://10.0.2.100:81/docs/path", b"download started")
    for at, expected in ((81, b"/docs/path"), (82, b"/final?x=2")):
        with peers[at].accept()[0] as peer:
            peer.settimeout(8)
            data = bytearray()
            while b"\r\n\r\n" not in data:
                piece = peer.recv(2048)
                assert piece and len(data) < 4096
                data.extend(piece)
            assert data.startswith(b"GET " + expected + b" HTTP/1.1\r\nHost: 10.0.2.100:%d\r\n" % at)
            assert b"Accept-Encoding: gzip, deflate, br\r\n" in data
            if at == 81:
                peer.sendall(b"HTTP/1.1 302 Found\r\nLocation: //10.0.2.100:82/final?x=2#local\r\n"
                             b"Content-Length: 0\r\n\r\n")
            else:
                page = b"Orbita/UEFI" * 5000
                packed = gzip.compress(page, mtime=0)
                peer.sendall(b"HTTP/1.1 103 Early Hints\r\nLink: </theme.css>\r\n\r\n"
                             b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n"
                             b"Content-Length: %d\r\n\r\n" % len(packed) + packed)
                command("fetch poll", f"HTTP 200 ready bytes={len(page)}".encode())
                command("fetch save /home/user/decoded.txt", f"HTTP saved {len(page)} bytes".encode())
    print("HTTP redirect, 103 Early Hints and gzip passed")

    if entropy == "missing":
        assert b"no secure entropy, HTTPS disabled" in boot and b"TLS entropy from" not in boot
        command("fetch start https://10.0.2.101/check", "Для HTTPS нужен источник случайных данных".encode())
        print("HTTPS rejected without a secure entropy source, local HTTP passed")
        return
    if entropy == "virtio":
        assert b"TLS entropy from virtio-rng PCI" in boot and boot.count(b"TLS entropy from") == 1
        print("Guest entropy source verified as virtio-rng PCI")
    if tls_dir is not None:
        assert b"TLS entropy from" in boot, "Missing secure entropy"
        # Only the probe accepts a one-use private root. Require correct
        # name validation even on that build. A failed request is retryable.
        body = b"Orbita checked the name and issuer before sending GET."
        for identity, address, listener in (("wrong", ":444", peers[444]), ("valid", "", peers[443])):
            ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            ctx.minimum_version = ssl.TLSVersion.TLSv1_3
            ctx.set_alpn_protocols(["http/1.1"])
            ctx.load_cert_chain(tls_dir / f"{identity}.pem", tls_dir / f"{identity}.key")
            command(f"fetch start https://10.0.2.101{address}/check#omit", b"download started")
            conn, _ = listener.accept()
            # With guestfwd the relay can stay open after a guest TCP
            # reset. The serial error below, never a timeout, proves the
            # client actually rejected the mismatched certificate.
            conn.settimeout(12 if identity == "valid" else 3)
            with conn:
                try:
                    peer = ctx.wrap_socket(conn, server_side=True)
                except (ssl.SSLError, ConnectionResetError, TimeoutError):
                    if identity == "valid":
                        raise
                    command("fetch poll", "Имя сервера не соответствует сертификату".encode())
                    continue
                with peer:
                    assert identity == "valid", "accepted a different IP address"
                    assert peer.version() == "TLSv1.3" and peer.selected_alpn_protocol() == "http/1.1"
                    request = bytearray()
                    while b"\r\n\r\n" not in request:
                        piece = peer.recv(2048)
                        assert piece and len(request) < 4096
                        request.extend(piece)
                    assert request.startswith(b"GET /check HTTP/1.1\r\nHost: 10.0.2.101\r\n")
                    peer.sendall(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n"
                                 b"Content-Type: text/plain\r\n\r\n6\r\nOrbita\r\n")
                    command("fetch poll", b"HTTP receiving 6/?")
                    peer.sendall(b"%x\r\n" % len(body[6:]) + body[6:] + b"\r\n0\r\n\r\n")
                    command("fetch poll", f"HTTP 200 ready bytes={len(body)}".encode())
                    command("fetch save /home/user/secure.txt", f"HTTP saved {len(body)} bytes".encode())
                    command("cat /home/user/secure.txt", body)
        print("HTTPS probe passed: name mismatch, retry, TLS 1.3, ALPN, chunked GET, saved body")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("efi", "ovmf-code", "ovmf-vars", "out"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--qemu", default="qemu-system-x86_64")
    parser.add_argument("--entropy", choices=("auto", "virtio", "missing"), default="auto",
                        help="test an explicit entropy path without RDSEED or RDRAND")
    parser.add_argument("--tls-dir", type=Path, help="Private fixture generated by qemu-https.py")
    args = parser.parse_args()
    state = args.out
    state.mkdir(parents=True)
    esp = state / "esp"
    boot = esp / "EFI" / "BOOT"
    boot.mkdir(parents=True)
    shutil.copyfile(args.efi, boot / "BOOTX64.EFI")
    vars_path = state / "vars.fd"
    shutil.copyfile(args.ovmf_vars, vars_path)
    disk = state / "disk.img"
    create_orbitafs(disk, 64)
    originals = [args.efi, args.ovmf_code, args.ovmf_vars, disk]
    before = [digest(p) for p in originals]
    remote = socket.socket()
    remote.bind(("127.0.0.1", 0))
    with socket.socket() as reservation:
        reservation.bind(("127.0.0.1", 0))
        port = reservation.getsockname()[1]
    remote.listen(1)
    remote.settimeout(5)
    origin_port = remote.getsockname()[1]
    route = f"guestfwd=tcp:10.0.2.100:80-tcp:127.0.0.1:{origin_port}"
    # A QEMU guestfwd TCP chardev connects when the VM starts. Allocate
    # one listener per origin, independent of the host's accept order.
    peers = {}
    for guest_port in ([81, 82, 444, 443] if args.tls_dir else [81, 82]):
        host = "10.0.2.100" if guest_port < 100 else "10.0.2.101"
        peer = socket.socket()
        peer.bind(("127.0.0.1", 0))
        peer.listen(1)
        peer.settimeout(10)
        peers[guest_port] = peer
        route += f",guestfwd=tcp:{host}:{guest_port}-tcp:127.0.0.1:{peer.getsockname()[1]}"
    command = [
        args.qemu, "-machine", "q35", "-accel", "tcg", "-m", "512", "-smp", "1",
        "-display", "none", "-vga", "none", "-no-reboot", "-monitor", "none", "-serial", "stdio",
        "-drive", f"if=pflash,format=raw,readonly=on,file={args.ovmf_code}",
        "-drive", f"if=pflash,format=raw,file={vars_path}",
        "-drive", f"format=raw,file=fat:rw:{esp}",
        "-drive", f"format=raw,if=none,id=disk,snapshot=on,file={disk}",
        "-device", "ich9-ahci,id=orbita_ahci",
        "-device", "ide-hd,drive=disk,bus=orbita_ahci.0",
        "-netdev", f"user,id=link,restrict=on,hostfwd=tcp:127.0.0.1:{port}-:8080,"
                   f"{route}",
        "-device", "e1000,netdev=link",
    ]
    if args.entropy != "auto":
        command.extend(["-cpu", "qemu64,-rdrand,-rdseed"])
    if args.entropy != "missing":
        command.extend(["-device", "virtio-rng-pci"])
    serial = state / "serial.log"
    with remote, serial.open("xb") as log, (state / "qemu.log").open("xb") as err:
        with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=err) as vm:
            try:
                exercise(vm, port, log, remote, args.tls_dir, peers, args.entropy)
            finally:
                for listener in peers.values():
                    listener.close()
                vm.terminate()
                try:
                    vm.wait(timeout=8)
                except subprocess.TimeoutExpired:
                    vm.kill()
    assert before == [digest(p) for p in originals], "Input changed"
    raw = serial.read_bytes()
    assert raw.count(b"UEFI entry reached") == 1 and b"Orbita OS panic" not in raw
    print("Server OK: no GOP, COM1, DHCP, GET/HEAD, publish, restart, chunked fetch, inputs unchanged")


if __name__ == "__main__":
    main()
