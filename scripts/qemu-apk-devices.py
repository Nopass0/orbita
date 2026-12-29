#!/usr/bin/env python3
"""Test Android device snapshots, configuration and Intent values in an Orbita phone.

--offline tests private storage with no network on either boot. Other
scenarios fetch one D8 fixture over local HTTP. A private serial channel
supplies power telemetry. No host profile or physical modem is accessed.
"""
from contextlib import ExitStack, closing
from functools import partial
from types import SimpleNamespace
from http.server import ThreadingHTTPServer
from pathlib import Path
import hashlib
import json
import runpy
import socket
import subprocess
import tempfile
import threading

import arm_fixture
import check_android_native
import gui_fixture
import orbita_devices

HERE = Path(__file__).resolve().parent
pin = runpy.run_path(str(HERE / "qemu-apk-pin.py"))
device = runpy.run_path(str(HERE / "qemu-devices.py"))
marker = device["marker"]
web, android = pin["web"], pin["android"]
tap, require = pin["tap"], pin["require"]
fraction, primary = pin["fraction"], pin["primary"]


def configuration_changed(dark, light):
    # The palette itself inverts the pixels. Compare the glyph masks, not
    # RGB values. Only "Dark" → "Light" should differ on this fixed device.
    def distance(left, top, right, bottom, minimum):
        positions = [3 * (row * 480 + x) for row in range(top, bottom) for x in range(left, right)]
        old = {i for i in positions if dark[i] >= 145}
        new = {i for i in positions if light[i] <= 125}
        require(min(len(old), len(new)) >= minimum, "missing viewport text")
        return len(old ^ new) / len(old | new)

    require(distance(42, 416, 300, 511, 850) < .07, "viewport numbers changed with theme")
    require(distance(42, 518, 110, 542, 135) < .07, "orientation changed")
    require(distance(110, 518, 200, 542, 80) > .65, "theme callback did not update the label")
    require(distance(42, 542, 95, 565, 18) < .10, "language changed")


def change_theme(phone, initial):
    mobile = android["mobile"]
    phone.swipe(449, 9, 452, 430)
    phone.settle(2)
    right = phone.frame("controls", lambda f: mobile["brightness_at"](f, dimmed=False))
    tap(phone, *mobile["THEME_TILE"], 3)
    phone.frame("controls-light", lambda f: fraction(f, right, mobile["GRID"]) > .58
                and mobile["intensity"](f, mobile["PANEL_BACKDROP"]) > 150)
    phone.swipe(238, 1024, 240, 536)
    phone.settle(3)
    # No tap on Refresh: the activity's onConfigurationChanged handler
    # must replace Dark with Light by itself after the panel is dismissed.
    light = phone.frame("light", lambda f: mobile["intensity"](f, (75, 310, 405, 750)) > 150)

    configuration_changed(initial, light)


def battery(phone, station, initial):
    def publish(value, match):
        offset = len(phone.log.read_text(errors="replace"))
        with station.lock:
            station.battery = value
            station.send([station.power()])
        marker(phone, match, offset)
        phone.settle(2)

    row = pin["buttons"](initial)[-1]
    area = (46, row - 133, 434, row - 36)
    publish((12, True), "percent: 12, direction: Charging")
    phone.frame("snapshot", lambda f: fraction(f, initial, area, 32) < .001)
    tap(phone, 240, row, 3)
    charging = phone.frame("charging", lambda f: fraction(f, initial, area, 32) > .005)
    publish((0, False), "percent: 0")
    tap(phone, 240, row, 3)
    zero = phone.frame("zero", lambda f: fraction(f, charging, area, 32) > .005)
    publish(None, "battery None")
    tap(phone, 240, row, 3)
    phone.frame("absent", lambda f: fraction(f, zero, area, 32) > .005)


def envelope(phone, initial):
    # The signed example copies text and scalar values, edits both copies,
    # then uses a local explicit intent. Compare both widgets and Back.
    row = pin["buttons"](initial)[-1]
    area = (45, 406, 435, 627)
    tap(phone, 240, row, 3)
    detail = phone.frame("preview", lambda f: len(pin["buttons"](f)) == 1
                         and fraction(f, initial, area, 16) > .04)
    tap(phone, 240, pin["buttons"](detail)[0], 3)
    phone.frame("editor", lambda f: pin["buttons"](f) == [row]
                and fraction(f, initial, area, 22) < .002)


