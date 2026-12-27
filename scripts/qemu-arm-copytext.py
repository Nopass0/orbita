#!/usr/bin/env python3
"""Install the original CopyText 1.0, then send an editor selection on ARM64.

The host verifies local, pinned inputs. Only the first boot has a NIC and a
loopback HTTP server. The second boot runs the receiver in Orbita's EL0,
then saves the pasted response from the editor on the same temporary disk.
"""
from http.server import ThreadingHTTPServer
from pathlib import Path
import re
import runpy
import subprocess
import tempfile
import threading

from arm_fixture import EVENT, Guest, arm, arguments, check_native, parse, require
from orbita_disk import create

HERE = Path(__file__).resolve().parent
share = runpy.run_path(str(HERE / "qemu-apk-share.py"))
web, android, release = share["web"], share["android"], share["release"]
tap, fraction, primary = share["tap"], share["fraction"], share["primary"]
ACTION, FIELD, INSTALLED = share["action"], share["field"], share["saved"]
DOCUMENT = "/home/user/Документы/без имени.txt"
TEXT = b"orbita 69"  # The selection typed by pick_receiver.


def verified(args, root):
    apk, jar = root / "copy.apk", root / "apksig.jar"
    release["materialize"](share["apk"], apk, args.apk, False)
    release["materialize"](release["APKSIG"], jar, args.apksig, False)
    subprocess.run(["java", "-Xmx96m", "-cp", jar, HERE / "fixtures/VerifyTextReceiver.java",
                    apk], cwd=root, check=True, timeout=60)
    return apk.read_bytes()


def check_boot(text, *, online):
    require(text.count("Orbita Phone ARM64 EL1") == 1, "unexpected ARM64 reset")
    for marker in ("panic", "ARM64 fault", "disk error", "incomplete", "flushed=false"):
        require(marker not in text, f"guest error: {marker}")
    lines = text.splitlines()
    restores = [s for s in lines if s.startswith("ARM64 OrbitaFS restored=")]
    count = "0" if online else "[1-9][0-9]*"
    require(len(restores) == 1 and re.fullmatch(f"ARM64 OrbitaFS restored={count} failed=0",
                                               restores[0]), "unexpected OrbitaFS restore")
    for marker in ("virtio-net", "DHCP bound"):
        require(text.count(marker) == int(online), f"unexpected network state: {marker}")
    expected = [f"ARM64 HTTP status=200 bytes={share['apk'][1]}"] if online else []
    require([s for s in lines if s.startswith("ARM64 HTTP ")] == expected,
            "unexpected HTTP traffic")
    if not online:
        check_reply(text)
    check_native(text, review_only=online)


def check_reply(text):
    # This pinned receiver has exactly one constructor and one synchronous
    # onCreate. The x86 and ARM compilers meter the same DEX operations.
    events = [tuple(map(int, m.groups())) for line in text.splitlines()
              if (m := EVENT.fullmatch(line))]
    require(len(events) == 2 and events[0][0] == events[1][0]
            and [event[1:] for event in events] == [(2, 2), (22, 30)],
            f"unexpected CopyText constructor/onCreate events: {events}")


def unchanged(guest, apk):
    require(guest.read(web["source"]) == guest.read(INSTALLED) == apk,
            "downloaded or installed CopyText differs from the verified release")
    require(guest.read(web["index"]) == web["source"].encode(), "unexpected download index")


def install(args, root, apk):
    with ThreadingHTTPServer(("127.0.0.1", 0), web["Download"]) as site:
        site.body, site.endpoint, site.installed = apk, "/copy.apk", INSTALLED
        site.delivered, site.requests = threading.Event(), []
        thread = threading.Thread(target=site.serve_forever, daemon=True)
        thread.start()
        try:
            with arm["boot"](args, root, "copytext-install", site) as base:
                guest = Guest(args, root, base)
                base.wait_for("ARM64 DHCP bound")
                phone = guest.phone
                phone.settle()
                saved = web["download"](phone, site, guest.read,
                                        lambda path, data: guest.expect(path, lambda b: b == data),
                                        guest.key, guest.line, False)
                review = phone.frame("review", lambda f: primary(f, ACTION)
                                     and fraction(f, saved, android["SHEET"]) > 0.07)
                require(guest.read(INSTALLED) is None, "installed before confirmation")
                tap(phone, 340, 944, 2)
                guest.expect(INSTALLED, lambda b: b == apk)
                phone.frame("installed", lambda f: fraction(f, review, android["SHEET"], 35) > 0.022)
                unchanged(guest, apk)
        finally:
            site.shutdown()
            thread.join(timeout=5)
        require(site.requests == [site.endpoint], "unexpected browser requests")
    check_boot(base.log.read_text(errors="replace"), online=True)


def offline(args, root, apk):
    (root / "serial.log").write_bytes(b"")
    with arm["boot"](args, root, "copytext-offline") as base:
        guest = Guest(args, root, base)
        phone = guest.phone
        phone.settle()
        unchanged(guest, apk)
        typed = share["pick_receiver"](phone, guest.key, at_home=True)
        check_native(base.log.read_text(errors="replace"), review_only=True)
        tap(phone, 340, 944, 2)
        reply = phone.frame("reply", lambda f: primary(f, ACTION)
                            and fraction(f, typed, FIELD, 35) > 0.07
                            and android["contrast"](f, (29, 293, 203, 331), 50) > 70)
        check_reply(base.log.read_text(errors="replace"))
        # A separate tap exports the private reply to the guest clipboard.
        tap(phone, 340, 944, 2)
        exported = phone.frame("exported", lambda f: not primary(f, ACTION)
                               and fraction(f, reply, FIELD, 35) > 0.07)
        tap(phone, 220, 292, 2)
        guest.key("ctrl", "v")
        phone.settle(2)
        guest.key("ret")
        phone.settle(2)
        phone.frame("paste", lambda f: primary(f, ACTION)
                    and fraction(f, exported, FIELD, 35) > 0.02
                    and fraction(f, typed, FIELD, 35) < 0.012)
        share["paste_in_editor"](phone, guest.key)
        require(guest.read(DOCUMENT) is None, "unexpected existing document")
        guest.key("ctrl", "s")
        guest.expect(DOCUMENT, lambda b: b == TEXT)
        phone.settle()
        phone.frame("document-saved")
    check_boot(base.log.read_text(errors="replace"), online=False)
    unchanged(guest, apk)
    require(guest.read(DOCUMENT) == TEXT, "wrong editor bytes after shutdown")
    print(f"ARM64_APK_COPYTEXT_COLD_PASS apk={len(apk)} text={len(TEXT)}", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--apk", type=Path, required=True, help="original CopyText 1.0 release")
    parser.add_argument("--apksig", type=Path, required=True, help="Android apksig-8.8.2.jar")
    options = parse(parser)
    with tempfile.TemporaryDirectory(prefix="orbita-arm-copytext-") as tmp:
        folder = Path(tmp).resolve()
        body = verified(options, folder)
        create(folder / "phone.img", 32)
        install(options, folder, body)
        offline(options, folder, body)
