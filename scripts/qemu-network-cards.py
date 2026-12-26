#!/usr/bin/env python3
"""Exercise guest PCI Ethernet, DHCP and HTTP on disposable QEMU disks.

The host web server binds loopback. A fresh nonce occurs only after the
chosen HTML workload. A request for the generated stylesheet therefore
confirms data made it through the guest TCP stack and browser parser.
"""
import argparse
import http.server
from pathlib import Path
import runpy
import secrets
import shutil
import struct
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
    "82545em": ("e1000-82545em", "e1000"),
    "fallback": ("rtl8139", "rtl8139"),
    "igb": ("igb", "igb"),
    "unbound": ("pcnet", None),
}
EXPECTED_INTEL = {
    "82544gc": ("Intel 82544GC", "8086:100c rev 03"),
    "82545em": ("Intel 82545EM", "8086:100f rev 03"),
    "igb": ("Intel 82576", "8086:10c9 rev 01"),
}
MAC = "52:54:00:71:00:01"
HOST = "10.71.0.2"
LEASE = "10.71.0.15/24 gw=10.71.0.2 up"


def html_fixture(shape, kib, proof):
    """Identical sizes and terminal resource positions across parse workloads."""
    if not 1 <= kib <= 1024:
        raise ValueError("fixture size outside 1..1024 KiB")
    if shape == "comment":
        padding = b"<!--" + b"a" * (kib * 1024) + b"-->"
    elif shape == "markup":
        prefix, suffix = b'<meta name="orbita-test" content="', b'">'
        node = prefix + b"a" * (1024 - len(prefix) - len(suffix)) + suffix
        padding = node * kib + b" " * 7
    elif shape == "space":
        padding = b" " * (kib * 1024 + 7)
    else:
        raise ValueError("unknown fixture shape")
    return (b"<!doctype html><html><head><title>Orbita</title>" + padding
            + f'<link rel="stylesheet" href="{proof}">'.encode()
            + b"</head><body>Orbita network test</body></html>")


def inspector_page(proof):
    """A real, local QuickJS document with one verifiable stylesheet."""
    return f"""<!doctype html><html lang=ru><head><meta charset=utf-8>
    <title>Orbita · Сетевые запросы</title>
    <link rel="stylesheet" href="{proof}"></head><body>
    <p class="label">ORBITA · БРАУЗЕР</p>
    <h1>Сетевые запросы</h1>
    <p>Локальный документ с внешней таблицей стилей.</p>
    <p id="profile"></p>
    <script>
    document.querySelector('#profile').textContent =
        navigator.userAgent + ' · ' + navigator.languages.join(' / ');
    if (navigator.userAgent === 'OrbitaBrowser/1.0' &&
        navigator.language === navigator.languages[0]) {{
        fetch('/language/' + navigator.language);
    }}
    </script></body></html>""".encode("utf-8")


def inspector_language(entries, proof):
    """Validate only the synthetic endpoints and two public request headers."""
    if len(entries) != 3:
        raise RuntimeError("expected the document, stylesheet and one JavaScript fetch")
    language = {"ru,en;q=0.8": "ru", "en,ru;q=0.8": "en"}.get(entries[0][2])
    if not language or any(ua != "OrbitaBrowser/1.0" or header != entries[0][2]
                           for _, ua, header in entries):
        raise RuntimeError("inconsistent browser identification or language")
    if {path for path, _, _ in entries} != {"/", proof, "/language/" + language}:
        raise RuntimeError("navigator.language and HTTP language differ")
    return language


class Site(http.server.BaseHTTPRequestHandler):
    """Local, uncached and deterministic apart from the per-boot nonce."""

    def do_GET(self):
        if self.server.capture_network:
            self.server.profiles.append((
                self.path, self.headers.get("User-Agent"), self.headers.get("Accept-Language")))
        if self.path == "/":
            self.server.started = time.monotonic()
            body, mime = self.server.payload, "text/html"
        elif self.path == self.server.proof:
            self.server.seconds = time.monotonic() - self.server.started
            self.server.received.set()
            body, mime = b"body { color: #246; }", "text/css"
            if self.server.capture_network:
                body = (b"body{background:#f5f8ff;color:#283747}"
                        b"h1{color:#173955;font-size:28px}.label{color:#1665ad}"
                        b"#profile{color:#07755d}")
        elif self.server.capture_network and self.path in ("/language/en", "/language/ru"):
            body, mime = b"ok", "text/plain"
            self.server.script.set()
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


