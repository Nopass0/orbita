#!/usr/bin/env python3
"""Install the signed Orbit Counter 1.0.1 in an offline Orbita phone guest.

Provide both local inputs or request --download explicitly. The public APK
is parsed on the host only for pinned signature verification. Android code
runs exclusively on the disposable guest.
"""
from functools import partial
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

import apk_phone_trace as trace
from orbita_sensors import Sensors

HERE = Path(__file__).resolve().parent
release, require, tap = trace.release, trace.require, trace.tap
APK = ("https://github.com/changwenting-web/orbit-counter-android-public/releases/"
       "download/1.0.1/orbit-counter-1.0.1.apk", 11_216,
       "a9388c0827499efd99172efea9e12c2556885f02646001890010f01d70bb5d1a")
SOURCE = "/home/user/Загрузки/OrbitCounter.apk"
SAVED = "/home/user/Android/com.changwenting.orbitcounter.apk"
# Protected service returns and instructions, cross-checked by the native
# tables test original_orbit_counter_signed_imports_and_admission_without_launch.
OPEN = ((2, 2), (158, 212))
RECREATE = ((9, 9), (2, 2), (157, 210))
INCREMENT, DECREMENT, FLOOR, RESET = (33, 37), (33, 36), (32, 34), (32, 34)


def verify(folder, args):
    apk, jar = folder / "OrbitCounter.apk", folder / "apksig.jar"
    release["materialize"](APK, apk, args.apk, args.download)
    release["materialize"](release["APKSIG"], jar, args.apksig, args.download)
    subprocess.run(["java", "-Xmx96m", "-cp", jar, HERE / "fixtures/VerifyStoreApk.java",
                    "orbitcounter", apk], cwd=folder, check=True, timeout=180)
    return apk


def runs(rows):
    spans = []
    for y in rows:
        if not spans or y - spans[-1][1] > 3:
            spans.append([y, y])
        spans[-1][1] = y
    return tuple((start, end + 1) for start, end in spans)


