"""Summarize instrumented Orbita guest requests without copying private URLs."""
import re

REPLY = re.compile(r"web-online: done (\d+) (\d+) (\d+) ([a-z0-9.-]+) ([^ \r\n]*)")
CLOCK = re.compile(r"web-online: timing (\d+) (start|redirect|first_body|transfer|decoded) (\d+) (\d+)")
START = re.compile(r"web-online: start (\d+) ([a-z0-9.-]+)")
FAIL = re.compile(r"web-online: error (\d+) ([^\r\n]*)")


def timings(log):
    """Use guest-clock deltas only. Cached bodies have no network finish."""
    rows = {}
    for line in log.splitlines():
        if match := CLOCK.search(line):
            ticket, phase, time, size = match.groups()
            entry = rows.setdefault(int(ticket), {})
            if phase == "redirect":
                entry["redirects"] = entry.get("redirects", 0) + 1
                # Transfer size belongs to the final response. Duration still
                # includes the cost of all hops taken by the initial request.
                for key in ("first_body_us", "transfer_us", "transfer_bytes", "decoded_us"):
                    entry.pop(key, None)
                continue
            if phase + "_us" in entry:
                continue
            entry[phase + "_us"] = int(time)
            if phase == "transfer":
                entry["transfer_bytes"] = int(size)
        elif match := START.search(line):
            ticket, host = match.groups()
            rows.setdefault(int(ticket), {})["origin"] = host
        elif match := REPLY.search(line):
            ticket, status, size, name, mime = match.groups()
            rows.setdefault(int(ticket), {}).update(status=int(status), bytes=int(size),
                                                    origin=name, mime=mime)
        elif match := FAIL.search(line):
            ticket, error = match.groups()
            rows.setdefault(int(ticket), {})["error"] = error
    for item in rows.values():
        start = item.get("start_us")
        if start is None:
            continue
        end = item.get("transfer_us")
        first = item.get("first_body_us")
        if first is not None and first >= start and (end is None or first <= end):
            item["first_body_ms"] = (first - start) / 1000
        if end is not None and end > start:
            size = item["transfer_bytes"]
            item["end_to_end_ms"] = (end - start) / 1000
            if size >= 65536 and 200 <= item.get("status", 0) < 300 and "error" not in item:
                item["effective_mbit_s"] = round(8 * size / (end - start), 3)
            if first is not None and start <= first < end:
                item["body_span_ms"] = (end - first) / 1000
            done = item.get("decoded_us")
            if done is not None and done >= end:
                item["decode_ms"] = (done - end) / 1000
                item["ready_ms"] = (done - start) / 1000
    return rows


def summary(log):
    rows = timings(log)
    good = [r for r in rows.values() if 200 <= r.get("status", 0) < 300 and "error" not in r]
    failed = sum("error" in r or r.get("status", 0) >= 400 for r in rows.values())
    return {
        "observed": len(rows),
        "success": len(good),
        "failed": failed,
        "unclassified": len(rows) - len(good) - failed,
        "received_bytes": sum(r.get("transfer_bytes", 0) for r in rows.values()),
        "delivered_bytes": sum(r["bytes"] for r in good),
        "requests": rows,
    }
