"""Observe top-level navigation to fixed public pages without playing video."""

import json
import re
import time

from web_timings import REPLY, SCRIPT_MIMES, START, overlap, presentation, script_profiles, timings


HOSTS = ("www.youtube.com", "www.twitch.tv")
# A short spoken clip and a public space agency's channel. The network
# check never chooses a stream, controls playback or signs in.
WATCH = ("/watch?v=jNQXAC9IVRw", "/nasa")


def plan(site, watch):
    """Keep the default transition test. A cold run opens exactly one fixed URL."""
    sites = ("youtube", "twitch")
    indices = range(len(sites)) if site == "both" else (sites.index(site),)
    return [(HOSTS[i], WATCH[i] if watch else "/", ("watch", "channel")[i] if watch else "home")
            for i in indices]


def response_kind(mime):
    # These are fixed labels, never arbitrary header values. Separate legacy
    # MIME spellings to measure the impact of new JavaScript support.
    kind = mime.split(";", 1)[0].strip().lower()
    if kind in ("text/javascript", "application/javascript",
                "application/ecmascript", "text/ecmascript"):
        return "js"
    if kind in SCRIPT_MIMES:
        return "legacy_js"
    if kind in ("application/vnd.apple.mpegurl", "application/x-mpegurl", "audio/mpegurl"):
        return "hls"
    if kind == "application/dash+xml":
        return "dash"
    if kind.startswith(("audio/", "video/")):
        return "media"
    if kind.startswith("image/"):
        return "image"
    return {"text/css": "css", "text/plain": "text", "text/html": "html",
            "application/octet-stream": "octets", "application/json": "json",
            "application/wasm": "wasm", "": "empty"}.get(kind, "other")


def response_counts(calls):
    """Only aggregate numeric data from completed responses, including HTTP errors."""
    groups = {}
    for item in calls.values():
        if "status" not in item:
            continue
        group = response_kind(item.get("mime", ""))
        counts = groups.setdefault(group, dict(count=0, bytes=0, largest=0, over_512k=0,
                                               over_2m=0, over_4m=0, statuses={}))
        status = item["status"]
        code = str(status) if 100 <= status <= 599 or status == 0 else "invalid"
        size = item["bytes"]
        counts["count"] += 1
        counts["bytes"] += size
        counts["largest"] = max(size, counts["largest"])
        counts["over_512k"] += int(size > 512 * 1024)
        counts["over_2m"] += int(size > 2 * 1024 * 1024)
        counts["over_4m"] += int(size > 4 * 1024 * 1024)
        counts["statuses"][code] = counts["statuses"].get(code, 0) + 1
    return groups


ASSET_FIELDS = ("loaded_js", "single_js_limit", "total_js_limit", "css_limit",
                "mime", "encoding", "integrity", "policy", "transport", "http",
                "total_limit", "images", "other", "js_bytes", "css_bytes", "asset_bytes")
ASSETS = re.compile(r"web-online: assets (\d+)((?: \d+){16})(?=\r?$)", re.M)


def diagnostics(log, navigation=None):
    """Report only aggregate counters and numeric states from this navigation."""
    calls = timings(log)
    start = calls.get(navigation, {}).get("start_us")
    if navigation is not None:
        marker = next((m for m in REPLY.finditer(log) if int(m[1]) == navigation), None)
        if marker:
            log = log[marker.end():]
    # The snapshot is taken after page transfer. It can contain a poster or
    # preview. Even moving samples cannot prove that a given title played.
    view = presentation(log, start)
    rows = view["pages"]
    result = dict(requests=len(calls),
                  replies=sum("status" in item for item in calls.values()),
                  errors=sum("error" in item for item in calls.values()),
                  cycles=log.count("gui stats updates_per_s="))
    completed = [item for item in calls.values() if 200 <= item.get("status", 0) < 300]
    result["overlap"] = overlap(completed)
    result["body_overlap"] = overlap(completed, "first_body_us")
    result["videos"] = view["videos"][:8]
    if view["scripts"]:
        result["script_sample"] = view["scripts"][-1]
    if groups := response_counts(calls):
        result["responses"] = groups
    if profiles := script_profiles(log):
        result["script_cost"] = profiles[-1]
    if rows:
        for row in reversed(rows):
            if row["state"] == "document" and row["document"] == rows[-1]["document"]:
                result["document_sample"] = row
                break
        result["page_sample"] = rows[-1]
        for doc, data in reversed(ASSETS.findall(log)):
            if int(doc) == rows[-1]["document"]:
                result["assets"] = dict(zip(ASSET_FIELDS, map(int, data.split())))
                break
    return result


def settlement(report, sample):
    """Completion of the first JS batch, independently of transfer status.

    A numeric document snapshot may precede script publication. Never treat
    receipt of a 2xx, stylesheet or empty initial DOM as a successful script.
    """
    if report["result"] != "html":
        return "not_html"
    page = sample.get("page_sample")
    script = sample.get("script_sample")
    doc = sample.get("document_sample")
    if not page or (doc and page["document"] != doc["document"]):
        return None
    if page["state"] in {"timeout", "capacity", "message", "engine", "entropy"}:
        return "document_failed"
    if not script or page["document"] != script["document"] or page["state"] == "document":
        return None
    if script["status"] == "failed":
        return "script_failed"
    if script["errors"] or page["errors"]:
        return "published_with_errors"
    return "published"


