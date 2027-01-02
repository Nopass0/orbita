#!/usr/bin/env python3
"""Check signed foreground SensorManager callbacks on an isolated Orbita Phone.

Uses a named emulated sensor hub. The only input is controlled synthetic data.
No Android runtime, physical host sensor or external network is involved.
"""
from functools import partial
import json
from pathlib import Path
import re
from tempfile import TemporaryDirectory
from threading import Event
from time import monotonic_ns

import apk_phone_trace as trace
from orbita_sensors import Sensors


APK = Path(__file__).resolve().parents[1] / "crates/orbita-apk/tests/sensors/Sensors.apk"
DIGEST = "869e9417a5e1cff67f6aa63bd99774be03d0bea3e10ff3dc6f623ae2a37d82c4"
SOURCE = "/home/user/Загрузки/Sensors.apk"
SAVED = "/home/user/Android/dev.orbita.sensors.apk"
ROWS = {"sensors": (428, ("Light", "Motion", "Stop"))}
WIDTHS = {
    "Light": (30, 57), "Motion": (45, 78), "Stop": (27, 56),
    "Choose a sensor": (115, 187), "No sensor": (76, 125),
    "Light 430 lx": (91, 137), "Light 3 lx": (66, 110),
    "Y 10 m/s²": (71, 118), "Y 0 m/s²": (61, 108), "Stopped": (58, 100),
}
OPEN = ((2, 2), (49, 52))
LIGHT = (26, 33)
MOTION = (29, 38)
STOP = (12, 15)


class Probe(Sensors):
    """Keep bounded timing diagnostics, without sensor values or user data."""

    def __init__(self):
        super().__init__()
        self.offline = Event()
        self.last_ns = None
        self.longest_ms = 0
        self.after_query = 0
        self.dropped = 0

    def reply(self, request):
        now = monotonic_ns()
        if self.last_ns is not None:
            delay = (now - self.last_ns) // 1_000_000
            if delay > self.longest_ms:
                self.longest_ms, self.after_query = delay, self.count
        self.last_ns = now
        if self.offline.is_set():
            self.dropped += 1
            return b""
        return super().reply(request)

    def report(self, serial):
        marks = re.findall(r"sensor discontinuity session=(\d+) last_ms=(\d+) now_ms=(\d+)", serial)
        changes = [{"session": int(s), "last_ms": int(t), "gap_ms": int(n) - int(t)}
                   for s, t, n in marks[-16:]]
        return {"queries": self.count, "withheld": self.dropped,
                "longest_host_gap_ms": self.longest_ms, "after_query": self.after_query,
                "availability": re.findall(r"sensor samples available=(true|false)", serial)[-16:],
                "interruptions": changes}


class LostSource(TimeoutError):
    """The guest explicitly retired an expired sensor session."""


def measured(run, hub, phone, read, wait, expected):
    if hub is None:
        return run(phone, read, wait, expected)
    try:
        run(phone, read, wait, expected)
    except TimeoutError as e:
        report = hub.report(phone.log.read_text(errors="replace"))
        # A host delay alone does not prove a lost guest grant. Only retry
        # a timeout with an explicit expiry from the instrumented guest.
        if any(s["gap_ms"] > 1600 for s in report["interruptions"]):
            raise LostSource(str(e)) from e
        raise
    finally:
        report = hub.report(phone.log.read_text(errors="replace"))
        (phone.out / "sensor-health.json").write_text(json.dumps(report, indent=2) + "\n")
        print("SENSOR_CHANNEL_HEALTH", report, flush=True)


def steps(case):
    no_device = case == "absent"
    allow = case in ("allow", "disconnect")
    plan = [] if no_device else [("consent", 944, "permission", "Read sensors", ())]
    start = 944 if no_device else (348 if allow else 126, 940)
    plan.append(("opened", start, "sensors", "Choose a sensor", OPEN))
    if allow:
        plan.append(("light", 482, "sensors", "Light 430 lx", ((17, 28), LIGHT)))
    else:
        plan.extend((
            ("light", 482, "sensors", "No sensor", ((13, 21),)),
            ("motion", 544, "sensors", "No sensor", ((12, 18),)),
            ("stop", 606, "sensors", "Stopped", (STOP,)),
        ))
    return plan


