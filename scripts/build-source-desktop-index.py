#!/usr/bin/env python3
"""Publish an authenticated sparse index of the canonical desktop system tar."""
import argparse
import hashlib
import os
from pathlib import Path
import re
import struct
import tempfile


PROFILES = Path(__file__).resolve().parents[1] / "crates/orbita-linux-abi/profiles"
VOLUME = PROFILES / "source-desktop.lock"
INDEX = PROFILES / "source-desktop-index.lock"
EXTRAS = PROFILES.parents[1] / "orbita-compat/profiles"
EXTRA_VOLUME = EXTRAS / "source-desktop-extra.lock"
EXTRA_INDEX = EXTRAS / "source-desktop-extra-index.lock"
PAGE = 4096
SECTOR = 512
MAX_INDEX = 1 << 20


def pinned(path, limit):
    spec = path.read_text(encoding="ascii")
    if not re.fullmatch(r"[1-9][0-9]{0,7} [0-9a-f]{64}\n", spec):
        raise ValueError("invalid system lock")
    length, digest = spec.split()
    length = int(length)
    if length % SECTOR or length > limit:
        raise ValueError("invalid system length")
    return length, bytes.fromhex(digest)


def digest(data):
    return hashlib.sha256(data).digest()


class Pages:
    """Read the known volume once. Authenticate each subsequent read again."""
    def __init__(self, source, *, extra=False):
        self.source = source
        self.length, self.root = pinned(EXTRA_VOLUME, 16 << 20) if extra else pinned(VOLUME, 64 << 20)
        self.hashes = []
        full = hashlib.sha256()
        for at in range(0, self.length, PAGE):
            size = min(PAGE, self.length - at)
            block = source.read(size)
            if len(block) != size:
                raise ValueError("short desktop volume")
            self.hashes.append(digest(block))
            full.update(block)
        if source.read(1) or full.digest() != self.root:
            raise ValueError("incorrect desktop system volume")
        self.cached = None

    def fetch(self, start, size):
        if size < 0 or size > PAGE or start + size > self.length:
            raise ValueError("invalid metadata range")
        data = bytearray()
        while size:
            number, skip = divmod(start, PAGE)
            if number != self.cached:
                self.source.seek(number * PAGE)
                self.page = self.source.read(PAGE)
                if digest(self.page) != self.hashes[number]:
                    raise ValueError("system volume changed during indexing")
                self.cached = number
            count = min(PAGE - skip, size)
            data.extend(self.page[skip:skip + count])
            start += count
            size -= count
        return data


def encode(source, *, extra=False):
    volume = Pages(source, extra=extra)
    encoded = bytearray(struct.pack("<8sII32s", b"ORBSDI01", volume.length, PAGE, volume.root))
    encoded += b"".join(volume.hashes)
    pos = 0
    regular = links = modules = 0
    while pos < volume.length:
        header = volume.fetch(pos, SECTOR)
        encoded += header
        pos += SECTOR
        if not any(header):
            continue
        size = int(header[124:136].strip(b" \0"), 8)
        if header[156] == ord("2") and not size:
            links += 1
            continue
        if header[156] != ord("0") or not 0 < size <= 16 << 20:
            raise ValueError("unexpected desktop tar record")
        regular += 1
        prefix = volume.fetch(pos, min(8, size))
        if prefix == b"ORBIMG\x04\x01":
            count = int.from_bytes(volume.fetch(pos + 16, 4), "little")
            if not 1 <= count <= 24 or 64 + 28 * count > size:
                raise ValueError("invalid desktop library")
            prefix = volume.fetch(pos, 64 + 28 * count)
            modules += 1
        encoded += struct.pack("<H", len(prefix)) + prefix
        pos += (size + SECTOR - 1) // SECTOR * SECTOR
    encoded.extend(bytes(-len(encoded) % SECTOR))
    counts = (28, 0, 28) if extra else (680, 76, 369)
    if pos != volume.length or (regular, links, modules) != counts:
        raise ValueError("unexpected system directory")
    return encoded


def publish(source, destination):
    with source.open("rb") as stream:
        data = encode(stream)
    if (len(data), digest(data)) != pinned(INDEX, MAX_INDEX):
        raise ValueError("different desktop index")
    with tempfile.NamedTemporaryFile(dir=destination.parent, delete=False) as temp:
        name = Path(temp.name)
        try:
            temp.write(data)
            temp.flush()
            os.fsync(temp.fileno())
            os.link(name, destination)
        finally:
            name.unlink(missing_ok=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("volume", type=Path)
    parser.add_argument("index", type=Path)
    args = parser.parse_args()
    publish(args.volume, args.index)
