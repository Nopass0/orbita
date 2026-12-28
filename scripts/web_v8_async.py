"""Keep one parser script in flight until a real click reaches the local site."""
from http.server import BaseHTTPRequestHandler
import time

from web_v8 import BASE, direct_evidence

ROUTE = "/async"
SLOW = "/slow.js"
SCRIPTS = ("/classic.js", "/defer.js", SLOW)
RECEIPTS = ["/interactive", "/ready", "/unlock", "/complete", "/saved"]
PADDING = 160


def sources(site):
    js = "text/javascript; charset=utf-8"
    return {
        ROUTE: ("text/html; charset=utf-8", (site / "async.html").read_bytes()),
        "/classic.js": (js, (site / "async.js").read_bytes()),
        "/defer.js": (js, b"window.deferred();"),
        SLOW: (js, b" " * PADDING + b"window.forecast([5,7,10,13,16,17,15,11,8,7,6,5]);"),
        "/interactive": ("application/json", b"[4,6,5,7,8,11,9,6,5,8,7,6]"),
        **{path: ("text/plain", b"ok") for path in RECEIPTS[1:]},
    }


class AsyncSite(BaseHTTPRequestHandler):
    def parse_request(self):
        if not super().parse_request():
            return False
        if (self.command != "GET" or self.headers.get_all("Host") != [BASE.removeprefix("http://")]
                or "Cookie" in self.headers or "Authorization" in self.headers):
            self.server.seen.append("rejected request")
            self.send_error(400)
            return False
        return True

    def do_GET(self):
        server = self.server
        server.v8_times.setdefault(self.path, time.monotonic_ns())
        server.seen.append(self.path)
        if self.path not in server.sources:
            return self.send_error(404)
        mime, body = server.sources[self.path]
        self.send_response(200)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        if self.path == SLOW:
            # The guest expires idle HTTP streams after 15 s. Drip harmless
            # leading spaces across cold TCG starts, never the executable tail.
            for offset in range(1, PADDING + 1):
                self.wfile.write(b" ")
                if server.unlocked.wait(2):
                    server.released = time.monotonic_ns()
                    body = body[offset:]
                    break
            else:
                return  # Truncated response, never a time-based success.
        self.wfile.write(body)
        if self.path == "/unlock":
            server.unlocked.set()


def evidence(log, seen, arrivals, click, released, save):
    direct_evidence(log, 1)
    if (seen[:1] != [ROUTE] or sorted(seen[1:4]) != sorted(SCRIPTS)
            or seen[4:] != RECEIPTS):
        raise RuntimeError(f"unexpected async page requests {seen!r}")
    start = arrivals[ROUTE]
    dom, ready, unlock, load, saved = (arrivals[path] for path in RECEIPTS)
    if (not all(start <= arrivals[path] <= dom for path in SCRIPTS)
            or not dom <= ready <= click <= unlock <= released <= load <= save <= saved):
        raise RuntimeError("expected fetch and a click before async completion, then a second click")
    return tuple(ns / 1e6 for ns in (dom - start, ready - start, unlock - click,
                                     load - released, saved - save))


def check(tap, server, command, capture, serial, base, wait_for, center, area):
    if base != BASE:
        raise RuntimeError("the async test requires the fixed local V8 origin")
    command(base + ROUTE)
    wait_for(server, "/ready", serial, timeout=180)
    before = capture("v8-async-interactive")
    blue, green, violet = (37, 79, 215), (9, 120, 97), (99, 62, 185)
    area(before, blue, 4500)
    target = center(before, blue, covered=True)
    direct_evidence(serial.read_text(errors="replace"), 1)
    if SLOW not in server.seen or server.unlocked.is_set():
        raise RuntimeError("expected a pending async download at the first click")
    click = time.monotonic_ns()
    tap(*target)
    wait_for(server, "/complete", serial)
    after = capture("v8-async-complete")
    area(after, green, 4500)
    target = center(after, green, covered=True)
    save = time.monotonic_ns()
    tap(*target)
    wait_for(server, "/saved", serial)
    area(capture("v8-async-saved"), violet, 4500)
    dom, ready, unlock, load, saved = evidence(
        serial.read_text(errors="replace"), server.seen, server.v8_times, click, server.released, save)
    print(f"BROWSER_V8_ASYNC_MS request_to_dom_fetch={dom:.3f} request_to_ready={ready:.3f} "
          f"click_to_unlock={unlock:.3f} release_to_load={load:.3f} click_to_saved={saved:.3f}",
          flush=True)
    print("BROWSER_V8_ASYNC_PASS direct ORBIMG, classic, defer, DOMContentLoaded, "
          "interactive fetch and click, async, script load, window load, complete click", flush=True)
