"""Loopback-only HTTP fixture and pixel checks for Orbita's Chromium probe."""
from __future__ import annotations

import contextlib
import hashlib
import http.server
from pathlib import Path
import re
import threading

SOURCE = Path(__file__).with_name("fixtures") / "chromium" / "test.html"
DIGEST = "12fb0c6b383c9e0fa7962828877a9d4bfe806cd85ae5cfd32cef26e69d8ab830"
PORT = 18166
HOST = f"10.0.2.2:{PORT}"
SIZE = (800, 450)


def timings(log, profile, catalog, *, packages_only=False):
    """Read measured guest costs. Old probes can have no timings at all."""
    package_lines = [line for line in log.splitlines() if line.startswith("[app] elf: packages ")]
    engine_lines = [line for line in log.splitlines() if line.startswith("[app] elf: browser engine=")]
    if not package_lines and not engine_lines:
        return None
    if (len(package_lines) != 1 or len(engine_lines) != (0 if packages_only else 1)
            or profile not in ("chrome", "chromium")):
        raise ValueError("unexpected number of browser or package timings")
    packages = re.fullmatch(
        r"\[app\] elf: packages count=(\d{1,5}) bytes=(\d{1,12}) verify_us=(\d{1,16}) "
        r"unpack_us=(\d{1,16}) prepare_us=(\d{1,16}) slowest=([a-z0-9+._-]{1,96}) "
        r"slowest_us=(\d{1,16})", package_lines[0], re.ASCII)
    if not packages:
        raise ValueError("invalid package timing fields")
    count, length, verify, unpack, prepare, slowest, cost = packages.groups()
    pins = {name: size for name, size, _, _ in catalog([profile])}
    if (int(count) != len(pins) or int(length) != sum(pins.values()) or slowest not in pins
            or int(cost) > int(unpack)):
        raise ValueError("inconsistent package timing")
    result = dict(profile=profile, count=int(count), bytes=int(length), verify_us=int(verify),
                  unpack_us=int(unpack), prepare_us=int(prepare), slowest=slowest,
                  slowest_us=int(cost))
    if not packages_only:
        engine = re.fullmatch(
            rf"\[app\] elf: browser engine={profile} run_us=([0-9]{{1,16}})", engine_lines[0])
        if not engine:
            raise ValueError("invalid engine profile or timing")
        result["run_us"] = int(engine[1])
    return result


def resources():
    """Serve exactly the reviewed page, separating CSS and JS for three GETs."""
    page = SOURCE.read_bytes().replace(b"\r\n", b"\n")
    if hashlib.sha256(page).hexdigest() != DIGEST:
        raise ValueError("Chromium test document differs from the checked fixture")
    before, body = page.split(b"<style>", 1)
    style, body = body.split(b"</style>", 1)
    middle, body = body.split(b"<script>", 1)
    script, after = body.split(b"</script>", 1)
    html = (before + b'<link rel="stylesheet" href="/sky.css">' + middle
            + b'<script src="/sky.js"></script>' + after)
    return {
        "/test.html": ("text/html", html),
        "/sky.css": ("text/css", style),
        "/sky.js": ("text/javascript", script),
    }


def handler(files, served):
    """Reject extra paths, query parameters and requests to another authority."""
    class Page(http.server.BaseHTTPRequestHandler):
        timeout = 5

        def do_GET(self):
            if self.headers.get_all("host") != [HOST] or self.path not in files:
                self.send_error(404)
                return
            mime, data = files[self.path]
            self.send_response(200)
            self.send_header("Content-Type", mime + "; charset=utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("X-Content-Type-Options", "nosniff")
            self.send_header("Content-Security-Policy",
                             "default-src 'none'; script-src 'self'; style-src 'self'; "
                             "frame-ancestors 'none'; base-uri 'none'; form-action 'none'")
            self.end_headers()
            self.wfile.write(data)
            served.add(self.path)

        def log_message(self, fmt, *args):
            pass

    return Page


@contextlib.contextmanager
def serve():
    """Bind before boot. Fail closed if another service already owns the port."""
    files = resources()
    served = set()
    with http.server.ThreadingHTTPServer(("127.0.0.1", PORT), handler(files, served)) as server:
        # The client can finish receiving the last bytes just before its
        # handler records the request. Let server_close join those writers.
        server.daemon_threads = False
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield
        finally:
            server.shutdown()
            thread.join()
    if served != set(files):
        raise ValueError("missing Chromium requests " + str(set(files) - served))


def verify(log, graphics, profile="chromium"):
    """Require a rendered CSS title and two independently scripted regions."""
    if profile not in ("chromium", "chrome"):
        raise ValueError("unexpected browser profile")
    blob = graphics["read_frame"](log, profile)
    pixels, channels = graphics["pixels"](blob, expected=SIZE)

    def count(color, left, top, right, bottom):
        total = 0
        for y in range(top, bottom):
            for x in range(left, right):
                i = (y * SIZE[0] + x) * channels
                if (pixels[i:i+3] == color and
                        (channels == 3 or pixels[i + 3] == 255)):
                    total += 1
        return total

    # Text fill, the dynamic 42 in <output>, the scripted moon and the
    # footer indicator set only after the canvas loop has drawn 42 stars.
    for color, bounds, minimum, label in [
        ("e8f4ff", (35, 122, 360, 276), 350, "title"),
        ("6be4d2", (37, 258, 92, 328), 12, "script result"),
        ("79edda", (570, 20, 711, 128), 80, "moon"),
        ("6be4d2", (40, 371, 71, 425), 15, "canvas indicator"),
    ]:
        if count(bytes.fromhex(color), *bounds) < minimum:
            raise ValueError(f"missing Chromium {label} pixels")
    return blob
