#!/usr/bin/env python3
"""Install ReadingMode and check lazy static fields across two DEX files.

The first Preview opens the private store. A later preview in the same
process keeps the original titles. New Open events see saved changes.
"""
from functools import partial
import hashlib
from pathlib import Path
import tempfile
import time

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/readingmode/ReadingMode.apk"
SHA256 = "97d5ef2b94b4e27526195024d7d16b78159629c6be52c08cfbdbd135f5f64a0c"
SOURCE = "/home/user/Загрузки/ReadingMode.apk"
PACKAGE = "dev.orbita.readingmode"
SAVED = f"/home/user/Android/{PACKAGE}.apk"
STATE = f"/home/user/Android/.storage/{PACKAGE}.prs"

# Measured from native service sites of both generators. The child
# onCreate and the triggered <clinit> share one protected event.
START = ((7, 7), (2, 2), (7, 9))
COLD_DAY = ((5, 5), (2, 2), (28, 42))
COLD_NIGHT = ((5, 5), (2, 2), (28, 43))
WARM = ((5, 5), (2, 2), (10, 15))
SAVE_NIGHT, SAVE_DAY = ((13, 15),), ((13, 14),)
DONE = ((2, 2),)
HOME = "Reading mode"
DAY, NIGHT = "Day reading", "Quiet evening"
STEPS = (
    ("opened", 944, "home", HOME, START),
    ("preview-day", 482, "preview", DAY, COLD_DAY),
    ("returned", 544, "home", HOME, DONE),
    ("saved-evening", 544, "home", "Evening saved", SAVE_NIGHT),
    ("still-day", 482, "preview", DAY, WARM),
    ("returned-again", 544, "home", "Evening saved", DONE),
    ("reopened", 944, "home", HOME, START),
    ("preview-evening", 482, "preview", NIGHT, COLD_NIGHT),
    ("from-evening", 544, "home", HOME, DONE),
    ("saved-day", 606, "home", "Day saved", SAVE_DAY),
    ("reset", 944, "home", HOME, START),
    ("preview-reset", 482, "preview", DAY, COLD_DAY),
)
ROWS = {"home": (428, ("Preview", "Save evening mode", "Save day mode")),
        "preview": (490, ("Done",))}
WIDTHS = {HOME: (99, 118), DAY: (80, 95), NIGHT: (96, 117),
          "Evening saved": (101, 123), "Day saved": (68, 90), "Done": (36, 51),
          "Preview": (59, 81), "Save evening mode": (154, 192), "Save day mode": (116, 150)}


def visible(frame, screen, status, previous):
    found = trace.visible(frame, screen, status, previous, rows=ROWS, widths=WIDTHS)
    if not found:
        return None
    # The first home title and the evening confirmation have similar
    # widths. A delayed redraw must not count as a successful save.
    for label in (HOME, "Evening saved", "Day saved", DAY, NIGHT):
        if label != status and label in previous:
            if len(previous[label] ^ found[status]) <= len(previous[label]) // 5:
                return None
    return found


def record(night):
    package = PACKAGE.encode("ascii")
    return (b"ORBPREF\x01" + bytes([len(package)]) + package + bytes.fromhex(SHA256)
            + b"\x01\x07display\x05night\x01" + bytes([int(night)]))


def snapshot(read, stage):
    if stage in {"review", "installed", "opened", "preview-day", "returned"}:
        trace.require(read(STATE) is None, f"unexpected private record at {stage}")
        return None
    night = stage not in {"saved-day", "reset", "preview-reset"}
    wanted = record(night)
    before = {"saved-evening": None, "saved-day": record(True)}.get(stage, wanted)
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        found = read(STATE)
        if found == wanted:
            return {"night": night, "bytes": len(found), "sha256": hashlib.sha256(found).hexdigest()}
        trace.require(found == before, f"unexpected private record at {stage}")
        time.sleep(0.3)
    raise TimeoutError(f"missing preferences at {stage}")


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, marker="READING_MODE_CHECK",
                   visible=visible,
                   snapshot=partial(snapshot, read))


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-readingmode-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK,
                               name="android_readingmode", seed="seed-android-readingmode",
                               runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
