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


SCRIPT = re.compile(r"web-online: scripts (\d+) (\d+) (published|failed) (\d+)")
VIDEO = re.compile(r"web-online: video (\d+) (\d+) (\d+) (\d+) (\d+)")


PAGE = re.compile(
    r"web-online: page (\d+) (\d+) (document|network|busy|idle|entropy|capacity|timeout|message|engine)"
    r" (\d+) (\d+) (\d+) (\d+) (\d+) (\d+) (\d+) (\d+)(?=\s|$)")


def pages(log, start):
    keys = ("nodes", "boxes", "sheets", "requests", "reserved", "failures", "imports", "errors")
    for match in PAGE.finditer(log):
        stamp, document, state, *values = match.groups()
        row = dict(zip(keys, map(int, values)), document=int(document), state=state)
        if start is not None and int(stamp) >= start:
            row["since_request_ms"] = (int(stamp) - start) / 1000
        yield row


def presentation(log, start):
    """Sampled frame submissions measured only on the guest clock.

    The first picture may be a paused poster. Estimate the rate between
    the first *moving* frame and the last sampled frame. Never include the
    time a user took to press Play, or combine different loads/seeks.
    """
    videos, scripts = {}, []
    for line in log.splitlines():
        if m := SCRIPT.search(line):
            when, doc, status, errors = m.groups()
            entry = dict(document=int(doc), status=status, errors=int(errors))
            if start is not None and int(when) >= start:
                entry["since_request_ms"] = (int(when) - start) / 1000
            scripts.append(entry)
        if m := VIDEO.search(line):
            when, scope, frames, pts, dropped = map(int, m.groups())
            if frames == 0:
                continue
            samples = videos.setdefault(scope, [])
            if samples:
                prev = samples[-1]
                if frames <= prev[1] or pts < prev[2] or when < prev[0] or dropped < prev[3]:
                    samples.clear()
            samples.append((when, frames, pts, dropped))
    output = []
    for samples in videos.values():
        first, last = samples[0], samples[-1]
        item = dict(samples=len(samples), submitted=last[1], pts_us=last[2], skipped=last[3])
        if start is not None and first[1] == 1 and first[0] >= start:
            item["first_submission_ms"] = (first[0] - start) / 1000
        moving = next((s for s in samples if s[2] > first[2]), None)
        if moving and last[0] > moving[0] and last[2] > moving[2]:
            item["sample_fps"] = round(1_000_000 * (last[1] - moving[1])
                                       / (last[0] - moving[0]), 2)
            item["media_elapsed_ms"] = (last[2] - moving[2]) / 1000
        output.append(item)
    return dict(pages=list(pages(log, start)), scripts=scripts, videos=output)


SCRIPT_MIMES = frozenset({
    "application/javascript", "text/javascript", "application/ecmascript", "text/ecmascript",
    "application/x-javascript", "application/x-ecmascript", "text/x-javascript",
    "text/x-ecmascript", "text/jscript", "text/livescript",
    *(f"text/javascript1.{i}" for i in range(6)),
})


def overlap(good, begin="start_us"):
    """Half-open guest intervals. Exclude cache hits, errors, and decode time."""
    events = []
    for row in good:
        a, b = row.get(begin), row.get("transfer_us")
        if a is None or b is None or b <= a or a < row.get("start_us", a):
            continue
        mime = row.get("mime", "").split(";", 1)[0].strip().lower()
        css = int(mime == "text/css")
        js = int(mime in SCRIPT_MIMES)
        events.extend(((a, 1, css, js), (b, -1, -css, -js)))
    active = peak = styles = scripts = busy = parallel = mixed = last = 0
    for time, count, css, js in sorted(events):
        span = time - last
        if active:
            busy += span
        if active >= 2:
            parallel += span
        if styles and scripts:
            mixed += span
        active += count
        styles += css
        scripts += js
        peak = max(peak, active)
        last = time
    return dict(samples=len(events)//2, peak=peak, busy_ms=busy/1000,
                parallel_ms=parallel/1000, css_js_ms=mixed/1000)


SCRIPT_PHASES = ("instantiate", "bootstrap", "document", "classic",
                 "module", "ready", "flush", "decode")
SCRIPT_COST = re.compile(r"web-online: js-cost (\d+)((?: \d+){16})(?=\r?$)", re.M)


def script_profiles(log):
    """Report time on the worker separately from scheduling and network waits."""
    results = []
    for document, samples in SCRIPT_COST.findall(log):
        values = [int(x) for x in samples.split()]
        split = len(SCRIPT_PHASES)
        calls, costs = values[:split], values[split:]
        folded = {label: dict(calls=count, worker_ms=us/1000)
                  for label, count, us in zip(SCRIPT_PHASES, calls, costs)}
        results.append(dict(document=int(document), worker_ms=sum(costs)/1000, phases=folded))
    return results


def summary(log):
    rows = timings(log)
    good = [r for r in rows.values() if 200 <= r.get("status", 0) < 300 and "error" not in r]
    failed = sum("error" in r or r.get("status", 0) >= 400 for r in rows.values())
    return {
        "observed": len(rows),
        "script_costs": script_profiles(log),
        "success": len(good),
        "failed": failed,
        "unclassified": len(rows) - len(good) - failed,
        "received_bytes": sum(r.get("transfer_bytes", 0) for r in rows.values()),
        "delivered_bytes": sum(r["bytes"] for r in good),
        "requests": rows,
        "in_flight": overlap(good),
        "receiving_body": overlap(good, "first_body_us"),
        **presentation(log, min((r["start_us"] for r in rows.values()
                                 if "start_us" in r), default=None)),
    }