def palette(phone, initial):
    # Inspect the application's message row below the trusted caption.
    # Rasterized edges blend with the background, so count solid interiors.
    def colors(frame):
        mint = warm = 0
        for y in range(808, 960):
            offset = 3 * (480 * y + 105)
            data = frame[offset:offset + 3 * 270]
            for r, g, b in zip(data[::3], data[1::3], data[2::3]):
                mint += g > 166 and b > r + 49 and g > b + 11
                warm += r > 180 and r > g + 45 and g > b + 24
        return mint > 12 and warm > 12

    require(not colors(initial), "preexisting palette message")
    phone.tap(240, pin["buttons"](initial)[0])
    phone.frame("palette", colors)
    phone.frame("dismissed", lambda f: not colors(f)
                and fraction(f, initial, (74, 809, 405, 962), 20) < .004)


POCKET = "/home/user/Android/.storage/dev.orbita.pocket.prs"
SELF_APK = "/home/user/Android/.storage/dev.orbita.selfapk.prs"


def pocket_record(site, value):
    # Match all bytes, including the identity of the installed archive,
    # the 0 preferences and the two tree nodes in their canonical order.
    package, folder = b"dev.orbita.pocket", b"settings"
    name = folder + b"/counter.bin"
    return (b"ORBPREF\x02" + bytes([len(package)]) + package
            + hashlib.sha256(site.body).digest() + bytes([0, 2, len(folder)]) + folder
            + bytes([0, len(name)]) + name + bytes([1, 1, 0, value]))


def proof_record(site, count):
    # The SHA binds this snapshot to one exact installation. The three
    # integers must also come from DEX code reading the original APK.
    package = b"dev.orbita.selfapk"
    return (b"ORBPREF\x01" + bytes([len(package)]) + package
            + hashlib.sha256(site.body).digest() + b"\x03"
            + b"\x05proof\x05bytes\x00" + len(site.body).to_bytes(4, "little")
            + b"\x05proof\x06header\x00" + site.body[:4]
            + b"\x05proof\x05reads\x00" + count.to_bytes(4, "little"))


def counter(site):
    if site.endpoint == "/selfapk.apk":
        return SELF_APK, proof_record
    require(site.endpoint == "/pocket.apk", "not a counter fixture")
    return POCKET, pocket_record


def counter_save(phone, site, frame, expect, value):
    row = pin["buttons"](frame)[0]
    tap(phone, 240, row, 3)
    path, record = counter(site)
    expect(path, record(site, value))
    phone.frame("counter-" + str(value), lambda f: pin["buttons"](f) == [row]
                and fraction(f, frame, (39, row - 98, 244, row - 28), 25) > .001)


NOTE = "/home/user/Android/.storage/dev.orbita.bytes.prs"
JOURNAL = "/home/user/Android/.storage/dev.orbita.application.prs"


def note_record(site):
    package, name, value = b"dev.orbita.bytes", b"note.txt", "Привет, Orbita!".encode()
    return (b"ORBPREF\x02" + bytes([len(package)]) + package
            + hashlib.sha256(site.body).digest() + bytes([0, 1, len(name)]) + name
            + bytes([1]) + len(value).to_bytes(2, "little") + value)


def journal_record(site, count):
    package = b"dev.orbita.application"
    return (b"ORBPREF\x01" + bytes([len(package)]) + package
            + hashlib.sha256(site.body).digest() + b"\x02\x07journal\x08launches\x00"
            + count.to_bytes(4, "little") + b"\x07journal\x05owner\x02"
            + len(package).to_bytes(2, "little") + package)


