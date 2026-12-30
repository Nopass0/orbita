"""Aggregate a release-to-snapshot diagnostic without exporting any serial data."""
import re

import telegram_short_input as short
import telegram_short_response as response

KEY = "gesture_work"
TAG = "usb-action:"
FIELDS = ("turns", "parked", "span_us", "work_us", "idle_gap_us", "ready_gap_us", "longest_us",
          "enter_us", "dispatch_us", "service_us", "scheduler_us", "leader_us", "workers_us",
          "children_us")
RECORD = " ".join(k + r"=(0|[1-9][0-9]{0,19})" for k in FIELDS)


def check(samples):
    if type(samples) is not dict or set(samples) != set(response.ACTIONS):
        raise ValueError("missing release window")
    for values in samples.values():
        if (type(values) is not dict or set(values) != set(FIELDS)
                or any(type(v) is not int or not 0 <= v < 2**64 for v in values.values())):
            raise ValueError("invalid gesture counters")
        turns, parked, span, work, idle, ready, longest, enter, dispatch, service, scheduler, *owners = (
            values[k] for k in FIELDS)
        # All intervals use the same monotonic clock. The user entry counts
        # cover successful returns only. A failed entry can have no owner.
        if (not 0 < turns or parked > turns or work + idle + ready != span
                or not 0 < longest <= work <= turns * longest
                or idle and (not parked or turns == 1)
                or ready and (parked == turns or turns == 1)
                or not 0 < enter <= work or sum(owners) > enter
                or max(dispatch, service, scheduler) > work):
            raise ValueError("inconsistent gesture interval")
    return samples


def parse(first, second, after, pid):
    """Require the two ordinary receipts first and match each measure to its release."""
    response.guests(first, second, after, pid)
    if TAG in first or after.count(TAG) != 2:
        raise ValueError("unexpected gesture profile")
    samples = {}
    for n, (name, start, end) in enumerate(zip(response.ACTIONS, (first, second), (second, after)), 1):
        part = end[len(start):]
        pattern = rf"^{TAG} pid={pid} release={n} " + RECORD + r"\r?\n"
        hit = re.search(pattern, part, re.M)
        if not hit or not part[:hit.start()].endswith("\n") or response.TAG not in part[:hit.start()]:
            raise ValueError("missing or misplaced gesture window")
        samples[name] = dict(zip(FIELDS, map(int, hit.groups()), strict=True))
    return check(samples)


def aggregate(rows, input_profile):
    if not any(KEY in r for r in rows):
        return {}
    if not input_profile or not all(KEY in r and response.KEY in r for r in rows):
        raise ValueError("mixed gesture profiles")
    calls = [check(r[KEY]) for r in rows]
    return {KEY: {name: short.spread([v[name] for v in calls]) for name in response.ACTIONS}}
