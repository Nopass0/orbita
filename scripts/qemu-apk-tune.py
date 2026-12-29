#!/usr/bin/env python3
"""Exercise synchronous preference callbacks inside a single Orbita Phone event."""
from functools import partial
import hashlib
from pathlib import Path
import tempfile
import time

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/tune/Tune.apk"
SHA256 = "c2d3fcd3c9d30badff8624926caf954dcfb19305d5dd6a8b9d2a9e19fff550e1"
SOURCE = "/home/user/Загрузки/Tune.apk"
PACKAGE = "dev.orbita.tune"
SAVED = f"/home/user/Android/{PACKAGE}.apk"
STATE = f"/home/user/Android/.storage/{PACKAGE}.prs"

# The first Save call includes the theme callback and its nested flag
# callback. The final Save notifies only once, as the flag is already set.
STEPS = (
    ("opened", 944, "main", "Waiting", ((2, 2), (17, 21))),
    ("nested", 513, "main", "Heard twice", ((38, 46),)),
    ("unchanged", 513, "main", "Same value", ((13, 13),)),
    ("stopped", 575, "main", "Unsubscribed", ((15, 15),)),
    ("reopened", 944, "main", "Already heard", ((2, 2), (17, 22))),
    ("changed", 513, "main", "Theme changed", ((26, 29),)),
)
ROWS = {"main": (459, ("Save theme", "Stop listening"))}
WIDTHS = {"Waiting": (49, 64), "Heard twice": (81, 98), "Same value": (76, 92),
          "Unsubscribed": (95, 111), "Already heard": (97, 114),
          "Theme changed": (112, 126), "Save theme": (90, 109), "Stop listening": (107, 126)}


def visible(frame, screen, status, previous):
    found = trace.visible(frame, screen, status, previous, rows=ROWS, widths=WIDTHS)
    if found is None:
        return None
    for _, _, _, label, _ in STEPS:
        if label != status and label in previous:
            mask = previous[label]
            if len(mask ^ found[status]) <= len(mask) // 5:
                return None
    return found


def record(theme):
    package = PACKAGE.encode("ascii")
    name = package + b"_preferences"
    store = bytes([len(name)]) + name
    return (b"ORBPREF\x01" + bytes([len(package)]) + package + bytes.fromhex(SHA256)
            + b"\x02" + store + b"\x08notified\x01\x01" + store + b"\x05theme\x02"
            + len(theme).to_bytes(2, "little") + theme)


def snapshot(read, stage):
    if stage in {"review", "installed", "opened"}:
        trace.require(read(STATE) is None, "registration alone must not persist anything")
        return None
    before, after = {"nested": (None, b"dark"), "unchanged": (b"dark", b"dark"),
                     "stopped": (b"dark", b"light"), "reopened": (b"light", b"light"),
                     "changed": (b"light", b"dark")}[stage]
    wanted = record(after)
    previous = None if before is None else record(before)
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        actual = read(STATE)
        if actual == wanted:
            return {"bytes": len(actual), "sha256": hashlib.sha256(actual).hexdigest()}
        trace.require(actual == previous, f"partial or unexpected private record at {stage}")
        time.sleep(0.3)
    raise TimeoutError(f"missing preference update at {stage}")


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, marker="TUNE_CHECK",
                   visible=visible, snapshot=partial(snapshot, read))


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-tune-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK, name="android_tune",
                               seed="seed-android-tune", runner=partial(exercise, arm=args.arm),
                               source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
