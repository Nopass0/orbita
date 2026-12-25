#!/usr/bin/env python3
"""Reorder and restore the phone's Control Center using touch across two cold boots."""
from pathlib import Path
import runpy

from gui_fixture import arguments, gui, run

mobile = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
Phone = mobile["Phone"]
fraction = mobile["fraction"]
FIRST = (36, 147, 105, 215)
SECOND = (266, 147, 335, 215)
THIRD = (30, 349, 110, 407)
PANEL = (28, 147, 450, 846)
EDITOR = (42, 255, 439, 796)


def open_center(qmp, out, root, prefix):
    phone = Phone(qmp, out, root)
    home = phone.frame(prefix + "home")
    phone.tap(430, 18)
    phone.settle(2)
    center = phone.frame(prefix + "panel", lambda f: fraction(f, home, PANEL, 24) > 0.34)
    return phone, center


def edit(phone, center, name):
    phone.tap(381, 91)
    phone.settle()
    return phone.frame(name, lambda f: fraction(f, center, EDITOR, 24) > 0.30)


def exercise(qmp, out, root, _):
    phone, panel = open_center(qmp, out, root, "")
    editor = edit(phone, panel, "editor")
    phone.move(422, 290)
    phone.button(True)
    for y in (317, 337, 365, 395, 418):
        phone.move(421, y)
    phone.button(False)
    phone.settle()
    phone.frame("draft", lambda f: all(fraction(f, editor, (43, y, 177, y+46), 29) > 0.09
                                        for y in (264, 326, 388)))
    phone.tap(427, 174)
    phone.settle(2)
    applied = phone.frame("applied", lambda f: all(fraction(f, panel, a, 57) > 0.25
                                                    for a in (FIRST, SECOND, THIRD)))
    edit(phone, applied, "edit-again")
    phone.tap(389, 289)  # disable the new first row
    phone.settle()
    phone.frame("hidden")
    phone.tap(427, 174)
    phone.settle()
    phone.frame("saved", lambda f: fraction(f, applied, FIRST, 55) > 0.25)
    phone.settle(2)


def reboot(qmp, out, root, _):
    phone, panel = open_center(qmp, out, root, "reboot-")
    saved = gui["read_ppm"](out / "saved.ppm")[2]
    original = gui["read_ppm"](out / "panel.ppm")[2]
    if fraction(panel, saved, PANEL, 32) >= 0.025:
        raise RuntimeError("previous order not restored on boot")
    edit(phone, panel, "reboot-editor")
    phone.tap(241, 884)
    phone.settle()
    phone.frame("defaults")
    phone.tap(427, 174)
    phone.settle(2)
    phone.frame("reset", lambda f: fraction(f, original, PANEL, 32) < 0.025)
    print("PHONE_CENTER_PERSISTENCE_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.set_defaults(efi=Path("target/orbita-vm-phone/x86_64-orbita-uefi/release/orbita-kernel.efi"))
    run(parser.parse_args(), exercise, portrait=True, reboot=reboot)