class HttpTiming:
    """Timestamps on the isolated NIC, not CPU time or DOM completion."""
    def __init__(self, proof):
        self.css = f"GET {proof} HTTP/".encode("ascii")
        self.guest_port = None
        self.request = self.data = self.stylesheet = None

    def record(self, stamp, to_guest, guest_port, payload):
        # The test server sends one response per connection. Ignore pure
        # ACKs, unrelated requests and data after the first matching CSS GET.
        if not payload or self.stylesheet is not None:
            return
        if self.request is None:
            if not to_guest and payload.startswith(b"GET / HTTP/"):
                self.request = stamp
                self.guest_port = guest_port
        elif to_guest and self.guest_port == guest_port:
            self.data = stamp
        elif not to_guest and payload.startswith(self.css):
            self.stylesheet = stamp

    def intervals_us(self):
        if None in (self.request, self.data, self.stylesheet):
            raise ValueError("missing document GET, response data or matching CSS GET")
        if not self.request <= self.data <= self.stylesheet:
            raise ValueError("inconsistent QEMU packet timestamps")
        return self.data - self.request, self.stylesheet - self.data


def http_frames(stream, port, timing=None):
    """Count only the isolated test's HTTP frames to or from the selected MAC."""
    header = stream.read(24)
    if len(header) != 24 or header[:4] not in (b"\xd4\xc3\xb2\xa1", b"\xa1\xb2\xc3\xd4"):
        raise ValueError("missing QEMU PCAP header")
    endian = "<" if header[0] == 0xd4 else ">"
    if struct.unpack_from(endian + "I", header, 20)[0] != 1:
        raise ValueError("expected Ethernet framing")
    mac = bytes.fromhex(MAC.replace(":", ""))
    rx, tx = 0, 0
    while record := stream.read(16):
        if len(record) != 16:
            raise ValueError("incomplete QEMU packet header")
        seconds, micros, length, _ = struct.unpack(endian + "IIII", record)
        if not 14 <= length <= 2048:
            raise ValueError("invalid QEMU capture length")
        frame = stream.read(length)
        if len(frame) != length:
            raise ValueError("incomplete QEMU packet")
        if length < 54 or frame[12:14] != b"\x08\x00" or frame[14] >> 4 != 4 or frame[23] != 6:
            continue
        offset = 14 + (frame[14] & 15) * 4
        if offset < 34 or offset + 20 > length or struct.unpack_from("!H", frame, 20)[0] & 0x3fff:
            continue
        src, dst = struct.unpack_from("!HH", frame, offset)
        to_guest = frame[:6] == mac and src == port
        if to_guest:
            rx += 1
        elif frame[6:12] == mac and dst == port:
            tx += 1
        else:
            continue
        if timing is not None:
            start = offset + (frame[offset + 12] >> 4) * 4
            end = 14 + struct.unpack_from("!H", frame, 16)[0]
            # Reject invalid lengths and ignore Ethernet padding and pure ACKs.
            if offset + 20 <= start < end <= length:
                timing.record(seconds * 1_000_000 + micros, to_guest,
                              dst if to_guest else src, frame[start:end])
    return rx, tx


def capture_inspector(qmp, serial, timeout, key, script):
    """Read the actual guest tool panes. Do not write to the page or disk."""
    def screenshot(stem):
        offset = len(UI["read_serial"](serial))
        UI["wait_for"](serial, timeout, lambda s: "gui timings backend=gop" in s[offset:],
                       "desktop compositor with browser open")
        time.sleep(.45)
        path = serial.with_name(stem + ".ppm").resolve()
        qmp.call("screendump", filename=str(path))
        w, h, rgb = UI["read_ppm"](path)
        if (w, h) != (1920, 1080):
            raise RuntimeError("browser inspector capture requires 1920x1080")
        return b"".join(rgb[(y * w + 450) * 3:(y * w + 1460) * 3]
                        for y in range(480, 830))

    before = screenshot("page")
    key("f12")
    elements = screenshot("elements")
    if UI["changed"](before, elements) < 3000:
        raise RuntimeError("F12 did not open the inspector")
    def move(x, y):
        qmp.call("input-send-event", events=[
            {"type": "abs", "data": {"axis": axis, "value": round(pos * 32767 / size)}}
            for axis, pos, size in [("x", x, 1920), ("y", y, 1080)]])
        time.sleep(.25)

    def tab(x):
        move(x, 666)
        for down in (True, False):
            qmp.call("input-send-event", events=[
                {"type": "btn", "data": {"button": "left", "down": down}}])
            time.sleep(.25)
        move(1610, 545)

    if not script.is_set():
        # Capture the real JS error for diagnosis before failing the test.
        tab(700)
        screenshot("console")
        raise RuntimeError("missing navigator language fetch, see console.ppm")

    # Network is the second tab of the default 1920 × 1080 workspace.
    tab(502)
    network = screenshot("network")
    if UI["changed"](elements, network) < 3000:
        raise RuntimeError("inspector did not switch to Network")
    key("f12")


