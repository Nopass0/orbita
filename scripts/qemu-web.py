#!/usr/bin/env python3
"""Verify the native DOM, CSS, media and scripts against a loopback-only site.

The guest must run an external script, change the DOM, paint a styled button,
handle a real pointer gesture, fetch JSON, and submit a form using the returned
value. The server has no routes that return the result in static HTML.
"""
import gzip
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import runpy
import threading
import time

from gui_fixture import actions, arguments, enable_developer, gui, run, touch

ROOT = Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "crates/orbita-ui/src/apps/video/fixtures"
TEST_SITE = ROOT / "scripts/fixtures/web"
PAGE = (TEST_SITE / "index.html").read_bytes()
CSS = (TEST_SITE / "garden.css").read_bytes()
SCRIPT = (TEST_SITE / "garden.js").read_bytes()
PREACT = (TEST_SITE / "vendor/preact-11.3.0/preact.mjs").read_bytes()
RESULT = b"<title>Saved</title><h1>Reading saved</h1><p>Greenhouse 07</p>"
SOURCES = {
    "/": ("text/html; charset=utf-8", PAGE),
    "/garden.css": ("text/css", CSS),
    "/garden.js": ("text/javascript", SCRIPT),
    "/preact.mjs": ("text/javascript", PREACT),
    "/mark.png": ("image/png", (ROOT / "assets/icons/tide/ui/browser.png").read_bytes()),
    "/spiral.mov": ("video/quicktime", (FIXTURES / "spiral.mov").read_bytes()),
    "/readings": ("application/json", b"[20, 23, 24, 23]"),
    "/ready?mean=22.5": ("text/plain", b"ack"),
    "/measure?mean=22.5": ("application/json", b'{"value":64}'),
    "/ready?value=64": ("text/plain", b"ack"),
    "/record?sample=64": ("text/html; charset=utf-8", RESULT),
}


CARD_COLORS = ("115d82", "135876", "0d6977", "16666b", "1c6d62", "1b7357")


FRAMEWORKS = {
    "react": "react-19.3.1/react.client.mjs",
    "vue": "vue-3.5.48/vue.runtime.esm-browser.prod.js",
}


def route_event(step):
    return f"/event?step={step}&path=%2F" + ("guide" if step % 2 else "walk")


def prepare(server, post, app=None, pictures=False, motion=False, suggestions=False, layers=False, persistent=False, bootstrap=False, lit=False, trails=False, cache=False, component=False, inspect=False, bundle=False):
    server.seen = []
    server.sources = dict(SOURCES)
    server.posts = {}
    server.app = app
    server.pictures = pictures
    server.motion = motion
    server.suggestions = suggestions or layers
    server.layers = layers
    server.persistent = persistent
    server.channels = []
    server.bootstrap = bootstrap
    server.lit = lit
    server.trails = trails
    server.cache = cache
    server.bundle = bundle
    if bundle:
        vendor = TEST_SITE / "vendor/webpack-5.114.3"
        server.sources = {
            "/routes": ("text/html", (TEST_SITE / "routes-lazy.html").read_bytes()),
            "/assets/entry.js": ("text/javascript", (vendor / "entry.js").read_bytes()),
            "/assets/ridge.js": ("text/javascript", (vendor / "ridge.js").read_bytes()),
        }
        for event in ("online", "arrived", "pinned", "failed"):
            server.sources["/" + event] = ("text/plain", b"ok")
        return
    server.inspect = inspect
    if inspect:
        server.sources = {
            "/inspector": ("text/html", (TEST_SITE / "inspect.html").read_bytes()),
            "/mounted": ("text/plain", b"ok"),
            "/inspected": ("text/plain", b"ok"),
            "/clicked": ("text/plain", b"ok"),
        }
        return
    server.component = component
    if component:
        server.client_errors = []
        vendor = TEST_SITE / "vendor"
        modules = {
            "/air.mjs": TEST_SITE / "air.mjs",
            "/modules/lit-html.js": vendor / "lit-html-3.3.3/lit-html.js",
            "/modules/lit-element.js": vendor / "lit-element-4.2.2/lit-element.js",
            "/modules/reactive-element.js": vendor / "reactive-element-2.1.2/reactive-element.js",
            "/modules/css-tag.js": vendor / "reactive-element-2.1.2/css-tag.js",
        }
        server.sources = {name: ("text/javascript", path.read_bytes()) for name, path in modules.items()}
        server.sources["/air"] = ("text/html", (TEST_SITE / "air.html").read_bytes())
        for state in ("day-c", "click", "dusk-c", "dusk-f", "sea"):
            server.sources["/observed/" + state] = ("text/plain", b"ok")
        return
    if cache:
        server.sources = {
            "/notes/ridge.svg": ("image/svg+xml", (TEST_SITE / "ridge.svg").read_bytes()),
            "/notes/private.svg": ("image/svg+xml", (TEST_SITE / "cove.svg").read_bytes()),
            "/notes/expired.svg": ("image/svg+xml", (TEST_SITE / "cove.svg").read_bytes()),
        }
        for edition in ("1", "2"):
            server.sources["/catalog?edition=" + edition] = ("text/html", (TEST_SITE / "catalog.html").read_bytes())
            server.sources["/catalog-done?edition=" + edition] = ("text/plain", b"ok")
        return
    if trails:
        server.sources = {
            "/trails": ("text/html; charset=utf-8", (TEST_SITE / "trails.html").read_bytes()),
            "/assets/styles/trails.css": ("text/css", (TEST_SITE / "trails.css").read_bytes()),
            "/guides/trails.mjs": ("text/javascript", (TEST_SITE / "trails.mjs").read_bytes()),
            "/guides/data/walks.mjs": ("text/javascript", (TEST_SITE / "trails-data.mjs").read_bytes()),
            "/vendor/lit-html.js": ("text/javascript", (TEST_SITE / "vendor/lit-html-3.3.3/lit-html.js").read_bytes()),
            "/assets/art/ridge.svg": ("image/svg+xml", (TEST_SITE / "ridge.svg").read_bytes()),
            "/assets/art/cove.svg": ("image/svg+xml", (TEST_SITE / "cove.svg").read_bytes()),
            "/guides/visit/ridge": ("text/plain", b"ack"),
            "/guides/visit/cove": ("text/plain", b"ack"),
        }
        return
    if bootstrap:
        server.sources = {
            "/boarding": ("text/html; charset=utf-8", (TEST_SITE / "boarding.html").read_bytes()),
            "/styles/boarding.css": ("text/css", (TEST_SITE / "boarding.css").read_bytes()),
            "/styles/ports.css": ("text/css", (TEST_SITE / "ports.css").read_bytes()),
            "/vendor/bootstrap.min.css": ("text/css", (TEST_SITE / "vendor/bootstrap-5.3.9/bootstrap.min.css").read_bytes()),
            "/layout/wide": ("text/plain", b"ack"),
            "/layout/narrow": ("text/plain", b"ack"),
            "/show/cedar": ("text/plain", b"ack"),
        }
    if lit:
        if not bootstrap:
            server.sources = {}
        server.sources.update({
            "/pier": ("text/html; charset=utf-8", (TEST_SITE / "pier.html").read_bytes()),
            "/pier.mjs": ("text/javascript", (TEST_SITE / "pier.mjs").read_bytes()),
            "/lit-html.js": ("text/javascript", (TEST_SITE / "vendor/lit-html-3.3.3/lit-html.js").read_bytes()),
            "/tides.bin": ("application/octet-stream", (TEST_SITE / "tides.bin").read_bytes()),
            "/tide/96": ("text/plain", b"ack"),
            "/tide/501": ("text/plain", b"ack"),
        })
    if bootstrap or lit:
        return
    if layers or persistent:
        server.sources = {
            "/breakwater": ("text/html; charset=utf-8", (TEST_SITE / "persistent.html").read_bytes()),
            **{
                f"/cards/{i}.css": ("text/css", f"#stop{i}{{background:#{color}}}".encode())
                for i, color in enumerate(CARD_COLORS, 1)
            },
        }
        if persistent:
            return
    if layers:
        server.final = "/harbor"
        server.sources = {
            **server.sources,
            "/harbor": ("text/html; charset=utf-8", (TEST_SITE / "layers.html").read_bytes()),
            "/forecast-view/1": ("text/plain", b"ack"),
            "/forecast-view/2": ("text/plain", b"ack"),
            "/scrolled": ("text/plain", b"ack"),
            "/chosen": ("text/plain", b"ack"),
        }
        return
    if suggestions:
        server.final = "/harbor"
        server.sources = {
            "/harbor": ("text/html; charset=utf-8",
                        b'<title>Harbor forecast</title><style>h1 {background:#107171;color:white;padding:32px}</style>'
                        b'<h1>Harbor forecast</h1><p>East pier, 8 knots.</p>'),
        }
        return
    if motion:
        server.final = "/pier"
        server.sources = {
            "/": ("text/html; charset=utf-8", (TEST_SITE / "motion.html").read_bytes()),
            "/motion.css": ("text/css", (TEST_SITE / "motion.css").read_bytes()),
            "/motion.js": ("text/javascript", (TEST_SITE / "motion.js").read_bytes()),
            "/harbor-ready": ("text/plain", b"ack"),
            "/harbor-changed": ("text/plain", b"ack"),
            "/harbor-arrived": ("text/plain", b"ack"),
        }
        return
    if pictures:
        server.final = "/trail"
        server.sources = {
            "/": ("text/html; charset=utf-8", (TEST_SITE / "pictures.html").read_bytes()),
            "/pictures.css": ("text/css", (TEST_SITE / "pictures.css").read_bytes()),
            "/pictures.js": ("text/javascript", (TEST_SITE / "pictures.js").read_bytes()),
            "/saved": ("text/plain", b"ack"),
        }
        return
    if app:
        server.final = "/walk"
        server.sources = {
            "/": ("text/html; charset=utf-8", (TEST_SITE / "routes.html").read_bytes()),
            "/pico.min.css": ("text/css", (TEST_SITE / "vendor/pico-2.1.1/pico.min.css").read_bytes()),
            "/app.js": ("text/javascript", (TEST_SITE / f"routes-{app}.js").read_bytes()),
            "/routes.js": ("text/javascript", (TEST_SITE / "routes.js").read_bytes()),
            "/framework.mjs": ("text/javascript", (TEST_SITE / "vendor" / FRAMEWORKS[app]).read_bytes()),
        }
        for step in range(1, 5):
            server.sources[route_event(step)] = ("text/plain", b"ack")
        return
    server.final = "/record?sample=64"
    if not post:
        return
    server.sources["/"] = (SOURCES["/"][0], PAGE.replace(
        b'<form action="/record">', b'<form action="/record?trial=1" method="post">'))
    server.sources["/garden.js"] = (SOURCES["/garden.js"][0], SCRIPT.replace(
        b'fetch("readings")',
        b'fetch("readings",{method:"POST",headers:{"Content-Type":"application/json"},'
        b'body:JSON.stringify({sensor:7})})'))
    server.sources["/saved"] = server.sources.pop(server.final)
    server.final = "/saved"
    server.sources["/record?trial=1"] = None
    server.posts = {
        "/readings": ("application/json", b'{"sensor":7}'),
        "/record?trial=1": ("application/x-www-form-urlencoded;charset=UTF-8", b"sample=64"),
    }


