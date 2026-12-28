#!/usr/bin/env python3
"""Check live HLS, finite HLS, DASH or WebM on a private site in desktop or phone QEMU.

Pillow verifies the actual framebuffer. The disposable WAV sink is inspected
while QEMU runs and discarded with the guest disk. No host speaker is used.
"""
import array
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys
import subprocess
import threading
import time

from PIL import Image, ImageChops

from gui_fixture import actions, arguments, enable_developer, gui, move_pointer, run, touch

FIXTURES = Path(__file__).resolve().parents[1] / "crates/orbita-ui/src/apps/video/fixtures/hls"
PAGE = b"""<!doctype html><html lang="en"><head>
<title>Motion study</title><meta name="viewport" content="width=device-width, initial-scale=1">
<style>
body { background: #edf3f1; color: #132e38; padding: 18px; margin: 0; }
main { display: flex; flex-direction: column; align-items: center; gap: 18px; }
h1 { font-size: 28px; margin: 4px; }
section { background: #038493; padding: 8px; width: 352px; height: 240px;
          box-sizing: border-box; }
video { width:336px; height:224px; display:block; }
p { font-size: 14px; color: #396465; margin: 0; }
</style></head><body><main><h1>Motion study</h1>
<section><video src="v/chart.m3u8" controls></video></section>
<p>Orbita Lab &nbsp; / &nbsp; 12 frames &nbsp; / &nbsp; 2 seconds</p>
</main></body></html>"""

RESPONSES = {
    "/": ("text/html; charset=utf-8", PAGE),
    "/v/chart.m3u8": ("application/vnd.apple.mpegurl", (FIXTURES / "chart.m3u8").read_bytes()),
    "/v/init.mp4": ("video/mp4", (FIXTURES / "init.mp4").read_bytes()),
    "/v/part0.m4s": ("video/iso.segment", (FIXTURES / "part0.m4s").read_bytes()),
    "/v/part1.m4s": ("video/iso.segment", (FIXTURES / "part1.m4s").read_bytes()),
}

TS_RESPONSES = {
    "/": ("text/html; charset=utf-8", PAGE.replace(b"chart.m3u8", b"chart-ts.m3u8")),
    "/v/chart-ts.m3u8": ("application/vnd.apple.mpegurl", (FIXTURES / "chart-ts.m3u8").read_bytes()),
    "/v/ts0.ts": ("video/mp2t", (FIXTURES / "ts0.ts").read_bytes()),
    "/v/ts1.ts": ("video/mp2t", (FIXTURES / "ts1.ts").read_bytes()),
}

# Independent FFmpeg RGB decode. Compare the upper 44 of 64 rows, away
# from all transport affordances. Small block means tolerate resampling.
FRAMES = {
    0: bytes.fromhex("781b495157054c6d06826d052f18585f1c576532584072547c1f045945053a49"
                     "063b48182f27353f292e3e392d414f306000011829010c3e010f3c1b00283d0a"
                     "033f290c3e3b3b2eb50002476011489712a7a6020104a65301a69100a3a60149"),
    6: bytes.fromhex("9915054a5206496c05836c042f185855115a6531564170537d15053f360a3f45"
                     "096049042e18343d1a2e413628414b2f5c29011a250c1a320c3d3d0000003e29"
                     "003e29153d2c4935b1720249a60106a6302b9975010da77000a77038a7199691"),
    11: bytes.fromhex("9915054a5206496c05836c042f18585511576333582b6f587d15053d3a053d49"
                      "056049042e18353d1d2c43332a2b44325e0001152a00143e003e3d0000003e29"
                      "003b2c1027743f15b3010355511f4587305234822502a7920196951245368573"),
}


