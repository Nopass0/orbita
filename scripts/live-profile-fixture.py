"""Streaming checks for temporary qemu-live-compiler.py image copies only.

No device paths, firmware access, mounts or disk utilities. The writer accepts
a fresh test output directory and edits only its separate stick.img copy.
"""
import hashlib
from pathlib import Path
import runpy
import struct
import zlib


MIB = 1024 * 1024
SECTOR = 512


def profile_extent(path):
    """Locate a contiguous profile in a prepared Orbita GPT image."""
    tool = runpy.run_path(str(Path(__file__).with_name("make-live-usb.py")))
    start = tool["ESP_START"]
    with path.open("rb") as source:
        source.seek(start * SECTOR)
        vbr = source.read(SECTOR)
        if (len(vbr) != SECTOR or vbr[13] not in (1, 2, 4, 8, 16)
                or struct.unpack_from("<H", vbr, 11)[0] != SECTOR
                or struct.unpack_from("<HB", vbr, 14) != (tool["RESERVED"], 2)
                or struct.unpack_from("<I", vbr, 44)[0] != 2):
            raise ValueError("unexpected Live filesystem geometry")
        esp, fat = struct.unpack_from("<II", vbr, 32)
        data = (start + tool["RESERVED"] + 2 * fat) * SECTOR
        end = (start + esp) * SECTOR
        if data >= end or path.stat().st_size != end + 2048 * SECTOR:
            raise ValueError("fixture requires an unmodified Orbita GPT layout")

        # A larger EFI and a separate application can both grow the ESP.
        # Infer each size from its own entry, then reproduce all extents.
        source.seek(data + 96)
        record, desktop = source.read(32), source.read(32)
        source.seek(data + 2 * vbr[13] * SECTOR + 64)
        loader = source.read(32)
        length, extra, size = (int.from_bytes(r[28:32], "little")
                               for r in (record, desktop, loader))
        volume = tool["Layout"](length // MIB, desktop_bytes=extra, loader_bytes=size)
        if (vbr[13] != volume.spc or esp != volume.esp_sectors or fat != volume.fat_sectors
                or length != volume.profile_bytes or size < 256):
            raise ValueError("fixture requires an unmodified Orbita GPT layout")
        unit = volume.cluster_bytes
        cluster = 6 + (size + unit - 1) // unit
        first = data + (cluster - 2) * unit
        entry = tool["fat_entry"]
        expected = entry(b"TELEGRAMORB", 0x21, cluster + length // unit, extra) if extra else bytes(32)
        if (loader != entry(b"BOOTX64 EFI", 32, 6, size) or desktop != expected or
                record != entry(b"ORBITA  DAT", 32, cluster, length) or first + length + extra > end):
            raise ValueError("fixture requires a bounded ORBITA.DAT")
        source.seek(first)
        marker = source.read(SECTOR)
        if (marker[:16] != b"ORBITA-PERSIST-1" or marker[16:32] == bytes(16) or
                struct.unpack_from("<II", marker, 32) != (length, length ^ 0xffffffff)):
            raise ValueError("missing profile marker")
        return first, length, marker[16:32]


def newest(stream, layout):
    """Validate the newest nonempty bank and return its generation and extent."""
    first, length, identity = layout
    stride = length // 2 - SECTOR
    best = None
    for offset in (first + SECTOR, first + SECTOR + stride):
        stream.seek(offset)
        header = stream.read(SECTOR)
        if header == bytes(SECTOR):
            continue
        magic, generation, size, crc, uid, header_crc = struct.unpack_from("<8sQII16sI", header)
        if (magic != b"ORBSNAP1" or not generation or not 0 < size <= stride - SECTOR or
                uid != identity or header_crc != zlib.crc32(header[:40])):
            raise ValueError("bad Live bank header")
        if not best or generation > best[0]:
            best = generation, offset, size, crc
    if not best:
        raise ValueError("save a baseline profile first")
    generation, offset, size, expected = best
    stream.seek(offset + SECTOR)
    crc = 0
    for position in range(0, size, MIB):
        buf = stream.read(min(MIB, size - position))
        if len(buf) != min(MIB, size - position):
            raise ValueError("truncated bank")
        crc = zlib.crc32(buf, crc)
    if expected != crc:
        raise ValueError("invalid profile data checksum")
    return generation, offset, size


def prefix(index):
    name = f"zz-live-profile-{index:04d}.bin".encode("ascii")
    return struct.pack("<II", 0, len(name)) + name + struct.pack("<II", 2, MIB)


def payload(index):
    # Each file has a distinct repeatable content and no shared host assets.
    return hashlib.shake_256(prefix(index)).digest(65536)


def seed_test_files(output, mib):
    """Insert test data into the inactive bank of a disposable guest image."""
    path = output / "stick.img"
    if (not 1 <= mib <= 512 or not path.is_file() or path.is_symlink() or
            path.resolve().parent != output.resolve() or path.stat().st_nlink != 1):
        raise ValueError("a private regular stick.img copy is required")
    layout = profile_extent(path)
    first, length, identity = layout
    stride = length // 2 - SECTOR
    with path.open("r+b") as stream:
        generation, active, size = newest(stream, layout)
        if size > 8 * MIB:
            raise ValueError("unexpectedly large baseline")
        stream.seek(active + SECTOR)
        baseline = stream.read(size)
        if baseline[:8] != b"ORBTREE1" or baseline[-4:] != bytes([255]) * 4:
            raise ValueError("unknown profile format")
        target = first + SECTOR + (stride if active == first + SECTOR else 0)
        attrs = struct.pack("<IIIIII", 0o600, 0o100600, 0, 0, 0, 0)
        total = size + mib * (len(prefix(0)) + MIB + len(attrs))
        if total > stride - SECTOR:
            raise ValueError("synthetic files do not fit in this profile")
        stream.seek(target + SECTOR)
        body = baseline[:-4]
        stream.write(body)
        crc = zlib.crc32(body)
        for index in range(mib):
            block = payload(index)
            for data in (prefix(index), *([block] * 16), attrs):
                stream.write(data)
                crc = zlib.crc32(data, crc)
        stream.write(baseline[-4:])
        crc = zlib.crc32(baseline[-4:], crc)
        if stream.tell() != target + SECTOR + total:
            raise ValueError("unexpected fixture length")
        head = struct.pack("<8sQII16s", b"ORBSNAP1", generation + 1, total, crc, identity)
        stream.seek(target)
        stream.write((head + struct.pack("<I", zlib.crc32(head))).ljust(SECTOR, b"\x00"))
    return generation + 1


def check_test_files(path, mib, minimum_generation):
    """Check every fixture byte in the guest's newly published generation."""
    with path.open("rb") as stream:
        generation, offset, size = newest(stream, profile_extent(path))
        if generation < minimum_generation:
            raise ValueError("the guest did not publish the expected generation")
        stream.seek(offset + SECTOR)
        end = offset + SECTOR + size
        for index in range(mib):
            key = prefix(index)
            tail = b""
            while stream.tell() < end:
                buf = tail + stream.read(min(65536, end - stream.tell()))
                pos = buf.find(key)
                if pos != -1:
                    stream.seek(stream.tell() - len(buf) + pos + len(key))
                    break
                tail = buf[1-len(key):]
            else:
                raise ValueError(f"missing synthetic file {index}")
            block = payload(index)
            for _ in range(16):
                if stream.tell() + len(block) > end or stream.read(len(block)) != block:
                    raise ValueError(f"changed synthetic file {index}")
        print(f"Verified {mib} MiB of files in generation {generation}", flush=True)
        return generation
