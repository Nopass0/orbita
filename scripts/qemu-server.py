#!/usr/bin/env python3
"""Exercise the native HTTP service via e1000 and the local COM1 shell, without GOP."""
import argparse
import hashlib
import http.client
import os
from pathlib import Path
from orbita_disk import create as create_orbitafs
import select
import shutil
import socket
import subprocess
import time


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").digest()


def exercise(vm, port, log, remote):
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
        for b in (line + "\r").encode():
            vm.stdin.write(bytes([b]))
            vm.stdin.flush()
            time.sleep(0.002)
        output = receive(b"orbita> ")
        assert expected in output, (line, output)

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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("efi", "ovmf-code", "ovmf-vars", "out"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--qemu", default="qemu-system-x86_64")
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
                   f"guestfwd=tcp:10.0.2.100:80-tcp:127.0.0.1:{origin_port}",
        "-device", "e1000,netdev=link",
    ]
    serial = state / "serial.log"
    with remote, serial.open("xb") as log, (state / "qemu.log").open("xb") as err:
        with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=err) as vm:
            try:
                exercise(vm, port, log, remote)
            finally:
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
