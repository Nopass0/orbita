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
import subprocess
import tempfile
import threading
import time

from PIL import Image, ImageChops

from gui_fixture import actions, arguments, gui, run, touch

web = runpy.run_path(str(Path(__file__).with_name("qemu-web.py")))
video = runpy.run_path(str(Path(__file__).with_name("qemu-hls.py")))
hub = runpy.run_path(str(Path(__file__).with_name("qemu-sensors.py")))
FMP4_CODECS = {"fmp4-vp9": "vp9", "fmp4-av1": "av1"}


class PlayerSite(web["Site"]):
    def interval(self):
        # A single movie object, loaded in two requests by the page.
        # The first request must complete without revealing the last group.
        mime, data = self.server.sources[self.path]
        edge = len(data) - (web["FIXTURES"] / "hls" / "part1.m4s").stat().st_size
        index = self.server.seen.count(self.path)
        allowed = [f"bytes=0-{edge - 1}", f"bytes={edge}-"]
        if (index > 1 or self.headers.get_all("Range") != [allowed[index]]
                or self.headers.get("Accept-Encoding") != "identity"
                or any(name in self.headers for name in ("Cookie", "Authorization", "Referer"))
                or (index and not self.server.release.is_set())):
            return self.send_error(400)
        start, stop = (0, edge) if index == 0 else (edge, len(data))
        self.server.seen.append(self.path)
        self.send_response(206)
        self.send_header("Content-Type", mime)
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Content-Range", f"bytes {start}-{stop - 1}/{len(data)}")
        self.send_header("Content-Length", str(stop - start))
        self.end_headers()
        self.wfile.write(data[start:stop])
        print(f"sent verified interval {allowed[index]}", flush=True)

    def do_GET(self):
        if self.server.mse == "ranged" and self.path == "/reel.mp4":
            return self.interval()
        if not self.server.mse or self.path != "/studio-buffering":
            super().do_GET()
            return
        # The script reports its first playable interval, then waits for
        # this response before requesting the second group. Keep the
        # socket live, even while a busy guest presents its first frame.
        self.server.seen.append(self.path)
        self.send_response(200)
        self.send_header("Content-Type", "text/plain")
        self.send_header("Content-Length", "256")
        self.end_headers()
        deadline = time.monotonic() + 100
        remaining = 256
        while not self.server.release.wait(0.5):
            if time.monotonic() >= deadline or remaining <= 1:
                self.server.expired.set()
                break
            self.wfile.write(b".")
            remaining -= 1
        self.wfile.write(b"." * remaining)


def large_segments():
    """Generate two real fragmented MP4 payloads larger than the bridge packet.

    The noise is encoded in the H.264 frames. No padding or extra HTTP
    resources carry the test volume. Only an isolated 425 Hz test tone is
    sent to the disposable AC97 sink.
    """
    with tempfile.TemporaryDirectory(prefix="orbita-mse-") as directory:
        root = Path(directory)
        subprocess.run([
            "ffmpeg", "-nostdin", "-loglevel", "error", "-threads", "1",
            "-filter_threads", "1", "-i", str(web["FIXTURES"] / "chart.mp4"),
            "-f", "lavfi", "-i", "sine=frequency=425:duration=2:sample_rate=44100",
            "-map", "0:v:0", "-map", "1:a:0", "-vf",
            "scale=384:256:flags=neighbor,noise=alls=18:allf=t+u:all_seed=42",
            "-c:v", "libx264", "-threads", "1", "-pix_fmt", "yuv420p",
            "-g", "6", "-bf", "2", "-sc_threshold", "0", "-preset", "medium", "-crf", "5",
            "-c:a", "aac", "-ac", "2", "-b:a", "64k", "-f", "hls", "-hls_time", "1",
            "-hls_segment_type", "fmp4", "-hls_playlist_type", "vod",
            "-hls_flags", "independent_segments", "-hls_fmp4_init_filename", "init.mp4",
            "-hls_segment_filename", "part%d.m4s", "chart.m3u8",
        ], cwd=root, timeout=30, check=True)
        parts = [root / "part0.m4s", root / "part1.m4s"]
        sizes = [part.stat().st_size for part in parts]
        if sorted(root.glob("*.m4s")) != parts or any(n <= 256 * 1024 for n in sizes):
            raise RuntimeError(f"expected two large media fragments, got {sizes}")
        print(f"large MSE 384x256, media bytes {sizes}", flush=True)
        return {"/hls/" + p.name: ("video/iso.segment", p.read_bytes())
                for p in [root / "init.mp4", *parts]}


