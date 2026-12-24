#!/usr/bin/env python3
"""Exercise Photos on a temporary OrbitaFS volume and verify the saved pixels (Pillow)."""
from io import BytesIO
from pathlib import Path

from PIL import Image

from gui_fixture import actions, arguments, changed, gui, move_pointer, run, touch


def verify_copy(original, copy):
    with Image.open(BytesIO(original)) as first, Image.open(BytesIO(copy)) as result:
        if result.format != "PNG" or result.size != first.size[::-1]:
            raise RuntimeError("expected a portrait PNG after clockwise rotation")
        source, destination = first.load(), result.load()
        for x in range(first.width):
            for y in range(first.height):
                if source[x, y] != destination[first.height - 1 - y, x]:
                    raise RuntimeError(f"saved pixel mismatch at {x},{y}")


def exercise(qmp, out, root, verifier, *, single):
    key, command, capture, persisted = actions(qmp, out, root, verifier, "photos")
    serial = root / "serial.log"
    gui["wait_ready"](serial, "software", 100)
    boot = serial.read_text(errors="replace")
    phone = "phone shell ready" in boot
    if "pointer = virtio-tablet" not in boot:
        raise RuntimeError("absolute pointer not available")
    gui["wait_for_gui_cycles"](serial, 1)
    if not phone:
        home = capture("home")
        touch(qmp, 67, 615, twice=True)
        opened = capture("desktop")
        if changed(home, opened, (542, 318, 1310, 744)) < 0.70:
            raise RuntimeError("desktop double click did not open the image")
        key("alt", "f4")
        gui["wait_for_gui_cycles"](serial, 1)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    command("open photos /home/user/album/alpine.png")
    # Both fit frames include the guest cursor. Park it outside the
    # measured pixels before comparing at 1:1, including on the phone.
    move_pointer(qmp, 713, 837)
    first = capture("lake")
    center = (745, 425, 1150, 656)
    touch(qmp, 946, 500, twice=True)
    detail = capture("detail")
    if changed(first, detail, center) < 0.45:
        raise RuntimeError("double click did not zoom in")
    touch(qmp, 946, 500, twice=True)
    move_pointer(qmp, 713, 837)
    fit = capture("fit")
    if changed(first, fit, center) != 0:
        raise RuntimeError("double click did not restore fit")
    key("right")
    second = capture("next")
    if changed(first, second, center) < 0.70:
        raise RuntimeError("next did not navigate")
    key("left")
    gui["wait_for_gui_cycles"](serial, 2)
    key("d")
    persisted(".orbita-photo-stars", b"photos-v1\n/home/user/album/alpine.png\n")
    key("i")
    info = capture("info")
    if changed(fit, info, center) < 0.28:
        raise RuntimeError("inspector did not reflow the picture")
    key("i")
    gui["wait_for_gui_cycles"](serial, 1)
    key("r")
    capture("portrait")
    key("ctrl", "s")
    copy = persisted("album/alpine-1.png")
    original = (Path(__file__).resolve().parents[1] / "assets/wallpapers/alpine.png").read_bytes()
    persisted("album/alpine.png", original)
    verify_copy(original, copy)
    key("g")
    capture("library")
    log = serial.read_text(errors="replace")
    if ("photo offloaded to AP worker" in log) == single:
        raise RuntimeError("unexpected worker configuration")
    if log.count("UEFI entry reached") != 1:
        raise RuntimeError("unexpected reboot")
    print("verified zoom, navigation, favorite, metadata, copy and all rotated pixels", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--single", action="store_true", help="exercise the single-CPU fallback")
    args = parser.parse_args()
    run(args, lambda *a: exercise(*a, single=args.single), seed="seed-media",
        cpus=1 if args.single else 4)
