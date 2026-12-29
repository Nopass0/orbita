"""Validate the optional activity counters collected before the first USB frame."""
import re

TAG = "usb-work:"
TIMES = ("enter_us", "dispatch_us", "service_us", "timer_us", "rotate_us", "parked_us")
IO = ("commands", "sectors", "reads", "bytes", "wait_ns")
NUMERIC = ("pid", *TIMES, *IO, "forks")
GROUPS = ("client", "linker", "libc", "qt", "text", "wayland", "other")
N = r"(?:0|[1-9][0-9]{0,19})"
ROW = re.compile(re.escape(TAG) + "".join(rf" {key}=({N})" for key in NUMERIC)
                 + r" samples=" + ",".join([rf"({N})"] * 7)
                 + r" top=" + ",".join([rf"({N})/({N})"] * 8))


def check(row, start):
    """Only disjoint execution intervals count toward active_us.

    File wait is a nested observation. Syscall ranks are a subset of dispatch.
    Neither quantity may be added to the total for a second time.
    """
    def number(n):
        return type(n) is int and 0 <= n < 1 << 64

    if (type(row) is not dict or set(row) != {*NUMERIC, "samples", "top"}
            or any(not number(row[k]) for k in NUMERIC)
            or type(start) is not dict or row["pid"] != start.get("pid")
            or not 1 <= row["pid"] < 1 << 32
            or not number(start.get("active_us")) or not start["active_us"]
            or sum(row[k] for k in TIMES) > start["active_us"]
            or row["wait_ns"] > (start["active_us"] + start.get("gap_us", 0) + 1) * 1000):
        raise ValueError("invalid launch activity or owner")
    if (type(row["samples"]) is not dict or set(row["samples"]) != set(GROUPS)
            or any(not number(n) for n in row["samples"].values())
            or row["sectors"] < row["commands"] or row["bytes"] < row["reads"]
            or bool(row["reads"]) != bool(row["bytes"])
            or bool(row["sectors"]) != bool(row["commands"])
            or not row["commands"] and row["wait_ns"]):
        raise ValueError("inconsistent launch counters")
    top = row["top"]
    if (type(top) is not list or len(top) != 8
            or any(type(pair) is not list or len(pair) != 2 or not all(map(number, pair))
                   or pair[0] >= 512 or not pair[1] and pair[0] for pair in top)
            or top != sorted(top, key=lambda pair: (-pair[1], pair[0]))
            or len({nr for nr, us in top if us}) != sum(us > 0 for nr, us in top)
            or sum(us for _, us in top) > row["dispatch_us"]):
        raise ValueError("invalid syscall ranking")
    return row


def read(before, after, start, *, expected):
    """Require a complete line after the matching accepted first-frame record."""
    if TAG in before or not after.startswith(before) or after.count(TAG) != int(expected):
        raise ValueError("unexpected USB activity record count")
    if not expected:
        return None
    text = after[len(before):]
    lines = text.splitlines(keepends=True)
    rows = [line for line in lines if line.startswith(TAG)]
    if (len(rows) != 1 or not rows[0].endswith("\n")
            or not 0 <= text.find("usb-open:") < text.find(TAG)):
        raise ValueError("activity out of order")
    match = ROW.fullmatch(rows[0].removesuffix("\n").removesuffix("\r"))
    if not match:
        raise ValueError("bad launch activity fields")
    values = iter(map(int, match.groups()))
    row = {key: next(values) for key in NUMERIC}
    row["samples"] = {key: next(values) for key in GROUPS}
    row["top"] = [[next(values), next(values)] for _ in range(8)]
    return check(row, start)
