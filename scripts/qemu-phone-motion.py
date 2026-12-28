#!/usr/bin/env python3
"""Check motion pace and the independent animation switch on a stock 480x1040 phone."""
from pathlib import Path
import runpy

from gui_fixture import arguments, gui, run

mobile = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
fraction, intensity = mobile["fraction"], mobile["intensity"]
PACE_X = {"calm": 104, "standard": 239, "fast": 374}
SWITCH = (398, 704, 442, 730)
PREVIEWS = (25, 150, 452, 252)


def controls(frame, pace, enabled):
    # Sample the dark theme's selection fill above the text. Check both
    # ends of the switch separately so a change to the row cannot pass.
    levels = {key: intensity(frame, (x-41, 759, x+41, 765)) for key, x in PACE_X.items()}
    left = intensity(frame, (404, 713, 412, 721))
    right = intensity(frame, (428, 713, 436, 721))
    return (levels[pace] > max(v for k, v in levels.items() if k != pace) + 16
            and (right - left if enabled else left - right) > 75
            and all(mobile["contrast"](frame, (x-48, 764, x+48, 786), 60) > 50
                    for x in PACE_X.values()))


def open_appearance(phone, home, prefix=""):
    phone.tap(294, 924)
    phone.settle(2)
    index = phone.frame(prefix + "settings", lambda f: fraction(f, home, mobile["GRID"]) > .45
                        and mobile["contrast"](f, (18, 408, 225, 452)) > 140)
    phone.tap(175, 435)
    phone.settle(2)
    phone.frame(prefix + "appearance", lambda f: fraction(f, index, PREVIEWS, 42) > .35)
    # The stock document has about 479 px of overflow. One drag reaches
    # the end without relying on inertial scrolling.
    phone.swipe(230, 910, 230, 175)
    phone.settle(2)
    return index


def verify_guest(phone):
    log = phone.log.read_text(errors="replace")
    mobile["verify_boot"](log)
    for marker in gui["GUEST_FAILURES"]:
        if marker in log:
            raise RuntimeError(f"guest failed: {marker}")


def exercise(qmp, out, root, _verifier):
    phone = mobile["Phone"](qmp, out, root)
    phone.settle(2)
    home = phone.frame("home", lambda f: mobile["contrast"](f, mobile["CLOCK"]) >= 70)
    index = open_appearance(phone, home)
    previous = phone.frame("default", lambda f: controls(f, "standard", True))
    old_pace, old_enabled = "standard", True

    def matches(frame):
        if not controls(frame, pace, enabled):
            return False
        # Require movement in both the old and new cell, with no movement
        # in the third cell or switch. Toggling must leave all cells alone.
        for key, x in PACE_X.items():
            delta = fraction(frame, previous, (x-53, 758, x+53, 792), 35)
            if key in (old_pace, pace) and old_pace != pace:
                if delta < .65:
                    return False
            elif delta > .04:
                return False
        delta = fraction(frame, previous, SWITCH, 50)
        return delta > .30 if enabled != old_enabled else delta < .04

    for name, pace, enabled in (
        ("calm", "calm", True),
        ("standard", "standard", True),
        ("fast", "fast", True),
        ("off-fast", "fast", False),
        ("off-calm", "calm", False),
        ("on-calm", "calm", True),
    ):
        if enabled != old_enabled:
            phone.tap(420, 717)
        else:
            phone.tap(PACE_X[pace], 775)
        phone.settle(2)
        previous = phone.frame(name, matches)
        old_pace, old_enabled = pace, enabled

    phone.tap(36, 71)
    phone.settle(2)
    phone.frame("back", lambda f: fraction(f, index, mobile["GRID"], 32) < .025)
    phone.swipe(236, 1035, 237, 650)
    phone.frame("home-again", lambda f: all(fraction(f, home, r) < .025
                                            for r in (mobile["GRID"], mobile["DOCK"])))
    open_appearance(phone, home, "return-")
    phone.frame("return-calm", lambda f: controls(f, "calm", True)
                and fraction(f, previous, (34, 699, 444, 800), 32) < .025)
    verify_guest(phone)


def reboot(qmp, out, root, _verifier):
    phone = mobile["Phone"](qmp, out, root)
    phone.settle(2)
    home = phone.frame("reboot-home", lambda f: mobile["contrast"](f, mobile["CLOCK"]) >= 70)
    open_appearance(phone, home, "reboot-")
    saved = gui["read_ppm"](out / "on-calm.ppm")[2]
    phone.frame("reboot-calm", lambda f: controls(f, "calm", True)
                and fraction(f, saved, (34, 699, 444, 800), 32) < .025)
    verify_guest(phone)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.set_defaults(efi=Path("target/orbita-vm-phone/x86_64-orbita-uefi/release/orbita-kernel.efi"))
    parser.add_argument("--reboot", action="store_true", help="also check Calm after a cold boot on the same disk")
    args = parser.parse_args()
    run(args, exercise, portrait=True, reboot=reboot if args.reboot else None)
    print("PHONE_MOTION_PASS", flush=True)
