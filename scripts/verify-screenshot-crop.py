#!/usr/bin/env python3
"""Compare an Orbita RGB8 region PNG against the same clean QEMU P6 frame."""

import argparse
import hashlib
import re
import struct
import sys
import zlib
from pathlib import Path

# The guest's RGB result is at most 8 MiB; the reference frame may be larger.
MAX_CAPTURE = 8 * 1024 * 1024
MAX_FRAME = 64 * 1024 * 1024
PNG = b"\x89PNG\r\n\x1a\n"
QMP_HEADER = re.compile(rb"P6\n([1-9][0-9]{0,4}) ([1-9][0-9]{0,4})\n255\n")


def read_bounded(path, maximum):
    with path.open("rb") as file:
        data = file.read(maximum + 1)
    if len(data) > maximum:
        raise ValueError(f"{path.name}: file exceeds the verification limit")
    return data


def ppm(data):
    """QMP screendump's canonical header, followed by exact RGB8 rows."""
    match = QMP_HEADER.match(data)
    if not match:
        raise ValueError("expected a QMP P6 screendump")
    w, h = map(int, match.groups())
    pixels = memoryview(data)[match.end():]
    if w * h * 3 != len(pixels):
        raise ValueError("reference frame has inconsistent RGB dimensions")
    return w, h, pixels


def png(data):
    """Validate CRCs and decode the guest encoder's IHDR/IDAT/IEND RGB8 subset."""
    if not data.startswith(PNG):
        raise ValueError("invalid PNG signature")
    position = len(PNG)
    chunks = []
    for kind in (b"IHDR", b"IDAT", b"IEND"):
        if position + 12 > len(data):
            raise ValueError(f"missing {kind.decode()} chunk")
        count, actual = struct.unpack_from(">I4s", data, position)
        end = position + 8 + count
        if actual != kind or end + 4 > len(data):
            raise ValueError(f"expected one complete {kind.decode()} chunk")
        crc, = struct.unpack_from(">I", data, end)
        if zlib.crc32(memoryview(data)[position + 4:end]) != crc:
            raise ValueError(f"invalid {kind.decode()} checksum")
        chunks.append(memoryview(data)[position + 8:end])
        position = end + 4
    ihdr, idat, iend = chunks
    if position != len(data) or len(ihdr) != 13 or iend:
        raise ValueError("unexpected PNG header, end chunk or trailing data")
    w, h, depth, colour, comp, filt, interlace = struct.unpack(">IIBBBBB", ihdr)
    if (depth, colour, comp, filt, interlace) != (8, 2, 0, 0, 0) or not w or not h:
        raise ValueError("expected opaque non-interlaced RGB8")
    row = w * 3
    if row * h > MAX_CAPTURE or max(w, h) > 65535:
        raise ValueError("PNG exceeds the guest RGB bounds")
    expected = (row + 1) * h
    decoder = zlib.decompressobj()
    scanlines = decoder.decompress(idat, expected + 1)
    if len(scanlines) != expected or not decoder.eof or decoder.unused_data:
        raise ValueError("invalid zlib stream or excess decoded data")
    decoded = bytearray()
    for i in range(0, expected, row + 1):
        pixels = bytearray(scanlines[i + 1:i + 1 + row])
        if scanlines[i] == 1:  # Sub predicts from the previous pixel on this row.
            for j in range(3, row):
                pixels[j] = (pixels[j] + pixels[j - 3]) & 255
        elif scanlines[i] != 0:
            raise ValueError("expected RGB8 filter 0 or 1")
        decoded.extend(pixels)
    return w, h, bytes(decoded)


def compare(frame, capture, x, y):
    """Return expected crop bytes and report the first different frame pixel."""
    fw, fh, pixels = frame
    w, h, got = capture
    if x < 0 or y < 0 or x + w > fw or y + h > fh:
        raise ValueError(f"crop {x},{y} + {w}×{h} lies outside {fw}×{fh}")
    result = b"".join(pixels[(p * fw + x) * 3:(p * fw + x + w) * 3]
                      for p in range(y, y + h))
    if got != result:
        offset = next(i for i, (a, b) in enumerate(zip(got, result)) if a != b)
        row, col = divmod(offset // 3, w)
        i = offset - offset % 3
        raise ValueError(f"first mismatch at ({x + col},{y + row}): "
                         f"PNG #{got[i:i+3].hex()}, frame #{result[i:i+3].hex()}")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("frame", type=Path)
    parser.add_argument("capture", type=Path)
    parser.add_argument("--x", type=int, required=True, help="physical left edge in the reference frame")
    parser.add_argument("--y", type=int, required=True, help="physical top edge in the reference frame")
    args = parser.parse_args()
    try:
        frame = ppm(read_bounded(args.frame, MAX_FRAME))
        capture = png(read_bounded(args.capture, MAX_CAPTURE + 128 * 1024))
        rgb = compare(frame, capture, args.x, args.y)
    except (OSError, ValueError, zlib.error) as error:
        print(f"Screenshot verification failed: {error}", file=sys.stderr)
        return 1
    w, h, _ = capture
    print(f"Exact {w}×{h} crop ({args.x},{args.y}); RGB SHA-256 {hashlib.sha256(rgb).hexdigest()}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
