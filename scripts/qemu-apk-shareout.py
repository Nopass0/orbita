#!/usr/bin/env python3
"""Send real ShareOut input to CopyText 1.0 on a disposable Orbita Phone.

The first boot installs two APKs from loopback. The cold boot has no NIC.
Cancel direct SEND, edit the text and use createChooser. Require separate
selection, Send and Copy actions and exact bytes saved by the guest editor.
Use a phone,test-kit kernel on x86-64 for the ring 3 event log.
"""
from http.server import ThreadingHTTPServer
from pathlib import Path
import re
import runpy
import tempfile
import threading

import arm_fixture
import check_android_native
import gui_fixture
from orbita_disk import create

HERE = Path(__file__).resolve().parent
copytext = runpy.run_path(str(HERE / "qemu-arm-copytext.py"))
web, android, release = copytext["web"], copytext["android"], copytext["release"]
tap, fraction, primary = copytext["tap"], copytext["fraction"], copytext["primary"]
require, contrast = arm_fixture.require, android["contrast"]
ACTION, RECEIVER, DOCUMENT = copytext["ACTION"], copytext["INSTALLED"], copytext["DOCUMENT"]
SENDER = "/home/user/Android/dev.orbita.shareout.apk"
SOURCE = HERE.parent / "crates/orbita-apk/tests/shareout/ShareOut.apk"
TEXT = "orbita 69"
ENTRY = (61, 441, 222, 483)
PAYLOAD = (29, 293, 203, 312)
GRID = android["mobile"]["GRID"]
SHEET = android["SHEET"]
DOWNLOADS = f"{web['source']}\n{web['next_source']}".encode()
# (service calls, metered steps) for the two D8 fixtures. ShareOut's
# constructor, onCreate, direct SEND and chooser (including the late
# putExtra) must all precede the CopyText constructor and onCreate.
EVENTS = ((2, 2), (13, 17), (19, 22), (23, 28), (2, 2), (22, 30))


def verify(args, root):
    receiver = copytext["verified"](args, root)
    # The same pinned ApkVerifier checks our own D8 fixture as data.
    sender = root / "sender.apk"
    sender.write_bytes(SOURCE.read_bytes())
    example = runpy.run_path(str(HERE / "build-android-example.py"))
    example["build"](root, sender, verify_only=True)
    return receiver, sender.read_bytes()


def audit(log, arm, count, *, final=True):
    """Count native events at the input boundary, including before consent."""
    require("panic" not in log.lower(), "guest panic")
    if arm:
        require(log.count("Orbita Phone ARM64 EL1") == 1, "unexpected ARM64 reset")
        for error in ("ARM64 fault", "disk error", "incomplete", "flushed=false"):
            require(error not in log, f"ARM64 guest error: {error}")
        events = [tuple(map(int, m.groups())) for line in log.splitlines()
                  if (m := arm_fixture.EVENT.fullmatch(line))]
    else:
        totals = check_android_native.check(log, review_only=count == 0, require_compute=count == 6)
        events = [tuple(map(int, m.groups()[1:4])) for line in log.splitlines()
                  if (m := check_android_native.ENTRY.search(line))]
    require(tuple(e[1:] for e in events) == EVENTS[:count],
            f"expected {EVENTS[:count]} before the next action, got {events}")
    require(len({e[0] for e in events[:4]}) <= 1, "sender image changed")
    if count == len(EVENTS):
        require(events[4][0] == events[5][0] != events[0][0], "wrong receiver image")
    if arm and (final or not count):
        arm_fixture.check_native(log, review_only=count == 0)
    if not arm and final and count:
        print("X86_64_APK_RING3_PASS events=%d services=%d compute=%d elapsed_ms=%d" % totals)


def unchanged(site, read):
    require(read(web["source"]) == read(RECEIVER) == site.receiver, "CopyText changed")
    require(read(web["next_source"]) == read(SENDER) == site.sender, "ShareOut changed")
    require(read(web["index"]) == DOWNLOADS, "unexpected download index")
    require(site.requests == ["/copy.apk", "/sender.apk"], "unexpected browser requests")


def home(phone, name, reference):
    phone.swipe(236, 1035, 237, 650)
    return phone.frame(name, lambda f: fraction(f, reference, GRID) < 0.025)


