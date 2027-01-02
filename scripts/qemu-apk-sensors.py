#!/usr/bin/env python3
"""Check signed foreground SensorManager callbacks on an isolated Orbita Phone.

Uses a named emulated sensor hub. The only input is controlled synthetic data.
No Android runtime, physical host sensor or external network is involved.
"""
from functools import partial
import json
from pathlib import Path
from tempfile import TemporaryDirectory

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


def steps(case):
    no_device = case == "absent"
    allow = case == "allow"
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


def main():
    parser = trace.release["phone_arguments"](__doc__)
    parser.add_argument("--case", choices=("allow", "deny", "absent"), default="allow")
    args = trace.release["parse"](parser)
    hub = None if args.case == "absent" else Sensors()
    run = partial(exercise, arm=args.arm, case=args.case, hub=hub)
    with TemporaryDirectory(prefix="orbita-sensors-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK, name="android_sensors_" + args.case,
                               seed="seed-android-sensors", runner=run,
                               source=SOURCE, saved=SAVED, channel=hub)


if __name__ == "__main__":
    main()