def sources(mse=None, pip=False, frames=False, preserve_pitch=True, pip_seek=False):
    fixtures = web["TEST_SITE"]
    paths = {
        "/": ("text/html; charset=utf-8", fixtures / "player.html"),
        "/player.css": ("text/css", fixtures / "player.css"),
        "/plyr.min.js": ("text/javascript", fixtures / "vendor/plyr-3.8.3/plyr.min.js"),
        "/player.js": ("text/javascript", fixtures / "player.js"),
        "/chart.mp4": ("video/mp4", web["FIXTURES"] / "chart.mp4"),
    }
    if mse:
        del paths["/chart.mp4"]
        paths["/"] = ("text/html; charset=utf-8", fixtures / "segments.html")
        paths["/segments.js"] = ("text/javascript", fixtures / "segments.js")
        if mse in ("webm", "webm-paired", "large"):
            files = []
        elif mse == "paired" or mse in FMP4_CODECS:
            folder = "dash"
            if mse in FMP4_CODECS:
                # Decode references from the original, unfragmented film.
                codec = FMP4_CODECS[mse]
                video["movie_site"](codec, "mp4")
                folder = f"fmp4/{codec}"
            files = [f"{folder}/init-0.m4s", "dash/init-1.m4s", f"{folder}/part-0-1.m4s",
                     "dash/part-1-1.m4s", "dash/part-1-2.m4s", f"{folder}/part-0-2.m4s",
                     "dash/part-1-3.m4s"]
        else:
            files = ["hls/init.mp4", "hls/part0.m4s", "hls/part1.m4s"]
        for path in files:
            mime = "audio/iso.segment" if "-1-" in path or "init-1." in path else "video/iso.segment"
            paths["/" + path] = (mime, web["FIXTURES"] / path)
    data = {url: (mime, source.read_bytes()) for url, (mime, source) in paths.items()}
    if mse:
        mime, html = data["/"]
        if mse == "large":
            data.update(large_segments())
        elif mse == "webm-paired":
            video["movie_site"]("vp9", "webm")
            for kind, codec, edge in (("video", "vp9", 4915), ("audio", "opus", 6610)):
                clip = (web["FIXTURES"] / "webm" / f"paired-{codec}.webm").read_bytes()
                if not clip.startswith(bytes.fromhex("1f43b675"), edge):
                    raise RuntimeError("Expected a second WebM Cluster at the known offset")
                data[f"/webm/{kind}-1"] = (kind + "/webm", clip[:edge])
                data[f"/webm/{kind}-2"] = (kind + "/webm", clip[edge:])
        elif mse == "webm":
            # Use independently decoded VP9 references from the entire
            # recording while the guest receives one Cluster at a time.
            clip = video["movie_site"]("vp9", "webm")["/v/chart-vp9.webm"][1]
            cluster = bytes.fromhex("1f43b675")
            first, second = 598, 11138
            if not all(clip.startswith(cluster, i) for i in (first, second)):
                raise RuntimeError("WebM test recording no longer has the expected Clusters")
            data["/webm/init"] = ("video/webm", clip[:first])
            data["/webm/cluster-1"] = ("video/webm", clip[first:second])
            data["/webm/cluster-2"] = ("video/webm", clip[second:])
        elif mse == "ranged":
            # MP4 explicitly allows a free box between initialization and
            # media. It spans the first 32 KiB pull boundary.
            pad = (40960).to_bytes(4, "big") + b"free" + bytes(40960 - 8)
            prefix = data.pop("/hls/init.mp4")[1] + pad + data.pop("/hls/part0.m4s")[1]
            film = prefix + data.pop("/hls/part1.m4s")[1]
            data["/reel.mp4"] = ("video/mp4", film)
            attrs = f'data-edge="{len(prefix)}" data-total="{len(film)}"'.encode()
            html = html.replace(b'data-tracks=', attrs + b' data-tracks=')
        data["/"] = (mime, html.replace(b"muxed", mse.encode()))
        data["/studio-buffering"] = ("text/plain", b"." * 256)
    # Each optional integration runs in its own deferred classic script
    # against the same player. No extra MP4 load or synthetic activation.
    if frames and not preserve_pitch:
        mime, html = data["/"]
        data["/"] = (mime, html.replace(b"<video ", b"<video data-resample ", 1))
    if pip_seek:
        pip = True
        mime, html = data["/"]
        data["/"] = (mime, html.replace(b"<video ", b"<video data-pip-seek ", 1))
        data["/studio-scrubbed"] = ("text/plain", b"ack")
    probes = [(pip, "picture.js", ("floating", "inline")),
              (frames, "frames.js", ("frame", "rate"))]
    for enabled, name, states in probes:
        if not enabled:
            continue
        mime, html = data["/"]
        probe = f'  <script src="/{name}" defer></script>\n</head>'.encode()
        data["/"] = (mime, html.replace(b"</head>", probe, 1))
        data["/" + name] = ("text/javascript", (fixtures / name).read_bytes())
        for state in states:
            data["/studio-" + state] = ("text/plain", b"ack")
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


