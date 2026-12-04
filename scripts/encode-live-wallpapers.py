#!/usr/bin/env python3
"""Build bounded, independently zlib-compressed OWP1 Orbita wallpapers."""

import argparse
import hashlib
import json
import struct
import subprocess
import sys
import zlib
from pathlib import Path

from PIL import Image, __version__ as pillow_version

ROOT = Path(__file__).resolve().parents[1] / "assets" / "wallpapers" / "live"
FRAME_MS = 100
LIMIT = 2 * 1024**2
TOTAL_LIMIT = 6 * 1024**2
SOURCES = [
    ("wind-meadow", "painted-v2/Wind-Meadow.mp4", 144, "lanczos"),
    ("twilight-castle", "painted-v2/Twilight-Castle.mp4", 144, "lanczos"),
    ("castle-wheatwind", "pixel-v2/Castle-Wheatwind-Redrawn.gif", 200, "neighbor"),
    ("moonlit-willow-terraces", "pixel-v2/Moonlit-Willow-Terraces-Redrawn.gif", 200, "neighbor"),
]


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def decode(source, native_frames, width, height, scale):
    # Retain enough frames to keep the animation duration close to the original.
    # Source artwork has constant 25 FPS. Sample over one whole cycle, not a trim.
    frames = (native_frames * 40 + FRAME_MS // 2) // FRAME_MS
    duration = native_frames * 40
    filt = (
        f"fps={frames * 1000}/{duration}:round=near,"
        f"scale={width}:{height}:flags={scale},format=rgb24"
    )
    raw = subprocess.run(
        ["ffmpeg", "-nostdin", "-loglevel", "error", "-threads", "1", "-i",
         str(source), "-an", "-sn", "-filter_threads", "1", "-vf", filt,
         "-threads", "1", "-frames:v", str(frames), "-f", "rawvideo", "pipe:1"],
        check=True, stdout=subprocess.PIPE,
    ).stdout
    size = width * height * 3
    if len(raw) != size * frames:
        raise ValueError(f"{source}: expected {frames} frames, got {len(raw) // size}")
    return tuple(Image.frombytes("RGB", (width, height), raw[i:i + size])
                 for i in range(0, len(raw), size))


def encode(images):
    width, height = images[0].size
    count = len(images)
    assert 1 <= width <= 480 and 1 <= height <= 270 and 1 <= count <= 150
    # Use full-resolution samples across the complete animation, preserving
    # narrow highlights and fitting one stable palette for every frame.
    samples = images[::4]
    strip = Image.new("RGB", (width, height * len(samples)))
    for i, sample in enumerate(samples):
        strip.paste(sample, (0, i * height))
    palette = strip.quantize(colors=128, method=Image.Quantize.MEDIANCUT)
    colors = bytes(palette.getpalette()).ljust(768, b"\x00")
    assert len(colors) == 768
    indices = tuple(im.quantize(palette=palette, dither=Image.Dither.NONE).tobytes()
                    for im in images)
    records = bytearray(struct.pack("<4sHHHH", b"OWP1", width, height, count, FRAME_MS))
    records.extend(colors)
    for pixels in indices:
        section = zlib.compress(pixels, 9)
        records.extend(struct.pack("<I", len(section)))
        records.extend(section)
    return bytes(records), indices


def verify(binary, expected=None):
    """Verify every independent stream, palette-index size and exact file EOF."""
    magic, width, height, count, delay = struct.unpack_from("<4sHHHH", binary)
    assert magic == b"OWP1" and 1 <= width <= 480 and 1 <= height <= 270
    assert 1 <= count <= 150 and delay == FRAME_MS
    offset = 12 + 768
    digests = set()
    expanded = hashlib.sha256()
    for frame in range(count):
        size, = struct.unpack_from("<I", binary, offset)
        offset += 4
        assert 0 < size <= len(binary) - offset
        stream = zlib.decompressobj()
        pixels = stream.decompress(binary[offset:offset + size], width * height + 1)
        offset += size
        assert stream.eof and not stream.unused_data and not stream.unconsumed_tail
        assert len(pixels) == width * height
        if expected is not None:
            assert pixels == expected[frame]
        expanded.update(pixels)
        digests.add(sha256(pixels))
    assert offset == len(binary)
    return {"width": width, "height": height, "frame_count": count,
            "frame_ms": delay, "unique_frames": len(digests),
            "bytes": len(binary), "sha256": sha256(binary),
            "expanded_indices_sha256": expanded.hexdigest()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sources", type=Path, default=Path(__file__).resolve().parents[2] / "anime-wallpapers")
    parser.add_argument("--verify-only", action="store_true")
    args = parser.parse_args()
    manifest = ROOT / "manifest.json"
    if args.verify_only:
        data = json.loads(manifest.read_text())
        measured = []
        for expected in data["assets"]:
            result = verify((ROOT / expected["filename"]).read_bytes())
            assert all(expected[k] == v for k, v in result.items())
            assert result["bytes"] <= LIMIT
            measured.append(result["bytes"])
        assert sum(measured) == data["total_bytes"] <= TOTAL_LIMIT
        print(f"Verified {len(measured)} assets, {sum(measured):,} bytes")
        return
    all_assets = []
    total = 0
    for name, relative, native_frames, scale in SOURCES:
        source = args.sources / relative
        for width, height in ((288, 162), (256, 144), (240, 135), (224, 126), (208, 117), (192, 108)):
            binary, indices = encode(decode(source, native_frames, width, height, scale))
            if len(binary) <= min(LIMIT, TOTAL_LIMIT // 4):
                break
        else:
            raise ValueError(f"{source}: exceeds compressed budget")
        filename = name + ".owp"
        path = ROOT / filename
        path.write_bytes(binary)
        stats = verify(path.read_bytes(), indices)
        total += stats["bytes"]
        all_assets.append({"filename": filename,
                           "source": "anime-wallpapers/" + relative,
                           "source_sha256": sha256(source.read_bytes()),
                           "source_fps": 25, "source_frames": native_frames,
                           "scale": scale, **stats})
        print(f"{filename}: {width}x{height}, {stats['frame_count']} frames, "
              f"{stats['bytes']:,} bytes", flush=True)
    data = {
        "encoding": "OWP1",
        "generator": {
            "python": sys.version.split()[0],
            "pillow": pillow_version,
            "ffmpeg": subprocess.check_output(["ffmpeg", "-version"], text=True).splitlines()[0],
            "zlib": zlib.ZLIB_RUNTIME_VERSION,
        },
        "total_bytes": total,
        "assets": all_assets,
    }
    manifest.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")
    print(f"Total: {total:,} bytes", flush=True)


if __name__ == "__main__":
    main()
