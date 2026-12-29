"""Bounded, numeric exit observations for the active original desktop program."""
import re

TAG = "usb-child-"


def _pattern(name, fields):
    return re.compile(TAG + name + ":" + "".join(
        rf" {key}=(?P<{key}>0|[1-9][0-9]{{0,9}})" for key in fields.split()))


EXIT = _pattern("exit", "pid seq exec kept code signal threads")
SUMMARY = _pattern("summary", "pid children threads overflow")


def read(before, after, job):
    """Return only counters for this owner. Absence is not a zero-exit assertion."""
    if not after.startswith(before) or TAG in before:
        raise ValueError("stale desktop exit history")
    exits, summaries = [], []
    total = threads = 0
    for line in after[len(before):].splitlines(keepends=True):
        if TAG not in line:
            continue
        if not line.endswith("\n"):
            raise ValueError("incomplete child receipt")
        row = line.removesuffix("\n").removesuffix("\r")
        match = EXIT.fullmatch(row) or SUMMARY.fullmatch(row)
        if not match:
            raise ValueError("malformed child receipt")
        data = {key: int(raw) for key, raw in match.groupdict().items()}
        if (max(data.values()) >= 1 << 32 or data["pid"] == 0
                or type(job.get("pid")) is not int or data["pid"] != job["pid"]
                or "mount_ms" not in job or data["threads"] < threads):
            raise ValueError("invalid desktop owner or decreasing thread count")
        threads = data["threads"]
        if match.re is EXIT:
            if (len(exits) >= 32 or data["seq"] != len(exits)+1
                    or data["exec"] > 1 or data["kept"] > 1 or data["code"] > 255
                    or data["signal"] > 64 or data["signal"] and data["code"]):
                raise ValueError("inconsistent child exit")
            exits.append(data)
        else:
            count = data["children"]
            if (len(summaries) >= 16 or count < total or min(32, count) != len(exits)
                    or data["overflow"] != int(count > 32)
                    or summaries and data == summaries[-1]):
                raise ValueError("inconsistent child summary")
            summaries.append(data)
            total = count
    if not (exits or summaries):
        return None
    # Individual rows are immediate. A summary is rate limited, so the
    # newest rows may be newer than the last reported total.
    return {"exits": exits, "summaries": summaries}
