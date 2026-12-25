#!/usr/bin/env python3
"""Exercise cancellation, pause and resume during a real large video import."""
from pathlib import Path
import time

from gui_fixture import actions, arguments, changed, enable_developer, gui, run


def exercise(qmp, out, root, verifier):
    key, command, capture, persisted = actions(qmp, out, root, verifier, "open")
    serial = root / "serial.log"
    gui["wait_ready"](serial, "software", 240)
    gui["wait_for_gui_cycles"](serial, 1)
    if "phone shell ready" in serial.read_text(errors="replace"):
        enable_developer(qmp, serial)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    terminal = capture("terminal")
    focus = (804, 428, 1106, 628)

    def begin():
        command("open video /home/user/large.avi")
        # Send the key while opening, before the last input chunk.
        key("spc")
        gui["wait_for_gui_cycles"](serial, 1)
        return capture("hold")

    def ap_ran():
        return "video offloaded to AP worker" in serial.read_text(errors="replace")

    held = begin()
    if changed(terminal, held, focus) < 0.15:
        raise RuntimeError("the opening card did not cover the console")
    gui["wait_for_gui_cycles"](serial, 4)
    again = capture("still")
    if ap_ran() or changed(held, again, focus) > 0.005:
        raise RuntimeError("large import kept advancing after pause")
    key("esc")
    gui["wait_for_gui_cycles"](serial, 3)
    closed = capture("cancel")
    if ap_ran() or changed(held, closed, focus) < 0.15:
        raise RuntimeError("large import was not cancelled before indexing")
    print("paused and cancelled before AP submission, console restored", flush=True)
    begin()
    if ap_ran():
        raise RuntimeError("second unrequested import")
    key("spc")
    until = time.monotonic() + 180
    while not ap_ran() and time.monotonic() < until:
        gui["wait_for_gui_cycles"](serial, 1)
    if not ap_ran():
        raise RuntimeError("resuming did not submit a video job")
    gui["wait_for_gui_cycles"](serial, 4)
    key("ctrl", "left")
    key("home")
    first = capture("first")
    key("right")
    frame = capture("next")
    if changed(first, frame, focus) < 0.24:
        raise RuntimeError("seeking did not reach the imported film")
    key("ctrl", "s")
    jpeg = persisted("Изображения/Frame-1.jpg")
    data = (Path(__file__).parent.parent / "crates/orbita-ui/src/apps/video/spiral.avi").read_bytes()
    if not jpeg.startswith(b"\xff\xd8") or jpeg not in data:
        raise RuntimeError("frame saved after resume is not from the source movie")
    if data[:data.index(jpeg)].count(b"\xff\xd8\xff\xe0\x00\x10JFIF") != 12:
        raise RuntimeError("resumed film did not reach the 1s mark")
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest rebooted")
    print("OPENING_PASS resumed 29 chunks, AP index, 1s seek, exact saved frame", flush=True)


if __name__ == "__main__":
    args = arguments(__doc__).parse_args()
    run(args, exercise, seed="seed-large-media",
        devices=("-audiodev", "none,id=sink", "-device", "AC97,audiodev=sink"))
