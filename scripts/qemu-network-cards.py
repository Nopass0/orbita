#!/usr/bin/env python3
"""Exercise guest PCI Ethernet, DHCP and HTTP on disposable QEMU disks.

The host web server binds loopback. A fresh nonce occurs only after the
long HTML comment. A second request for the generated stylesheet therefore
confirms data made it through the guest TCP stack and browser parser.
"""
import argparse
import http.server
from pathlib import Path
import runpy
import secrets
import shutil
import subprocess
import tempfile
import threading
import time


UI = runpy.run_path(str(Path(__file__).with_name("qemu-workspaces.py")))
ROOT = Path(__file__).resolve().parent.parent
DEVICES = {
    "virtio": ("virtio-net-pci,disable-legacy=on", "virtio-net"),
    "transitional": ("virtio-net-pci,disable-legacy=off,disable-modern=off", "virtio-net"),
    "rtl8139": ("rtl8139", "rtl8139"),
    "e1000e": ("e1000e", "e1000e"),
    "e1000": ("e1000", "e1000"),
    "82544gc": ("e1000-82544gc", "e1000"),
    "fallback": ("rtl8139", "rtl8139"),
    "unbound": ("igb", None),
}
MAC = "52:54:00:71:00:01"
HOST = "10.71.0.2"
LEASE = "10.71.0.15/24 gw=10.71.0.2 up"


class Site(http.server.BaseHTTPRequestHandler):
    """Local, uncached and deterministic apart from the per-boot nonce."""

    def do_GET(self):
        if self.path == "/":
            self.server.started = time.monotonic()
            body, mime = self.server.payload, "text/html"
        elif self.path == self.server.proof:
            self.server.seconds = time.monotonic() - self.server.started
            self.server.received.set()
            body, mime = b"body { color: #246; }", "text/css"
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


def set_link(qmp, name, up):
    command = "set_link " + name + (" on" if up else " off")
    result = qmp.call("human-monitor-command", **{"command-line": command})
    if result.strip():
        raise RuntimeError(f"{command} returned {result}")


def exercise(qmp, server, serial, model, timeout, reconnect, link_only):
    def wait(marker, count=1):
        return UI["wait_for"](serial, timeout, lambda s: s.count(marker) >= count, marker)

    def key(*codes):
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        time.sleep(.145)

    if model == "fallback":
        set_link(qmp, "first", False)
    qmp.call("cont")
    label = DEVICES[model][1]
    if label is None:
        boot = wait("network inventory pci_nics=1 interfaces=1 ")
        card = next((line for line in boot.splitlines() if "8086:10c9 rev " in line), "")
        if not ("unbound" in card and "no matching driver" in card):
            raise RuntimeError("missing unsupported controller diagnostics: " + card)
        if "driver ethernet bound to" in boot or "ethernet selected=" in boot:
            raise RuntimeError("unsupported Intel controller was selected")
        print(f"{model}: {card}", flush=True)
        return
    selected = f"ethernet selected={label} link=true"
    boot = wait(selected)
    if model == "82544gc":
        card = next((s for s in boot.splitlines() if "ethernet PCI Intel 82544GC" in s), "")
        if "8086:100c rev 03" not in card or not card.endswith("active") or "inactive" in card:
            raise RuntimeError("82544GC not active: " + card)
    if f"mac={MAC} link=true" not in boot:
        raise RuntimeError("unexpected hardware address or initial carrier")
    if model == "fallback" and "mac=52:54:00:71:00:02 link=false" not in boot:
        raise RuntimeError("disconnected first controller was not observed")
    wait("gui timings backend=gop")
    wait(f"eth-{label} {LEASE}")
    if reconnect:
        set_link(qmp, "primary", False)
        wait(f"ethernet carrier={label} link=false")
        set_link(qmp, "primary", True)
        wait(f"ethernet carrier={label} link=true")
        wait(f"eth-{label} {LEASE}", 2)
    if link_only:
        print(f"{model}: {selected}, DHCP {LEASE}, reconnect={reconnect}", flush=True)
        return
    key("ctrl", "alt", "t")
    wait("desktop: builtin terminal opened window=")
    time.sleep(.8)
    command = f"bg browser http://{HOST}:{server.server_port}/"
    for char in command:
        key(*UI["KEYS"].get(char, ("shift", "semicolon") if char == ":" else (char,)))
    key("ret")
    wait("desktop: workspace browser pid=")
    UI["wait_for"](serial, timeout, lambda s: server.received.is_set(), "nonce stylesheet over TCP")
    time.sleep(.25)
    log = UI["read_serial"](serial)
    UI["media"]["parallel"]["helpers"]["check_panic"](log)
    if log.count("UEFI entry reached") != 1:
        raise RuntimeError("expected a single UEFI entry")
    key("ctrl", "w")
    wait("desktop job browser exit=0")
    print(f"{model}: {selected}, DHCP {LEASE}, reconnect={reconnect}, "
          f"HTTP {len(server.payload)} bytes + stylesheet in {server.seconds:.3f}s", flush=True)