def journal(phone, site, initial, read, expect, count):
    # The two windows display a different title and action. Neither of
    # these local intents may re-run the application start callback.
    record = journal_record(site, count)
    expect(JOURNAL, record)
    row = pin["buttons"](initial)[0]
    area = (39, row - 169, 370, row + 17)
    tap(phone, 240, row, 3)
    second = phone.frame(f"next-{count}", lambda f: pin["buttons"](f) == [row]
                         and fraction(f, initial, area, 25) > .012)
    require(read(JOURNAL) == record, "nested intent ran Application twice")
    tap(phone, 240, row, 3)
    phone.frame(f"back-{count}", lambda f: pin["buttons"](f) == [row]
                and fraction(f, initial, area, 25) < .002
                and fraction(f, second, area, 25) > .012)
    require(read(JOURNAL) == record, "Back ran Application twice")


def exercise(phone, site, read, expect, key, line, station, *, arm=False):
    if station:
        marker(phone, "battery Some(Battery { percent: 87")
    saved = web["download"](phone, site, read, expect, key, line, False)
    action = pin["content"]["action"]
    review = phone.frame("review", lambda f: primary(f, action)
                         and fraction(f, saved, android["SHEET"]) > .07)
    require(read(site.installed) is None, "review installed the fixture")
    tap(phone, 340, 944, 2)
    expect(site.installed, site.body)
    phone.frame("installed", lambda f: fraction(f, review, android["SHEET"], 35) > .022)
    if arm:
        arm_events(phone.log.read_text(errors="replace"), offline=False, review_only=True)
    tap(phone, 340, 944, 3)
    initial = phone.frame("initial", lambda f: len(pin["buttons"](f)) == 1 and not primary(f, action))
    if station:
        battery(phone, station, initial)
    elif site.endpoint == "/envelope.apk":
        envelope(phone, initial)
    elif site.endpoint == "/tint.apk":
        palette(phone, initial)
    elif site.endpoint in ("/pocket.apk", "/selfapk.apk"):
        path, _ = counter(site)
        require(read(path) is None, "private state before Save")
        counter_save(phone, site, initial, expect, 1)
    elif site.endpoint == "/bytes.apk":
        require(read(NOTE) is None, "unexpected note before Save")
        row = pin["buttons"](initial)[0]
        tap(phone, 240, row, 3)
        expect(NOTE, note_record(site))
        phone.frame("note", lambda f: pin["buttons"](f) == [row]
                    and fraction(f, initial, (39, row - 86, 240, row - 27), 25) > .008)
    elif site.endpoint == "/application.apk":
        journal(phone, site, initial, read, expect, 1)
    elif site.endpoint == "/route.apk":
        row = pin["buttons"](initial)[0]
        tap(phone, 240, row, 2)
        phone.frame("ethernet", lambda f: route_text(f, True))
    else:
        change_theme(phone, initial)
    require(read(site.installed) == read(web["source"]) == site.body, "fixture changed")
    require(site.requests == [site.endpoint], "unexpected network activity")
    if not arm:
        android["check_log"](phone)
        print("X86_64_APK_DEVICES_PASS " + site.endpoint, flush=True)


def route_text(frame, online):
    # The single row is "Offline" or "Default route: Ethernet". Check
    # visibility at the left and independently look for the longer suffix.
    rows = pin["buttons"](frame)
    if len(rows) != 1:
        return False
    y = rows[0]
    visible = android["contrast"](frame, (42, y - 80, 119, y - 30), 62)
    suffix = android["contrast"](frame, (145, y - 80, 280, y - 30), 62)
    return visible > 70 and (suffix > 60 if online else suffix < 10)


def modem(station, stream):
    with stream.makefile("rb") as reader, stream.makefile("wb") as writer:
        try:
            station.serve(reader, writer)
        except OSError:
            pass


def restore_counter(phone, site, read, expect, *, downloaded=True):
    prior = gui_fixture.gui["read_ppm"](phone.out / "counter-1.ppm")[2]
    row = pin["buttons"](prior)[0]
    frame = phone.frame("restored", lambda f: pin["buttons"](f) == [row]
                        and fraction(f, prior, (39, row - 98, 244, row - 28), 25) < .0008)
    path, record = counter(site)
    require(read(path) == record(site, 1), "lost private state")
    counter_save(phone, site, frame, expect, 2)
    require(site.requests == ([site.endpoint] if downloaded else []), "unexpected second download")


