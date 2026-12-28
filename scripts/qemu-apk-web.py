#!/usr/bin/env python3
"""Download a local APK over HTTP, then review, install and open it.

This uses a new temporary volume and a loopback-only test server. Transit
is compiled from crates/orbita-apk/tests/transit. The optional pinned third-
party release is opened only after a cold start without any network device.
"""
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import runpy
import tempfile
import threading
import time

import arm_fixture
import gui_fixture
from orbita_disk import create

HERE = Path(__file__).resolve().parent
release = runpy.run_path(str(HERE / "qemu-apk-release.py"))
android, tap, arm = release["android"], release["tap"], release["arm"]
require, fraction = release["require"], release["fraction"]
fixture = HERE.parent / "crates/orbita-apk/tests/transit/Transit.apk"
links = HERE.parent / "crates/orbita-apk/tests/links/Links.apk"
next_source = "/home/user/Загрузки/Orbita-2.apk"
links_saved = "/home/user/Android/dev.orbita.links.apk"
jot = HERE.parent / "crates/orbita-apk/tests/jot/Jot.apk"
alias = android["EXAMPLE"].with_name("Counter-alias.apk")
jot_saved = "/home/user/Android/dev.orbita.jot.apk"
jot_state = "/home/user/Android/.storage/dev.orbita.jot.prs"
jot_field = (58, 464, 242, 517)
source = "/home/user/Загрузки/Orbita-1.apk"
saved = "/home/user/Android/dev.orbita.transit.apk"
index = "/home/user/.orbita-downloads"
state = "/home/user/Android/.storage/dev.orbita.transit.prs"
center = (54, 369, 426, 649)
title = (40, 128, 395, 159)


