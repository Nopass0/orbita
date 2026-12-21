#!/usr/bin/env python3
"""Verify keyboard form changes against a loopback server in QEMU user networking."""
import argparse
import http.server
from pathlib import Path
import runpy
import subprocess
import threading
import time

ui = runpy.run_path(str(Path(__file__).with_name("qemu-workspaces.py")))
PAGE = """<!doctype html><html lang=ru><meta charset=utf-8>
<title>Поездки</title><h1>Поездки</h1>
<p>Настройки маршрута</p>
<form action="/plan">
<input type="checkbox" aria-label="Включить остановки" name="stops" value="yes">
<input type="radio" name="train" value="day" aria-label="Дневной поезд" checked>
<input type="radio" name="train" value="night" aria-label="Ночной поезд">
<select name="date" aria-label="Отправление">
<option value="today">Сегодня</option><option disabled>Нет мест</option>
<option value="tomorrow">Завтра</option></select>
<input type="checkbox" name="ignored" disabled checked>
<button name="show" value="yes">Показать маршрут</button></form>
</html>"""
EXPECTED = "/plan?stops=yes&train=night&date=tomorrow&show=yes"


class Site(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.paths.append(self.path)
        if self.path == "/":
            body = PAGE.encode()
        elif self.path == EXPECTED:
            body = "<h1>Маршрут готов</h1><p>Ночной поезд · завтра · с остановками</p>".encode()
        else:
            return self.send_error(400, "Wrong form values")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def exercise(qmp, server, serial, out):
    def keys(*codes):
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        time.sleep(.16)

    def wait(marker):
        return ui["wait_for"](serial, 45, lambda log: marker in log, marker)

    def shot(name):
        time.sleep(1.3)
        qmp.call("screendump", filename=str((out / (name + ".ppm")).resolve()))

    def received(path):
        until = time.monotonic() + 25
        while path not in server.paths and time.monotonic() < until:
            ui["media"]["parallel"]["helpers"]["check_panic"](ui["read_serial"](serial))
            time.sleep(.2)
        assert path in server.paths, (path, server.paths)

    wait("gui timings backend=gop")
    keys("ctrl", "alt", "t")
    wait("desktop: workspace terminal pid=")
    time.sleep(.9)
    for char in f"bg browser http://10.0.2.2:{server.server_port}/":
        keys(*ui["KEYS"].get(char, ("shift", "semicolon") if char == ":" else (char,)))
    keys("ret")
    wait("desktop: workspace browser pid=")
    received("/")
    shot("choices")
    for index in (1, 3, 4, 5):
        keys("esc")
        for _ in range(index):
            keys("tab")
        keys("ret")
        time.sleep(.9)
        if index == 4:
            shot("choices-edited")
    received(EXPECTED)
    shot("plan")
    assert server.paths == ["/", EXPECTED], server.paths
    keys("ctrl", "w")
    log = wait("desktop job browser exit=0")
    assert log.count("UEFI entry reached") == 1 and "exit=139" not in log
    print("GET form, checkbox, grouped radios, skipped disabled options and named submit passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    args.output.mkdir(exist_ok=True, parents=True)
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site) as server:
        server.paths = []
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            with subprocess.Popen([*args.qemu, "-qmp", "stdio"], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE) as proc:
                try:
                    exercise(ui["Qmp"](proc.stdout, proc.stdin), server, args.serial, args.output)
                finally:
                    proc.terminate()
        finally:
            server.shutdown()


if __name__ == "__main__":
    main()
