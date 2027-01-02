#!/usr/bin/env python3
"""LightMeter 1.0 on an offline Orbita handset with a synthetic ambient sensor.

Supply the upstream release and apksig JAR locally, or opt in to download
the pinned artifacts before booting. Never installs an app on the host.
"""
from functools import partial
import hashlib
import json
from pathlib import Path
import runpy
import subprocess
from tempfile import TemporaryDirectory

import apk_phone_trace as trace
import gui_fixture

HERE = Path(__file__).resolve().parent
sensors = runpy.run_path(str(HERE / "qemu-apk-sensors.py"))
share = runpy.run_path(str(HERE / "qemu-apk-share.py"))
release, require, tap = trace.release, trace.require, trace.tap

APK = ("https://github.com/KrisHHFI/One_Prompt_Light_Meter_App/releases/download/"
       "build-1/LightMeter.apk", 12_433,
       "e3702ab5024b71df6df279dfae99c2ac174a6b771f35684c6f1c215ed5f05861")
SOURCE = "/home/user/Загрузки/LightMeter.apk"
SAVED = "/home/user/Android/app.lightmeter.apk"
# Pairs are protected service returns and total DEX instructions. In the
# allowed route there is one Resume callback, then one callback per change.
ALLOWED = ((6, 10), (51, 64), (6, 8), (84, 134))
NO_SENSOR = ((6, 10), (57, 71), (3, 4))
DARK, HOLD, PEAK = (89, 142), (7, 10), (49, 68)
RESUME, LIGHT, RESET, NEW = (7, 9), (101, 154), (6, 8), (91, 147)
PAUSE = (5, 6)


def verified(folder, args):
    apk, jar = folder / "LightMeter.apk", folder / "apksig.jar"
    release["materialize"](APK, apk, args.apk, args.download)
    release["materialize"](release["APKSIG"], jar, args.apksig, args.download)
    subprocess.run(["java", "-Xmx96m", "-cp", jar, HERE / "fixtures/VerifyStoreApk.java",
                    "lightmeter", apk], cwd=folder, check=True, timeout=180)
    return apk


