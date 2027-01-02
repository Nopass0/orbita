#!/usr/bin/env python3
"""Install and cold-open an upstream text receiver on a disconnected Orbita Phone.

The caller supplies a pinned APK and apksig JAR. Neither boot gets a NIC.
Only Orbita executes the application. All tests use a fresh volume and a
fixed editor selection, never the host clipboard, URL handlers or documents.
"""
from functools import cache, partial
from pathlib import Path
import re
import runpy
import subprocess
import tempfile

from PIL import Image

import apk_phone_trace as trace
import arm_fixture
import gui_fixture

HERE = Path(__file__).resolve().parent
sview = runpy.run_path(str(HERE / "qemu-apk-sview.py"))
share, android, release = sview["share"], sview["android"], sview["release"]
tap, require, primary = share["tap"], share["require"], share["primary"]
fraction, action, field = share["fraction"], share["action"], share["field"]
DOCUMENT = "/home/user/Документы/без имени.txt"
TEXT = b"orbita 69"
SHORT_LINK = "https://youtu.be/abcdefghijk"
NORMALIZED = b"https://www.youtube.com/watch?v=abcdefghijk"
LINK_APK = ("https://github.com/yuhrim/youtube-link-copier/releases/download/v1.0/"
            "YouTubeLinkCopier-1.0.apk", 45_927,
            "8d753e31c6b6327e65b23f4745c9b983bf4471b6eb7147c8a8d23a4d06b7cb87")
CASES = {
    "sview": (sview["APK"], "/home/user/Загрузки/sViewURL.apk", sview["SAVED"]),
    "linkcopier": (LINK_APK, "/home/user/Загрузки/LinkCopier.apk",
                   "/home/user/Android/com.lemoncode.youtubelinkcopier.apk"),
    "copytext": (share["apk"], "/home/user/Загрузки/CopyText.apk", share["saved"]),
}
# One pair per event. The first two are the constructor and MAIN onCreate.
# SEND starts a fresh Activity. Its two listeners take different branches
# in open(), stopping at the unavailable explicit destination.
SVIEW = ((2, 2), (22, 27), (2, 2), (54, 61), (25, 27), (25, 28))
COPY = ((2, 2), (22, 30))
# One constructor, then onCreate including the private data <clinit>.
LINK = ((2, 2), (273, 361))
EVENTS = {"sview": SVIEW, "copytext": COPY, "linkcopier": LINK}


def verified(name, folder, source, apksig):
    """Only the pinned Android verifier is on the Java class path."""
    apk, tool = folder / "receiver.apk", folder / "apksig.jar"
    release["materialize"](CASES[name][0], apk, source, False)
    release["materialize"](release["APKSIG"], tool, apksig, False)
    verify = ([HERE / "fixtures/VerifyStoreApk.java", name] if name in ("sview", "linkcopier") else
              [HERE / "fixtures/VerifyTextReceiver.java"])
    subprocess.run(["java", "-Xmx96m", "-cp", tool, *verify, apk],
                   cwd=folder, check=True, timeout=180)
    return apk


def audit(text, arm, expected):
    """Reject a changed image, extra event, reused x86 PID or second boot."""
    for bad in ("virtio-net", "DHCP bound", "e1000 up", "ARM64 HTTP ", "ARM64 fault",
                "disk error", "flushed=false", "incomplete", "panic"):
        require(bad not in text, "unexpected network or guest failure")
    if arm:
        require(text.count("Orbita Phone ARM64 EL1") == 1, "unexpected restart")
        restored = [line for line in text.splitlines() if line.startswith("ARM64 OrbitaFS restored=")]
        require(len(restored) == 1 and re.fullmatch(r"ARM64 OrbitaFS restored=[1-9][0-9]* failed=0",
                                                   restored[0]), "missing files at boot")
    return trace.audit(text, arm, expected)


def mask(frame, area):
    x0, y0, x1, y1 = area
    if len(frame) != 480 * 1040 * 3:
        return set()
    points = [(x, y) for y in range(y0, y1) for x in range(x0, x1)
              if frame[3 * (480 * y + x) + 1] > 146]
    if not points:
        return set()
    left, top = min(points)[0], min(y for _, y in points)
    return {(x - left, y - top) for x, y in points}


@cache
def reference(stage):
    # Compare only the requested labels. Ignore pointer tint, the clock,
    # touch indicator and the rest of the desktop.
    area = {"typed": (42, 264, 197, 300), "wrap": (39, 486, 432, 562),
            "image": (86, 889, 394, 911), "upper": sview["TOP"], "lower": sview["LOW"]}[stage]
    source = "sent" if stage in ("upper", "lower") else stage
    path = HERE.parent / "docs/media" / f"orbita-dec26-69-apk-sview-{source}.webp"
    with Image.open(path) as image:
        require(image.size == (480, 1040), "wrong reference size")
        expected = mask(image.convert("RGB").tobytes(), area)
    require(len(expected) >= 160, "empty reference")
    return area, expected


def matches(frame, stage):
    area, expected = reference(stage)
    actual = mask(frame, area)
    if stage in ("wrap", "upper", "lower"):
        # These labels have no caret or tap indicator. Match every glyph
        # instead of requiring a fraction of the entire card to change.
        return actual == expected
    return len(actual ^ expected) * 4 <= len(expected)


def launcher(frame):
    return not primary(frame, action) and sview["instruction"](frame) and matches(frame, "wrap")