def check_overlay(before, after):
    """The FFmpeg chart should leave its original viewport and remain visible."""
    x, y, scale = locate(before)
    box = tuple(map(round, (x-8, y-8, x+352*scale+8, y+232*scale+8)))
    difference = ImageChops.difference(before, after).convert("L")
    if difference.crop(box).point(lambda n: 255 if n >= 35 else 0).histogram()[255] < 2500:
        raise RuntimeError("the inline video still occupies its placeholder")
    difference.paste(0, box)
    low = difference.point(lambda n: 255 if n >= 20 else 0)
    r, g, b = after.split()
    bright = ImageChops.lighter(ImageChops.lighter(r, g), b)
    dark = ImageChops.darker(ImageChops.darker(r, g), b)
    color = ImageChops.subtract(bright, dark).point(lambda v: 255 if v >= 120 else 0)
    count = ImageChops.darker(low, color).histogram()[255]
    if count < 1700:
        raise RuntimeError(f"missing floating test chart ({count} new colored pixels)")
    print(f"verified floating chart outside original bounds ({count} colored pixels)", flush=True)


def pip_origin(before, overlay):
    """Locate the changed yellow bar of the paused 3:2 FFmpeg test image."""
    if before.size != (1920, 1080) or overlay.size != before.size:
        raise RuntimeError("PiP rail proof needs a 1920x1080 desktop")
    red, green, blue = overlay.split()
    yellow = ImageChops.subtract(ImageChops.darker(red, green), blue)
    delta = ImageChops.difference(overlay, before).convert("L")
    mask = ImageChops.darker(yellow.point(lambda x: 255 if x >= 180 else 0),
                             delta.point(lambda x: 255 if x >= 75 else 0))
    # The yellow stripe ends at the horizontal midpoint. Avoid one stray
    # colored pixel moving a test click outside the controller.
    cols = mask.resize((overlay.width, 1), Image.Resampling.BOX).tobytes()
    rows = mask.resize((1, overlay.height), Image.Resampling.BOX).tobytes()
    xs = [i for i, n in enumerate(cols) if n > 8]
    ys = [i for i, n in enumerate(rows) if n > 4]
    if not (48 <= len(xs) <= 58 and xs[-1] - xs[0] < 59 and len(ys) >= 36):
        raise RuntimeError("floating chart stripe not visible")
    # The stripe ends halfway across the 328 x 219 desktop fixture.
    return xs[-1] + 1 - 164, ys[-1] + 1 - 219