def visible(frame, screen, status, previous):
    if screen == "permission":
        # Wait for the trusted sheet's Allow control to be armed.
        fill = set()
        for y in range(860, 991):
            i = 3 * (480 * y + 398)
            r, g, b = frame[i:i + 3]
            if b > 170 and b > g + 40 and b > r + 65:
                fill.add(y)
        return {status: fill} if 940 in fill and len(fill) >= 30 else None
    found = trace.visible(frame, screen, status, previous, rows=ROWS, widths=WIDTHS)
    if not found or any(k != status and v == found[status] for k, v in previous.items()):
        return None
    return found


def check_stream(records, stationary_prefix, stopped):
    """Variable guest speed changes only the number of accelerometer events."""
    history = tuple(row[1:] for row in records)
    fixed = stationary_prefix + ((19, 28),)
    trace.require(history[:len(fixed)] == fixed, "unexpected registration or stale light event")
    tail = history[len(fixed):]
    if stopped:
        trace.require(tail[-1:] == (STOP,), "missing explicit stop")
        tail = tail[:-1]
    trace.require(tail and all(event == MOTION for event in tail), "unexpected motion events")
    return len(tail)


def exercise(phone, read, wait, expected, *, arm, case, hub):
    plan = steps(case)
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=DIGEST, steps=plan, visible=visible, marker="SENSOR_REVIEW_PASS")
    if hub is None:
        return
    trace.require(hub.count > 0, "no accepted device query")
    prefix = tuple(event for *_, group in plan for event in group)

    def log():
        return phone.log.read_text(errors="replace")

    def update(command):
        before = hub.count
        trace.require(hub.update(command), f"hub rejected {command}")
        return before

    if case == "deny":
        before = update("light 3")
        phone.settle(2)
        phone.frame("denied", lambda f: hub.count > before and
                    visible(f, "sensors", "Stopped", {}) is not None)
        trace.audit(log(), arm, prefix)
        return

    # Ambient light is an on-change sensor. A different value must change
    # both guest glyphs and the protected trace, without a second tap.
    area = (87, 410, 393, 449)
    base = phone.frame("ambient", lambda f: visible(f, "sensors", "Light 430 lx", {}))
    if case == "disconnect":
        # The guest must stop relying on an expired reading. Recovery
        # alone must never restore an old sensor grant or subscription.
        start = len(log())
        hub.offline.set()
        try:
            phone.frame("offline", lambda f: hub.dropped > 0 and
                        "sensor samples available=false" in log()[start:])
            before = update("light 3")
            start = len(log())
        finally:
            hub.offline.clear()
        phone.frame("recovered", lambda f: hub.count > before + 2 and
                    "sensor samples available=true" in log()[start:] and
                    trace.fraction(base, f, area, 35) < 0.01)
        trace.audit(log(), arm, prefix)
        trace.tap(phone, 405, 482, 2)
        phone.frame("revoked", lambda f: visible(f, "sensors", "No sensor", {}))
        # The old Java field is still non-null, so this click first
        # unregisters it. getDefaultSensor then returns null.
        trace.audit(log(), arm, prefix + ((16, 24),))
        print("SENSORS_REVOKED_AFTER_DISCONNECT", hub.dropped, flush=True)
        return
    before = update("light 3")
    prefix += (LIGHT,)
    dim = phone.frame("dim", lambda f: hub.count > before and
                      len(trace.events(log(), arm)) >= len(prefix)
                      and trace.fraction(base, f, area, 35) > 0.01
                      and visible(f, "sensors", "Light 3 lx", {}))
    trace.audit(log(), arm, prefix)
    before = update("light 430")
    prefix += (LIGHT,)
    phone.frame("restored", lambda f: hub.count > before and
                len(trace.events(log(), arm)) >= len(prefix)
                and trace.fraction(dim, f, area, 35) > 0.01
                and trace.fraction(base, f, area, 35) < 0.01)
    trace.audit(log(), arm, prefix)

    # Change only acceleration, never the screen geometry.
    trace.tap(phone, 405, 544, 2)
    up = phone.frame("motion", lambda f: len(trace.events(log(), arm)) >= len(prefix) + 2
                     and visible(f, "sensors", "Y 10 m/s²", {}))
    count = check_stream(trace.events(log(), arm), prefix, False)
    before = update("accel 0 0 1000")
    phone.frame("flat", lambda f: hub.count > before and
                len(trace.events(log(), arm)) > len(prefix) + 1 + count
                and trace.fraction(up, f, area, 35) > 0.008
                and visible(f, "sensors", "Y 0 m/s²", {}))
    trace.tap(phone, 405, 606, 2)
    off = phone.frame("stop", lambda f: visible(f, "sensors", "Stopped", {}))
    events = trace.events(log(), arm)
    callbacks = check_stream(events, prefix, True)
    before = update("accel 0 -1000 0")
    phone.settle(3)
    phone.frame("idle", lambda f: hub.count > before + 1 and trace.fraction(off, f, area, 35) < 0.01)
    trace.audit(log(), arm, tuple(row[1:] for row in events))
    trace.require(read(SAVED) == expected == read(SOURCE), "APK changed during callbacks")
    report = {"light_lx": [430, 3, 430], "acceleration_y_mg": [1000, 0],
              "motion_callbacks": callbacks, "accepted_queries": hub.count, "events": events}
    (phone.out / "sensor-events.json").write_text(json.dumps(report, indent=2) + "\n")
    print("SENSORS_STREAM_PASS", callbacks, hub.count, flush=True)


