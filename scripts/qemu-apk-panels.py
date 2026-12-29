#!/usr/bin/env python3
"""Check the Android XML settings page and its signed private record on Orbita Phone."""
from functools import partial
import hashlib
from pathlib import Path
import tempfile
import time

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/panels/Panels.apk"
SHA256 = "99df7efe094573e2aa10001ca749517f2ccf5998443c23976a69651f61552b2b"
SOURCE = "/home/user/Загрузки/Panels.apk"
PACKAGE = "dev.orbita.panels"
SAVED = f"/home/user/Android/{PACKAGE}.apk"
STATE = f"/home/user/Android/.storage/{PACKAGE}.prs"

# No DEX click handler is registered. The native preference controls must
# update the private profile without inventing additional execution events.
START = ((2, 2), (31, 38))
STEPS = (
    ("opened", 944, "default", "Medium", START),
    ("wrapped", (270, 208), "on", "Medium", ()),
    ("choices", (270, 398), "choices", "Medium", ()),
    ("large", (270, 518), "on", "Large", ()),
    ("reopened", 944, "on", "Large", START),
    ("unwrapped", (270, 208), "off", "Large", ()),
    ("after-change", 944, "off", "Large", START),
)


def record(wrap, large):
    def field(data):
        return bytes([len(data)]) + data

    package = PACKAGE.encode("ascii")
    store = field(package + b"_preferences")
    fields = []
    if large:
        # entryValues contains lowercase "large". The translated label is separate.
        fields.append(store + field(b"font") + b"\x02\x05\x00large")
    fields.append(store + field(b"wrap") + bytes([1, int(wrap)]))
    return (b"ORBPREF\x01" + field(package) + bytes.fromhex(SHA256)
            + bytes([len(fields)]) + b"".join(fields))


def snapshot(read, stage):
    if stage in {"review", "installed", "opened"}:
        trace.require(read(STATE) is None, f"premature private state at {stage}")
        return None
    checked = record(True, False)
    selected = record(True, True)
    unchecked = record(False, True)
    before, wanted = {
        "wrapped": (None, checked),
        "choices": (checked, checked),
        "large": (checked, selected),
        "reopened": (selected, selected),
        "unwrapped": (selected, unchecked),
        "after-change": (unchecked, unchecked),
    }[stage]
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        actual = read(STATE)
        if actual == wanted:
            return {"bytes": len(actual), "sha256": hashlib.sha256(actual).hexdigest()}
        trace.require(actual == before, f"unexpected private record at {stage}")
        time.sleep(0.3)
    raise TimeoutError(f"no private preference update at {stage}")


def glyphs(frame, x, y):
    """The checkbox shifts its caption. Exclude the icon and the cursor."""
    ink = set()
    for row in range(y - 16, y + 17):
        offset = 3 * (480 * row + x) + 1
        paper = frame[3 * (480 * row + 210) + 1]
        for dx, sample in enumerate(frame[offset:offset + 3 * 137:3]):
            if abs(sample - paper) > 65:
                ink.add((dx, row))
    if len(ink) < 70:
        return None
    left = min(dx for dx, _ in ink)
    top = min(row for _, row in ink)
    return max(dx for dx, _ in ink) - left + 1, {(dx - left, row - top) for dx, row in ink}


def visible(frame, screen, status, previous):
    # The fixture has a spinner. Its card stays anchored at the top when
    # the list unfolds. Reading all six labels also detects the unremoved row.
    rows = [
        ("Reader", 36, 158, 41, 64),
        ("Wrap lines", 71, 208, 58, 87),
        ("File type", 36, 258, 49, 78),
        ("Plain text", 36, 302, 53, 85),
        ("Font size", 36, 346, 51, 84),
        (status, 48, 398, *((56, 78) if status == "Medium" else (36, 53))),
    ]
    if screen == "choices":
        rows.extend([("Medium option", 42, 458, 53, 76), ("Large option", 42, 518, 35, 53)])
    elif glyphs(frame, 42, 518) is not None:
        return None
    masks = {}
    for label, x, y, low, high in rows:
        value = glyphs(frame, x, y)
        if value is None:
            return None
        width, mask = value
        if not low <= width <= high:
            return None
        if label in previous and len(previous[label] ^ mask) > len(previous[label]) // 5:
            return None
        masks[label] = mask
    accent = 0
    for row in range(192, 224):
        for x in range(43, 70):
            offset = 3 * (480 * row + x)
            accent += frame[offset + 2] - frame[offset] > 110
    if screen in {"on", "choices"}:
        if not 150 <= accent <= 340:
            return None
    elif accent > 8:
        return None
    return masks


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, marker="PANELS_CHECK",
                   visible=visible, snapshot=partial(snapshot, read))


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-panels-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK,
                               name="android_panels", seed="seed-android-panels",
                               runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