def arm_events(text, *, offline, review_only=False):
    require(text.count("Orbita Phone ARM64 EL1") == 1, "unexpected phone restart")
    for marker in ("ARM64 panic", "ARM64 fault", "flushed=false", "disk error"):
        require(marker not in text, "phone fault or failed persistence")
    if offline:
        require("virtio-net" not in text and "DHCP bound" not in text, "unexpected NIC")
    else:
        require("ARM64 DHCP bound" in text, "missing network at download")
    arm_fixture.check_native(text, review_only=review_only)
    if review_only:
        return None
    rows = [tuple(map(int, match.groups())) for line in text.splitlines()
            if (match := arm_fixture.EVENT.fullmatch(line))]
    return counter_events(rows)


def counter_events(rows):
    # Constructor, onCreate and the single explicit tap each receive their
    # own Budget, hence three protected entries on each boot.
    require(len(rows) == 3 and len({row[0] for row in rows}) == 1,
            "expected a constructor, onCreate and one save")
    require(rows[0][1:] == (2, 2) and all(calls > 2 for _, calls, _ in rows[1:]),
            "unexpected constructor or empty action")
    return rows


def arm_counter(args, site):
    """Install from the browser once, then re-read the same OrbitaFS without a NIC."""
    path, record = counter(site)
    with tempfile.TemporaryDirectory(prefix="orbita-" + args.example + "-") as tmp:
        root = Path(tmp)
        web["create"](root / "phone.img", 32)
        results = {}
        for name, online in (("install", site), ("reopen", None)):
            offline = online is None
            if offline:
                (root / "serial.log").write_bytes(b"")
            with web["arm"]["boot"](args, root, args.example + "-" + name, online) as base:
                guest = arm_fixture.Guest(args, root, base)
                phone = guest.phone
                if not offline:
                    base.wait_for("ARM64 DHCP bound")
                phone.settle()

                def expect(path, data):
                    guest.expect(path, lambda got: got == data)

                if offline:
                    require(guest.read(path) == record(site, 1), "wrong state after reboot")
                    require(guest.read(site.installed) == guest.read(web["source"]) == site.body,
                            "APK missing or altered on reboot")
                    android["review"](phone, True)
                    arm_events(phone.log.read_text(errors="replace"), offline=True, review_only=True)
                    tap(phone, 340, 944, 3)
                    restore_counter(phone, site, guest.read, expect)
                else:
                    exercise(phone, site, guest.read, expect, guest.key, guest.line, None, arm=True)
                require(guest.read(path) == record(site, 2 if offline else 1),
                        "wrong private record after save")
                require(guest.read(site.installed) == guest.read(web["source"]) == site.body,
                        "APK changed after save")
                results[name] = arm_events(phone.log.read_text(errors="replace"), offline=offline)
        require(site.requests == [site.endpoint], "expected one APK request across two boots")
        require(results["install"][0][0] == results["reopen"][0][0], "native image size changed")
        results["apk_sha256"] = hashlib.sha256(site.body).hexdigest()
        results["record_bytes"] = len(record(site, 2))
        (args.out / "result.json").write_text(json.dumps(results, indent=2) + "\n")
        marker = "OWN_SOURCE" if args.example == "selfapk" else "PRIVATE_FILES"
        print(f"ARM64_APK_{marker}_REBOOT_PASS", flush=True)


