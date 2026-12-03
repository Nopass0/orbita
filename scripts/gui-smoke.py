#!/usr/bin/env python3
"""Exercise visible Orbita UI on a QEMU VM and optionally capture a terminal frame."""

import argparse
import json
from pathlib import Path
import re
import socket
import subprocess
import time


class Qmp:
    def __init__(self, reader, writer):
        self.reader = reader
        self.writer = writer
        if "QMP" not in self.read():
            raise RuntimeError("QEMU did not send a QMP greeting")
        self.sequence = 0
        self.call("qmp_capabilities")

    def read(self):
        line = self.reader.readline()
        if not line:
            raise RuntimeError("QMP closed the connection")
        return json.loads(line)

    def call(self, name, **args):
        self.sequence += 1
        self.writer.write(json.dumps(
            {"execute": name, "arguments": args, "id": self.sequence}
        ).encode() + b"\n")
        self.writer.flush()
        while True:
            response = self.read()
            if response.get("id") == self.sequence:
                if "error" in response:
                    raise RuntimeError(f"{name}: {response['error']}")
                return response["return"]

def read_ppm(path):
    data = Path(path).read_bytes()
    # Consume only the header separator. A valid first pixel may contain whitespace bytes.
    header = re.match(rb"P6\s+(?:#[^\n]*\n\s*)*(\d+)\s+(\d+)\s+255(?:\r\n|\s)", data)
    if not header:
        raise ValueError(f"invalid PPM header: {path}")
    width, height = map(int, header.groups())
    rgb = data[header.end():]
    if len(rgb) != width * height * 3:
        raise ValueError(f"incomplete PPM image: {path}")
    return width, height, rgb


def sample_diff(before, after):
    width, height, a = before
    if after[:2] != (width, height):
        raise ValueError("display resized during the launcher scenario")
    b = after[2]
    changed = samples = 0
    # Leave the clock/top bar, dock, and the cursor at center out of the comparison.
    for y in range(height // 14, height * 5 // 14, 5):
        for x in range(width * 13 // 40, width * 27 // 40, 5):
            i = (y * width + x) * 3
            changed += sum(abs(a[i + k] - b[i + k]) for k in range(3)) >= 45
            samples += 1
    if not samples:
        raise ValueError("display too small to sample")
    return changed / samples


def wait_ready(path, backend, timeout):
    marker = "gui first frame (software)" if backend == "software" else "gui first frame on GPU"
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if path.exists():
            data = path.read_text(errors="replace")
            if marker in data:
                return
            if "PANIC:" in data or "Exception Type" in data:
                raise RuntimeError("the guest stopped before producing its first GUI frame")
        time.sleep(0.20)
    raise TimeoutError(f"the guest did not reach {marker!r}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    transport = parser.add_mutually_exclusive_group(required=True)
    transport.add_argument("--qmp", type=Path, help="local QMP Unix socket")
    transport.add_argument("--qemu", nargs=argparse.REMAINDER,
                           help="QEMU executable and arguments; adds -qmp stdio")
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--backend", choices=("software", "virgl"), default="software")
    parser.add_argument("--timeout", type=float, default=90.0)
    parser.add_argument("--capture-terminal", action="store_true",
                        help="open the terminal with Ctrl+Alt+T and capture it")
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    process = connection = stream = None
    try:
        if args.qemu is not None:
            if not args.qemu:
                parser.error("--qemu requires an executable and its arguments")
            process = subprocess.Popen(
                [*args.qemu, "-qmp", "stdio"],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            )
            qmp = Qmp(process.stdout, process.stdin)
        else:
            connection = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            connection.settimeout(15)
            connection.connect(str(args.qmp))
            stream = connection.makefile("rwb")
            qmp = Qmp(stream, stream)
        wait_ready(args.serial, args.backend, args.timeout)
        def capture(name):
            path = (args.output / f"{name}.ppm").resolve()
            qmp.call("screendump", filename=str(path))
            return read_ppm(path)

        def send(*names):
            qmp.call("send-key", keys=[{"type": "qcode", "data": name} for name in names],
                     **{"hold-time": 110})

        def observe(base, test, label, timeout=20):
            start = time.monotonic()
            while time.monotonic() - start < timeout:
                delta = sample_diff(base, capture(label))
                if test(delta):
                    return delta, time.monotonic() - start
                time.sleep(0.24)
            raise TimeoutError(f"{label}: observed no expected visual transition")

        time.sleep(1.6)
        baseline = capture("desktop")
        send("meta_l")
        opened, open_s = observe(baseline, lambda d: d >= 0.12, "launcher")
        time.sleep(0.5)
        capture("launcher")
        send("esc")
        closed, close_s = observe(baseline, lambda d: d <= max(0.05, opened * 0.48), "closed")
        result = {
            "backend": args.backend,
            "resolution": list(baseline[:2]),
            "opened_pixel_delta": round(opened, 4),
            "closed_pixel_delta": round(closed, 4),
            "open_observed_seconds": round(open_s, 3),
            "close_observed_seconds": round(close_s, 3),
        }
        if args.capture_terminal:
            # Let the close animation settle before using the desktop as the
            # base for a second, independent keyboard-driven transition.
            time.sleep(0.5)
            terminal_base = capture("desktop")
            send("ctrl", "alt", "t")
            changed, duration = observe(terminal_base, lambda d: d >= 0.04, "terminal", timeout=30)
            time.sleep(0.5)
            capture("terminal")
            result["terminal_pixel_delta"] = round(changed, 4)
            result["terminal_observed_seconds"] = round(duration, 3)
        (args.output / "result.json").write_text(json.dumps(result, indent=2) + "\n")
        print(json.dumps(result))
    finally:
        if process is not None:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
        if stream is not None:
            stream.close()
        if connection is not None:
            connection.close()


if __name__ == "__main__":
    main()
