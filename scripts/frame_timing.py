"""Host-side evidence for sampled display changes, independent of guest timers."""
import time
from typing import NamedTuple


KEY = "host_frame_bounds"
CLOCK = dict(clock="host.monotonic_ns", unit="ns", edge="qmp.screendump.return")


class Sample(NamedTuple):
    start: int
    finish: int


def screendump(qmp, path, *, timed):
    """Bracket the QMP call alone. File decoding and recognition happen afterwards."""
    filename = str(path)
    if timed:
        start = time.monotonic_ns()
    qmp.call("screendump", filename=filename)
    if timed:
        return Sample(start, time.monotonic_ns())


def bounds(origin, previous, accepted):
    """The preceding sample can have been taken as early as the QMP request."""
    return dict(lower_ns=0 if previous is None else previous.start - origin,
                previous_end_ns=None if previous is None else previous.finish - origin,
                accepted_start_ns=accepted.start - origin, upper_ns=accepted.finish - origin)


def add(report, events):
    report[KEY] = dict(CLOCK, events=events)


def checked(report, names, *, milliseconds=False):
    """Old records have no brackets. New records must agree with every scalar observation."""
    if KEY not in report:
        return None
    block = report[KEY]
    if (type(block) is not dict or set(block) != {*CLOCK, "events"}
            or any(block[k] != v for k, v in CLOCK.items())
            or type(block["events"]) is not dict or set(block["events"]) != set(names)):
        raise ValueError("wrong host frame clock, unit or observation set")
    observed = report["host_timings_ms" if milliseconds else "host_observed_ns"]
    for key, event in block["events"].items():
        if type(event) is not dict or set(event) != {
                "lower_ns", "previous_end_ns", "accepted_start_ns", "upper_ns"}:
            raise ValueError("missing host capture edge")
        low, prior = event["lower_ns"], event["previous_end_ns"]
        start, high = event["accepted_start_ns"], event["upper_ns"]
        if (any(type(n) is not int or not 0 <= n < 1 << 63 for n in (low, start, high))
                or not low <= start < high
                or (low != 0 if prior is None else type(prior) is not int or not low < prior <= start)):
            raise ValueError("invalid host screenshot interval")
        value = observed[key]
        if (type(value) not in ((int, float) if milliseconds else (int,))
                or value != (round(high / 1_000_000, 3) if milliseconds else high)):
            raise ValueError("screenshot upper bound disagrees with host observation")
    return block["events"]


def after(event, marker):
    """A log marker can precede polling without proving that no image was visible earlier."""
    first = event["accepted_start_ns"] if event["previous_end_ns"] is None else event["lower_ns"]
    if first < marker:
        raise ValueError("captured before polling began")


def same_capture(press, release, hold):
    """Both origins must describe the same QMP calls, including the preceding sample."""
    if (press["previous_end_ns"] is None) != (release["previous_end_ns"] is None):
        raise ValueError("inconsistent previous screenshot")
    keys = press if press["previous_end_ns"] is not None else ("accepted_start_ns", "upper_ns")
    if any(press[k] - release[k] != hold for k in keys):
        raise ValueError("inconsistent capture times from press and release")


def comparison(samples):
    """Keep original intervals per run. Never pool measurements taken at different edges."""
    if all(events is None for events in samples.values()):
        return {}
    if any(events is None for events in samples.values()):
        raise ValueError("cannot pair legacy and QMP-edge observations")
    return {KEY: dict(CLOCK, samples=samples)}