CONDITIONS = APK.parents[1] / "conditions/Conditions.apk"
CONDITIONS_DIGEST = "542a9a01386845af395306c005555cb67f671e3076c18f86fedbc8dc3ea1cb14"
CONDITIONS_SOURCE = "/home/user/Загрузки/Conditions.apk"
CONDITIONS_SAVED = "/home/user/Android/dev.orbita.conditions.apk"
CONDITIONS_OPEN = ((2, 2), (39, 42))
CONDITIONS_STOP = (9, 12)
# Name, expected caption, registration, callback, continuous mode.
CHANNELS = (
    ("gyro", "Gyro X 3 rad/s", (26, 43), (26, 32), True),
    ("magnetic", "Field X 18 µT", (22, 33), (27, 36), True),
    ("proximity", "Distance 90 cm", (23, 36), (28, 39), False),
    ("pressure", "Pressure 1013 hPa", (24, 40), (29, 42), True),
    ("humidity", "Humidity 47%", (25, 43), (30, 45), False),
    ("temperature", "Air 22 °C", (26, 45), (31, 48), False),
)
ROWS["conditions"] = (459, ("Next sensor", "Stop"))
WIDTHS.update({
    "Next sensor": (77, 127), "Choose Next": (96, 158),
    "Gyro X 3 rad/s": (116, 170), "Field X 18 µT": (101, 154),
    "Distance 90 cm": (124, 184), "Pressure 1013 hPa": (155, 215),
    "Humidity 47%": (104, 166), "Air 22 °C": (67, 118),
})


def check_conditions(records, count, stopped=False):
    history = tuple(row[1:] for row in records)
    trace.require(history[:2] == CONDITIONS_OPEN, "unexpected conditions startup")
    cursor = 2
    callbacks = {}
    for name, _, register, changed, continuous in CHANNELS[:count]:
        trace.require(history[cursor:cursor + 1] == (register,), f"missing {name} registration")
        cursor += 1
        first = cursor
        while cursor < len(history) and history[cursor] == changed:
            cursor += 1
        calls = cursor - first
        trace.require(calls == 1 or continuous and calls > 1, f"unexpected {name} callbacks")
        callbacks[name] = calls
    trace.require(history[cursor:] == ((CONDITIONS_STOP,) if stopped else ()),
                  "unexpected additional sensor event")
    return callbacks


