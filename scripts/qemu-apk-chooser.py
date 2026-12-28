#!/usr/bin/env python3
"""Check signed Album.apk, trusted chooser dialogs and their native callbacks.

Boot a fresh Orbita Phone with two generated media fixtures and a virtual
camera. Only the APK is served on loopback. Cancel the external web link.
Use a phone,test-kit kernel for x86-64 ring 3 evidence or --arm for EL0.
"""
from pathlib import Path
import runpy

import arm_fixture
import check_android_native

HERE = Path(__file__).resolve().parent
camera = runpy.run_path(str(HERE / "qemu-apk-camera.py"))
content = runpy.run_path(str(HERE / "qemu-apk-content.py"))
web = camera["web"]
android, tap, require = web["android"], web["tap"], web["require"]
fraction, primary = web["fraction"], web["default_action"]
apk = HERE.parent / "crates/orbita-apk/tests/album/Album.apk"
saved = "/home/user/Android/dev.orbita.album.apk"


def audit(log, arm, count):
    """Check the number of completed native events before the next gesture."""
    final = count == 9
    if arm:
        require(log.count("Orbita Phone ARM64 EL1") == 1, "unexpected ARM64 reset")
        for error in ("ARM64 panic", "ARM64 fault", "disk error", "incomplete", "flushed=false"):
            require(error not in log, f"ARM64 guest error: {error}")
        events = [tuple(map(int, match.groups())) for line in log.splitlines()
                  if (match := arm_fixture.EVENT.fullmatch(line))]
        if final or count == 0:
            arm_fixture.check_native(log, review_only=count == 0)
    else:
        check_android_native.check(log, review_only=count == 0, require_compute=final)
        events = [tuple(map(int, match.groups()[1:4]))
                  for match in check_android_native.ENTRY.finditer(log)]
    require(len(events) == count, f"expected {count} native events, got {len(events)}")
    require(len({event[0] for event in events}) <= 1, "application image size changed")
    if count >= 8:
        require(events[5] == events[7], "retry did not use the same camera request")
    if final:
        require(events[8][1] > events[6][1], "expected thumbnail handling after confirmation")


def buttons(frame):
    """Only the three buttons above the preview form an evenly spaced group."""
    rows = content["bands"](frame, 92, 284, 585,
                            lambda r, g, b: b > g + 14 and b > r + 25 and 42 <= b < 110)
    if len(rows) >= 3:
        a, b, c = rows[:3]
        if 42 <= b - a <= 86 and abs((c - b) - (b - a)) <= 2:
            return a, b, c


def exercise(phone, site, source, read, expect, key, line, *, arm=False):
    def check(count):
        audit(phone.log.read_text(errors="replace"), arm, count)

    def fixtures():
        for path, original in content["fixtures"]:
            require(read(path) == original.read_bytes(), "fixture missing or changed")

    fixtures()
    camera["install"](phone, site, read, expect, key, line, arm=arm)
    check(0)
    tap(phone, 340, 944, 4)
    opened = phone.frame("app", lambda f: buttons(f) and not primary(f, camera["action"]))
    gallery, shutter, info = controls = buttons(opened)
    image = (88, info + 56, 392, info + 208)
    label = (62, gallery - 92, 418, gallery - 29)
    check(2)  # Constructor and onCreate.

    tap(phone, 236, info, 3)
    link = phone.frame("link", web["link_action"])
    check(3)
    tap(phone, 140, web["link_action"](link), 3)
    phone.frame("link-cancel", lambda f: buttons(f) == controls
                and fraction(f, opened, label, 30) < 0.008)
    check(3)
    require(read(web["next_source"]) is None, "declined URL caused a download")

    tap(phone, 236, gallery, 3)
    picker = phone.frame("picker", lambda f: not buttons(f)
                         and android["contrast"](f, content["item"], 45) > 130)
    check(4)
    tap(phone, 196, 277, 3)
    dialog = phone.frame("photo-review", lambda f: primary(f, content["confirmation"])
                         and fraction(f, picker, (60, 385, 420, 600), 28) > 0.02)
    rows = content["bands"](dialog, 399, 572, 712,
                            lambda r, g, b: b > 170 and b > g + 40 and b > r + 65)
    require(len(rows) == 1, "missing photo confirmation")
    check(4)  # Selection alone must not deliver the URI.
    tap(phone, 352, rows[0], 3)
    selected = phone.frame("photo", lambda f: buttons(f) == controls
                           and fraction(f, opened, image, 30) > 0.2)
    content["check_picture"](selected)
    check(5)

    tap(phone, 236, shutter, 3)
    prompt = phone.frame("camera", lambda f: primary(f, camera["bottom"]))
    require(not source.requests, "sensor accessed before consent")
    check(6)
    tap(phone, 130, camera["confirm_y"](prompt), 3)
    phone.frame("denied", lambda f: buttons(f) == controls
                and fraction(f, selected, label, 30) > 0.01
                and fraction(f, opened, image, 30) < 0.01)
    require(not source.requests, "sensor accessed after denial")
    check(7)

    tap(phone, 236, shutter, 3)
    retry = phone.frame("retry", lambda f: primary(f, camera["bottom"]))
    require(not source.requests, "sensor accessed during retry")
    check(8)
    count = camera["take_photo"](phone, source, retry, before_delivery=lambda: check(8))
    result = phone.frame("result", lambda f: buttons(f) == controls
                         and fraction(f, opened, image, 30) > 0.2)
    camera["verify_image"](result, source.images[12])
    check(9)
    fixtures()
    require(count == len(source.requests) and not source.error, "capture continued after shutter")
    require(read(saved) == read(web["source"]) == site.body, "app changed")
    require(read(web["index"]) == web["source"].encode(), "unexpected downloads")
    require(site.requests == [site.endpoint], "unexpected HTTP requests")
    if arm:
        require("ARM64 camera connected=true" in phone.log.read_text(errors="replace"),
                "missing ARM64 camera")
    else:
        android["check_log"](phone)
    platform = "ARM64" if arm else "X86_64"
    print(f"{platform}_APK_CHOOSER_PASS (9 events, {count} camera requests)", flush=True)


def run(args):
    camera["run"](args, package=apk, installed=saved, runner=exercise, seed="seed-apk-media")


if __name__ == "__main__":
    run(web["release"]["parse"](web["release"]["phone_arguments"](__doc__)))
