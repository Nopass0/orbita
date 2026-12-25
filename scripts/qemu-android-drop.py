#!/usr/bin/env python3
"""Install our D8 APK on a fresh offline GOP desktop and drag a real PNG twice.

The first delivery must be cancelled. An independent read of OrbitaFS checks
that confirmation on the second attempt did not move or change either file.
"""
from pathlib import Path
import runpy
import subprocess
import time

from gui_fixture import actions, arguments, changed, gui, move_pointer, run, touch

android = runpy.run_path(str(Path(__file__).with_name("qemu-android.py")))
Disk = android["Disk"]
require = android["require"]
REPO = Path(__file__).resolve().parents[1]
APK = REPO / "crates/orbita-apk/tests/inspector/Inspector.apk"
IMAGE = REPO / "assets/wallpapers/glacier-arc.png"
SOURCE = "/home/user/drop/Glacier.png"
BODY = (1232, 380, 1832, 748)


def check_words(screen, wanted, *, area=BODY):
    """Optional stricter check using the system Tesseract English model."""
    w, _, pixels = screen
    x, y, right, bottom = area
    crop = b"".join(pixels[(w * j + x) * 3:(w * j + right) * 3] for j in range(y, bottom))
    ppm = f"P6\n{right - x} {bottom - y}\n255\n".encode() + crop
    result = subprocess.run(
        ["tesseract", "stdin", "stdout", "-l", "eng", "--psm", "6", "--dpi", "120"],
        input=ppm, capture_output=True, check=True, timeout=30,
    )
    text = " ".join(result.stdout.decode(errors="replace").lower().split())
    print("recognized", repr(text), flush=True)
    for word in wanted:
        require(word.lower() in text, f"missing {word!r} in the Android Activity")


def exercise(qmp, out, root, verifier, *, ocr):
    disk = Disk(root, verifier, source="/home/user/inspector.apk", example=APK,
                saved="/home/user/Android/dev.orbita.inspector.apk")
    serial = root / "serial.log"
    key, command, capture, _ = actions(qmp, out, root, verifier, "transfer")

    def settle(cycles=1):
        gui["wait_for_gui_cycles"](serial, cycles)

    def button(down):
        qmp.call("input-send-event", events=[
            dict(type="btn", data=dict(button="left", down=down))
        ])
        time.sleep(.22)

    def drag(start, end, preview=False):
        move_pointer(qmp, *start)
        button(True)
        for index in range(1, 5):
            move_pointer(qmp, *(round(a + index * (b - a) / 4) for a, b in zip(start, end)))
        if preview:
            capture("hover")
        button(False)
        move_pointer(qmp, 1860, 880)
        settle()

    def source_unchanged():
        require(disk.read(SOURCE) == IMAGE.read_bytes(), "PNG moved, deleted or changed")

    gui["wait_ready"](serial, "software", 120)
    key("ctrl", "alt", "t")
    settle()
    command("android install inspector.apk")
    settle()
    capture("install")
    disk.expect(False)
    touch(qmp, 1024, 755)
    disk.expect(True)
    capture("installed")
    touch(qmp, 1024, 755)
    settle()
    capture("opened")
    # The second window is at (612,260). Move it to the right so the
    # terminal, the Explorer source tile and the receiver remain reachable.
    drag((932, 278), (1532, 278))
    touch(qmp, 760, 490)  # Terminal body, safely below its tab close affordance.
    settle()
    command("open files /home/user/drop")
    settle()
    capture("windows")
    # Third window at (534,286). Keep a clear gap between the two windows.
    drag((678, 305), (222, 305))
    ready = capture("waiting")
    source_unchanged()
    if ocr:
        check_words(ready, ["Waiting for one file"])

    tile = (350, 394)
    target = (1532, 546)
    consent = (1309, 429, 1755, 685)
    drag(tile, target, preview=True)
    offer = capture("approval")
    require(changed(ready, offer, consent) > .025, "no consent request after release")
    key("esc")
    settle()
    cancelled = capture("cancelled")
    require(changed(ready, cancelled, BODY) < .015, "cancel changed the running Activity")
    source_unchanged()
    if ocr:
        check_words(cancelled, ["Waiting for one file"])

    drag(tile, target)
    second = capture("fresh-approval")
    require(changed(cancelled, second, consent) > .025, "no second consent request")
    # A distinct click after the activation delay grants a single read.
    touch(qmp, 1645, 661)
    move_pointer(qmp, 1860, 880)
    settle(6)
    result = capture("received")
    require(changed(second, result, consent) > .025, "consent sheet did not close")
    require(changed(ready, result, BODY) > .001, "DEX output did not change")
    if ocr:
        check_words(result, ["PNG prefix", str(IMAGE.stat().st_size), "image/png"])
    disk.expect(True)
    source_unchanged()
    log = serial.read_text(errors="replace")
    require(log.count("UEFI entry reached") == 1 and "android offloaded to AP worker" in log,
            "missing single boot or background installation")
    print("ANDROID_DRAG_PNG_DESKTOP_PASS", flush=True)


def main():
    parser = arguments(__doc__)
    parser.add_argument("--ocr", action="store_true",
                        help="also require Tesseract and check the three DEX result strings")
    args = parser.parse_args()
    run(args, lambda *params: exercise(*params, ocr=args.ocr), seed="seed-android-drop")


if __name__ == "__main__":
    main()
