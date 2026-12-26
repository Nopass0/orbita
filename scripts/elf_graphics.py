"""Decode bounded PNGs from guest engines and verify Servo's page checks."""
from __future__ import annotations

import base64
import contextlib
import hashlib
import http.server
from pathlib import Path
import re
import struct
import threading
import zlib

ROOT = Path(__file__).resolve().parent / "fixtures/servo"
FILES = {"servo.html": "text/html", "servo.css": "text/css", "servo.js": "text/javascript"}
LIMIT = 256 << 10
SIZE = (320, 240)


@contextlib.contextmanager
def serve(*, navigation=False):
    """Serve just the allowlisted resources of the selected local test."""
    served = set()
    files = FILES.copy()
    if navigation:
        files.update({"next.html": "text/html", "answer.txt": "text/plain"})

    class Page(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            filename = self.path.removeprefix("/")
            if filename not in files:
                self.send_error(404)
                return
            data = (ROOT / filename).read_bytes()
            self.send_response(200)
            self.send_header("Content-Type", files[filename] + "; charset=utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            served.add(filename)

    with http.server.ThreadingHTTPServer(("127.0.0.1", 18165), Page) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield
            if set(files) != served:
                raise ValueError("missing guest HTTP requests: " + str(set(files) - served))
        finally:
            server.shutdown()
            thread.join()


def pixels(blob: bytes, *, expected=SIZE):
    """Decode bounded non-interlaced RGB8/RGBA8 data. Reject damaged chunks."""
    if len(blob) > LIMIT or not blob.startswith(b"\x89PNG\r\n\x1a\n"):
        raise ValueError("invalid PNG signature or size")
    pos = 8
    channels = 0
    compressed = bytearray()
    while pos + 12 <= len(blob):
        length, tag = struct.unpack_from(">I4s", blob, pos)
        end = pos + length + 8
        if end + 4 > len(blob) or zlib.crc32(blob[pos + 4:end]) != int.from_bytes(blob[end:end+4], "big"):
            raise ValueError("incomplete PNG chunk or CRC error")
        data = blob[pos + 8:end]
        if tag == b"IHDR":
            if pos != 8 or length != 13:
                raise ValueError("invalid PNG header")
            width, height, depth, mode, comp, filtering, interlace = struct.unpack(">IIBBBBB", data)
            if (width, height) != expected or depth != 8 or mode not in (2, 6) or comp or filtering or interlace:
                raise ValueError("invalid guest image geometry or format")
            channels = 4 if mode == 6 else 3
        elif not channels:
            raise ValueError("missing PNG header")
        elif tag == b"IDAT":
            compressed.extend(data)
        elif tag == b"IEND":
            if data or end + 4 != len(blob):
                raise ValueError("invalid PNG end")
            break
        elif not tag[0] & 32:
            raise ValueError("unexpected critical PNG chunk")
        pos = end + 4
    else:
        raise ValueError("missing PNG end")
    stride = width * channels
    total = (stride + 1) * height
    stream = zlib.decompressobj()
    raw = stream.decompress(compressed, total + 1)
    if len(raw) != total or not stream.eof or stream.unused_data or stream.unconsumed_tail:
        raise ValueError("invalid or oversized PNG data")
    out = bytearray(stride * height)
    pos = 0
    for y in range(height):
        method = raw[pos]
        pos += 1
        if method > 4:
            raise ValueError("invalid PNG filter")
        for x in range(stride):
            i = y * stride + x
            a = out[i - channels] if x >= channels else 0
            b = out[i - stride] if y else 0
            c = out[i - channels - stride] if x >= channels and y else 0
            if method == 4:
                p = a + b - c
                da, db, dc = abs(p - a), abs(p - b), abs(p - c)
                delta = a if da <= db and da <= dc else b if db <= dc else c
            else:
                delta = (0, a, b, (a + b) // 2)[method]
            out[i] = (raw[pos] + delta) & 255
            pos += 1
    return out, channels


def read_frame(log: str, engine: str, *, live=False) -> bytes:
    """Reassemble exactly one length- and SHA-checked guest result."""
    if engine not in ("servo", "chromium", "chrome", "telegram"):
        raise ValueError("unknown rendering engine")
    prefix = r"^\[app\] elf: " + engine + " "
    headers = re.findall(prefix + r"(PNG|base64) (\d+) ([\da-f]{64})\r?$", log, re.M)
    if len(headers) != 1:
        raise ValueError("expected a single guest frame")
    kind, length, digest = headers[0]
    if (kind == "base64") != live:
        raise ValueError("unexpected image transport")
    if not 0 < int(length) <= LIMIT:
        raise ValueError("invalid frame length")
    blob = bytearray()
    for index, row in enumerate(re.finditer(prefix + r"row (\d+) ([\da-f]{2,192})\r?$", log, re.M)):
        if int(row[1]) != index or len(blob) + len(row[2]) // 2 > int(length):
            raise ValueError("out of order or oversized frame")
        blob.extend(bytes.fromhex(row[2]))
    if len(blob) != int(length) or hashlib.sha256(blob).hexdigest() != digest:
        raise ValueError("damaged or incomplete guest PNG")
    if live:
        blob = base64.b64decode(blob, validate=True)
    return bytes(blob)


def verify(log: str, *, live=False, public=False, media=False):
    """Check the pixels of a page captured through Servo."""
    blob = read_frame(log, "servo", live=live)
    rgb, channels = pixels(blob)
    if media:
        # The guest checks actual dimensions, playing state and two PNGs
        # from different playback positions. Reject an empty video area
        # even if a background, caption or browser chrome is visible.
        markers = re.findall(
            r"^\[app\] elf: Servo WebM two frames 160x90 ([1-9]\d{0,6}) ([1-9]\d{0,6})\r?$",
            log, re.M)
        if not live or len(markers) != 1 or abs(int(markers[0][0]) - int(markers[0][1])) < 100:
            raise ValueError("invalid WebM playback positions")
        colors = set()
        for y in range(40, 200, 2):
            for x in range(10, 310, 2):
                i = (SIZE[0] * y + x) * channels
                if channels == 3 or rgb[i+3] == 255:
                    colors.add(bytes(rgb[i:i+3]))
                if len(colors) >= 64:
                    return bytes(blob)
        raise ValueError("blank WebM frame")
    if public:
        # The public document can change its style. The guest has already
        # checked its URL, title and body. Reject blank or transparent frames.
        colors = set()
        for i in range(0, len(rgb), channels):
            if channels == 3 or rgb[i+3] == 255:
                colors.add(bytes(rgb[i:i+3]))
            if len(colors) >= 8:
                return bytes(blob)
        raise ValueError("empty public page")
    for x, y, color in ((6, 6, "101c34"), (30, 110, "1b3154"),
                        (55, 175, "50bd79"), (265, 175, "50bd79")):
        i = (SIZE[0] * y + x) * channels
        if rgb[i:i + 3].hex() != color or channels == 4 and rgb[i + 3] != 255:
            raise ValueError(f"incorrect CSS/JS pixel at {x},{y}: {rgb[i:i+channels].hex()}")
    return bytes(blob)
