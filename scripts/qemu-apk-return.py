#!/usr/bin/env python3
"""Exercise the Android launcher → private HTTPS page → same launcher path.

Only a local fixture is served. The reply is the synthetic word Ready.
No accounts, credentials, persistent trust changes or external services.
"""
from contextlib import ExitStack
from http.server import ThreadingHTTPServer
import os
from pathlib import Path
import runpy
import ssl
import subprocess
import tempfile
import threading

import gui_fixture

HERE = Path(__file__).resolve().parent
pin = runpy.run_path(str(HERE / "qemu-apk-pin.py"))
probe = runpy.run_path(str(HERE / "qemu-apk-https.py"))
web, android = pin["web"], pin["android"]
tap, require = web["tap"], web["require"]
fraction, primary = web["fraction"], web["default_action"]
fixture = pin["FIXTURES"] / "returning/Returning.apk"
installed = "/home/user/Android/dev.orbita.returning.apk"
page = ("/complete?redirect_uri=dev.orbita.returning%3A%2F%2Fcallback%2Ffinish"
        "&state=DemoRequest123456")
html = b"""<!doctype html><html><head><title>Orbita app test</title>
<style>
body{padding:24px;background:#122034;color:#eef5ff}
a{display:block;margin:20px 0;padding:20px;background:#19b896;color:#081420}
</style></head><body>
<h1>Browser round trip</h1><p>This is a local test.</p>
<a href="dev.orbita.returning://callback/finish?state=DemoRequest000000&amp;result=Wrong">Invalid reply</a>
<a href="dev.orbita.returning://callback/finish?state=DemoRequest123456&amp;result=Ready">Return to app</a>
</body></html>"""


class Page(probe["SecureDownload"]):
    def log_message(self, *_):
        pass

    def do_GET(self):
        self.server.requests.append(self.path)
        require(self.request.version() == "TLSv1.3", "expected TLS 1.3")
        require(self.request.selected_alpn_protocol() == "http/1.1", "expected HTTP/1.1")
        require(self.headers["Host"] == "10.0.2.101", "unexpected host")
        require(self.path == page, "unexpected TLS navigation")
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(html)))
        self.end_headers()
        self.wfile.write(html)
        self.server.delivered.set()


def links(frame):
    return pin["bands"](frame, 311, 82, 879,
                        lambda r, g, b: r < 69 and 156 <= g <= 209 and 123 <= b <= 181)


def exercise(phone, site, peer, read, expect, key, line):
    saved = web["download"](phone, site, read, expect, key, line, False)
    action = pin["content"]["action"]
    review = phone.frame("review", lambda f: primary(f, action)
                         and fraction(f, saved, android["SHEET"]) > .07)
    tap(phone, 340, 944, 2)
    expect(installed, site.body)
    phone.frame("installed", lambda f: fraction(f, review, android["SHEET"], 35) > .022)
    tap(phone, 340, 944, 3)
    initial = phone.frame("initial", lambda f: len(pin["buttons"](f)) == 1 and not primary(f, action))
    row = pin["buttons"](initial)[0]
    before = read("/home/user/.orbita-visited")
    tap(phone, 240, row, 3)
    opening = phone.frame("open-consent", lambda f: web["link_action"](f) is not None)
    require(not peer.requests, "HTTPS navigation before approval")
    tap(phone, 332, web["link_action"](opening), 3)
    require(peer.delivered.wait(40), "browser did not fetch the local page")
    phone.settle(3)
    rendered = phone.frame("private-page", lambda f: len(links(f)) == 2)
    wrong, correct = links(rendered)
    tap(phone, 178, wrong, 3)
    phone.frame("rejected", lambda f: links(f) == [wrong, correct] and not web["link_action"](f))
    require(read("/home/user/.orbita-visited") == before, "private page leaked to visited history")
    tap(phone, 179, correct, 3)
    reply = phone.frame("reply-consent", lambda f: not links(f) and web["link_action"](f) is not None)
    phone.settle(3)
    phone.frame("waiting", lambda f: web["link_action"](f) == web["link_action"](reply))
    tap(phone, 331, web["link_action"](reply), 3)
    label = (39, row - 100, 300, row - 28)
    ready = phone.frame("ready", lambda f: pin["buttons"](f) == [row]
                        and fraction(f, initial, label, 25) > .007)
    tap(phone, 240, row, 3)
    phone.frame("back", lambda f: pin["buttons"](f) == [row]
                and fraction(f, initial, label, 25) < .002 and fraction(f, ready, label, 25) > .007)
    require(peer.requests == [page], "unexpected network request")
    require(site.requests == [site.endpoint], "unexpected package request")
    require(read(installed) == site.body, "package was replaced")
    require(read("/home/user/.orbita-visited") == before, "callback leaked to history")
    android["check_log"](phone)
    print("APK_BROWSER_RETURN_TLS13_PASS", flush=True)


def run(args, folder):
    with ExitStack() as stack:
        site = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), web["Download"]))
        site.body, site.endpoint, site.installed = fixture.read_bytes(), "/returning.apk", installed
        peer = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), Page))
        peer.context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        peer.context.minimum_version = ssl.TLSVersion.TLSv1_3
        peer.context.set_alpn_protocols(["http/1.1"])
        peer.context.load_cert_chain(folder / "valid.pem", folder / "valid.key")
        for server in [site, peer]:
            server.delivered, server.requests = threading.Event(), []
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            stack.callback(thread.join, timeout=4)
            stack.callback(server.shutdown)

        def guest(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            disk = android["Disk"](root, verifier, source=web["source"], example=fixture, saved=installed)
            key, line, _, check = gui_fixture.actions(qmp, out, root, verifier, "return")
            exercise(phone, site, peer, disk.read,
                     lambda path, data: check(path.removeprefix("/home/user/"), data), key, line)

        gui_fixture.run(args, guest, network=True, portrait=True, cpus=2, tls_peer_port=peer.server_port)


if __name__ == "__main__":
    parser = gui_fixture.arguments(__doc__)
    parser.add_argument("--tls-fixture", type=Path,
                        help="directory with synthetic valid.pem and valid.key for a matching --efi probe")
    args = parser.parse_args()
    if args.tls_fixture:
        run(args, args.tls_fixture)
    else:
        with tempfile.TemporaryDirectory(prefix="orbita-local-return-") as work:
            folder = Path(work).resolve()
            probe["certificates"](folder)
            build = folder / "build"
            subprocess.run(["cargo", "kernel", "--locked", "--features", "phone,orbita-net/https-probe",
                            "--target-dir", build], cwd=HERE.parent, check=True,
                           env=dict(os.environ, ORBITA_HTTPS_PROBE_DER=str(folder / "ca.der")))
            args.efi = build / "x86_64-orbita-uefi/release/orbita-kernel.efi"
            run(args, folder)
