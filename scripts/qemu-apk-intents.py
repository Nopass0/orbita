#!/usr/bin/env python3
"""Exercise VIEW, DocumentsUI and SEND on one offline x86-64 Orbita Phone.

Use a phone,test-kit kernel and the matching gui_workflow_disk. Only pre-signed
repository examples enter Downloads. Cancel the URL and directory prompts,
then send a test line to Echo and save the result through the guest editor.
Folders uses the Intent copy constructor. Album uses createChooser for VIEW.
These fixtures do not request CATEGORY_BROWSABLE.
"""
from pathlib import Path
import re
import runpy

import check_android_native
import gui_fixture

HERE = Path(__file__).resolve().parent
album = runpy.run_path(str(HERE / "qemu-apk-chooser.py"))
share = runpy.run_path(str(HERE / "qemu-apk-shareout.py"))
android, require, tap = album["android"], album["require"], album["tap"]
fraction, primary = album["fraction"], album["primary"]
link_action = album["web"]["link_action"]
SHEET, ACTION = android["SHEET"], share["ACTION"]
# Downloads appear after installed applications, sorted by file name.
NAMES = ("Album", "Echo", "Folders", "ShareOut")


def audit(log, count):
    """Require native execution only on Open, application taps and Send."""
    require(re.findall(r"network inventory pci_nics=([0-9]+) ", log) == ["0"],
            "expected a single boot without a NIC")
    totals = check_android_native.check(log, review_only=count == 0, require_compute=count == 11)
    events = [tuple(map(int, m.groups()[1:4])) for m in check_android_native.ENTRY.finditer(log)]
    require(len(events) == count, f"expected {count} native events, got {events}")
    for start, end in ((0, 3), (3, 5), (5, 9), (9, 11)):
        require(len({r[0] for r in events[start:end]}) <= 1, "image changed inside one application")
    sender = events[5:9]
    require(tuple(r[1:] for r in sender) == share["EVENTS"][:len(sender)],
            "unexpected ShareOut path")
    return totals