def guest_args(args, model, scratch, state):
    """Build command lines exclusively from regular copies and a fresh test image."""
    esp = scratch / "esp"
    boot = esp / "EFI" / "BOOT"
    boot.mkdir(parents=True)
    shutil.copyfile(args.efi, boot / "BOOTX64.EFI")
    (esp / "startup.nsh").write_text("fs0:\\EFI\\BOOT\\BOOTX64.EFI\r\n", encoding="ascii")
    shutil.copyfile(args.firmware / "edk2-vars.fd", scratch / "vars.fd")
    shutil.copyfile(args.pkg, scratch / "pkg.img")
    with (scratch / "disk.img").open("xb") as image:
        image.truncate(32 << 20)
    cmd = [
        str(args.qemu), "-machine", "q35", "-m", args.memory, "-smp", "4",
        "-accel", args.accel, "-display", "none", "-no-reboot", "-monitor", "none",
        "-serial", f"file:{state / 'serial.log'}", "-device", "virtio-tablet-pci",
        "-fw_cfg", "opt/ovmf/XResolution,string=1920", "-fw_cfg", "opt/ovmf/YResolution,string=1080",
        "-drive", f"format=raw,if=none,id=disk,file={scratch / 'disk.img'}",
        "-device", "ich9-ahci,id=orbita_ahci",
        "-device", "ide-hd,drive=disk,bus=orbita_ahci.0",
        "-drive", f"format=raw,if=none,id=pkg,file={scratch / 'pkg.img'}",
        "-device", "ide-hd,drive=pkg,bus=orbita_ahci.1",
        "-drive", f"if=pflash,format=raw,readonly=on,file={args.firmware / 'edk2-x86_64-code.fd'}",
        "-drive", f"if=pflash,format=raw,file={scratch / 'vars.fd'}",
        "-drive", f"format=raw,file=fat:rw:{esp}",
    ]
    if model == "unbound":
        # Ethernet segment with no host backend. No QEMU userspace gateway.
        return cmd + ["-netdev", "hubport,id=wire,hubid=0",
                      "-device", f"igb,id=primary,netdev=wire,mac={MAC}",
                      "-S", "-qmp", "stdio"]
    if model == "fallback":
        cmd += ["-netdev", "user,id=offline,restrict=on",
                "-device", "e1000,id=first,netdev=offline,mac=52:54:00:71:00:02"]
    cmd += [
        "-netdev", f"user,id=net0,net=10.71.0.0/24,host={HOST},dhcpstart=10.71.0.15,dns=10.71.0.3",
        "-device", f"{DEVICES[model][0]},id=primary,netdev=net0,mac={MAC}",
        "-object", f"filter-dump,id=trace,netdev=net0,file={state / 'net.pcap'},maxlen=2048",
        "-S", "-qmp", "stdio",
    ]
    return cmd


def run(args, server, model):
    state = args.out / model
    state.mkdir()
    server.proof = f"/{secrets.token_hex(12)}.css"
    server.payload = (b"<!doctype html><html><head><title>Orbita</title><!--"
                      + b"a" * (args.kib * 1024)
                      + f'--><link rel="stylesheet" href="{server.proof}">'.encode()
                      + b"</head><body>Orbita network test</body></html>")
    server.received = threading.Event()
    with tempfile.TemporaryDirectory(dir=state) as temp, (state / "qemu.log").open("xb") as err:
        cmd = guest_args(args, model, Path(temp), state)
        with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=err) as proc:
            try:
                qmp = UI["Qmp"](proc.stdout, proc.stdin)
                exercise(qmp, server, state / "serial.log", model, args.timeout,
                         not args.skip_reconnect, args.link_only)
            finally:
                proc.terminate()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--qemu", default=shutil.which("qemu-system-x86_64")
                        or r"C:\Program Files\qemu\qemu-system-x86_64.exe")
    parser.add_argument("--firmware", type=Path, default=ROOT / "target/qemu-firmware")
    parser.add_argument("--efi", type=Path, default=ROOT / "target/x86_64-orbita-uefi/release/orbita-kernel.efi")
    parser.add_argument("--pkg", type=Path, default=ROOT / "target/orbita-pkg.img")
    parser.add_argument("--models", nargs="+", choices=DEVICES,
                        default=[name for name, (_, driver) in DEVICES.items() if driver])
    parser.add_argument("--out", type=Path, required=True, help="new directory for serial logs and packet traces")
    parser.add_argument("--accel", default="whpx,kernel-irqchip=off")
    parser.add_argument("--memory", default="512M")
    parser.add_argument("--kib", type=int, default=196)
    parser.add_argument("--timeout", type=int, default=65)
    parser.add_argument("--skip-reconnect", action="store_true")
    parser.add_argument("--link-only", action="store_true", help="stop after carrier and DHCP checks")
    args = parser.parse_args()
    if not 1 <= args.kib <= 1024:
        parser.error("--kib must be in 1..1024")
    for file in (args.efi, args.pkg, args.firmware / "edk2-x86_64-code.fd", args.firmware / "edk2-vars.fd"):
        if not file.is_file():
            parser.error(f"expected a regular file at {file}")
    args.out.mkdir(parents=True)
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            for model in args.models:
                run(args, server, model)
        finally:
            server.shutdown()


if __name__ == "__main__":
    main()