def offline_counter(args, fixture, installed):
    """Exercise the signed APK and the exact same disk across two boots without a NIC."""
    name = args.example
    source = "/home/user/Загрузки/" + fixture.name
    seed = "seed-android-" + name
    site = SimpleNamespace(body=fixture.read_bytes(), endpoint=f"/{name}.apk", requests=[])
    path, record = counter(site)
    results = []

    def session(phone, read, expect, restored):
        def audit(review):
            text = phone.log.read_text(errors="replace")
            if args.arm:
                return arm_events(text, offline=True, review_only=review)
            check_android_native.check(text, review_only=review)
            if not review:
                rows = [tuple(map(int, m.groups()[1:4])) for m in check_android_native.ENTRY.finditer(text)]
                return counter_events(rows)

        require(read(source) == site.body, "source APK changed")
        require(read(installed) == (site.body if restored else None), "unexpected installation")
        require(read(path) == (record(site, 1) if restored else None), "unexpected storage on boot")
        review = android["review"](phone, restored)
        if not restored:
            require(read(installed) is None, "review installed the fixture")
            audit(True)
            tap(phone, 340, 944, 2)
            expect(installed, site.body)
            phone.frame("installed", lambda f: fraction(f, review, android["SHEET"], 35) > .022)
        audit(True)
        tap(phone, 340, 944, 3)
        if restored:
            restore_counter(phone, site, read, expect, downloaded=False)
        else:
            initial = phone.frame("initial", lambda f: len(pin["buttons"](f)) == 1
                                  and not primary(f, pin["content"]["action"]))
            require(read(path) is None, "private state before Save")
            counter_save(phone, site, initial, expect, 1)
        require(read(path) == record(site, 2 if restored else 1), "wrong private record")
        require(read(source) == read(installed) == site.body, "APK changed after Save")
        results.append(audit(False))

    if args.arm:
        with tempfile.TemporaryDirectory(prefix="orbita-counter-") as tmp:
            root = Path(tmp)
            subprocess.run([args.verifier, seed, root / "phone.img"], check=True, timeout=15)
            for restored, suffix in ((False, "install"), (True, "reopen")):
                if restored:
                    (root / "serial.log").write_bytes(b"")
                with web["arm"]["boot"](args, root, name + "-" + suffix) as base:
                    guest = arm_fixture.Guest(args, root, base)
                    guest.phone.settle()
                    session(guest.phone, guest.read,
                            lambda k, v: guest.expect(k, lambda got: got == v), restored)
    else:
        def boot(qmp, out, root, verifier, *, restored=False):
            phone = android["Phone"](qmp, out, root)
            disk = android["Disk"](root, verifier, source=source, example=fixture, saved=installed)
            _, _, _, check = gui_fixture.actions(qmp, out, root, verifier, name)
            session(phone, disk.read, lambda k, v: check(k.removeprefix("/home/user/"), v), restored)

        gui_fixture.run(args, boot, seed=seed, network=False, portrait=True, cpus=2,
                        reboot=partial(boot, restored=True))
    require(len(results) == 2 and results[0][0][0] == results[1][0][0], "native image size changed")
    print("OFFLINE_COUNTER_PASS", name, flush=True)


