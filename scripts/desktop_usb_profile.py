"""Validate deferred numeric USB launch counters, separate from host capture times."""
import re

TAG = "usb-open:"
BREAKDOWN = ("transfer_us", "reader_us", "archive_us", "system_us", "job_us", "queue_us",
             "recheck_us", "open_us", "active_us", "gap_us", "snapshot_us")
DURATIONS = (*BREAKDOWN, "accepted_us", "handoff_us", "submitted_us")
FIELDS = ("pid", "kind", "system_bytes", *BREAKDOWN[:8], "turns", *BREAKDOWN[8:],
          "accepted_us", "frame", "handoff_us", "submitted_us")
ROW = re.compile(re.escape(TAG) + "".join(rf" {key}=(0|[1-9][0-9]{{0,19}})" for key in FIELDS))


def check(row, pid, kind, size):
    """Each field has one exact owner and unit. Reject aliases and hidden costs."""
    if (type(row) is not dict or set(row) != set(FIELDS)
            or any(type(n) is not int or not 0 <= n < 1 << 64 for n in row.values())
            or type(pid) is not int or not 1 <= pid < 1 << 32
            or (row["pid"], row["kind"], row["system_bytes"]) != (pid, kind, size)
            or type(kind) is not int or kind not in (0, 1, 2)
            or type(size) is not int or not size
            or not row["frame"] or not row["turns"]
            or (kind == 0 and (row["archive_us"] or not row["transfer_us"]))
            or (kind in (1, 2) and (row["transfer_us"] or not row["archive_us"]))
            or any(not row[k] for k in ("reader_us", "system_us", "open_us", "active_us"))
            or sum(row[k] for k in BREAKDOWN) != row["accepted_us"]
            or row["accepted_us"] + row["handoff_us"] != row["submitted_us"]):
        raise ValueError("inconsistent USB startup measurement")
    return row


def read(before, running, pid, kind, size, *, expected, final=None):
    """Require exact placement in the observed session, including after close."""
    if final is None:
        final = running
    if (TAG in before or not running.startswith(before) or not final.startswith(running)
            or final.count(TAG) != int(expected) or running.count(TAG) != int(expected)):
        raise ValueError("missing, early, late or repeated USB startup measurement")
    if not expected:
        return None
    # The release lifecycle separately checks the one window and job.
    marks = [line for line in running[len(before):].splitlines()
             if line.startswith(("desktop: native window opened wayland ", TAG))]
    if len(marks) != 2 or not re.fullmatch(
            rf"desktop: native window opened wayland pid={pid} mount_ms=[0-9]+", marks[0]):
        raise ValueError("USB startup must follow the observed native window")
    match = ROW.fullmatch(marks[1])
    if not match or not running.endswith(("\n", "\r")) and running.endswith(marks[1]):
        raise ValueError("invalid or truncated USB startup measurement")
    return check(dict(zip(FIELDS, map(int, match.groups()), strict=True)), pid, kind, size)
