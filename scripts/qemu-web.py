#!/usr/bin/env python3
"""Verify the native DOM, CSS, media and scripts against a loopback-only site.

The guest must run an external script, change the DOM, paint a styled button,
handle a real pointer gesture, fetch JSON, and submit a form using the returned
value. The server has no routes that return the result in static HTML.
"""
import gzip
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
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


def prepare(server, post, app=None, pictures=False, motion=False, suggestions=False, layers=False, persistent=False):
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
        self.server.seen.append(self.path)
        if self.path not in self.server.sources:
            self.send_error(404)
            return
        content_type, body = self.server.sources[self.path]
        self.send_response(200)
        self.send_header("Content-Type", content_type)
        if self.path.endswith((".js", ".mjs", ".css")):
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


def wait_for(server, path, serial, timeout=100):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        if path in server.seen:
            return
        log = serial.read_text(errors="replace")
        if "PANIC" in log or log.count("UEFI entry reached") > 1:
            raise RuntimeError(f"guest failed while waiting for {path}")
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


def exercise(qmp, out, root, server, verifier):
    serial = root / "serial.log"
    gui["wait_ready"](serial, "software", 100)
    gui["wait_for_gui_cycles"](serial, 1)
    phone = "phone shell ready" in serial.read_text(errors="replace")
    if phone:
        enable_developer(qmp, serial)
    if server.pictures:
        picture = "cove.svg" if phone else "ridge.svg"
        confirmed = "/ready/" + picture
        server.sources["/" + picture] = ("image/svg+xml", (TEST_SITE / picture).read_bytes())
        server.sources[confirmed] = ("text/plain", b"ack")
    key, command, capture, persisted = actions(qmp, out, root, verifier, "web")
    base = f"http://10.0.2.2:{server.server_port}"
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    command("open browser")
    capture("home")
    key("ctrl", "l")
    gui["wait_for_gui_cycles"](serial, 1)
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
            touch(qmp, *before)
            wait_for(server, "/scrolled", serial)
            gui["wait_for_gui_cycles"](serial, 3)
            scrolled = capture("scrolled")
            after = button_center(scrolled, (80, 59, 158), covered=True)
            new_heading = button_center(scrolled, (25, 60, 101))
            if max(abs(a - b) for a, b in zip(before, after)) > 3 or old_heading[1] - new_heading[1] < 136:
                raise RuntimeError(f"wrong fixed or sticky position {before}, {after}, {old_heading}, {new_heading}")
            touch(qmp, *after)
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
        touch(qmp, *button_center(initial, (47, 82, 126)))
        wait_for(server, "/harbor-changed", serial)
        gui["wait_for_gui_cycles"](serial, 2)
        changed = capture("changed")
        after = button_center(changed, (185, 45, 83))
        if abs(after[0] - before[0] - 118) > 4 or abs(after[1] - before[1]) > 4:
            raise RuntimeError(f"unexpected painted animation displacement {before!r} -> {after!r}")
        touch(qmp, *button_center(changed, (105, 66, 154)))
        wait_for(server, "/harbor-arrived", serial)
    elif server.pictures:
        wait_for(server, confirmed, serial, timeout=160)
        first = capture("ready")
        require_area(first, (195, 51, 80), 400)
        require_area(first, (49, 143, 153) if phone else (136, 99, 119), 1200)
        touch(qmp, *button_center(first, (19, 105, 97)))
        wait_for(server, "/saved", serial)
    elif server.app:
        # No HTML endpoint exists at either of the pushed URLs. Reloading
        # the document instead of dispatching popstate will fail the test.
        wait_for(server, route_event(1), serial, timeout=240)
        first = capture("ready")
        touch(qmp, *button_center(first, (1, 114, 173)))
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
        touch(qmp, *button_center(first, (3, 120, 110)))
        wait_for(server, "/ready?value=64", serial)
        updated = capture("changed")
        touch(qmp, *button_center(updated, (100, 53, 173)))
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
    scenario.add_argument("--persistent", action="store_true", help="check HTTP/1.1 transport reuse and tab isolation")
    args = parser.parse_args()
    handler = LayerSite if args.layers or args.persistent else Site
    with ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
        prepare(server, args.post, args.app, args.pictures, args.motion, args.suggestions, args.layers, args.persistent)
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            run(args, lambda qmp, out, root, reader: exercise(qmp, out, root, server, reader),
                network=True)
        finally:
            server.shutdown()
            worker.join(timeout=5)


if __name__ == "__main__":
    main()
