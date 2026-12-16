#!/usr/bin/env python3
"""Build a deterministic GPT/FAT32 Orbita live USB image, never write a device."""

import argparse
import hashlib
import stat
import struct
import uuid
import zlib
from pathlib import Path

S = 512
ESP_START = 2048
ESP_SECTORS = 131072
DISK_SECTORS = ESP_START + ESP_SECTORS + 2048
RESERVED = 32
FAT_SECTORS = (ESP_SECTORS + 127) // 128
DATA = RESERVED + 2 * FAT_SECTORS
CLUSTERS = ESP_SECTORS - DATA
# Four clusters hold the three directories and the README. Keep the
# payload budget below the available ESP capacity for future growth.
MAX_EFI_BYTES = min(32 * 1024 * 1024, (CLUSTERS - 4) * S)
EOC = 0x0FFFFFFF
ESP_GUID = uuid.UUID("c12a7328-f81f-11d2-ba4b-00a0c93ec93b")
LIVE_MARKER = b"Orbita OS: live USB (RAM-only; storage drivers disabled, changes are not saved)"
README = b"Orbita OS Live\r\nx86-64 UEFI only. No installer. This session uses RAM only.\r\n"


def verify_loader(data):
    """Reject ordinary kernels and malformed/non-x64/non-application EFI files."""
    if len(data) > MAX_EFI_BYTES:
        raise ValueError(f"live EFI is {len(data)} bytes, exceeds the {MAX_EFI_BYTES}-byte loader budget")
    if len(data) < 256 or data[:2] != b"MZ" or LIVE_MARKER not in data:
        raise ValueError("expected the disk-isolated live-usb EFI, not the standard kernel")
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if pe + 94 > len(data) or data[pe:pe + 4] != b"PE\0\0":
        raise ValueError("invalid PE header")
    machine = struct.unpack_from("<H", data, pe + 4)[0]
    optional = struct.unpack_from("<H", data, pe + 24)[0]
    subsystem = struct.unpack_from("<H", data, pe + 24 + 68)[0]
    if (machine, optional, subsystem) != (0x8664, 0x020B, 10):
        raise ValueError("only x86-64 PE32+ EFI applications are supported")


def gpt(entries, current, backup, table_lba, disk_guid):
    """Make a CRC-checked 512-byte GPT header for the given table copy."""
    h = bytearray(S)
    struct.pack_into("<8sIIIIQQQQ16sQIII", h, 0, b"EFI PART", 0x10000, 92, 0, 0,
                     current, backup, 34, DISK_SECTORS - 34, disk_guid.bytes_le,
                     table_lba, 128, 128, zlib.crc32(entries))
    struct.pack_into("<I", h, 16, zlib.crc32(h[:92]))
    return h


def protective_mbr():
    """Produce a GPT protective entry and a Legacy BIOS explanatory message."""
    m = bytearray(S)
    # Real-mode fallback starts at 0000:7c00; it only prints and halts.
    code = bytes.fromhex("fa 31c0 8ed8 8ed0 bc007c be407c fb fc bb0700 b40e ac 84c0 7404 cd10 ebf7 fa f4 ebfc")
    m[:len(code)] = code
    banner = b"Orbita Live needs x86-64 UEFI. Select UEFI USB, not Legacy BIOS.\r\n\x00"
    m[64:64 + len(banner)] = banner
    struct.pack_into("<B3sB3sII", m, 446, 0, b"\x00\x02\x00", 0xEE,
                     b"\xFF\xFF\xFF", 1, DISK_SECTORS - 1)
    m[510:] = b"\x55\xaa"
    return m


def fat_entry(name, attributes, cluster, size=0):
    """Encode one FAT short-name record (name already padded to 11 bytes)."""
    assert len(name) == 11
    e = bytearray(32)
    e[:11] = name
    e[11] = attributes
    struct.pack_into("<H", e, 20, cluster >> 16)
    struct.pack_into("<H", e, 26, cluster & 0xffff)
    struct.pack_into("<I", e, 28, size)
    return e


