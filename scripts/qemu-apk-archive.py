#!/usr/bin/env python3
"""Review a real downloaded APK from a second Android application in Orbita Phone.

The local test supplies both files, then reboots without networking to run
the verified application. The --public-release variant checks GitHub HTTPS
and manual installation on a separate allow-listed browser build. Both
paths verify the stored release, cold-boot offline and open the shortcut.
"""
from http.server import ThreadingHTTPServer
from pathlib import Path
import runpy
import tempfile
import threading

import gui_fixture

HERE = Path(__file__).resolve().parent
content = runpy.run_path(str(HERE / "qemu-apk-content.py"))
web, choices = content["web"], content["choices"]
android, release, require = web["android"], web["release"], web["require"]
tap, fraction, primary = web["tap"], web["fraction"], web["default_action"]
fixture = HERE.parent / "crates/orbita-apk/tests/archive/Archive.apk"
installed = "/home/user/Android/dev.orbita.archive.apk"
action = content["action"]
source, second, target = web["source"], web["next_source"], release["SAVED"]


def public_address(phone, key):
    for c in release["APK"][0]:
        if c.isupper():
            key("shift", c.lower())
        else:
            key(*{".": ("dot",), "-": ("minus",), "/": ("slash",),
                  ":": ("shift", "semicolon")}.get(c, (c,)))
    phone.settle()
    address = phone.frame("address")
    key("ret")
    phone.frame("navigation", lambda f: fraction(f, address, (20, 430, 450, 1002), 24) > 0.02)


def notifications(phone, saved):
    phone.swipe(44, 14, 45, 694)
    phone.settle()
    phone.frame("download-notifications",
                lambda f: fraction(f, saved, (11, 680, 468, 982), 25) > 0.5)
    phone.swipe(238, 1024, 240, 536)
    # The saved button loses hover when the pointer swipes the shade. The
    # file name and metadata above it must still match, and the button is live.
    phone.frame("download-return",
                lambda f: fraction(f, saved, (54, 369, 426, 538), 24) < 0.008
                and primary(f, (123, 550, 357, 605)))


def download(phone, site, read, expect, key, line, public):
    home = phone.frame("home")
    tap(phone, 74, 337, 2)
    phone.frame("browser", lambda f: fraction(f, home, web["center"], 50) > 0.80)
    key("ctrl", "l")
    phone.settle()
    if public:
        public_address(phone, key)
    else:
        line(f"http://10.0.2.2:{site.server_port}/hello.apk")
        require(site.delivered.wait(40), "missing local release request")
    phone.settle(3)
    button = (123, 550, 357, 605)
    offer = phone.frame("release-offer", lambda f: primary(f, button))
    require(read(source) is None and read(target) is None, "automatic save or installation")
    if public:
        phone.tap(239, 593)
        phone.frame("download-action")
        phone.settle(2)
    else:
        tap(phone, 239, 593, 2)
    expect(source, site.body)
    expect(web["index"], source.encode())
    saved = phone.frame("release-saved", lambda f: fraction(f, offer, web["center"], 35) > 0.008)
    if public:
        # Keep the HTTPS-only profile restricted to the two upstream hosts.
        # No local requests and no DEX execution on this networked image.
        require(read(target) is None and not site.requests, "unapproved write or local request")
        notifications(phone, saved)
        require(read(target) is None, "opening the shade installed an APK")
        tap(phone, 239, 593, 2)
        review = phone.frame("native-review", lambda f: primary(f, action))
        require(read(target) is None, "native review triggered installation")
        tap(phone, 340, 944, 2)
        expect(target, site.body)
        confirmed = phone.frame("installed", lambda f:
                                fraction(f, review, android["SHEET"], 35) > 0.022)
        require(not release["four_lines"](confirmed), "unexpected launch")
        require(read(source) == read(target) == site.body, "changed public release")
        android["check_log"](phone)
        return
    site.endpoint, site.body = "/archive.apk", fixture.read_bytes()
    site.delivered.clear()
    key("ctrl", "t")
    phone.settle(3)
    key("ctrl", "l")
    phone.settle()
    line(f"http://10.0.2.2:{site.server_port}/archive.apk")
    phone.settle(3)
    phone.frame("archive-address")
    require(site.delivered.wait(30), "missing inspector request")
    phone.settle(3)
    offer = phone.frame("archive-offer", lambda f: primary(f, button)
                        and fraction(f, saved, web["center"], 35) > 0.008)
    require(read(second) is None and read(installed) is None, "inspector auto-installed")
    tap(phone, 239, 593, 2)
    expect(second, site.body)
    expect(web["index"], f"{source}\n{second}".encode())
    phone.frame("archive-saved", lambda f: fraction(f, offer, web["center"], 35) > 0.008)
    require(read(installed) is None and read(target) is None, "must only be downloads")
    require(read("/home/user/untrusted.apk") is None, "accepted name from server")
    tap(phone, 239, 593, 2)