class Download(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.requests.append(self.path)
        if self.path != self.server.endpoint:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/vnd.android.package-archive")
        self.send_header("Content-Disposition", 'attachment; filename="../untrusted.apk"')
        self.send_header("Content-Length", str(len(self.server.body)))
        self.end_headers()
        self.wfile.write(self.server.body)
        self.server.delivered.set()


def choice(apk):
    def name(value):
        return bytes([len(value)]) + value
    return (b"ORBPREF\x01" + name(b"dev.orbita.transit") + hashlib.sha256(apk).digest()
            + b"\x03" + name(b"journey") + name(b"chosen") + b"\x01\x01"
            + name(b"journey") + name(b"name") + b"\x02\x06\x00Marina"
            + name(b"journey") + name(b"position") + b"\x00\x00\x00\x00\x00")


def note(apk):
    # One key in the local notes store. No actual personal note is used.
    return (b"ORBPREF\x01\x0edev.orbita.jot" + hashlib.sha256(apk).digest()
            + b"\x01\x05notes\x05saved\x02\x06\x0012 345")


def jot_editor(frame):
    # Android application buttons use a translucent fill, unlike the
    # system's primary review button. Verify the two actual text rows.
    return (android["contrast"](frame, (85, 408, 395, 454)) > 750
            and android["contrast"](frame, (70, 530, 405, 570)) > 300)


def jot_exercise(phone, site, read, expect, installed):
    heading = (68, 73, 311, 101)
    blank = phone.frame("blank", lambda f: fraction(f, installed, android["SHEET"]) > 0.07
                        and jot_editor(f))
    tap(phone, 240, 489)
    phone.frame("keyboard", lambda f: fraction(f, blank, (17, 768, 461, 961)) > 0.18)
    tap(phone, 35, 952)
    for x, y in ((29, 776), (76, 776), (265, 952), (123, 776), (170, 776), (217, 776)):
        tap(phone, x, y)
    tap(phone, 445, 952, 2)
    typed = phone.frame("typed", lambda f: fraction(f, blank, jot_field, 35) > 0.012
                        and jot_editor(f))
    for attempt in range(2):
        tap(phone, 240, 550, 2)
        preview = phone.frame(f"preview-{attempt}", lambda f: fraction(f, typed, heading, 35) > 0.025
                              and android["contrast"](f, (95, 408, 385, 506)) > 150)
        require(read(jot_state) is None, "preview silently saved a draft")
        if not attempt:
            tap(phone, 36, 90, 2)
            phone.frame("draft", lambda f: fraction(f, typed, jot_field, 35) < 0.008
                        and fraction(f, preview, heading, 35) > 0.025)
            require(read(jot_state) is None, "back must not save the draft")
    tap(phone, 240, 550, 2)
    expect(jot_state, note(site.body))
    phone.frame("finished", lambda f: fraction(f, typed, jot_field, 35) < 0.008
                and fraction(f, preview, heading, 35) > 0.025)


def default_action(image, area):
    # The fresh profile uses a blue accent. Wait until the actual full-size
    # control appears rather than accepting the launcher zoom animation.
    x, y, right, bottom = area
    pixels = 0
    for row in range(y, bottom, 2):
        for col in range(x, right, 2):
            i = 3 * (480 * row + col)
            red, green, blue = image[i:i + 3]
            pixels += blue > 170 and blue > green + 40 and blue > red + 65
    return pixels > 1650


def link_action(image):
    # The explicit web-navigation button moves with the wrapped URL.
    rows = []
    for y in range(590, 766):
        x = 3 * (480 * y + 258)
        rgb = image[x:x + 3 * 157]
        if sum(b > 170 and b > g + 40 and b > r + 65
               for r, g, b in zip(rgb[::3], rgb[1::3], rgb[2::3])) > 112:
            rows.append(y)
    if 36 <= len(rows) <= 60 and rows[-1] - rows[0] < 55:
        return (rows[-1] + rows[0]) // 2


def capture_link(phone):
    """Sample the scanout after release, without retiming or interpolation.

    Offsets in the log use the host clock. QMP overhead and scheduling mean
    these are visual samples, not a guest frame-rate benchmark.
    """
    folder = phone.out / "link-frames"
    folder.mkdir()
    phone.move(240, 610)
    phone.button(True)
    phone.qmp.call("input-send-event", events=[
        dict(type="btn", data=dict(button="left", down=False))
    ])
    start = time.monotonic()
    offsets = ["frame,host_ms"]
    for i in range(30):
        name = f"{i:02d}.ppm"
        phone.qmp.call("screendump", filename=str(folder / name))
        offsets.append(f"{name},{(time.monotonic() - start) * 1000:.2f}")
        time.sleep(0.03)
    (folder / "samples.csv").write_text("\n".join(offsets) + "\n", encoding="ascii")


def links_exercise(phone, site, read, expect, line, installed):
    """Tap a real DEX listener, cancel one URL and approve a second one."""
    tap(phone, 340, 944, 2)
    blank = phone.frame("links", lambda f: fraction(f, installed, android["SHEET"]) > 0.07
                        and android["contrast"](f, (76, 410, 410, 640)) > 500)
    if site.frames:
        capture_link(phone)
    else:
        tap(phone, 240, 610)
    https = phone.frame("link-https", link_action)
    tap(phone, 140, link_action(https), 2)
    field = (58, 464, 422, 517)
    phone.frame("link-cancel", lambda f: fraction(f, blank, field, 35) < 0.012
                and not link_action(f))
    require(read(next_source) is None and read(release["SAVED"]) is None,
            "declining a URL must not install or save a download")
    target = site.tls_peer or site
    target.endpoint = "/hello.apk"
    target.body = site.followup
    target.delivered.clear()
    tap(phone, 240, 489)
    phone.frame("link-keyboard", lambda f: fraction(f, blank, (17, 768, 461, 961)) > 0.18)
    origin = "https://10.0.2.101" if site.tls_peer else f"http://10.0.2.2:{site.server_port}"
    line(origin + target.endpoint)
    phone.settle(2)
    phone.frame("link-typed", lambda f: fraction(f, blank, field, 35) > 0.018)
    tap(phone, 240, 550)
    confirm = phone.frame("link-confirm", link_action)
    require(site.requests == ["/links.apk"] and not target.delivered.is_set(),
            "an ACTION_VIEW was sent before the user's approval")
    tap(phone, 340, link_action(confirm))
    require(target.delivered.wait(40), "browser never followed the reviewed URL")
    phone.settle(2)
    offer = phone.frame("link-offer", lambda f: default_action(f, (123, 550, 357, 605)))
    require(read(next_source) is None and read(release["SAVED"]) is None,
            "following a URL must not save or install automatically")
    tap(phone, 239, 593, 2)
    expect(next_source, site.followup)
    expect(index, f"{source}\n{next_source}".encode())
    require(read(release["SAVED"]) is None, "saving the APK silently installed it")
    downloaded = phone.frame("link-saved", lambda f: fraction(f, offer, center, 35) > 0.008)
    tap(phone, 239, 593, 2)
    before = phone.frame("link-review", lambda f: fraction(f, downloaded, android["SHEET"]) > 0.07
                         and default_action(f, (204, 915, 465, 972)))
    require(read(release["SAVED"]) is None, "review must precede installation")
    tap(phone, 340, 944, 2)
    expect(release["SAVED"], site.followup)
    after = phone.frame("link-installed",
                        lambda f: fraction(f, before, android["SHEET"], 35) > 0.022)
    require(not release["four_lines"](after), "release unexpectedly launched")
    require(read(source) == read(links_saved) == site.fixture.read_bytes(), "first APK overwritten")
    require(site.requests == ["/links.apk", "/hello.apk"], "unexpected additional requests")


def download(phone, site, read, expect, key, line, library):
    saved = site.installed
    require(read(source) is None and read(saved) is None, "unexpected package on a clean disk")
    home = phone.frame("home")
    tap(phone, 74, 337, 2)
    old = phone.frame("browser", lambda f: fraction(f, home, center, 50) > 0.80)
    key("ctrl", "l")
    phone.settle()
    line(f"http://10.0.2.2:{site.server_port}{site.endpoint}")
    require(site.delivered.wait(40), "browser never requested the APK")
    phone.settle(2)
    card = phone.frame("offer", lambda f: fraction(f, old, center, 34) > 0.07
                       and default_action(f, (123, 550, 357, 605)))
    require(read(source) is None and read(index) is None and read(saved) is None,
            "HTTP response silently persisted or launched a package")
    tap(phone, 239, 593, 2)
    expect(source, site.body)
    expect(index, source.encode())
    require(read(saved) is None and read("/home/user/untrusted.apk") is None,
            "explicit Save must not install or trust remote paths")
    downloaded = phone.frame("saved", lambda f: fraction(f, card, center, 35) > 0.008)
    if library:
        key("ctrl", "j")
        phone.settle(2)
        phone.frame("downloads", lambda f: fraction(f, downloaded, center, 35) > 0.08)
        tap(phone, 135, 198, 2)
    else:
        tap(phone, 239, 593, 2)
    return downloaded


def switch_exercise(phone, installed):
    """Check all four cases, the default arm and a return to the first label."""
    area = (62, 468, 418, 586)
    labels = [phone.frame("status-200", lambda f: not default_action(f, android["SHEET"])
                          and fraction(f, installed, android["SHEET"]) > 0.07
                          and android["contrast"](f, area, 45) > 85)]
    for name in ("301", "404", "503", "unknown", "again"):
        tap(phone, 237, 522, 2)
        def changed(frame):
            if name == "again":
                return (fraction(frame, labels[0], area, 32) < 0.001
                        and fraction(frame, labels[-1], area, 32) > 0.005)
            return all(fraction(frame, old, area, 32) > 0.005 for old in labels)
        labels.append(phone.frame("status-" + name, changed))


def density_exercise(phone, site, read, expect, installed):
    """Check each saved comparison and its button on the stock phone at scale 1.0."""
    area = (62, 468, 418, 586)
    path = "/home/user/Android/.storage/dev.orbita.density.prs"
    previous = phone.frame("density", lambda f: not default_action(f, android["SHEET"])
                           and fraction(f, installed, android["SHEET"]) > 0.07
                           and android["contrast"](f, area, 45) > 85)
    require(read(path) is None, "launch saved a reading before the first tap")
    # One SharedPreferences string, the same result passed to Button.setText.
    prefix = (b"ORBPREF\x01\x12dev.orbita.density" + hashlib.sha256(site.body).digest()
              + b"\x01\x08readings\x04last\x02")
    labels = []
    for name, result in (("mdpi", b"Matches 160 dpi"), ("hdpi", b"Below 240 dpi"),
                         ("ldpi", b"Above 120 dpi"), ("again", b"Matches 160 dpi")):
        tap(phone, 237, 522, 2)
        expect(path, prefix + len(result).to_bytes(2, "little") + result)
        previous = phone.frame("density-" + name,
                               lambda f: fraction(f, previous, area, 32) > 0.005)
        labels.append(previous)
    require(fraction(labels[0], labels[-1], area, 32) < 0.001, "mdpi label did not return")


def beacon_exercise(phone, site, read, expect, installed):
    """Match every visible sensor label with the APK's persisted reading."""
    area = (62, 376, 418, 423)
    path = "/home/user/Android/.storage/dev.orbita.beacon.prs"
    previous = phone.frame("beacon", lambda f: not default_action(f, android["SHEET"])
                           and fraction(f, installed, android["SHEET"]) > 0.07
                           and android["contrast"](f, area, 45) > 85)
    require(read(path) is None, "launch saved a reading before the first tap")
    prefix = (b"ORBPREF\x01\x11dev.orbita.beacon" + hashlib.sha256(site.body).digest()
              + b"\x01\x08readings\x04last\x02")
    labels = []
    for name, y, result in (("battery", 454, b"Battery 87%"),
                            ("temperature", 516, "Air -12 °C".encode("utf-8")),
                            ("station", 578, b"Station 65511"),
                            ("altitude", 640, b"Altitude -25 m"),
                            ("again", 454, b"Battery 87%")):
        tap(phone, 237, y, 2)
        expect(path, prefix + len(result).to_bytes(2, "little") + result)
        previous = phone.frame("beacon-" + name,
                               lambda f: fraction(f, previous, area, 32) > 0.005)
        labels.append(previous)
    require(fraction(labels[0], labels[-1], area, 32) < 0.001, "battery label did not return")
    require(all(fraction(a, b, area, 32) > 0.005
                for i, a in enumerate(labels[:-1]) for b in labels[:i]),
            "two distinct readings showed the same label")


def key_exercise(phone, installed, key):
    # Send through the VM keyboard, not an interpreter or testing API.
    area = (43, 466, 437, 575)
    start = phone.frame("pad", lambda f: not default_action(f, android["SHEET"])
                        and fraction(f, installed, android["SHEET"]) > 0.07
                        and android["contrast"](f, area, 45) > 95)
    key("right")
    phone.settle(3)
    released = phone.frame("right", lambda f: fraction(f, start, area, 40) > 0.012)
    key("q")
    phone.settle(2)
    phone.frame("ignored", lambda f: fraction(f, released, area, 28) < 0.001)
    key("up")
    phone.settle(3)
    up = phone.frame("up", lambda f: fraction(f, released, area, 25) > 0.003)
    key("ret")
    phone.settle(3)
    phone.frame("enter", lambda f: fraction(f, up, area, 25) > 0.003)


def exercise(phone, site, read, expect, key, line, library):
    saved = site.installed
    downloaded = download(phone, site, read, expect, key, line, library)
    before = phone.frame("review", lambda f: fraction(f, downloaded, android["SHEET"]) > 0.07
                         and default_action(f, (204, 915, 465, 972)))
    require(read(saved) is None, "review must precede installation")
    tap(phone, 340, 944, 2)
    expect(saved, site.body)
    installed = phone.frame("installed", lambda f: fraction(f, before, android["SHEET"], 35) > 0.022)
    require(read(source) == read(saved) == site.body, "installed bytes differ")
    require(site.requests == [site.endpoint], "unexpected additional requests")
    if site.followup:
        links_exercise(phone, site, read, expect, line, installed)
        return
    if site.third_party:
        require(not release["four_lines"](installed), "release unexpectedly launched")
        return
    tap(phone, 340, 944, 2)
    if getattr(site, "choices", False):
        switch_exercise(phone, installed)
        return
    if getattr(site, "beacon", False):
        beacon_exercise(phone, site, read, expect, installed)
        return
    if getattr(site, "density", False):
        density_exercise(phone, site, read, expect, installed)
        return
    if getattr(site, "pad", False):
        key_exercise(phone, installed, key)
        return
    if site.alias:
        number = android["COUNTER"]
        first = phone.frame("alias-20", lambda f: fraction(f, installed, android["SHEET"]) > 0.07
                            and android["contrast"](f, number, 45) > 90)
        tap(phone, 237, 552)
        plus = phone.frame("alias-27", lambda f: fraction(first, f, number, 45) > 0.028)
        tap(phone, 238, 616)
        phone.frame("alias-24", lambda f: fraction(plus, f, number, 45) > 0.026
                    and fraction(first, f, number, 45) > 0.024)
        return
    if site.jot:
        jot_exercise(phone, site, read, expect, installed)
        return
    initial = phone.frame("running", lambda f: fraction(f, installed, android["SHEET"]) > 0.07
                          and android["contrast"](f, title) > 90)
    require(read(state) is None, "review or launch wrote preferences before a selection")
    tap(phone, 166, 190)
    phone.frame("chosen", lambda f: fraction(f, initial, title, 45) > 0.025)
    expect(state, choice(site.body))
    require(site.requests == [site.endpoint], "unexpected additional requests")
    require(read(source) == read(saved) == site.body, "installed bytes differ")


def open_review(phone, site):
    if not site.home_icon:
        return android["review"](phone, True)
    # Home slot below the 12 native tiles. The initial fresh profile did
    # not have this shortcut. A single tap must still stop at the reviewer.
    empty = gui_fixture.gui["read_ppm"](phone.out / "home.ppm")[2]
    home = phone.frame("shortcut", lambda f: fraction(f, empty, (35, 672, 113, 750), 30) > 0.16)
    tap(phone, 76, 710, 2)
    return phone.frame("shortcut-review", lambda f: fraction(f, home, android["SHEET"]) > 0.14
                       and default_action(f, (204, 915, 465, 972)))


def restore(phone, read, site):
    body = site.body
    require(read(saved) == body and read(state) == choice(body), "saved application lost at boot")
    reviewed = open_review(phone, site)
    tap(phone, 340, 944, 2)
    before = gui_fixture.gui["read_ppm"](phone.out / "chosen.ppm")[2]
    empty = gui_fixture.gui["read_ppm"](phone.out / "running.ppm")[2]
    phone.frame("restored", lambda f: fraction(f, reviewed, android["SHEET"]) > 0.07
                and fraction(f, before, title, 45) < 0.005 and fraction(f, empty, title, 45) > 0.025)
    require(read(saved) == body and read(state) == choice(body), "unexpected rewrite during restore")


def offline(phone, read, site, arch):
    if site.followup:
        # The launcher sorts installed packages by ID. com.appliberated...
        # precedes dev.orbita... even though it was installed second.
        require(read(next_source) == read(release["SAVED"]) == site.followup, "lost second APK")
        require(read(source) == read(links_saved) == site.fixture.read_bytes(), "lost first APK")
        reviewed = open_review(phone, site)
        require(not release["four_lines"](reviewed), "shortcut launched unconfirmed code")
        release["interact"](phone)
        require(read(release["SAVED"]) == site.followup, "release changed during execution")
        require(site.requests == ["/links.apk", "/hello.apk"], "unexpected requests after reboot")
        print(f"{arch}_APK_LINKS_PASS")
    elif site.third_party:
        expected = site.body
        require(read(source) == read(site.installed) == expected, "changed release on disk")
        release_review = open_review(phone, site)
        require(not release["four_lines"](release_review), "shortcut launched unconfirmed code")
        release["interact"](phone)
        require(read(source) == read(site.installed) == expected, "release changed during execution")
        require(site.requests == [site.endpoint], "unexpected additional HTTP requests")
        print(f"{arch}_APK_WEB_RELEASE_PASS")
    elif site.alias:
        require(read(source) == read(site.installed) == site.body, "alias package changed at boot")
        reviewed = open_review(phone, site)
        initial = gui_fixture.gui["read_ppm"](phone.out / "alias-20.ppm")[2]
        plus = gui_fixture.gui["read_ppm"](phone.out / "alias-27.ppm")[2]
        number = android["COUNTER"]
        tap(phone, 340, 944, 2)
        phone.frame("alias-reopened", lambda f: fraction(f, reviewed, android["SHEET"]) > 0.07
                    and fraction(f, initial, number, 40) < 0.01
                    and fraction(f, plus, number, 45) > 0.025)
        require(read(site.installed) == site.body, "alias replaced the executable")
        print(f"{arch}_APK_ALIAS_PASS")
    elif site.jot:
        require(read(jot_saved) == site.body and read(jot_state) == note(site.body),
                "saved note lost on cold boot")
        reviewed = open_review(phone, site)
        tap(phone, 340, 944, 2)
        typed = gui_fixture.gui["read_ppm"](phone.out / "typed.ppm")[2]
        blank = gui_fixture.gui["read_ppm"](phone.out / "blank.ppm")[2]
        phone.frame("note", lambda f: fraction(f, reviewed, android["SHEET"]) > 0.07
                    and fraction(f, typed, jot_field, 35) < 0.008
                    and fraction(f, blank, jot_field, 35) > 0.012)
        print(f"{arch}_APK_JOT_PASS")
    else:
        restore(phone, read, site)
        print(f"{arch}_APK_PREFERENCES_PASS")
    if site.home_icon:
        print(f"{arch}_APK_HOME_ICON_PASS")


def check(args, site):
    if args.arm:
        with tempfile.TemporaryDirectory(prefix="orbita-android-web-") as tmp:
            root = Path(tmp)
            create(root / "phone.img", 32)
            with arm["boot"](args, root, "android-web", site) as base:
                guest = arm_fixture.Guest(args, root, base)
                base.wait_for("ARM64 DHCP bound")
                guest.phone.settle()
                exercise(guest.phone, site, guest.read,
                         lambda path, data: guest.expect(path, lambda got: got == data),
                         guest.key, guest.line, args.library)
                text = base.log.read_text(errors="replace")
                require(text.count("Orbita Phone ARM64 EL1") == 1, "unexpected reboot")
                if site.third_party:
                    arm_fixture.check_native(text, review_only=True)
                elif site.choices or site.beacon or site.density or site.jot:
                    arm_fixture.check_native(text)
                require("ARM64 panic" not in text and "ARM64 fault" not in text, "guest error")
            if args.reboot:
                (root / "serial.log").write_bytes(b"")
                with arm["boot"](args, root, "android-reboot") as base:
                    guest = arm_fixture.Guest(args, root, base)
                    guest.phone.settle()
                    offline(guest.phone, guest.read, site, "ARM64")
                    text = base.log.read_text(errors="replace")
                    require("virtio-net" not in text and "DHCP bound" not in text, "unexpected NIC")
                    if site.third_party:
                        arm_fixture.check_native(text)
                    require("ARM64 panic" not in text and "ARM64 fault" not in text, "guest error")
        print("ARM64_APK_WEB_PASS")
    else:
        def x86(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            disk = android["Disk"](root, verifier, source=source, example=site.fixture, saved=site.installed)
            key, line, _, persisted = gui_fixture.actions(qmp, out, root, verifier, "web")
            exercise(phone, site, disk.read,
                     lambda path, data: persisted(path.removeprefix("/home/user/"), data),
                     key, line, args.library)
            android["check_log"](phone)
        def reboot(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            disk = android["Disk"](root, verifier, source=source, example=site.fixture, saved=site.installed)
            offline(phone, disk.read, site, "X86_64")
            android["check_log"](phone)
        gui_fixture.run(args, x86, network=True, portrait=True, cpus=2,
                        reboot=reboot if args.reboot else None, offline_reboot=True,
                        tls_peer_port=site.tls_peer.server_port if site.tls_peer else None)
        print("X86_64_APK_WEB_PASS")


def run(options, file, followup=None, tls_peer=None):
    with ThreadingHTTPServer(("127.0.0.1", 0), Download) as server:
        server.frames = getattr(options, "link_frames", False)
        server.fixture = file
        server.body = file.read_bytes()
        server.third_party = options.release
        server.jot = options.jot
        server.alias = options.alias
        server.pad = getattr(options, "pad", False)
        server.choices = getattr(options, "choices", False)
        server.density = getattr(options, "density", False)
        server.beacon = getattr(options, "beacon", False)
        server.home_icon = options.home_icon
        server.followup = followup.read_bytes() if followup else None
        if server.followup:
            server.installed, server.endpoint = links_saved, "/links.apk"
        elif server.choices:
            server.installed, server.endpoint = "/home/user/Android/dev.orbita.choices.apk", "/choices.apk"
        elif server.beacon:
            server.installed, server.endpoint = "/home/user/Android/dev.orbita.beacon.apk", "/beacon.apk"
        elif server.density:
            server.installed, server.endpoint = "/home/user/Android/dev.orbita.density.apk", "/density.apk"
        elif server.pad:
            server.installed, server.endpoint = "/home/user/Android/dev.orbita.pad.apk", "/pad.apk"
        elif options.alias:
            server.installed, server.endpoint = android["SAVED"], "/clicks.apk"
        elif options.release:
            server.installed, server.endpoint = release["SAVED"], "/hello.apk"
        elif options.jot:
            server.installed, server.endpoint = jot_saved, "/jot.apk"
        else:
            server.installed, server.endpoint = saved, "/transit.apk"
        server.delivered, server.requests = threading.Event(), []
        server.tls_peer = tls_peer
        if tls_peer:
            tls_peer.requests = server.requests
            tls_peer.delivered = threading.Event()
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            check(options, server)
        finally:
            server.shutdown()
            thread.join(timeout=5)


if __name__ == "__main__":
    parser = release["arguments"](__doc__)
    parser.add_argument("--reboot", action="store_true", help="also verify local state after restart")
    parser.add_argument("--home-icon", action="store_true",
                        help="cold boot offline, then tap the installed app on the home screen")
    parser.add_argument("--link-frames", action="store_true",
                        help="record QMP samples from the x86-64 --links confirmation sheet")
    parser.add_argument("--multidex", action="store_true",
                        help="use the same Jot activities split between two DEX files")
    parser.add_argument("--non-final-ids", action="store_true",
                        help="with --jot --multidex exercise non-final resource IDs in both DEX files")
    parser.add_argument("--library", action="store_true",
                        help="enter package review from the Downloads library")
    examples = parser.add_mutually_exclusive_group()
    examples.add_argument("--choices", action="store_true",
                          help="exercise native packed and sparse switch branches on five taps")
    examples.add_argument("--beacon", action="store_true",
                          help="check the four native bit and conversion operations on five taps")
    examples.add_argument("--density", action="store_true",
                          help="compare screen density with mdpi, hdpi and ldpi using native DEX float branches")
    examples.add_argument("--pad", action="store_true",
                          help="check hardware key callbacks in a focused Activity")
    examples.add_argument("--ecdsa", action="store_true",
                          help="install the Transit fixture signed with ECDSA P-256")
    examples.add_argument("--links", action="store_true",
                          help="approve ACTION_VIEW in Links, download the pinned MIT release "
                               "from a local fixture server, install and run it offline")
    examples.add_argument("--alias", action="store_true",
                          help="install an APK with an enabled launcher alias and test its real DEX class")
    examples.add_argument("--jot", action="store_true",
                          help="edit a test note, preview it, save it and cold boot")
    examples.add_argument("--release", action="store_true",
                        help="review the pinned MIT release, boot offline, then run in QEMU")
    parser.add_argument("--apk", type=Path, help="verified Hello World Self-Aware v1.1.0 release")
    parser.add_argument("--apksig", type=Path, help="Android apksig-8.8.2.jar")
    options = release["parse"](parser)
    if options.link_frames and (not options.links or options.arm):
        parser.error("--link-frames requires --links and the x86-64 phone")
    if options.choices:
        if options.home_icon or options.reboot:
            parser.error("--choices tests the five switch states in one boot")
        fixture = fixture.parent.parent / "choices/Choices.apk"
    if options.beacon:
        if options.home_icon or options.reboot:
            parser.error("--beacon exercises four sensor readings in one boot")
        fixture = fixture.parent.parent / "beacon/Beacon.apk"
    if options.density:
        if options.home_icon or options.reboot:
            parser.error("--density tests display comparisons in one boot")
        fixture = fixture.parent.parent / "density/Density.apk"
    if options.pad:
        if options.home_icon or options.reboot:
            parser.error("--pad tests foreground events in a single boot")
        fixture = fixture.parent.parent / "pad/Pad.apk"
    if options.ecdsa:
        fixture = fixture.with_name("Transit-EC.apk")
    if options.non_final_ids and not options.multidex:
        parser.error("--non-final-ids requires --jot --multidex")
    if options.multidex:
        if not options.jot:
            parser.error("--multidex requires --jot")
        jot = jot.with_name("Jot-ids.apk" if options.non_final_ids else "Jot-split.apk")
    if options.release or options.links:
        if not options.download and (options.apk is None or options.apksig is None):
            parser.error("supply --apk and --apksig, or explicitly request --download")
        options.reboot = True
        with tempfile.TemporaryDirectory(prefix="orbita-http-release-") as folder:
            release_file = release["fixtures"](options, Path(folder).resolve())
            if not options.verify_only:
                if options.links:
                    options.home_icon = True
                    run(options, links, release_file)
                else:
                    run(options, release_file)
    else:
        if options.download or options.verify_only or options.apk or options.apksig:
            parser.error("fixture options require --release or --links")
        options.home_icon |= options.alias
        options.reboot |= options.jot or options.home_icon
        run(options, alias if options.alias else (jot if options.jot else fixture))
        if options.choices:
            print("ARM64_APK_SWITCH_PASS" if options.arm else "X86_64_APK_SWITCH_PASS")
        if options.beacon:
            print("ARM64_APK_BEACON_PASS" if options.arm else "X86_64_APK_BEACON_PASS")
        if options.density:
            print("ARM64_APK_DENSITY_PASS" if options.arm else "X86_64_APK_DENSITY_PASS")
        if options.pad:
            print("ARM64_APK_KEYS_PASS" if options.arm else "X86_64_APK_KEYS_PASS")
        if options.ecdsa:
            print("ARM64_APK_ECDSA_PASS" if options.arm else "X86_64_APK_ECDSA_PASS")
        if options.multidex:
            print("ARM64_APK_MULTIDEX_PASS" if options.arm else "X86_64_APK_MULTIDEX_PASS")
        if options.non_final_ids:
            print("ARM64_APK_RESOURCE_IDS_PASS" if options.arm else "X86_64_APK_RESOURCE_IDS_PASS")
