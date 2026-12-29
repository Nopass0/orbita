#!/usr/bin/env python3
"""Install Measure.apk offline and compare the saved size to a selected PNG."""
from functools import partial
import hashlib
import json
from pathlib import Path
import runpy
import tempfile
import time

import arm_fixture
import check_android_native

HERE = Path(__file__).resolve().parent
release = runpy.run_path(str(HERE / "qemu-apk-release.py"))
content = runpy.run_path(str(HERE / "qemu-apk-content.py"))
android, require, tap = release["android"], release["require"], release["tap"]
fraction, SHEET = android["fraction"], android["SHEET"]
APK = HERE.parent / "crates/orbita-apk/tests/measure/Measure.apk"
SOURCE = "/home/user/Загрузки/Measure.apk"
SAVED = "/home/user/Android/dev.orbita.measure.apk"
REPORT = "/home/user/Android/.storage/dev.orbita.measure.prs"
PHOTO, INPUT = content["fixtures"][0]
# Service sites and DEX operation counts for the checked D8 branches below.
# Constructor, onCreate, two pairs of onClick/onActivityResult and Save.
EVENTS = ((2, 2), (17, 22), (11, 15), (7, 14), (11, 15), (63, 82), (23, 34))


def record(apk, count):
    # The app computes microseconds with 64-bit products. Independently,
    # 128,000 bits per second corresponds to 16 bytes per millisecond.
    package, name = b"dev.orbita.measure", b"size.txt"
    value = f"{count} bytes\n{(count + 15) // 16} ms at 128 kb/s\n".encode()
    return (b"ORBPREF\x02" + bytes([len(package)]) + package
            + hashlib.sha256(apk).digest() + bytes([0, 1, len(name)]) + name
            + bytes([1]) + len(value).to_bytes(2, "little") + value)


def events(text, arm):
    if arm:
        arm_fixture.check_native(text)
        rows = [tuple(map(int, event.groups())) for line in text.splitlines()
                if (event := arm_fixture.EVENT.fullmatch(line))]
    else:
        check_android_native.check(text)
        rows = [tuple(map(int, m.groups()[1:4])) for m in check_android_native.ENTRY.finditer(text)]
    require(tuple(row[1:] for row in rows) == EVENTS, f"wrong native Measure events {rows}")
    require(len({row[0] for row in rows}) == 1, "native code size changed")
    return rows


def exercise(phone, read, wait, expected, *, arm):
    png = INPUT.read_bytes()
    require(read(SOURCE) == expected and read(PHOTO) == png, "wrong offline inputs")
    before = android["review"](phone, False)
    require(read(SAVED) is None and read(REPORT) is None, "changed disk before approval")
    tap(phone, 340, 944, 2)
    wait()
    installed = phone.frame("installed", lambda f: fraction(f, before, SHEET, 35) > 0.022)
    require(read(SAVED) == expected, "installed APK differs")
    check = arm_fixture.check_native if arm else check_android_native.check
    check(phone.log.read_text(errors="replace"), review_only=True)
    tap(phone, 340, 944, 3)
    choices = content["choices"]
    opened = phone.frame("measure", lambda f: len(choices(f)) == 2
                         and fraction(f, installed, SHEET) > 0.07
                         and not content["primary"](f, content["action"]))
    cancelled = content["choose"](phone, opened, "cancelled", False, False)
    require(read(REPORT) is None, "saved a report on cancellation")
    selected = content["choose"](phone, cancelled, "confirmed", False, True)
    require(read(REPORT) is None, "saved without a Save tap")
    first, second = choices(selected)
    tap(phone, 235, second, 3)
    phone.frame("saved", lambda f: len(choices(f)) == 2 and
                fraction(f, selected, (62, first - 90, 418, first - 27), 25) > 0.003)
    wanted = record(expected, len(png))
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        actual = read(REPORT)
        if actual is not None:
            require(actual == wanted, "private size.txt differs from the selected file length")
            break
        phone.settle()
    else:
        raise TimeoutError("missing size.txt in private app storage")
    require(read(SAVED) == read(SOURCE) == expected, "APK changed while open")
    require(read(PHOTO) == png, "PNG changed while open")
    rows = events(phone.log.read_text(errors="replace"), arm)
    result = {"target": "arm64" if arm else "x86_64", "bytes": len(png),
              "milliseconds": (len(png) + 15) // 16, "code_bytes": rows[0][0],
              "events": [row[1:] for row in rows]}
    (phone.out / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print("MEASURE_CHECK", result, flush=True)


def main():
    args = release["parse"](release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-measure-") as temp:
        release["check"](args, Path(temp).resolve(), APK,
                         name="android_measure", seed="seed-android-measure",
                         runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
