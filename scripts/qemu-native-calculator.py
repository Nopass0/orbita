#!/usr/bin/env python3
"""Drive the native calculator window through QMP and verify serial markers."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time


class Qmp:
    """Minimal QMP client compatible with the one in scripts/gui-smoke.py."""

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
    """Read a binary PPM and return (width, height, rgb)."""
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


def read_serial(path):
    try:
        return path.read_text(errors="replace")
    except FileNotFoundError:
        return ""


def check_panic(log):
    if "PANIC:" in log or "Orbita OS panic" in log or "Exception Type" in log:
        raise RuntimeError("guest stopped with a panic/fault")


def wait_for(path, timeout, predicate, description):
    """Poll the serial log until predicate(log) is truthy; fail fast on panic."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        log = read_serial(path)
        check_panic(log)
        if predicate(log):
            return log
        time.sleep(0.20)
    raise TimeoutError(f"timed out waiting for {description}")


LABEL_MARKER = "desktop: label updated "

# Button layout of the native calculator view (1920x1080 desktop):
# window x=720,y=290 size 360x420; titlebar 46 -> body y=336;
# content = body.inset(20) -> x=740,y=356,w=320,h=334;
# header stack: subtitle 14 + 8 + expression 20 + 8 + result 40 + 8 +
# status 14 + 8 = 120, so the grid starts at y=476.
# 6 rows x 4 columns: cell 75.5 wide (gap 6), 28 high (gap 8).
ROW_COL = {
    "clear": (0, 0), "backspace": (0, 1), "open": (0, 2), "close": (0, 3),
    "7": (1, 0), "8": (1, 1), "9": (1, 2), "divide": (1, 3),
    "4": (2, 0), "5": (2, 1), "6": (2, 2), "multiply": (2, 3),
    "1": (3, 0), "2": (3, 1), "3": (3, 2), "subtract": (3, 3),
    "0": (4, 0), "comma": (4, 1), "point": (4, 2), "add": (4, 3),
    "older": (5, 0), "newer": (5, 1), "copy": (5, 2), "submit": (5, 3),
}


