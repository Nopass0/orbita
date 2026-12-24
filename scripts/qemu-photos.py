#!/usr/bin/env python3
"""Exercise Photos on a temporary OrbitaFS volume and verify the saved pixels (Pillow)."""
from io import BytesIO
from pathlib import Path

from PIL import Image

from gui_fixture import actions, arguments, changed, enable_developer, gui, move_pointer, run, touch


def verify_copy(original, copy):
    with Image.open(BytesIO(original)) as first, Image.open(BytesIO(copy)) as result:
        if result.format != "PNG" or result.size != first.size[::-1]:
            raise RuntimeError("expected a portrait PNG after clockwise rotation")
        source, destination = first.load(), result.load()
        for x in range(first.width):
            for y in range(first.height):
                if source[x, y] != destination[first.height - 1 - y, x]:
                    raise RuntimeError(f"saved pixel mismatch at {x},{y}")


def exercise(qmp, out, root, verifier, *, single, gallery=False):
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
    if phone:
        enable_developer(qmp, serial)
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
    library = capture("library")
    if gallery:
        # Actual movie thumbnail in the same folder. Filtering must retain
        # the selected file and the Enter key must open the native player.
        key("ctrl", "f")
        command("zz")
        results = capture("results")
        if changed(library, results, (719, 202, 1180, 623)) < 0.045:
            raise RuntimeError("search did not narrow the gallery")
        key("ret")
        gui["wait_for_gui_cycles"](serial, 2)
        key("ctrl", "left")
        key("home")
        capture("video")
        key("ctrl", "s")
        jpeg = persisted("Изображения/Frame-1.jpg")
        fixture = Path(__file__).resolve().parents[1] / "crates/orbita-ui/src/apps/video/fixtures/spiral.mov"
        if not jpeg.startswith(b"\xff\xd8") or jpeg not in fixture.read_bytes():
            raise RuntimeError("MOV selected in the library did not export a real JPEG")
        key("g")
        gui["wait_for_gui_cycles"](serial, 2)
        key("esc")
        key("ctrl", "n")
        command("travel")
        capture("new-album")
        persisted(".orbita-media-albums", b"media-albums-v1\n+travel\n")
        persisted("album/zz.mov", fixture.read_bytes())
        print("verified gallery search, MOV playback and creation of a named album", flush=True)
    log = serial.read_text(errors="replace")
    if ("photo offloaded to AP worker" in log) == single:
        raise RuntimeError("unexpected worker configuration")
    if log.count("UEFI entry reached") != 1:
        raise RuntimeError("unexpected reboot")
    print("verified zoom, navigation, favorite, metadata, copy and all rotated pixels", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--single", action="store_true", help="exercise the single-CPU fallback")
    parser.add_argument("--gallery", action="store_true", help="verify a mixed photo/video album and search")
    args = parser.parse_args()
    run(args, lambda *a: exercise(*a, single=args.single, gallery=args.gallery), seed="seed-media",
        cpus=1 if args.single else 4)
