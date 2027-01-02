#!/usr/bin/env python3
"""Open an unchanged, signed Plant Light release in a disposable Orbita Phone.

The "latest" tag can move. A different APK, key or apksig JAR is rejected
before the VM starts. Use --download explicitly, or supply both files.
"""
from collections import Counter
from functools import partial
import json
from pathlib import Path
import runpy
import subprocess
from tempfile import TemporaryDirectory
from time import monotonic, sleep

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
sensors = runpy.run_path(str(HERE / "qemu-apk-sensors.py"))
release, require, tap = trace.release, trace.require, trace.tap
APK = ("https://github.com/axel3762/plantlightapp/releases/download/latest/PlantLight.apk",
       18_618, "ab56a4e686e68fea059515fd817a99ab44dc936f74a3b27020df9da3f8eba1e0")
SOURCE = "/home/user/Загрузки/PlantLight.apk"
PACKAGE = "com.a33.plantlight"
SAVED = f"/home/user/Android/{PACKAGE}.apk"
STATE = f"/home/user/Android/.storage/{PACKAGE}.prs"


# The D8 control flow and gate counts are checked independently by
# original_plant_light_multidex_imports_and_sensor_routes_without_launch.
# Both selections share a single native event on first layout.
SELECT_INITIAL = (2 * 37, 2 * 44)
START = ((15, 17), (494, 679), SELECT_INITIAL, (6, 8))
BLOCKED = ((15, 17), (482, 668), SELECT_INITIAL, (3, 4))
NO_DATA = (61, 71)
SENSOR = (10, 15)


def graph_cost(samples):
    """The original view paints a grid before the time series."""
    if not 1 <= samples <= 120:
        raise ValueError("invalid number of readings")
    if samples == 1:
        return 52, 128
    return 61 + 10 * samples, 149 + 27 * samples


