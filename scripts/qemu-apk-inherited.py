#!/usr/bin/env python3
"""Check inherited Activity execution in the offline x86-64 or ARM64 phone.

The signed example is assembled with Android's D8 and aapt2. Its parent
initialises the title, its child provides the layout and button handler.
"""
from functools import partial
from pathlib import Path
import runpy
import tempfile

import arm_fixture
import check_android_native

HERE = Path(__file__).resolve().parent
release = runpy.run_path(str(HERE / "qemu-apk-release.py"))
android, require, tap = release["android"], release["require"], release["tap"]
fraction, contrast, SHEET = android["fraction"], android["contrast"], android["SHEET"]
APK = HERE.parent / "crates/orbita-apk/tests/inherited/Steps.apk"
SOURCE = "/home/user/Загрузки/Steps.apk"
SAVED = "/home/user/Android/dev.orbita.inherited.apk"
TITLE = (56, 60, 205, 119)
HEADING = (90, 439, 390, 480)
DIGIT = (210, 490, 270, 542)
BUTTON = (132, 560, 347, 604)


def counter(frame, number):
    """Check the parent title, child content and each distinct numeral.

    The same 480x1040 font rasterizer is used on both targets. Also check
    the amount of ink in 1 and the full-width lower bar of 2. A moving mouse
    or a changed status clock must never count as a click.
    """
    if any(contrast(frame, area, 72) < pixels for area, pixels in
           ((TITLE, 520), (HEADING, 970), (BUTTON, 540))):
        return False
    value = contrast(frame, DIGIT, 72)
    low, high = ((297, 337), (117, 157), (247, 287))[number]
    return (low <= value <= high
            and (contrast(frame, (210, 525, 270, 529), 72) >= 64) == (number == 2))


def check_steps(log, arm):
    """Match constructor, inherited onCreate and clicks on the two CPUs."""
    if arm:
        records = [arm_fixture.EVENT.fullmatch(line) for line in log.splitlines()]
        records = [(int(r[2]), int(r[3])) for r in records if r]
    else:
        events, calls, compute, ms = check_android_native.check(log)
        print(f"X86_64_INHERITED events={events} services={calls} compute={compute} ms={ms}")
        records = [(int(m[3]), int(m[4])) for m in check_android_native.ENTRY.finditer(log)]
    require(len(records) == 4, "expected constructor, onCreate and two clicks")
    require(records[1][0] > records[0][0] and records[2] == records[3]
            and 0 < records[2][0] < records[2][1], "missing UI service or click arithmetic")


def exercise(phone, read, wait, expected, *, arm):
    require(read(SOURCE) == expected, "different input file")
    before = android["review"](phone, False)
    require(read(SAVED) is None, "installed before approval")
    tap(phone, 340, 944, 2)
    wait()
    installed = phone.frame("installed", lambda f: fraction(f, before, SHEET, 35) > 0.022)
    require(read(SAVED) == expected, "installed package differs")
    if not arm:
        check_android_native.check(phone.log.read_text(errors="replace"), review_only=True)
    tap(phone, 340, 944, 2)
    zero = phone.frame("zero", lambda f: fraction(f, installed, SHEET) > 0.07 and counter(f, 0))
    for label, number in (("one", 1), ("two", 2)):
        tap(phone, 238, 582, 2)
        frame = phone.frame(label, lambda f: counter(f, number))
        require(all(fraction(frame, zero, area, 38) < 0.01 for area in (TITLE, HEADING, BUTTON)),
                "unexpected layout change")
    require(read(SAVED) == read(SOURCE) == expected, "package changed while open")
    check_steps(phone.log.read_text(errors="replace"), arm)


if __name__ == "__main__":
    args = release["parse"](release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-steps-") as temp:
        release["check"](args, Path(temp).resolve(), APK, name="inherited",
                         runner=partial(exercise, arm=args.arm), source=SOURCE,
                         saved=SAVED, seed="seed-inherited")
