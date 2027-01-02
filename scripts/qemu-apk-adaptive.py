#!/usr/bin/env python3
"""Exercise Activity orientation requests and compiled AAPT2 layout alternatives."""
from functools import partial
import json
from pathlib import Path
from tempfile import TemporaryDirectory

import apk_phone_tilt as tilt
import apk_phone_trace as trace

APK = trace.HERE.parent / "crates/orbita-apk/tests/adaptive/Adaptive.apk"
DIGEST = "3b85ce1ddea6ec679470319ed690feb8b4d866949aa1fecf2b241990a3bd4a06"
SOURCE = "/home/user/Загрузки/Adaptive.apk"
SAVED = "/home/user/Android/dev.orbita.adaptive.apk"


# Generated gate sites and DEX instruction counts are checked independently
# by the signed_adaptive test for each compiler in native/tests.rs.
STEPS = (
    ("opened", (340, 944), 0, (104, 361), ((2, 2), (24, 30))),
    ("right", (240, 538), 90, (144, 498), ((27, 34), (5, 5), (2, 2), (28, 34))),
    ("back", tilt.physical(90, 408, 298), 0, (122, 445),
     ((27, 36), (5, 5), (2, 2), (28, 36))),
    ("auto", (240, 599), 0, (103, 328), ((23, 28),)),
)


def close(mask, shape):
    if not mask:
        return False
    width, area = shape
    return abs(width - mask[0]) <= 2 and abs(area - len(mask[1])) <= area // 25


def layout(image, angle, status):
    """Check both XML labels and the shape and arrangement of the buttons."""
    w, h = image.size
    if (w, h) != tilt.size(angle):
        return False
    x, y = w // 2, h // 2
    stripe = image.crop((x - 240, y - 180, x + 240, y + 180)).tobytes()
    if not angle:
        rows = ((99, (53, 236)), (143, status), (196, (55, 316)), (258, (86, 446)))
        return all(close(trace.glyphs(stripe, row), shape) for row, shape in rows)
    title, line, pair = (trace.glyphs(stripe, row) for row in (131, 174, 227))
    if not close(title, (80, 351)) or not close(line, status) or not pair:
        return False
    left = {(x, y) for x, y in pair[1] if x < 220}
    right = {(x, y) for x, y in pair[1] if x > 260}
    return (len(left) + len(right) == len(pair[1])
            and 290 <= len(left) <= 331 and 423 <= len(right) <= 474)


def exercise(phone, read, wait, expected, *, arm):
    def log():
        return phone.log.read_text(errors="replace")

    trace.install(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                  digest=DIGEST)
    prefix = ()
    history = []
    previous = 0
    for name, point, angle, status, events in STEPS:
        offset = phone.log.stat().st_size
        prefix += events
        trace.tap(phone, *point, 2)

        def ready(frame):
            serial = log()
            if len(trace.events(serial, arm)) < len(prefix):
                return False
            if previous != angle:
                with phone.log.open("rb") as stream:
                    stream.seek(offset)
                    if not tilt.presented(stream.read().decode(errors="replace"), angle):
                        return False
            return layout(tilt.logical(frame, angle), angle, status)

        raw = phone.frame(name, ready, timeout=65)
        if angle:
            tilt.logical(raw, angle).save(phone.out / (name + "-logical.ppm"))
        records = trace.audit(log(), arm, prefix)
        trace.require(read(SAVED) == expected == read(SOURCE), "installed copy changed")
        report = {"frame": name, "rotation": angle,
                  "events": records[-len(events):], "tap": point}
        print("ADAPTIVE_STEP", report, flush=True)
        history.append(report)
        previous = angle
    result = {"target": "arm64" if arm else "x86_64", "apk_sha256": DIGEST,
              "steps": history}
    (phone.out / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print("ADAPTIVE_LAYOUT_PASS", len(prefix), "events", flush=True)


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with TemporaryDirectory(prefix="orbita-adaptive-") as folder:
        trace.release["check"](args, Path(folder).resolve(), APK, name="android_adaptive",
                               seed="seed-android-adaptive",
                               runner=partial(exercise, arm=args.arm),
                               source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
