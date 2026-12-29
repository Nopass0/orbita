"""Strict numeric validation of the optional, stopped-owner USB first-touch survey."""

from statistics import median
import re

import desktop_usb_work as work

TAG = "usb-touch:"
CLASSES = ("rx", "r")
USAGE = ("faults", "pages", "inspected", "anchors", "neighbors", "accessed")
FIELDS = ("pid", "probe_us", *(f"{prefix}_{key}" for prefix in CLASSES for key in USAGE),
          "fetches", "fault_ns", "publish_ns", "full64", "windows8", "windows16", "windows32",
          "pair128", "quad256",
          "ordered128", "ordered256", "compared", "same_page", "same_pc")
ROW = re.compile(re.escape(TAG) + "".join(rf" {key}=({work.N})" for key in FIELDS))


def check(row, start, activity):
    """Check grouped publications against the authenticated source reads.

    Device wait and publication are nested in total fault time. The PTE
    observation itself happens after acceptance, inside handoff_us.
    """
    if (type(row) is not dict or set(row) != set(FIELDS)
            or any(type(v) is not int or not 0 <= v < 1 << 64 for v in row.values())
            or type(start) is not dict or type(activity) is not dict
            or any(type(start.get(k)) is not int or not 0 <= start[k] < 1 << 64
                   for k in ("pid", "handoff_us", "accepted_us"))
            or not 1 <= row["pid"] < 1 << 32
            or row["pid"] != start.get("pid") or row["pid"] != activity.get("pid")
            or row["probe_us"] > start["handoff_us"]):
        raise ValueError("invalid USB touch sample or owner")
    work.check(activity, start)
    faults = pages = groups = neighbors = 0
    for name in CLASSES:
        n, leaves, seen, first, extra, used = (row[f"{name}_{k}"] for k in USAGE)
        # Each unobserved group contributes at least one and at most 16
        # published leaves, even after a partial inspection or exec.
        if not (first <= seen <= n and used <= extra <= 15 * seen
                and n + extra <= leaves <= seen + extra + 16 * (n - seen)):
            raise ValueError("impossible primary page usage")
        faults += n
        pages += leaves
        groups += seen
        neighbors += extra
    if (not row["rx_anchors"] or not row["fetches"] or row["fetches"] > row["rx_faults"]
            or not neighbors or groups > 8192
            or not 0 < row["publish_ns"] <= row["fault_ns"] <= (start["accepted_us"] + 1) * 1000
            or faults > activity["reads"] or 4096 * pages > activity["bytes"]
            or row["full64"] * 15 > neighbors
            or not row["ordered128"] <= row["pair128"] <= row["full64"] // 2
            or not row["ordered256"] <= row["quad256"] <= row["full64"] // 4
            or 2 * row["quad256"] > row["pair128"]
            or 2 * row["ordered256"] > row["ordered128"]
            or not row["same_pc"] <= row["same_page"] <= row["compared"]
            or row["compared"] > sum(activity["samples"].values())):
        raise ValueError("inconsistent first-touch activity")
    full = row["full64"]
    # No partial group can account for more observed neighbors than it has.
    used = row["rx_accessed"] + row["r_accessed"]
    minimum = full + max(0, used - (neighbors - 15 * full))
    if (not full <= row["windows32"] <= 2 * full
            or not row["windows32"] <= row["windows16"] <= 2 * row["windows32"]
            or not row["windows16"] <= row["windows8"] <= 2 * row["windows16"]
            or row["windows8"] > full + used or 2 * row["windows8"] < minimum):
        raise ValueError("impossible smaller USB window counts")
    return row


def read(before, after, start, activity, *, expected):
    if TAG in before or not after.startswith(before) or after.count(TAG) != int(expected):
        raise ValueError("missing, early or repeated touch sample")
    if not expected:
        return None
    launch = after[len(before):]
    if not 0 <= launch.find("usb-open:") < launch.find(work.TAG) < launch.find(TAG):
        raise ValueError("touch sample before accepted work")
    line, = [s for s in launch.splitlines(keepends=True) if s.startswith(TAG)]
    match = ROW.fullmatch(line.removesuffix("\n").removesuffix("\r"))
    if not line.endswith("\n") or not match:
        raise ValueError("unexpected USB touch fields")
    return check(dict(zip(FIELDS, map(int, match.groups()), strict=True)), start, activity)


def summary(rows):
    """Only non-empty survey counts get ratios. No predicted timing gains."""
    def ratio(used, available):
        return round(used / available, 5) if available else None

    def coverage(row):
        out = {}
        for prefix in CLASSES:
            for metric, used, total in (("coverage", "inspected", "faults"),
                                        ("neighbor_accessed", "accessed", "neighbors")):
                out[f"{prefix}_{metric}"] = ratio(row[f"{prefix}_{used}"], row[f"{prefix}_{total}"])
        for width in (128, 256):
            for kind in ("ordered", "pair" if width == 128 else "quad"):
                out[f"{kind}{width}"] = ratio(row[f"{kind}{width}"] * (width // 64), row["full64"])
        out["same_pc"] = ratio(row["same_pc"], row["compared"])
        return out

    def smaller(row):
        # Logical payload only. Do not extrapolate a device cost or include
        # unobserved/partial groups. A missing population has no estimate.
        full = row["full64"]
        if not full:
            return None
        report = {}
        for kib in (8, 16, 32):
            count = row[f"windows{kib}"]
            report[str(kib)] = {"groups": count, "extra_groups": count - full,
                                "bytes": count * kib * 1024,
                                "saved_bytes": (64 * full - count * kib) * 1024}
        return report

    return {"smaller_windows_kib": [smaller(row) for row in rows],
            "guest_touch": rows, "touch_fractions": [coverage(row) for row in rows],
            "touch_median": {k: median(row[k] for row in rows) for k in FIELDS[1:]}}
