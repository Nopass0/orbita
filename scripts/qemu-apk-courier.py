#!/usr/bin/env python3
"""Stage one signed APK from a second Android app, approve it in Orbita, then run it."""
from functools import partial
import hashlib
import json
from pathlib import Path
import runpy
from tempfile import TemporaryDirectory

import apk_phone_trace as trace

content = runpy.run_path(str(trace.HERE / "qemu-apk-content.py"))
APK = trace.HERE.parent / "crates/orbita-apk/tests/courier/Courier.apk"
DIGEST = "4a60afabcad1c77428b9137fcd1f166c4833bb1ecf2194eb2d26028d8f627520"
CHILD = "cf896793d1556ac942e120f8c0eb6ad62950492814e37ebe49b70878fe0d19e3"
SOURCE = "/home/user/Загрузки/Courier.apk"
SECOND = "/home/user/Загрузки/Sample.apk"
SAVED = "/home/user/Android/dev.orbita.courier.apk"
TARGET = trace.android["SAVED"]
choices, primary, bands = content["choices"], content["primary"], content["bands"]
fraction, tap, require = trace.fraction, trace.tap, trace.require


# Each visual checkpoint is tied to the exact protected callback prefix.
# A refused grant, abandoned session or system confirmation cannot execute
# a single instruction of the child. The code size depends on the target.
CALLS = ((2, 2), (11, 14), (9, 10), (7, 14), (9, 10), (54, 75),
         (14, 17), (2, 3), (9, 10), (54, 75), (23, 26),
         (2, 2), (46, 51), (11, 13), (11, 14))
PREFIX = {
    "courier": 2, "cancelled-consent": 3, "cancelled": 4,
    "first-consent": 5, "first": 6, "discarded": 7, "no-review": 8,
    "staged-consent": 9, "staged": 10, "review": 11, "approved": 11,
    "counter": 13, "increment": 14, "decrement": 15,
}


def audit(text, arm, name):
    check = trace.arm_fixture.check_native if arm else trace.check_android_native.check
    check(text)
    other = trace.check_android_native.PREFIX if arm else "ARM64 APK "
    require(other not in text, "mixed native targets")
    records = trace.events(text, arm)
    require(tuple(r[1:] for r in records) == CALLS[:PREFIX[name]],
            f"unexpected native event sequence at {name}: {records}")
    sender = {r[0] for r in records[:11]}
    child = {r[0] for r in records[11:]}
    require(len(sender) == 1 and len(child) <= 1 and sender.isdisjoint(child),
            "unexpected sender / child code span")
    return records


def exercise(phone, read, wait, expected, *, arm):
    sample = trace.android["EXAMPLE"].read_bytes()
    require(hashlib.sha256(sample).hexdigest() == CHILD, "unexpected target APK")
    require(read(SECOND) == sample and read(TARGET) is None, "unexpected target state")
    trace.install(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                  digest=DIGEST, reopens=True)
    report = []

    def observe(name, installed=False):
        require(read(SECOND) == sample and read(SOURCE) == read(SAVED) == expected,
                "source or installed sender changed")
        require(read(TARGET) == (sample if installed else None),
                "unexpected target state after " + name)
        events = audit(phone.log.read_text(errors="replace"), arm, name)
        print(name, events[len(report):], flush=True)
        report[:] = events

    def stage(before, name, approve):
        header = choices(before)[0]
        tap(phone, 235, header, 3)
        picker = phone.frame(name + "-picker", lambda f: not choices(f)
                             and trace.android["contrast"](f, (36, 289, 435, 372), 45) > 130)
        # Two rows, Courier.apk followed by Sample.apk.
        tap(phone, 196, 348, 3)
        dialog = phone.frame(name + "-confirm", lambda f: primary(f, content["confirmation"])
                             and fraction(f, picker, (60, 385, 420, 600), 28) > 0.02)
        observe(name + "-consent")
        rows = bands(dialog, 399, 572, 712, lambda r, g, b: b > 170 and b > g + 40 and b > r + 65)
        require(len(rows) == 1, "no distinct confirmation control")
        tap(phone, 352 if approve else 126, rows[0], 3)
        label = (62, header - 135, 418, header - 30)
        new = phone.frame(name, lambda f: len(choices(f)) == 3 and not primary(f, content["confirmation"])
                          and fraction(f, before, label, 35) > 0.01)
        observe(name)
        return new

    tap(phone, 340, 944, 3)
    opened = phone.frame("courier", lambda f: len(choices(f)) == 3 and not primary(f, content["action"]))
    observe("courier")
    cancelled = stage(opened, "cancelled", False)
    ready = stage(cancelled, "first", True)
    tap(phone, 238, choices(ready)[2], 3)
    discarded = phone.frame("discarded", lambda f: len(choices(f)) == 3 and
                            fraction(f, ready, (54, 295, 426, 540), 36) > 0.006)
    observe("discarded")
    tap(phone, 238, choices(discarded)[1], 3)
    phone.frame("no-review", lambda f: len(choices(f)) == 3 and not primary(f, content["action"]))
    observe("no-review")
    staged = stage(discarded, "staged", True)
    tap(phone, 238, choices(staged)[1], 3)
    review = phone.frame("native-review", lambda f: primary(f, content["action"])
                         and fraction(f, staged, trace.SHEET, 28) > 0.25)
    observe("review")
    tap(phone, 340, 944, 3)
    installed = phone.frame("installed-target", lambda f: trace.open_controls(f) is not None
                            and fraction(f, review, trace.SHEET, 35) > 0.022)
    observe("approved", True)
    tap(phone, 340, 944, 3)
    box = trace.android["COUNTER"]
    first = phone.frame("counter-20", lambda f: fraction(f, installed, trace.SHEET) > 0.07
                        and trace.android["contrast"](f, box, 45) > 90)
    observe("counter", True)
    tap(phone, 237, 552, 2)
    plus = phone.frame("counter-27", lambda f: fraction(first, f, box, 45) > 0.028)
    observe("increment", True)
    tap(phone, 238, 616, 2)
    phone.frame("counter-24", lambda f: fraction(plus, f, box, 45) > 0.026
                and fraction(first, f, box, 45) > 0.024)
    observe("decrement", True)
    result = dict(architecture="aarch64" if arm else "x86_64", sender=DIGEST, target=CHILD, events=report)
    (phone.out / "result.json").write_text(json.dumps(result, indent=2) + "\n")


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with TemporaryDirectory(prefix="orbita-courier-") as folder:
        trace.release["check"](args, Path(folder).resolve(), APK, name="android_courier",
                               seed="seed-android-courier", runner=partial(exercise, arm=args.arm),
                               source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
