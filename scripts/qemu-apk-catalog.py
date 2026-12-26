#!/usr/bin/env python3
"""Exercise PackageManager against a real package in an Orbita phone.

Seed a verified MIT APK in Downloads. The guest installs the release but
never starts it. The only endpoint serves the repository's Catalog.apk.
This is a disposable guest disk with no host or personal package metadata.
"""
from http.server import ThreadingHTTPServer
from pathlib import Path
import runpy
import tempfile
import threading

import gui_fixture

HERE = Path(__file__).resolve().parent
content = runpy.run_path(str(HERE / "qemu-apk-content.py"))
web, bands = content["web"], content["bands"]
android, release, require = web["android"], web["release"], web["require"]
tap, fraction, primary = web["tap"], web["fraction"], web["default_action"]
fixture = HERE.parent / "crates/orbita-apk/tests/catalog/Catalog.apk"
installed = "/home/user/Android/dev.orbita.catalog.apk"
action = (204, 915, 465, 972)
consent = (244, 562, 448, 709)


def next_button(frame):
    return bands(frame, 92, 435, 749,
                 lambda r, g, b: b > g + 14 and b > r + 25 and 42 <= b < 110)


def exercise(phone, disk, site, key, line, expect):
    read = disk.read
    # The signed release is present as a download only. A user action
    # on the guest's own review page creates the actual installed record.
    hello = android["review"](phone, False)
    require(read(release["SAVED"]) is None, "unexpected automatic installation")
    tap(phone, 340, 944, 2)
    disk.expect(True)
    phone.frame("hello-installed", lambda f: fraction(f, hello, android["SHEET"], 35) > 0.022)
    home = gui_fixture.gui["read_ppm"](phone.out / "home.ppm")[2]
    phone.swipe(236, 1035, 237, 650)
    phone.frame("launcher", lambda f: fraction(f, home, android["mobile"]["DOCK"]) < 0.025
                and fraction(f, home, android["mobile"]["GRID"]) < 0.12)
    before = web["download"](phone, site, read, expect, key, line, False)
    review = phone.frame("catalog-review", lambda f: primary(f, action)
                         and fraction(f, before, android["SHEET"], 35) > 0.06)
    require(read(installed) is None, "Catalog installed before approval")
    tap(phone, 340, 944, 2)
    expect(installed, site.body)
    phone.frame("catalog-installed", lambda f: fraction(f, review, android["SHEET"], 35) > 0.022)
    tap(phone, 340, 944, 2)
    prompt = phone.frame("permission", lambda f: primary(f, consent) and not primary(f, action))
    rows = bands(prompt, 399, 562, 709, lambda r, g, b: b > 170 and b > g + 40 and b > r + 65)
    require(len(rows) == 1, "missing the explicit package-list decision")
    tap(phone, 351, rows[0], 2)
    own = phone.frame("owner", lambda f: not primary(f, consent) and len(next_button(f)) == 1)
    y = next_button(own)[0]
    records = (38, y - 220, 442, y - 37)
    tap(phone, 239, y, 2)
    other = phone.frame("other", lambda f: next_button(f) == [y] and fraction(f, own, records, 34) > 0.025)
    tap(phone, 239, y, 2)
    phone.frame("wrapped", lambda f: fraction(f, own, records, 25) < 0.001
                and fraction(f, other, records, 34) > 0.025)
    require(read(release["SAVED"]) == disk.example.read_bytes(), "other package was modified")
    require(read(installed) == read(web["source"]) == site.body, "requesting package changed")
    require(site.requests == [site.endpoint], "unexpected network request")
    android["check_log"](phone)
    print("X86_64_APK_PACKAGE_MANAGER_PASS", flush=True)


def run(args):
    with tempfile.TemporaryDirectory(prefix="orbita-apk-list-") as work:
        other = release["fixtures"](args, Path(work).resolve())
        if args.verify_only:
            return
        with ThreadingHTTPServer(("127.0.0.1", 0), web["Download"]) as site:
            site.body, site.endpoint, site.installed = fixture.read_bytes(), "/catalog.apk", installed
            site.delivered, site.requests = threading.Event(), []

            def guest(qmp, out, root, verifier):
                phone = android["Phone"](qmp, out, root)
                disk = android["Disk"](root, verifier, source=release["SOURCE"],
                                       example=other, saved=release["SAVED"])
                key, line, _, check = gui_fixture.actions(qmp, out, root, verifier, "catalog")
                exercise(phone, disk, site, key, line,
                         lambda name, data: check(name.removeprefix("/home/user/"), data))

            host = threading.Thread(target=site.serve_forever, daemon=True)
            host.start()
            try:
                gui_fixture.run(args, guest, seed="seed-external-apk=" + str(other),
                                network=True, portrait=True, cpus=2)
            finally:
                site.shutdown()
                host.join(timeout=3)


if __name__ == "__main__":
    parser = gui_fixture.arguments(__doc__)
    parser.add_argument("--apk", type=Path, help="Hello World Self-Aware 1.1.0")
    parser.add_argument("--apksig", type=Path, help="Android apksig-8.8.2.jar")
    parser.add_argument("--download", action="store_true", help="fetch missing pinned test inputs")
    parser.add_argument("--verify-only", action="store_true", help="verify the pinned release only")
    run(parser.parse_args())
