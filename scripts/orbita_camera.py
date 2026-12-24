"""Opt-in, file-backed Motion JPEG source for the portable Orbita VM.

One immutable source is selected before QEMU starts. The guest cannot
supply a path, open a camera or request any other host operation.
"""
import os
from pathlib import Path
import stat
import struct

try:
    from orbita_port import Channel
except ModuleNotFoundError:
    from scripts.orbita_port import Channel

INPUT_LIMIT = 16 << 20
FRAME_LIMIT = 512 << 10
FRAME_COUNT = 4096
PORT = "org.orbita.camera.v1"


def jpeg_end(data, start, stop):
    """Read JPEG marker lengths, including embedded EXIF thumbnails."""
    end = min(stop, start + FRAME_LIMIT)
    if data[start:start + 2] != b"\xff\xd8":
        raise ValueError("camera expects JPEG, Motion JPEG or MJPEG AVI")
    pos = start + 2
    dimensions = entropy = scan = False
    while pos < end:
        if entropy:
            pos = data.find(b"\xff", pos, end)
        if pos < 0 or data[pos] != 255:
            break
        while pos < end and data[pos] == 255:
            pos += 1
        if pos == end:
            break
        marker = data[pos]
        pos += 1
        if entropy and (not marker or 0xD0 <= marker <= 0xD7):
            continue
        if marker == 0xD9 and dimensions and scan:
            return pos
        if marker in (0, 1) or 0xD0 <= marker <= 0xD9 or pos + 2 > end:
            break
        entropy = False
        length, = struct.unpack_from(">H", data, pos)
        if length < 2 or pos + length > end:
            break
        if marker in (0xC0, 0xC1, 0xC2):
            if dimensions or length < 8 or data[pos + 2] != 8:
                break
            height, width = struct.unpack_from(">HH", data, pos + 3)
            if not (0 < width <= 1920 and 0 < height <= 1920 and width * height <= 1920 * 1080):
                raise ValueError("invalid camera dimensions")
            dimensions = True
        elif marker == 0xDA:
            if not dimensions or length < 8:
                break
            entropy = scan = True
        pos += length
    raise ValueError("truncated, unsupported or oversized camera JPEG")


def chunks(data, pos, end):
    while pos < end:
        if pos + 8 > end:
            raise ValueError("incomplete AVI chunk")
        kind, size = struct.unpack_from("<4sI", data, pos)
        start = pos + 8
        pos = start + size + (size & 1)
        if pos > end:
            raise ValueError("truncated AVI payload")
        yield kind, start, start + size


def frames(data):
    """Return zero-copy views only after checking the complete file."""
    if not 0 < len(data) <= INPUT_LIMIT:
        raise ValueError("camera input must be 1 byte to 16 MiB")
    view = memoryview(data)
    result = []

    def add(start, end, exact):
        if len(result) >= FRAME_COUNT:
            raise ValueError("camera input exceeds 4096 frames")
        if exact and start == end:
            if not result:
                raise ValueError("an AVI hold must follow a real image")
            result.append(result[-1])
            return end
        stop = jpeg_end(data, start, end)
        if exact and stop != end:
            raise ValueError("trailing data inside AVI frame")
        result.append(view[start:stop])
        return stop

    def movie(start, end, nested=False):
        for tag, left, right in chunks(data, start, end):
            if tag == b"LIST" and data[left:left + 4] == b"rec ":
                if nested:
                    raise ValueError("nested AVI record")
                movie(left + 4, right, True)
            elif tag[2:] in (b"dc", b"db"):
                add(left, right, True)

    if data.startswith(b"RIFF"):
        if data[8:12] != b"AVI " or struct.unpack_from("<I", data, 4)[0] + 8 != len(data):
            raise ValueError("invalid MJPEG AVI")
        for tag, left, right in chunks(data, 12, len(data)):
            if tag == b"LIST" and data[left:left + 4] == b"movi":
                movie(left + 4, right)
    else:
        pos = 0
        while pos < len(data):
            pos = add(pos, len(data), False)
    if not result:
        raise ValueError("camera input has no JPEG frames")
    return tuple(result)


def load(path):
    path = Path(path)
    if not path.is_file():
        raise ValueError("camera input must be a regular file")
    with path.open("rb") as source:
        info = os.fstat(source.fileno())
        if not stat.S_ISREG(info.st_mode) or info.st_size > INPUT_LIMIT:
            raise ValueError("camera input must be a regular file up to 16 MiB")
        return frames(source.read(INPUT_LIMIT + 1))


def serve(port, images):
    i = 0
    while True:
        request = bytearray()
        while len(request) < 8:
            piece = port.read(8 - len(request))
            if not piece:
                return
            request.extend(piece)
        magic, sequence = struct.unpack("<4sI", request)
        if magic != b"OCR1" or not sequence:
            raise ValueError("invalid camera request")
        image = images[i]
        i = (i + 1) % len(images)
        for block in (struct.pack("<4sII", b"OCF1", sequence, len(image)), image):
            remaining = memoryview(block)
            while remaining:
                n = port.write(remaining)
                if not n:
                    raise BrokenPipeError("camera port closed")
                remaining = remaining[n:]


class Camera(Channel):
    """File-backed virtual camera on its own port."""

    def __init__(self, source):
        self.images = load(source)
        super().__init__("camera", "cam", 3, PORT)

    def serve(self, port):
        serve(port, self.images)

    def start(self, process):
        super().start(process)
        print(f"Camera connected, {len(self.images)} input frames", flush=True)
