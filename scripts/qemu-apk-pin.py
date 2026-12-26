#!/usr/bin/env python3
"""Exercise anonymous and D8-generated click listeners in an Orbita phone.

One disposable disk. One loopback HTTP endpoint serving the Pin.apk built
from this repository. No external Android framework or user files.
"""
from http.server import ThreadingHTTPServer
from pathlib import Path
import runpy
import threading

import gui_fixture

HERE = Path(__file__).resolve().parent
content = runpy.run_path(str(HERE / "qemu-apk-content.py"))
web, bands = content["web"], content["bands"]
android, tap, require = web["android"], web["tap"], web["require"]
fraction, primary = web["fraction"], web["default_action"]
fixture = HERE.parent / "crates/orbita-apk/tests/pin/Pin.apk"
installed = "/home/user/Android/dev.orbita.pin.apk"


def buttons(frame):
    return bands(frame, 92, 320, 818,
                 lambda r, g, b: b > g + 14 and b > r + 25 and 42 <= b < 110)


def exercise(phone, site, read, expect, key, line):
    saved = web["download"](phone, site, read, expect, key, line, False)
    review = phone.frame("review", lambda f: primary(f, content["action"])
                         and fraction(f, saved, android["SHEET"]) > 0.07)
    require(read(installed) is None, "review wrote an APK")
    tap(phone, 340, 944, 2)
    expect(installed, site.body)
    phone.frame("installed", lambda f: fraction(f, review, android["SHEET"], 35) > 0.022)
    tap(phone, 340, 944, 2)
    initial = phone.frame("initial", lambda f: len(buttons(f)) >= 4
                          and not primary(f, content["action"]))
    first, recall, clear, details = buttons(initial)[-4:]
    require(42 <= recall - first <= 85 and details < 810, "unexpected button positions")
    title = (47, first - 144, 433, first - 59)
    tap(phone, 240, first, 2)
    bound = phone.frame("bound", lambda f: fraction(f, initial, title, 25) > 0.009)
    tap(phone, 240, recall, 2)
    shown = phone.frame("recalled", lambda f: fraction(f, bound, title, 25) > 0.009
                        and fraction(f, initial, title, 25) > 0.009)
    tap(phone, 240, details, 2)
    detail = phone.frame("detail", lambda f: len(buttons(f)) == 1
                         and fraction(f, shown, (38, 340, 442, 759), 20) > 0.15)
    tap(phone, 240, buttons(detail)[0], 2)
    phone.frame("restored", lambda f: len(buttons(f)) >= 4 and fraction(f, shown, title, 25) < 0.002)
    tap(phone, 240, clear, 2)
    phone.frame("cleared", lambda f: fraction(f, initial, title, 25) < 0.002)
    tap(phone, 240, recall, 2)
    phone.frame("detached", lambda f: fraction(f, initial, title, 25) < 0.002
                and fraction(f, shown, title, 25) > 0.009)
    require(read(installed) == read(web["source"]) == site.body, "package changed")
    require(site.requests == [site.endpoint], "unexpected network activity")
    android["check_log"](phone)
    print("X86_64_APK_CLICK_LISTENERS_PASS", flush=True)


def run(args):
    with ThreadingHTTPServer(("127.0.0.1", 0), web["Download"]) as site:
        site.body, site.endpoint, site.installed = fixture.read_bytes(), "/pin.apk", installed
        site.delivered, site.requests = threading.Event(), []

        def guest(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            disk = android["Disk"](root, verifier, source=web["source"], example=fixture, saved=installed)
            key, line, _, check = gui_fixture.actions(qmp, out, root, verifier, "pin")
            exercise(phone, site, disk.read,
                     lambda name, data: check(name.removeprefix("/home/user/"), data),
                     key, line)

        host = threading.Thread(target=site.serve_forever, daemon=True)
        host.start()
        try:
            gui_fixture.run(args, guest, network=True, portrait=True, cpus=2)
        finally:
            site.shutdown()
            host.join(timeout=3)


if __name__ == "__main__":
    run(gui_fixture.arguments(__doc__).parse_args())
