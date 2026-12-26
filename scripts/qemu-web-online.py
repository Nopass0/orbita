#!/usr/bin/env python3
"""Exercise real HTTPS origins in Orbita's browser. No fixture, seed or host HTTP client.

The default gate checks a public PyPI page, including the CSS, JS and images
received by the guest. It does NOT claim JavaScript ran just because it arrived.
Build the instrumented guest with --build, or supply its path via --efi.
"""
import ipaddress
import json
import os
from pathlib import Path
import re
import runpy
import socket
import ssl
import subprocess
import tempfile
import time
from urllib.parse import urlsplit

from gui_fixture import actions, arguments, gui, run
from web_timings import REPLY, summary

PYPI = "https://pypi.org/project/requests/"
PUBLIC = ("pypi-camo.freetls.fastly.net", "cdn.jsdelivr.net", "analytics.python.org",
          "donate.python.org", "media.ethicalads.io", "files.pythonhosted.org")


def domain(name):
    if (not name or len(name) > 253 or name.endswith((".localhost", ".local", ".test"))
            or "." not in name or not name.split(".")[-1].isalpha()
            or not all(re.fullmatch(r"(?!-)[a-z0-9-]{1,63}(?<!-)", label)
                       for label in name.split("."))):
        raise ValueError("a public DNS name is required")
    return name


def build(args, target, host):
    """Direct Internet by default. Optionally respect an explicit HTTP CONNECT proxy."""
    env = os.environ.copy()
    features = ["phone"] if args.phone else []
    if args.proxy:
        proxy = urlsplit(env.get("HTTPS_PROXY", ""))
        if (proxy.scheme != "http" or not proxy.hostname or proxy.username is not None
                or proxy.password is not None or proxy.path not in ("", "/")
                or proxy.query or proxy.fragment):
            raise ValueError("set HTTPS_PROXY to an unauthenticated HTTP CONNECT endpoint")
        address = ipaddress.IPv4Address(socket.gethostbyname(proxy.hostname))
        if address.is_loopback:
            address = ipaddress.IPv4Address("10.0.2.2")  # slirp's alias for the host loopback
        der = target / "proxy.der"
        der.write_bytes(ssl.PEM_cert_to_DER_cert(args.ca.read_text().strip()) if args.ca else b"")
        names = [host, *args.domain]
        if args.url == PYPI:
            names.extend(PUBLIC)
        env.update(ORBITA_HTTPS_PROXY_ADDR=f"{address}:{proxy.port or 80}",
                   ORBITA_HTTPS_PROXY_HOSTS=",".join(map(domain, names)),
                   ORBITA_HTTPS_PROXY_DER=str(der.resolve()))
        features.append("web-online-proxy")
    else:
        features.append("web-online-trace")
    subprocess.run(["cargo", "kernel", "--locked", "--target-dir", str(target),
                    "--features", ",".join(features)], env=env, check=True)
    return target / "x86_64-orbita-uefi/release/orbita-kernel.efi"


def open_browser(qmp, out, root, verifier, phone):
    log = root / "serial.log"
    key, command, capture, _ = actions(qmp, out, root, verifier, "online")
    if phone:
        module = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
        handset = module["Phone"](qmp, out, root)
        handset.tap(78, 360)
        handset.settle(2)
        handset.move(24, 18)
        handset.frame("online-home")
    else:
        gui["wait_ready"](log, "software", 100)
        gui["wait_for_gui_cycles"](log, 1)
        key("ctrl", "alt", "t")
        gui["wait_for_gui_cycles"](log, 2)
        command("open browser")
        capture("home")
    key("ctrl", "l")
    gui["wait_for_gui_cycles"](log, 1)
    return key