def conditions(phone, read, wait, expected, *, arm, hub):
    plan = [
        ("consent", 944, "permission", "Read sensors", ()),
        ("opened", (348, 940), "conditions", "Choose Next", CONDITIONS_OPEN),
    ]
    trace.exercise(phone, read, wait, expected, arm=arm, source=CONDITIONS_SOURCE,
                   saved=CONDITIONS_SAVED, digest=CONDITIONS_DIGEST,
                   steps=plan, visible=visible, marker="CONDITIONS_REVIEW_PASS")

    def log():
        return phone.log.read_text(errors="replace")

    def last(event):
        events = trace.events(log(), arm)
        return events and events[-1][1:] == event

    labels = {}
    for idx, (name, caption, _, callback, _) in enumerate(CHANNELS, 1):
        before = hub.count
        trace.tap(phone, 405, 513, 2)
        frame = phone.frame(name, lambda f: hub.count > before and last(callback)
                            and visible(f, "conditions", caption, labels))
        labels.update(visible(frame, "conditions", caption, labels))
        check_conditions(trace.events(log(), arm), idx)
    trace.tap(phone, 405, 575, 2)
    off = phone.frame("stop", lambda f: last(CONDITIONS_STOP)
                      and visible(f, "conditions", "Stopped", labels))
    events = trace.events(log(), arm)
    callbacks = check_conditions(events, len(CHANNELS), stopped=True)
    before = hub.count
    trace.require(hub.update("temperature -124"), "sensor update rejected")
    phone.settle(2)
    phone.frame("idle", lambda f: hub.count > before + 1
                and trace.fraction(off, f, (87, 440, 393, 480), 35) < 0.01)
    trace.audit(log(), arm, tuple(row[1:] for row in events))
    trace.require(read(CONDITIONS_SAVED) == expected == read(CONDITIONS_SOURCE),
                  "conditions APK changed")
    report = {"callbacks": callbacks, "accepted_queries": hub.count, "events": events}
    (phone.out / "sensor-events.json").write_text(json.dumps(report, indent=2) + "\n")
    print("CONDITIONS_STREAM_PASS", callbacks, hub.count, flush=True)


ALTITUDE = APK.parent.parent / "altitude" / "Altitude.apk"
ALTITUDE_DIGEST = "d491d73db018dacfe2e72e3f4ec3c782bfa37d64c7b9a1b2eeef6a6254316ddc"
ALTITUDE_SOURCE = "/home/user/Загрузки/Altitude.apk"
ALTITUDE_SAVED = "/home/user/Android/dev.orbita.altitude.apk"
ALTITUDE_OPEN = ((3, 4), (32, 38))
ALTITUDE_SAMPLE = (81, 91)


def check_altitude(records):
    """Pressure is continuous. Only the callback count may vary by CPU."""
    history = tuple(entry[1:] for entry in records)
    trace.require(history[:2] == ALTITUDE_OPEN, "unexpected altitude startup")
    trace.require(len(history) > 2 and all(item == ALTITUDE_SAMPLE for item in history[2:]),
                  "unexpected altitude callback")
    return len(history) - 2


def pressure_rows(frame, high):
    # The unstyled TextViews occupy three rows at the same inset. Both
    # explicit US formatting and the locale-aware mean must be present.
    if len(frame) != 480 * 1040 * 3:
        return None
    ranges = ((146, 170) if high else (119, 142), (171, 207), (245, 299))
    rows = []
    for y, (lo, hi) in zip((478, 524, 570), ranges):
        measured = trace.glyphs(frame, y, text_view=True)
        if measured is None or not lo <= measured[0] <= hi:
            return None
        rows.append(measured[1])
    return rows


def altitude(phone, read, wait, expected, *, arm, hub):
    def log():
        return phone.log.read_text(errors="replace")

    installed = trace.install(phone, read, wait, expected, arm=arm,
                              source=ALTITUDE_SOURCE, saved=ALTITUDE_SAVED, digest=ALTITUDE_DIGEST)
    trace.tap(phone, 340, 944, 2)
    phone.frame("permission", lambda f: trace.fraction(f, installed, trace.SHEET) > 0.07
                and visible(f, "permission", "Read sensors", {}) is not None)
    trace.audit(log(), arm, ())
    trace.tap(phone, 348, 940, 2)
    previous = 0
    frames, history = [], []
    for name, pressure in (("sea", 101325), ("high", 85000), ("return", 101325)):
        high = name == "high"
        before = hub.count
        trace.require(hub.update(f"pressure {pressure}"), "pressure update refused")

        def ready(frame):
            return (hub.count > before and len(trace.events(log(), arm)) > previous + 2
                    and pressure_rows(frame, high) is not None)

        frame = phone.frame(name, ready, timeout=45)
        rows = pressure_rows(frame, high)
        serial = log()
        events = trace.events(serial, arm)
        previous = check_altitude(events)
        trace.audit(serial, arm, tuple(event[1:] for event in events))
        trace.require(read(ALTITUDE_SAVED) == expected == read(ALTITUDE_SOURCE),
                      "altitude APK changed")
        frames.append(rows)
        history.append({"frame": name, "pascals": pressure, "callbacks": previous,
                        "row_pixels": [len(row) for row in rows]})
    # Pressure returns to the original value. The running minimum must
    # remember the lower pressure and the running mean must have changed.
    start, summit, end = frames
    trace.require(start[0] == end[0] and start[0] != summit[0], "height did not return")
    trace.require(start[1] != summit[1] and start[1] != end[1], "minimum did not persist")
    trace.require(start[2] != summit[2] and start[2] != end[2], "mean did not update")
    report = {"target": "arm64" if arm else "x86_64", "apk_sha256": ALTITUDE_DIGEST,
              "code_bytes": events[0][0], "steps": history}
    (phone.out / "result.json").write_text(json.dumps(report, indent=2) + "\n")
    print("ALTITUDE_STREAM_PASS", report, flush=True)


