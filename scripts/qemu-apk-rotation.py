#!/usr/bin/env python3
"""Test real phone orientation changes, saved-state restoration and touch coordinates."""
from functools import partial
import json
from pathlib import Path
import runpy
from tempfile import TemporaryDirectory

import apk_phone_tilt as tilt
import apk_phone_trace as trace

sensors = runpy.run_path(str(trace.HERE / "qemu-apk-sensors.py"))
APK = trace.HERE.parent / "crates/orbita-apk/tests/rotation/Rotation.apk"
DIGEST = "1ed272c8fb3d58393b80725ce13677d7ad28382b6d6f8bd2bfcbc9e4d1f8a50d"
SOURCE = "/home/user/Загрузки/Rotation.apk"
SAVED = "/home/user/Android/dev.orbita.rotation.apk"

# (protected service returns, executed DEX steps), independently counted
# from the generated tables on each architecture in native/tests.rs.
OPEN = ((2, 2), (7, 10), (3, 4), (24, 27))
RECREATE = ((3, 4), (4, 7), (11, 15),
            (2, 2), (18, 23), (3, 4), (13, 22), (23, 25))
ADD = ((23, 24),)
RESET = ((22, 23),)
STEPS = (
    ("opened", 0, "open", OPEN),
    ("added", 0, "add", ADD),
    ("right", 90, "pose", RECREATE),
    ("second", 90, "add", ADD),
    ("back", 0, "pose", RECREATE),
    ("reset", 0, "reset", RESET),
)


VALUES = {
    "opened": (0, 0), "added": (1, 0), "right": (1, 1),
    "second": (2, 1), "back": (2, 2), "reset": (0, 2),
}


def numbers(mask):
    """Read the two one-digit fields from the stock phone label."""
    xs = sorted({x for x, _ in mask})
    gaps = [(a, b) for a, b in zip(xs, xs[1:]) if b - a >= 4]
    if len(gaps) != 3 or gaps[1][1] - gaps[1][0] < 12:
        return None

    def digit(start, end):
        width = end - start + 1
        ink = sum(start <= x <= end for x, _ in mask)
        # In the shipped font 1 has a thin stem, 2 is an open curve
        # and 0 is a wider oval. Reject an empty, clipped or merged label.
        if 3 <= width <= 5 and 16 <= ink <= 28:
            return 1
        if width == 8 and 33 <= ink <= 41:
            return 2
        if 9 <= width <= 10 and 44 <= ink <= 53:
            return 0
        return None

    return digit(gaps[0][1], gaps[1][0]), digit(gaps[2][1], xs[-1])


def readout(image):
    # The phone centres the Activity controls on both surfaces. Observe
    # glyphs relative to this centre without resampling a single pixel.
    x, y = image.width // 2, image.height // 2
    stripe = image.crop((x - 240, y - 180, x + 240, y + 180)).tobytes()
    label, add, reset = (trace.glyphs(stripe, row) for row in (119, 173, 235))
    if label and add and reset and 141 <= label[0] <= 161:
        if 51 <= add[0] <= 87 and 34 <= reset[0] <= 62:
            return y - 61, (label[1], add[1], reset[1])
    return None


def exercise(phone, read, wait, expected, *, arm, hub):
    def log():
        return phone.log.read_text(errors="replace")

    trace.install(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                  digest=DIGEST)
    history = []
    prefix = ()
    buttons = None
    baseline = None
    for name, angle, button, events in STEPS:
        prefix += events

        def ready(image):
            if len(trace.events(log(), arm)) < len(prefix):
                return False
            observed = readout(image)
            return observed is not None and numbers(observed[1][0]) == VALUES[name]

        if button == "pose":
            image = tilt.turn(phone, hub, name, angle, ready)
        else:
            if button == "open":
                point = (340, 944)
            else:
                point = tilt.physical(angle, image.width // 2,
                                      baseline + (54 if button == "add" else 116))
            trace.tap(phone, *point, 2)
            raw = phone.frame(name, lambda f: ready(tilt.logical(f, angle)), timeout=65)
            image = tilt.logical(raw, angle)
            if angle:
                image.save(phone.out / (name + "-logical.ppm"))
        baseline, masks = readout(image)
        records = trace.audit(log(), arm, prefix)
        trace.require(read(SAVED) == expected == read(SOURCE), "installed copy changed")
        report = {"frame": name, "rotation": angle, "y": baseline,
                  "events": records[-len(events):], "values": numbers(masks[0])}
        print("ROTATION_STEP", report, flush=True)
        history.append(report)
        if buttons is None:
            buttons = masks[1:]
        trace.require(all(len(a ^ b) <= len(a) // 10 for a, b in zip(buttons, masks[1:])),
                      "button label changed after rotation")
    result = {"target": "arm64" if arm else "x86_64", "apk_sha256": DIGEST,
              "steps": history}
    (phone.out / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print("ROTATION_RESTORE_PASS", len(prefix), "events", flush=True)


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    hub = sensors["Probe"]()
    run = partial(exercise, arm=args.arm, hub=hub)
    with TemporaryDirectory(prefix="orbita-rotation-") as folder:
        trace.release["check"](args, Path(folder).resolve(), APK, name="android_rotation",
                               seed="seed-android-rotation",
                               runner=partial(sensors["measured"], run, hub),
                               source=SOURCE, saved=SAVED, channel=hub)


if __name__ == "__main__":
    main()
