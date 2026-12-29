"""Verify RX32/R64 from completed logical reads of the admitted main."""
import re

import desktop_usb_local as local
import desktop_usb_reader as reader
import desktop_usb_work as work

TAG = "usb-groups:"
POLICIES = ("usb-work", "usb-rx32")
FIELDS = ("pid", "rx_limit", "rx_reads", "rx_bytes", "rx_max", "rx_pages",
          "r_reads", "r_bytes", "r_max", "r_pages", "fault_ns", "publish_ns")
ROW = re.compile(re.escape(TAG) + "".join(rf" {key}=({work.N})" for key in FIELDS))
PAGE = 4096


def check(row, start, activity, *, narrow, wide=False):
    """The A/B probe requires an actual full-width transfer of each class.

    This is specific to this pinned workload. It is never used for admission.
    A single-leaf fallback on allocation failure still charges every byte read.
    """
    if (type(row) is not dict or set(row) != set(FIELDS)
            or any(type(n) is not int or not 0 <= n < 1 << 64 for n in row.values())
            or type(wide) is not bool or wide and narrow
            or type(narrow) is not bool or row["rx_limit"] != (32768 if narrow else 65536)
            or type(start) is not dict or type(activity) is not dict
            or row["pid"] != start.get("pid")
            or any(type(start.get(k)) is not int or not 0 < start[k] < 1 << 64
                   for k in ("pid", "turns", "active_us"))):
        raise ValueError("invalid group fields, policy or owner")
    work.check(activity, start)
    for prefix, width in (("rx", row["rx_limit"]), ("r", 131072 if wide else 65536)):
        count, size, maximum, pages = (row[prefix + "_" + field]
                                       for field in ("reads", "bytes", "max", "pages"))
        if (not count or maximum != width or size % PAGE
                or not maximum + (count - 1) * PAGE <= size <= maximum * count
                or not count <= pages <= size // PAGE):
            raise ValueError("unconfirmed width or inconsistent committed pages")
        # Every call publishes either its complete range or exactly
        # one leaf. Extra pages in committed and fallback ranges must
        # fit disjoint requests, including one observed maximum.
        cap = maximum // PAGE - 1
        kept, lost = pages - count, size // PAGE - pages
        if (max(kept, lost) < cap
                or (kept + cap - 1) // cap + (lost + cap - 1) // cap > count):
            raise ValueError("impossible whole-group or single-leaf retry totals")
    if (row["rx_reads"] + row["r_reads"] > activity["reads"]
            or row["rx_bytes"] + row["r_bytes"] > activity["bytes"]
            or not 0 < row["publish_ns"] <= row["fault_ns"]
            or row["fault_ns"] > (start["active_us"] + start["turns"]) * 1000):
        raise ValueError("group exceeds available activity")
    return row


def read(before, after, start, activity, *, expected, narrow, wide=False):
    if (TAG in before or not after.startswith(before) or after.count(TAG) != int(expected)
            or (narrow or wide) and not expected):
        raise ValueError("missing, early or repeated USB group sample")
    if not expected:
        return None
    launch = after[len(before):]
    if not 0 <= launch.find("usb-open:") < launch.find(work.TAG) < launch.find(TAG):
        raise ValueError("group sample before accepted work")
    line, = [s for s in launch.splitlines(keepends=True) if s.startswith(TAG)]
    match = ROW.fullmatch(line.removesuffix("\n").removesuffix("\r"))
    if not line.endswith("\n") or not match:
        raise ValueError("unexpected USB group fields")
    return check(dict(zip(FIELDS, map(int, match.groups()), strict=True)), start, activity,
                 narrow=narrow, wide=wide)


def summary(rows, report, policies=POLICIES):
    change = reader.deltas(rows, policies, FIELDS[2:])
    return dict(guest_groups=rows, group_change=change,
                paired_spread=dict(host_ns=local.spread(report["paired_change_ns"]),
                                   guest_us=local.spread(report["guest_us"]["paired_changes"]),
                                   work=local.spread(report["work_change"]["paired_changes"]),
                                   groups=local.spread(change["paired_changes"])))
