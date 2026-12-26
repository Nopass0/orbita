#!/usr/bin/env python3
"""Exercise the Android WebView bridge in an Orbita Phone guest.

The local app opens a temporary site only after a tap. With --qrman an
unmodified, pinned third-party APK launches in the guest, but the test
declines its request for a connection to the public internet.
"""
from http.server import ThreadingHTTPServer
from pathlib import Path
import runpy
import subprocess
import tempfile
import threading

import gui_fixture

HERE = Path(__file__).resolve().parent
web = runpy.run_path(str(HERE / "qemu-apk-web.py"))
release, android = web["release"], web["android"]
tap, require = web["tap"], web["require"]
fraction, primary = web["fraction"], web["default_action"]
fixture = HERE.parent / "crates/orbita-apk/tests/web/Web.apk"
qrman = ("https://github.com/bramaudi/small-apk/releases/download/v1.0/app-release.apk",
         17_451, "b2ea6b08a6778e2f74d88e5c608bfadac3bd02e7a2c32e2d599d4fe45c68ca02")
action = (204, 915, 465, 972)
page = """<!doctype html>
<html lang="ru"><head><meta charset="utf-8"><title>Обмен с Android</title>
<style>
body { background: #f3f7ff; color: #172749; padding: 20px; }
h1 { font-size: 30px; color: #142a53; }
p { font-size: 17px; line-height: 1.5; }
section { background: #1a53a4; border-radius: 20px; padding: 16px; }
section p { color: white; }
b { color: #265cca; }
</style></head><body>
<b>Orbita WebView</b>
<h1>Связь с приложением</h1>
<p>Страница читает ответ локального сервера и передаёт его в Android.</p>
<section><p>JavaScript → WebChromeClient</p>
<p>Сообщение появится внутри приложения.</p></section>
<script>
sessionStorage.setItem("local", "answer");
fetch("/" + sessionStorage.getItem("local"))
  .then(response => response.text()).then(text => alert(text));
</script></body></html>""".encode()


class Site(web["Download"]):
    def do_GET(self):
        if self.path not in ("/index.html", "/answer") or self.server.external:
            return super().do_GET()
        self.server.requests.append(self.path)
        if self.path == "/answer":
            self.server.waiting.set()
            if not self.server.allow.wait(30):
                self.send_error(408)
                return
            kind, data = "text/plain", "Связь установлена".encode()
        else:
            kind, data = "text/html", page
        self.send_response(200)
        self.send_header("Content-Type", kind + "; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def exercise(phone, site, read, expect, key, line):
    saved = site.installed
    downloaded = web["download"](phone, site, read, expect, key, line, False)
    review = phone.frame("review", lambda f: fraction(f, downloaded, android["SHEET"]) > 0.07
                         and primary(f, action))
    require(read(saved) is None, "review must not install")
    tap(phone, 340, 944, 2)
    expect(saved, site.body)
    phone.frame("installed", lambda f: fraction(f, review, android["SHEET"], 35) > 0.022)
    require(site.requests == [site.endpoint], "installation opened the WebView")
    tap(phone, 340, 944, 2)
    prompt = phone.frame("consent", web["link_action"])
    require(site.requests == [site.endpoint], "loadUrl skipped consent")
    pos = web["link_action"](prompt)
    if site.external:
        tap(phone, 126, pos, 2)
        phone.frame("cancelled", lambda f: not web["link_action"](f)
                    and fraction(f, prompt, (20, 240, 454, 715), 28) > 0.06)
        require(site.requests == [site.endpoint], "a declined view navigated")
        marker = "X86_64_APK_QRMAN_WEBVIEW_DECLINED_PASS"
    else:
        tap(phone, 340, pos)
        require(site.waiting.wait(40), "no same-origin fetch from the embedded script")
        try:
            before = phone.frame("surface")
        finally:
            site.allow.set()
        phone.frame("callback", lambda f: fraction(f, before, (74, 885, 405, 963), 46) > 0.12)
        require(site.requests == [site.endpoint, "/index.html", "/answer"],
                f"unexpected requests: {site.requests}")
        marker = "X86_64_APK_WEBVIEW_SCRIPT_PASS"
    require(read(saved) == read(web["source"]) == site.body, "APK changed")
    android["check_log"](phone)
    print(marker, flush=True)


def run(args, apk):
    # The local test Activity contains the loopback host URL as an ordinary
    # DEX string. Do not substitute a different origin in the browser.
    with ThreadingHTTPServer(("127.0.0.1", 0 if args.qrman else 8964), Site) as site:
        package = "id.my.bramaudi.smallapk" if args.qrman else "dev.orbita.web"
        site.installed = f"/home/user/Android/{package}.apk"
        site.external, site.body, site.endpoint = args.qrman, apk.read_bytes(), "/web.apk"
        site.delivered, site.requests = threading.Event(), []
        site.waiting, site.allow = threading.Event(), threading.Event()

        def guest(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            read = android["Disk"](root, verifier).read
            key, line, _, persisted = gui_fixture.actions(qmp, out, root, verifier, "webview")
            exercise(phone, site, read, lambda name, data: persisted(name.removeprefix("/home/user/"), data),
                     key, line)

        thread = threading.Thread(target=site.serve_forever, daemon=True)
        thread.start()
        try:
            gui_fixture.run(args, guest, network=True, portrait=True, cpus=2)
        finally:
            site.allow.set()
            site.shutdown()
            thread.join(timeout=5)


if __name__ == "__main__":
    parser = gui_fixture.arguments(__doc__)
    parser.add_argument("--qrman", action="store_true", help="launch QRMan but decline networking")
    parser.add_argument("--download", action="store_true", help="fetch missing pinned prerequisites")
    parser.add_argument("--verify-only", action="store_true", help="check QRMan without booting")
    parser.add_argument("--apk", type=Path, help="original qrman release APK")
    parser.add_argument("--apksig", type=Path, help="Android apksig-8.8.2.jar")
    args = parser.parse_args()
    if not args.qrman:
        if args.apk or args.apksig or args.download or args.verify_only:
            parser.error("external inputs require --qrman")
        run(args, fixture)
    else:
        if not args.download and not (args.apk and args.apksig):
            parser.error("supply --apk and --apksig or explicitly request --download")
        with tempfile.TemporaryDirectory(prefix="orbita-webview-") as temp:
            folder = Path(temp).resolve()
            tool, source = folder / "apksig.jar", folder / "qrman.apk"
            release["materialize"](release["APKSIG"], tool, args.apksig, args.download)
            release["materialize"](qrman, source, args.apk, args.download)
            subprocess.run(["java", "-Xmx96m", "-cp", tool, HERE / "fixtures/VerifyApk.java",
                            source, "--qrman"], cwd=folder, check=True, timeout=60)
            if not args.verify_only:
                run(args, source)
