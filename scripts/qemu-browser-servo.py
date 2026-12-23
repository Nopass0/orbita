#!/usr/bin/env python3
"""Open a local HTTP document, external CSS and JS in the guest Servo renderer.

The guest must have an installed profile or use a test package image with
/pkg/servo.tgz and --servo-fixture. QEMU user networking forwards 10.0.2.2
to the loopback server. Neither HTML rendering nor JS runs on the host.
"""
import argparse
import http.server
from pathlib import Path
import runpy
import subprocess
import threading
import time

ui = runpy.run_path(str(Path(__file__).with_name("qemu-workspaces.py")))
KEYS = {**ui["KEYS"], "-": ("minus",), ":": ("shift", "semicolon")}
FILES = {"/servo.html": "text/html", "/servo.css": "text/css",
         "/servo.js": "application/javascript"}


class Site(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path not in FILES:
            return self.send_error(404)
        self.server.paths.add(self.path)
        data = (Path(__file__).parent / "fixtures" / "servo" / self.path[1:]).read_bytes()
        self.send_response(200)
        self.send_header("Content-Type", FILES[self.path] + "; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def exercise(qmp, server, args):
    def keys(*codes):
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        time.sleep(.13)

    def wait(marker, timeout=45):
        log = ui["wait_for"](args.serial, timeout, lambda text: marker in text, marker)
        assert log.count("UEFI entry reached") == 1
        ui["media"]["parallel"]["helpers"]["check_panic"](log)
        assert "exit=139" not in log

    wait("gui timings backend=gop")
    keys("ctrl", "alt", "t")
    wait("desktop: workspace terminal pid=")
    time.sleep(1)
    prefix = "--servo-fixture " if args.servo_fixture else "servo:"
    url = f"http://10.0.2.2:{server.server_port}/servo.html"
    for char in "bg browser " + prefix + url:
        keys(*KEYS.get(char, (char,)))
    keys("ret")
    wait("desktop: workspace browser pid=")
    path = (args.output / "servo.ppm").resolve()
    deadline = time.monotonic() + 155
    next_probe = time.monotonic() + 12
    while True:
        log = ui["read_serial"](args.serial)
        ui["media"]["parallel"]["helpers"]["check_panic"](log)
        assert "desktop job browser exit=" not in log, log[-1200:]
        # The renderer can spend time starting before the first request.
        # Keep one diagnostic frame, without writing a 6 MiB dump each second.
        now = time.monotonic()
        if not set(FILES) <= server.paths and now < min(next_probe, deadline):
            time.sleep(.5)
            continue
        qmp.call("screendump", filename=str(path))
        next_probe = time.monotonic() + 15
        w, h, rgb = ui["read_ppm"](path)
        assert (w, h) == (1920, 1080)
        # External CSS paints the background and the card. The output switches
        # from orange to green exclusively in the external JS load handler.
        colors = {s: rgb.count(bytes.fromhex(s)) for s in ("101c34", "1b3154", "50bd79")}
        if set(FILES) <= server.paths and min(colors.values()) > 1000:
            print("Servo UI received HTML, CSS, JS and painted the JS result", colors, flush=True)
            break
        assert time.monotonic() < deadline, (server.paths, colors, log[-1200:])
        time.sleep(1)
    keys("ctrl", "w")
    wait("desktop job browser exit=0")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--servo-fixture", action="store_true")
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    args.output.mkdir(exist_ok=True, parents=True)
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site) as server:
        server.paths = set()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            with subprocess.Popen([*args.qemu, "-qmp", "stdio"],
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
                try:
                    exercise(ui["Qmp"](proc.stdout, proc.stdin), server, args)
                finally:
                    proc.terminate()
        finally:
            server.shutdown()


if __name__ == "__main__":
    main()
