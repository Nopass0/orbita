#!/usr/bin/env python3
"""Exercise the desktop browser with a loopback-only non-TLS fixture in QEMU.

The regular x86-64 EFI image is used with disposable virtual disks. A native
OrbitaFS reader checks the actual saved bytes, final address and bookmark.
Use qemu-https.py separately to verify the TLS path with a temporary test CA.
"""
import gzip
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import threading

from gui_fixture import actions, arguments, gui, run

PAGE = """<!doctype html>
<title>Orbita Observatory</title>
<h1>Orbita Observatory</h1>
<p style="color: #3685ff"><b>Station 05</b></p>
<p>Inside the observatory, a large telescope faces the evening sky.</p>
<h2>Tonight</h2>
<p>18:30  Open the dome</p>
<p>20:00  Watch the moon rise</p>
<p><a href="guide">Observation guide</a></p>
""".encode()


class Pages(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.received.append(self.path)
        if self.path == "/":
            self.send_response(302)
            self.send_header("Location", "/observatory/")
            self.send_header("Content-Length", "0")
            self.end_headers()
        elif self.path == "/observatory/":
            self.wfile.write(b"HTTP/1.1 103 Early Hints\r\n\r\n")
            body = gzip.compress(PAGE)
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=UTF-8")
            self.send_header("Content-Encoding", "gzip")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        else:
            self.send_error(404)


def exercise(qmp, out, root, server, verifier):
    serial = root / "serial.log"
    gui["wait_ready"](serial, "software", 100)
    gui["wait_for_gui_cycles"](serial, 1)
    log = serial.read_text(errors="replace")
    for marker in ["e1000 up", "paging: cr3 switched", "pointer = virtio-tablet"]:
        if marker not in log:
            raise RuntimeError(f"missing {marker}")

    key, command, capture, persisted = actions(qmp, out, root, verifier, "browser")
    base = f"http://10.0.2.2:{server.server_port}"
    url = (base + "/observatory/").encode()
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    command("open browser")
    start = capture("home")
    key("ctrl", "l")
    gui["wait_for_gui_cycles"](serial, 1)
    command(base + "/")
    persisted(".orbita-visited", url)
    if server.received != ["/", "/observatory/"]:
        raise RuntimeError(f"unexpected requests {server.received!r}")
    page = capture("page")
    if gui["sample_diff"](start, page) < 0.02:
        raise RuntimeError("document did not replace home")
    key("ctrl", "d")
    persisted(".orbita-bookmarks", url)
    key("ctrl", "s")
    saved = persisted(".orbita-downloads").decode().removeprefix("/home/user/")
    if not saved.startswith("Загрузки/") or saved.count("/") != 1:
        raise RuntimeError(f"invalid save location {saved}")
    persisted(saved, PAGE)
    key("ctrl", "j")
    downloads = capture("downloads")
    key("ctrl", "comma")
    prefs = capture("settings")
    if gui["sample_diff"](downloads, prefs) < 0.002:
        raise RuntimeError("library did not change")
    key("ctrl", "t")
    gui["wait_for_gui_cycles"](serial, 1)
    key("esc")
    capture("recent")
    key("ctrl", "shift", "a")
    overview = capture("tabs")
    key("ctrl", "1")
    gui["wait_for_gui_cycles"](serial, 1)
    key("esc")
    restored = capture("restored")
    if gui["sample_diff"](overview, restored) < 0.02 or gui["sample_diff"](page, restored) > 0.03:
        raise RuntimeError("restoring tab did not restore the original page")
    if server.received != ["/", "/observatory/"]:
        raise RuntimeError("switching tabs repeated the network request")
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest rebooted")
    print("verified one boot, one redirect, gzip, bookmark, download, library, tab restore")


def main():
    args = arguments(__doc__).parse_args()
    with ThreadingHTTPServer(("127.0.0.1", 0), Pages) as server:
        server.received = []
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            run(args, lambda qmp, out, root, reader: exercise(qmp, out, root, server, reader), network=True)
        finally:
            server.shutdown()
            worker.join(timeout=5)


if __name__ == "__main__":
    main()
