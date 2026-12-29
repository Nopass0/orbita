#!/usr/bin/env python3
"""Exercise typed decimal recovery before an Orbita Phone Activity opens."""
from functools import partial
import hashlib
from pathlib import Path
import tempfile
import time

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/notesize/Notesize.apk"
SHA256 = "c4db28b24e654d28334cc717049f82b40728d7ae9d3d8a3e574e0c7e70d7dfaf"
SOURCE = "/home/user/Загрузки/Notesize.apk"
PACKAGE = "dev.orbita.notesize"
SAVED = f"/home/user/Android/{PACKAGE}.apk"
STATE = f"/home/user/Android/.storage/{PACKAGE}.prs"

# Application init + create, Activity init, Activity create. A catch
# consumes move-exception and updates the preference before drawing.
RECOVER = ((21, 21), (2, 2), (19, 23))
ACCEPT = ((14, 15), (2, 2), (22, 28))
STEPS = (
    ("opened", 944, "main", "Size restored", RECOVER),
    ("saved", 513, "main", "Saved 22", ((13, 13),)),
    ("accepted", 944, "main", "Size accepted", ACCEPT),
    ("damaged", 575, "main", "Saved invalid", ((13, 13),)),
    ("repaired", 944, "main", "Size restored", RECOVER),
)
ROWS = {"main": (459, ("Save 22", "Save invalid"))}
WIDTHS = {"Size restored": (91, 105), "Size accepted": (100, 113),
          "Saved 22": (60, 76), "Saved invalid": (91, 106),
          "Save 22": (59, 75), "Save invalid": (91, 110)}


def visible(frame, screen, status, previous):
    found = trace.visible(frame, screen, status, previous, rows=ROWS, widths=WIDTHS)
    if found is None:
        return None
    # A repeated restoration must match the original. Distinct messages
    # can have the same width, so reject a stale earlier message as well.
    for _, _, _, label, _ in STEPS:
        if label != status and label in previous:
            mask = previous[label]
            if len(mask ^ found[status]) <= len(mask) // 5:
                return None
    return found


def record(value):
    package = PACKAGE.encode("ascii")
    store = package + b"_preferences"
    return (b"ORBPREF\x01" + bytes([len(package)]) + package + bytes.fromhex(SHA256)
            + bytes([1, len(store)]) + store + b"\x04size\x02"
            + len(value).to_bytes(2, "little") + value)


def snapshot(read, stage):
    if stage in {"review", "installed"}:
        trace.require(read(STATE) is None, "preferences created before Open")
        return None
    before, after = {"opened": (None, b"18"), "saved": (b"18", b"22"),
                     "accepted": (b"22", b"22"), "damaged": (b"22", b"bad"),
                     "repaired": (b"bad", b"18")}[stage]
    wanted = record(after)
    previous = None if before is None else record(before)
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        actual = read(STATE)
        if actual == wanted:
            return {"bytes": len(actual), "sha256": hashlib.sha256(actual).hexdigest()}
        trace.require(actual == previous, f"unexpected private record at {stage}")
        time.sleep(0.3)
    raise TimeoutError(f"missing preference update at {stage}")


def exercise(phone, read, wait, expected, *, arm):
    def inspect(stage):
        result = snapshot(read, stage)
        trace.require("Checked" not in phone.log.read_text(errors="replace"),
                      "private debug message in serial output")
        return result

    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, marker="NOTESIZE_CHECK",
                   visible=visible, snapshot=inspect)


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-notesize-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK, name="android_notesize",
                               seed="seed-android-notesize", runner=partial(exercise, arm=args.arm),
                               source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
