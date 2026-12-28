#!/usr/bin/env python3
"""Install the signed two-DEX SessionOwner APK on an offline Orbita phone.

Compare the saved package, native events and visible controls at each tap.
Use --arm for AArch64. The default guest runs x86-64 Orbita Phone.
"""
from functools import partial
import hashlib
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
APK = HERE.parent / "crates/orbita-apk/tests/sessionowner/SessionOwner.apk"
SHA256 = "62d19ab4cf7619033403e3088e86fe3db673349f90dec70e494f9f5aa1cb86f9"
SOURCE = "/home/user/Загрузки/SessionOwner.apk"
SAVED = "/home/user/Android/dev.orbita.sessionowner.apk"

# Each tuple groups the (gate calls, charged steps) produced by one tap.
# Both native back ends check these D8 paths in orbita-apk/src/native/tests.rs.
# finish() restores the previous view. Only Refresh rereads the shared field.
START = ((10, 12), (2, 2), (17, 21))
DETAILS = ((5, 5), (2, 2), (16, 20))
EMPTY_DETAILS = ((5, 5), (2, 2), (16, 19))
FINISH = ((5, 6),)
STEPS = (
    ("owner", 944, "home", "package", START),
    ("shared", 482, "detail", "same", DETAILS),
    ("closed", 513, "detail", "closed", ((7, 8),)),
    ("returned", 575, "home", "package", FINISH),
    ("refreshed", 544, "home", "empty", ((8, 10),)),
    ("empty-detail", 482, "detail", "empty", EMPTY_DETAILS),
    ("empty-return", 575, "home", "empty", FINISH),
    ("reopened", 606, "home", "package", ((17, 20),)),
    ("already-open", 606, "home", "package", ((16, 18),)),
    ("shared-again", 482, "detail", "same", DETAILS),
)

# The standard 480x1040 phone centres each column. The third 52px button
# and its 10px gap shift the first three home rows up by 31px.
ROWS = {"home": (428, ("inspect", "refresh", "open")),
        "detail": (459, ("close", "finish"))}
# Ink spans in Onest 600 at 21sp (status) and 18sp (buttons).
WIDTHS = {"package": (216, 274), "same": (157, 189), "closed": (132, 156),
          "empty": (92, 127), "inspect": (112, 147), "refresh": (54, 79),
          "open": (99, 132), "close": (99, 132), "finish": (125, 163)}


def events(text, arm):
    if arm:
        return [tuple(map(int, event.groups())) for line in text.splitlines()
                if (event := arm_fixture.EVENT.fullmatch(line))]
    return [tuple(map(int, m.groups()[1:4])) for m in check_android_native.ENTRY.finditer(text)]


def audit(text, arm, expected):
    """Check the complete prefix, including boot isolation and approval."""
    check = arm_fixture.check_native if arm else check_android_native.check
    check(text, review_only=not expected)
    other = check_android_native.PREFIX if arm else "ARM64 APK "
    require(other not in text, "mixed native targets")
    records = events(text, arm)
    require(tuple(r[1:] for r in records) == expected,
            f"unexpected SessionOwner events, expected {expected}, got {records}")
    require(len({r[0] for r in records}) <= 1, "native text span changed")
    return records


def glyphs(frame, y):
    """Remove row tint and vertical position before comparing glyphs."""
    points = set()
    for row in range(y - 17, y + 21):
        offset = 3 * (480 * row + 86) + 1
        paper = frame[offset]
        for x, sample in enumerate(frame[offset:offset + 3 * 308:3], 86):
            if abs(sample - paper) > 62:
                points.add((x, row))
    if len(points) < 120:
        return None
    left = min(x for x, _ in points)
    right = max(x for x, _ in points)
    if abs(left + right - 479) > 16:
        return None
    top = min(row for _, row in points)
    return right - left + 1, {(x, row - top) for x, row in points}


def visible(frame, screen, status, previous):
    """Require every expected label and reuse its first observed mask."""
    y, buttons = ROWS[screen]
    found = {}
    for i, label in enumerate((status,) + buttons):
        value = glyphs(frame, y if i == 0 else y + 54 + 62 * (i - 1))
        if value is None:
            return None
        span, mask = value
        low, high = WIDTHS[label]
        if not low <= span <= high:
            return None
        if label in previous and len(previous[label] ^ mask) > len(previous[label]) // 5:
            return None
        found[label] = mask
    return found


def exercise(phone, read, wait, expected, *, arm):
    def serial():
        return phone.log.read_text(errors="replace")

    require(hashlib.sha256(expected).hexdigest() == SHA256, "unexpected signed SessionOwner APK")
    require(read(SOURCE) == expected, "different input APK")
    before = android["review"](phone, False)
    require(read(SAVED) is None, "installed before approval")
    audit(serial(), arm, ())
    tap(phone, 340, 944, 2)
    wait()
    installed = phone.frame("installed", lambda f: fraction(f, before, SHEET, 35) > 0.022)
    require(read(SAVED) == read(SOURCE) == expected, "installed APK differs")
    audit(serial(), arm, ())

    masks, history, sequence = {}, [], ()
    for name, y, screen, status, group in STEPS:
        sequence += group
        # Keep the pointer outside the text windows.
        tap(phone, 340 if y == 944 else 405, y, 2)

        def ready(frame):
            # The second Open leaves the screen unchanged. Wait for its
            # own protected return before accepting a matching frame.
            return (len(events(serial(), arm)) >= len(sequence)
                    and (y != 944 or fraction(frame, installed, SHEET) > 0.07)
                    and visible(frame, screen, status, masks) is not None)

        frame = phone.frame(name, ready)
        records = audit(serial(), arm, sequence)
        require(read(SAVED) == read(SOURCE) == expected, "package changed while open")
        found = visible(frame, screen, status, masks)
        for label, mask in found.items():
            masks.setdefault(label, mask)
        history.append({"frame": name, "screen": screen, "status": status,
                        "status_pixels": len(found[status]), "events": [r[1:] for r in records[-len(group):]]})
    report = {"target": "arm64" if arm else "x86_64", "apk_sha256": SHA256,
              "code_bytes": records[0][0], "event_count": len(records), "steps": history}
    (phone.out / "result.json").write_text(json.dumps(report, indent=2) + "\n")
    print("SESSION_OWNER_CHECK", report, flush=True)


def main():
    args = release["parse"](release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-sessionowner-") as temp:
        release["check"](args, Path(temp).resolve(), APK,
                         name="android_sessionowner", seed="seed-android-sessionowner",
                         runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
