#!/usr/bin/env python3
"""Measure a known-size HTTP document through the guest browser and real NIC."""
import argparse
import http.server
from pathlib import Path
import re
import runpy
import statistics
import subprocess
import threading


def document(index):
    """Include a unique, executable end marker beyond the first megabyte."""
    start = b'<!doctype html><meta charset="utf-8"><title>Stream test</title><!--'
    end = f'--><script>console.log("stream-finished-{index}")</script>'.encode()
    return start + b"." * (1024 * 1024 + index - len(start) - len(end)) + end


def timings(log, count):
    """Require the status, decoded length and script marker in each guest process."""
    rows = []
    for index, block in enumerate(log.split("desktop job browser exit=0")[:-1], 1):
        matches = re.findall(r"GET\s+200\s+(\d+) ms\s+(\d+) B\s+document\b", block)
        assert len(matches) == 1, (index, matches)
        ms, length = map(int, matches[0])
        assert length == len(document(index)), (index, length)
        messages = re.findall(r"\blog\s+stream-finished-(\d+)\s*$", block, re.MULTILINE)
        assert messages == [str(index)], f"missing or repeated script output {index}"
        rows.append(ms)
    assert len(rows) == count, rows
    return rows


class Site(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path not in self.server.files:
            self.send_error(404)
            return
        body = self.server.files[self.path]
        self.server.requests.append(self.path)
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--count", type=int, choices=range(1, 9), default=3)
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    if not args.qemu:
        parser.error("--qemu requires a complete guest command")
    args.output.mkdir(exist_ok=True, parents=True)
    web = runpy.run_path(str(Path(__file__).with_name("qemu-browser-web.py")))
    ui = web["ui"]
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site) as server:
        server.files = {f"/{i}": document(i) for i in range(1, args.count + 1)}
        server.requests = []
        for path in server.files:
            web["SITES"][path] = f"http://10.0.2.2:{server.server_port}{path}"
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            priority = getattr(subprocess, "BELOW_NORMAL_PRIORITY_CLASS", 0)
            with subprocess.Popen([*args.qemu, "-qmp", "stdio"], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, creationflags=priority) as guest:
                try:
                    web["exercise"](ui["Qmp"](guest.stdout, guest.stdin), args.serial,
                                    args.output, list(server.files), False, True)
                finally:
                    if guest.poll() is None:
                        guest.terminate()
        finally:
            server.shutdown()
            thread.join()
    assert server.requests == list(server.files), server.requests
    log = ui["read_serial"](args.serial)
    rows = timings(log, args.count)
    print(f"HTTP document 1 MiB + index, guest times {rows} ms, median {statistics.median(rows)} ms")


if __name__ == "__main__":
    main()