def single_file_site(ts):
    """The same VOD timeline in one contiguous object, indexed by byte."""
    name = "whole.ts" if ts else "whole.m4s"
    mime = "video/mp2t" if ts else "video/mp4"
    parts = [TS_RESPONSES[path][1] for path in ("/v/ts0.ts", "/v/ts1.ts")] if ts else [
        RESPONSES[path][1] for path in ("/v/part0.m4s", "/v/part1.m4s")]
    init = b"" if ts else RESPONSES["/v/init.mp4"][1]
    playlist = [
        "#EXTM3U", "#EXT-X-VERSION:7", "#EXT-X-TARGETDURATION:1",
        "#EXT-X-MEDIA-SEQUENCE:0", "#EXT-X-PLAYLIST-TYPE:VOD", "#EXT-X-INDEPENDENT-SEGMENTS",
    ]
    if init:
        playlist.append(f'#EXT-X-MAP:URI="{name}",BYTERANGE="{len(init)}@0"')
    offset = len(init)
    for part in parts:
        playlist.extend(("#EXTINF:1.000000,", f"#EXT-X-BYTERANGE:{len(part)}@{offset}", name))
        offset += len(part)
    playlist.extend(("#EXT-X-ENDLIST", ""))
    return {
        "/": ("text/html; charset=utf-8", PAGE.replace(b"chart.m3u8", b"whole.m3u8")),
        "/v/whole.m3u8": ("application/vnd.apple.mpegurl", "\n".join(playlist).encode("ascii")),
        "/v/" + name: (mime, init + b"".join(parts)),
    }


def check_single_file_delivery(server):
    """Require exactly three ordered, complete responses and no Range header."""
    expected = [(path, None, len(payload)) for path, (_, payload) in server.responses.items()]
    if (len(expected) != 3 or server.seen != list(server.responses)
            or server.receipts != expected):
        raise RuntimeError(f"unexpected single-file delivery {server.seen!r} {server.receipts!r}")


def caption_site():
    """Two language choices in the movie's own origin."""
    tracks = b"""<track kind="subtitles" src="v/ru.vtt" srclang="ru" default>
    <track kind="captions" src="v/en.vtt" srclang="en">"""
    body = PAGE.replace(b"chart.m3u8", b"chart.mp4").replace(b"</video>", tracks + b"</video>")
    timing = "WEBVTT\n\n00:00.650 --> 00:01.500\n"
    return {
        "/": ("text/html; charset=utf-8", body),
        "/v/ru.vtt": ("text/vtt; charset=utf-8", (timing + "Цвет и движение").encode()),
        "/v/en.vtt": ("text/vtt", (timing + "Colour &amp; motion").encode()),
        "/v/chart.mp4": ("video/mp4", (FIXTURES.parent / "chart.mp4").read_bytes()),
    }


def verify_languages(press, key, shot, anchor, shown, serial):
    """Compare one paused frame across two VTT tracks and captions off."""
    def change(move, name):
        # With two tracks and the time label, the 336 px player drops
        # the volume rail. The CC button is just before the speaker.
        press(8 + 336 - 9 - 38 * 1.5, 8 + 224 - 25)
        gui["wait_for_gui_cycles"](serial, 2)
        if name == "english":
            shot("cc-menu")
        key(move)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 1)
        return shot(name)

    english = change("down", "english")
    clean = change("home", "cc-off")
    x, y, scale = anchor

    def changed(first, second, y0, y1):
        area = tuple(map(round, (x + 25 * scale, y + y0 * scale,
                                 x + 327 * scale, y + y1 * scale)))
        pixels = ImageChops.difference(first.crop(area), second.crop(area)).convert("L")
        return sum(pixels.histogram()[32:]) / (pixels.width * pixels.height)

    for first, second in [(shown, english), (english, clean), (shown, clean)]:
        if changed(first, second, 145, 187) < 0.02:
            raise RuntimeError("the active WebVTT cue did not change")
        if changed(first, second, 20, 110) > 0.01:
            raise RuntimeError("the paused frame changed when switching subtitles")
    verify_frame(clean, anchor, 6)
    print("verified WebVTT track, native menu, language change and captions off", flush=True)


