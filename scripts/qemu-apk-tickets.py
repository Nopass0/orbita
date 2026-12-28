#!/usr/bin/env python3
"""Install the signed D8 ticket example on a fresh offline Orbita phone.

Every tap must produce exactly one native event, including a Next tap while
paused. Check both the event path and independent regions of the screen.
"""
from functools import partial
import json
from pathlib import Path
import runpy
import tempfile

import arm_fixture
import check_android_native

HERE = Path(__file__).resolve().parent
release = runpy.run_path(str(HERE / "qemu-apk-release.py"))
android, require, tap = release["android"], release["require"], release["tap"]
fraction, SHEET = android["fraction"], android["SHEET"]
APK = HERE.parent / "crates/orbita-apk/tests/atomic/Tickets.apk"
SOURCE = "/home/user/Загрузки/Tickets.apk"
SAVED = "/home/user/Android/dev.orbita.atomic.apk"
# Standard 480x1040 phone, one left-aligned label and two centred buttons.
# Tap to the right of the captions so no pointer can mask a changed glyph.
NUMBER = (28, 439, 116, 482)
NEXT = (135, 493, 337, 535)
MODE = (149, 554, 330, 595)
# Calls and charged steps from the D8 branches checked by native/tests.rs.
START = ((8, 9), (34, 35))
TAPS = (
    ("advance", 513, (12, 16), "next", "running"),
    ("pause", 575, (8, 14), "same", "paused"),
    ("held", 513, (5, 7), "same", "paused"),
    ("resume", 575, (10, 15), "same", "running"),
    ("advance-again", 513, (12, 16), "next", "running"),
)


def events(text, arm):
    if arm:
        return [tuple(map(int, event.groups())) for line in text.splitlines()
                if (event := arm_fixture.EVENT.fullmatch(line))]
    return [tuple(map(int, m.groups()[1:4])) for m in check_android_native.ENTRY.finditer(text)]


def audit(text, arm, count):
    """Reject repeats, missing callbacks and a different execution image."""
    if arm:
        arm_fixture.check_native(text)
    else:
        check_android_native.check(text)
    records = events(text, arm)
    expected = START + tuple(t[2] for t in TAPS[:count])
    require(tuple(event[1:] for event in records) == expected,
            f"unexpected Tickets calls and steps, expected {expected}, got {records}")
    require(len({record[0] for record in records}) == 1, "native text span changed")
    return records


def mask(frame, area):
    """Use per-scanline contrast so a changed button tint cannot pass."""
    left, top, right, bottom = area
    pixels = set()
    for y in range(top, bottom):
        offset = 3 * 480 * y + 1
        paper = frame[offset + 3 * left]
        for x in range(left, right):
            if abs(frame[offset + 3 * x] - paper) > 62:
                pixels.add((x, y))
    return pixels


def regions(frame):
    digits, advance, mode = (mask(frame, area) for area in (NUMBER, NEXT, MODE))
    if len(digits) < 54 or len(advance) < 120 or len(mode) < 70:
        return None
    return digits, advance, mode


def matches(frame, numbers, running, paused, change, state):
    observed = regions(frame)
    if observed is None:
        return False
    digits, advance, mode = observed
    if len(advance ^ running[1]) > len(running[1]) // 5:
        return False
    if change == "same":
        if len(digits ^ numbers[-1]) > 4:
            return False
    elif any(len(digits ^ prior) < 18 for prior in numbers):
        return False
    if state == "running":
        return len(mode ^ running[2]) <= len(running[2]) // 5
    if len(mode ^ running[2]) < len(running[2]) // 2:
        return False
    return paused is None or len(mode ^ paused) <= len(paused) // 5


def exercise(phone, read, wait, expected, *, arm):
    require(read(SOURCE) == expected, "different input file")
    before = android["review"](phone, False)
    require(read(SAVED) is None, "installed before approval")
    tap(phone, 340, 944, 2)
    wait()
    installed = phone.frame("installed", lambda f: fraction(f, before, SHEET, 35) > 0.022)
    require(read(SAVED) == expected, "installed APK differs")
    check = arm_fixture.check_native if arm else check_android_native.check
    check(phone.log.read_text(errors="replace"), review_only=True)
    tap(phone, 340, 944, 2)
    opened = phone.frame("tickets", lambda f: fraction(f, installed, SHEET) > 0.07
                         and regions(f) is not None)
    records = audit(phone.log.read_text(errors="replace"), arm, 0)
    running = regions(opened)
    numbers, paused = [running[0]], None
    frames, changed_pixels = ["tickets"], []
    for count, (name, y, _, change, state) in enumerate(TAPS, 1):
        tap(phone, 367, y, 2)
        # A successful Next while paused leaves both labels unchanged.
        # A still frame before its EL0 or ring 3 return is insufficient.
        def captured(frame):
            text = phone.log.read_text(errors="replace")
            return (len(events(text, arm)) >= len(START) + count
                    and matches(frame, numbers, running, paused, change, state))

        frame = phone.frame(name, captured)
        records = audit(phone.log.read_text(errors="replace"), arm, count)
        require(read(SAVED) == read(SOURCE) == expected, "package changed while open")
        seen = regions(frame)
        changed_pixels.append(len(seen[0] ^ numbers[-1]))
        if change == "next":
            numbers.append(seen[0])
        if paused is None and state == "paused":
            paused = seen[2]
        frames.append(name)
    report = {"target": "arm64" if arm else "x86_64", "frames": frames,
              "code_bytes": records[0][0], "events": [r[1:] for r in records],
              "distinct_numbers": len(numbers), "number_mask_changes": changed_pixels,
              "paused_advance_unchanged": changed_pixels[2] <= 4}
    (phone.out / "result.json").write_text(json.dumps(report, indent=2) + "\n")
    print("TICKETS_CHECK", report, flush=True)


def main():
    args = release["parse"](release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-tickets-") as temp:
        release["check"](args, Path(temp).resolve(), APK,
                         name="android_tickets", seed="seed-android-tickets",
                         runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