def write_image(stream, loader):
    """Write the fixed 66-MiB image to an already verified, regular file."""
    verify_loader(loader)
    image_hash = hashlib.sha256(loader).hexdigest()
    disk_uuid = uuid.uuid5(uuid.NAMESPACE_URL, f"orbita-live:{image_hash}")
    part_uuid = uuid.uuid5(disk_uuid, "efi")
    table = bytearray(128 * 128)
    label = "Orbita Live EFI".encode("utf-16le")
    struct.pack_into("<16s16sQQQ", table, 0, ESP_GUID.bytes_le, part_uuid.bytes_le,
                     ESP_START, ESP_START + ESP_SECTORS - 1, 0)
    table[56:56+len(label)] = label
    def put(lba, data):
        stream.seek(lba * S)
        stream.write(data)
    stream.truncate(DISK_SECTORS * S)
    put(0, protective_mbr())
    put(1, gpt(table, 1, DISK_SECTORS-1, 2, disk_uuid))
    put(2, table)
    put(DISK_SECTORS-33, table)
    put(DISK_SECTORS-1, gpt(table, DISK_SECTORS-1, 1, DISK_SECTORS-33, disk_uuid))
    boot = bytearray(S)
    boot[:11] = b"\xeb\x58\x90ORBITA  "
    struct.pack_into("<HBHBHHBHHHII", boot, 11, S, 1, RESERVED, 2, 0, 0, 0xF8,
                     0, 63, 255, ESP_START, ESP_SECTORS)
    struct.pack_into("<IHHIHH", boot, 36, FAT_SECTORS, 0, 0, 2, 1, 6)
    boot[64:82] = b"\x80\x00\x29" + bytes.fromhex(image_hash[:8]) + b"ORBITALIVE "
    boot[82:90] = b"FAT32   "
    boot[90:93] = b"\xfa\xeb\xfe"
    boot[510:] = b"\x55\xaa"
    used = 4 + (len(loader) + S - 1) // S
    info = bytearray(S)
    struct.pack_into("<I", info, 0, 0x41615252)
    struct.pack_into("<III", info, 484, 0x61417272, CLUSTERS-used, used+2)
    struct.pack_into("<I", info, 508, 0xAA550000)
    for boot_copy in (0, 6):
        put(ESP_START+boot_copy, boot)
        put(ESP_START+boot_copy+1, info)
    fat = bytearray(FAT_SECTORS * S)
    for c,val in enumerate([0x0FFFFFF8, EOC, EOC, EOC, EOC, EOC]):
        struct.pack_into("<I", fat, c*4, val)
    for c in range(6, used+2):
        struct.pack_into("<I", fat, c*4, EOC if c==used+1 else c+1)
    for i in range(2):
        put(ESP_START+RESERVED+i*FAT_SECTORS, fat)
    def cluster(c, data):
        put(ESP_START+DATA+c-2, data)
    cluster(2, fat_entry(b"ORBITALIVE ",8,0) + fat_entry(b"EFI        ",16,3)
            + fat_entry(b"README  TXT",32,5,len(README)))
    dots3 = fat_entry(b".          ",16,3)+fat_entry(b"..         ",16,0)
    cluster(3, dots3 + fat_entry(b"BOOT       ",16,4))
    dots4 = fat_entry(b".          ",16,4)+fat_entry(b"..         ",16,3)
    cluster(4, dots4 + fat_entry(b"BOOTX64 EFI",32,6,len(loader)))
    cluster(5, README)
    cluster(6, loader)


def main():
    """Parse paths, validate input, and create only a new regular image."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--efi", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True, help="new .img file; never a device")
    args = parser.parse_args()
    if args.output.suffix != ".img":
        parser.error("output must be a new .img file")
    if not args.efi.is_file():
        parser.error(f"EFI is missing or is not a regular file: {args.efi}")
    size = args.efi.stat().st_size
    if size > MAX_EFI_BYTES:
        parser.error(f"live EFI is {size} bytes, exceeds the {MAX_EFI_BYTES}-byte loader budget")
    with args.efi.open("rb") as source:
        loader = source.read(MAX_EFI_BYTES + 1)
    try:
        verify_loader(loader)
    except ValueError as err:
        parser.error(str(err))
    with args.output.open("xb") as stream:
        if not stat.S_ISREG(args.output.stat().st_mode):
            raise ValueError("not a regular file")
        write_image(stream, loader)
    with args.output.open("rb") as stream:
        print(f"{hashlib.file_digest(stream, 'sha256').hexdigest()}  {args.output.name}")


if __name__ == "__main__":
    main()