def dash_site():
    """Serve two AVC and three AAC fragments from independent fMP4 files."""
    root = FIXTURES.parent / "dash"
    values = {
        "/": ("text/html; charset=utf-8", PAGE.replace(b"chart.m3u8", b"playlist.mpd")),
        "/v/playlist.mpd": ("application/dash+xml", (root / "playlist.mpd").read_bytes()),
    }
    # The first video group needs more than one AAC fragment. Holding the
    # final AAC body proves the playable prefix is not waiting for EOF.
    for name in ["init-0", "init-1", "part-0-1", "part-1-1", "part-1-2", "part-0-2", "part-1-3"]:
        kind = "audio" if name.split("-")[1] == "1" else "video"
        path = name + ".m4s"
        values["/v/" + path] = (kind + "/iso.segment", (root / path).read_bytes())
    return values


def master_site(in_band_video=False):
    """Only the lower variant's segment bodies may be requested."""
    responses = RESPONSES.copy()
    del responses["/"]
    manifest = "master-inband.m3u8" if in_band_video else "master.m3u8"
    return {
        "/": ("text/html; charset=utf-8", PAGE.replace(b"chart.m3u8", b"master.m3u8")),
        "/v/master.m3u8": ("application/vnd.apple.mpegurl", (FIXTURES / manifest).read_bytes()),
        "/v/large.m3u8": ("application/vnd.apple.mpegurl", (FIXTURES / "large.m3u8").read_bytes()),
        **responses,
    }


# The second window repeats part0, changing only the spelling of its
# timestamp (UTC+02 to Z across leap-day midnight). A new segment follows.
DATED_HEADER = b"""#EXTM3U
#EXT-X-VERSION:7
#EXT-X-TARGETDURATION:1
#EXT-X-MEDIA-SEQUENCE:7
#EXT-X-INDEPENDENT-SEGMENTS
#EXT-X-MAP:URI="init.mp4"
"""
DATED_FIRST = DATED_HEADER + b"""#EXTINF:1.000000,
#EXT-X-PROGRAM-DATE-TIME:2024-03-01T00:00:00.125+0200
part0.m4s
"""
DATED_LAST = DATED_HEADER + b"""#EXT-X-PROGRAM-DATE-TIME:2024-02-29T22:00:00.125Z
#EXTINF:1.000000,
part0.m4s
#EXT-X-PROGRAM-DATE-TIME:2024-02-29T22:00:01.125Z
#EXTINF:1.000000,
part1.m4s
#EXT-X-ENDLIST
"""


def live_site(program_date_time=False):
    """Final segment is only published after the first HTTP body is sent."""
    initial = DATED_FIRST if program_date_time else (FIXTURES / "live-first.m3u8").read_bytes()
    return {
        "/": ("text/html; charset=utf-8", PAGE.replace(b"chart.m3u8", b"live.m3u8")),
        "/v/live.m3u8": ("application/vnd.apple.mpegurl", initial),
        "/v/init.mp4": RESPONSES["/v/init.mp4"],
        "/v/part0.m4s": RESPONSES["/v/part0.m4s"],
        "/v/part1.m4s": RESPONSES["/v/part1.m4s"],
    }


def adaptive_site():
    """The first half uses the 96x64 chart, the second a 72x48 rendition.

    Derive the reference directly from the isolated second fragment. It
    must be decodable without fetching the low-quality first fragment.
    """
    init = (FIXTURES / "compact-init.mp4").read_bytes()
    tail = (FIXTURES / "compact1.m4s").read_bytes()
    raw = subprocess.check_output([
        "ffmpeg", "-nostdin", "-v", "error", "-threads", "1", "-i", "pipe:0",
        "-map", "0:v", "-f", "rawvideo", "-fps_mode", "passthrough", "-pix_fmt", "rgb24", "pipe:1",
    ], input=init + tail, timeout=20)
    stride = 72 * 48 * 3
    if len(raw) != 6 * stride:
        raise RuntimeError("expected six independent frames in the reduced rendition")
    for i in [0, 5]:
        full = Image.frombytes("RGB", (72, 48), raw[stride*i:stride*(i+1)])
        FRAMES[i + 6] = full.crop((0, 0, 72, 33)).resize((8, 4), Image.Resampling.BOX).tobytes()
    playlist = "application/vnd.apple.mpegurl"
    return {
        "/": ("text/html; charset=utf-8", PAGE.replace(b"chart.m3u8", b"adaptive.m3u8")),
        "/v/adaptive.m3u8": (playlist, (FIXTURES / "adaptive.m3u8").read_bytes()),
        "/v/chart.m3u8": RESPONSES["/v/chart.m3u8"],
        "/v/init.mp4": RESPONSES["/v/init.mp4"],
        "/v/part0.m4s": RESPONSES["/v/part0.m4s"],
        "/v/compact.m3u8": (playlist, (FIXTURES / "compact.m3u8").read_bytes()),
        "/v/compact-init.mp4": ("video/mp4", init),
        "/v/compact1.m4s": ("video/iso.segment", tail),
    }


