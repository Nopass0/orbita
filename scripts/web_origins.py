"""Observe top-level navigation to fixed public pages without playing video."""

import json
import time

from web_timings import START, pages, timings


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


def diagnostics(log):
    """Report only aggregate counters and numeric states from this navigation."""
    calls = timings(log)
    rows = list(pages(log, None))
    result = dict(requests=len(calls),
                  replies=sum("status" in item for item in calls.values()),
                  errors=sum("error" in item for item in calls.values()),
                  cycles=log.count("gui stats updates_per_s="))
    if rows:
        result["page_sample"] = rows[-1]
    return result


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
        name = host.split(".")[1]
        if handset:
            handset.settle(2)
            handset.frame(f"online-{name}")
        else:
            capture(name)
        report["sample"] = diagnostics(serial.read_text(errors="replace")[len(before):])
        # No arbitrary guest errors, paths, headers, keys or response bodies.
        print("BROWSER_ONLINE_ORIGIN", json.dumps(report, sort_keys=True), flush=True)
        (out / "origins.json").write_text(json.dumps(reports, indent=2) + "\n")
    if not all(r["result"] == "html" for r in reports):
        raise RuntimeError("not all origins returned HTML, see origins.json")
    print("BROWSER_ONLINE_ORIGINS_HTML_PASS", flush=True)