def seek_picture(shot, x, y):
    """Allow asynchronous decode to catch up with the reported clock."""
    # Rows 22..44 of the 64-line chart avoid both rows of controls.
    # They correspond to the last two of the four FFmpeg reference rows.
    region = (x, y + 75, x + 328, y + 150)
    target = video["FRAMES"][11][-48:]
    for _ in range(6):
        frame = shot("floating-seek")
        sample = frame.crop(region).resize((8, 2), Image.Resampling.BOX).tobytes()
        error = sum(abs(a - b) for a, b in zip(sample, target)) / len(target)
        if error <= 8:
            print(f"verified floating frame 11, RGB mean error {error:.1f}", flush=True)
            return frame
    raise RuntimeError(f"floating frame 11 not presented, RGB mean error {error:.1f}")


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
    if server.mse:
        wait("buffering")
        try:
            limit = time.monotonic() + 65
            while time.monotonic() < limit:
                pending = shot("buffering")
                try:
                    video["verify_frame"](pending, locate(pending), 0)
                except RuntimeError:
                    continue
                tail = {"paired": "/dash/part-0-2.m4s", "webm": "/webm/cluster-2"}.get(
                    server.mse, "/hls/part1.m4s"
                )
                if server.mse in FMP4_CODECS:
                    tail = f"/fmp4/{FMP4_CODECS[server.mse]}/part-0-2.m4s"
                if server.mse == "ranged" and server.seen.count("/reel.mp4") != 1:
                    raise RuntimeError("expected one verified interval before presenting the film")
                if server.mse == "webm-paired" and any(
                    path in server.seen for path in ["/webm/audio-2", "/webm/video-2"]
                ):
                    raise RuntimeError("Requested a second Cluster before presenting the first frame")
                if server.expired.is_set() or tail in server.seen:
                    raise RuntimeError("second media group requested before frame zero")
                print(f"verified {server.mse} MediaSource first frame before final requests", flush=True)
                break
            else:
                raise TimeoutError("MediaSource did not display its first decoded frames")
        finally:
            server.release.set()
    wait("ready")
    first = shot("ready")
    video["verify_frame"](first, locate(first), 0)
    if server.pip:
        press(first, (52, 89, 140))
        wait("floating")
        # shot() already waits for two completed GUI samples after the
        # enterpictureinpicture event. Verify the pixels at that point.
        overlay = shot("floating")
        check_overlay(first, overlay)
        if server.pip_seek:
            x, y = pip_origin(first, overlay)
            # Tap just inside the right end of the 212 px rail.
            touch(qmp, x + 262, y + 194)
            wait("scrubbed")
            check_overlay(first, seek_picture(shot, x, y))
        key("esc")
        wait("inline")
        first = shot("restored-inline")
        video["verify_frame"](first, locate(first), 11 if server.pip_seek else 0)
    press(first, (101, 73, 149))
    wait("sound")
    if mobile:
        hub["tilt"](phone, "right", 90)
        wide = True
    active = shot("sound")
    video["verify_frame"](active, locate(active), 11 if server.pip_seek else 0)
    press(active, (52, 89, 140))
    wait("seek")
    if server.frames:
        wait("rate")
        wait("frame")
        print("verified 1.25x ratechange, submitted frame at 1.0s and zero drops across seek", flush=True)
    second = shot("seek")
    video["verify_frame"](second, locate(second), 6)
    wav = root / "guest.wav"
    start = wav.stat().st_size
    press(second, (9, 108, 96))
    wait("playing")
    wait("ended")
    last = shot("ended")
    video["verify_frame"](last, locate(last), 11)
    # In the second half of this clip 20 ms contains 8–9 positive
    # crossings, or 10–11 when played at 1.25x with resampling only.
    # Disjoint gates and a majority check keep one mode from passing
    # by finding a handful of matching windows in the other mode.
    crossings = (7, 10)
    if server.frames:
        crossings = (7, 9) if server.preserve_pitch else (10, 12)
        print(f"checking preservesPitch={server.preserve_pitch}, crossings {crossings}", flush=True)
    windows = video["audio_windows"](wav, start, crossings=crossings, require_majority=server.frames)
    if windows < 3:
        raise RuntimeError(f"missing decoded samples in AC97 capture ({windows} audible windows)")
    if mobile:
        hub["tilt"](phone, "portrait", 0)
        wide = False
        restored = shot("restored")
        video["verify_frame"](restored, locate(restored), 11)
    key("ctrl", "d")
    persisted(".orbita-bookmarks", (base + "/studio/3").encode())
    expected = list(server.sources)
    if server.mse == "ranged":
        expected.append("/reel.mp4")
    if sorted(server.seen) != sorted(expected):
        raise RuntimeError(f"unexpected request list {server.seen!r}")
    log = serial.read_text(errors="replace")
    if server.v8_direct:
        from web_v8 import direct_evidence
        direct_evidence(log, 1)
        print("verified independent V8 process for the film", flush=True)
    if log.count("UEFI entry reached") != 1:
        raise RuntimeError("guest restarted")
    print(f"verified Plyr over HTTP, metadata, sound, seek, playback, {windows} PCM windows and saved URL")


