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
        trace.audit(log(), arm, prefix + ((13, 21),))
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


def boot(args):
    hub = None if args.case == "absent" else Probe()
    run = partial(exercise, arm=args.arm, case=args.case, hub=hub)
    with TemporaryDirectory(prefix="orbita-sensors-") as temp:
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
    parser.add_argument("--case", choices=("allow", "deny", "absent", "conditions", "disconnect"),
                        default="allow")
    parser.add_argument("--retry-stale", action="store_true",
                        help="boot once more after an explicit guest sensor expiry, retaining both attempts")
    args = trace.release["parse"](parser)
    try:
        boot(args)
    except LostSource:
        if not args.retry_stale or args.case not in ("allow", "conditions"):
            raise
        args.out = args.out / "retry"
        print("SENSOR_EXPIRED_REBOOT", args.out, flush=True)
        boot(args)


if __name__ == "__main__":
    main()
