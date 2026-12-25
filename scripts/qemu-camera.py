#!/usr/bin/env python3
"""Verify the virtual viewfinder, capture and edited output on desktop or phone.

Uses a private Unix socket in a temporary directory and a local Motion JPEG
fixture. The guest receives one image per request and cannot choose a path.
Requires Pillow and the GUI disk verifier. Does not open a host camera.
"""
from io import BytesIO
from pathlib import Path
import runpy
import socket
from statistics import median
import struct
import subprocess
import tempfile
import threading
import time

from PIL import Image, ImageChops, ImageStat

from gui_fixture import actions, arguments, enable_developer, gui, run, touch


def frames():
    fixture = Path(__file__).resolve().parents[1] / "crates/orbita-ui/src/apps/video/spiral.avi"
    avi = fixture.read_bytes()
    at = avi.index(b"movi") + 4
    images = []
    while at + 8 < len(avi):
        name, n = struct.unpack_from("<4sI", avi, at)
        part = avi[at + 8:at + 8 + n]
        if name == b"00dc" and part.startswith(b"\xff\xd8") and part.endswith(b"\xff\xd9"):
            images.append(part)
        at += 8 + n + (n & 1)
    if len(images) != 48:
        raise RuntimeError("expected the original 48-frame Spiral fixture")
    return images


class Source:
    def __init__(self):
        self.images = frames()
        self.requests = []
        self.motion = False
        self.arrivals = []
        self.error = None

    def serve(self, listener):
        try:
            with listener.accept()[0] as port:
                incoming = bytearray()
                while True:
                    block = port.recv(8 - len(incoming))
                    if not block:
                        return
                    incoming.extend(block)
                    if len(incoming) < 8:
                        continue
                    magic, seq = struct.unpack("<4sI", incoming)
                    incoming.clear()
                    if (magic != b"OCR1" or not seq or
                            self.requests and seq != self.requests[-1] + 1):
                        raise RuntimeError(f"invalid camera message {(magic, seq)!r}")
                    self.requests.append(seq)
                    self.arrivals.append(time.monotonic())
                    # Hold one known frame after the first two transitions.
                    index = len(self.requests) % len(self.images) if self.motion else min(len(self.requests), 3) * 4
                    image = self.images[index]
                    header = struct.pack("<4sII", b"OCF1", seq, len(image))
                    port.sendall(header[:5])
                    port.sendall(header[5:] + image)
        except (ConnectionResetError, BrokenPipeError):
            pass
        except Exception as error:
            self.error = error

    def report(self, label, begin, end=None):
        points = self.arrivals[begin:end]
        if len(points) < 2:
            return
        gaps = sorted(b - a for a, b in zip(points, points[1:]))
        elapsed = points[-1] - points[0]
        print(f"{label} input {len(points)} requests in {elapsed:.2f}s, "
              f"{len(gaps) / elapsed:.2f}/s, median {median(gaps)*1000:.1f}ms, "
              f"p90 {gaps[9*len(gaps)//10]*1000:.1f}ms", flush=True)

    def wait(self, target, serial):
        end = time.monotonic() + 110
        while time.monotonic() < end:
            if self.error:
                raise self.error
            if len(self.requests) >= target:
                return
            gui["disk_sync_count"](serial)
            time.sleep(0.2)
        raise TimeoutError(f"camera received {len(self.requests)} requests, expected {target}")


