"""Bounded, numeric exit observations for the active original desktop program."""
import re

import desktop_failure as detail

TAG = "usb-child-"


def _pattern(name, fields):
    return re.compile(TAG + name + ":" + "".join(
        rf" {key}=(?P<{key}>0|[1-9][0-9]{{0,9}})" for key in fields.split()))


EXIT = _pattern("exit", "pid seq exec kept code signal threads")
SUMMARY = _pattern("summary", "pid children threads overflow")


PROTECTION = (None, "writable_code", "no_exec", "shared_ceiling", "read_only", "filter")


def jitless(before, after, job, requested):
    """Confirm what the launcher passed, without assuming which flags the browser honored."""
    tag = "usb-jitless:"
    if (tag in before or not after.startswith(before) or type(requested) is not bool
            or type(job.get("pid")) is not int or not 0 < job["pid"] < 1 << 32 or "mount_ms" not in job):
        raise ValueError("invalid browser mode owner")
    lines = [line for line in after[len(before):].splitlines(keepends=True) if tag in line]
    if requested:
        expected = f"{tag} pid={job['pid']}"
        if len(lines) != 1 or lines[0] not in (expected+"\n", expected+"\r\n"):
            raise ValueError("missing or inconsistent browser comparison mode")
    elif lines:
        raise ValueError("unexpected browser comparison mode")
    return requested


def widget(before, after, job, requested):
    """Verify a single payload receipt. Absence does not imply a module load."""
    tag = "usb-widget:"
    if (tag in before or not after.startswith(before) or type(requested) is not bool):
        raise ValueError("invalid browser module session")
    rows = [line for line in after[len(before):].splitlines(keepends=True) if tag in line]
    if not rows:
        return None
    if (not requested or len(rows) != 1 or "mount_ms" not in job
            or type(job.get("pid")) is not int or not 0 < job["pid"] < 1 << 32):
        raise ValueError("unknown browser module owner")
    for result in (0, 1):
        expected = f"{tag} pid={job['pid']} verified={result}"
        if rows[0] in (expected+"\n", expected+"\r\n"):
            return bool(result)
    raise ValueError("bad browser module receipt")


def _fault(line, job):
    """A presented window has already connected and committed a buffer."""
    parts = line.split(" ")
    if (len(line) > 640 or len(parts) not in (7, 8, 10, 11) or parts[0] != "usb-child-fault:"
            or type(job.get("pid")) is not int or not 0 < job["pid"] < 1 << 32
            or "mount_ms" not in job or parts[1] != f"pid={job['pid']}"
            or not parts[2].startswith("fault=")):
        raise ValueError("invalid first child fault")
    fault = detail.event(parts[2][6:], "child_fault", {"clients": True, "commits": True}, details=True)
    if not fault:
        raise ValueError("missing first child fault")
    detail.child_rows(parts[3:5], fault)
    if len(parts) in (8, 11):
        code = parts.pop(5)
        if not re.fullmatch(r"cp=[0-5]", code):
            raise ValueError("bad memory protection code")
        why = PROTECTION[int(code[-1])]
        if why is not None:
            matching = [i for i, row in enumerate(fault["errors"]) if row[1:3] == [10, 13]]
            if not matching:
                raise ValueError("missing child mprotect error")
            fault["protection"] = {"error_index": matching[-1], "reason": why}
    detail.add_child("usb-child: " + " ".join([parts[1], *parts[5:]]),
                     {"pid": job["pid"], "failure": {"child_fault": fault}})
    return fault


def read(before, after, job):
    """Return only counters for this owner. Absence is not a zero-exit assertion."""
    if not after.startswith(before) or TAG in before:
        raise ValueError("stale desktop exit history")
    exits, summaries = [], []
    fault = None
    total = threads = 0
    for line in after[len(before):].splitlines(keepends=True):
        if TAG not in line:
            continue
        if not line.endswith("\n"):
            raise ValueError("incomplete child receipt")
        row = line.removesuffix("\n").removesuffix("\r")
        if row.startswith("usb-child-fault:"):
            if (fault is not None or not exits
                    or len(exits) < 32 and not any(item["signal"] == 11 for item in exits)):
                raise ValueError("unmatched child fault")
            fault = _fault(row, job)
            continue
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
    data = {"exits": exits, "summaries": summaries}
    if fault is not None:
        data["first_fault"] = fault
    return data
