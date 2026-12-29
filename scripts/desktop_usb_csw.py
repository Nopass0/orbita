"""Compare the same protected READ(10) stages in the two USB kernels."""
import re

import desktop_usb_groups as groups
import desktop_usb_local as local
import desktop_usb_reader as reader
import desktop_usb_work as work

TAG = "usb-csw:"
POLICIES = ("usb-work", "usb-csw")
TIMES = ("cbw_ns", "data_ns", "csw_ns")
FIELDS = ("pid", "mode", "commands", "bytes", "copies", *TIMES)
ROW = re.compile(re.escape(TAG) + "".join(rf" {key}=({work.N})" for key in FIELDS))


def check(row, start, activity, widths, *, staged):
    """A copy counts only on a successful transfer with a matching CSW."""
    groups.check(widths, start, activity, narrow=False)
    if (type(row) is not dict or set(row) != set(FIELDS)
            or any(type(n) is not int or not 0 <= n < 1 << 64 for n in row.values())
            or type(staged) is not bool or row["mode"] != int(staged)
            or row["pid"] != start["pid"] or not row["commands"]
            or row["commands"] != activity["commands"] or row["bytes"] != activity["sectors"] * 512
            or not 512 * row["commands"] <= row["bytes"] <= 65536 * row["commands"]
            or row["bytes"] < activity["bytes"]
            or row["copies"] != (row["commands"] if staged else 0)
            or not all(row[key] for key in TIMES) or sum(row[key] for key in TIMES) > activity["wait_ns"]):
        raise ValueError("invalid USB stages, policy, transfer counts or time")
    return row


def read(before, after, start, activity, widths, *, expected, staged):
    if (TAG in before or not after.startswith(before) or after.count(TAG) != int(expected)
            or staged and not expected):
        raise ValueError("missing, early or repeated USB status sample")
    if not expected:
        return None
    launch = after[len(before):]
    if not 0 <= launch.find("usb-open:") < launch.find(work.TAG) < launch.find(groups.TAG) < launch.find(TAG):
        raise ValueError("USB phases without accepted work and sizes")
    line, = [s for s in launch.splitlines(keepends=True) if s.startswith(TAG)]
    match = ROW.fullmatch(line.removesuffix("\n").removesuffix("\r"))
    if not line.endswith("\n") or not match:
        raise ValueError("unexpected USB phase fields")
    return check(dict(zip(FIELDS, map(int, match.groups()), strict=True)), start, activity, widths,
                 staged=staged)


def summarize(rows, report):
    # A accounts copying to Data, B to CSW. Compare the sum as well as
    # elapsed wall time and the independently measured file wait.
    observations = {}
    for policy in POLICIES:
        observations[policy] = []
        for row, io in zip(rows[policy], report["guest_work"][policy], strict=True):
            total = sum(row[key] for key in TIMES)
            observations[policy].append(dict(row, total_ns=total, outside_ns=io["wait_ns"] - total))
    keys = (*FIELDS[2:], "total_ns", "outside_ns")
    change = reader.deltas(observations, POLICIES, keys)
    report.update(guest_csw=observations, csw_change=change)
    report["paired_spread"]["csw"] = local.spread(change["paired_changes"])
