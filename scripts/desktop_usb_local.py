"""Strict aggregate-only accounting for paired synchronous BSP replies."""
import re
from statistics import median

import desktop_usb_reader as reader
import desktop_usb_work as work

TAG = "usb-local:"
POLICIES = ("usb-work", "usb-local")
FIELDS = ("pid", "mode", "turns", "entries", "clocks", "identities", "direct",
          "clock_ns", "identity_ns", "entry_ns", "trap_ns")
ROW = re.compile(re.escape(TAG) + "".join(rf" {key}=({work.N})" for key in FIELDS))


def check(row, start, activity, *, direct):
    """Enforce ownership, clock nesting and the actual path taken by each boot."""
    if (type(row) is not dict or set(row) != set(FIELDS)
            or any(type(n) is not int or not 0 <= n < 1 << 64 for n in row.values())
            or type(direct) is not bool or row["mode"] != int(direct)
            or type(start) is not dict or type(activity) is not dict
            or any(type(start.get(k)) is not int or not 0 < start[k] < 1 << 64
                   for k in ("pid", "turns", "active_us"))
            or row["pid"] != start["pid"] or row["turns"] != start["turns"]):
        raise ValueError("invalid USB reply fields or owner")
    work.check(activity, start)
    n = row["clocks"] + row["identities"]
    if not (0 < n <= 64 * row["entries"] and row["direct"] <= n
            and bool(row["direct"]) == direct):
        raise ValueError("missing reply path or inconsistent batch count")
    # entry_ns includes replies and stops. active_us contains rounded,
    # disjoint desktop turns. Each can lose less than one microsecond.
    if (not row["entry_ns"]
            or row["entry_ns"] > (start["active_us"] + row["turns"]) * 1000
            or row["clock_ns"] + row["identity_ns"] + row["trap_ns"] > row["entry_ns"]
            or any(not row[k] and row[t] for k, t in (("clocks", "clock_ns"),
                                                       ("identities", "identity_ns")))):
        raise ValueError("inconsistent USB reply intervals")
    return row


def read(before, after, start, activity, *, expected, direct):
    if (TAG in before or not after.startswith(before) or after.count(TAG) != int(expected)
            or direct and not expected):
        raise ValueError("missing, early or repeated USB reply sample")
    if not expected:
        return None
    launch = after[len(before):]
    if not 0 <= launch.find("usb-open:") < launch.find(work.TAG) < launch.find(TAG):
        raise ValueError("reply sample before accepted work")
    line, = [s for s in launch.splitlines(keepends=True) if s.startswith(TAG)]
    match = ROW.fullmatch(line.removesuffix("\n").removesuffix("\r"))
    if not line.endswith("\n") or not match:
        raise ValueError("unexpected USB reply fields")
    return check(dict(zip(FIELDS, map(int, match.groups()), strict=True)), start, activity,
                 direct=direct)


def spread(differences):
    """Paired extrema and median absolute deviation, not a confidence interval."""
    if len(differences) != 3:
        raise ValueError("three local pairs required")
    result = {}
    for key in differences[0]:
        values = [row[key] for row in differences]
        mid = median(values)
        result[key] = dict(min=min(values), max=max(values),
                           mad=median(abs(v - mid) for v in values))
    return result


def summary(rows, report):
    def account(row):
        count = row["clocks"] + row["identities"]
        charged = row["clock_ns"] + row["identity_ns"]
        # The residual includes IRQs, entry and exit assembly, and host
        # scheduling. It is not a measurement of pure user execution.
        return dict(row, replies=count, copied=count - row["direct"], local_ns=charged,
                    other_entry_ns=row["entry_ns"] - charged - row["trap_ns"])

    accounts = {p: [account(v) for v in group] for p, group in rows.items()}
    change = reader.deltas(accounts, POLICIES, (*FIELDS[2:], "replies", "copied", "local_ns",
                                               "other_entry_ns"))
    return dict(guest_local=accounts, local_change=change,
                paired_spread=dict(host_ns=spread(report["paired_change_ns"]),
                                   guest_us=spread(report["guest_us"]["paired_changes"]),
                                   work=spread(report["work_change"]["paired_changes"]),
                                   local=spread(change["paired_changes"])))
