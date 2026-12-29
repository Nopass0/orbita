#!/usr/bin/env python3
"""Verify application-local Log.d and the sole persisted boolean on Orbita Phone."""
from functools import partial
import hashlib
from pathlib import Path
import tempfile
import time

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/logbook/Logbook.apk"
SHA256 = "ef611c99362c3672f4476dc4bda3d04c49390102956b52a710ed38e792c6e904"
SOURCE = "/home/user/Загрузки/Logbook.apk"
SAVED = "/home/user/Android/dev.orbita.logbook.apk"
STATE = "/home/user/Android/.storage/dev.orbita.logbook.prs"

START = ((15, 16), (2, 2), (15, 19))
STEPS = (
    ("opened", 944, "main", "Ready to write", START),
    ("empty", 575, "main", "No notes", ((9, 11),)),
    ("saved", 513, "main", "Note saved", ((15, 19),)),
    ("found", 575, "main", "Note found", ((9, 12),)),
    ("new-session", 944, "main", "Ready to write", START),
    ("empty-again", 575, "main", "No notes", ((9, 11),)),
)
ROWS = {"main": (459, ("Write note", "Check note"))}
WIDTHS = {"Ready to write": (103, 118), "No notes": (60, 74),
          "Note saved": (78, 91), "Note found": (78, 91),
          "Write note": (82, 100), "Check note": (89, 108)}


def visible(frame, screen, status, previous):
    found = trace.visible(frame, screen, status, previous, rows=ROWS, widths=WIDTHS)
    if found is None:
        return None
    # The two affirmative labels have similar widths. A stale Save
    # frame must not count as the result of reading the stored boolean.
    for label in ("Note saved", "Note found"):
        if label in previous and status != label:
            mask = previous[label]
            if len(mask ^ found[status]) <= len(mask) // 5:
                return None
    return found


def record(written):
    # All bytes must match. The debug record itself cannot be persisted.
    return (b"ORBPREF\x01\x12dev.orbita.logbook" + bytes.fromhex(SHA256)
            + b"\x01\x1edev.orbita.logbook_preferences\x07written\x01" + bytes([written]))


def snapshot(read, stage):
    if stage in ("review", "installed"):
        trace.require(read(STATE) is None, "private state before Open")
        return None
    written = {"opened": False, "empty": False, "saved": True, "found": True,
               "new-session": False, "empty-again": False}[stage]
    expected = record(written)
    prior = {"opened": None, "saved": record(False), "new-session": record(True)}.get(stage, expected)
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        data = read(STATE)
        if data == expected:
            return {"bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}
        trace.require(data == prior, f"unexpected private state at {stage}")
        time.sleep(0.3)
    raise TimeoutError("missing preference update")


def exercise(phone, read, wait, expected, *, arm):
    def inspect(stage):
        result = snapshot(read, stage)
        text = phone.log.read_text(errors="replace")
        trace.require(all(s not in text for s in ("Starting a session", "New note")),
                      "private debug message in serial output")
        return result

    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, marker="LOGBOOK_CHECK",
                   visible=visible, snapshot=inspect)


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-logbook-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK, name="android_logbook",
                               seed="seed-android-logbook", runner=partial(exercise, arm=args.arm),
                               source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
