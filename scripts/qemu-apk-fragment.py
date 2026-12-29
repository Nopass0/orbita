#!/usr/bin/env python3
"""Exercise an SDK Fragment on one offline Orbita Phone, including a fresh second Open."""
from functools import partial
import hashlib
from pathlib import Path
import tempfile
import time

import apk_phone_trace as trace

ROOT = Path(__file__).resolve().parents[1]
DIGESTS = {
    "fragment": "9dac21e055420e7940ed554768d6556a1c7f3ae89182e970b6c7ad5ddb419c28",
    "choice": "0a8c770197e0dcb34d2ad66dc4a59509c71ab8a7c02f48bbe9f3fbfa409b4742",
    "caption": "6cb44a01d86909873916d9515913633b3e2f0e482bafc795c2a241fa51393637",
    "fields": "39d9dd852a2a7966cbc0b11eeba31f5ba37e010fb1a67a5eafc65694a6f58b19",
    "args": "6deb824eedd5a1524100397797555c8b71b224b5324b3b218a6accac667f5e9f",
}
# The Activity constructor has its own event. The Activity's onCreate,
# ReaderFragment constructor, attach, create, view, viewCreated and resume
# share one native reservation and instruction budget.
OPEN = {
    "fragment": ((2, 2), (31, 37)),
    "args": ((2, 2), (43, 49)),
    "fields": ((2, 2), (37, 43)),
    "caption": ((2, 2), (44, 51)),
    # A fresh launcher Intent has no extras. Only one constructor is taken.
    "choice": ((2, 2), (35, 42)),
}
TITLES = {"fragment": "Fragment ready", "args": "Arguments ready", "choice": "Choice ready",
          "fields": "Stored field"}
# Neither the XML's initial caption (~43px) nor the Bundle's overwritten
# value (~37px) may satisfy the callback or the second launch.
visible = partial(trace.visible, rows={"page": (167, ())},
                  widths={"Fragment ready": (129, 144), "Arguments ready": (140, 156),
                          "Choice ready": (106, 119), "Pressed": (63, 73),
                          "Stored field": (93, 104),
                          "Ready": (49, 59), "Caption saved": (115, 127),
                          "Remembered title": (143, 157)})


def steps(app):
    if app == "caption":
        return (
            ("opened", 944, "page", "Ready", OPEN[app]),
            ("pressed", 167, "page", "Caption saved", ((13, 13),)),
            ("reopened", 944, "page", "Remembered title", OPEN[app]),
            ("pressed-again", 167, "page", "Caption saved", ((13, 13),)),
        )
    return (
        ("opened", 944, "page", TITLES[app], OPEN[app]),
        ("pressed", 167, "page", "Pressed", ((4, 4),)),
        ("reopened", 944, "page", TITLES[app], OPEN[app]),
        ("pressed-again", 167, "page", "Pressed", ((4, 4),)),
    )


def caption_record():
    package = b"dev.orbita.caption"
    store = package + b"_preferences"
    return (b"ORBPREF\x01" + bytes([len(package)]) + package + bytes.fromhex(DIGESTS["caption"])
            + bytes([1, len(store)]) + store + b"\x07caption\x02\x10\x00Remembered title")


def snapshot(app, read, stage):
    path = f"/home/user/Android/.storage/dev.orbita.{app}.prs"
    if app != "caption" or stage in ("review", "installed", "opened"):
        trace.require(read(path) is None, f"unexpected private record at {stage}")
        return None
    expected = caption_record()
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        data = read(path)
        if data == expected:
            return {"sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data)}
        trace.require(stage == "pressed" and data is None, f"wrong private record at {stage}")
        time.sleep(0.3)
    raise TimeoutError(f"preference write at {stage}")


def exercise(phone, read, wait, expected, *, arm, app, source, saved):
    trace.exercise(phone, read, wait, expected, arm=arm, source=source, saved=saved,
                   digest=DIGESTS[app], steps=steps(app), visible=visible,
                   snapshot=partial(snapshot, app, read), marker=app.upper() + "_CHECK")


def inputs(app):
    if app not in DIGESTS:
        raise ValueError("unknown Fragment sample")
    apk = ROOT / f"crates/orbita-apk/tests/{app}/{app.capitalize()}.apk"
    source = f"/home/user/Загрузки/{apk.name}"
    saved = f"/home/user/Android/dev.orbita.{app}.apk"
    return apk, source, saved


def main():
    parser = trace.release["phone_arguments"](__doc__)
    parser.add_argument("--app", choices=tuple(DIGESTS), default="fragment")
    args = trace.release["parse"](parser)
    app = args.app
    apk, source, saved = inputs(app)
    runner = partial(exercise, arm=args.arm, app=app, source=source, saved=saved)
    with tempfile.TemporaryDirectory(prefix=f"orbita-{app}-") as temp:
        trace.release["check"](args, Path(temp).resolve(), apk, name="android_" + app,
                               seed="seed-android-" + app, runner=runner, source=source, saved=saved)


if __name__ == "__main__":
    main()
