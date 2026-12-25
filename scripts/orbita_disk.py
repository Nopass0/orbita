#!/usr/bin/env python3
"""Create an empty OrbitaFS v1 QEMU image without touching existing media.

The portable bundle may run on machines with Python and QEMU alone. Keep this
small encoder byte-compatible with orbita_fs::diskfs::OrbitaDiskFs::format.
"""
import argparse
import os
from pathlib import Path
import struct


def create(path, mib):
    """Provision a new sparse file, writing the volume header last."""
    if not isinstance(mib, int) or isinstance(mib, bool) or not 1 <= mib <= 65536:
        raise ValueError("Expected 1–65536 MiB")
    blocks = mib * 2048
    bitmap_sectors = (blocks + 4095) // 4096
    inodes = min(4096, max(128, blocks // 64)) // 4 * 4
    table = 1 + bitmap_sectors
    first = table + inodes // 4
    head = struct.pack("<8s6I", b"ORBFS1\0\0", 1, blocks, inodes, 1, table, first)
    root = struct.pack("<III56sII", 1, 0, 0, b"/", 1, 0)
    with Path(path).open("xb") as f:
        f.truncate(blocks * 512)
        # Sectors before 'first' are metadata, all data blocks are free.
        # Leave the partial byte and tail padding clear outside the volume.
        f.seek(512 + first // 8)
        f.write(bytes([(0xff << (first % 8)) & 0xff]))
        f.write(b"\xff" * (blocks // 8 - first // 8 - 1))
        f.seek(table * 512)
        f.write(root)
        f.flush()
        os.fsync(f.fileno())
        f.seek(0)
        f.write(head + struct.pack("<I", sum(head)))
        f.flush()
        os.fsync(f.fileno())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("mib", type=int)
    args = parser.parse_args()
    create(args.path, args.mib)
