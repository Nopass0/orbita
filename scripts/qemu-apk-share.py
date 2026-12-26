#!/usr/bin/env python3
"""Verify a pinned APK, download it to a fresh phone, then exercise SEND.

Only Orbita runs DEX. The host invokes Android's ApkVerifier on the APK as
data. The download boot only installs. DEX and clipboard operations happen
exclusively in the second, disconnected boot of the same disposable guest.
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
android, tap, require = web["android"], web["tap"], web["require"]
release, fraction, primary = web["release"], web["fraction"], web["default_action"]
apk = ("https://github.com/AbdurazaaqMohammed/CopyText/releases/download/1.0/CopyText.v1.0.apk",
       10_128, "6c17dc2eb92878710c265912429c0eec38cba0e45d3e06375cdfc95fbd3b41c8")
saved = "/home/user/Android/io.github.AbdurazaaqMohammed.copy.apk"
action = (204, 915, 465, 972)
field = (43, 260, 215, 318)


def pick_receiver(phone, key, *, release=False, at_home=False):
    # No launch from the install page. Use the editor on the home screen.
    mobile = android["mobile"]
    reference = "shortcut.ppm" if release else "home.ppm"
    home = gui_fixture.gui["read_ppm"](phone.out / reference)[2]
    if not at_home:
        phone.swipe(236, 1035, 237, 650)
    phone.frame("return", lambda f: fraction(f, home, mobile["GRID"]) < 0.025
                and fraction(f, home, mobile["DOCK"]) < 0.025)
    tap(phone, 404, 355, 2)
    editor = phone.frame("editor", lambda f: fraction(f, home, mobile["GRID"]) > 0.5)
    text = "https://example.org/" if release else "orbita 69"
    for char in text:
        key(*{" ": ("spc",), ":": ("shift", "semicolon"), "/": ("slash",),
              ".": ("dot",)}.get(char, (char,)))
    phone.settle(2)
    phone.frame("written", lambda f: fraction(f, editor, (10, 104, 300, 277), 28) > 0.002)
    key("ctrl", "a")
    phone.settle(2)
    selected = phone.frame("selection", lambda f: fraction(f, editor, (10, 104, 300, 277), 28) > 0.002)
    key("ctrl", "e")
    phone.settle(4)
    picker = phone.frame("picker", lambda f: fraction(f, selected, android["SHEET"], 22) > 0.10
                         and android["contrast"](f, (77, 934, 393, 994), 36) > 60)
    tap(phone, 240, 968, 4)
    return phone.frame("typed", lambda f: primary(f, action)
                       and fraction(f, picker, field, 35) > 0.1
                       and android["contrast"](f, field, 50) > 65)


def install(phone, site, read, expect, key, line):
    downloaded = web["download"](phone, site, read, expect, key, line, False)
    reviewed = phone.frame("review", lambda f: fraction(f, downloaded, android["SHEET"]) > 0.07
                           and primary(f, action))
    require(read(saved) is None, "review should not install a receiver")
    tap(phone, 340, 944, 2)
    expect(saved, site.body)
    phone.frame("installed", lambda f: fraction(f, reviewed, android["SHEET"], 35) > 0.022)
    require(read(saved) == read(web["source"]) == site.body, "installation changed the APK")
    android["check_log"](phone)


def exercise(phone, site, read, key, line, editor):
    require(read(saved) == read(web["source"]) == site.body, "package missing at cold boot")
    if editor:
        typed = pick_receiver(phone, key, at_home=True)
    else:
        installed = android["review"](phone, True)
        tap(phone, 340, 944, 2)
        blank = phone.frame("compose", lambda f: not primary(f, action)
                            and fraction(f, installed, android["CARD"], 35) > 0.12)
        tap(phone, 220, 292, 2)
        line("orbita 69")
        phone.settle(2)
        typed = phone.frame("typed", lambda f: primary(f, action) and fraction(f, blank, field, 35) > 0.02)
    tap(phone, 340, 944, 2)
    reply = phone.frame("reply", lambda f: primary(f, action) and fraction(f, typed, field, 35) > 0.07
                        and android["contrast"](f, (29, 293, 203, 331), 50) > 70)
    # Another explicit action is needed before any text reaches the system.
    tap(phone, 340, 944, 2)
    exported = phone.frame("exported", lambda f: not primary(f, action)
                           and fraction(f, reply, field, 35) > 0.07)
    tap(phone, 220, 292, 2)
    key("ctrl", "v")
    phone.settle(2)
    key("ret")
    phone.settle(2)
    # The application response must round-trip through the guest clipboard
    # exactly as rendered for the initial text. No host clipboard sharing.
    phone.frame("paste", lambda f: primary(f, action)
                and fraction(f, exported, field, 35) > 0.02
                and fraction(f, typed, field, 35) < 0.012)
    if editor:
        paste_in_editor(phone, key)
    require(read(saved) == read(web["source"]) == site.body, "installed package changed")
    require(site.requests == [site.endpoint], "unexpected network requests")
    android["check_log"](phone)
    print("X86_64_APK_COPYTEXT_SEND_PASS", flush=True)
    if editor:
        print("X86_64_APK_EDITOR_SEND_PASS", flush=True)
    print("X86_64_APK_COPYTEXT_COLD_PASS", flush=True)


def paste_in_editor(phone, key):
    # Switch back to the original application. Delete the source, then
    # paste the private DEX reply from the guest's clipboard into a blank
    # document. Compare only the glyph run, away from the blinking caret.
    reference = lambda name: gui_fixture.gui["read_ppm"](phone.out / (name + ".ppm"))[2]
    home, empty, written = (reference(name) for name in ("return", "editor", "written"))
    area = (13, 110, 94, 142)
    phone.swipe(236, 1035, 237, 650)
    phone.frame("home-again", lambda f: fraction(f, home, android["mobile"]["GRID"]) < 0.025)
    tap(phone, 404, 355, 3)
    phone.frame("document", lambda f: fraction(f, home, android["mobile"]["GRID"]) > 0.5
                and fraction(f, empty, area, 28) > 0.02)
    key("ctrl", "a")
    phone.settle(2)
    key("backspace")
    phone.settle(2)
    phone.frame("empty", lambda f: fraction(f, empty, area, 30) < 0.025
                and fraction(f, written, area, 30) > 0.04)
    key("ctrl", "v")
    phone.settle(2)
    phone.frame("pasted", lambda f: fraction(f, written, area, 30) < 0.012
                and fraction(f, empty, area, 30) > 0.04)


def run(args, source):
    with ThreadingHTTPServer(("127.0.0.1", 0), web["Download"]) as site:
        site.body, site.endpoint, site.installed = source.read_bytes(), "/copy.apk", saved
        site.delivered, site.requests = threading.Event(), []

        def guest(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            read = android["Disk"](root, verifier).read
            key, line, _, persisted = gui_fixture.actions(qmp, out, root, verifier, "share")
            install(phone, site, read,
                    lambda name, data: persisted(name.removeprefix("/home/user/"), data),
                    key, line)

        def offline(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            read = android["Disk"](root, verifier).read
            key, line, _, _ = gui_fixture.actions(qmp, out, root, verifier, "share")
            exercise(phone, site, read, key, line, args.editor)

        thread = threading.Thread(target=site.serve_forever, daemon=True)
        thread.start()
        try:
            gui_fixture.run(args, guest, network=True, portrait=True, cpus=2,
                            reboot=offline, offline_reboot=True)
        finally:
            site.shutdown()
            thread.join(timeout=5)


if __name__ == "__main__":
    parser = gui_fixture.arguments(__doc__)
    parser.add_argument("--editor", action="store_true",
                        help="share a selected line in the editor with the installed APK")
    parser.add_argument("--download", action="store_true", help="fetch only missing pinned fixtures")
    parser.add_argument("--verify-only", action="store_true", help="verify without starting a guest")
    parser.add_argument("--apksig", type=Path, help="Android apksig-8.8.2.jar")
    parser.add_argument("--apk", type=Path, help="original upstream CopyText 1.0 release")
    args = parser.parse_args()
    if not args.download and (args.apk is None or args.apksig is None):
        parser.error("supply --apk and --apksig or explicitly request --download")
    with tempfile.TemporaryDirectory(prefix="orbita-android-send-") as temp:
        folder = Path(temp).resolve()
        tool, source = folder / "apksig.jar", folder / "copy.apk"
        release["materialize"](release["APKSIG"], tool, args.apksig, args.download)
        release["materialize"](apk, source, args.apk, args.download)
        subprocess.run(["java", "-Xmx96m", "-cp", tool, HERE / "fixtures/VerifyTextReceiver.java",
                        source], cwd=folder, check=True, timeout=60)
        if not args.verify_only:
            run(args, source)
