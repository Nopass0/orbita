#!/usr/bin/env python3
"""Verify stacked buttons or Activity themes on one fresh, disconnected Orbita Phone."""
from functools import partial
import hashlib
from pathlib import Path
import tempfile
import time

import apk_phone_trace as trace

ROOT = Path(__file__).resolve().parents[1]
DIGESTS = {
    "frame": "519c98a43d62aa9a585fa8c5c61e41b6489b7434ddf30203e53a331b9a52f8d1",
    "shade": "e5fbbc42f7f183cd562e49939e965db92a043b88aa730dc8ec266744b47f579d",
}
# The coordinates are in a 480x1040 phone. Both overlays must respond to
# exactly the same tap point. A duplicate handler fails the event audit.
STEPS = {
    "frame": (
        ("opened", 944, "frame", "Hide top", ((2, 2), (11, 14))),
        ("hidden", 167, "frame", "Show top", ((6, 7),)),
        ("shown", 167, "frame", "Hide top", ((9, 12),)),
        ("hidden-again", 167, "frame", "Show top", ((6, 7),)),
        ("shown-again", 167, "frame", "Hide top", ((9, 12),)),
    ),
    "shade": (
        ("opened", 944, "black", "Dark", ((2, 2), (43, 52))),
        ("save-day", 543, "black", "Light saved", ((13, 15),)),
        ("reopened", 944, "white", "Light", ((2, 2), (43, 54))),
        ("save-night", 605, "white", "Dark saved", ((13, 14),)),
        ("restored", 944, "black", "Dark", ((2, 2), (43, 52))),
    ),
}
WIDTHS = {"Hide top": (67, 76), "Show top": (78, 88),
          "Dark": (30, 37), "Light": (33, 41), "Light saved": (80, 93),
          "Dark saved": (77, 89), "size": (65, 80), "day": (150, 168), "night": (150, 168)}


def visible(frame, screen, status, previous):
    if screen == "frame":
        rows = ((status, 167),)
    else:
        # Wait for the actual opaque card, not an intermediate animation.
        target = 0 if screen == "black" else 255
        for x in (52, 78, 402, 428):
            for y in (444, 485):
                pos = 3 * (y * 480 + x)
                if any(abs(c - target) > 3 for c in frame[pos:pos + 3]):
                    return None
        rows = ((status, 445), ("size", 489), ("day", 543), ("night", 605))
    found = {}
    for label, y in rows:
        value = trace.glyphs(frame, y)
        if value is None:
            return None
        width, mask = value
        low, high = WIDTHS[label]
        if not low <= width <= high:
            return None
        if label in previous and len(mask ^ previous[label]) > len(previous[label]) // 4:
            return None
        found[label] = mask
    if screen != "frame" and found["day"] == found["night"]:
        return None
    return found


def record(day):
    package = b"dev.orbita.shade"
    return (b"ORBPREF\x01" + bytes([len(package)]) + package + bytes.fromhex(DIGESTS["shade"])
            + b"\x01\x0aappearance\x03day\x01" + bytes([day]))


def snapshot(app, read, stage):
    path = f"/home/user/Android/.storage/dev.orbita.{app}.prs"
    if app == "frame" or stage in ("review", "installed", "opened"):
        trace.require(read(path) is None, f"unexpected preference write at {stage}")
        return None
    expected = record({"save-day": True, "reopened": True, "save-night": False,
                       "restored": False}[stage])
    previous = {"save-day": None, "save-night": record(True)}.get(stage, expected)
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        data = read(path)
        if data == expected:
            return {"sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data)}
        trace.require(data == previous, f"unexpected private record at {stage}")
        time.sleep(0.3)
    raise TimeoutError(f"preference write at {stage}")


def exercise(phone, read, wait, expected, *, app, arm, source, saved):
    trace.exercise(phone, read, wait, expected, arm=arm, source=source, saved=saved,
                   digest=DIGESTS[app], steps=STEPS[app], visible=visible,
                   snapshot=partial(snapshot, app, read), marker=app.upper() + "_WINDOW_CHECK")


def inputs(app):
    if app not in DIGESTS:
        raise ValueError("unknown window sample")
    apk = ROOT / f"crates/orbita-apk/tests/{app}/{app.capitalize()}.apk"
    return apk, f"/home/user/Загрузки/{apk.name}", f"/home/user/Android/dev.orbita.{app}.apk"


def main():
    parser = trace.release["phone_arguments"](__doc__)
    parser.add_argument("--app", choices=tuple(DIGESTS), required=True)
    args = trace.release["parse"](parser)
    app = args.app
    apk, source, saved = inputs(app)
    runner = partial(exercise, app=app, arm=args.arm, source=source, saved=saved)
    with tempfile.TemporaryDirectory(prefix=f"orbita-{app}-") as temp:
        trace.release["check"](args, Path(temp).resolve(), apk, name="android_" + app,
                               seed="seed-android-" + app, runner=runner, source=source, saved=saved)


if __name__ == "__main__":
    main()