def visit(qmp, out, root, verifier, args, host):
    serial = root / "serial.log"
    key = open_browser(qmp, out, root, verifier, args.phone)
    for c in args.url:
        key(*{".": ("dot",), "-": ("minus",), "/": ("slash",),
              ":": ("shift", "semicolon"), "_": ("shift", "minus")}.get(c, (c,)))
    start = time.monotonic()
    key("ret")
    events = []
    first_style = None
    next_paint = .3
    previous = 0
    shots = iter([1, 4, 10, 20, 40, 80, 120])
    next_shot = next(shots)
    while True:
        elapsed = time.monotonic() - start
        log = serial.read_text(errors="replace")
        if "PANIC:" in log or "Exception Type" in log:
            raise RuntimeError("guest stopped during navigation")
        if log.count("UEFI entry reached") != 1:
            raise RuntimeError("guest restarted during navigation")
        lines = [line for line in log.splitlines() if "web-online: " in line]
        if len(lines) > previous:
            for line in lines[previous:]:
                print(f"{elapsed:.2f}s {line}", flush=True)
                events.append([round(elapsed, 3), line])
            previous = len(lines)
        if args.url == PYPI and first_style is None and elapsed >= next_paint:
            # Classify only a large patch of PyPI's real project masthead,
            # not the browser's own loading indicator. Bound disk overhead
            # to a single overwritten screenshot while waiting for paint.
            probe = out / "online-probe.ppm"
            qmp.call("screendump", filename=str(probe))
            _, _, pixels = gui["read_ppm"](probe)
            if pixels.count(bytes([0, 109, 173])) >= 6000:
                first_style = round(time.monotonic() - start, 3)
                probe.replace(out / "online-first-style.ppm")
                print(f"PyPI masthead visible by {first_style}s", flush=True)
            next_paint = time.monotonic() - start + (.5 if args.phone else .85)
        if elapsed >= next_shot:
            qmp.call("screendump", filename=str(out / f"online-{next_shot:03d}.ppm"))
            next_shot = next(shots, float("inf"))
        if elapsed >= args.seconds:
            break
        time.sleep(.2)
    final = out / "online-page.ppm"
    qmp.call("screendump", filename=str(final))
    replies = [(int(ticket), int(status), int(size), name, mime)
               for ticket, status, size, name, mime in REPLY.findall(log)]
    report = summary(log)
    report.update(host=host, phone=args.phone, events=events, responses=replies,
                  masthead_visible_by_s=first_style, observed_s=round(elapsed, 3))
    (out / "network.json").write_text(json.dumps(
        report,
        ensure_ascii=False, indent=2), encoding="utf-8")
    ok = [(name, mime) for _, status, size, name, mime in replies if 200 <= status < 300 and size]
    if (host, "text/html") not in ok:
        raise RuntimeError(f"no successful HTML from {host}, inspect the guest screen and log")
    print(f"BROWSER_ONLINE_HTML_PASS {host}", flush=True)
    for ticket, item in report["requests"].items():
        if "effective_mbit_s" in item:
            print(f"#{ticket} {item['mime']} {item['transfer_bytes']} B "
                  f"in {item['end_to_end_ms']} ms ({item['effective_mbit_s']} Mbit/s)", flush=True)
    print(f"Received {report['success']} / {report['observed']}, failures {report['failed']}",
          flush=True)
    if args.url == PYPI:
        _, _, data = gui["read_ppm"](final)
        missing = [kind for kind in ("text/css", "javascript", "image/")
                   if not any(kind in mime for _, mime in ok)]
        if data.count(bytes([0, 109, 173])) < 6000:
            missing.append("rendered PyPI masthead")
        if missing:
            raise RuntimeError("missing " + ", ".join(missing))
        print("BROWSER_ONLINE_PYPI_RESOURCES_PASS", flush=True)


def main():
    p = arguments(__doc__)
    p.add_argument("--phone", action="store_true")
    p.add_argument("--build", action="store_true", help="build a disposable instrumented guest")
    p.add_argument("--proxy", action="store_true", help="build with the HTTPS_PROXY endpoint")
    p.add_argument("--ca", type=Path, help="additional PEM issuer only for this temporary proxy guest")
    p.add_argument("--domain", action="append", default=[], help="additional public proxy destination")
    p.add_argument("--seconds", type=int, default=90)
    p.add_argument("--url", default=PYPI)
    args = p.parse_args()
    if (args.proxy and not args.build) or ((args.ca or args.domain) and not args.proxy):
        p.error("--proxy requires --build and --ca/--domain require --proxy")
    if not re.fullmatch(r"https://[a-z0-9.-]+(?:/[a-z0-9./_-]*)?", args.url) or len(args.url) > 150:
        p.error("use a short, lowercase public HTTPS URL without credentials or query")
    host = domain(urlsplit(args.url).hostname)
    if not 1 <= args.seconds <= 600:
        p.error("choose 1..600 seconds")
    with tempfile.TemporaryDirectory(prefix="orbita-online-") as work:
        if args.build:
            args.efi = build(args, Path(work), host)
        run(args, lambda *params: visit(*params, args, host), network=True, portrait=args.phone)


if __name__ == "__main__":
    main()
