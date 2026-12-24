#!/usr/bin/env python3
"""Touch the live style editor, then prove its validated preferences survive a cold boot."""
from pathlib import Path
import colorsys
import runpy
import subprocess
import time
import zlib

from gui_fixture import arguments, gui, run

mobile = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
Phone, fraction = mobile["Phone"], mobile["fraction"]
ICONS = (36, 322, 445, 404)
LOWER = (40, 575, 440, 980)
COLOR = (59, 760, 419, 842)


def check_record(root, tool):
    deadline = time.monotonic() + 35
    while time.monotonic() < deadline:
        result = subprocess.run([tool, "read", root / "disk.img", "/etc/orbita-desktop.dat"],
                                check=False, capture_output=True, timeout=5)
        raw = result.stdout
        if result.returncode == 0 and len(raw) == 72 and raw.startswith(b"OBDP\x06\x07") \
                and zlib.crc32(raw[:-4]) == int.from_bytes(raw[-4:], "little"):
            hue = int.from_bytes(raw[64:66], "little")
            if raw[16] == 1 and raw[62] == 2 and 289 <= hue <= 318 and 64 <= raw[66] <= 78 \
                    and 62 <= raw[61] <= 74 and 81 <= raw[63] <= 90:
                print(f"verified tone=dark hue={hue} saturation={raw[66]} glass={raw[61]} size={raw[63]}", flush=True)
                return
        time.sleep(0.25)
    raise AssertionError(f"unexpected saved preferences: {raw[:72].hex()}")


def sample(p, root, verifier, start):
    """Check the actual wallpaper under a finger against the committed HSV pair."""
    p.tap(54, 505)
    p.settle(2)
    plain = p.frame("pipette", lambda f: fraction(f, start, LOWER, 46) > 0.64)
    x, y = 122, 773
    i = 3 * (y * 480 + x)
    hue, sat, _ = colorsys.rgb_to_hsv(*(channel / 255 for channel in plain[i:i+3]))
    p.move(260, 230)
    p.button(True)
    p.move(x, y)
    p.settle()
    p.frame("loupe", lambda f: fraction(f, plain, (79, 645, 164, 734), 18) > 0.12)
    p.button(False)
    p.settle(2)
    p.frame("picked", lambda f: fraction(f, plain, LOWER, 46) > 0.64)
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        result = subprocess.run([verifier, "read", root / "disk.img", "/etc/orbita-desktop.dat"],
                                check=False, capture_output=True, timeout=5)
        raw = result.stdout
        if result.returncode == 0 and len(raw) == 72 and raw.startswith(b"OBDP\x06\x07") \
                and zlib.crc32(raw[:-4]) == int.from_bytes(raw[-4:], "little"):
            angle = int.from_bytes(raw[64:66], "little")
            if abs(angle - hue*360) < 5 and abs(raw[66] - sat*100) < 4:
                print(f"sample persisted hue={angle} saturation={raw[66]}", flush=True)
                return
        time.sleep(0.18)
    raise AssertionError(f"the saved accent does not match the wallpaper at {x} {y}")


def exercise(qmp, out, root, verifier):
    p = Phone(qmp, out, root)
    home = p.frame("home")
    p.move(237, 706)
    p.button(True)
    p.settle(2)
    p.button(False)
    p.settle()
    sheet = p.frame("customize", lambda f: fraction(home, f, LOWER, 32) > 0.42)
    p.tap(188, 670)
    p.settle(2)
    clear = p.frame("glass", lambda f: fraction(sheet, f, ICONS, 50) > 0.32)
    # A sliding selector tracks its owner across all three cells. A tap-only
    # implementation would leave the original automatic selection in place.
    p.move(88, 760)
    p.button(True)
    p.move(235, 760)
    p.settle()
    p.frame("tone-contact", lambda f: fraction(clear, f, (41, 744, 306, 774), 19) > 0.35)
    p.move(392, 760)
    p.button(False)
    p.settle(2)
    p.frame("tone-dark", lambda f: fraction(clear, f, (331, 744, 436, 774), 14) > 0.34)
    p.tap(295, 670)
    p.settle(2)
    tinted = p.frame("tint", lambda f: fraction(clear, f, COLOR, 34) > 0.40)
    sample(p, root, verifier, tinted)
    # Slide to a violet hue and reduce saturation. The real knob positions
    # depend on the available width, so verify the persisted numerical range.
    p.tap(380, 773)
    p.settle()
    p.tap(321, 820)
    p.settle(2)
    p.frame("violet", lambda f: fraction(tinted, f, ICONS, 42) > 0.21)
    p.swipe(297, 874, 198, 874)
    p.swipe(386, 926, 307, 926)
    p.settle(2)
    p.tap(428, 507)
    p.settle(2)
    p.frame("selected", lambda f: fraction(home, f, ICONS, 32) > 0.47
            and fraction(home, f, (49, 695, 431, 793), 20) < 0.025)
    check_record(root, verifier)


def reboot(qmp, out, root, verifier):
    p = Phone(qmp, out, root)
    p.settle(2)
    saved = gui["read_ppm"](out / "selected.ppm")[2]
    p.frame("reboot", lambda f: fraction(saved, f, ICONS, 30) < 0.03)
    check_record(root, verifier)
    print("PHONE_STYLE_PERSISTENCE_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.set_defaults(efi=Path("target/orbita-vm-phone/x86_64-orbita-uefi/release/orbita-kernel.efi"))
    run(parser.parse_args(), exercise, portrait=True, reboot=reboot)
