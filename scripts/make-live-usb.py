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
DEFAULT_PROFILE_MIB = 256
RESERVED = 32


class Layout:
    """Prepared FAT32 volume. Larger profiles use larger clusters to keep boot reads bounded."""

    def __init__(self, profile_mib, *, ram_only=False):
        if type(profile_mib) is not int or (profile_mib != 0 if ram_only else not 4 <= profile_mib <= 1024):
            raise ValueError("RAM-only requires zero profile MiB" if ram_only else
                             "profile size must be an integer from 4 to 1024 MiB for both banks")
        self.profile_bytes = profile_mib * 1024 * 1024
        self.spc = 1 << max(0, (profile_mib - 1).bit_length() - 7)
        self.cluster_bytes = self.spc * S
        self.esp_sectors = 131072 + self.profile_bytes // S
        self.disk_sectors = ESP_START + self.esp_sectors + 2048
        self.fat_sectors = (self.esp_sectors // self.spc + 127) // 128
        self.data = RESERVED + 2 * self.fat_sectors
        self.clusters = (self.esp_sectors - self.data) // self.spc


DEFAULT = Layout(DEFAULT_PROFILE_MIB)
PROFILE_BYTES = DEFAULT.profile_bytes
ESP_SECTORS = DEFAULT.esp_sectors
DISK_SECTORS = DEFAULT.disk_sectors
FAT_SECTORS = DEFAULT.fat_sectors
DATA = DEFAULT.data
CLUSTERS = DEFAULT.clusters
EOC = 0x0FFFFFFF
ESP_GUID = uuid.UUID("c12a7328-f81f-11d2-ba4b-00a0c93ec93b")
LIVE_MARKER = b"Orbita OS: live USB (internal storage disabled; verified USB profile only)"
RAM_ONLY_MARKER = b"Orbita OS: live USB (internal storage disabled; USB profile disabled; RAM-only session)"
MAX_LOADER = 56 * 1024 * 1024
README = b"Orbita OS Live\r\nx86-64 UEFI only. Keep ORBITA.DAT in place for persistent sessions.\r\n"
RAM_ONLY_README = b"Orbita OS Live RAM-only\r\nx86-64 UEFI only. Files and settings are lost on reboot.\r\n"


def verify_loader(data, *, ram_only=False):
    """Reject ordinary kernels, the wrong Live profile and malformed EFI files."""
    required = RAM_ONLY_MARKER if ram_only else LIVE_MARKER
    forbidden = LIVE_MARKER if ram_only else RAM_ONLY_MARKER
    if (not 256 <= len(data) <= MAX_LOADER or data[:2] != b"MZ"
            or required not in data or forbidden in data):
        raise ValueError("expected the selected disk-isolated live-usb EFI, not another profile")
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if pe + 94 > len(data) or data[pe:pe + 4] != b"PE\0\0":
        raise ValueError("invalid PE header")
    machine = struct.unpack_from("<H", data, pe + 4)[0]
    optional = struct.unpack_from("<H", data, pe + 24)[0]
    subsystem = struct.unpack_from("<H", data, pe + 24 + 68)[0]
    if (machine, optional, subsystem) != (0x8664, 0x020B, 10):
        raise ValueError("only x86-64 PE32+ EFI applications are supported")


def gpt(entries, current, backup, table_lba, disk_guid, disk_sectors=DISK_SECTORS):
    """Make a CRC-checked 512-byte GPT header for the given table copy."""
    h = bytearray(S)
    struct.pack_into("<8sIIIIQQQQ16sQIII", h, 0, b"EFI PART", 0x10000, 92, 0, 0,
                     current, backup, 34, disk_sectors - 34, disk_guid.bytes_le,
                     table_lba, 128, 128, zlib.crc32(entries))
    struct.pack_into("<I", h, 16, zlib.crc32(h[:92]))
    return h


def protective_mbr(disk_sectors=DISK_SECTORS):
    """Produce a GPT protective entry and a Legacy BIOS explanatory message."""
    m = bytearray(S)
    # Real-mode fallback starts at 0000:7c00; it only prints and halts.
    code = bytes.fromhex("fa 31c0 8ed8 8ed0 bc007c be407c fb fc bb0700 b40e ac 84c0 7404 cd10 ebf7 fa f4 ebfc")
    m[:len(code)] = code
    banner = b"Orbita Live needs x86-64 UEFI. Select UEFI USB, not Legacy BIOS.\r\n\x00"
    m[64:64 + len(banner)] = banner
    struct.pack_into("<B3sB3sII", m, 446, 0, b"\x00\x02\x00", 0xEE,
                     b"\xFF\xFF\xFF", 1, disk_sectors - 1)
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


def write_image(stream, loader, profile_mib=DEFAULT_PROFILE_MIB, *, ram_only=False):
    """Write GPT/ESP; strict RAM-only mode has no portable profile."""
    verify_loader(loader, ram_only=ram_only)
    volume = Layout(profile_mib, ram_only=ram_only)
    readme = RAM_ONLY_README if ram_only else README
    image_hash = hashlib.sha256(loader).hexdigest()
    identity = (f"{image_hash}:ram-only" if ram_only else
                image_hash if profile_mib == 128 else f"{image_hash}:{profile_mib}")
    disk_uuid = uuid.uuid5(uuid.NAMESPACE_URL, f"orbita-live:{identity}")
    part_uuid = uuid.uuid5(disk_uuid, "efi")
    table = bytearray(128 * 128)
    label = "Orbita Live EFI".encode("utf-16le")
    struct.pack_into("<16s16sQQQ", table, 0, ESP_GUID.bytes_le, part_uuid.bytes_le,
                     ESP_START, ESP_START + volume.esp_sectors - 1, 0)
    table[56:56+len(label)] = label
    def put(lba, data):
        stream.seek(lba * S)
        stream.write(data)
    disk = volume.disk_sectors
    stream.truncate(disk * S)
    put(0, protective_mbr(disk))
    put(1, gpt(table, 1, disk-1, 2, disk_uuid, disk))
    put(2, table)
    put(disk-33, table)
    put(disk-1, gpt(table, disk-1, 1, disk-33, disk_uuid, disk))
    boot = bytearray(S)
    boot[:11] = b"\xeb\x58\x90ORBITA  "
    struct.pack_into("<HBHBHHBHHHII", boot, 11, S, volume.spc, RESERVED, 2, 0, 0, 0xF8,
                     0, 63, 255, ESP_START, volume.esp_sectors)
    struct.pack_into("<IHHIHH", boot, 36, volume.fat_sectors, 0, 0, 2, 1, 6)
    boot[64:82] = b"\x80\x00\x29" + bytes.fromhex(image_hash[:8]) + b"ORBITALIVE "
    boot[82:90] = b"FAT32   "
    boot[90:93] = b"\xfa\xeb\xfe"
    boot[510:] = b"\x55\xaa"
    app_clusters = 4 + (len(loader) + volume.cluster_bytes - 1) // volume.cluster_bytes
    profile = app_clusters + 2
    used = app_clusters + volume.profile_bytes // volume.cluster_bytes
    if used > volume.clusters:
        raise ValueError("profile and EFI exceed the ESP")
    info = bytearray(S)
    struct.pack_into("<I", info, 0, 0x41615252)
    struct.pack_into("<III", info, 484, 0x61417272, volume.clusters-used, used+2)
    struct.pack_into("<I", info, 508, 0xAA550000)
    for boot_copy in (0, 6):
        put(ESP_START+boot_copy, boot)
        put(ESP_START+boot_copy+1, info)
    fat = bytearray(volume.fat_sectors * S)
    for c,val in enumerate([0x0FFFFFF8, EOC, EOC, EOC, EOC, EOC]):
        struct.pack_into("<I", fat, c*4, val)
    for c in range(6, used+2):
        struct.pack_into("<I", fat, c*4, EOC if c in (profile-1, used+1) else c+1)
    for i in range(2):
        put(ESP_START + RESERVED + i * volume.fat_sectors, fat)
    def cluster(c, data):
        put(ESP_START + volume.data + (c - 2) * volume.spc, data)
    root = (fat_entry(b"ORBITALIVE ",8,0) + fat_entry(b"EFI        ",16,3)
            + fat_entry(b"README  TXT",32,5,len(readme)))
    if not ram_only:
        root += fat_entry(b"ORBITA  DAT",32,profile,volume.profile_bytes)
    cluster(2, root)
    dots3 = fat_entry(b".          ",16,3)+fat_entry(b"..         ",16,0)
    cluster(3, dots3 + fat_entry(b"BOOT       ",16,4))
    dots4 = fat_entry(b".          ",16,4)+fat_entry(b"..         ",16,3)
    cluster(4, dots4 + fat_entry(b"BOOTX64 EFI",32,6,len(loader)))
    cluster(5, readme)
    cluster(6, loader)
    if not ram_only:
        cluster(profile, struct.pack("<16s16sII", b"ORBITA-PERSIST-1", disk_uuid.bytes_le,
                                     volume.profile_bytes, volume.profile_bytes ^ 0xffffffff))


def main():
    """Parse paths, validate input, and create only a new regular image."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--efi", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True, help="new .img file; never a device")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--profile-mib", type=int,
                      help="total ORBITA.DAT size, 4–1024 MiB across two banks (default 256)")
    mode.add_argument("--ram-only", action="store_true",
                      help="strict RAM-only EFI, no portable profile file")
    args = parser.parse_args()
    profile_mib = 0 if args.ram_only else (
        DEFAULT_PROFILE_MIB if args.profile_mib is None else args.profile_mib)
    if not args.ram_only and not 4 <= profile_mib <= 1024:
        parser.error("--profile-mib must be from 4 to 1024")
    if args.output.suffix != ".img":
        parser.error("output must be a new .img file")
    if not args.efi.is_file() or args.efi.stat().st_size > MAX_LOADER:
        parser.error("EFI must be a regular file no larger than 56 MiB")
    loader = args.efi.read_bytes()
    verify_loader(loader, ram_only=args.ram_only)
    with args.output.open("xb") as stream:
        if not stat.S_ISREG(args.output.stat().st_mode):
            raise ValueError("not a regular file")
        write_image(stream, loader, profile_mib, ram_only=args.ram_only)
    with args.output.open("rb") as stream:
        print(f"{hashlib.file_digest(stream, 'sha256').hexdigest()}  {args.output.name}")


if __name__ == "__main__":
    main()
