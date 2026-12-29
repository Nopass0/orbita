#!/usr/bin/env python3
"""Read the verified APK and persist its ZIP header in the private Orbita profile."""
from functools import partial
import hashlib
from pathlib import Path
import tempfile
import time

import apk_phone_trace as trace

ROOT = Path(__file__).resolve().parents[1]
APK = ROOT / "crates/orbita-apk/tests/apkpaths/ApkPaths.apk"
SOURCE = "/home/user/Загрузки/ApkPaths.apk"
PACKAGE = "dev.orbita.apkpaths"
SAVED = f"/home/user/Android/{PACKAGE}.apk"
STATE = f"/home/user/Android/.storage/{PACKAGE}.prs"
SHA256 = "8eaf563e57546a0b2d56d070134c3207d2cfd66c863d7b5c30612b8a63517f79"

# One event covers the verified Application constructor, attach and create.
# Each fresh Open then runs the two Activity callbacks.
START = ((51, 53), (2, 2))
STEPS = (
    ("opened", 944, "home", "Ready", START + ((54, 70),)),
    ("saved", 513, "home", "Header verified", ((76, 118),)),
    ("reopened", 944, "home", "Header verified", START + ((69, 108),)),
    ("cleared", 575, "home", "Ready", ((50, 65),)),
    ("rechecked", 944, "home", "Ready", START + ((54, 70),)),
)
ROWS = {"home": (459, ("Save header", "Clear"))}
WIDTHS = {"Ready": (57, 70), "Header verified": (143, 163),
          "Save header": (98, 116), "Clear": (37, 51)}
visible = partial(trace.visible, rows=ROWS, widths=WIDTHS)


def record(saved):
    # Encode the complete private state independently from the kernel.
    # Unexpected fields, paths, files or other APK versions must fail.
    owner = PACKAGE.encode("ascii")
    root = b"/data/user/0/" + owner + b"/files"
    code = b"/data/app/" + owner + b"/base.apk"
    raw = bytearray(b"ORBPREF\x02" if saved else b"ORBPREF\x01")
    raw += bytes([len(owner)]) + owner + bytes.fromhex(SHA256) + b"\x04"
    for key, value in [(b"apk", code), (b"directory", root), (b"readable", True), (b"root", root)]:
        raw += b"\x07startup" + bytes([len(key)]) + key
        if value is True:
            raw += b"\x01\x01"
        else:
            raw += b"\x02" + len(value).to_bytes(2, "little") + value
    if saved:
        raw += b"\x01\x0aheader.bin\x01\x04\x00PK\x03\x04"
    return bytes(raw)


def snapshot(read, stage):
    if stage in ("review", "installed"):
        trace.require(read(STATE) is None, "startup ran before Open")
        return None
    before, after = {"opened": (None, False), "saved": (False, True),
                     "reopened": (True, True), "cleared": (True, False),
                     "rechecked": (False, False)}[stage]
    expected = record(after)
    previous = None if before is None else record(before)
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        data = read(STATE)
        if data == expected:
            return {"bytes": len(data), "sha256": hashlib.sha256(data).hexdigest(),
                    "header.bin": "504b0304" if after else None}
        trace.require(data == previous, f"unexpected startup paths or private files at {stage}")
        time.sleep(0.3)
    raise TimeoutError(f"missing private update at {stage}")


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, visible=visible, marker="APKPATHS_CHECK",
                   snapshot=partial(snapshot, read))


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-apkpaths-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK, name="android_apkpaths",
                               seed="seed-android-apkpaths", runner=partial(exercise, arm=args.arm),
                               source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
