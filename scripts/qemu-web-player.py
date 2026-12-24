#!/usr/bin/env python3
"""Play a real film using unmodified Plyr over the browser's HTML media API.

On the phone, use a 480x1040 scanout. Unmute in portrait, tilt the handset,
seek and play with the rotated controls, then restore the upright display.
All HTTP and PCM remain on the private test machine.
"""
from http.server import ThreadingHTTPServer
from pathlib import Path
import runpy
import socket
import tempfile
import threading

from PIL import Image, ImageChops

from gui_fixture import actions, arguments, gui, run, touch

web = runpy.run_path(str(Path(__file__).with_name("qemu-web.py")))
video = runpy.run_path(str(Path(__file__).with_name("qemu-hls.py")))
hub = runpy.run_path(str(Path(__file__).with_name("qemu-sensors.py")))


def sources():
    fixtures = web["TEST_SITE"]
    paths = {
        "/": ("text/html; charset=utf-8", fixtures / "player.html"),
        "/player.css": ("text/css", fixtures / "player.css"),
        "/plyr.min.js": ("text/javascript", fixtures / "vendor/plyr-3.8.3/plyr.min.js"),
        "/player.js": ("text/javascript", fixtures / "player.js"),
        "/chart.mp4": ("video/mp4", web["FIXTURES"] / "chart.mp4"),
    }
    data = {url: (mime, source.read_bytes()) for url, (mime, source) in paths.items()}
    for step in ("ready", "sound", "seek", "playing", "ended"):
        data["/studio-" + step] = ("text/plain", b"ack")
    return data


def locate(frame):
    """Find the solid surround on Plyr's own generated video wrapper."""
    diff = ImageChops.difference(frame, Image.new("RGB", frame.size, (21, 70, 96)))
    r, g, b = diff.split()
    mask = ImageChops.lighter(ImageChops.lighter(r, g), b).point(lambda v: 255 if v <= 3 else 0)
    # A stray similarly shaded pixel in wallpaper or controls cannot set an
    # edge. Each edge of the frame has a sizeable flat section.
    cols = mask.resize((frame.width, 1), Image.Resampling.BOX)
    rows = mask.resize((1, frame.height), Image.Resampling.BOX)
    x = [i for i, v in enumerate(cols.tobytes()) if v * frame.height > 45 * 255]
    y = [i for i, v in enumerate(rows.tobytes()) if v * frame.width > 80 * 255]
    if len(x) < 6 or len(y) < 6:
        raise RuntimeError("Plyr video wrapper was not painted")
    left, right, top, bottom = min(x), max(x)+1, min(y), max(y)+1
    # Exclude the 6 CSS px frame at either end and center the 3:2 video.
    scale = (bottom-top-12) / 224
    if not .6 < scale < 1.2 or not 285 < right-left < 550:
        raise RuntimeError(f"invalid frame bounds {left, top, right, bottom}")
    return ((left+right)/2 - 176*scale, top+6 - 8*scale, scale)


def exercise(qmp, out, root, reader, server, mobile):
    key, command, desktop, persisted = actions(qmp, out, root, reader, "player")
    serial = root / "serial.log"
    if mobile:
        phone = hub["Phone"](qmp, out, root)
        hub["marker"](phone, "sensor samples available=true")
        phone.frame("home")
        # Launch the web browser directly, without enabling developer mode.
        phone.tap(78, 360)
        phone.settle(2)
        phone.frame("browser")
    else:
        gui["wait_ready"](serial, "software", 100)
        gui["wait_for_gui_cycles"](serial, 1)
        key("ctrl", "alt", "t")
        gui["wait_for_gui_cycles"](serial, 2)
        command("open browser")
        desktop("home")
    wide = False

    def shot(name):
        if not mobile:
            w, h, data = desktop(name)
            return Image.frombytes("RGB", (w, h), data)
        phone.settle(2)
        frame = Image.frombytes("RGB", (480, 1040), phone.frame("player-" + name))
        if wide:
            frame = frame.transpose(Image.Transpose.ROTATE_90)
            frame.save(out / f"player-{name}-logical.ppm")
        return frame

    def press(frame, rgb):
        x, y = web["button_center"]((frame.width, frame.height, frame.tobytes()), rgb)
        if mobile:
            phone.tap(479-y, x) if wide else phone.tap(x, y)
        else:
            touch(qmp, x, y)

    def wait(step):
        web["wait_for"](server, "/studio-" + step, serial, timeout=220)

    base = f"http://10.0.2.2:{server.server_port}"
    key("ctrl", "l")
    gui["wait_for_gui_cycles"](serial, 1)
    command(base + "/")
    wait("ready")
    first = shot("ready")
    video["verify_frame"](first, locate(first), 0)
    press(first, (101, 73, 149))
    wait("sound")
    if mobile:
        hub["tilt"](phone, "right", 90)
        wide = True
    active = shot("sound")
    video["verify_frame"](active, locate(active), 0)
    press(active, (52, 89, 140))
    wait("seek")
    second = shot("seek")
    video["verify_frame"](second, locate(second), 6)
    wav = root / "guest.wav"
    start = wav.stat().st_size
    press(second, (9, 108, 96))
    wait("playing")
    wait("ended")
    last = shot("ended")
    video["verify_frame"](last, locate(last), 11)
    windows = video["audio_windows"](wav, start)
    if windows < 3:
        raise RuntimeError(f"missing AAC samples in AC97 capture ({windows} audible windows)")
    if mobile:
        hub["tilt"](phone, "portrait", 0)
        wide = False
        restored = shot("restored")
        video["verify_frame"](restored, locate(restored), 11)
    key("ctrl", "d")
    persisted(".orbita-bookmarks", (base + "/studio/3").encode())
    if sorted(server.seen) != sorted(server.sources):
        raise RuntimeError(f"unexpected request list {server.seen!r}")
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("guest restarted")
    print(f"verified Plyr over HTTP, metadata, sound, seek, playback, {windows} PCM windows and saved URL")


def main():
    parser = arguments(__doc__)
    parser.add_argument("--phone", action="store_true", help="tilt a phone through portrait and landscape")
    args = parser.parse_args()
    audio = ["-audiodev", "wav,id=sink,path=guest.wav,out.frequency=48000,out.channels=2,out.format=s16",
             "-device", "AC97,audiodev=sink"]
    with ThreadingHTTPServer(("127.0.0.1", 0), web["Site"]) as server:
        server.sources, server.seen, server.posts = sources(), [], {}
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            def test(*a):
                exercise(*a, server, args.phone)

            if not args.phone:
                run(args, test, network=True, devices=audio)
                return
            with tempfile.TemporaryDirectory() as folder, socket.socket(socket.AF_UNIX) as listener:
                path = str(Path(folder) / "sensors")
                listener.bind(path)
                listener.listen(1)
                listener.settimeout(40)
                worker = threading.Thread(target=hub["sensor_server"], args=(listener,), daemon=True)
                worker.start()
                devices = [*audio, "-device", "virtio-serial-pci,id=handset,max_ports=4",
                           "-chardev", f"socket,id=sensors,path={path.replace(',', ',,')},server=off",
                           "-device", "virtserialport,bus=handset.0,nr=2,name=org.orbita.sensors.v1,chardev=sensors"]
                try:
                    run(args, test, portrait=True, network=True, devices=devices)
                finally:
                    worker.join(timeout=4)
        finally:
            server.shutdown()
            thread.join(timeout=4)


if __name__ == "__main__":
    main()