def main():
    parser = arguments(__doc__)
    parser.add_argument("--v8-direct", action="store_true",
                        help="require the native V8 process and its first successful publication")
    parser.add_argument("--phone", action="store_true", help="tilt a phone through portrait and landscape")
    parser.add_argument("--pip-seek", action="store_true",
                        help="seek a paused muted film in the desktop PiP player and check frame 11 after Escape")
    parser.add_argument("--pip", action="store_true",
                        help="verify the embedded picture detaches before normal playback")
    parser.add_argument("--frames", action="store_true",
                        help="check frame callback, playback quality and quarter-step speed after seeking")
    parser.add_argument("--no-preserve-pitch", action="store_false", dest="preserve_pitch",
                        help="with --frames, opt out of pitch correction in the page")
    parser.add_argument("--mse", choices=("muxed", "paired", "ranged", "large", "webm", "webm-paired",
                                          *FMP4_CODECS),
                        help="append fMP4 or WebM through MediaSource with one or two SourceBuffers")
    parser.add_argument("--memory-mib", type=int, choices=(512, 768, 1024, 1536, 2048, 3072, 4096),
                        help="guest RAM in MiB (default 3072 for V8, otherwise 768)")
    args = parser.parse_args()
    if args.pip_seek and args.phone:
        parser.error("--pip-seek uses the desktop test chart")
    args.pip |= args.pip_seek
    if not args.preserve_pitch and not args.frames:
        parser.error("--no-preserve-pitch requires --frames")
    audio = ["-audiodev", "wav,id=sink,path=guest.wav,out.frequency=48000,out.channels=2,out.format=s16",
             "-device", "AC97,audiodev=sink"]
    with ThreadingHTTPServer(("127.0.0.1", 0), PlayerSite) as server:
        server.sources = sources(args.mse, args.pip, args.frames, args.preserve_pitch, args.pip_seek)
        server.pip_seek = args.pip_seek
        server.seen, server.posts = [], {}
        server.preserve_pitch = args.preserve_pitch
        server.pip = args.pip
        server.frames = args.frames
        server.mse = args.mse
        server.v8_direct = args.v8_direct
        server.release = threading.Event()
        server.expired = threading.Event()
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            def test(*a):
                exercise(*a, server, args.phone)

            # Match qemu-web.py for the native engine. The compatibility
            # fixture keeps the same machine and device defaults.
            machine = {"cpus": 2, "memory_mib": 3072} if args.v8_direct else {}
            if args.memory_mib is not None:
                machine["memory_mib"] = args.memory_mib
            if not args.phone:
                run(args, test, network=True, devices=audio, **machine)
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
                    run(args, test, portrait=True, network=True, devices=devices, **machine)
                finally:
                    worker.join(timeout=4)
        finally:
            server.release.set()
            server.shutdown()
            thread.join(timeout=4)


if __name__ == "__main__":
    main()
