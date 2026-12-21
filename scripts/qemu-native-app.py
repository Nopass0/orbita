#!/usr/bin/env python3
"""Drive the native about/monitor/files windows through QMP and verify serial markers."""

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
        return path.read_text(encoding="utf-8", errors="replace")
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

# Native window layout on the 1920x1080 desktop:
# window x=720,y=290 size 360x420; titlebar 46 -> body y=336;
# NativeView content = body.inset(20) -> x=740,y=356,w=320,h=334.
CONTENT_X = 740.0
CONTENT_Y = 356.0
CONTENT_W = 320.0
COL_GAP = 6.0


def column_center(col, cols, width=None):
    """Center x of a column in a row of `cols` equal buttons with gap 6."""
    button_w = width if width is not None else (CONTENT_W - COL_GAP * (cols - 1)) / cols
    return CONTENT_X + col * (button_w + COL_GAP) + button_w / 2


def row_center(y0, height):
    return y0 + height / 2


def file_entry(log, name):
    """Apply differential label updates, then locate a visible file or directory."""
    slots = {}
    for line in log.splitlines():
        match = re.fullmatch(r"desktop: label updated entry([0-7]) (.*)", line.strip())
        if match:
            slots[int(match[1])] = match[2]
    for index, value in slots.items():
        if value == name:
            return column_center(index % 2, 2), row_center(492.0 + 32.0 * (index // 2), 24.0)
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", choices=("about", "monitor", "files", "settings", "images"),
                        required=True, help="native app smoke scenario")
    parser.add_argument("--serial", type=Path, required=True,
                        help="guest serial log path")
    parser.add_argument("--output", type=Path, required=True,
                        help="directory for screendumps")
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True,
                        help="QEMU executable and arguments; adds -qmp stdio")
    parser.add_argument("--timeout", type=float, default=150.0,
                        help="seconds to wait for the native window startup")
    args = parser.parse_args()
    if not args.qemu:
        parser.error("--qemu requires an executable and its arguments")
    args.output.mkdir(parents=True, exist_ok=True)
    serial = args.serial
    app = args.app
    screenshots = []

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
            width, height, _ = read_ppm(path)
            if (width, height) != (1920, 1080):
                raise RuntimeError(
                    f"unexpected display resolution {width}x{height} in {name}, "
                    "click coordinates require 1920x1080")
            screenshots.append(str(path))
            return width, height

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

        def log_tail(offset):
            return read_serial(serial)[offset:]

        def wait_new_line(offset, matcher, description, timeout=30.0):
            """Wait for a line after `offset` matching `matcher`; returns the line."""
            deadline = time.monotonic() + timeout
            while time.monotonic() < deadline:
                log = read_serial(serial)
                check_panic(log)
                for line in log[offset:].splitlines():
                    if matcher(line.strip()):
                        return line.strip()
                time.sleep(0.15)
            raise TimeoutError(
                f"timed out waiting for {description} in new serial output")

        def click_and_wait(x, y, matcher, description, timeout=30.0):
            offset = len(read_serial(serial))
            click(x, y)
            return wait_new_line(offset, matcher, description, timeout)

        def is_line(text):
            return lambda line: line == text

        if app == "about":
            wait_for(
                serial, args.timeout,
                lambda text: ("Orbita OS: native about smoke" in text and
                              "desktop: native window opened" in text and
                              "desktop: label updated status " in text),
                "native about window, initial labels and smoke markers",
            )
            time.sleep(1.0)
            capture("about-before")

            row_y = row_center(632.0, 30.0)  # 647
            refresh_x = column_center(0, 2)  # 818.5
            save_x = column_center(1, 2)     # 981.5

            line = click_and_wait(
                refresh_x, row_y,
                lambda line: line.startswith("desktop: label updated status Обновлено ·"),
                "status 'Обновлено' after pressing key-refresh")
            if not line:
                raise AssertionError("refresh did not produce a status update")

            line = click_and_wait(
                save_x, row_y,
                is_line("desktop: label updated status Отчёт сохранён · /home/about-info.txt"),
                "status 'Отчёт сохранён' after pressing key-save")
            if not line:
                raise AssertionError("save did not produce a status update")

            time.sleep(0.4)
            capture("about")

        elif app == "monitor":
            wait_for(
                serial, args.timeout,
                lambda text: ("Orbita OS: native monitor smoke" in text and
                              "desktop: native window opened" in text and
                              "desktop: label updated updates Обновлений · 0" in text),
                "native monitor window, initial labels and smoke markers",
            )
            wait_for(
                serial, 30.0,
                lambda text: "desktop: label updated updates Обновлений · 1" in text,
                "monitor updates counter reaching 1",
            )
            time.sleep(1.0)
            capture("monitor-before")

            row_y = row_center(606.0, 30.0)  # 621
            refresh_x = column_center(0, 3)  # 791.33
            toggle_x = column_center(1, 3)   # 900.0
            save_x = column_center(2, 3)     # 1008.67

            offset = len(read_serial(serial))
            click(toggle_x, row_y)
            wait_new_line(offset, is_line("desktop: label updated key-toggle Старт"),
                          "key-toggle 'Старт' after pausing")
            wait_new_line(offset, lambda line: line.startswith("desktop: label updated status Пауза"),
                          "status 'Пауза' after pausing")
            time.sleep(0.4)
            capture("monitor-paused")

            click_and_wait(
                toggle_x, row_y,
                is_line("desktop: label updated key-toggle Пауза"),
                "key-toggle 'Пауза' after resuming")

            click_and_wait(
                refresh_x, row_y,
                lambda line: line.startswith("desktop: label updated status Обновлено вручную ·"),
                "status 'Обновлено вручную' after key-refresh")

            click_and_wait(
                save_x, row_y,
                is_line("desktop: label updated status Отчёт сохранён · /home/monitor-report.txt"),
                "status 'Отчёт сохранён' after key-save")

            time.sleep(0.4)
            capture("monitor")

        elif app == "files":
            wait_for(
                serial, args.timeout,
                lambda text: ("Orbita OS: native files smoke" in text and
                              "desktop: native window opened" in text and
                              "desktop: label updated path Путь · /" in text and
                              "desktop: label updated page 1 / " in text and
                              file_entry(text, "home/") is not None),
                "native files window, paged root listing and smoke markers",
            )
            time.sleep(1.0)
            capture("files-before")
            nav_y = row_center(620.0, 28.0)
            pages_y = row_center(656.0, 24.0)

            # A clean boot seeds fourteen root entries. The second page must
            # expose the remaining files and the first must be restorable.
            click_and_wait(
                column_center(2, 3), pages_y,
                lambda line: line.startswith(LABEL_MARKER + "page 2 / "),
                "second page of root directory")
            wait_for(serial, 20, lambda log: file_entry(log, "readme.txt") is not None,
                     "readme.txt beyond the first eight slots")
            capture("files-page-two")
            click_and_wait(
                column_center(0, 3), pages_y,
                lambda line: line.startswith(LABEL_MARKER + "page 1 / "),
                "return to first page")

            def entry(name):
                log = wait_for(serial, 20, lambda text: file_entry(text, name) is not None,
                               f"visible entry {name}")
                return file_entry(log, name)

            click_and_wait(
                *entry("home/"), is_line(LABEL_MARKER + "path Путь · /home"),
                "path /home after opening home/")
            time.sleep(0.4)
            capture("files-home")

            # /home also holds user/. Never treat an arbitrary first row as a file.
            click_and_wait(
                *entry("hello-note.txt"),
                is_line(LABEL_MARKER + "preview written by native app hello"),
                "exact preview of /home/hello-note.txt")
            click_and_wait(
                column_center(1, 4), nav_y,
                is_line(LABEL_MARKER + "path Путь · /"),
                "root path after pressing key-up")
            click_and_wait(
                column_center(3, 4), nav_y,
                lambda line: line.startswith(LABEL_MARKER + "status Обновлено · "),
                "explicit refresh confirmation with unchanged root path")
            time.sleep(0.4)
            capture("files")

        elif app == "settings":
            wait_for(
                serial, args.timeout,
                lambda text: ("Orbita OS: native settings smoke" in text and
                              "desktop: native window opened" in text),
                "native settings window and smoke markers",
            )
            time.sleep(1.0)
            capture("settings-before")

            # title 28px at y=356, then each 30px row starts 8px lower.
            row0_y = row_center(392.0, 30.0)  # 407
            row6_y = row_center(620.0, 30.0)  # 635
            col0_x = column_center(0, 2)      # 818.5
            col1_x = column_center(1, 2)      # 981.5

            offset = len(read_serial(serial))
            click(col1_x, row0_y)  # day -> theme light
            wait_new_line(offset, is_line("desktop: preference theme light"),
                          "preference 'theme light' after day button")
            wait_new_line(offset, lambda line: line.startswith(
                "desktop: label updated title Оформление"),
                "settings title confirmation after day button")

            offset = len(read_serial(serial))
            click(col0_x, row0_y)  # night -> theme dark
            wait_new_line(offset, is_line("desktop: preference theme dark"),
                          "preference 'theme dark' after night button")

            offset = len(read_serial(serial))
            click(CONTENT_X + CONTENT_W / 2, row6_y)  # wallpaper
            wait_new_line(offset, is_line("desktop: preference wallpaper"),
                          "preference 'wallpaper' after wall button")
            time.sleep(0.4)
            capture("settings")

        elif app == "images":
            wait_for(
                serial, args.timeout,
                lambda text: ("Orbita OS: native images smoke" in text and
                              "desktop: native window opened" in text and
                              "desktop: label updated name Alpine.png" in text and
                              "desktop: label updated size 96 × 60" in text),
                "native images window with the seeded Alpine.png preview",
            )
            time.sleep(1.0)
            capture("images-before")

            # Image layout: name 26, photo 208, size 20, close 34, gap 8.
            close_y = 356.0 + 26.0 + 8.0 + 208.0 + 8.0 + 20.0 + 8.0 + 17.0  # 651
            offset = len(read_serial(serial))
            click(CONTENT_X + CONTENT_W / 2, close_y)
            wait_new_line(offset, lambda line: line.startswith("desktop job images exit=0"),
                          "images process exit after close button")
            time.sleep(0.3)
            capture("images")

        log = read_serial(serial)
        check_panic(log)
        result = {
            "status": f"native {app} smoke passed",
            "app": app,
            "resolution": [1920, 1080],
            "screenshots": screenshots,
        }
        (args.output / f"{app}-result.json").write_text(
            json.dumps(result, indent=2) + "\n")
        print(f"native {app} smoke passed")
        print(json.dumps(result))
        return 0
    except Exception as error:
        print(f"native {app} smoke failed: {error}", file=sys.stderr)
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
