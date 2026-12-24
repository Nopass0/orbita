#!/usr/bin/env python3
"""Exercise the desktop browser with a loopback-only non-TLS fixture in QEMU.

The regular x86-64 EFI image is used with disposable virtual disks. A native
OrbitaFS reader checks the actual saved bytes, final address and bookmark.
Use qemu-https.py separately to verify the TLS path with a temporary test CA.
"""
import argparse
import gzip
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import threading
import time

from orbita_disk import create

gui = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))
PAGE = """<!doctype html>
<title>Orbita Observatory</title>
<h1>Orbita Observatory</h1>
<p style="color: #3685ff"><b>Station 05</b></p>
<p>Inside the observatory, a large telescope faces the evening sky.</p>
<h2>Tonight</h2>
<p>18:30  Open the dome</p>
<p>20:00  Watch the moon rise</p>
<p><a href="guide">Observation guide</a></p>
""".encode()


class Pages(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.received.append(self.path)
        if self.path == "/":
            self.send_response(302)
            self.send_header("Location", "/observatory/")
            self.send_header("Content-Length", "0")
            self.end_headers()
        elif self.path == "/observatory/":
            self.wfile.write(b"HTTP/1.1 103 Early Hints\r\n\r\n")
            body = gzip.compress(PAGE)
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=UTF-8")
            self.send_header("Content-Encoding", "gzip")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        else:
            self.send_error(404)


def exercise(qmp, out, root, server, verifier):
    serial = root / "serial.log"
    gui["wait_ready"](serial, "software", 100)
    gui["wait_for_gui_cycles"](serial, 1)
    log = serial.read_text(errors="replace")
    for marker in ["e1000 up", "paging: cr3 switched", "pointer = virtio-tablet"]:
        if marker not in log:
            raise RuntimeError(f"missing {marker}")

    def key(*codes):
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes], **{"hold-time": 55})
        time.sleep(0.16)

    def command(value):
        for c in value:
            key(*{" ": ("spc",), ".": ("dot",), "/": ("slash",), ":": ("shift", "semicolon")}.get(c, (c,)))
        time.sleep(0.3)
        key("ret")

    def capture(name):
        gui["wait_for_gui_cycles"](serial, 2)
        path = out / f"browser-{name}.ppm"
        qmp.call("screendump", filename=str(path))
        shot = gui["read_ppm"](path)
        if shot[:2] != (1920, 1080):
            raise RuntimeError("requires 1920x1080 GOP")
        print(f"captured {name}", flush=True)
        return shot

    def persisted(file, expected=None):
        # Mount a fresh read-only handle after each sync. The directory entry
        # and data may reach the virtual disk on different desktop frames.
        path = "/home/user/" + file
        until = time.monotonic() + 35
        while time.monotonic() < until:
            gui["disk_sync_count"](serial)
            result = subprocess.run([verifier, "read", root / "disk.img", path],
                                    check=False, capture_output=True, timeout=5)
            if result.returncode == 0 and (expected is None or expected == result.stdout):
                print(f"verified {file} ({len(result.stdout)} bytes)", flush=True)
                return result.stdout
            time.sleep(0.25)
        raise TimeoutError(f"{file} not persisted correctly: {result.returncode}, {result.stderr[:300]!r}")

    base = f"http://10.0.2.2:{server.server_port}"
    url = (base + "/observatory/").encode()
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    command("open browser")
    start = capture("home")
    key("ctrl", "l")
    gui["wait_for_gui_cycles"](serial, 1)
    command(base + "/")
    persisted(".orbita-visited", url)
    if server.received != ["/", "/observatory/"]:
        raise RuntimeError(f"unexpected requests {server.received!r}")
    page = capture("page")
    if gui["sample_diff"](start, page) < 0.02:
        raise RuntimeError("document did not replace home")
    key("ctrl", "d")
    persisted(".orbita-bookmarks", url)
    key("ctrl", "s")
    saved = persisted(".orbita-downloads").decode().removeprefix("/home/user/")
    if not saved.startswith("Загрузки/") or saved.count("/") != 1:
        raise RuntimeError(f"invalid save location {saved}")
    persisted(saved, PAGE)
    key("ctrl", "j")
    downloads = capture("downloads")
    key("ctrl", "comma")
    prefs = capture("settings")
    if gui["sample_diff"](downloads, prefs) < 0.002:
        raise RuntimeError("library did not change")
    key("ctrl", "t")
    gui["wait_for_gui_cycles"](serial, 1)
    key("esc")
    capture("recent")
    key("ctrl", "shift", "a")
    overview = capture("tabs")
    key("ctrl", "1")
    gui["wait_for_gui_cycles"](serial, 1)
    key("esc")
    restored = capture("restored")
    if gui["sample_diff"](overview, restored) < 0.02 or gui["sample_diff"](page, restored) > 0.03:
        raise RuntimeError("restoring tab did not restore the original page")
    if server.received != ["/", "/observatory/"]:
        raise RuntimeError("switching tabs repeated the network request")
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest rebooted")
    print("verified one boot, one redirect, gzip, bookmark, download, library, tab restore")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--efi", type=Path, default=Path("target/x86_64-orbita-uefi/release/orbita-kernel.efi"))
    parser.add_argument("--pkg", type=Path, default=Path("target/orbita-pkg.img"))
    parser.add_argument("--verifier", type=Path, default=Path("target/release/examples/gui_workflow_disk"))
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--qemu", default=os.getenv("QEMU_BIN", "qemu-system-x86_64"))
    parser.add_argument("--code", type=Path, default=os.getenv("ORBITA_VM_OVMF_CODE", "/usr/share/OVMF/OVMF_CODE_4M.fd"))
    parser.add_argument("--vars", type=Path, default=os.getenv("ORBITA_VM_OVMF_VARS", "/usr/share/OVMF/OVMF_VARS_4M.fd"))
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True)
    executable = shutil.which(args.qemu)
    if executable is None or not args.verifier.is_file():
        raise FileNotFoundError("build gui_workflow_disk and provide a QEMU binary")
    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Pages) as server:
        root = Path(tmp)
        boot = root / "esp/EFI/BOOT"
        boot.mkdir(parents=True)
        shutil.copyfile(args.efi, boot / "BOOTX64.EFI")
        shutil.copyfile(args.pkg, root / "packages.img")
        shutil.copyfile(args.code, root / "code.fd")
        shutil.copyfile(args.vars, root / "vars.fd")
        create(root / "disk.img", 32)
        command = [str(Path(executable).resolve())]
        if data := os.getenv("QEMU_DATA"):
            command += ["-L", str(Path(data).resolve())]
        command += [
            "-machine", "q35", "-accel", "tcg", "-cpu", "qemu64", "-smp", "4", "-m", "768",
            "-drive", "file=disk.img,format=raw,if=none,id=orbitadisk",
            "-device", "ich9-ahci,id=orbita_ahci", "-device", "ide-hd,drive=orbitadisk,bus=orbita_ahci.0",
            "-drive", "file=packages.img,format=raw,if=none,id=pkg",
            "-device", "ide-hd,drive=pkg,bus=orbita_ahci.1",
            "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
            "-drive", "if=pflash,format=raw,file=vars.fd", "-drive", "format=raw,file=fat:rw:esp",
            "-fw_cfg", "opt/ovmf/XResolution,string=1920", "-fw_cfg", "opt/ovmf/YResolution,string=1080",
            "-vga", "std", "-device", "virtio-tablet-pci", "-device", "virtio-rng-pci",
            "-netdev", "user,id=net", "-device", "e1000,netdev=net", "-no-reboot",
            "-display", "none", "-monitor", "none", "-qmp", "stdio", "-serial", "file:serial.log",
        ]
        server.received = []
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            with subprocess.Popen(command, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as vm:
                try:
                    qmp = gui["Qmp"](vm.stdout, vm.stdin)
                    try:
                        exercise(qmp, out, root, server, args.verifier.resolve())
                    except Exception:
                        if vm.poll() is None:
                            qmp.call("screendump", filename=str(out / "failure.ppm"))
                        raise
                finally:
                    if vm.poll() is None:
                        vm.kill()
                    vm.wait(timeout=10)
                    if (root / "serial.log").exists():
                        shutil.copyfile(root / "serial.log", out / "serial.log")
        finally:
            server.shutdown()
            worker.join(timeout=5)


if __name__ == "__main__":
    main()