class Site(BaseHTTPRequestHandler):
    def date_time_string(self, timestamp=None):
        # Model a representation served by an intermediary, generated 30 s
        # earlier. Resolve host and guest clocks independently. A one-second
        # RTC rounding difference must not turn this fixture into future data.
        if (timestamp is None and getattr(self.server, "cache", False)
                and not self.server.current_date and self.path.startswith("/notes/")):
            timestamp = time.time() - 30
        return super().date_time_string(timestamp)

    def do_POST(self):
        expected = self.server.posts.get(self.path)
        if expected is None:
            return self.send_error(405)
        mime, body = expected
        origin = f"http://10.0.2.2:{self.server.server_port}"
        if (self.headers.get("Origin") != origin
                or self.headers.get("Content-Type") != mime
                or self.headers.get("Content-Length") != str(len(body))
                or self.rfile.read(len(body)) != body):
            return self.send_error(400)
        if self.server.sources[self.path] is None:
            self.server.seen.append(self.path)
            self.send_response(303)
            self.send_header("Location", self.server.final)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        self.serve()

    def do_GET(self):
        if self.path in self.server.posts:
            return self.send_error(405)
        self.serve()

    def serve(self):
        if getattr(self.server, "component", False):
            device = "Mobile" if self.server.phone else "Desktop"
            expected = f"Mozilla/5.0 (Orbita OS; {device}) OrbitaWeb/1.0 Orbita/1.0"
            if (self.headers.get_all("User-Agent") != [expected]
                    or self.headers.get_all("Accept-Language") not in (["ru"], ["en"])
                    or any(name.lower().startswith("sec-ch-") for name in self.headers)
                    or "Cookie" in self.headers or "Authorization" in self.headers):
                self.server.client_errors.append(self.path)
        if getattr(self.server, "v8", False):
            self.server.v8_times.setdefault(self.path, time.monotonic_ns())
        self.server.seen.append(self.path)
        if getattr(self.server, "cache", False) and self.path in ("/catalog1", "/catalog2"):
            # The shared keyboard helper types letters, digits and path
            # separators. Let a real navigation supply the query string.
            self.send_response(302)
            self.send_header("Location", "/catalog?edition=" + self.path[-1])
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        if getattr(self.server, "trails", False) and self.path == "/guides/ui.css":
            self.send_response(302)
            self.send_header("Location", "/assets/styles/trails.css")
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        if getattr(self.server, "bootstrap", False) and self.path == "/boarding.css":
            self.send_response(302)
            self.send_header("Location", "/styles/boarding.css")
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        if self.path not in self.server.sources:
            self.send_error(404)
            return
        content_type, body = self.server.sources[self.path]
        compressed = getattr(self.server, "brotli", False) and self.path == "/pier.mjs"
        if compressed:
            accepted = self.headers.get("Accept-Encoding", "").lower().split(",")
            if "br" not in [name.strip() for name in accepted]:
                return self.send_error(406)
        self.send_response(200)
        self.send_header("Content-Type", content_type)
        if getattr(self.server, "cache", False) and self.path.startswith("/notes/"):
            self.send_header("Vary", "Accept-Encoding")
            if self.path.endswith("/private.svg"):
                self.send_header("Cache-Control", "private, no-store, max-age=300")
            else:
                self.send_header("Cache-Control", "public, max-age=300")
                fresh = "1" if self.server.current_date else "30"
                self.send_header("Age", "300" if self.path.endswith("/expired.svg") else fresh)
        if compressed:
            self.send_header("Content-Encoding", "br")
            body = (TEST_SITE / "pier.mjs.br").read_bytes()
            self.server.sent_brotli = True
        elif self.path.endswith((".js", ".mjs", ".css")):
            self.send_header("Content-Encoding", "gzip")
            body = gzip.compress(body)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


class LayerSite(Site):
    protocol_version = "HTTP/1.1"

    def serve(self):
        if self.path.startswith("/cards/"):
            self.server.channels.append((self.path, self.client_address, self.headers.get("Connection")))
        super().serve()


def wait_for(server, path, serial, timeout=100, *, count=1, closed_v8=0):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        log = serial.read_text(errors="replace")
        if "PANIC" in log or log.count("UEFI entry reached") > 1:
            raise RuntimeError(f"guest failed while waiting for {path}")
        if getattr(server, "v8", False):
            if getattr(server, "v8_async", False) and any(p not in server.sources for p in server.seen):
                raise RuntimeError(f"unexpected async page requests {server.seen!r}")
            stopped = "desktop: v8 worker stopped"
            # A deliberate tab close must already have been acknowledged.
            # Count full cancellation records, including the exit status.
            if (log.count(stopped) != closed_v8
                    or log.splitlines().count(stopped + " exit=125") != closed_v8):
                raise RuntimeError("V8 worker stopped before the expected page update")
        if server.seen.count(path) >= count:
            return
        time.sleep(0.20)
    raise TimeoutError(f"missing {path}, actual requests {server.seen!r}")