def install(phone, site, read, expect, key, line):
    def confirm(name, saved):
        review = phone.frame(name + "-review", lambda f: primary(f, ACTION)
                             and fraction(f, saved, SHEET) > 0.07)
        require(read(site.installed) is None, "installed before approval")
        tap(phone, 340, 944, 2)
        expect(site.installed, site.body)
        phone.frame(name + "-installed", lambda f: fraction(f, review, SHEET, 35) > 0.022)

    saved = web["download"](phone, site, read, expect, key, line, False)
    confirm("receiver", saved)
    # Return to the browser without opening the receiver. A new tab avoids
    # treating the previous download's Save/Open button as a fresh offer.
    before = gui_fixture.gui["read_ppm"](phone.out / "home.ppm")[2]
    home(phone, "install-home", before)
    tap(phone, 74, 337, 3)
    phone.frame("browser-again", lambda f: fraction(f, before, GRID) > 0.5)
    site.endpoint, site.body, site.installed = "/sender.apk", site.sender, SENDER
    site.delivered.clear()
    key("ctrl", "t")
    phone.settle(3)
    key("ctrl", "l")
    phone.settle()
    line(f"http://10.0.2.2:{site.server_port}{site.endpoint}")
    require(site.delivered.wait(40), "browser never requested ShareOut")
    phone.settle(2)
    offer = phone.frame("sender-offer", lambda f: primary(f, (123, 550, 357, 605)))
    require(read(web["next_source"]) is None and read(SENDER) is None, "unexpected auto-save")
    tap(phone, 239, 593, 2)
    expect(web["next_source"], site.sender)
    expect(web["index"], DOWNLOADS)
    saved = phone.frame("sender-saved", lambda f: fraction(f, offer, web["center"], 35) > 0.008)
    tap(phone, 239, 593, 2)
    confirm("sender", saved)
    unchanged(site, read)


def exercise(phone, site, read, expect, key, line):
    def check(count):
        audit(phone.log.read_text(errors="replace"), site.arm, count, final=False)

    def picker(name, y, typed):
        tap(phone, 240, y, 4)
        return phone.frame(name, lambda f: fraction(f, typed, SHEET, 22) > 0.10
                           and contrast(f, (77, 934, 393, 994), 36) > 60)

    unchanged(site, read)
    require(read(DOCUMENT) is None, "unexpected editor document")
    review = web["open_review"](phone, site)
    check(0)
    tap(phone, 340, 944, 3)
    blank = phone.frame("sender", lambda f: not primary(f, ACTION)
                        and fraction(f, review, SHEET) > 0.07
                        and contrast(f, (159, 500, 322, 610), 45) > 150)
    check(2)
    tap(phone, 240, 462, 2)
    phone.frame("keyboard", lambda f: fraction(f, blank, (17, 768, 461, 961)) > 0.18)
    line("cancel 10")
    phone.settle(3)
    first = phone.frame("direct-text", lambda f: fraction(f, blank, ENTRY, 35) > 0.012)
    picker("direct-picker", 586, first)
    check(3)
    tap(phone, 425, 862, 4)
    phone.frame("cancelled", lambda f: fraction(f, first, SHEET, 25) < 0.015
                and fraction(f, first, ENTRY, 30) < 0.008)
    check(3)

    tap(phone, 240, 462, 2)
    key("ctrl", "a")
    line(TEXT)
    phone.settle(3)
    typed = phone.frame("chooser-text", lambda f: fraction(f, first, ENTRY, 35) > 0.012)
    chosen = picker("chooser-picker", 524, typed)
    check(4)
    tap(phone, 240, 968, 4)
    pending = phone.frame("confirm", lambda f: primary(f, ACTION)
                          and fraction(f, chosen, android["CARD"], 35) > 0.1
                          and contrast(f, (29, 174, 303, 192), 50) > 120  # recipient
                          and contrast(f, (29, 238, 303, 256), 50) > 100  # sender
                          and contrast(f, PAYLOAD, 50) > 120)
    check(4)
    tap(phone, 340, 944, 2)
    reply = phone.frame("reply", lambda f: primary(f, ACTION)
                        and fraction(f, pending, (32, 218, 310, 351), 35) > 0.035
                        and fraction(f, pending, PAYLOAD, 30) < 0.005)
    check(6)
    # CopyText has written only its private reply. Export it explicitly.
    tap(phone, 340, 944, 2)
    phone.frame("exported", lambda f: not primary(f, ACTION)
                and fraction(f, reply, copytext["FIELD"], 35) > 0.07)
    shortcut = gui_fixture.gui["read_ppm"](phone.out / "shortcut.ppm")[2]
    home(phone, "home-again", shortcut)
    tap(phone, 404, 355, 3)
    editor = phone.frame("editor", lambda f: fraction(f, shortcut, GRID) > 0.5)
    key("ctrl", "v")
    phone.settle(2)
    phone.frame("pasted", lambda f: fraction(f, editor, (13, 110, 94, 142), 28) > 0.04)
    key("ctrl", "s")
    # No host clipboard or injected editor text. The chooser branch overwrites
    # EXTRA_TEXT with "changed" after startActivity. Neither that value nor
    # the cancelled draft may reach the new document.
    expect(DOCUMENT, TEXT.encode())
    phone.settle()
    phone.frame("document-saved")
    require(read(DOCUMENT) == TEXT.encode(), "incorrect text snapshot")
    unchanged(site, read)