def controls(frame):
    """Pick out the two long tinted keys from the light Activity surface."""
    if len(frame) != 480 * 1040 * 3:
        return ()
    spans = []
    for y in range(460, 980):
        full = True
        for x in (102, 374):
            i = 3 * (480 * y + x)
            r, g, b = frame[i:i + 3]
            if not (r > 135 and b > r + 14 and b > g + 9):
                full = False
                break
        if full:
            if not spans or spans[-1][1] != y:
                spans.append([y, y])
            spans[-1][1] = y + 1
    return tuple((a + b) // 2 for a, b in spans if 33 <= b - a <= 85)


# Ranges are inside the 480 × 1040 guest display, excluding the status bar,
# clocks, antialiased panel edges and transient system overlays. Widths come
# from the reviewed ARM64 frames in docs/media. Also check the amount of
# glyph ink, so an empty card or a rectangle the right width cannot pass.
# (outer span in pixels, number of foreground pixels), in reading order.
OFF = ((50, 400), (293, 1504), (0, 0), (0, 0), (0, 0), (0, 0))
HOLD_KEY, RESUME_KEY = (106, 484), (65, 291)
LOW = ((127, 3176), (236, 1252), (171, 935), (119, 386))
HIGH = ((173, 3981), (246, 1339), (266, 1458), (120, 376))
EXPECTED = {
    "bright": ((131, 3238), (236, 1252), (182, 996), (117, 378), (171, 474), HOLD_KEY),
    "dark": (*LOW, (165, 442), HOLD_KEY),
    "held": (*LOW, (165, 442), RESUME_KEY),
    "peak": (*LOW, (190, 534), RESUME_KEY),
    "resume": (*LOW, (190, 534), HOLD_KEY),
    "daylight": (*HIGH, (190, 534), HOLD_KEY),
    "cleared": (*HIGH, (0, 0), HOLD_KEY),
    "new": ((195, 4842), (246, 1339), (256, 1403), (121, 377), (165, 452), HOLD_KEY),
    "unavailable": OFF,
    "still-unavailable": OFF,
}
AREAS = ((52, 202, 428, 340, True), (55, 414, 425, 472, False),
         (45, 486, 435, 506, True), (55, 523, 425, 566, False),
         (55, 570, 425, 626, False), (90, 709, 390, 750, True))


def ink(frame, area):
    x0, y0, x1, y1, blue = area
    left, right, count = x1, x0, 0
    for y in range(y0, y1):
        for x in range(x0, x1):
            i = 3 * (480 * y + x)
            r, g, b = frame[i:i + 3]
            foreground = r < 87 and g < 143 and b > 154 if blue else max(r, g, b) < 155
            if foreground:
                left, right = min(x, left), max(x, right)
                count += 1
    return (right - left + 1, count) if count else (0, 0)


def visible(frame, name):
    if len(controls(frame)) != 2:
        return False
    for area, (width, count) in zip(AREAS, EXPECTED[name], strict=True):
        w, n = ink(frame, area)
        if abs(w - width) > 2 or abs(count - n) > count * 0.022:
            return False
    return True


def exercise(phone, read, wait, expected, *, arm, case, hub):
    history = ()
    frames = {}

    def serial():
        return phone.log.read_text(errors="replace")

    def unchanged():
        require(read(SAVED) == read(SOURCE) == expected, "package changed")
        return trace.audit(serial(), arm, history)

    require(hashlib.sha256(expected).hexdigest() == APK[2], "input mismatch")
    require(read(SOURCE) == expected and read(SAVED) is None, "expected a clean volume")
    before = trace.android["review"](phone, False)
    trace.audit(serial(), arm, ())
    tap(phone, 340, 944, 2)
    wait()
    installed = phone.frame("installed", lambda f: trace.fraction(f, before, trace.SHEET, 35) > 0.022)
    unchanged()
    tap(phone, 340, 944, 2)
    if case != "absent":
        phone.frame("permission", lambda f: trace.fraction(f, installed, trace.SHEET) > 0.07
                    and sensors["visible"](f, "permission", "Read sensors", {}) is not None)
        unchanged()
        tap(phone, 348 if case == "allow" else 126, 940, 2)

    def capture(name, group):
        nonlocal history
        history += group
        frame = phone.frame(name, lambda f: len(trace.events(serial(), arm)) >= len(history)
                            and visible(f, name), timeout=45)
        print("LIGHTMETER_KEYS", name, controls(frame), flush=True)
        unchanged()
        frames[name] = [ink(frame, area) for area in AREAS]
        return frame

    def lux(value, name, event):
        require(hub.update(f"light {value}"), "sensor update refused")
        return capture(name, (event,))

    def click(index, name, event):
        x = 374
        y = controls(first)[index]
        tap(phone, x, y, 2)
        # The x86 virtual tablet holds the hover tint after button-up.
        # Compare the same unhovered state as on a touchscreen.
        if not arm:
            phone.move(15, 490)
            phone.settle(2)
        return capture(name, (event,))

    first = capture("bright" if case == "allow" else "unavailable",
                    ALLOWED if case == "allow" else NO_SENSOR)
    if case == "allow":
        lux(3, "dark", DARK)
        click(0, "held", HOLD)
        lux(33000, "peak", PEAK)
        click(0, "resume", RESUME)
        lux(400, "daylight", LIGHT)
        click(1, "cleared", RESET)
        lux(100, "new", NEW)
    else:
        if hub:
            require(hub.update("light 3"), "failed to send denied sample")
        for y in controls(first):
            tap(phone, 374, y, 2)
        capture("still-unavailable", ())
    if hub:
        require(hub.count > 0, "no hardware queries")
    home = gui_fixture.gui["read_ppm"](phone.out / "home.ppm")[2]
    phone.swipe(236, 1035, 237, 650)
    share["wait_home"](phone, "returned", home)
    history += (PAUSE,)
    records = unchanged()
    if hub:
        before = hub.count
        require(hub.update("light 17000"), "failed to send background sample")
        phone.settle(3)
        phone.frame("background", lambda f: hub.count > before and share["home_visible"](f, home))
        unchanged()
    report = {"target": "arm64" if arm else "x86_64", "case": case,
              "apk_sha256": APK[2], "code_bytes": records[0][0],
              "events": history, "frames": list(frames), "ink": frames}
    (phone.out / "result.json").write_text(json.dumps(report, indent=2) + "\n")
    print("LIGHTMETER_PASS", {k: v for k, v in report.items() if k != "ink"}, flush=True)


def main():
    parser = release["arguments"](__doc__)
    parser.add_argument("--case", choices=("allow", "deny", "absent"), default="allow")
    parser.add_argument("--apk", type=Path)
    parser.add_argument("--apksig", type=Path)
    args = release["parse"](parser)
    with TemporaryDirectory(prefix="orbita-light-meter-") as directory:
        folder = Path(directory).resolve()
        apk = verified(folder, args)
        if args.verify_only:
            return
        hub = None if args.case == "absent" else sensors["Probe"]()
        driver = partial(exercise, arm=args.arm, case=args.case, hub=hub)
        release["check"](args, folder, apk, name="android_lightmeter_" + args.case,
                         seed="seed-lightmeter-apk=" + str(apk),
                         runner=partial(sensors["measured"], driver, hub),
                         source=SOURCE, saved=SAVED, channel=hub)


if __name__ == "__main__":
    main()
