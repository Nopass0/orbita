#!/usr/bin/env python3
"""Check the stock 480x1040 phone during a Home swipe, backtrack and cancellation."""
from pathlib import Path
import runpy

import gui_fixture

scripts = Path(gui_fixture.__file__).parent
mobile = runpy.run_path(str(scripts / "qemu-mobile.py"))
cards = runpy.run_path(str(scripts / "qemu-phone-tasks.py"))
fraction, indicator = mobile["fraction"], mobile["indicator"]
grid, dock = mobile["GRID"], mobile["DOCK"]
# The viewport reserves 50 and 54 pixels. A contact at 1027, dragged to 669,
# moves the centre up 76 px and reduces each dimension to about 79%.
LIFTED = (50, 73, 430, 812)
BODY = (18, 407, 454, 803)
PREVIEWS = (25, 150, 452, 252)


def same_settings(f, settings):
    return (fraction(f, settings, grid, 32) < .025
            and fraction(f, settings, BODY, 32) < .025)


def lifted(f, home, settings):
    # A stale foreground, a dirty indicator or a naked home screen must fail.
    if (fraction(f, settings, dock) < .35
            or fraction(f, home, grid) < .35
            or fraction(f, settings, BODY, 32) < .025):
        return False
    cropped = cards["signature"](f, LIFTED)
    original = cards["signature"](settings, cards["APP"])
    return cards["distance"](cropped, original) < 14


def exercise(qmp, out, root, _verifier):
    phone = mobile["Phone"](qmp, out, root)
    phone.settle(2)
    home = phone.frame("home", lambda f: mobile["contrast"](f, mobile["CLOCK"]) >= 70)
    phone.tap(294, 924)
    phone.settle(2)
    settings = phone.frame("settings", lambda f: fraction(f, home, grid) > .45
                           and mobile["contrast"](f, (18, 408, 225, 452)) > 140)

    # Stay away from the centre button. The contact must never become a
    # long press on the Home button, even on a slow software renderer.
    phone.move(116, 1027)
    phone.button(True)
    phone.settle()
    held = phone.frame("held", lambda f: indicator(f) >= 240 and same_settings(f, settings))
    phone.move(116, 669)
    phone.settle()
    phone.frame("lifted", lambda f: lifted(f, home, settings))
    phone.move(116, 1027)
    phone.settle()
    phone.frame("returned-held", lambda f: indicator(f) >= 240 and same_settings(f, held))
    # Release short of the 54 px Home threshold. Check that the whole
    # document is available and can still navigate after the cancellation.
    phone.move(116, 986)
    phone.settle()
    phone.button(False)
    phone.frame("released", lambda f: not indicator(f) and same_settings(f, settings))
    phone.tap(175, 435)
    phone.settle(2)
    phone.frame("appearance", lambda f: fraction(f, settings, PREVIEWS, 42) > .35)
    phone.swipe(236, 1035, 237, 650)
    phone.frame("home-again", lambda f: all(fraction(f, home, r) < .025 for r in (grid, dock)))
    log = phone.log.read_text(errors="replace")
    mobile["verify_boot"](log)
    for marker in gui_fixture.gui["GUEST_FAILURES"]:
        if marker in log:
            raise RuntimeError(f"guest failed: {marker}")
    print("PHONE_LIFT_PASS", flush=True)


if __name__ == "__main__":
    parser = gui_fixture.arguments(__doc__)
    parser.set_defaults(efi=Path("target/orbita-vm-phone/x86_64-orbita-uefi/release/orbita-kernel.efi"))
    gui_fixture.run(parser.parse_args(), exercise, portrait=True)