def wait_for_sample(serial, offset, report, seconds):
    # The previous navigation's JS may have still been active during address
    # entry. Only use rows logged after this top-level HTML response.
    started = time.monotonic()
    while True:
        whole = serial.read_text(errors="replace")
        if "PANIC:" in whole or "Exception Type" in whole or whole.count("UEFI entry reached") != 1:
            raise RuntimeError("guest stopped during document observation")
        sample = diagnostics(whole[offset:], report.get("ticket"))
        status = settlement(report, sample)
        elapsed = time.monotonic() - started
        if status or elapsed >= seconds:
            report["sample"] = sample
            report["settle"] = {
                "status": status or ("timeout" if seconds else "not_requested"),
                "limit_s": seconds,
                "observed_ms": round(elapsed * 1000, 2),
            }
            return
        time.sleep(min(.12, seconds - elapsed))


def address_keys(host, path):
    keys = {".": ("dot",), "/": ("slash",), ":": ("shift", "semicolon"),
            "?": ("shift", "slash"), "=": ("equal",)}
    for c in f"https://{host}{path}":
        yield ("shift", c.lower()) if c.isupper() else keys.get(c, (c,))


def observe(log, host, previous, since, sent, now):
    """Track only the first request to this host after the address was submitted."""
    ticket = next((int(n) for n, origin in START.findall(log)
                   if origin == host and int(n) not in previous), None)
    if ticket is None:
        return since, None
    row = timings(log)[ticket]
    if since is None:
        since = now
    result = dict(ticket=ticket, origin=host, submit_ms=round((now - sent) * 1000, 2),
                  observed_ms=round((now - since) * 1000, 2) if now > since else None)
    if "error" in row:
        # Only this specific diagnostic maps to a CONNECT 403 from the transport.
        if row["error"] == "Прокси запретил соединение с сайтом":
            result.update(result="proxy_denied", connect_status=403)
        else:
            result["result"] = "network_error"
    elif "status" in row:
        status = row["status"]
        valid = (200 <= status < 300 and row["bytes"] > 0 and
                 row.get("mime", "").split(";", 1)[0] in ("text/html", "application/xhtml+xml"))
        result.update(result="html" if valid else "http_response",
                      status=status, bytes=row["bytes"])
        if "end_to_end_ms" in row:
            result["guest_transfer_ms"] = row["end_to_end_ms"]
    else:
        return since, None
    return since, result


def probe(qmp, out, root, verifier, args, open_browser):
    from gui_fixture import actions, gui
    serial = root / "serial.log"
    key, handset = open_browser(qmp, out, root, verifier, args.phone)
    _, _, capture, _ = actions(qmp, out, root, verifier, "online")
    reports = []
    for i, (host, path, page) in enumerate(plan(args.origin_site, args.watch_pages)):
        if i:
            key("ctrl", "l")
            gui["wait_for_gui_cycles"](serial, 1)
        for pos, codes in enumerate(address_keys(host, path), 1):
            key(*codes)
            # A busy guest may consume fewer than six characters per second.
            # Pace the second navigation against guest cycles, not host time.
            if i and pos % 6 == 0:
                gui["wait_for_gui_cycles"](serial, 1)
        gui["wait_for_gui_cycles"](serial, 1)
        before = serial.read_text(errors="replace")
        previous = set(timings(before))
        sent = time.monotonic()
        qmp.call("send-key", keys=[dict(type="qcode", data="ret")], **{"hold-time": 55})
        since = None
        while True:
            log = serial.read_text(errors="replace")
            if "PANIC:" in log or "Exception Type" in log or log.count("UEFI entry reached") != 1:
                raise RuntimeError("guest stopped during origin check")
            now = time.monotonic()
            since, report = observe(log, host, previous, since, sent, now)
            if report:
                break
            if now - sent > args.seconds:
                report = dict(origin=host, result="timeout" if since else "not_submitted",
                              submit_ms=round((now - sent) * 1000, 2))
                break
            time.sleep(.01)
        report.update(page=page, opened_after_navigation=bool(i))
        reports.append(report)
        # Keep the transfer result even if the compositor stalls on the page.
        (out / "origins.json").write_text(json.dumps(reports, indent=2) + "\n")
        if args.settle_seconds:
            wait_for_sample(serial, len(before), report, args.settle_seconds)
            (out / "origins.json").write_text(json.dumps(reports, indent=2) + "\n")
        name = host.split(".")[1]
        if handset:
            handset.settle(2)
            handset.frame(f"online-{name}")
        else:
            capture(name)
        if not args.settle_seconds:
            wait_for_sample(serial, len(before), report, 0)
        # No arbitrary guest errors, paths, headers, keys or response bodies.
        print("BROWSER_ONLINE_ORIGIN", json.dumps(report, sort_keys=True), flush=True)
        (out / "origins.json").write_text(json.dumps(reports, indent=2) + "\n")
    if not all(r["result"] == "html" for r in reports):
        raise RuntimeError("not all origins returned HTML, see origins.json")
    print("BROWSER_ONLINE_ORIGINS_HTML_PASS", flush=True)
