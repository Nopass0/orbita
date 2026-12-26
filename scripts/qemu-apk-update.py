#!/usr/bin/env python3
"""Exercise Android v2 signature verification on a fresh Orbita Phone.

Boot 1 downloads and installs Jot v1, then types and saves a note via DEX.
Boot 2 downloads a newer Jot from a loopback-only HTTP server. Test a real
upgrade, or use --reject to check refusal without losing the previous APK
or changing its private preferences. All fixtures were built in this repo.
"""
from http.server import ThreadingHTTPServer
from pathlib import Path
import runpy
import threading

import gui_fixture

HERE = Path(__file__).resolve().parent
web = runpy.run_path(str(HERE / "qemu-apk-web.py"))
android, tap, require = web["android"], web["tap"], web["require"]
fraction, primary = web["fraction"], web["default_action"]
jot, note, saved, state = web["jot"], web["note"], web["jot_saved"], web["jot_state"]
first = jot.with_name("Jot-v1.apk")
second = jot.with_name("Jot-v2.apk")
action = (204, 915, 465, 972)


def expect_write(persisted):
    return lambda name, value: persisted(name.removeprefix("/home/user/"), value)


def check_old(read):
    old = first.read_bytes()
    require(read(saved) == read(web["source"]) == old, "unexpected change to Jot v1")
    require(read(state) == note(old), "the old note was not preserved")


def rejection(frame):
    # Different certificate: error dialog. Altered content: read-only
    # package card. Neither has a primary Install/Update/Open button.
    def red(area):
        x0, y0, x1, y1 = area
        count = 0
        for y in range(y0, y1):
            for x in range(x0, x1):
                i = 3 * (480 * y + x)
                r, g, b = frame[i:i + 3]
                count += r > 145 and r > g + 42 and r > b + 28
        return count > 52
    return not primary(frame, action) and (red((14, 835, 247, 915)) or red((190, 410, 288, 530)))


def receive_update(phone, site, read, expect, key, line, reject):
    check_old(read)
    next_source = web["next_source"]
    require(read(next_source) is None, "unexpected second download at boot")
    site.body = second.read_bytes()
    if reject == "certificate":
        site.body = jot.read_bytes()  # Same package ID, different Android test certificate.
    elif reject == "content":
        altered = bytearray(site.body)
        altered[10] ^= 1  # ZIP timestamp, without changing manifest, DEX or resources.
        site.body = bytes(altered)
    site.endpoint = "/upgrade.apk"
    site.delivered.clear()
    home = phone.frame("reboot")
    tap(phone, 74, 337, 2)
    browser = phone.frame("restart-browser", lambda f: fraction(f, home, web["center"], 50) > 0.80)
    key("ctrl", "l")
    phone.settle()
    line(f"http://10.0.2.2:{site.server_port}{site.endpoint}")
    require(site.delivered.wait(40), "browser never requested the upgrade")
    phone.settle(2)
    offer = phone.frame("upgrade-offer", lambda f: fraction(f, browser, web["center"], 34) > 0.07
                        and primary(f, (123, 550, 357, 605)))
    require(read(next_source) is None, "response was saved without a tap")
    check_old(read)
    tap(phone, 239, 593, 2)
    expect(next_source, site.body)
    phone.frame("upgrade-saved", lambda f: fraction(f, offer, web["center"], 35) > 0.008)
    require(site.requests == ["/jot.apk", "/upgrade.apk"], "unexpected requests")
    check_old(read)
    tap(phone, 239, 593, 2)
    if reject:
        phone.frame("upgrade-rejected", rejection)
        tap(phone, 340, 944, 2)
        check_old(read)
        require(read(next_source) == site.body, "rejected download was changed")
        print("X86_64_APK_REJECT_" + reject.upper() + "_PASS", flush=True)
        return

    before = phone.frame("upgrade-confirm", lambda f: primary(f, action))
    check_old(read)
    tap(phone, 340, 944, 2)
    expect(saved, site.body)
    expect(state, note(site.body))
    updated = phone.frame("upgraded", lambda f: fraction(f, before, android["SHEET"], 35) > 0.022)
    require(read(web["source"]) == first.read_bytes(), "the original download changed")
    require(read(next_source) == read(saved) == site.body, "wrong replacement APK")
    # A second explicit tap is required before the new Activity can read its state.
    tap(phone, 340, 944, 2)
    typed = gui_fixture.gui["read_ppm"](phone.out / "typed.ppm")[2]
    blank = gui_fixture.gui["read_ppm"](phone.out / "blank.ppm")[2]
    phone.frame("restored-note", lambda f: fraction(f, updated, android["SHEET"]) > 0.07
                and web["jot_editor"](f)
                and fraction(f, typed, web["jot_field"], 35) < 0.008
                and fraction(f, blank, web["jot_field"], 35) > 0.012)
    print("X86_64_APK_SIGNED_UPDATE_PASS", flush=True)


def run(args):
    with ThreadingHTTPServer(("127.0.0.1", 0), web["Download"]) as site:
        site.body = first.read_bytes()
        site.installed, site.endpoint = saved, "/jot.apk"
        site.delivered, site.requests = threading.Event(), []
        site.followup = site.third_party = site.alias = False
        site.jot = True

        def launch(qmp, out, root, verifier, reboot=False):
            phone = android["Phone"](qmp, out, root)
            read = android["Disk"](root, verifier).read
            key, line, _, persisted = gui_fixture.actions(qmp, out, root, verifier, "update")
            if reboot:
                receive_update(phone, site, read, expect_write(persisted), key, line, args.reject)
            else:
                web["exercise"](phone, site, read, expect_write(persisted), key, line, False)
                check_old(read)
            android["check_log"](phone)

        thread = threading.Thread(target=site.serve_forever, daemon=True)
        thread.start()
        try:
            gui_fixture.run(args, launch, network=True, portrait=True, cpus=2,
                            reboot=lambda *a: launch(*a, reboot=True))
        finally:
            site.shutdown()
            thread.join(timeout=5)


if __name__ == "__main__":
    parser = gui_fixture.arguments(__doc__)
    parser.add_argument("--reject", choices=("certificate", "content"),
                        help="send a different signing certificate or alter the signed ZIP")
    run(parser.parse_args())