def run(args):
    name = args.example
    filename = "SelfApk.apk" if name == "selfapk" else f"{name.title()}.apk"
    fixture = pin["FIXTURES"] / name / filename
    installed = f"/home/user/Android/dev.orbita.{name}.apk"
    if args.offline:
        return offline_counter(args, fixture, installed)
    with ExitStack() as stack:
        site = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), web["Download"]))
        site.body, site.endpoint, site.installed = fixture.read_bytes(), f"/{name}.apk", installed
        site.delivered, site.requests = threading.Event(), []
        station = None
        devices, fds = (), ()
        if name == "charge":
            station = orbita_devices.Modem()
            local, remote = socket.socketpair(socket.AF_UNIX, socket.SOCK_STREAM)
            stack.enter_context(closing(local))
            stack.enter_context(closing(remote))
            worker = threading.Thread(target=modem, args=(station, local), daemon=True)
            worker.start()
            fds = (remote.fileno(),)
            devices = orbita_devices.arguments(f"socket,id=at,fd={fds[0]}")

        def guest(qmp, out, root, verifier):
            if station:
                remote.close()
            phone = android["Phone"](qmp, out, root)
            disk = android["Disk"](root, verifier, source=web["source"], example=fixture, saved=installed)
            key, line, _, check = gui_fixture.actions(qmp, out, root, verifier, name)
            exercise(phone, site, disk.read,
                     lambda path, data: check(path.removeprefix("/home/user/"), data),
                     key, line, station)

        def offline(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            disk = android["Disk"](root, verifier, source=web["source"], example=fixture, saved=installed)
            disk.expect(True)
            android["review"](phone, True)
            tap(phone, 340, 944, 3)
            if name in ("bytes", "application"):
                _, _, _, check = gui_fixture.actions(qmp, out, root, verifier, name)
                prior = gui_fixture.gui["read_ppm"](
                    out / ("note.ppm" if name == "bytes" else "initial.ppm"))[2]
                row = pin["buttons"](prior)[0]
                area = (39, row - 86, 240, row - 27)
                if name == "bytes":
                    phone.frame("note-restored", lambda f: pin["buttons"](f) == [row]
                                and fraction(f, prior, area, 25) < .001)
                    require(disk.read(NOTE) == note_record(site), "lost UTF-8 note")
                else:
                    frame = phone.frame("restarted", lambda f: pin["buttons"](f) == [row]
                                        and fraction(f, prior, area, 25) > .001)
                    journal(phone, site, frame, disk.read,
                            lambda path, data: check(path.removeprefix("/home/user/"), data), 2)
                disk.expect(True)
                require(site.requests == [site.endpoint], "unexpected second download")
                android["check_log"](phone)
                print(f"APK_{name.upper()}_REBOOT_PASS", flush=True)
                return
            if name in ("pocket", "selfapk"):
                _, _, _, check = gui_fixture.actions(qmp, out, root, verifier, name)
                restore_counter(phone, site, disk.read,
                                lambda path, data: check(path.removeprefix("/home/user/"), data))
                disk.expect(True)
                android["check_log"](phone)
                marker = "OWN_SOURCE" if name == "selfapk" else "PRIVATE_FILES"
                print(f"APK_{marker}_REBOOT_PASS", flush=True)
                return
            frame = phone.frame("offline", lambda f: route_text(f, False))
            online = gui_fixture.gui["read_ppm"](out / "ethernet.ppm")[2]
            row = pin["buttons"](frame)[0]
            require(fraction(frame, online, (43, row - 80, 315, row - 30), 30) > .009,
                    "offline label did not change")
            tap(phone, 240, row, 3)
            phone.frame("still-offline", lambda f: route_text(f, False))
            disk.expect(True)
            require(site.requests == [site.endpoint], "unexpected request from offline guest")
            android["check_log"](phone)
            print("APK_NETWORK_OFFLINE_REBOOT_PASS", flush=True)

        host = threading.Thread(target=site.serve_forever, daemon=True)
        host.start()
        try:
            if args.arm:
                arm_counter(args, site)
                return
            reboot = name in ("route", "pocket", "selfapk", "bytes", "application")
            gui_fixture.run(args, guest, network=True, portrait=True, cpus=2,
                            devices=devices, pass_fds=fds,
                            reboot=offline if reboot else None, offline_reboot=reboot)
        finally:
            site.shutdown()
            host.join(timeout=3)
            if station:
                remote.close()
                worker.join(timeout=3)


def arguments():
    parser = web["release"]["phone_arguments"](__doc__)
    parser.add_argument("--offline", action="store_true",
                        help="seed Pocket or SelfApk on a fresh disk and disable both guest NICs")
    mode = parser.add_mutually_exclusive_group()
    parser.set_defaults(example="viewport")
    mode.add_argument("--bytes", action="store_const", dest="example", const="bytes",
                      help="verify raw UTF-8 file bytes and the same note after cold restart")
    mode.add_argument("--application", action="store_const", dest="example", const="application",
                      help="verify Application.onCreate across two Activities and a cold restart")
    mode.add_argument("--self-apk", action="store_const", dest="example", const="selfapk",
                      help="read the installed APK on two boots and check the exact ZIP header")
    mode.add_argument("--pocket", action="store_const", dest="example", const="pocket",
                      help="write a private file, reboot offline and verify it before a second write")
    mode.add_argument("--route", action="store_const", dest="example", const="route",
                      help="check ACCESS_NETWORK_STATE on Ethernet and after an offline reboot")
    mode.add_argument("--battery", action="store_const", dest="example", const="charge",
                      help="test BatteryManager instead of configuration")
    mode.add_argument("--envelope", action="store_const", dest="example", const="envelope",
                      help="test Bundle snapshots across two activities")
    mode.add_argument("--tint", action="store_const", dest="example", const="tint",
                      help="test a signed DEX foreground-colored Toast")
    args = web["release"]["parse"](parser)
    if args.offline and args.example not in ("pocket", "selfapk"):
        parser.error("--offline requires --pocket or --self-apk")
    if args.arm and args.example not in ("pocket", "selfapk"):
        parser.error("ARM64 requires --pocket or --self-apk")
    return args


if __name__ == "__main__":
    run(arguments())