def check_stream(events, enabled):
    """Verify every native entry, including the periodic Handler callback."""
    actual = tuple(row[1:] for row in events)
    prefix = START if enabled else BLOCKED
    require(actual[:len(prefix)] == prefix, f"unexpected Plant Light startup {actual}")
    readings = ticks = refreshed = plotted = 0
    for event in actual[len(prefix):]:
        if enabled and event == SENSOR:
            readings += 1
            continue
        if not readings:
            require(event == NO_DATA, f"unexpected callback without a reading: {event}")
            continue
        ticks += 1
        refreshed = readings
        # 430 * 0.0185 < 10, 8,500 * 0.0185 > 150. The latter
        # traverses three more comparisons in MainActivity.level.
        extra = 3 if readings == 2 else 0
        # The release uses the pre-increment value in tickCount++ % 5.
        if (ticks - 1) % 5:
            wanted = (97 + extra, 112 + 3 * extra)
        else:
            calls, steps = graph_cost(min(1 + ticks // 5, 120))
            rollover = ticks > 600
            plotted += 1
            wanted = (114 + calls + extra - 2 * rollover, 134 + steps + 3 * extra - 3 * rollover)
        require(event == wanted, f"unexpected tick {ticks} at reading {readings}: {event}, expected {wanted}")
    return readings, ticks, refreshed, plotted


def selection(source, plant):
    """The app writes two integer indices. Both are bound to this signed APK."""
    def field(name):
        return bytes([len(name)]) + name

    values = [(b"plant", plant), (b"source", source)]
    return (b"ORBPREF\x01" + field(PACKAGE.encode("ascii")) + bytes.fromhex(APK[2]) + b"\x02"
            + b"".join(field(b"plantlight") + field(key) + b"\x00" + n.to_bytes(4, "little")
                       for key, n in values))


def verify_selection(read, wanted, previous=None):
    deadline = monotonic() + 45
    while monotonic() < deadline:
        current = read(STATE)
        if current == wanted:
            return
        require(current == previous, "inconsistent or partially saved Plant Light preferences")
        sleep(0.25)
    raise TimeoutError("missing private Plant Light settings")


def verify(folder, args):
    apk, jar = folder / "PlantLight.apk", folder / "apksig.jar"
    release["materialize"](APK, apk, args.apk, args.download)
    release["materialize"](release["APKSIG"], jar, args.apksig, args.download)
    subprocess.run(["java", "-Xmx96m", "-cp", jar, HERE / "fixtures/VerifyStoreApk.java",
                    "plantlight", apk], cwd=folder, check=True, timeout=180)
    return apk


def screen(frame):
    """Locate the APK paper, white lux label, amber PPFD line and custom View."""
    if len(frame) != 480 * 1040 * 3:
        return None

    def row(y):
        return frame[(480 * y + 44) * 3:(480 * y + 436) * 3]

    # The DEX sets #101814 on both nested layouts and #18241e on GraphView.
    # Ignore grid, caption and line pixels when measuring the chart bounds.
    rows = range(163, 934)
    if sum(row(y).count(b"\x10\x18\x14") > 128 for y in rows) < 140:
        return None
    graph = [y for y in rows if row(y).count(b"\x18\x24\x1e") > 110]
    if len(graph) < 70 or graph[-1] - graph[0] > 340:
        return None
    chart = (graph[0], graph[-1] + 1)

    def ink(data, color):
        if color == "lux":
            return [x for x, g in enumerate(data[1::3])
                    if g > 219 and data[3*x] > 219 and data[3*x+2] > 219]
        return [x for x, g in enumerate(data[1::3])
                if g > 135 and data[3*x] > g and data[3*x+2] < g - 70]

    def mask(color):
        points = {(x, y) for y in range(163, chart[0]) for x in ink(row(y), color)}
        if len(points) < 100:
            return None
        top = min(y for _, y in points)
        return frozenset((x, y - top) for x, y in points)

    lux, ppfd = mask("lux"), mask("ppfd")
    if lux is None or ppfd is None:
        return None
    plotted = sum(len(ink(row(y), "graph")) for y in range(*chart))
    return lux, ppfd, chart, plotted


def span(mask):
    return max(x for x, _ in mask) - min(x for x, _ in mask) + 1


# Start and stop logging, then select LED grow light and Fern / low-light.
# Both selections write the chosen index to the application's private settings.
ACTIONS = ((100, 123), (99, 122), (96, 114), (163, 191))
TIMER = ((97, 112), (181, 211), (128, 152), (128, 152), (195, 229))


def check_controls(events, ticks):
    stage = turns = 0
    for _, calls, steps in events:
        if stage < len(ACTIONS) and (calls, steps) == ACTIONS[stage]:
            require(stage != 1 or turns > 0, "stopped before logging a sample")
            stage += 1
            turns = 0
            continue
        ticks += 1
        turns += 1
        expected, cost = TIMER[stage]
        if (ticks - 1) % 5 == 0:
            draw, paint = graph_cost(min(1 + ticks // 5, 120))
            expected += 17 + draw - 2 * (ticks > 600)
            cost += 22 + paint - 3 * (ticks > 600)
        require((calls, steps) == (expected, cost),
                f"wrong control path {stage}, tick {ticks}: {(calls, steps)}")
    return stage, turns


# The checked Activity overrides onPause and onDestroy. There is no guest
# onStop body. Final Pause unregisters the listener and Destroy also removes
# the Handler callback, even though this sensor grant is already being revoked.
CLOSE = ((6, 8), (8, 9))


def check_closed(events, ticks):
    require(tuple(row[1:] for row in events[-2:]) == CLOSE,
            "missing or out-of-order onPause/onDestroy on root Back")
    stage, turns = check_controls(events[:-2], ticks)
    require(stage == 4 and turns > 0, "closed before the final Plant Light update")


def choices(frame):
    """Compare only caption ink. The previous day-log summary may change the paper origin."""
    view = screen(frame)
    if view is None:
        return None
    bounds = view[2][1]
    captions = []
    for dy in (89, 179):
        center = bounds + dy
        points = {(x, y) for y in range(center - 19, center + 19) for x in range(50, 371)
                  if min(frame[3*(480*y + x):3*(480*y + x) + 3]) > 168}
        if len(points) < 100:
            return None
        top = min(y for _, y in points)
        captions.append(frozenset((x, y - top) for x, y in points))
    return tuple(captions)


def check_renewed(events, previous):
    """A second grant starts a separate Activity. A continuation of the old timer cannot pass."""
    require(tuple(e[1:] for e in events[:len(previous)]) == previous,
            "native history changed on relaunch")
    readings, ticks, refreshed, plotted = check_stream(events[len(previous):], True)
    require(readings == refreshed == 1 and plotted and ticks, "no fresh reading on relaunch")
    return ticks, plotted


def close_root(phone, read, expected, arm, hub, installed, inspected, chosen):
    boundary = next(m for m in inspected if m["frame"] == "graph")
    start, ticks = boundary["events"], boundary["ticks"]
    minimum = inspected[-1]["events"] + len(CLOSE)

    def serial():
        return phone.log.read_text(errors="replace")

    tap(phone, 36, 90, 2)
    closed = phone.frame("closed", lambda frame:
                         len(trace.events(serial(), arm)) >= minimum and screen(frame) is None)
    text = serial()
    events = trace.events(text, arm)
    check_closed(events[start:], ticks)
    sequence = tuple(event[1:] for event in events)
    trace.audit(text, arm, sequence)
    require(hub.update("light 8500"), "post-close lux change rejected")
    # Observe a live device and a full one-second Handler interval while
    # the user remains in the catalog. No DEX may re-enter the closed APK.
    due, baseline = monotonic() + 1.5, hub.count
    phone.frame("idle", lambda f: monotonic() >= due and hub.count > baseline
                and trace.fraction(f, closed, trace.SHEET, 35) < 0.015)
    trace.audit(serial(), arm, sequence)
    before = hub.count
    require(hub.update("light 430"), "restoring the original illuminance was rejected")
    tap(phone, 155, 194, 2)
    phone.frame("reopen", lambda f: trace.same_review(f, installed))
    tap(phone, 340, 944, 2)
    phone.frame("renew", lambda f: hub.count > before + 1 and trace.fraction(f, installed, trace.SHEET) > 0.07
                and sensors["visible"](f, "permission", "Read sensors", {}) is not None)
    trace.audit(serial(), arm, sequence)
    require(read(SAVED) == expected == read(SOURCE), "changed APK after Back")
    require(read(STATE) == selection(1, 1), "lost or changed selections after Back")
    inspected.append({"frame": "renew", "events": len(sequence),
                      "lifecycle": ["onPause", "onDestroy"], "sensor_reapproval": True})
    print("PLANTLIGHT_CLOSED", inspected[-1], flush=True)
    tap(phone, 348, 940, 2)
    captions, labels = chosen
    restored = phone.frame("renewed-choices",
                           lambda f: (view := screen(f)) is not None and view[:2] == labels
                           and choices(f) is not None, timeout=50)
    log = serial()
    current = trace.events(log, arm)
    ticks, plots = check_renewed(current, sequence)
    trace.audit(log, arm, tuple(record[1:] for record in current))
    displayed = choices(restored)
    require(displayed == captions, "renewed Spinner labels did not restore the previous choices")
    require(read(STATE) == selection(1, 1), "relaunch changed LED and Fern in preferences")
    require(read(SAVED) == expected == read(SOURCE), "changed APK on relaunch")
    inspected.append({"frame": "renewed-choices", "events": len(current),
                      "new_events": len(current) - len(sequence), "ticks": ticks, "plots": plots,
                      "led_width": span(displayed[0]), "fern_width": span(displayed[1]),
                      "led_pixels": len(displayed[0]), "fern_pixels": len(displayed[1]),
                      "source_index": 1, "plant_index": 1})
    print("PLANTLIGHT_RENEWED", inspected[-1], flush=True)


def stop_contrast(frame, anchor):
    """Compare full-coverage Stop glyphs to the actual dimmed button face."""
    def luminance(rgb):
        def linear(channel):
            value = channel / 255
            return value / 12.92 if value <= 0.04045 else ((value + 0.055) / 1.055) ** 2.4

        return sum(weight * linear(v) for weight, v in zip((0.2126, 0.7152, 0.0722), rgb))

    samples = Counter(bytes(frame[pos:pos + 3])
                      for y in range(anchor + 223, anchor + 249)
                      for x in range(126, 354)
                      for pos in [3 * (480 * y + x)])
    require(samples and all(len(rgb) == 3 for rgb in samples), "missing Stop button")
    paper = luminance(samples.most_common(1)[0][0])
    ink = max((luminance(rgb) for rgb, count in samples.items() if count >= 10),
              default=paper)
    return (ink + 0.05) / (paper + 0.05)


def controls(phone, read, expected, arm, base, inspected):
    start = inspected[-1]["events"]
    ticks = inspected[-1]["ticks"]
    anchor = base[2][1]
    original = phone.frame("before-log", lambda f: (v := screen(f)) is not None and v[:2] == base[:2])

    def peak(frame):
        # A white 44sp label has many fully inked points. Exclude the
        # shell header, cursor and chart from the brightness measurement.
        return max(
            max(frame[3*(480*y+43)+1:3*(480*y+205):3]) for y in range(172, 239))

    def inspect(name, stage, ready, *, sample=False):
        def audit(full):
            text = phone.log.read_text(errors="replace")
            events = trace.events(text, arm)
            actual, turns = check_controls(events[start:], ticks)
            if full:
                trace.audit(text, arm, tuple(e[1:] for e in events))
                require(read(SAVED) == expected == read(SOURCE), "changed APK at " + name)
                inspected.append({"frame": name, "events": len(events), "actions": actual,
                                  "timer_turns": turns})
                print("PLANTLIGHT_CONTROL", inspected[-1], flush=True)
            return actual == stage and (not sample or turns > 0)

        frame = phone.frame(name, lambda f: audit(False) and ready(f), timeout=55)
        require(audit(True), "unexpected action during " + name)
        return frame

    tap(phone, 345, anchor + 249, 2)
    dim = inspect("logging", 1, lambda f: 20 < peak(f) < peak(original) - 10, sample=True)
    require(trace.fraction(dim, original, (39, 73, 432, 105), 24) < 0.01,
            "Activity brightness leaked outside its window")
    inspected[-1]["peak_before"] = peak(original)
    inspected[-1]["peak_during"] = peak(dim)
    contrast = stop_contrast(dim, anchor)
    require(contrast >= 4.5, "Stop day log has insufficient contrast")
    inspected[-1]["stop_contrast"] = round(contrast, 3)
    tap(phone, 345, anchor + 236, 2)
    stopped = inspect("last-log", 2, lambda f: (v := screen(f)) is not None
                      and v[:2] == base[:2] and peak(f) == peak(original), sample=True)
    tap(phone, 390, anchor + 85, 2)
    options = inspect("sources", 2, lambda f: trace.fraction(
        f, stopped, (49, anchor+98, 430, anchor+304), 35) > 0.045)
    tap(phone, 216, anchor + 180, 2)
    led = inspect("led", 3, lambda f: (v := screen(f)) is not None
                  and v[0] == base[0] and v[1] != base[1]
                  and trace.fraction(f, options, (49, anchor+98, 430, anchor+304), 35) > 0.045)
    verify_selection(read, selection(1, 0), selection(0, 0))
    tap(phone, 370, anchor + 173, 2)
    inspect("plants", 3, lambda f: trace.fraction(
        f, led, (49, anchor+181, 430, anchor+340), 35) > 0.045)
    tap(phone, 214, anchor + 266, 2)

    def verdict(frame):
        visible = screen(frame)
        if visible is None or visible[:2] != screen(led)[:2]:
            return False
        pixels = frame[3*480*(anchor+296):3*480*924]
        red = sum(r > 190 and g < 145 and b < 145
                  for r, g, b in zip(pixels[::3], pixels[1::3], pixels[2::3]))
        return red > 240

    fern = inspect("fern", 4, verdict, sample=True)
    verify_selection(read, selection(1, 1), selection(1, 0))
    chosen = choices(fern)
    previous = choices(original)
    require(previous and chosen and all(a != b for a, b in zip(chosen, previous)),
            "both Spinner labels must differ from the initial values")
    return chosen, screen(fern)[:2]


def exercise(phone, read, wait, expected, *, arm, hub, case, interact, close):
    def serial():
        return phone.log.read_text(errors="replace")

    installed = trace.install(phone, read, wait, expected, arm=arm,
                              source=SOURCE, saved=SAVED, digest=APK[2], reopens=close)
    require(read(STATE) is None, "review wrote preferences before Open")
    tap(phone, 340, 944, 2)
    if hub is not None:
        phone.frame("permission", lambda f: trace.fraction(f, installed, trace.SHEET) > 0.07
                    and sensors["visible"](f, "permission", "Read sensors", {}) is not None)
        trace.audit(serial(), arm, ())
        require(read(STATE) is None, "Activity started before the sensor review")
        tap(phone, 348 if case == "allow" else 126, 940, 2)

    enabled = case == "allow"
    inspected = []

    def capture(name, ready, *, timeout=65):
        def test(frame):
            records = trace.events(serial(), arm)
            return ready(records, frame)

        try:
            frame = phone.frame(name, test, timeout=timeout)
        except TimeoutError:
            print("PLANTLIGHT_LAST_EVENTS", trace.events(serial(), arm)[-20:], flush=True)
            raise
        text = serial()
        events = trace.events(text, arm)
        trace.audit(text, arm, tuple(r[1:] for r in events))
        require(read(SAVED) == expected == read(SOURCE), "signed APK changed during execution")
        seen, ticks, refreshed, plots = check_stream(events, enabled)
        measured = screen(frame)
        require(measured is not None, f"guest labels or custom graph missing on {name}")
        lux, ppfd, chart, ink = measured
        inspected.append({"frame": name, "events": len(events), "readings": seen,
                          "ticks": ticks, "updated": refreshed, "plots": plots,
                          "lux_width": span(lux), "ppfd_width": span(ppfd),
                          "chart_y": chart, "graph_pixels": ink})
        print("PLANTLIGHT_FRAME", inspected[-1], flush=True)
        return measured

    def received(records, reading):
        # The callback only writes fields. Wait for a later Handler
        # invocation to format and publish those values to TextViews.
        return (len(records) > len(START)
                and sum(r[1:] == SENSOR for r in records) >= reading
                and records[-1][1:] != SENSOR)

    def labelled(frame, lux_width, ppfd_width):
        view = screen(frame)
        return (view is not None and abs(span(view[0]) - lux_width) <= 2
                and abs(span(view[1]) - ppfd_width) <= 2)

    widths = (155, 199) if enabled else (111, 205)
    base = capture("opened", lambda events, f: received(events, int(enabled))
                   and trace.fraction(f, installed, trace.SHEET) > 0.07 and labelled(f, *widths))
    verify_selection(read, selection(0, 0))
    if enabled:
        require(hub.update("light 8500"), "lux step rejected by hub")
        bright = capture("bright", lambda events, f: received(events, 2)
                         and labelled(f, 197, 217))
        require(span(bright[0]) > span(base[0]), "missing grouped thousands in lux label")
        require(span(bright[1]) > span(base[1]), "PPFD label failed to grow")
        # Keep the input high through an actual five-second graph sample.
        # The amber path has to climb the chart, not just extend a baseline.
        peak = capture("peak", lambda events, f: (view := screen(f)) is not None
                       and view[:2] == bright[:2] and view[3] > 80, timeout=95)
        require(peak[2] == base[2], "chart bounds changed at the peak")
        high_water = inspected[-1]["plots"]
        require(hub.update("light 430"), "restoration rejected by hub")
        restored = capture("restored", lambda events, f: received(events, 3)
                           and (view := screen(f)) is not None and view[:2] == base[:2])
        require(restored[2] == base[2], "view moved after restoring the reading")
        plotted = capture("graph", lambda events, f: (view := screen(f)) is not None
                          and view[3] > peak[3] + 80 and view[:2] == base[:2], timeout=95)
        require(plotted[2] == base[2] and high_water >= 2
                and inspected[-1]["plots"] > high_water, "missing rising or falling edge")
        require(inspected[-1]["readings"] == 3, "unexpected sensor callback count")
        if interact:
            chosen = controls(phone, read, expected, arm, base, inspected)
            if close:
                close_root(phone, read, expected, arm, hub, installed, inspected, chosen)
    else:
        if hub is not None:
            require(hub.update("light 8500"), "lux step rejected by hub")
        previous = inspected[-1]["events"]
        tap(phone, 308, 745, 2)  # Disabled Start day log.
        blocked = capture("blocked", lambda events, f: len(events) > previous + 1
                          and screen(f) == base)
        require(blocked[3] == 0 and not inspected[-1]["readings"],
                "graph received data without sensor access")
    report = {"target": "arm64" if arm else "x86_64", "apk_sha256": APK[2],
              "case": case, "controls": interact, "close": close, "measurements": inspected}
    (phone.out / "result.json").write_text(json.dumps(report, indent=2) + "\n")
    print("PLANTLIGHT_PASS", report, flush=True)


def boot(args, apk):
    hub = None if args.case == "absent" else sensors["Probe"]()
    driver = partial(exercise, arm=args.arm, hub=hub, case=args.case,
                     interact=args.controls, close=args.close)
    with TemporaryDirectory(prefix="orbita-plant-guest-") as directory:
        release["check"](args, Path(directory).resolve(), apk,
                         name="android_plantlight_" + args.case,
                         seed="seed-plantlight-apk=" + str(apk),
                         runner=partial(sensors["measured"], driver, hub), channel=hub,
                         source=SOURCE, saved=SAVED)


def main():
    parser = release["arguments"](__doc__)
    parser.add_argument("--case", choices=("allow", "deny", "absent"), default="allow")
    parser.add_argument("--controls", action="store_true",
                        help="also test day logging, per-window dimming and both Spinners")
    parser.add_argument("--close", action="store_true",
                        help="after --controls test root Back, idle sensors and a fresh consent prompt")
    parser.add_argument("--retry-stale", action="store_true",
                        help="retry one expired sensor grant on a fresh guest, preserving the first run")
    parser.add_argument("--apk", type=Path)
    parser.add_argument("--apksig", type=Path)
    args = release["parse"](parser)
    if args.controls and args.case != "allow":
        parser.error("--controls requires --case allow")
    if args.close and not args.controls:
        parser.error("--close requires --controls")
    if not args.download and (args.apk is None or args.apksig is None):
        parser.error("supply --apk and --apksig, or explicitly request --download")
    with TemporaryDirectory(prefix="orbita-plant-light-") as directory:
        folder = Path(directory).resolve()
        apk = verify(folder, args)
        if args.verify_only:
            return
        try:
            boot(args, apk)
        except sensors["LostSource"]:
            if args.case != "allow" or not args.retry_stale:
                raise
            args.out = args.out / "retry"
            print("SENSOR_EXPIRED_REBOOT", args.out, flush=True)
            boot(args, apk)


if __name__ == "__main__":
    main()
