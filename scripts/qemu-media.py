#!/usr/bin/env python3
"""Test native media playback on an isolated desktop or phone with no host sound output."""
from pathlib import Path

from gui_fixture import actions, arguments, changed, enable_developer, gui, run, touch


def tint_sample(frame, bounds):
    left, top, right, bottom = bounds
    width, _, pixels = frame
    rows = [pixels[(y * width + left) * 3:(y * width + right) * 3]
            for y in range(top, bottom)]
    return sum(map(sum, rows)) / (len(rows) * (right - left) * 3)


def interior(frame, bounds):
    left, top, right, bottom = bounds
    width, _, pixels = frame
    return b"".join(pixels[(y * width + left) * 3:(y * width + right) * 3]
                    for y in range(top, bottom))


def verify_pitch_menu(key, capture, serial):
    # Keep the selected speed, frame and highlighted menu row identical
    # through a full round trip. Only the pitch tick should disappear.
    def select_last(label):
        key("s")
        gui["wait_for_gui_cycles"](serial, 2)
        key("end")
        gui["wait_for_gui_cycles"](serial, 5)
        image = capture("pitch-" + label)
        key("ret" if label != "restored" else "esc")
        gui["wait_for_gui_cycles"](serial, 2)
        return image

    key("up")  # 1.25x
    on = select_last("on")
    off = select_last("off")
    restored = select_last("restored")
    key("down")  # 1x for the remaining checks
    # Restrict comparisons to the centre of the lower half, away from
    # the clock, window captions and any changes on the shell's panel.
    bounds = (756, 540, 1164, 1060)
    check = changed(on, off, bounds)
    delta = changed(on, restored, bounds)
    if not (0.00004 < check < 0.005 and delta < check / 2):
        raise RuntimeError(f"pitch checkbox failed round trip, changed {check:.6f}/{delta:.6f}")
    print("verified 1.25x pitch checkbox off and back on", flush=True)


def exercise(qmp, out, root, verifier, *, avc=False, languages=False, ambient=False, pitch=False):
    key, command, capture, persisted = actions(qmp, out, root, verifier, "video")
    serial = root / "serial.log"
    gui["wait_ready"](serial, "software", 240)
    boot = serial.read_text(errors="replace")
    phone = "phone shell ready" in boot
    for marker in ["pointer = virtio-tablet", "audio output = AC97 PCM 48000 Hz stereo"]:
        if marker not in boot:
            raise RuntimeError(f"missing {marker}")
    gui["wait_for_gui_cycles"](serial, 1)
    if phone:
        enable_developer(qmp, serial)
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
    if pitch:
        verify_pitch_menu(key, capture, serial)
    if ambient:
        if not phone:
            raise RuntimeError("--ambient requires the GOP phone EFI")
        # The native movie occupies only the middle of the 600x1024 GOP
        # viewport. Inspect the gap near its top border independently of the
        # caption plate and the glass transport over the center.
        matte = (758, 296, 1156, 346)
        picture = (668, 419, 803, 637)
        key("a")
        gui["wait_for_gui_cycles"](serial, 4)
        black = capture("black")
        key("a")
        gui["wait_for_gui_cycles"](serial, 5)
        lit = capture("ambient")
        off, on = [tint_sample(f, matte) for f in (black, lit)]
        if off > 0.5 or on < off + 2.:
            raise RuntimeError(f"unchanged black or lit matte {off:.2f}/{on:.2f}")
        if interior(black, picture) != interior(lit, picture):
            raise RuntimeError("ambient lighting changed pixels inside the movie")
        print(f"ambient matte mean {on:.2f}, black {off:.2f}, unchanged movie", flush=True)
        frame = lit
    key("c")
    clean = capture("no-cc")
    captions = (750, 800, 1170, 884) if phone else (785, 601, 1085, 668)
    if changed(clean, frame, captions) < 0.018 or changed(clean, frame, focus) > 0.04:
        raise RuntimeError("sidecar subtitle did not toggle independently from the paused frame")
    key("c")
    if languages:
        # Default system language is Russian. Sorted choices are Off,
        # the unnamed SRT, English VTT and Russian VTT, then styles.
        key("shift", "c")
        gui["wait_for_gui_cycles"](serial, 1)
        capture("languages")
        key("up")
        key("ret")
        gui["wait_for_gui_cycles"](serial, 1)
        english = capture("english")
        if changed(english, frame, captions) < 0.008 or changed(english, frame, focus) > 0.04:
            raise RuntimeError("the English WebVTT did not replace the Russian track")
        key("shift", "c")
        gui["wait_for_gui_cycles"](serial, 1)
        key("up")
        key("ret")
        gui["wait_for_gui_cycles"](serial, 1)
        subrip = capture("subrip")
        if changed(subrip, frame, captions) > 0.012 or changed(subrip, english, captions) < 0.008:
            raise RuntimeError("the unnamed SubRip file did not restore the Russian text")
        print("verified WebVTT to SubRip language switch at a paused timestamp", flush=True)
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
    if avc:
        verify_mp4(qmp, out, root, verifier, focus)
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest rebooted")
    print("verified seeking, subtitles, transport and exact JPEG frames on OrbitaFS", flush=True)


