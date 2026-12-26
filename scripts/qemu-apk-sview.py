#!/usr/bin/env python3
"""Verify the upstream sView URL opener and exercise its real DEX in Orbita.

Networked boot only installs the pinned APK. The second boot has no network
device and uses a fixed editor selection. No host clipboard or URL handler.
"""
from http.server import ThreadingHTTPServer
from pathlib import Path
import runpy
import subprocess
import tempfile
import threading

import gui_fixture

HERE = Path(__file__).resolve().parent
share = runpy.run_path(str(HERE / "qemu-apk-share.py"))
web, android = share["web"], share["android"]
tap, require, release = share["tap"], share["require"], share["release"]
fraction, primary = share["fraction"], share["primary"]
APK = ("https://github.com/JackDesBwa/sViewURL/releases/download/v3/sViewURL.apk",
       20_814, "a68501fd8a7fef120bc2b6dc122f0bb8eb7924679ed1b12a45b1547cf85b8950")
SAVED = "/home/user/Android/org.desbwa.sviewurl.apk"
TOP = (120, 220, 360, 410)
LOW = (120, 603, 360, 797)
MESSAGE = (86, 864, 394, 913)


def buttons(data):
    def colored(y):
        i = 3 * (480 * y + 92)
        r, g, b = data[i:i + 3]
        return b > g + 14 and b > r + 25 and 42 <= b < 110
    return all(colored(y) for y in (196, 416, 612, 842)) and all(
        android["contrast"](data, box, 60) > 115 for box in (TOP, LOW))


def instruction(frame):
    # With no private clipboard, the upstream launcher gives a multi-line
    # explanation. A single truncated row used to pass a contrast check.
    lines = height = 0
    for y in range(427, 620):
        strip = frame[3 * (480 * y + 44) + 1:3 * (480 * y + 425):3]
        height = height + 1 if sum(value > 152 for value in strip) > 4 else 0
        if height == 7:
            lines += 1
    return 2 <= lines <= 4


def exercise(phone, key, read, site):
    def unchanged():
        require(read(web["source"]) == read(SAVED) == site.body, "changed guest APK")
        require(site.requests == [site.endpoint], "unexpected network activity")

    unchanged()
    reviewed = web["open_review"](phone, site)
    tap(phone, 340, 944, 3)
    phone.frame("main", lambda f: not primary(f, share["action"])
                and fraction(f, reviewed, android["CARD"], 34) > 0.15
                and instruction(f))
    typed = share["pick_receiver"](phone, key, release=True)
    tap(phone, 340, 944, 3)
    sent = phone.frame("sent", lambda f: not primary(f, share["action"])
                       and fraction(f, typed, android["CARD"], 32) > 0.13 and buttons(f))
    # Both unmodified listeners request a specific com.sview component.
    # It is not installed. No implicit launch, persistence or browser fallback.
    for name, y in [("image", 317), ("movie", 690)]:
        phone.tap(238, y)
        warning = phone.frame(name, lambda f: buttons(f)
                              and android["contrast"](f, MESSAGE, 50) > 90
                              and fraction(f, sent, MESSAGE, 20) > 0.02)
        phone.frame(name + "-returned", lambda f: buttons(f)
                    and fraction(f, sent, MESSAGE, 20) < 0.01
                    and fraction(f, warning, MESSAGE, 20) > 0.02)
    unchanged()
    android["check_log"](phone)
    print("X86_64_APK_SVIEW_INTERACTIVE_SEND_PASS", flush=True)


def run(args, apk):
    with ThreadingHTTPServer(("127.0.0.1", 0), web["Download"]) as site:
        site.body, site.endpoint, site.installed = apk.read_bytes(), "/sview.apk", SAVED
        site.third_party, site.home_icon, site.followup = True, True, None
        site.delivered, site.requests = threading.Event(), []

        def install(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            disk = android["Disk"](root, verifier, source=web["source"], example=apk, saved=SAVED)
            key, line, _, check = gui_fixture.actions(qmp, out, root, verifier, "sview")
            web["exercise"](phone, site, disk.read,
                            lambda name, data: check(name.removeprefix("/home/user/"), data),
                            key, line, False)
            android["check_log"](phone)

        def offline(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            read = android["Disk"](root, verifier, source=web["source"], example=apk, saved=SAVED).read
            key, _, _, _ = gui_fixture.actions(qmp, out, root, verifier, "sview")
            exercise(phone, key, read, site)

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
    parser.add_argument("--apk", type=Path, help="sViewURL v3 from GitHub Releases")
    parser.add_argument("--apksig", type=Path, help="Android apksig-8.8.2.jar")
    parser.add_argument("--download", action="store_true", help="fetch only missing pinned files")
    parser.add_argument("--verify-only", action="store_true", help="check signatures without QEMU")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="orbita-sview-") as work:
        folder = Path(work).resolve()
        apk, jar = folder / "sview.apk", folder / "apksig.jar"
        release["materialize"](APK, apk, args.apk, args.download)
        release["materialize"](release["APKSIG"], jar, args.apksig, args.download)
        subprocess.run(["java", "-Xmx96m", "-cp", jar, HERE / "fixtures/VerifyStoreApk.java",
                        "sview", apk], cwd=folder, timeout=60, check=True)
        if not args.verify_only:
            run(args, apk)


if __name__ == "__main__":
    main()
