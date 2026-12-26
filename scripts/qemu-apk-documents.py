#!/usr/bin/env python3
"""Install a pinned Android file-manager shortcut in Orbita Phone.

Only the guest accesses the loopback HTTP fixture. The unmodified APK runs
after a cold restart with no network device. Compare its hand-off against a
direct launch of native Files, using the exact same disk and screen size.
"""
from http.server import ThreadingHTTPServer
from pathlib import Path
import runpy
import subprocess
import tempfile
import threading

import gui_fixture

HERE = Path(__file__).resolve().parent
content = runpy.run_path(str(HERE / "qemu-apk-content.py"))
web, bands = content["web"], content["bands"]
android, release, require = web["android"], web["release"], web["require"]
tap, fraction, primary = web["tap"], web["fraction"], web["default_action"]

APK = ("https://github.com/surf5726/documentsui-shortcut/releases/download/"
       "v1.0.8/app-release.apk",
       152_813, "c919f9287477b0fb5af601ff0b5c296a51d0cde5f443100a66a7ba71ddd127bd")
SAVED = "/home/user/Android/com.documentsui.shortcut.apk"
CONTROL = (244, 562, 448, 709)
TOOLBAR = (21, 56, 456, 177)
DIRECTORY = (20, 187, 460, 723)


def guest(args, apk):
    with ThreadingHTTPServer(("127.0.0.1", 0), web["Download"]) as site:
        site.body, site.endpoint, site.installed = apk.read_bytes(), "/documents.apk", SAVED
        site.third_party, site.home_icon, site.followup = True, True, None
        site.delivered, site.requests = threading.Event(), []

        def install(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            read = android["Disk"](root, verifier, source=web["source"], example=apk, saved=SAVED).read
            key, line, _, check = gui_fixture.actions(qmp, out, root, verifier, "documents")
            web["exercise"](phone, site, read,
                            lambda name, data: check(name.removeprefix("/home/user/"), data),
                            key, line, False)
            # Capture a reference by tapping Files in the native dock. The
            # package has not been launched and must not handle this tap.
            empty = gui_fixture.gui["read_ppm"](out / "home.ppm")[2]
            phone.swipe(236, 1035, 237, 650)
            home = phone.frame("launcher", lambda f: fraction(f, empty, android["mobile"]["DOCK"]) < 0.025
                               and fraction(f, empty, (35, 672, 113, 750), 30) > 0.16)
            tap(phone, 185, 956, 4)
            phone.frame("native-files", lambda f: fraction(f, home, DIRECTORY, 45) > 0.6
                        and android["contrast"](f, TOOLBAR, 50) > 250
                        and android["contrast"](f, DIRECTORY, 50) > 500)
            android["check_log"](phone)

        def offline(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            read = android["Disk"](root, verifier, source=web["source"], example=apk, saved=SAVED).read
            require(read(web["source"]) == read(SAVED) == site.body, "changed guest release")
            reference = gui_fixture.gui["read_ppm"](out / "native-files.ppm")[2]
            web["open_review"](phone, site)
            tap(phone, 340, 944, 3)
            prompt = phone.frame("permission", lambda f: primary(f, CONTROL)
                                 and fraction(f, reference, DIRECTORY, 30) > 0.03)
            rows = bands(prompt, 399, 562, 709, lambda r, g, b: b > 170 and b > g + 40 and b > r + 65)
            require(len(rows) == 1, "missing trusted Open decision")
            tap(phone, 351, rows[0], 3)
            shown = phone.frame("files", lambda f: fraction(f, reference, TOOLBAR, 25) < 0.01
                                and fraction(f, reference, DIRECTORY, 25) < 0.012)
            require(site.requests == [site.endpoint], "unexpected requests")
            require(read(web["source"]) == read(SAVED) == site.body, "APK changed during dispatch")
            android["check_log"](phone)
            print("Files vs native changed fraction at threshold 25",
                  fraction(shown, reference, DIRECTORY, 25), flush=True)
            print("X86_64_APK_DOCUMENTS_CONTRACT_PASS", flush=True)

        host = threading.Thread(target=site.serve_forever, daemon=True)
        host.start()
        try:
            gui_fixture.run(args, install, network=True, portrait=True, cpus=2,
                            reboot=offline, offline_reboot=True)
        finally:
            site.shutdown()
            host.join(timeout=3)


def main():
    parser = gui_fixture.arguments(__doc__)
    parser.add_argument("--apk", type=Path, help="DocumentsUI Shortcut v1.0.8")
    parser.add_argument("--apksig", type=Path, help="Android apksig-8.8.2.jar")
    parser.add_argument("--download", action="store_true", help="fetch missing pinned files")
    parser.add_argument("--verify-only", action="store_true", help="check signatures without QEMU")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="orbita-documents-") as work:
        folder = Path(work).resolve()
        apk, jar = folder / "documents.apk", folder / "apksig.jar"
        release["materialize"](APK, apk, args.apk, args.download)
        release["materialize"](release["APKSIG"], jar, args.apksig, args.download)
        subprocess.run(["java", "-Xmx128m", "-cp", jar, HERE / "fixtures/VerifyStoreApk.java",
                        "documents", apk], cwd=folder, timeout=60, check=True)
        if not args.verify_only:
            guest(args, apk)


if __name__ == "__main__":
    main()
