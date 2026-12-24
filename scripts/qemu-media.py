#!/usr/bin/env python3
"""Test native media playback on an isolated desktop or phone with no host sound output."""
from pathlib import Path
import time

from gui_fixture import actions, arguments, gui, run


def changed(a, b, area):
    x0, y0, x1, y1 = area
    count = total = 0
    for y in range(y0, y1, 2):
        for x in range(x0, x1, 2):
            i = (y * 1920 + x) * 3
            count += sum(abs(a[2][i + j] - b[2][i + j]) for j in range(3)) >= 52
            total += 1
    return count / total


def touch(qmp, x, y):
    qmp.call("input-send-event", events=[
        dict(type="abs", data=dict(axis=axis, value=round(v * 32767 / limit)))
        for axis, v, limit in (("x", x, 1920), ("y", y, 1080))
    ])
    time.sleep(0.15)
    for down in [True, False]:
        qmp.call("input-send-event", events=[dict(type="btn", data=dict(button="left", down=down))])
        time.sleep(0.18)


def exercise(qmp, out, root, verifier):
    key, command, capture, persisted = actions(qmp, out, root, verifier, "video")
    serial = root / "serial.log"
    gui["wait_ready"](serial, "software", 100)
    boot = serial.read_text(errors="replace")
    phone = "phone shell ready" in boot
    for marker in ["pointer = virtio-tablet", "audio output = AC97 PCM 48000 Hz stereo"]:
        if marker not in boot:
            raise RuntimeError(f"missing {marker}")
    gui["wait_for_gui_cycles"](serial, 1)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    command("open video /home/user/light.avi")
    gui["wait_for_gui_cycles"](serial, 2)
    key("ctrl", "left")  # A frame step always pauses, including after reaching the end.
    key("home")
    first = capture("first")
    key("right")
    frame = capture("paused")
    focus = (804, 428, 1106, 628)
    if changed(first, frame, focus) < 0.24:
        raise RuntimeError("one-second seek did not change the video")
    key("c")
    clean = capture("no-cc")
    captions = (750, 800, 1170, 884) if phone else (785, 601, 1085, 668)
    if changed(clean, frame, captions) < 0.018 or changed(clean, frame, focus) > 0.04:
        raise RuntimeError("sidecar subtitle did not toggle independently from the paused frame")
    key("c")
    key("i")
    capture("info")
    key("i")
    if phone:
        touch(qmp, 960, 540)
        gui["wait_for_gui_cycles"](serial, 1)
        playing = capture("touch")
        if changed(playing, frame, focus) < 0.10:
            raise RuntimeError("phone transport did not advance")
        key("ctrl", "left")
        key("home")
        key("right")
    else:
        key("f11")
        full = capture("full")
        key("esc")
        restored = capture("restored")
        if changed(full, frame, (30, 58, 482, 1033)) < 0.60 or changed(restored, frame, focus) > 0.005:
            raise RuntimeError("fullscreen transport did not preserve the paused frame")
        touch(qmp, 1190, 700)
        menu = capture("menu")
        if changed(menu, restored, (954, 329, 1187, 675)) < 0.28:
            raise RuntimeError("video menu not visible")
        key("esc")
    key("ctrl", "s")
    jpeg = persisted("Изображения/Frame-1.jpg")
    # Compare against the actual encoded frames, independently from the AVI parser.
    movie = (Path(__file__).parent.parent / "crates/orbita-ui/src/apps/video/spiral.avi").read_bytes()
    if not jpeg.startswith(b"\xff\xd8") or not jpeg.endswith(b"\xff\xd9") or jpeg not in movie:
        raise RuntimeError("saved JPEG is not an original frame")
    signature = b"\xff\xd8\xff\xe0\x00\x10JFIF"
    if movie.count(signature) != 48 or movie[:movie.index(jpeg)].count(signature) != 12:
        raise RuntimeError("saved frame is not at 1 s / 12 fps")
    key("ctrl", "right")
    key("ctrl", "s")
    second = persisted("Изображения/Frame-2.jpg")
    if second not in movie or movie[:movie.index(second)].count(signature) != 13:
        raise RuntimeError("frame step exported the wrong JPEG")
    persisted("Изображения/Frame-1.jpg", jpeg)
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest rebooted")
    print("verified seeking, subtitles, transport and exact JPEG frames on OrbitaFS", flush=True)


if __name__ == "__main__":
    run(arguments(__doc__).parse_args(), exercise, seed="seed-media",
        devices=("-audiodev", "none,id=sink", "-device", "AC97,audiodev=sink"))