def movie_site(codec, container):
    """Use independent FFmpeg RGB references for each WebM or MP4 transcode."""
    path = FIXTURES.parent / f"chart-{codec}.{container}"
    raw = subprocess.check_output([
        "ffmpeg", "-nostdin", "-v", "error", "-threads", "1", "-i", str(path),
        "-map", "0:v", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"
    ], timeout=15)
    stride = 96 * 64 * 3
    if len(raw) != 12 * stride:
        raise RuntimeError("expected a twelve-frame chart")
    for i in FRAMES:
        full = Image.frombytes("RGB", (96, 64), raw[stride*i:stride*(i+1)])
        FRAMES[i] = full.crop((0, 0, 96, 44)).resize((8, 4), Image.Resampling.BOX).tobytes()
    return {
        "/": ("text/html; charset=utf-8", PAGE.replace(b"chart.m3u8", path.name.encode())),
        "/v/" + path.name: ("video/" + container, path.read_bytes()),
    }


class Site(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.seen.append(self.path)
        if self.path not in self.server.responses:
            self.send_error(404)
            return
        mime, data = self.server.responses[self.path]
        if self.server.live and self.path == "/v/live.m3u8":
            if self.server.program_date_time:
                if self.server.first_sent.is_set():
                    data = DATED_LAST
            elif "/v/part0.m4s" in self.server.seen:
                data = (FIXTURES / "live-final.m3u8").read_bytes()
        self.send_response(200)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        if self.server.adaptive and self.path == "/v/part0.m4s":
            # Sustain less than 160 kbit/s without closing the connection.
            for _ in range(8):
                self.wfile.write(data[:1024])
                data = data[1024:]
                time.sleep(0.21)
        if self.server.progressive and self.path == next(reversed(self.server.responses)):
            # Keep the connection active while preventing completion of
            # the last part. The guest has to present frame zero first.
            self.server.started.set()
            deadline = time.monotonic() + 40
            while not self.server.release.wait(0.5):
                if time.monotonic() >= deadline or len(data) <= 1:
                    self.server.expired.set()
                    break
                self.wfile.write(data[:1])
                data = data[1:]
        sent = self.wfile.write(data)
        if self.server.single_file:
            self.server.receipts.append((self.path, self.headers.get("Range"), sent))
        if self.server.live and self.server.program_date_time:
            if self.path == "/v/part0.m4s":
                self.server.first_sent.set()
            elif self.path == "/v/live.m3u8":
                self.server.sent_playlists.append(data)


def check_live_delivery(seen, sent):
    """Require one GET per segment. A stale poster allows one refresh."""
    prefix = ["/", "/v/live.m3u8"]
    body = ["/v/init.mp4", "/v/part0.m4s", "/v/live.m3u8", "/v/part1.m4s"]
    for repeat in (0, 1):
        if seen == prefix + ["/v/live.m3u8"] * repeat + body:
            if sent is not None and sent != [DATED_FIRST] * (1 + repeat) + [DATED_LAST]:
                raise RuntimeError("missing or changed HLS program date window")
            return
    raise RuntimeError(f"unexpected request order {seen!r}")


def locate(frame):
    """Find the site's colored video frame regardless of window placement."""
    diff = ImageChops.difference(frame, Image.new("RGB", frame.size, (3, 132, 147)))
    r, g, b = diff.split()
    mask = ImageChops.lighter(ImageChops.lighter(r, g), b).point(lambda v: 255 if v <= 3 else 0)
    width, height = frame.size
    px = mask.load()
    for y in range(0, height - 210, 2):
        start = None
        for x in range(0, width):
            if px[x, y]:
                if start is None:
                    start = x
            elif start is not None:
                w = x - start
                if 302 <= w <= 550:
                    top = y
                    while top > 0 and px[start + 2, top - 1]:
                        top -= 1
                    bottom = y
                    while bottom < height and px[start + 2, bottom]:
                        bottom += 1
                    if abs((bottom - top) / w - 240 / 352) < 0.02:
                        return start, top, w / 352
                start = None
    raise RuntimeError("page did not render the expected video frame")


def verify_frame(frame, anchor, expected):
    x, y, scale = anchor
    area = (x + 8 * scale, y + 8 * scale, x + 344 * scale, y + 162 * scale)
    actual = frame.crop(tuple(map(round, area))).resize((8, 4), Image.Resampling.BOX).tobytes()
    distances = {n: round(sum(abs(a - b) for a, b in zip(actual, ref)) / len(ref), 1)
                 for n, ref in FRAMES.items()}
    if min(distances, key=distances.get) != expected or distances[expected] > 8:
        raise RuntimeError(f"frame {expected} did not match FFmpeg, mean errors {distances}")
    print(f"verified frame {expected}, RGB mean error {distances[expected]}", flush=True)


def audio_windows(path, start, *, crossings=(7, 10), require_majority=False):
    # The WAV header's final lengths are unknown until QEMU closes the
    # output. Inspect complete stereo samples only, bounded to 8 MiB.
    with path.open("rb") as stream:
        head = stream.read(44)
        if (head[:4] != b"RIFF" or head[8:12] != b"WAVE" or head[36:40] != b"data"
                or int.from_bytes(head[24:28], "little") != 48000
                or int.from_bytes(head[22:24], "little") != 2):
            raise RuntimeError("QEMU did not emit stereo PCM at 48000 Hz")
        stream.seek(max(44, start, path.stat().st_size - 8 * 1024 * 1024))
        raw = stream.read(8 * 1024 * 1024)
    samples = array.array("h")
    samples.frombytes(raw[:len(raw) // 4 * 4])
    if sys.byteorder == "big":
        samples.byteswap()
    left = samples[::2]
    # The existing Spiral soundtrack's second half has 8–9 positive
    # zero crossings in a 20 ms window at normal speed. The web player
    # can request a different reference range for the resampled source.
    found = 0
    observed = {}
    for i in range(0, len(left) - 959, 960):
        block = left[i:i + 960]
        if max(block) > 50 and min(block) < -50:
            up = sum(a < 0 <= b for a, b in zip(block, block[1:]))
            observed[up] = observed.get(up, 0) + 1
            if crossings[0] <= up <= crossings[1]:
                found += 1
    if require_majority and observed and 2 * found <= sum(observed.values()):
        raise RuntimeError(f"AC97 pitch outside {crossings} crossings per 20 ms: {observed}")
    if observed and found < 3:
        print(f"AC97 crossings per 20 ms, expected {crossings}: {observed}", flush=True)
    return found


def exercise(qmp, out, root, reader, server):
    serial = root / "serial.log"
    # Loaded TCG hosts can spend most of the startup budget in OVMF.
    # Playback and in-flight frame assertions keep their separate limits.
    gui["wait_ready"](serial, "software", 240)
    gui["wait_for_gui_cycles"](serial, 1)
    boot = serial.read_text(errors="replace")
    if "audio output = AC97 PCM 48000 Hz stereo" not in boot:
        raise RuntimeError("AC97 not available")
    if "phone shell ready" in boot:
        enable_developer(qmp, serial)
    key, command, capture, _ = actions(qmp, out, root, reader, "hls")
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    command("open browser")
    gui["wait_for_gui_cycles"](serial, 2)
    key("ctrl", "l")
    gui["wait_for_gui_cycles"](serial, 1)
    command(f"http://10.0.2.2:{server.server_port}/")

    def shot(name):
        w, h, rgb = capture(name)
        return Image.frombytes("RGB", (w, h), rgb)

    if server.live:
        until = time.monotonic() + 60
        while "/v/live.m3u8" not in server.seen:
            if time.monotonic() >= until:
                raise TimeoutError(f"no initial live manifest, requests={server.seen!r}")
            time.sleep(0.3)
        ready = shot("live-ready")
        x, y, scale = locate(ready)
        gui["wait_for_gui_cycles"](serial, 2)
        if server.seen != ["/", "/v/live.m3u8"]:
            raise RuntimeError(f"unexpected pre-playback request {server.seen!r}")
        print("verified live poster, no refresh or media GET before play", flush=True)
        touch(qmp, round(x + 176 * scale), round(y + 112 * scale))
    until = time.monotonic() + 125
    while time.monotonic() < until:
        log = serial.read_text(errors="replace")
        if "PANIC:" in log or log.count("UEFI entry reached") > 1:
            raise RuntimeError("browser stopped while loading the movie")
        if "video offloaded to AP worker" in log and next(reversed(server.responses)) in server.seen:
            break
        time.sleep(.22)
    else:
        raise TimeoutError(f"missing segment or video worker, requests={server.seen!r}")

    if server.progressive:
        try:
            if not server.started.wait(5):
                raise RuntimeError("final response did not reach the body")
            path = out / "hls-buffered.ppm"
            deadline = time.monotonic() + 20
            while time.monotonic() < deadline:
                time.sleep(0.4)
                qmp.call("screendump", filename=str(path))
                w, h, rgb = gui["read_ppm"](path)
                first = Image.frombytes("RGB", (w, h), rgb)
                try:
                    verify_frame(first, locate(first), 0)
                except RuntimeError:
                    continue
                if server.expired.is_set():
                    raise RuntimeError("video only appeared after the last response ended")
                print("verified decoded first frame during partial final response", flush=True)
                break
            else:
                raise TimeoutError("initial group was not playable during the next download")
        finally:
            server.release.set()

    if server.live:
        gui["wait_for_gui_cycles"](serial, 4)
    move_pointer(qmp, 690, 934)
    gui["wait_for_gui_cycles"](serial, 2)
    first = shot("live-ended" if server.live else "paused")
    anchor = locate(first)
    print("video frame origin and scale", anchor, flush=True)
    verify_frame(first, anchor, 11 if server.live else 0)

    def press(x, y):
        ox, oy, scale = anchor
        touch(qmp, round(ox + x * scale), round(oy + y * scale))
        gui["wait_for_gui_cycles"](serial, 1)

    # The default browser layout at 336 px uses a 73 px seek rail.
    # Select a timestamp inside frame six, the first frame in part1.
    rail = 119 if server.captions else 73
    press(8 + 57 + rail * 0.54, 8 + 224 - 25)
    gui["wait_for_gui_cycles"](serial, 3)
    second = shot("seek")
    verify_frame(second, anchor, 6)
    if server.captions:
        verify_languages(press, key, shot, anchor, second, serial)
    wav = root / "guest.wav"
    start = wav.stat().st_size
    press(8 + 336 - 28, 8 + 224 - 25)
    press(176, 94)
    move_pointer(qmp, 690, 934)
    gui["wait_for_gui_cycles"](serial, 4)
    last = shot("played")
    verify_frame(last, anchor, 11)
    windows = audio_windows(wav, start)
    if windows < 3:
        raise RuntimeError(f"insufficient decoded audio in guest output ({windows} windows)")
    if server.live:
        check_live_delivery(server.seen, server.sent_playlists)
        if server.program_date_time:
            print("verified overlapping UTC dates and one GET per segment", flush=True)
        orders = None
    elif server.single_file:
        check_single_file_delivery(server)
        print("verified HLS byte ranges, one complete media GET without Range", flush=True)
        orders = None
    elif server.captions:
        # The three requests can arrive in any order on the broker's
        # independent lanes. Reject duplicate or unexpected requests.
        if server.seen[:1] != ["/"] or sorted(server.seen) != sorted(server.responses):
            raise RuntimeError(f"unexpected movie or track requests {server.seen!r}")
        orders = None
    else:
        orders = [list(server.responses)]
    if orders is not None and server.seen not in orders:
        raise RuntimeError(f"unexpected request order {server.seen!r}")
    if serial.read_text(errors="replace").count("UEFI entry reached") != 1:
        raise RuntimeError("unexpected reboot")
    print(f"verified {server.kind} order, AP playback, seek, unmute and {windows} PCM windows")


def main():
    parser = arguments(__doc__)
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--webm", choices=("vp8", "vp9", "av1"),
                        help="check a direct WebM clip with Opus instead of HLS")
    source.add_argument("--mp4", choices=("vp9", "av1"),
                        help="check a direct VP9 or AV1 MP4 with AAC")
    source.add_argument("--captions", action="store_true",
                        help="switch WebVTT languages on a paused MP4")
    source.add_argument("--dash", action="store_true",
                        help="pair AVC and AAC from separate DASH representations")
    source.add_argument("--master", action="store_true",
                        help="choose an affordable HLS rendition before requesting segments")
    source.add_argument("--in-band-video", action="store_true",
                        help="play a master whose video group is carried in the selected segments")
    source.add_argument("--live", action="store_true",
                        help="publish a rolling window, check explicit play and transition to ENDLIST")
    source.add_argument("--adaptive", action="store_true",
                        help="throttle the first body and require a matching lower rendition")
    source.add_argument("--ts", action="store_true", help="use two MPEG-TS media segments")
    parser.add_argument("--single-file", action="store_true",
                        help="one HLS VOD file split by byte ranges, optionally with --ts")
    parser.add_argument("--progressive", action="store_true",
                        help="require the first frame while the final HTTP body is incomplete")
    parser.add_argument("--program-date-time", action="store_true",
                        help="require --live with overlapping, UTC-equivalent program dates")
    args = parser.parse_args()
    if args.single_file and any((args.master, args.in_band_video, args.dash, args.captions,
                                 args.webm, args.mp4, args.live, args.adaptive, args.progressive)):
        parser.error("--single-file accepts only --ts among the other media options")
    if args.program_date_time and not args.live:
        parser.error("--program-date-time requires --live")
    if (args.mp4 or args.webm or args.live or args.captions) and args.progressive:
        parser.error("--progressive applies to finite HLS and DASH only")
    with ThreadingHTTPServer(("127.0.0.1", 0), Site) as server:
        server.kind = (args.webm.upper() + "/Opus") if args.webm else "HLS"
        server.adaptive = args.adaptive
        server.live = args.live
        server.captions = args.captions
        server.single_file = args.single_file
        if args.single_file:
            server.kind = "single-file HLS " + ("MPEG-TS" if args.ts else "fMP4")
            server.responses = single_file_site(args.ts)
            server.receipts = []
        elif args.live:
            server.program_date_time = args.program_date_time
            server.kind = "dated live HLS" if args.program_date_time else "live HLS"
            server.responses = live_site(args.program_date_time)
            server.first_sent = threading.Event()
            server.sent_playlists = [] if args.program_date_time else None
        elif args.captions:
            server.kind = "WebVTT"
            server.responses = caption_site()
        elif args.dash:
            server.kind = "MPEG-DASH"
            server.responses = dash_site()
        elif args.adaptive:
            server.kind = "adaptive HLS"
            server.responses = adaptive_site()
        elif args.webm:
            server.responses = movie_site(args.webm, "webm")
        elif args.mp4:
            server.kind = args.mp4.upper() + "/AAC"
            server.responses = movie_site(args.mp4, "mp4")
        elif args.master or args.in_band_video:
            server.responses = master_site(args.in_band_video)
        else:
            server.responses = TS_RESPONSES if args.ts else RESPONSES
        server.seen = []
        server.progressive = args.progressive
        server.started = threading.Event()
        server.release = threading.Event()
        server.expired = threading.Event()
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            run(args, lambda *a: exercise(*a, server), network=True, devices=(
                "-audiodev", "wav,id=sink,path=guest.wav,out.frequency=48000,out.channels=2,out.format=s16",
                "-device", "AC97,audiodev=sink",
            ))
        finally:
            server.release.set()
            server.shutdown()
            thread.join(timeout=5)


if __name__ == "__main__":
    main()