COMPASS = APK.parent.parent / "compass" / "Compass.apk"
COMPASS_DIGEST = "7a67e560966a4d7045a39aa1ed4f4a75557bab21b0c7f33fda92dcabb22f1e07"
COMPASS_SOURCE = "/home/user/Загрузки/Compass.apk"
COMPASS_SAVED = "/home/user/Android/dev.orbita.compass.apk"
# Counters come from native::tests::signed_compass_checks_both_inputs.
# Acceleration and magnetic events alternate. Their counts differ because
# the Activity clones acceleration and uses arraycopy for magnetic samples.
COMPASS_OPEN = ((8, 10), (42, 49), (11, 18), (56, 67))
COMPASS_STEPS = (((55, 65), (55, 66), (23, 30)), ((54, 65), (54, 66), (22, 30)))
COMPASS_STOP = (9, 9)
COMPASS_PLAN = (
    ("north", "0 400 0", 0, 0, 152, 95),
    ("west", "250 0 -250", 270, -45, 169, 112),
    ("east", "-250 0 250", 90, 45, 162, 105),
    ("pole", "0 0 500", None, None, 101, 0),
    ("returned", "0 400 0", 0, 0, 152, 95),
)


def check_compass(records, stopped=False):
    history = tuple(r[1:] for r in records)
    trace.require(history[:4] == COMPASS_OPEN, "unexpected sensor initialization sequence")
    if stopped:
        trace.require(history[-1:] == (COMPASS_STOP,), "missing compass stop")
        history = history[:-1]
    extra = history[4:]
    for i, event in enumerate(extra):
        trace.require(event in COMPASS_STEPS[i % 2], "wrong axis order or native outcome")
    return len(extra)


def compass_rows(frame, first, second):
    if len(frame) != 480 * 1040 * 3:
        return None
    masks = []
    for y, expected in ((470, first), (516, second), (570, 38)):
        sample = trace.glyphs(frame, y, text_view=y != 570)
        if expected == 0 and sample is None:
            masks.append(None)
        elif sample is None or abs(sample[0] - expected) > 2:
            return None
        else:
            masks.append(sample[1])
    return masks