def exercise(qmp, out, root, verifier):
    phone = android["Phone"](qmp, out, root)
    key, line, _, persisted = gui_fixture.actions(qmp, out, root, verifier, "intents")
    disks = {name: android["Disk"](
        root, verifier, f"/home/user/Загрузки/{name}.apk",
        example=HERE.parent / f"crates/orbita-apk/tests/{name.lower()}/{name}.apk",
        saved=f"/home/user/Android/dev.orbita.{name.lower()}.apk") for name in NAMES}
    read = disks["Echo"].read
    document = share["DOCUMENT"]

    def check(count):
        return audit(phone.log.read_text(errors="replace"), count)

    def install(name, count, *, back=True):
        if name == "Album":
            android["review"](phone, False)
        else:
            if back:
                tap(phone, 36, 90, 3)
            phone.frame(name + "-catalog", lambda f: not primary(f, ACTION) and not link_action(f))
            # The first Up with no selection chooses the bottom row.
            for _ in range(len(NAMES) - NAMES.index(name)):
                key("up")
                phone.settle()
            key("ret")
            phone.settle(2)
        before = phone.frame(name + "-review", lambda f: primary(f, ACTION))
        disks[name].expect(False)
        check(count)
        tap(phone, 340, 944, 2)
        disks[name].expect(True)
        saved = phone.frame(name + "-installed", lambda f: fraction(f, before, SHEET, 35) > 0.022)
        check(count)
        return saved

    require(read(document) is None, "editor output already exists")
    for disk in disks.values():
        disk.expect(False)
    install("Album", 0)
    tap(phone, 340, 944, 4)
    opened = phone.frame("album", album["buttons"])
    controls = album["buttons"](opened)
    check(2)
    tap(phone, 236, controls[2], 3)
    link = phone.frame("link-review", link_action)
    check(3)
    tap(phone, 140, link_action(link), 3)
    phone.frame("link-cancelled", lambda f: album["buttons"](f) == controls and not link_action(f))
    check(3)

    install("Folders", 3)
    tap(phone, 340, 944, 4)
    # The directory consent card has the same right-hand primary button.
    folder = phone.frame("folder-review", link_action)
    check(5)
    tap(phone, 140, link_action(folder), 3)
    install("Echo", 5, back=False)
    installed = install("ShareOut", 5)
    tap(phone, 340, 944, 4)
    blank = phone.frame("sender", lambda f: not primary(f, ACTION)
                        and fraction(f, installed, SHEET) > 0.07
                        and android["contrast"](f, (159, 500, 322, 610), 45) > 150)
    check(7)

    def pick(label, text, previous, button, count):
        tap(phone, 240, 462, 2)
        phone.frame(label + "-keyboard", lambda f: fraction(f, previous, (17, 768, 461, 961)) > 0.18)
        if count == 9:
            key("ctrl", "a")
        line(text)
        phone.settle(3)
        typed = phone.frame(label + "-text", lambda f: fraction(f, previous, share["ENTRY"], 35) > 0.012)
        tap(phone, 240, button, 4)
        picker = phone.frame(label + "-picker", lambda f: fraction(f, typed, SHEET, 22) > 0.10
                             and android["contrast"](f, (77, 934, 393, 994), 36) > 60)
        check(count)
        return typed, picker

    first, _ = pick("direct", "cancel 10", blank, 586, 8)
    tap(phone, 425, 862, 4)
    cancelled = phone.frame("direct-cancelled", lambda f: fraction(f, first, SHEET, 25) < 0.015
                            and fraction(f, first, share["ENTRY"], 30) < 0.008)
    check(8)
    _, picker = pick("chooser", share["TEXT"], cancelled, 524, 9)
    tap(phone, 240, 968, 4)
    review = phone.frame("send-review", lambda f: primary(f, ACTION)
                         and fraction(f, picker, android["CARD"], 35) > 0.1
                         and android["contrast"](f, share["PAYLOAD"], 50) > 120)
    check(9)
    tap(phone, 340, 944, 2)
    reply = phone.frame("echo-reply", lambda f: primary(f, ACTION)
                        and fraction(f, review, (32, 218, 310, 351), 35) > 0.035)
    check(11)
    require(read(document) is None, "receiver wrote the editor document")
    tap(phone, 340, 944, 2)
    phone.frame("echo-exported", lambda f: not primary(f, ACTION)
                and fraction(f, reply, share["copytext"]["FIELD"], 35) > 0.07)
    home = gui_fixture.gui["read_ppm"](out / "home.ppm")[2]
    phone.swipe(236, 1035, 237, 650)
    phone.frame("home-again", lambda f: fraction(f, home, android["mobile"]["DOCK"]) < 0.025)
    tap(phone, 404, 355, 3)
    editor = phone.frame("editor", lambda f: fraction(f, home, share["GRID"]) > 0.5)
    key("ctrl", "v")
    phone.settle(2)
    phone.frame("pasted", lambda f: fraction(f, editor, (13, 110, 94, 142), 28) > 0.04)
    key("ctrl", "s")
    # Echo adds the prefix. ShareOut mutates EXTRA_TEXT to "changed" after
    # startActivity. Neither that mutation nor the cancelled draft may leak.
    persisted(document.removeprefix("/home/user/"), ("Echo: " + share["TEXT"]).encode())
    phone.frame("saved")
    for disk in disks.values():
        disk.expect(True)
    print("ANDROID_INTENTS_PASS events=%d services=%d compute=%d elapsed_ms=%d" % check(11))


if __name__ == "__main__":
    args = gui_fixture.arguments(__doc__).parse_args()
    gui_fixture.run(args, exercise, seed="seed-android-intents", network=False, portrait=True, cpus=2)
    audit((args.out / "serial.log").read_text(errors="replace"), 11)