def check_boot(log, site, online):
    if site.arm:
        restores = [s for s in log.splitlines() if s.startswith("ARM64 OrbitaFS restored=")]
        count = "0" if online else "[1-9][0-9]*"
        require(len(restores) == 1 and re.fullmatch(f"ARM64 OrbitaFS restored={count} failed=0",
                                                   restores[0]), "unexpected OrbitaFS restore")
        for marker in ("virtio-net", "DHCP bound"):
            require(log.count(marker) == int(online), f"unexpected network state: {marker}")
        expected = [f"ARM64 HTTP status=200 bytes={len(apk)}"
                    for apk in (site.receiver, site.sender)] if online else []
        require([s for s in log.splitlines() if s.startswith("ARM64 HTTP ")] == expected,
                "unexpected HTTP traffic")
    else:
        require(re.findall(r"network inventory pci_nics=([0-9]+) ", log) == [str(int(online))],
                "wrong NIC count")
    audit(log, site.arm, 0 if online else len(EVENTS))


def run(args, site, folder):
    if args.arm:
        create(folder / "phone.img", 32)
        for online, stage in ((True, install), (False, exercise)):
            name = "shareout-install" if online else "shareout-offline"
            (folder / "serial.log").write_bytes(b"")
            with arm_fixture.arm["boot"](args, folder, name, site if online else None) as base:
                guest = arm_fixture.Guest(args, folder, base)
                if online:
                    base.wait_for("ARM64 DHCP bound")
                guest.phone.settle()
                stage(guest.phone, site, guest.read,
                      lambda path, data: guest.expect(path, lambda b: b == data),
                      guest.key, guest.line)
            check_boot(base.log.read_text(errors="replace"), site, online)
        require(guest.read(DOCUMENT) == TEXT.encode(), "saved text changed after shutdown")
    else:
        def stage(action, qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            read = android["Disk"](root, verifier).read
            key, line, _, persisted = gui_fixture.actions(qmp, out, root, verifier, "shareout")
            action(phone, site, read,
                   lambda path, data: persisted(path.removeprefix("/home/user/"), data), key, line)
            android["check_log"](phone)

        gui_fixture.run(args, lambda *ctx: stage(install, *ctx), network=True, portrait=True,
                        cpus=2, reboot=lambda *ctx: stage(exercise, *ctx), offline_reboot=True)
        check_boot((args.out / "serial.log").read_text(errors="replace"), site, True)
        check_boot((args.out / "reboot.log").read_text(errors="replace"), site, False)


if __name__ == "__main__":
    parser = release["phone_arguments"](__doc__)
    parser.add_argument("--apk", type=Path, required=True, help="original CopyText 1.0 release")
    parser.add_argument("--apksig", type=Path, required=True, help="Android apksig-8.8.2.jar")
    parser.add_argument("--verify-only", action="store_true", help="verify both APKs without QEMU")
    options = release["parse"](parser)
    with tempfile.TemporaryDirectory(prefix="orbita-shareout-") as temp:
        root = Path(temp).resolve()
        receiver, sender = verify(options, root)
        if options.verify_only:
            raise SystemExit(0)
        with ThreadingHTTPServer(("127.0.0.1", 0), web["Download"]) as server:
            server.arm, server.home_icon = options.arm, True
            server.receiver, server.sender = receiver, sender
            server.endpoint, server.body, server.installed = "/copy.apk", receiver, RECEIVER
            server.delivered, server.requests = threading.Event(), []
            worker = threading.Thread(target=server.serve_forever, daemon=True)
            worker.start()
            try:
                run(options, server, root)
            finally:
                server.shutdown()
                worker.join(timeout=5)
            require(server.requests == ["/copy.apk", "/sender.apk"], "unexpected HTTP requests")
        arch = "ARM64" if options.arm else "X86_64"
        print(f"{arch}_APK_SHAREOUT_PASS sender={len(sender)} copytext={len(receiver)} "
              f"text={len(TEXT.encode())}", flush=True)