def verify_mp4(qmp, out, root, verifier, focus):
    from io import BytesIO
    from zlib import crc32

    from PIL import Image

    key, command, capture, persisted = actions(qmp, out, root, verifier, "avc")
    serial = root / "serial.log"
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    command("open video /home/user/chart.mp4")
    gui["wait_for_gui_cycles"](serial, 4)
    key("ctrl", "left")
    key("home")
    gui["wait_for_gui_cycles"](serial, 5)
    key("i")
    first = capture("first")

    # Independent FFmpeg yuv420p decode of chart.mp4, converted by the
    # BT.601 limited-range integer matrix. Verify the PNG pixels, not the
    # compressed bytes, so different PNG filters/levels are equivalent.
    def check_frame(number, checksum):
        key("ctrl", "s")
        data = persisted(f"Изображения/Frame-{number}.png")
        with Image.open(BytesIO(data)) as frame:
            if frame.format != "PNG" or frame.size != (96, 64):
                raise RuntimeError("wrong type or dimensions for exported AVC picture")
            got = crc32(frame.convert("RGB").tobytes())
            if got != checksum:
                raise RuntimeError(f"AVC frame {number} RGB mismatch {got:#x}, expected {checksum:#x}")

    check_frame(1, 0x5BDAC072)
    key("right")
    gui["wait_for_gui_cycles"](serial, 5)
    second = capture("seek")
    if changed(first, second, focus) < 0.075:
        raise RuntimeError("one-second seek did not change the AVC frame")
    check_frame(2, 0x07B506F2)
    key("ctrl", "right")
    gui["wait_for_gui_cycles"](serial, 5)
    check_frame(3, 0xE18B2422)
    if "video offloaded to AP worker" not in serial.read_text(errors="replace"):
        raise RuntimeError("no AP video work in the guest")
    print("verified H.264 presentation order and three exported RGB frames on OrbitaFS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--avc", action="store_true", help="also verify MP4/AVC on SSE2 with Pillow")
    parser.add_argument("--languages", action="store_true", help="switch WebVTT languages and SubRip at a paused timestamp")
    parser.add_argument("--ambient", action="store_true", help="toggle phone matte light and check the source pixels")
    parser.add_argument("--pitch", action="store_true", help="toggle pitch correction at 1.25x in the speed menu")
    args = parser.parse_args()
    run(args, lambda *a: exercise(*a, avc=args.avc, languages=args.languages,
                                  ambient=args.ambient, pitch=args.pitch), seed="seed-media",
        devices=("-audiodev", "none,id=sink", "-device", "AC97,audiodev=sink"))
