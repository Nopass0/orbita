#!/usr/bin/env python3
"""Cancel and approve HTTPS VIEW from an APK setting with no guest NIC."""
from functools import partial
import hashlib
from pathlib import Path
import runpy
import tempfile
import time

import apk_phone_trace as trace
import gui_fixture

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/voyage/Voyage.apk"
SHA256 = "e93ffd9e6d19a33fa6e4e46306d2c6f1a5b470153333f9cdf05f398c7570355a"
SOURCE = "/home/user/Загрузки/Voyage.apk"
SAVED = "/home/user/Android/dev.orbita.voyage.apk"
STATE = "/home/user/Android/.storage/dev.orbita.voyage.prs"
DOCUMENT = "/home/user/Документы/без имени.txt"
URL = b"https://example.invalid/license"
CLICK = ((10, 11),)
STEPS = (
    ("opened", ((2, 2), (24, 29))),
    ("review-link", CLICK),
    ("cancelled", ()),
    ("confirm-link", CLICK),
    ("browser", ()),
    ("address", ()),
    ("editor", ()),
    ("pasted", ()),
    ("saved", ()),
)
share = runpy.run_path(str(HERE / "qemu-apk-share.py"))
glyphs = runpy.run_path(str(HERE / "qemu-apk-panels.py"))["glyphs"]
link_action = share["web"]["link_action"]
tap, require, fraction, contrast = trace.tap, trace.require, trace.fraction, trace.android["contrast"]


def settings(frame, previous=None):
    # No picker. The card is centered and the four ordinary text rows sit
    # 44 pixels apart. Compare each caption independently on cancellation.
    if len(frame) != 480 * 1040 * 3:
        return None
    for top in (457, 450, 464):
        rows = []
        for i, (low, high) in enumerate(((37, 56), (53, 78), (81, 114), (75, 106))):
            row = glyphs(frame, 36, top + i * 44)
            if row is None or not low <= row[0] <= high:
                break
            mask = row[1]
            if previous and len(mask ^ previous[1][i]) * 5 > len(previous[1][i]):
                break
            rows.append(mask)
        if len(rows) == 4:
            return top, rows


def review(frame):
    # Check the URL, calling package, and full-size affirmative control.
    if len(frame) != 480 * 1040 * 3:
        return None
    y = link_action(frame)
    if (y and contrast(frame, (22, y - 180, 299, y - 157), 54) > 400
            and contrast(frame, (22, y - 117, 194, y - 94), 54) > 125):
        return y


def offline(text, arm, sequence):
    for marker in ("virtio-net", "e1000 up", "DHCP bound", "ARM64 HTTP ",
                   "panic", "ARM64 fault", "disk error", "flushed=false"):
        require(marker not in text, "unexpected network or guest failure")
    return trace.audit(text, arm, sequence)


def storage(read, expected, installed, saved):
    require(read(SOURCE) == expected, "source changed")
    require(read(SAVED) == (expected if installed else None), "unexpected installation")
    require(read(STATE) is None, "unexpected settings write")
    require(read(share["web"]["index"]) is None, "unexpected download")
    require(read(DOCUMENT) == (URL if saved else None), "unexpected document")


def exercise(phone, read, wait, expected, *, arm):
    key = gui_fixture.actions(phone.qmp, phone.out, phone.log.parent, None, "voyage")[0]
    require(hashlib.sha256(expected).hexdigest() == SHA256, "unrecognized signed APK")
    sequence = ()
    stages = iter(STEPS)

    def check(installed=True, saved=False):
        storage(read, expected, installed, saved)
        return offline(phone.log.read_text(errors="replace"), arm, sequence)

    def stage(name, ready):
        nonlocal sequence
        label, events = next(stages)
        require(label == name, "wrong stage")
        sequence += events
        frame = phone.frame(name, ready, timeout=60 if arm else 25)
        check(saved=name == "saved")
        return frame

    before = trace.android["review"](phone, False)
    home = gui_fixture.gui["read_ppm"](phone.out / "home.ppm")[2]
    check(False)
    tap(phone, 340, 944, 2)
    wait()
    installed = phone.frame("installed", lambda f: fraction(f, before, trace.SHEET, 35) > 0.022)
    check()
    tap(phone, 340, 944, 3)
    opened = stage("opened", lambda f: fraction(f, installed, trace.SHEET) > 0.07 and settings(f))
    rows = settings(opened)
    top = rows[0]
    # Tapping an unrelated preference must not trigger a listener.
    tap(phone, 186, top + 44, 3)
    phone.frame("inert", lambda f: not link_action(f) and settings(f, rows))
    check()

    tap(phone, 186, top + 88, 3)
    first = stage("review-link", review)
    y = review(first)
    tap(phone, 140, y, 3)
    stage("cancelled", lambda f: not link_action(f) and settings(f, rows))
    # The second gesture targets the summary of the very same setting.
    tap(phone, 186, top + 132, 3)
    confirm = stage("confirm-link", lambda f: review(f) == y
                    and fraction(f, first, (22, y - 181, 322, y - 88), 30) < 0.01)
    tap(phone, 340, y, 4)
    browser = stage("browser", lambda f: not link_action(f) and not settings(f)
                    and fraction(f, confirm, trace.SHEET, 30) > 0.08
                    and contrast(f, (89, 932, 388, 975), 50) > 100)

    # Never type the expected address. Copy the browser's live selection,
    # paste it in the guest editor and require the exact saved bytes.
    key("ctrl", "l")
    phone.settle(2)
    stage("address", lambda f: fraction(f, browser, (14, 54, 464, 987), 25) > 0.003)
    key("ctrl", "a")
    phone.settle()
    key("ctrl", "c")
    phone.settle()
    key("esc")
    phone.settle(2)
    phone.swipe(236, 1035, 237, 650)
    share["wait_home"](phone, "home-again", home)
    tap(phone, 404, 355, 3)
    editor = stage("editor", lambda f: share["editor_ready"](f)
                   and contrast(f, share["GLYPHS"], 28) == 0)
    key("ctrl", "v")
    phone.settle(2)
    pasted = stage("pasted", lambda f: share["editor_ready"](f)
                   and fraction(f, editor, share["GLYPHS"], 30) > 0.04)
    key("ctrl", "s")
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        if read(DOCUMENT) == URL:
            break
        time.sleep(0.3)
    else:
        raise TimeoutError("missing or incorrect browser address in editor file")
    phone.settle()
    stage("saved", lambda f: share["editor_ready"](f)
          and fraction(f, pasted, share["GLYPHS"], 30) < 0.012)
    require(next(stages, None) is None, "missing stages")
    print("VOYAGE_CHECK", "events", sequence, "address_bytes", len(URL), flush=True)


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-voyage-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK,
                               name="android_voyage", seed="seed-android-voyage",
                               runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