def exercise(qmp, server, serial, model, timeout, reconnect, link_only, capture_config, start_unplugged=False):
    def wait(marker, count=1):
        return UI["wait_for"](serial, timeout, lambda s: s.count(marker) >= count, marker)

    def key(*codes):
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        time.sleep(.145)

    if model == "fallback":
        set_link(qmp, "first", False)
    if start_unplugged:
        set_link(qmp, "primary", False)
    qmp.call("cont")
    label = DEVICES[model][1]
    if label is None:
        boot = wait("network inventory pci_nics=1 interfaces=1 ")
        card = next((line for line in boot.splitlines() if "1022:2000 rev " in line), "")
        if not ("unbound" in card and "no matching driver" in card):
            raise RuntimeError("missing unsupported controller diagnostics: " + card)
        if "driver ethernet bound to" in boot or "ethernet selected=" in boot:
            raise RuntimeError("unsupported controller was selected")
        print(f"{model}: {card}", flush=True)
        return
    selected = f"ethernet selected={label} link="
    boot = wait("network inventory pci_nics=")
    if not any(selected + state in boot for state in ("true", "false")):
        report = [line for line in boot.splitlines() if "ethernet" in line or "igb:" in line]
        raise RuntimeError(f"{label} was not selected: " + " / ".join(report[-4:]))
    initially_up = selected + "true" in boot
    if start_unplugged:
        if initially_up:
            raise RuntimeError("controller reported carrier with the cable removed")
        offline = wait("gui timings backend=gop")
        if (f"eth-{label} 0.0.0.0/32 down" not in offline
                or f"ethernet carrier={label} link=true" in offline
                or f"eth-{label} {LEASE}" in offline or "dhcp bound ok" in offline):
            raise RuntimeError("no valid offline state before cable insertion")
        set_link(qmp, "primary", True)
        boot = wait(f"ethernet carrier={label} link=true")
        print(f"{model}: booted without carrier or lease, cable inserted in desktop", flush=True)
    elif model == "igb" and not initially_up:
        # PF reset can restart the PHY asynchronously during boot.
        boot = wait(f"ethernet carrier={label} link=true")
    elif not initially_up:
        raise RuntimeError("expected initial carrier")
    if model in EXPECTED_INTEL:
        name, identity = EXPECTED_INTEL[model]
        card = next((s for s in boot.splitlines() if f"ethernet PCI {name}" in s), "")
        if identity not in card or not card.endswith(" · active"):
            raise RuntimeError(f"{name} not active: " + card)
    if f"mac={MAC} link={str(initially_up).lower()}" not in boot:
        raise RuntimeError("unexpected hardware address or initial carrier")
    if model == "fallback" and "mac=52:54:00:71:00:02 link=false" not in boot:
        raise RuntimeError("disconnected first controller was not observed")
    wait("gui timings backend=gop")
    wait(f"eth-{label} {LEASE}")
    if not initially_up:
        selected = f"ethernet carrier={label} link="
    selected += "true"
    if reconnect:
        set_link(qmp, "primary", False)
        wait(f"ethernet carrier={label} link=false")
        set_link(qmp, "primary", True)
        wait(f"ethernet carrier={label} link=true", 1 if initially_up else 2)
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
    if server.capture_network:
        if "no secure entropy" in log:
            raise RuntimeError("guest lacks the entropy required by QuickJS")
        capture_inspector(qmp, serial, timeout, key, server.script)
        lang = inspector_language(server.profiles, server.proof)
        print(f"{model}: matching HTTP and navigator language={lang}, Network panel captured")
    key("ctrl", "w")
    wait("desktop job browser exit=0")
    if capture_config:
        # The process can exit before the compositor restores the terminal.
        # Synchronize with the guest clock, even under heavy TCG contention.
        def next_interval():
            offset = len(UI["read_serial"](serial))
            UI["wait_for"](serial, timeout, lambda s: "gui timings backend=gop" in s[offset:],
                           "guest compositor after browser exit")

        def terminal_view():
            path = serial.with_name("ifconfig.ppm").resolve()
            qmp.call("screendump", filename=str(path))
            w, h, rgb = UI["read_ppm"](path)
            return b"".join(rgb[(y * w + w // 3) * 3:(y * w + w * 2 // 3) * 3]
                            for y in range(h * 2 // 5, h * 3 // 5))

        next_interval()
        before = terminal_view()
        for char in "ifconfig":
            key(char)
        key("ret")
        next_interval()
        after = terminal_view()
        if UI["changed"](before, after) < 3000:
            raise RuntimeError("terminal did not show ifconfig output")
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
    if args.capture_network:
        # QuickJS requires a secure seed. No physical device is passed through.
        cmd += ["-device", "virtio-rng-pci"]
    if model == "unbound":
        # Ethernet segment with no host backend. No QEMU userspace gateway.
        return cmd + ["-netdev", "hubport,id=wire,hubid=0",
                      "-device", f"{DEVICES[model][0]},id=primary,netdev=wire,mac={MAC}",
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
    server.profiles = []
    server.script = threading.Event()
    server.capture_network = args.capture_network
    server.payload = (inspector_page(server.proof) if args.capture_network
                      else html_fixture(args.shape, args.kib, server.proof))
    server.received = threading.Event()
    with tempfile.TemporaryDirectory(dir=state) as temp, (state / "qemu.log").open("xb") as err:
        cmd = guest_args(args, model, Path(temp), state)
        with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=err) as proc:
            try:
                qmp = UI["Qmp"](proc.stdout, proc.stdin)
                exercise(qmp, server, state / "serial.log", model, args.timeout,
                         not args.skip_reconnect, args.link_only, args.capture_config, args.start_unplugged)
            finally:
                proc.terminate()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=5)
    if args.min_http_frames or args.http_timing:
        timing = HttpTiming(server.proof) if args.http_timing else None
        with (state / "net.pcap").open("rb") as stream:
            rx, tx = http_frames(stream, server.server_port, timing)
        print(f"{model}: HTTP frames RX={rx}, TX={tx}", flush=True)
        if timing is not None:
            document, gap = timing.intervals_us()
            print(f"{model}: {args.shape} NIC GET to last HTML data={document / 1000:.3f} ms, "
                  f"last HTML data to CSS GET={gap / 1000:.3f} ms", flush=True)
        if min(rx, tx) < args.min_http_frames:
            raise RuntimeError(f"expected at least {args.min_http_frames} HTTP frames in each direction")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--qemu", default=shutil.which("qemu-system-x86_64")
                        or r"C:\Program Files\qemu\qemu-system-x86_64.exe")
    parser.add_argument("--firmware", type=Path, default=ROOT / "target/qemu-firmware")
    parser.add_argument("--efi", type=Path, default=ROOT / "target/x86_64-orbita-uefi/release/orbita-kernel.efi")
    parser.add_argument("--pkg", type=Path, default=ROOT / "target/orbita-pkg.img")
    parser.add_argument("--models", nargs="+", choices=DEVICES,
                        default=[name for name, (_, driver) in DEVICES.items() if driver and name not in ("igb", "82545em")])
    parser.add_argument("--out", type=Path, required=True, help="new directory for serial logs and packet traces")
    parser.add_argument("--accel", default="whpx,kernel-irqchip=off")
    parser.add_argument("--memory", default="512M")
    parser.add_argument("--kib", type=int, default=196)
    parser.add_argument("--shape", choices=("comment", "markup", "space"), default="comment",
                        help="long comment, 1 KiB meta elements, or whitespace before the stylesheet")
    parser.add_argument("--timeout", type=int, default=65)
    parser.add_argument("--skip-reconnect", action="store_true")
    parser.add_argument("--link-only", action="store_true", help="stop after carrier and DHCP checks")
    parser.add_argument("--http-timing", action="store_true",
                        help="split NIC packet times at the final HTML response segment")
    parser.add_argument("--min-http-frames", type=int, default=0,
                        help="require a minimum number of HTTP frames in each direction")
    parser.add_argument("--capture-network", action="store_true",
                        help="open a local QuickJS page and capture the browser's Network panel")
    parser.add_argument("--capture-config", action="store_true",
                        help="capture the guest terminal running ifconfig after the browser exits")
    parser.add_argument("--start-unplugged", action="store_true",
                        help="keep the cable disconnected until the desktop is ready")
    args = parser.parse_args()
    if args.start_unplugged and any(name in args.models for name in ("fallback", "unbound")):
        parser.error("--start-unplugged requires --models with one supported NIC per guest")
    if args.min_http_frames < 0:
        parser.error("--min-http-frames cannot be negative")
    if args.capture_network and (args.http_timing or args.min_http_frames):
        parser.error("--capture-network uses a small page, separate from throughput measurements")
    if ((args.capture_config or args.capture_network or args.min_http_frames or args.http_timing)
            and (args.link_only or "unbound" in args.models)):
        parser.error("timings, frame counts and screenshots require a browser test with a supported NIC")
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