def shutter(screen):
    """Find the large unpressed white circular control in the GOP phone."""
    w, h, data = screen
    image = Image.frombytes("RGB", (w, h), data)
    x = w // 2
    rows = [y for y in range(870, 1042)
            if all(min(image.getpixel((x + offset, y))) >= 192 for offset in (-20, 0, 20))]
    if len(rows) < 12:
        raise RuntimeError("no enabled shutter in the live view")
    return x, rows[len(rows) // 2]


def verify_adjusted(raw, png):
    with Image.open(BytesIO(raw)) as first, Image.open(BytesIO(png)) as second:
        w, h = first.size
        expected = first.convert("RGB").crop((w // 4, h // 4, 3 * w // 4, 3 * h // 4))
        expected = expected.transpose(Image.Transpose.FLIP_LEFT_RIGHT)
        if second.format != "PNG" or second.size != expected.size:
            raise RuntimeError("expected a lossless central crop at 2x")
        # Independent JPEG decoders may differ in rounding and upsampling.
        difference = ImageChops.difference(expected, second.convert("RGB"))
        error = max(ImageStat.Stat(difference).mean)
        if error > 4:
            raise RuntimeError(f"mirrored image did not match the input, RGB error {error:.2f}")
        print(f"verified 2x center crop and horizontal reflection, mean error {error:.2f}", flush=True)


def verify_clip(avi, source, out):
    def number(offset):
        return struct.unpack_from("<I", avi, offset)[0]

    if avi[:4] != b"RIFF" or avi[8:12] != b"AVI " or len(avi) != number(4) + 8:
        raise RuntimeError("incomplete AVI recording")
    start = avi.index(b"movi")
    index = start + number(start - 4)
    count = number(48)
    if (avi[index:index + 4] != b"idx1" or count < 3 or number(index + 4) != 16 * count
            or number(140) != count or number(56) != 1 or number(132) != 15):
        raise RuntimeError("invalid stream header or seek index")
    at = start + 4
    frames = []
    for number_ in range(count):
        row = index + 8 + 16 * number_
        length = number(at + 4)
        if (avi[at:at + 4] != b"00dc" or length != number(row + 12)
                or number(row + 8) != at - start):
            raise RuntimeError(f"bad index for frame {number_}")
        if length:
            image = avi[at + 8:at + 8 + length]
            if image not in source.images:
                raise RuntimeError("unexpected recompression of camera JPEG")
            frames.append(image)
        at += 8 + length + (length & 1)
    if at != index or len(set(frames)) < 2:
        raise RuntimeError("expected motion in the original JPEG stream")
    path = out / "camera-record.avi"
    path.write_bytes(avi)
    subprocess.run(["ffmpeg", "-v", "error", "-xerror", "-i", str(path),
                    "-map", "0:v:0", "-f", "null", "-"], check=True, timeout=15)
    movement = sum(a != b for a, b in zip(frames, frames[1:]))
    seconds = count / number(132)
    print(f"verified {count} AVI ticks, {len(frames)} exact JPEG images, {count-len(frames)} "
          f"holds and FFmpeg decode. {movement} JPEG changes / {seconds:.2f}s = "
          f"{movement/seconds:.2f} changes/s", flush=True)
    return frames


def profile(qmp, out, root, reader, source):
    """Compare static input and full-frame changes over fixed guest intervals."""
    serial = root / "serial.log"
    gui["wait_ready"](serial, "software", 110)
    gui["wait_for_gui_cycles"](serial, 1)
    if "phone shell ready" in serial.read_text(errors="replace"):
        enable_developer(qmp, serial)
    key, command, _, persisted = actions(qmp, out, root, reader, "camera")
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 1)
    if source.requests:
        raise RuntimeError("camera was started without opening the viewfinder")
    command("open photos camera")
    source.wait(5, serial)
    key("v")
    source.wait(len(source.requests) + 3, serial)

    def sample(label, cycles):
        first = len(source.arrivals)
        begin = len(serial.read_bytes())
        gui["wait_for_gui_cycles"](serial, cycles)
        source.report(label, first)
        for line in serial.read_bytes()[begin:].decode(errors="replace").splitlines():
            if "gui stats " in line:
                print(label, line.split("gui stats ", 1)[1], flush=True)

    # Synchronise with the five-second guest clock after the mode animation.
    gui["wait_for_gui_cycles"](serial, 1)
    sample("static", 2)
    source.motion = True
    key("spc")
    sample("motion", 4)
    key("spc")
    source.motion = False
    recorded = persisted("Видео/VID-1.avi")
    verify_clip(recorded, source, out)
    serial_text = serial.read_text(errors="replace")
    if (source.error or serial_text.count("UEFI entry reached") != 1
            or "photo offloaded to AP worker" not in serial_text):
        raise RuntimeError(f"camera worker failed or guest restarted: {source.error}")


def exercise(qmp, out, root, reader, source, record):
    serial = root / "serial.log"
    gui["wait_ready"](serial, "software", 110)
    gui["wait_for_gui_cycles"](serial, 2)
    phone = "phone shell ready" in serial.read_text(errors="replace")
    if phone:
        enable_developer(qmp, serial)
    key, command, capture, persisted = actions(qmp, out, root, reader, "camera")
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    if source.requests:
        raise RuntimeError("camera was started without opening the viewfinder")
    command("open photos camera")
    source.wait(4, serial)
    key("g")
    live = capture("live")
    if phone:
        touch(qmp, *shutter(live))
    else:
        key("spc")
    raw = persisted("Изображения/IMG-1.jpg")
    if raw != source.images[12]:
        raise RuntimeError("the original JPEG changed during capture")
    key("z")
    gui["wait_for_gui_cycles"](serial, 2)
    key("m")
    source.wait(len(source.requests) + 2, serial)
    adjusted = capture("zoom")
    if phone:
        touch(qmp, *shutter(adjusted))
    else:
        key("spc")
    png = persisted("Изображения/IMG-1.png")
    verify_adjusted(raw, png)
    persisted("Изображения/IMG-1.jpg", raw)
    if record:
        key("v")
        source.wait(len(source.requests) + 3, serial)
        if phone:
            touch(qmp, *shutter(adjusted))
        else:
            key("spc")
        source.report('static', 4)
        moving = len(source.requests)
        source.motion = True
        source.wait(len(source.requests) + 8, serial)
        capture("record")
        source.report('motion', moving)
        if phone:
            touch(qmp, *shutter(adjusted))
        else:
            key("spc")
        source.motion = False
        avi = persisted("Видео/VID-1.avi")
        recorded = verify_clip(avi, source, out)
    key("o")
    capture("saved")
    if record:
        key("ctrl", "left")
        gui["wait_for_gui_cycles"](serial, 2)
        key("ctrl", "s")
        if persisted("Изображения/Frame-1.jpg") not in recorded:
            raise RuntimeError("the player did not display an original captured frame")
    count = len(source.requests)
    gui["wait_for_gui_cycles"](serial, 2)
    if len(source.requests) != count:
        raise RuntimeError("hidden camera continued to request images")
    log = serial.read_text(errors="replace")
    if ("virtual camera connected=true" not in log or "photo offloaded to AP worker" not in log
            or log.count("UEFI entry reached") != 1):
        raise RuntimeError("missing camera or photo worker, or guest restarted")
    if source.error:
        raise source.error
    print(f"verified request-driven camera, worker, saved image and stop after {count} frames")


def portrait(qmp, out, root, reader, source):
    """Cold start on the independent 480x1040 display. No terminal keys."""
    helpers = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
    phone = helpers["Phone"](qmp, out, root)
    _, _, _, persisted = actions(qmp, out, root, reader, "camera")
    verify_portrait(phone, source, persisted, out, helpers)
    text = phone.log.read_text(errors="replace")
    if text.count("UEFI entry reached") != 1 or "photo offloaded to AP worker" not in text:
        raise RuntimeError("guest restarted or failed to submit asynchronous decode")


def verify_portrait(phone, source, persisted, out, helpers):
    """Same touch-only capture workflow on both mobile CPU architectures."""
    home = phone.frame("camera-home")
    if source.requests:
        raise RuntimeError("camera started before the shortcut was tapped")
    phone.tap(78, 587)
    source.wait(5, phone.log)

    def white_shutter(data):
        return all(min(data[3*(480*y+x):3*(480*y+x)+3]) >= 192
                   for y in (922, 932, 942) for x in (225, 240, 255))

    def record_button(data, x=240):
        p = 3 * (480 * 932 + x)
        r, g, b = data[p:p+3]
        return r > 185 and g < 130 and b < 130

    phone.frame("camera-live", white_shutter)
    phone.tap(240, 932)
    persisted("Изображения/IMG-1.jpg", source.images[12])
    phone.settle()
    phone.swipe(378, 398, 102, 405)
    phone.frame("camera-video", record_button)
    source.report("static", 4)
    phone.tap(240, 932)
    moving = len(source.requests)
    source.motion = True
    source.wait(moving + 8, phone.log)
    # The live image never settles. Require the smaller red stop square
    # instead of a second screenshot of the round start control.
    phone.frame("camera-record", lambda frame: record_button(frame)
                and not record_button(frame, 216) and not record_button(frame, 264))
    source.report("motion", moving)
    # Swiping home stops capture, commits the accepted clip and releases
    # the camera port. The regular Photos shortcut must not reconnect it.
    phone.swipe(240, 1031, 242, 548)
    source.motion = False
    phone.frame("camera-hidden", lambda frame: helpers["fraction"](
        frame, home, helpers["GRID"]) < 0.04)
    avi = persisted("Видео/VID-1.avi")
    verify_clip(avi, source, out)
    count = len(source.requests)
    phone.tap(185, 330)
    phone.settle(2)
    def loaded(data):
        # The home transition also changes most of GRID. Wait for both
        # thumbnails, and for the full-size window to cover the bottom corners.
        def rgb(x, y):
            pos = (480 * y + x) * 3
            return data[pos:pos + 3]
        if max(rgb(6, 1010) + rgb(473, 1010)) > 54:
            return False
        for left in (6, 163):
            colors = [rgb(left + x, y) for y in range(148, 265, 12)
                      for x in range(14, 140, 12)]
            if sum(max(c) - min(c) >= 65 for c in colors) < len(colors) // 2:
                return False
        return helpers["fraction"](data, home, helpers["GRID"]) > 0.25

    phone.frame("camera-library", loaded)
    if len(source.requests) != count or source.error:
        raise RuntimeError(f"hidden camera requested another frame or failed: {source.error}")
    print(f"verified touch-only launch, capture, mode swipe, auto-stop and library after {count} requests")


def main():
    parser = arguments(__doc__)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--profile", action="store_true",
                          help="measure guest AVI changes and host request intervals without screendumps")
    modes.add_argument("--record", action="store_true", help="record and play MJPEG AVI, requires ffmpeg")
    modes.add_argument("--portrait", action="store_true",
                          help="exercise the real 480x1040 home shortcut and swipe gestures (includes recording)")
    args = parser.parse_args()
    if not args.verifier.is_file():
        parser.error("build gui_workflow_disk and supply --verifier")
    with tempfile.TemporaryDirectory() as tmp, socket.socket(socket.AF_UNIX) as listener:
        path = Path(tmp) / "camera.sock"
        listener.bind(str(path))
        listener.listen(1)
        listener.settimeout(20)
        source = Source()
        worker = threading.Thread(target=source.serve, args=(listener,), daemon=True)
        worker.start()
        try:
            def scenario(*inputs):
                if args.portrait:
                    portrait(*inputs, source)
                elif args.profile:
                    profile(*inputs, source)
                else:
                    exercise(*inputs, source, args.record)
            run(args, scenario, portrait=args.portrait, devices=(
                "-device", "virtio-serial-pci,id=handset,max_ports=4",
                "-chardev", f"socket,id=cam,path={path},server=off",
                "-device", "virtserialport,bus=handset.0,nr=3,name=org.orbita.camera.v1,chardev=cam",
            ))
        finally:
            worker.join(timeout=3)


if __name__ == "__main__":
    main()