def choices(frame):
    return (not primary(frame, action) and sview["buttons"](frame)
            and matches(frame, "upper") and matches(frame, "lower"))


def buttons(phone, check):
    tap(phone, 340, 944, 3)
    sent = phone.frame("sent", choices)
    check(SVIEW[:4])
    for count, (name, y) in enumerate((("image", 317), ("movie", 690)), 5):
        phone.tap(238, y)
        warning = phone.frame(name, lambda f: sview["buttons"](f) and matches(f, "image")
                              and fraction(f, sent, sview["MESSAGE"], 20) > 0.02)
        check(SVIEW[:count])
        phone.frame(name + "-returned", lambda f: sview["buttons"](f) and not matches(f, "image")
                    and fraction(f, sent, sview["MESSAGE"], 20) < 0.01
                    and fraction(f, warning, sview["MESSAGE"], 20) > 0.02)
        check(SVIEW[:count])


def copy(phone, key, typed, check, expect, name):
    transformed = name == "linkcopier"
    tap(phone, 340, 944, 2)
    reply = phone.frame("reply", lambda f: primary(f, action) and fraction(f, typed, field, 35) > 0.07
                        and android["contrast"](f, (29, 293, 203, 331), 50) > 70)
    check(EVENTS[name])
    # Only a second explicit tap may export the isolated receiver's reply.
    tap(phone, 340, 944, 2)
    phone.frame("exported", lambda f: not primary(f, action) and fraction(f, reply, field, 35) > 0.07)
    share["paste_in_editor"](phone, key, transformed=transformed)
    check(EVENTS[name])
    key("ctrl", "s")
    expect(DOCUMENT, NORMALIZED if transformed else TEXT)
    phone.settle()
    phone.frame("document-saved")


def session(name, arm, apk, phone, key, read, expect, restored):
    _, source, installed = CASES[name]

    def check(expected):
        audit(phone.log.read_text(errors="replace"), arm, expected)

    def files(saved, document=None):
        require(read(source) == apk, "changed source APK")
        require(read(installed) == saved, "wrong installed bytes")
        require(read(DOCUMENT) == document, "unexpected editor bytes")

    files(apk if restored else None)
    if restored:
        # pick_receiver compares the Home screen after returning from
        # another app with this boot's real Home, including its shortcuts.
        phone.frame("shortcut" if name == "sview" else "home")
    review = android["review"](phone, restored)
    files(apk if restored else None)
    check(())
    if not restored:
        tap(phone, 340, 944, 2)
        expect(installed, apk)
        phone.frame("installed", lambda f: fraction(f, review, android["SHEET"], 35) > 0.022)
        files(apk)
        check(())
        return

    is_url = name == "sview"
    if is_url:
        tap(phone, 340, 944, 3)
        phone.frame("main", launcher)
        check(SVIEW[:2])
    typed = share["pick_receiver"](phone, key, release=is_url,
                                   selection=SHORT_LINK if name == "linkcopier" else None)
    files(apk)
    check(SVIEW[:2] if is_url else ())
    if is_url:
        require(matches(typed, "typed"), "unexpected URL in consent screen")
        buttons(phone, check)
        files(apk)
        check(SVIEW)
    else:
        copy(phone, key, typed, check, expect, name)
        files(apk, NORMALIZED if name == "linkcopier" else TEXT)
        check(EVENTS[name])


def run(args, root, fixture):
    name = args.receiver
    seed = f"seed-{name}-apk={fixture}"
    content = fixture.read_bytes()
    if args.arm:
        subprocess.run([args.verifier, seed, root / "phone.img"], check=True, timeout=15)
        for restored, suffix in ((False, "install"), (True, "reopen")):
            if restored:
                (root / "serial.log").write_bytes(b"")
            with arm_fixture.arm["boot"](args, root, name + "-" + suffix) as base:
                guest = arm_fixture.Guest(args, root, base)
                guest.phone.settle()
                session(name, True, content, guest.phone, guest.key, guest.read,
                        lambda path, data: guest.expect(path, lambda got: got == data), restored)
            audit(base.log.read_text(errors="replace"), True,
                  EVENTS[name] if restored else ())
    else:
        def boot(qmp, out, folder, verifier, *, restored=False):
            phone = android["Phone"](qmp, out, folder)
            disk = android["Disk"](folder, verifier)
            key, _, _, saved = gui_fixture.actions(qmp, out, folder, verifier, name)
            session(name, False, content, phone, key, disk.read,
                    lambda path, data: saved(path.removeprefix("/home/user/"), data), restored)

        gui_fixture.run(args, boot, seed=seed, network=False, portrait=True, cpus=2,
                        reboot=partial(boot, restored=True), offline_reboot=True)
        for log, events in [("serial", ()), ("reboot", EVENTS[name])]:
            audit((args.out / (log + ".log")).read_text(errors="replace"), False, events)


if __name__ == "__main__":
    parser = release["phone_arguments"](__doc__)
    parser.add_argument("--receiver", choices=CASES, required=True)
    parser.add_argument("--apk", type=Path, required=True)
    parser.add_argument("--apksig", type=Path, required=True)
    options = release["parse"](parser)
    with tempfile.TemporaryDirectory(prefix="orbita-receiver-") as tmp:
        folder = Path(tmp).resolve()
        run(options, folder, verified(options.receiver, folder, options.apk, options.apksig))
    print("OFFLINE_PHONE_RECEIVER_PASS", options.receiver, flush=True)