def button_center(screen, rgb, *, covered=False):
    """Find a flat interior in the rendered author color, independent of window position."""
    width, height, pixels = screen
    red, green, blue = rgb
    lines = []
    for y in range(0, height, 2):
        start = None
        end = count = 0
        for x in range(0, width, 3):
            k = (y * width + x) * 3
            if (abs(pixels[k] - red) < 6 and abs(pixels[k + 1] - green) < 6
                    and abs(pixels[k + 2] - blue) < 6):
                if start is None:
                    start = x
                end = x
                count += 1
            elif not covered:
                if start is not None and x - start > 92:
                    lines.append(((start + x) // 2, y))
                start = None
        # The cursor and changing label can interrupt an otherwise solid
        # horizontal run. Compare the bounds of the whole button instead.
        if covered and count >= 24 and end - start >= 92:
            lines.append(((start + end) // 2, y))
    if len(lines) < 4:
        raise RuntimeError(f"styled button not rendered in {rgb}")
    if covered:
        return sorted(x for x, _ in lines)[len(lines) // 2], (lines[0][1] + lines[-1][1]) // 2
    return tuple(sum(v) // len(v) for v in zip(*lines))


def require_area(screen, rgb, minimum):
    """Check a sizeable area of an actual fill, allowing for slight rounding."""
    width, height, pixels = screen
    count = 0
    for y in range(0, height, 2):
        for k in range(y * width * 3, (y + 1) * width * 3, 6):
            if (abs(pixels[k] - rgb[0]) <= 4 and abs(pixels[k + 1] - rgb[1]) <= 4
                    and abs(pixels[k + 2] - rgb[2]) <= 4):
                count += 4
                if count >= minimum:
                    return
    raise RuntimeError(f"only {count} pixels of {rgb} in rendered page, expected {minimum}")


def check_connections(qmp, server, key, command, capture, serial, base):
    """Fetch two copies in different tabs. Each copy uses its own persistent transports."""
    peers = set()
    expected = sorted(path for path in server.sources if path.startswith("/cards/"))
    for index in range(2):
        key("ctrl", "t" if index else "l")
        gui["wait_for_gui_cycles"](serial, 3)
        start = len(server.channels)
        command(base + "/breakwater")
        until = time.monotonic() + 100
        while len(server.channels) - start < len(expected) and time.monotonic() < until:
            time.sleep(0.2)
        channels = server.channels[start:]
        ports = {addr for _, addr, _ in channels}
        if sorted(path for path, _, _ in channels) != expected or not 1 <= len(ports) <= 2:
            raise RuntimeError(f"assets did not reuse two bounded connections {channels!r}")
        if any(header != "keep-alive" for _, _, header in channels) or peers & ports:
            raise RuntimeError(f"invalid document boundary {peers!r}, {channels!r}")
        peers.update(ports)
        gui["wait_for_gui_cycles"](serial, 6)
        screen = capture(f"cards-{index}")
        for color in CARD_COLORS[:4]:
            require_area(screen, tuple(bytes.fromhex(color)), 2400)
        print(f"document {index + 1} fetched six stylesheets on {len(ports)} TCP connections")
    key("ctrl", "w")
    gui["wait_for_gui_cycles"](serial, 3)
    require_area(capture("previous-tab"), tuple(bytes.fromhex(CARD_COLORS[0])), 2400)
    if server.seen.count("/breakwater") != 2 or len(server.channels) != 2 * len(expected):
        raise RuntimeError("closing a tab repeated an earlier request")
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest rebooted")


def check_bundle(tap, server, command, capture, serial, base):
    """Webpack resolves its script path, injects one chunk and reuses it."""
    command(base + "/routes")
    wait_for(server, "/online", serial, timeout=160)
    gui["wait_for_gui_cycles"](serial, 2)
    first = capture("bundle-initial")
    if server.seen != ["/routes", "/assets/entry.js", "/online"]:
        raise RuntimeError(f"unexpected startup traffic {server.seen!r}")
    require_area(first, (41, 72, 134), 4200)
    tap(*button_center(first, (41, 72, 134), covered=True))
    wait_for(server, "/arrived", serial, timeout=160)
    gui["wait_for_gui_cycles"](serial, 2)
    route = capture("bundle-route")
    require_area(route, (23, 108, 77), 4200)
    tap(*button_center(route, (23, 108, 77), covered=True))
    wait_for(server, "/pinned", serial)
    if server.seen[3:] != ["/assets/ridge.js", "/arrived", "/pinned"]:
        raise RuntimeError(f"unexpected route traffic {server.seen!r}")
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest restarted")
    print("verified Webpack 5 auto public path, click-triggered lazy import, route and module reuse")


def check_theatre(tap, key, server, command, capture, serial, base, swipe):
    """The page cannot enter fullscreen from a media event or fetch a second movie."""
    command(base + "/theatre")
    wait_for(server, "/ready", serial, timeout=180)
    gui["wait_for_gui_cycles"](serial, 3)
    button = (27, 105, 133)
    tap(*button_center(capture("theatre-inline"), button))
    wait_for(server, "/opened", serial, timeout=140)
    gui["wait_for_gui_cycles"](serial, 2)
    expanded = capture("theatre-fullscreen")
    try:
        button_center(expanded, button)
    except RuntimeError:
        pass
    else:
        raise RuntimeError("page controls are still visible above the native movie")
    if swipe:
        swipe(194, 356, 191, 610)
    else:
        key("esc")
    wait_for(server, "/closed", serial, timeout=140)
    gui["wait_for_gui_cycles"](serial, 3)
    button_center(capture("theatre-return"), button)
    if server.seen != ["/theatre", "/spiral.mov", "/ready", "/opened", "/closed"]:
        raise RuntimeError(f"unexpected theatre traffic {server.seen!r}")
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest restarted")
    print("BROWSER_THEATRE_PASS MessageChannel, fullscreen and return with one movie", flush=True)


def check_pypi(server, command, capture, serial, base):
    """Exercise the real transport, parser, CSS and rasterizer, without active content."""
    command(base + "/project/requests/")
    for route in server.sources:
        wait_for(server, route, serial, timeout=180)
    gui["wait_for_gui_cycles"](serial, 4, timeout=180)
    rendered = capture("pypi")
    require_area(rendered, (0, 109, 173), 6000)
    if sorted(server.seen) != sorted(server.sources):
        raise RuntimeError(f"unexpected requests during static replay {server.seen!r}")
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest restarted")
    print("BROWSER_PYPI_PASS static Requests page with four CSS resources, no images or JS")


def check_sources(key, server, command, capture, serial, base):
    """A fresh page runs once, stops before a second fetch and resumes exactly once."""
    def press(*keys):
        key(*keys)
        gui["wait_for_gui_cycles"](serial, 2)

    def paused(count):
        if server.inspect_v8:
            from web_v8 import wait_for_inspector
            wait_for_inspector(serial, count)
            gui["wait_for_gui_cycles"](serial, 3)

    command(base + "/gauge")
    wait_for(server, "/reading/6", serial, timeout=160)
    press("ctrl", "shift", "y")
    press("f8")
    wait_for(server, "/gauge.js", serial, timeout=160, count=2)
    paused(1)
    gui["wait_for_gui_cycles"](serial, 4)
    require_area(capture("debug-entry"), (35, 80, 114), 4500)
    if getattr(server, "stack", False):
        stepping = getattr(server, "stack_steps", False)
        if stepping:
            press("ctrl", "f11")
            paused(2)
            require_area(capture("debug-outer"), (35, 80, 114), 4500)
            press("ctrl", "f11")
            paused(3)
        else:
            press("f8")
            paused(2)
        closed = capture("debug-call")
        press("f7")
        opened = capture("debug-stack")
        require_area(opened, (35, 80, 114), 4500)
        if sum(a != b for a, b in zip(closed[2][::9], opened[2][::9])) < 2500:
            raise RuntimeError("the call stack did not become visible")
        if server.seen.count("/reading/6") != 1:
            raise RuntimeError("a debugger snapshot resumed JavaScript")
        press("esc")
        if stepping:
            press("ctrl", "shift", "f11")
            paused(4)
            press("f7")
            back = capture("debug-step-out")
            require_area(back, (35, 80, 114), 4500)
            if sum(a != b for a, b in zip(back[2][::9], opened[2][::9])) < 1000:
                raise RuntimeError("step out did not update the stack and locals")
            if server.seen.count("/reading/6") != 1:
                raise RuntimeError("step out continued beyond the caller")
            press("esc")
        press("f8")
        wait_for(server, "/reading/6", serial, timeout=160, count=2)
        gui["wait_for_gui_cycles"](serial, 3)
        require_area(capture("debug-resumed"), (15, 111, 102), 4500)
        if (server.seen != ["/gauge", "/gauge.js", "/reading/6"] * 2
                or serial.read_text(errors="replace").count("UEFI entry reached") != 1):
            raise RuntimeError(f"unexpected navigation during pause {server.seen!r}")
        print("BROWSER_STACK_PASS snapshot, return and resume in one document")
        return
    press("ctrl", "f10")
    paused(2)
    # Now stopped on line two. Place a real breakpoint on the first body
    # statement of the loop. Remove it there, step again and resume.
    press("down")
    press("down")
    press("f9")
    press("f8")
    paused(3)
    require_area(capture("debug-breakpoint"), (35, 80, 114), 4500)
    if server.seen != ["/gauge", "/gauge.js", "/reading/6", "/gauge", "/gauge.js"]:
        raise RuntimeError(f"unexpected traffic while suspended {server.seen!r}")
    press("f9")
    press("ctrl", "f10")
    paused(4)
    press("f8")
    wait_for(server, "/reading/6", serial, timeout=160, count=2)
    gui["wait_for_gui_cycles"](serial, 3)
    require_area(capture("debug-resumed"), (15, 111, 102), 4500)
    if server.seen != ["/gauge", "/gauge.js", "/reading/6"] * 2:
        raise RuntimeError(f"unexpected requests after resume {server.seen!r}")
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest restarted")
    print("BROWSER_SOURCES_PASS break, step, resume and fetch in one live realm", flush=True)


def check_canvas(tap, key, server, command, capture, serial, base):
    """Require both guest-authored paints and their distinct pixels in scanout."""
    command(base + "/wind")
    wait_for(server, "/morning", serial, timeout=160)
    before = capture("canvas-morning")
    require_area(before, (18, 62, 84), 5200)
    require_area(before, (86, 215, 191), 2200)
    tap(*button_center(before, (24, 87, 107), covered=True))
    wait_for(server, "/afternoon", serial, timeout=100)
    after = capture("canvas-afternoon")
    require_area(after, (65, 51, 89), 5200)
    require_area(after, (255, 180, 108), 2200)
    if after[2].count(bytes((18, 62, 84))) >= 1600:
        raise RuntimeError("previous canvas is still painted")
    key("ctrl", "shift", "e")
    capture("canvas-network")
    if server.seen != ["/wind", "/morning", "/afternoon"]:
        raise RuntimeError("unexpected request while updating canvas")
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest restarted")
    print("BROWSER_CANVAS_PASS readback, PNG, click, second scanout", flush=True)


def check_storage(tap, press, capture, serial):
    """Inspect each guest-side table. Check changes in pixels without logging keys or values."""
    press("ctrl", "shift", "m")
    gui["wait_for_gui_cycles"](serial, 1)
    local = capture("storage-local")
    width, height, pixels = local
    phone = width == 480
    # Anchor on the uninterrupted first row of the native inspector. Its
    # top-left corner varies with docking, keyboard and device orientation.
    for y in range(height // 6, height):
        row = pixels[y*width*3:(y+1)*width*3]
        start = max(row.find(bytes.fromhex(color) * 320) for color in ("1b1d22", "fcfdff"))
        if start >= 0 and start % 3 == 0:
            break
    else:
        raise RuntimeError("storage inspector has no visible frame")
    x = start // 3
    w = width if phone else 392
    top = y + (51 if phone else 41)
    step = 44 if phone else 34
    first = top + step + 29

    def click(px, py, stage):
        tap(px, py)
        gui["wait_for_gui_cycles"](serial, 1)
        return capture(stage)

    def delta(a, b):
        return sum(abs(a[2][i] - b[2][i]) > 28
                   for row in range(first+2, min(height, first+step*3))
                   for col in range(x+17, min(width, x+w-55))
                   for i in [(row * width + col) * 3 + 1])

    opened = click(x + 79, first + step // 2, "storage-value")
    press("esc")
    restored = capture("storage-hidden")
    session = click(x + 3*w//4, top + step // 2, "storage-session")
    selected = click(x + 79, first + step // 2, "storage-session-value")
    opened_px = delta(local, opened)
    if (opened_px < 130 or delta(local, restored) * 3 > opened_px or
            delta(restored, session) < 130 or delta(session, selected) < 130):
        raise RuntimeError("storage reveal, hide or area switch did not change the native list")
    press("f12")
    print("BROWSER_STORAGE_PASS reveal, hide and session switch", flush=True)


def check_journal(tap, key, server, command, capture, persisted, serial, base):
    """Save two filtered diagnostic files and read exact guest bytes."""
    def press(*keys):
        key(*keys)
        gui["wait_for_gui_cycles"](serial, 2)

    command(base + "/journal")
    wait_for(server, "/ready", serial, timeout=160)
    gui["wait_for_gui_cycles"](serial, 4)
    # A fresh-tab panel must survive navigation without being reopened.
    if not server.v8_journal or server.storage:
        press("ctrl", "shift", "e")
    network = capture("network")
    require_area(network, (27, 90, 120), 4200)
    if server.storage:
        press("ctrl", "shift", "j")
        capture("console")
        press("f12")
        check_storage(tap, press, capture, serial)
        if server.seen != ["/journal", "/report?station=7", "/tide?ticket=private", "/ready"]:
            raise RuntimeError("unexpected traffic while inspecting storage")
        if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
            raise RuntimeError("guest restarted")
        return
    from web_journal import verify_errors, verify_fetch_order, verify_warnings
    # Check the first F6 independently. Otherwise the query below can
    # mask a dropped keyboard focus after navigation from Home.
    press("f6")
    capture("network-errors")
    first = 1
    if server.v8_journal:
        press("ctrl", "shift", "s")
        verify_errors(persisted("Загрузки/Orbita-Network-1.txt").decode("utf-8"), base)
        first += 1
    press("ctrl", "f")
    # The tide request only starts after the document and the JSON
    # response. Its offset must remain positive even in a one-row filter.
    command("type:fetch status:4xx start:>0")
    gui["wait_for_gui_cycles"](serial, 2)
    press("down")
    press("ret")
    capture("network-response")
    press("ctrl", "shift", "s")
    log = persisted(f"Загрузки/Orbita-Network-{first}.txt").decode("utf-8")
    verify_errors(log, base)
    press("esc")  # Back to the filtered table.
    press("esc")  # Clear the text filter, keep the Errors group.
    capture("network-filter-cleared")
    press("f6")   # Fetch only. Its three entries completed in a different order.
    capture("network-fetch")
    press("f8")   # Largest decoded response first.
    capture("network-bytes")
    press("ctrl", "shift", "s")
    ordered = persisted(f"Загрузки/Orbita-Network-{first + 1}.txt").decode("utf-8")
    verify_fetch_order(ordered, base)
    press("ctrl", "shift", "j")
    gui["wait_for_gui_cycles"](serial, 4)
    capture("console")
    press("ctrl", "f")
    command("warn")
    gui["wait_for_gui_cycles"](serial, 2)
    capture("console-filtered")
    press("ctrl", "shift", "s")
    log = persisted("Загрузки/Orbita-Console-1.txt").decode("utf-8")
    verify_warnings(log)
    press("f12")
    if server.seen != ["/journal", "/report?station=7", "/tide?ticket=private", "/ready"]:
        raise RuntimeError(f"unexpected HTTP traffic {server.seen!r}")
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest restarted")
    print("BROWSER_JOURNAL_PASS filtered HTTP 404 and warning saved on OrbitaFS", flush=True)
    print("BROWSER_REFUSAL_PASS two caught refusals, one local warning, no HTTP request", flush=True)
    print("BROWSER_REQUESTS_PASS typed filters, 3 Fetch rows by size, no extra traffic", flush=True)


def check_inspector(tap, key, server, command, capture, serial, base):
    """Exercise the picker, the sandbox console, native resizing and return."""
    command(base + "/inspector")
    wait_for(server, "/mounted", serial, timeout=150)
    gui["wait_for_gui_cycles"](serial, 2)
    ready = capture("article")
    require_area(ready, (48, 90, 145), 4200)
    key("ctrl", "shift", "c")
    gui["wait_for_gui_cycles"](serial, 2)
    frame = capture("inspect")
    # A stationary desktop pointer can pick the body after bringing up
    # the inspector. Its 19% accent wash covers the underlying button,
    # while touch normally preserves the original unhighlighted color.
    try:
        point = button_center(frame, (48, 90, 145), covered=True)
    except RuntimeError:
        point = button_center(frame, (46, 92, 161), covered=True)
    tap(*point)
    gui["wait_for_gui_cycles"](serial, 2)
    capture("elements")
    if "/clicked" in server.seen:
        raise RuntimeError("inspection clicked through to the site")
    key("ctrl", "shift", "j")
    gui["wait_for_gui_cycles"](serial, 2)
    command("probe")
    wait_for(server, "/inspected", serial, timeout=130)
    gui["wait_for_gui_cycles"](serial, 2)
    capture("console")
    key("f12")
    gui["wait_for_gui_cycles"](serial, 2)
    page = capture("saved")
    require_area(page, (18, 116, 92), 4200)
    tap(*button_center(page, (18, 116, 92), covered=True))
    wait_for(server, "/clicked", serial)
    if server.seen != ["/inspector", "/mounted", "/inspected", "/clicked"]:
        raise RuntimeError(f"wrong inspector flow {server.seen!r}")
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest restarted")
    print("verified page selection, console, DOM style update and click after F12")


def check_input_ink(frame):
    """Find the rendered 'sea' value without counting the caret or border."""
    width, height, pixels = frame
    x, y = button_center(frame, (214, 212, 245))
    # Label width 114 px, gap 10 px, field inset and three glyphs. Locate
    # it again after the software keyboard has resized the usable area.
    count = 0
    for row in range(max(y - 12, 0), min(y + 13, height)):
        for col in range(max(x + 79, 0), min(x + 138, width)):
            at = (row * width + col) * 3
            red, green, blue = pixels[at:at + 3]
            if red < 94 and green < 129 and blue < 161:
                count += 1
    if count < 10:
        raise RuntimeError(f"typed value lacks foreground contrast ({count} ink pixels)")
    print(f"verified legible input on a light site ({count} ink pixels)")


def check_component(tap, key, server, command, capture, serial, base):
    """LitElement renders an isolated shadow tree with an assigned location."""
    command(base + "/air")
    sent = time.monotonic()
    for state, ink in [("day-c", (21, 99, 148)), ("dusk-c", (85, 65, 136)), ("dusk-f", (85, 65, 136))]:
        wait_for(server, "/observed/" + state, serial, timeout=220)
        print(f"action through guest HTTP acknowledgement {state}: {time.monotonic() - sent:.2f}s", flush=True)
        for attempt in range(4):
            gui["wait_for_gui_cycles"](serial, 3)
            frame = capture(state)
            try:
                require_area(frame, ink, 6200)
                require_area(frame, (183, 218, 218), 1150)
                break
            except RuntimeError:
                if attempt == 3:
                    raise
        if state == "day-c":
            control = button_center(frame, ink, covered=True)
            sent = time.monotonic()
            tap(*control)
            wait_for(server, "/observed/click", serial)
        elif state == "dusk-c":
            control = button_center(frame, (183, 218, 218))
            sent = time.monotonic()
            tap(*control)
        else:
            x, y = button_center(frame, (214, 212, 245))
            tap(x + 125, y)
            gui["wait_for_gui_cycles"](serial, 2)
            sent = time.monotonic()
            for letter in "sea":
                key(letter)
            wait_for(server, "/observed/sea", serial)
            print(f"three keys through guest HTTP acknowledgement: {time.monotonic() - sent:.2f}s", flush=True)
            check_input_ink(capture("typing"))
    if server.client_errors:
        raise RuntimeError(f"bad browser request metadata on {server.client_errors!r}")
    print("verified desktop/phone User-Agent, language and private HTTP headers")
    if sorted(server.seen) != sorted(server.sources):
        raise RuntimeError(f"unexpected component traffic {server.seen!r}")
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest restarted")
    print("verified LitElement, slot, scoped styles, retargeted click and native checkbox and keyboard input")


def check_cache(server, key, command, capture, serial, base):
    """Five uses of one fresh SVG and two uses each of no-store and stale responses."""
    for edition in ("1", "2"):
        start = len(server.seen)
        if edition == "2":
            key("ctrl", "t")
            gui["wait_for_gui_cycles"](serial, 2)
            key("ctrl", "l")
            gui["wait_for_gui_cycles"](serial, 1)
        page, done = "/catalog?edition=" + edition, "/catalog-done?edition=" + edition
        entry = "/catalog" + edition
        command(base + entry)
        wait_for(server, done, serial, timeout=200)
        wanted = [entry, page, "/notes/ridge.svg", "/notes/private.svg", "/notes/expired.svg",
                  "/notes/private.svg", "/notes/expired.svg", done]
        if server.seen[start:] != wanted:
            raise RuntimeError(f"incorrect fresh, private or stale asset reuse {server.seen[start:]!r}")
        gui["wait_for_gui_cycles"](serial, 2)
        shot = capture("catalog-" + edition)
        require_area(shot, (74, 82, 107), 2200)
        require_area(shot, (20, 83, 92), 850)
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest restarted while switching documents")
    print("verified 18 image decodes on 10 GETs, fresh only, separate document caches")


def check_trails(tap, server, command, capture, serial, base):
    """An imported Lit component changes the CSS of the same DOM element."""
    command(base + "/trails")
    for name, ink, button in [
        ("ridge", (74, 82, 107), (20, 102, 93)),
        ("cove", (49, 143, 153), (36, 83, 154)),
    ]:
        wait_for(server, "/guides/visit/" + name, serial, timeout=180)
        wait_for(server, f"/assets/art/{name}.svg", serial)
        for attempt in range(5):
            gui["wait_for_gui_cycles"](serial, 4)
            screen = capture(name)
            try:
                require_area(screen, ink, 1600)
                require_area(screen, button, 5000)
                break
            except RuntimeError:
                if attempt == 4:
                    raise
        if name == "ridge":
            if "/assets/art/cove.svg" in server.seen:
                raise RuntimeError("inactive background requested")
            tap(*button_center(screen, button))
    expected = [*server.sources, "/guides/ui.css"]
    if sorted(server.seen) != sorted(expected) or serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError(f"unexpected module or asset requests {server.seen!r}")
    print("verified scoped import map, prefix, CSS redirect, two SVG backgrounds and Lit click")


def check_lit(tap, server, command, capture, serial, base):
    """Observe a binary reading and a retained Lit event binding in the native page."""
    start = len(server.seen)
    command(base + "/pier")
    wait_for(server, "/tide/96", serial, timeout=130)
    gui["wait_for_gui_cycles"](serial, 4)
    low = capture("ebb")
    require_area(low, (22, 103, 102), 6000)
    tap(*button_center(low, (54, 65, 136)))
    wait_for(server, "/tide/501", serial)
    gui["wait_for_gui_cycles"](serial, 5)
    require_area(capture("flood"), (24, 75, 136), 6000)
    expected = ["/pier", "/pier.mjs", "/lit-html.js", "/tides.bin", "/tide/96", "/tide/501"]
    if server.seen[start:] != expected or serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError(f"unexpected component lifecycle {server.seen[start:]!r}")
    if server.brotli:
        if not server.sent_brotli:
            raise RuntimeError("Brotli was not negotiated")
        print("verified a Brotli ES module followed by a gzip import")
    print("verified lit-html 3.3.3, custom element, inert template, binary fetch and click update")
    return expected


def exercise(qmp, out, root, server, verifier, portrait=False):
    serial = root / "serial.log"
    key, command, capture, persisted = actions(qmp, out, root, verifier, "web")
    if portrait:
        mobile = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
        handset = mobile["Phone"](qmp, out, root)
        phone = True
        tap = handset.tap

        def capture(name):
            handset.settle(2)
            return mobile["WIDTH"], mobile["HEIGHT"], handset.frame("web-" + name)

        # Open the app through its launcher icon with developer mode off.
        tap(78, 360)
        handset.settle(2)
        # The launcher icon overlaps the route button on the narrow
        # page. Rest the tablet over the status bar before checking
        # the base Bootstrap color independently of its hover style.
        handset.move(24, 18)
    else:
        gui["wait_ready"](serial, "software", 100)
        gui["wait_for_gui_cycles"](serial, 1)
        phone = "phone shell ready" in serial.read_text(errors="replace")
        if phone:
            enable_developer(qmp, serial)

        def tap(x, y):
            touch(qmp, x, y)

        key("ctrl", "alt", "t")
        gui["wait_for_gui_cycles"](serial, 2)
        command("open browser")
    if server.pictures:
        picture = "cove.svg" if phone else "ridge.svg"
        confirmed = "/ready/" + picture
        server.sources["/" + picture] = ("image/svg+xml", (TEST_SITE / picture).read_bytes())
        server.sources[confirmed] = ("text/plain", b"ack")
    base = f"http://10.0.2.2:{server.server_port}"
    capture("home")
    if getattr(server, "v8_journal", False) and not server.storage:
        # Arm the network panel *before* the first request. Opening on Home
        # must not fetch a page or start a script context.
        key("ctrl", "shift", "e")
        gui["wait_for_gui_cycles"](serial, 3)
        capture("network-home")
        from web_v8 import STARTED
        if server.seen or STARTED in serial.read_text(errors="replace"):
            raise RuntimeError("empty inspector ran a page on Home")
    key("ctrl", "l")
    gui["wait_for_gui_cycles"](serial, 1)
    if getattr(server, "indicators", False):
        from web_indicators import check
        return check(tap, server, command, capture, serial, base, wait_for, button_center,
                     lambda n: gui["wait_for_gui_cycles"](serial, n), out)
    if getattr(server, "v8_async", False):
        from web_v8_async import check
        return check(tap, server, command, capture, serial, base, wait_for, button_center, require_area)
    if getattr(server, "v8", False):
        from web_v8 import check, direct_evidence, second_tab
        check(tap, server, command, capture, serial, base, wait_for, button_center, require_area)
        if server.v8_direct:
            direct_evidence(serial.read_text(errors="replace"), 1)
            print("BROWSER_V8_DIRECT_PASS standalone ORBIMG", flush=True)
        if server.v8_tabs:
            second_tab(key, lambda n: gui["wait_for_gui_cycles"](serial, n), tap, server, command,
                       capture, serial, base, wait_for, button_center, require_area)
        return
    if server.bundle:
        check_bundle(tap, server, command, capture, serial, base)
        return
    if getattr(server, "pypi", False):
        check_pypi(server, command, capture, serial, base)
        return
    if getattr(server, "theatre", False):
        check_theatre(tap, key, server, command, capture, serial, base, handset.swipe if portrait else None)
        return
    if getattr(server, "debugger", False):
        check_sources(key, server, command, capture, serial, base)
        if server.inspect_v8:
            from web_v8 import inspector_evidence
            if server.stack_steps:
                from web_v8 import depth_evidence
                depth_evidence(serial.read_text(errors="replace"))
                print("BROWSER_V8_STEP_PASS enter update, enter twice, return to update, resume")
            else:
                inspector_evidence(serial.read_text(errors="replace"), 2 if server.stack else 4)
            print("BROWSER_V8_INSPECTOR_PASS two native documents, ordered pauses and resumes")
        return
    if getattr(server, "toolbar", False):
        from web_toolbar import check
        check(handset, key, server, command, capture, serial, base, wait_for,
              button_center, require_area)
        return
    if getattr(server, "canvas", False):
        check_canvas(tap, key, server, command, capture, serial, base)
        return
    if getattr(server, "journal", False):
        check_journal(tap, key, server, command, capture, persisted, serial, base)
        if getattr(server, "v8_journal", False):
            from web_v8 import direct_evidence
            direct_evidence(serial.read_text(errors="replace"), 1)
            print("BROWSER_V8_JOURNAL_PASS one native document", flush=True)
        return
    if server.inspect:
        check_inspector(tap, key, server, command, capture, serial, base)
        return
    if server.component:
        check_component(tap, key, server, command, capture, serial, base)
        return
    if server.cache:
        check_cache(server, key, command, capture, serial, base)
        return
    if server.trails:
        check_trails(tap, server, command, capture, serial, base)
        return
    if server.lit and not server.bootstrap:
        check_lit(tap, server, command, capture, serial, base)
        return
    if server.bootstrap:
        command(base + "/boarding")
        mode = "/layout/narrow" if phone else "/layout/wide"
        wait_for(server, mode, serial, timeout=160)
        gui["wait_for_gui_cycles"](serial, 4)
        screen = capture("boarding")
        require_area(screen, (17, 73, 105), 4400)
        tap(*button_center(screen, (13, 110, 253)))
        wait_for(server, "/show/cedar", serial)
        gui["wait_for_gui_cycles"](serial, 4)
        require_area(capture("selected"), (20, 104, 87), 4000)
        key("ctrl", "d")
        persisted(".orbita-bookmarks", (base + "/routes/cedar").encode())
        # Open a fresh tab, expose both cards and touch the miniature
        # rendered from real page geometry. No extra navigation is needed.
        key("ctrl", "t")
        gui["wait_for_gui_cycles"](serial, 3)
        capture("pinned")
        extra = check_lit(tap, server, command, capture, serial, base) if server.lit else []
        key("ctrl", "shift", "a")
        gui["wait_for_gui_cycles"](serial, 5)
        overview = capture("overview")
        require_area(overview, (17, 73, 105), 740)
        tap(*button_center(overview, (17, 73, 105), covered=True))
        gui["wait_for_gui_cycles"](serial, 4)
        require_area(capture("resumed"), (20, 104, 87), 4000)
        expected = ["/boarding", "/boarding.css", "/styles/boarding.css", "/styles/ports.css",
                    "/vendor/bootstrap.min.css", mode, "/show/cedar"] + extra
        if sorted(server.seen) != sorted(expected):
            raise RuntimeError(f"unexpected requests on Bootstrap page {server.seen!r}")
        if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
            raise RuntimeError("guest rebooted")
        print(f"verified Bootstrap 5.3.9 {mode}, nested CSS, redirected imports, style probes, click, saved URL and retained tab preview")
        return
    if server.persistent:
        check_connections(qmp, server, key, command, capture, serial, base)
        return
    if server.suggestions:
        path = server.final
        url = (base + path).encode()
        command(url.decode())
        wait_for(server, path, serial)
        first_requests = [path]
        if server.layers:
            wait_for(server, "/forecast-view/1", serial)
            first_requests.append("/forecast-view/1")
        persisted(".orbita-visited", url)
        require_area(capture("harbor"), (16, 113, 113), 6400)
        key("ctrl", "d")
        persisted(".orbita-bookmarks", url)
        key("ctrl", "t")
        gui["wait_for_gui_cycles"](serial, 3)
        for letter in ("slash", "h", "a", "r"):
            key(letter)
        capture("choices")
        if server.seen != first_requests:
            raise RuntimeError(f"unexpected request while typing {server.seen!r}")
        key("down")
        capture("highlight")
        # An uncompleted /har would be treated as an absolute local path.
        # Only selecting the real shortcut can issue another GET /harbor.
        key("ret")
        until = time.monotonic() + 30
        while len(server.seen) <= len(first_requests) and time.monotonic() < until:
            time.sleep(0.20)
        expected = first_requests + [path]
        if server.layers:
            wait_for(server, "/forecast-view/2", serial)
            expected.append("/forecast-view/2")
        if server.seen != expected:
            raise RuntimeError(f"selection did not restore saved address {server.seen!r}")
        gui["wait_for_gui_cycles"](serial, 3)
        reopened = capture("reopened")
        require_area(reopened, (16, 113, 113), 6400)
        if server.layers:
            # An actual text input is underneath this button and a transparent
            # ornament is above. Only one of the three may consume the tap.
            before = button_center(reopened, (156, 57, 95), covered=True)
            old_heading = button_center(reopened, (25, 60, 101))
            tap(*before)
            wait_for(server, "/scrolled", serial)
            gui["wait_for_gui_cycles"](serial, 3)
            scrolled = capture("scrolled")
            after = button_center(scrolled, (80, 59, 158), covered=True)
            new_heading = button_center(scrolled, (25, 60, 101))
            if max(abs(a - b) for a, b in zip(before, after)) > 3 or old_heading[1] - new_heading[1] < 136:
                raise RuntimeError(f"wrong fixed or sticky position {before}, {after}, {old_heading}, {new_heading}")
            tap(*after)
            wait_for(server, "/chosen", serial)
            capture("chosen")
            key("ctrl", "d")
            # The first bookmark survives the second tab's pushState.
            persisted(".orbita-bookmarks", url + b"\n" + (base + "/later").encode())
            if server.seen != expected + ["/scrolled", "/chosen"]:
                raise RuntimeError(f"wrong request set {server.seen!r}")
            print("verified Web Storage isolation, JS geometry, fixed and sticky painting, layered taps, pushState and saved URL")
            check_connections(qmp, server, key, command, capture, serial, base)
        if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
            raise RuntimeError("guest rebooted")
        print("verified local history, bookmark, new tab and chosen address, two exact navigations")
        return
    command(base + "/")
    if server.motion:
        # The SRI-checked script confirms a 220 px layout. The badge starts
        # paused one quarter of the way through the real CSS keyframes.
        wait_for(server, "/harbor-ready", serial, timeout=160)
        initial = capture("ready")
        before = button_center(initial, (6, 124, 108))
        tap(*button_center(initial, (47, 82, 126)))
        wait_for(server, "/harbor-changed", serial)
        gui["wait_for_gui_cycles"](serial, 2)
        changed = capture("changed")
        after = button_center(changed, (185, 45, 83))
        if abs(after[0] - before[0] - 118) > 4 or abs(after[1] - before[1]) > 4:
            raise RuntimeError(f"unexpected painted animation displacement {before!r} -> {after!r}")
        tap(*button_center(changed, (105, 66, 154)))
        wait_for(server, "/harbor-arrived", serial)
    elif server.pictures:
        wait_for(server, confirmed, serial, timeout=160)
        first = capture("ready")
        require_area(first, (195, 51, 80), 400)
        require_area(first, (49, 143, 153) if phone else (136, 99, 119), 1200)
        tap(*button_center(first, (19, 105, 97)))
        wait_for(server, "/saved", serial)
    elif server.app:
        # No HTML endpoint exists at either of the pushed URLs. Reloading
        # the document instead of dispatching popstate will fail the test.
        wait_for(server, route_event(1), serial, timeout=240)
        first = capture("ready")
        tap(*button_center(first, (1, 114, 173)))
        wait_for(server, route_event(2), serial)
        capture("changed")
        key("alt", "left")
        wait_for(server, route_event(3), serial)
        capture("back")
        key("alt", "right")
        wait_for(server, route_event(4), serial)
    else:
        wait_for(server, "/ready?mean=22.5", serial)
        first = capture("ready")
        tap(*button_center(first, (3, 120, 110)))
        wait_for(server, "/ready?value=64", serial)
        updated = capture("changed")
        tap(*button_center(updated, (100, 53, 173)))
        wait_for(server, server.final, serial)
    result = capture("result")
    if server.motion:
        require_area(result, (17, 80, 113), 12000)
    key("ctrl", "d")
    persisted(".orbita-bookmarks", (base + server.final).encode())
    if sorted(server.seen) != sorted(server.sources):
        raise RuntimeError(f"wrong request set {server.seen!r}")
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest rebooted")
    if server.motion:
        print("verified SRI, CSS keyframes, mutation, resize and intersection observers, scroll and saved URL")
        return
    if server.pictures:
        print(f"verified {picture}, responsive source selection, image.decode, two vector fills, click and saved URL")
        return
    if server.app:
        print(f"verified {server.app}, Pico CSS, rendered click, pushState, two popstate events and saved URL")
        return
    if server.posts:
        print("verified JSON POST, form POST, exact body, origin and 303 redirect to GET")
    print("verified one boot, CSS, JS modules, Preact, JSON, animation frame, click, form and final URL")


def main():
    parser = arguments(__doc__)
    scenario = parser.add_mutually_exclusive_group()
    scenario.add_argument("--app", choices=FRAMEWORKS, help="exercise an SPA using Pico CSS")
    scenario.add_argument("--post", action="store_true", help="check JSON POST, a form POST and 303")
    scenario.add_argument("--pictures", action="store_true", help="check responsive and inline SVG")
    scenario.add_argument("--motion", action="store_true", help="check keyframes and DOM observers")
    scenario.add_argument("--suggestions", action="store_true", help="check local URL completion and a saved shortcut")
    scenario.add_argument("--layers", action="store_true", help="check local URL completion with fixed and sticky layers")
    scenario.add_argument("--bootstrap", action="store_true", help="check Bootstrap, CSS imports, support and media tests")
    scenario.add_argument("--lit", action="store_true", help="check autonomous elements and binary responses with Lit")
    scenario.add_argument("--trails", action="store_true", help="check scoped import maps and CSS backgrounds in a Lit component")
    scenario.add_argument("--sites", action="store_true", help="use Bootstrap and Lit in separate tabs, then touch a preview")
    scenario.add_argument("--bundle", action="store_true", help="test Webpack dynamic chunk loading")
    scenario.add_argument("--pypi", action="store_true", help="opt in to a static replay of PyPI Requests")
    scenario.add_argument("--theatre", action="store_true", help="test native video fullscreen and MessageChannel")
    scenario.add_argument("--stack", action="store_true", help="inspect JS call stack and local values while paused")
    scenario.add_argument("--sources", action="store_true", help="step a real QuickJS program in DevTools")
    scenario.add_argument("--toolbar", action="store_true", help="phone toolbar above a scrolling site")
    scenario.add_argument("--v8", type=Path, metavar="vue.global.js",
                          help="exercise the isolated worker on the fixed local Vue document")
    scenario.add_argument("--v8-async", action="store_true",
                          help="test native V8 input and fetch while a parser async script downloads")
    scenario.add_argument("--canvas", action="store_true", help="paint and update a native 2D canvas")
    scenario.add_argument("--storage", action="store_true", help="exercise local and session storage with DevTools")
    scenario.add_argument("--indicators", action="store_true",
                          help="verify one V8 document, a 12 KiB POST and live progress and meter fills")
    scenario.add_argument("--journal", action="store_true", help="check DevTools logs on OrbitaFS")
    scenario.add_argument("--inspect", action="store_true", help="test DOM inspection and the sandbox console")
    scenario.add_argument("--component", action="store_true", help="render LitElement inside a shadow root")
    scenario.add_argument("--cache", action="store_true", help="check fresh, stale and private responses across tabs")
    scenario.add_argument("--persistent", action="store_true", help="check HTTP/1.1 transport reuse and tab isolation")
    parser.add_argument("--stack-steps", action="store_true",
                        help="with --v8-inspector --stack, enter nested calls and step out")
    parser.add_argument("--record-journal", action="store_true",
                        help="save a silent recording of the local V8 journal fixture")
    parser.add_argument("--v8-journal", action="store_true",
                        help="require direct ORBIMG execution for --journal or --storage")
    parser.add_argument("--v8-inspector", action="store_true",
                        help="require the direct V8 inspector with --sources or --stack")
    parser.add_argument("--v8-direct", action="store_true",
                        help="require the native ORBIMG worker with no unrecognized syscalls")
    parser.add_argument("--v8-modules", action="store_true",
                        help="require static, mapped, cyclic and dynamic imports in the ORBIMG process")
    parser.add_argument("--v8-messages", action="store_true",
                        help="require postMessage to acknowledge both Vue renders in the native browser")
    parser.add_argument("--v8-shared", action="store_true",
                        help="also close the original tab and verify final page retirement in test-kit")
    parser.add_argument("--v8-tabs", action="store_true",
                        help="verify two independent native desktop V8 documents")
    scripts = parser.add_mutually_exclusive_group()
    scripts.add_argument("--v8-extended", action="store_true",
                         help="verify a gzip-compressed 8 MiB classic source through direct V8 dispatch")
    scripts.add_argument("--v8-large", action="store_true",
                        help="exercise the ordinary browser with a 3.5 MiB decompressed script")
    parser.add_argument("--v8-browser", action="store_true",
                        help="with --v8, exercise ordinary web dispatch outside the probe URL")
    parser.add_argument("--phone", action="store_true", help="use a dedicated 480x1040 phone scanout")
    parser.add_argument("--current-date", action="store_true", help="test --cache with the server clock and Age 1")
    parser.add_argument("--brotli", action="store_true", help="send the Lit app module compressed with Brotli")
    parser.add_argument("--memory-mib", type=int, choices=(512, 768, 1024, 1536, 2048, 3072, 4096),
                        help="guest RAM in MiB (default 3072 for V8, otherwise 768)")
    args = parser.parse_args()
    if not args.verifier.is_file():
        parser.error("build gui_workflow_disk or provide --verifier")
    if args.stack_steps and not (args.v8_inspector and args.stack):
        parser.error("--stack-steps requires --v8-inspector --stack")
    if args.record_journal and not (args.v8_journal and args.journal):
        parser.error("--record-journal requires --journal and --v8-journal")
    if args.v8_journal and not (args.journal or args.storage):
        parser.error("--v8-journal requires --journal or --storage")
    if args.v8_inspector and not (args.sources or args.stack):
        parser.error("--v8-inspector requires --sources or --stack")
    if args.v8_shared:
        args.v8_tabs = True
    if args.v8_tabs:
        args.v8_direct = True
        if args.phone:
            parser.error("--v8-tabs uses desktop keyboard shortcuts")
    if args.v8_extended:
        args.v8_direct = True
        if args.v8_modules or args.v8_tabs:
            parser.error("--v8-extended requires its own classic document")
    if args.v8_modules:
        args.v8_direct = True
        if args.v8_large or args.v8_tabs:
            parser.error("--v8-modules requires its own document")
    if args.v8_messages:
        args.v8_direct = True
    if args.v8_direct and not args.v8_browser:
        parser.error("--v8-direct requires --v8-browser")
    if args.v8_large and not args.v8_browser:
        parser.error("--v8-large requires --v8-browser")
    if args.v8_browser and not args.v8:
        parser.error("--v8-browser requires --v8")
    if args.toolbar and not args.phone:
        parser.error("--toolbar requires --phone")
    if args.current_date and not args.cache:
        parser.error("--current-date requires --cache")
    if args.brotli and not (args.sites or args.lit):
        parser.error("--brotli requires --sites or --lit")
    if args.sites:
        args.bootstrap = args.lit = True
    handler = LayerSite if args.layers or args.persistent or args.bootstrap else Site
    port = 0
    if args.v8 or args.v8_async:
        from web_v8 import PORT
        port = PORT
    if args.v8_async:
        from web_v8_async import AsyncSite, sources
        handler = AsyncSite
    with ThreadingHTTPServer(("127.0.0.1", port), handler) as server:
        prepare(server, args.post, args.app, args.pictures, args.motion, args.suggestions, args.layers, args.persistent, args.bootstrap, args.lit, args.trails, args.cache, args.component, args.inspect, args.bundle)
        server.pypi = args.pypi
        if args.pypi:
            collector = runpy.run_path(str(Path(__file__).with_name("web-compat.py")))
            server.sources = collector["pypi_sources"](args.phone)
        server.theatre = args.theatre
        if server.theatre:
            server.sources = {
                "/theatre": ("text/html", (TEST_SITE / "theatre.html").read_bytes()),
                "/spiral.mov": SOURCES["/spiral.mov"],
                "/ready": ("text/plain", b"ready"),
                "/opened": ("text/plain", b"entered"),
                "/closed": ("text/plain", b"left"),
            }
        server.inspect_v8 = args.v8_inspector
        server.stack = args.stack
        server.stack_steps = args.stack_steps
        server.debugger = args.sources or args.stack
        if server.debugger:
            fixture = "stack-steps.js" if args.stack_steps else "stack.js" if args.stack else "gauge.js"
            server.sources = {
                "/gauge": ("text/html", (TEST_SITE / "debugger.html").read_bytes()),
                "/gauge.js": ("text/javascript", (TEST_SITE / fixture).read_bytes()),
                "/reading/6": ("text/plain", b"received"),
            }
        server.v8 = args.v8 is not None or args.v8_async
        server.v8_async = args.v8_async
        if server.v8:
            server.v8_times = {}
        if args.v8_async:
            server.sources = sources(TEST_SITE)
            server.unlocked = threading.Event()
        elif args.v8:
            from web_v8 import ARTICLE, ROUTE, sources
            server.v8_route = ARTICLE if args.v8_browser else ROUTE
            server.v8_modules = args.v8_modules
            server.v8_messages = args.v8_messages
            server.sources = sources(args.v8, server.v8_route, args.v8_large,
                                     args.v8_modules, args.v8_messages, extended=args.v8_extended)
            if args.v8_extended:
                source = server.sources["/counter.js"][1]
                if len(source) != 8 << 20:
                    raise RuntimeError("expected an 8 MiB classic source")
                print("Testing gzip classic script, decoded bytes:", len(source), flush=True)
            server.v8_direct, server.v8_tabs = args.v8_direct, args.v8_tabs
            server.v8_shared = args.v8_shared
            if args.v8_tabs:
                server.sources[ROUTE] = server.sources[server.v8_route]
            server.posts = {}
        server.toolbar = args.toolbar
        if server.toolbar:
            from web_toolbar import sources
            server.sources = sources(TEST_SITE)
        server.canvas = args.canvas
        if server.canvas:
            server.sources = {
                "/wind": ("text/html", (TEST_SITE / "canvas.html").read_bytes()),
                "/morning": ("text/plain", b"ok"),
                "/afternoon": ("text/plain", b"ok"),
            }
        server.storage = args.storage
        server.journal = args.journal or args.storage
        server.v8_journal = args.v8_journal
        if server.journal:
            article = (TEST_SITE / "journal.html").read_bytes()
            if server.v8_journal:
                from web_journal import require_worker
                article = require_worker(article)
            if server.storage:
                # Only the test origin creates data. Reaching /ready confirms
                # both DOM storage APIs worked before opening the inspector.
                article = article.replace(b'<script>', b"""<script>
                    localStorage.setItem("station", "North harbour");
                    localStorage.setItem("wind.units", "knots");
                    localStorage.setItem("weather.refresh", "5 min");
                    sessionStorage.setItem("report.section", "Wind speed");
                    if (localStorage.length !== 3 || sessionStorage.length !== 1 ||
                        localStorage.getItem("wind.units") !== "knots" ||
                        sessionStorage.getItem("report.section") !== "Wind speed")
                        throw Error("Unexpected storage state");
                """, 1)
            server.sources = {
                "/journal": ("text/html", article),
                "/report?station=7": ("application/json", b'{"wind":13}'),
                "/ready": ("text/plain", b"ok"),
            }
        server.indicators = args.indicators
        if server.indicators:
            from web_indicators import prepare as prepare_indicators
            prepare_indicators(server, TEST_SITE)
        server.current_date = args.current_date
        server.phone = args.phone
        server.brotli = args.brotli
        server.sent_brotli = False
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            native = server.v8 or args.v8_inspector or args.v8_journal or args.indicators
            machine = {"cpus": 2, "memory_mib": 3072} if native else {}
            if args.memory_mib is not None:
                machine["memory_mib"] = args.memory_mib

            def trial(qmp, out, root, reader):
                if not args.record_journal:
                    return exercise(qmp, out, root, server, reader, args.phone)
                from web_recording import recording
                # Do not sample the firmware or the scanout mode change.
                gui["wait_ready"](root / "serial.log", "software", 100)
                gui["wait_for_gui_cycles"](root / "serial.log", 1)
                with recording(qmp, out, gui["read_ppm"], portrait=args.phone, limit_s=600) as channel:
                    exercise(channel, out, root, server, reader, args.phone)
                if channel.truncated:
                    raise RuntimeError("incomplete DevTools journal recording")

            run(args, trial, seed="seed-web-static" if args.pypi else None,
                network=True, portrait=args.phone, **machine)
        finally:
            server.shutdown()
            worker.join(timeout=5)


if __name__ == "__main__":
    main()
