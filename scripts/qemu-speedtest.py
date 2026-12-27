#!/usr/bin/env python3
"""Measure HTTP throughput in a disposable Orbita test-kit guest on local user networking.

The server deliberately throttles the cancellation test. No timing is inferred
from host time, video frames or GUI refresh rate. Use --phone with a phone EFI.
"""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import re
import runpy
import threading
import time

from gui_fixture import actions, arguments, changed, gui, run

mobile = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
BLOCK = bytes(range(256)) * 64
COUNT = 192
SAMPLE = re.compile(r"speedtest: ticket=(\d+) bytes=(\d+) ms=(\d+) first_ms=(\d+) kbit_s=(\d+)")


def require(value, message):
    if not value:
        raise RuntimeError(message)


class TestServer(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        self.server.paths.append(self.path)
        if self.path == "/redirect":
            self.send_response(302)
            self.send_header("Location", "/chunks")
            self.send_header("Content-Length", "4")
            self.end_headers()
            self.wfile.write(b"next")
            return
        if self.path not in ("/data", "/hold", "/short", "/chunks", "/script"):
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Cache-Control", "max-age=3600")
        if self.path == "/chunks":
            self.send_header("Transfer-Encoding", "chunked")
            self.end_headers()
            for _ in range(8):
                self.wfile.write(b"4000\r\n" + BLOCK + b"\r\n")
            self.wfile.write(b"0\r\n\r\n")
            return
        count = 4 if self.path == "/script" else COUNT
        self.send_header("Content-Length", str(len(BLOCK) * count))
        self.end_headers()
        if self.path == "/short":
            self.wfile.write(BLOCK)
            return
        if self.path == "/hold":
            self.wfile.write(BLOCK * (count // 4))
            self.wfile.flush()
            self.server.waiting.set()
            # A GUI statistics interval is five seconds. Keep sending small
            # blocks while the test waits for the frame and keyboard event,
            # well inside the normal idle timeout of the network stack.
            for _ in range(count - count // 4 - 1):
                if self.server.release.wait(0.5):
                    break
                try:
                    self.wfile.write(BLOCK)
                    self.wfile.flush()
                except (BrokenPipeError, ConnectionResetError):
                    break
            return
        for _ in range(count):
            self.wfile.write(BLOCK)


def test(qmp, out, root, verifier, args, server):
    serial = root / "serial.log"
    key, command, capture, persisted = actions(qmp, out, root, verifier, "speed")
    if args.phone:
        phone = mobile["Phone"](qmp, out, root)
        mobile["developer_page"](phone, enable=True, prefix="speed-")
        phone.tap(175, 298)
        difference = mobile["fraction"]
        area = (10, 132, 460, 553)

        def capture(name):
            phone.settle(2)
            return phone.frame("speed-" + name)
    else:
        gui["wait_ready"](serial, "software", 120)
        key("ctrl", "alt", "t")
        area = (425, 197, 1496, 855)
        difference = changed

    address = f"http://10.0.2.2:{server.server_port}"
    results = []

    def log():
        return serial.read_text(errors="replace")

    def wait_for(check, reason):
        until = time.monotonic() + 120
        while time.monotonic() < until:
            if check():
                return
            time.sleep(0.2)
        raise RuntimeError(reason)

    def verify(path, expected):
        command(f"speedtest {address}/{path}")
        wait_for(lambda: len(SAMPLE.findall(log())) > len(results), "missing completed sample")
        ticket, size, elapsed, first, rate = map(int, SAMPLE.findall(log())[-1])
        require(size == expected, f"guest got {size}, expected {expected}")
        require(0 <= first <= elapsed and elapsed > 0, "invalid clock")
        require(rate == (size * 8 + elapsed // 2) // elapsed, "bit rate is inconsistent")
        require(all(ticket != r["ticket"] for r in results), "repeated result")
        record = dict(ticket=ticket, bytes=size, elapsed_ms=elapsed,
                      first_body_ms=first, kbit_s=rate)
        print(path, record, flush=True)
        results.append(record)
        (out / "samples.json").write_text(json.dumps(results, indent=2) + "\n")
        return capture(path)

    entry = capture("entry")
    data = verify("data", len(BLOCK) * COUNT)
    require(difference(entry, data, area) > 0.001, "missing terminal result")
    command(f"speedtest {address}/hold")
    require(server.waiting.wait(40), "no request to pause")
    try:
        progress = capture("progress")
        require(difference(data, progress, area) > 0.001, "no progress bar")
        require("speedtest: failed" not in log(), "transfer failed before cancellation")
        key("ctrl", "c")
        cancelled = capture("cancel")
        require(difference(progress, cancelled, area) > 0.001, "no cancellation")
    finally:
        server.release.set()
    verify("redirect", len(BLOCK) * 8)
    command(f"speedtest {address}/short")
    wait_for(lambda: "speedtest: failed" in log(), "truncated response did not fail")
    capture("incomplete")
    expected = ["/data", "/hold", "/redirect", "/chunks", "/short"]
    if args.script:
        command(f"fetch measure {address}/script")
        wait_for(lambda: "/script" in server.paths, "no script request")
        gui["wait_for_gui_cycles"](serial, 5)
        command("fetch poll > rate.txt")
        report = persisted("rate.txt").strip().decode()
        match = re.fullmatch(r"HTTP measured bytes=(\d+) ms=(\d+) first_ms=(\d+) kbit_s=(\d+)", report)
        require(match, "unexpected fetch poll result " + report)
        n, elapsed, first, kbps = map(int, match.groups())
        require(n == len(BLOCK) * 4 and 0 <= first <= elapsed and elapsed > 0
                and kbps == (8*n + elapsed//2)//elapsed, "invalid script rate")
        print(report, flush=True)
        command("cat rate.txt")
        capture("script")
        command("fetch cancel")
        expected.append("/script")
    output = log()
    require(server.paths == expected, f"unexpected requests {server.paths}")
    require(len(SAMPLE.findall(output)) == 2, "cancelled or truncated transfer counted as success")
    require(output.count("speedtest: failed") == 1, "wrong error count")
    mobile["verify_boot"](output)
    print("SPEEDTEST_PASS (QEMU local networking)", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--phone", action="store_true", help="use 480x1040 phone firmware")
    parser.add_argument("--script", action="store_true", help="also check fetch measure via redirection")
    args = parser.parse_args()
    with ThreadingHTTPServer(("127.0.0.1", 0), TestServer) as server:
        server.paths = []
        server.waiting = threading.Event()
        server.release = threading.Event()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            run(args, lambda *ctx: test(*ctx, args, server), cpus=3,
                memory_mib=1024, portrait=args.phone, network=True)
        finally:
            server.release.set()
            server.shutdown()
