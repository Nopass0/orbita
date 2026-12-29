"""Require one checked physical READ(10) per wide data fault, never for text."""
import re

import desktop_usb_groups as groups
import desktop_usb_local as local
import desktop_usb_reader as reader
import desktop_usb_work as work

TAG = "usb-r128:"
POLICIES = ("usb-work", "usb-r128")
FIELDS = ("pid", "mode", "pairs", "groups")
ROW = re.compile(re.escape(TAG) + "".join(rf" {key}=({work.N})" for key in FIELDS))


def possible(reads, pages, published, pairs):
    """Each wide command supplies 32 pages. The rest supply 1..16.

    A publication commits every page or just one. If k pairs commit in
    full, they keep 31 extra pages each. The other pairs lose 31 each.
    The required numbers of small commands repeat modulo 15 in k. Bound
    the search even for invalid input with very large counters.
    """
    small = reads - pairs
    kept, lost = published - reads, pages - published
    if min(small, kept, lost) < 0:
        return False
    lo = max(0, pairs - lost // 31)
    hi = min(pairs, kept // 31)
    for k in range(lo, min(hi + 1, lo + 15)):
        kept_small = kept - 31 * k
        lost_small = lost - 31 * (pairs - k)
        if (kept_small + 14) // 15 + (lost_small + 14) // 15 <= small:
            return True
    return False


def check(row, start, activity, widths, *, wide):
    groups.check(widths, start, activity, narrow=False, wide=wide)
    if (type(row) is not dict or set(row) != set(FIELDS)
            or any(type(n) is not int or not 0 <= n < 1 << 64 for n in row.values())
            or row["mode"] != int(wide) or row["pid"] != start["pid"]
            or bool(row["pairs"]) != wide or row["pairs"] != row["groups"]):
        raise ValueError("USB R128 activation, owner or hardware and logical counts disagree")
    pairs = row["pairs"]
    small = activity["commands"] - pairs
    sectors = activity["sectors"] - pairs * 256
    size = activity["bytes"] - pairs * 131072
    reads = activity["reads"] - pairs
    if (not 0 <= reads <= small or not small <= sectors <= 128 * small
            or not reads <= size <= min(65536 * reads, 512 * sectors)
            or not possible(widths["r_reads"], widths["r_bytes"] // groups.PAGE,
                            widths["r_pages"], pairs)):
        raise ValueError("inconsistent USB pairs, ordinary reads or data publication")
    return row


def read(before, after, start, activity, widths, *, expected, wide):
    if (TAG in before or not after.startswith(before) or after.count(TAG) != int(expected)
            or wide and not expected):
        raise ValueError("missing, early or repeated USB R128 receipt")
    if not expected:
        return None
    launch = after[len(before):]
    if not 0 <= launch.find("usb-open:") < launch.find(work.TAG) < launch.find(groups.TAG) < launch.find(TAG):
        raise ValueError("USB R128 receipt without accepted work and sizes")
    line, = [s for s in launch.splitlines(keepends=True) if s.startswith(TAG)]
    match = ROW.fullmatch(line.removesuffix("\n").removesuffix("\r"))
    if not line.endswith("\n") or not match:
        raise ValueError("unexpected USB R128 fields")
    return check(dict(zip(FIELDS, map(int, match.groups()), strict=True)), start, activity, widths,
                 wide=wide)


def summarize(rows, report):
    deltas = reader.deltas(rows, POLICIES, FIELDS[2:])
    report.update(guest_r128=rows, r128_change=deltas)
    report["paired_spread"]["r128"] = local.spread(deltas["paired_changes"])
