#!/usr/bin/env python3
"""Check Android PreferenceManager and the matching private record on Orbita Phone."""
from functools import partial
import hashlib
from pathlib import Path
import tempfile
import time

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/defaults/Defaults.apk"
SHA256 = "d10d2f04d056b54749253e2afc33a8e494163f6970334c39c642f18a094409a4"
SOURCE = "/home/user/Загрузки/Defaults.apk"
PACKAGE = "dev.orbita.defaults"
SAVED = f"/home/user/Android/{PACKAGE}.apk"
STATE = f"/home/user/Android/.storage/{PACKAGE}.prs"

# One Application bootstrap followed by Activity.<init> and onCreate.
START = ((13, 13), (2, 2), (19, 22))
STEPS = (
    ("opened", 944, "main", "App ready", START),
    ("saved", 513, "main", "Blue selected", ((18, 19),)),
    ("reopened", 944, "main", "Blue selected", START),
    ("reset", 575, "main", "App ready", ((20, 21),)),
    ("after-reset", 944, "main", "App ready", START),
)
ROWS = {"main": (459, ("Save theme", "Reset theme"))}
# The unstyled TextView uses 16sp, the two buttons use 18sp.
WIDTHS = {"App ready": (70, 86), "Blue selected": (94, 111),
          "Save theme": (88, 112), "Reset theme": (96, 122)}


def record(blue):
    """Exact sorted record. The APK digest belongs to the whole signed file."""
    def field(name):
        return bytes([len(name)]) + name

    package = PACKAGE.encode("ascii")
    store = field(package + b"_preferences")
    pairs = [(b"boot", b"App ready")]
    if blue:
        pairs.append((b"choice", b"Blue selected"))
    return (b"ORBPREF\x01" + field(package) + bytes.fromhex(SHA256) + bytes([len(pairs)])
            + b"".join(store + field(key) + b"\x02" + len(value).to_bytes(2, "little") + value
                       for key, value in pairs))


def snapshot(read, stage):
    if stage in {"review", "installed"}:
        trace.require(read(STATE) is None, "preferences created before Open")
        return None
    selected = {"opened": False, "saved": True, "reopened": True,
                "reset": False, "after-reset": False}[stage]
    wanted = record(selected)
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        actual = read(STATE)
        if actual == wanted:
            return {"sha256": hashlib.sha256(actual).hexdigest(), "bytes": len(actual)}
        # A pending flush may only expose the previous complete record.
        previous = {"opened": None, "saved": record(False), "reset": record(True)}.get(stage, wanted)
        trace.require(actual == previous, f"unexpected private record at {stage}")
        time.sleep(0.3)
    raise TimeoutError(f"no private preference update at {stage}")


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, marker="DEFAULT_PREFERENCES_CHECK",
                   visible=partial(trace.visible, rows=ROWS, widths=WIDTHS),
                   snapshot=partial(snapshot, read))


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-defaults-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK,
                               name="android_defaults", seed="seed-android-defaults",
                               runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