def button_center(name):
    row, col = ROW_COL[name]
    x = 740 + col * (75.5 + 6) + 75.5 / 2
    y = 476 + row * (28 + 8) + 14
    return x, y


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True,
                        help="guest serial log path")
    parser.add_argument("--output", type=Path, required=True,
                        help="directory for screendumps")
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True,
                        help="QEMU executable and arguments; adds -qmp stdio")
    parser.add_argument("--timeout", type=float, default=120.0,
                        help="seconds to wait for the native calculator window")
    args = parser.parse_args()
    if not args.qemu:
        parser.error("--qemu requires an executable and its arguments")
    args.output.mkdir(parents=True, exist_ok=True)
    serial = args.serial

    process = None
    try:
        process = subprocess.Popen(
            [*args.qemu, "-qmp", "stdio"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
        )
        qmp = Qmp(process.stdout, process.stdin)

        def capture(name):
            path = (args.output / f"{name}.ppm").resolve()
            if path.exists():
                path.unlink()
            names = [str(path)]
            try:
                rel = os.path.relpath(path, Path.cwd())
            except ValueError:
                rel = None
            if rel and rel not in names:
                names.append(rel)
            last_error = None
            for candidate in names:
                try:
                    qmp.call("screendump", filename=candidate)
                    break
                except RuntimeError as error:
                    last_error = error
            else:
                raise last_error
            if not path.exists():
                raise RuntimeError(f"screendump did not create {path}")
            return read_ppm(path)

        def wait_gui_cycles(count=1, timeout=20.0):
            """Wait for completed guest frames so TCG consumes every pointer edge."""
            marker = "gui stats updates_per_s="
            start = read_serial(serial).count(marker)
            deadline = time.monotonic() + timeout
            while time.monotonic() < deadline:
                log = read_serial(serial)
                check_panic(log)
                if log.count(marker) >= start + count:
                    return
                time.sleep(0.10)
            raise TimeoutError("guest did not complete a frame after pointer input")

        def click(x, y):
            """Click absolute coordinates on the 1920x1080 virtio-tablet display."""
            qmp.call("input-send-event", events=[
                {"type": "abs", "data": {
                    "axis": axis, "value": round(value * 32767 / length)}}
                for axis, value, length in (("x", x, 1920), ("y", y, 1080))
            ])
            wait_gui_cycles()
            for down in (True, False):
                qmp.call("input-send-event", events=[
                    {"type": "btn", "data": {"down": down, "button": "left"}}
                ])
                wait_gui_cycles()

        def label_count(log):
            return log.count(LABEL_MARKER)

        def wait_new_label(previous, action, timeout=30.0):
            deadline = time.monotonic() + timeout
            while time.monotonic() < deadline:
                log = read_serial(serial)
                check_panic(log)
                if label_count(log) > previous:
                    return log
                time.sleep(0.15)
            raise TimeoutError(f"no label update after clicking {action}")

        log = wait_for(
            serial, args.timeout,
            lambda text: ("desktop: native window opened" in text and
                          ("native calculator smoke" in text or
                           "calculator started" in text) and
                          "desktop: label updated status " in text),
            "native calculator window, initial labels and smoke markers",
        )

        # Let the first native window frame settle before taking the baseline.
        time.sleep(1.0)
        before = capture("calculator-before")
        if before[:2] != (1920, 1080):
            raise RuntimeError(
                f"unexpected display resolution {before[0]}x{before[1]}, "
                "calculator click coordinates require 1920x1080")

        expression = [
            "open", "3", "add", "4", "close", "multiply", "2", "submit",
        ]
        for name in expression:
            previous = label_count(read_serial(serial))
            x, y = button_center(name)
            click(x, y)
            wait_new_label(previous, name)

        log = read_serial(serial)
        check_panic(log)
        if "desktop: label updated result 14" not in log:
            raise AssertionError(
                "calculator did not log 'desktop: label updated result 14'")

        # Capture the evaluated state with the history counter incremented.
        time.sleep(0.4)
        capture("calculator-result")

        clear_offset = len(serial.read_text(errors="replace"))
        previous = label_count(read_serial(serial))
        x, y = button_center("clear")
        click(x, y)
        wait_new_label(previous, "clear")
        clear_log = serial.read_text(errors="replace")[clear_offset:]
        check_panic(clear_log)
        clear_updates = [
            line for line in clear_log.splitlines()
            if LABEL_MARKER in line and
            any(f"{LABEL_MARKER}{key}" in line
                for key in ("expression", "result", "status"))
        ]
        if not clear_updates:
            raise AssertionError(
                "clear did not log an expression/result/status update")

        # Mixed decimal separators must remain exact through the view layer.
        decimal_expression = [
            "0", "comma", "1", "add", "0", "point", "2", "submit",
        ]
        for name in decimal_expression:
            previous = label_count(read_serial(serial))
            x, y = button_center(name)
            click(x, y)
            wait_new_label(previous, name)
        log = read_serial(serial)
        check_panic(log)
        if "desktop: label updated result 0.3" not in log:
            raise AssertionError(
                "calculator did not log 'desktop: label updated result 0.3'")
        time.sleep(0.4)
        capture("calculator-decimal")

        copy_offset = len(serial.read_text(errors="replace"))
        previous = label_count(read_serial(serial))
        x, y = button_center("copy")
        click(x, y)
        wait_new_label(previous, "copy")
        copy_log = serial.read_text(errors="replace")[copy_offset:]
        check_panic(copy_log)
        if "скопировано: 0.3" not in copy_log:
            raise AssertionError(
                "copy did not log the exact decimal payload in the status line")

        # Give the guest a moment to present the final copied state.
        time.sleep(0.5)
        after = capture("calculator")
        if after[:2] != (1920, 1080):
            raise RuntimeError(
                f"unexpected post-resolution {after[0]}x{after[1]}")

        result = {
            "status": "native calculator smoke passed",
            "resolution": list(before[:2]),
            "result_marker": "desktop: label updated result 14",
            "decimal_marker": "desktop: label updated result 0.3",
            "copy_marker": "скопировано: 0.3",
            "clear_updates": clear_updates,
            "screenshots": [
                str((args.output / "calculator-before.ppm").resolve()),
                str((args.output / "calculator-result.ppm").resolve()),
                str((args.output / "calculator-decimal.ppm").resolve()),
                str((args.output / "calculator.ppm").resolve()),
            ],
        }
        (args.output / "calculator-result.json").write_text(
            json.dumps(result, indent=2) + "\n")
        print("native calculator smoke passed")
        print(json.dumps(result))
        return 0
    except Exception as error:
        print(f"native calculator smoke failed: {error}", file=sys.stderr)
        try:
            tail = read_serial(serial).splitlines()[-80:]
            print("--- serial tail ---", file=sys.stderr)
            print("\n".join(tail), file=sys.stderr)
        except Exception:
            pass
        return 1
    finally:
        if process is not None:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
            for pipe in (process.stdin, process.stdout):
                if pipe is not None:
                    try:
                        pipe.close()
                    except Exception:
                        pass


if __name__ == "__main__":
    sys.exit(main())