def compass(phone, read, wait, expected, *, arm, hub):
    def serial():
        return phone.log.read_text(errors="replace")

    installed = trace.install(phone, read, wait, expected, arm=arm,
                              source=COMPASS_SOURCE, saved=COMPASS_SAVED, digest=COMPASS_DIGEST)
    trace.tap(phone, 340, 944, 2)
    phone.frame("permission", lambda f: trace.fraction(f, installed, trace.SHEET) > 0.07
                and visible(f, "permission", "Read sensors", {}) is not None)
    trace.audit(serial(), arm, ())
    trace.tap(phone, 348, 940, 2)
    previous = -2
    captures = []
    measurements = []

    def inspect(stopped=False):
        log = serial()
        events = trace.events(log, arm)
        count = check_compass(events, stopped)
        trace.audit(log, arm, tuple(event[1:] for event in events))
        trace.require(read(COMPASS_SAVED) == expected == read(COMPASS_SOURCE), "compass APK changed")
        return count

    for name, vector, angle, dip, first, second in COMPASS_PLAN:
        before = hub.count
        trace.require(hub.update("magnetic " + vector), "magnetic vector rejected")

        def ready(frame):
            records = trace.events(serial(), arm)
            # Wait through another acceleration and magnetic pair before
            # accepting a change, independently of what the screen shows.
            if hub.count <= before or len(records) < 4 + previous + 2:
                return False
            rows = compass_rows(frame, first, second)
            if rows is None:
                return False
            if name == "returned":
                return rows == captures[0]
            return all(rows[0] != old[0] and rows[1] != old[1] and rows[2] == old[2]
                       for old in captures)

        frame = phone.frame(name, ready, timeout=45)
        previous = inspect()
        captures.append(compass_rows(frame, first, second))
        measurements.append({"frame": name, "degrees": angle, "inclination": dip,
                             "callbacks": previous + 2})
    trace.tap(phone, 405, 570, 2)
    stopped = phone.frame("stop", lambda f: compass_rows(f, 62, 0) is not None)
    events = inspect(stopped=True)
    before = hub.count
    trace.require(hub.update("magnetic 0 -400 0"), "stopped sensor update rejected")
    phone.settle(2)
    phone.frame("idle", lambda f: hub.count > before + 1
                and trace.fraction(stopped, f, (42, 444, 408, 543), 35) < 0.01)
    trace.require(events == inspect(stopped=True), "extra callbacks after Stop")
    report = {"target": "arm64" if arm else "x86_64", "apk_sha256": COMPASS_DIGEST,
              "steps": measurements, "events": trace.events(serial(), arm)}
    (phone.out / "result.json").write_text(json.dumps(report, indent=2) + "\n")
    print("COMPASS_STREAM_PASS", measurements, flush=True)


def boot(args):
    hub = None if args.case == "absent" else Probe()
    run = partial(exercise, arm=args.arm, case=args.case, hub=hub)
    with TemporaryDirectory(prefix="orbita-sensors-") as temp:
        if args.case == "compass":
            trace.require(hub.update("pose desk") and hub.update("magnetic 0 400 0"),
                          "compass preparation failed")
            trace.release["check"](args, Path(temp).resolve(), COMPASS,
                                   name="android_sensors_compass",
                                   seed="seed-android-compass",
                                   runner=partial(measured, partial(compass, arm=args.arm, hub=hub), hub),
                                   source=COMPASS_SOURCE, saved=COMPASS_SAVED, channel=hub)
            return
        if args.case == "altitude":
            trace.release["check"](args, Path(temp).resolve(), ALTITUDE,
                                   name="android_sensors_altitude",
                                   seed="seed-android-altitude",
                                   runner=partial(measured, partial(altitude, arm=args.arm, hub=hub), hub),
                                   source=ALTITUDE_SOURCE, saved=ALTITUDE_SAVED, channel=hub)
            return
        if args.case == "conditions":
            trace.require(hub.update("gyro 1800 0 -900"), "sensor preparation failed")
            trace.release["check"](args, Path(temp).resolve(), CONDITIONS,
                                   name="android_sensors_conditions",
                                   seed="seed-android-conditions",
                                   runner=partial(measured, partial(conditions, arm=args.arm, hub=hub), hub),
                                   source=CONDITIONS_SOURCE, saved=CONDITIONS_SAVED, channel=hub)
            return
        trace.release["check"](args, Path(temp).resolve(), APK, name="android_sensors_" + args.case,
                               seed="seed-android-sensors", runner=partial(measured, run, hub),
                               source=SOURCE, saved=SAVED, channel=hub)


def main():
    parser = trace.release["phone_arguments"](__doc__)
    parser.add_argument("--case", choices=("allow", "deny", "absent", "conditions", "disconnect",
                                            "altitude", "compass"),
                        default="allow")
    parser.add_argument("--retry-stale", action="store_true",
                        help="boot once more after an explicit guest sensor expiry, retaining both attempts")
    args = trace.release["parse"](parser)
    try:
        boot(args)
    except LostSource:
        if not args.retry_stale or args.case not in ("allow", "conditions", "altitude", "compass"):
            raise
        args.out = args.out / "retry"
        print("SENSOR_EXPIRED_REBOOT", args.out, flush=True)
        boot(args)


if __name__ == "__main__":
    main()