def screen(frame):
    """Locate the root fill, three keycaps and the centred value above them."""
    if len(frame) != 480 * 1040 * 3:
        return None

    def pixel(x, y):
        i = 3 * (480 * y + x)
        return frame[i:i+3]

    # DEX invoke-static reads v2, v0, v1 for Color.rgb(22, 36, 61).
    def navy(rgb):
        r, g, b = rgb
        return abs(r - 22) + abs(g - 36) + abs(b - 61) < 16

    # Keep the full-width host chrome and review controls out of this test.
    paper = [y for y in range(163, 939) if navy(pixel(46, y)) and navy(pixel(434, y))]
    if len(paper) < 360:
        return None
    bars = runs(y for y in paper if all(not navy(pixel(x, y)) for x in (105, 375)))
    keys = [(a, b) for a, b in bars if 35 <= b - a <= 90]
    if len(keys) != 3:
        return None

    def bright(y):
        start = 3 * (480 * y + 110) + 1
        return sum(g > 167 for g in frame[start:start+780:3]) >= 5

    headings = runs(y for y in paper if y < keys[0][0] and bright(y))
    if len(headings) < 4:
        return None
    title = trace.glyphs(frame, sum(headings[0]) // 2)
    counter = trace.glyphs(frame, sum(headings[-1]) // 2)
    centers = tuple((a + b) // 2 for a, b in keys)
    captions = [trace.glyphs(frame, y) for y in centers]
    if not title or not counter or not all(captions):
        return None
    if not 100 <= title[0] <= 199 or not 108 <= counter[0] <= 200:
        return None
    if any(not 48 <= width <= 99 for width, _ in captions):
        return None
    return centers, counter[1], tuple(data[1] for data in captions)


def caption_contrast(frame, y):
    """Measure ink against the actual key tint, excluding antialiased edges."""
    def luminance(x, row):
        i = 3 * (row * 480 + x)
        srgb = [byte / 255 for byte in frame[i:i+3]]
        rgb = [v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4 for v in srgb]
        return 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]

    paper = luminance(120, y)
    samples = [luminance(x, row) for row in range(y - 13, y + 14) for x in range(194, 286)]
    # Eight fully inked points prevent a single bright pixel from passing.
    return (sorted(samples)[-8] + 0.05) / (paper + 0.05)


def exercise(phone, read, wait, expected, *, arm, hub):
    def serial():
        return phone.log.read_text(errors="replace")

    trace.install(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                  digest=APK[2])
    tap(phone, 340, 944, 2)
    history = OPEN
    by_number, inspected = {}, []

    def capture(name, value):
        frame = phone.frame(name, lambda f: len(trace.events(serial(), arm)) >= len(history)
                            and screen(f) is not None, timeout=45)
        records = trace.audit(serial(), arm, history)
        require(read(SAVED) == expected == read(SOURCE), "APK changed during the test")
        keys, number, labels = screen(frame)
        require(by_number.setdefault(value, number) == number, f"value {value} was not restored")
        require(all(k == value or glyph != number for k, glyph in by_number.items()),
                "different values have identical pixels")
        contrast = tuple(round(caption_contrast(frame, y), 3) for y in keys)
        require(min(contrast) >= 6.0, f"low key contrast in {name}: {contrast}")
        inspected.append({"frame": name, "value": value, "events": len(records),
                          "label_contrast": contrast,
                          "counter_pixels": len(number), "keys": keys})
        return keys, labels

    keys, labels = capture("zero", 0)
    for key, name, value, event in [
        (1, "floor", 0, FLOOR),
        (0, "one", 1, INCREMENT),
        (0, "two", 2, INCREMENT),
        (1, "decrease", 1, DECREMENT),
        (2, "reset", 0, RESET),
    ]:
        tap(phone, 358, keys[key], 2)
        if not arm:
            phone.move(15, 490)
            phone.settle(2)
        history += (event,)
        require(capture(name, value) == (keys, labels), "button label or position changed")
        if name == "two" and hub is not None:
            import apk_phone_tilt as tilt

            def rotated(image):
                if len(trace.events(serial(), arm)) < len(history):
                    return False
                # A navy cell inside the clipped card marks the new
                # guest surface. The following portrait check compares
                # the actual counter text before and after both turns.
                return any(image.getpixel((520, y)) == (22, 36, 61) for y in range(165, 335))

            history += RECREATE
            tilt.turn(phone, hub, "right", 90, ready=rotated)
            trace.audit(serial(), arm, history)
            history += RECREATE
            tilt.turn(phone, hub, "back", 0,
                      ready=lambda im: len(trace.events(serial(), arm)) >= len(history)
                      and screen(im.tobytes()) is not None)
            require(capture("restored", value) == (keys, labels), "controls changed on restore")
    report = {"target": "arm64" if arm else "x86_64", "apk_sha256": APK[2],
              "events": history, "measurements": inspected}
    (phone.out / "result.json").write_text(json.dumps(report, indent=2) + "\n")
    print("ORBITCOUNTER_PASS", report, flush=True)


def main():
    parser = release["arguments"](__doc__)
    parser.add_argument("--rotate", action="store_true",
                        help="also save, recreate and restore both ways via the accelerometer")
    parser.add_argument("--apk", type=Path)
    parser.add_argument("--apksig", type=Path)
    args = release["parse"](parser)
    with TemporaryDirectory(prefix="orbita-orbit-counter-") as directory:
        folder = Path(directory).resolve()
        apk = verify(folder, args)
        if not args.verify_only:
            hub = Sensors() if args.rotate else None
            release["check"](args, folder, apk, name="android_orbit_counter",
                             seed="seed-orbitcounter-apk=" + str(apk),
                             runner=partial(exercise, arm=args.arm, hub=hub), channel=hub,
                             source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