def exercise(phone, disk, site, key, line, expect, public):
    read = disk.read
    download(phone, site, read, expect, key, line, public)
    if public:
        return
    reviewed = phone.frame("archive-review", lambda f: primary(f, action))
    tap(phone, 340, 944, 2)
    expect(installed, site.body)
    phone.frame("archive-installed", lambda f: fraction(f, reviewed, android["SHEET"], 35) > 0.022)
    tap(phone, 340, 944, 4)
    opened = phone.frame("inspector", lambda f: len(choices(f)) == 2 and not primary(f, action))
    cancelled = content["choose"](phone, opened, "cancelled", False, False)
    require(read(target) is None, "selection cancellation installed the file")
    tap(phone, 238, choices(cancelled)[1], 2)
    phone.frame("no-selection", lambda f: fraction(f, cancelled, android["SHEET"], 32) < 0.002)
    info = content["choose"](phone, cancelled, "selected", False, True)
    require(read(target) is None, "reading package metadata installed the file")
    tap(phone, 238, choices(info)[1], 3)
    review = phone.frame("native-review", lambda f: primary(f, action)
                         and fraction(f, info, android["SHEET"], 28) > 0.25
                         and fraction(f, reviewed, (34, 121, 449, 220), 28) > 0.06)
    require(read(target) is None, "opening the review silently accepted it")
    tap(phone, 340, 944, 2)
    disk.expect(True)
    confirmed = phone.frame("installed", lambda f: fraction(f, review, android["SHEET"], 35) > 0.022)
    require(not release["four_lines"](confirmed), "unexpected launch")
    require(read(installed) == read(second) == site.body, "inspector changed")
    require(site.requests == ["/hello.apk", "/archive.apk"],
            "unexpected HTTP requests")
    android["check_log"](phone)


def run(args):
    with tempfile.TemporaryDirectory(prefix="orbita-apk-archive-") as work:
        other = release["fixtures"](args, Path(work).resolve())
        if args.verify_only:
            return
        with ThreadingHTTPServer(("127.0.0.1", 0), web["Download"]) as site:
            site.body, site.endpoint = other.read_bytes(), "/hello.apk"
            site.delivered, site.requests, site.home_icon = threading.Event(), [], True

            def guest(qmp, out, root, verifier):
                phone = android["Phone"](qmp, out, root)
                disk = android["Disk"](root, verifier, source=source, example=other, saved=target)
                key, line, _, check = gui_fixture.actions(qmp, out, root, verifier, "archive")
                exercise(phone, disk, site, key, line,
                         lambda name, data: check(name.removeprefix("/home/user/"), data),
                         args.public_release)

            def offline(qmp, out, root, verifier):
                phone = android["Phone"](qmp, out, root)
                disk = android["Disk"](root, verifier, source=source, example=other, saved=target)
                disk.expect(True)
                reviewed = web["open_review"](phone, site)
                require(not release["four_lines"](reviewed), "shortcut skipped manual launch")
                release["interact"](phone)
                disk.expect(True)
                android["check_log"](phone)

            host = threading.Thread(target=site.serve_forever, daemon=True)
            host.start()
            try:
                gui_fixture.run(args, guest, network=True, portrait=True, cpus=2,
                                reboot=offline, offline_reboot=True)
            finally:
                site.shutdown()
                host.join(timeout=3)
    if args.public_release:
        print("X86_64_APK_GITHUB_OFFLINE_REOPEN_PASS", flush=True)
    mode = "GITHUB_HTTPS" if args.public_release else "ARCHIVE_LOCAL_HTTP_OFFLINE_OPEN"
    print(f"X86_64_APK_{mode}_PASS", flush=True)


if __name__ == "__main__":
    parser = gui_fixture.arguments(__doc__)
    parser.add_argument("--apk", type=Path, help="Hello World Self-Aware 1.1.0")
    parser.add_argument("--apksig", type=Path, help="Android apksig-8.8.2.jar")
    parser.add_argument("--download", action="store_true", help="fetch missing pinned test inputs")
    parser.add_argument("--verify-only", action="store_true", help="verify pinned inputs only")
    parser.add_argument("--public-release", action="store_true",
                        help="download through GitHub HTTPS, install, cold boot offline and open")
    run(parser.parse_args())
