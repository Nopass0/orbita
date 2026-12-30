"""One fixed read-only USB device for direct desktop launches.

The FAT view starts at the same LBA recorded in both GPT copies. It holds the
UEFI loader and ordinary files. Never open an existing disk for writing.
"""
from pathlib import Path
import runpy
import struct
import subprocess
import uuid


START = 2048
SECTORS = 448 * 2048
LARGE_SECTORS = 480 * 2048
CAPACITY = START + SECTORS + 2048
# Require ordinary mirrored FAT32 even for the smallest boot medium.
# Each step keeps at least 65,525 *data* clusters after the reserved
# area and both tables. The existing 448 MiB geometry stays the default.
LAYOUTS = {66 * 2048: 2, 132 * 2048: 4, 264 * 2048: 8, SECTORS: 8, LARGE_SECTORS: 8}


def cluster_sectors(sectors):
    if type(sectors) is not int or sectors not in LAYOUTS:
        raise ValueError("unsupported protected partition size")
    return LAYOUTS[sectors]


def program_directories(names):
    """Account for every directory below /programs once, parents before children."""
    directories = {"/programs"}
    for name in names:
        if name.startswith("/programs/"):
            while (name := name.rsplit("/", 1)[0]) != "/programs":
                directories.add(name)
    return sorted(directories)


def compact_sectors(sizes):
    """Pick a device for this set of ordinary files, without reading their contents."""
    def blocks(length, unit):
        return (length + unit - 1) // unit

    # The names accepted by make-desktop-usb are ASCII. Account for a
    # short entry plus the worst-case number of long-name slots, dots
    # and an end marker. Root, EFI, BOOT and system need one cluster each.
    directories = program_directories(sizes)
    slots = dict.fromkeys(directories, 3)
    for name in [*sizes, *directories[1:]]:
        if name.startswith("/programs/"):
            parent, leaf = name.rsplit("/", 1)
            slots[parent] += 1 + blocks(len(leaf), 13)
    for sectors, spc in LAYOUTS.items():
        if sectors > SECTORS:
            continue
        # Upper bound the aligned FAT stride before formatting, then
        # verify the actual BPB, both tables and file bytes after copying.
        stride = blocks((sectors // spc + 2) * 4, spc * 512) * spc
        available = (sectors - 32 - 2 * stride) // spc
        used = 4 + sum(blocks(32 * n, spc * 512) for n in slots.values())
        used += sum(blocks(size, spc * 512) for size in sizes.values())
        if used <= available:
            return sectors
    # Let mkfs and mcopy decide borderline fits on the standard medium.
    return SECTORS


def fat32_layout(boot, sectors):
    """Check the mirrored FAT32 geometry used by FatVolume::map_file."""
    spc = cluster_sectors(sectors)
    if (len(boot) != 512 or boot[510:] != b"\x55\xaa"
            or struct.unpack_from("<HBHB", boot, 11) != (512, spc, 32, 2)
            or boot[17:21] != bytes(4) or boot[22:24] != bytes(2)
            or struct.unpack_from("<II", boot, 28) != (START, sectors)
            or boot[40:44] != bytes(4)):
        raise ValueError("wrong protected FAT32 partition geometry")
    stride, root = struct.unpack_from("<I4xI", boot, 36)
    clusters = (sectors - 32 - 2 * stride) // spc
    required = (clusters + 2) * 4
    if (not 65525 <= clusters <= 0x0fff_fff5 or not 2 <= root < clusters + 2
            or not required <= min(stride * 512, 16 << 20)):
        raise ValueError("invalid FAT32 table or cluster count")
    return dict(sectors=sectors, capacity=START + sectors + 2048, sectors_per_cluster=spc,
                clusters=clusters, mirror_bytes=2 * ((required + 511) // 512) * 512)


def verify_fat32(stream, boot, sectors):
    layout = fat32_layout(boot, sectors)
    reserved = (START + 32) * 512
    stride = struct.unpack_from("<I", boot, 36)[0] * 512
    # Compare the same two ranges as the kernel, including final padding.
    for offset in range(0, layout["mirror_bytes"] // 2, 65536):
        size = min(65536, layout["mirror_bytes"] // 2 - offset)
        stream.seek(reserved + offset)
        table = stream.read(size)
        stream.seek(reserved + stride + offset)
        if len(table) != size or table != stream.read(size):
            raise ValueError("inconsistent FAT32 mirrors")
    return layout


def partition(image):
    return f"{image}@@{START * 512}"


def copy_order(efi, files, first=()):
    """Place common payloads before varying EFI and metadata in paired tests only."""
    entries = [(efi, "/EFI/BOOT/BOOTX64.EFI"), *files]
    if not first:
        return entries
    unique = set(first)
    sources = {target: source for source, target in entries[1:]}
    if len(unique) != len(first) or len(sources) != len(entries) - 1 or not unique <= sources.keys():
        raise ValueError("ambiguous or absent common USB payload")
    return [(sources[name], name) for name in first] + [row for row in entries if row[1] not in unique]


def create(image, efi, files, *, sectors=None, first=()):
    compact = sectors is not None
    if not compact:
        sectors = SECTORS
    spc = cluster_sectors(sectors)
    capacity = START + sectors + 2048
    live = runpy.run_path(str(Path(__file__).with_name("make-live-usb.py")))
    if not efi.is_file() or efi.is_symlink() or efi.stat().st_size > live["MAX_PROTECTED_LOADER"]:
        raise ValueError("expected an ordinary Live EFI file")
    loader = efi.read_bytes()
    live["verify_protected_loader"](loader)
    disk = uuid.uuid4()
    table = bytearray(128 * 128)
    struct.pack_into("<16s16sQQQ", table, 0, live["ESP_GUID"].bytes_le,
                     uuid.uuid5(disk, "efi").bytes_le, START, START + sectors - 1, 0)
    primary = live["gpt"](table, 1, capacity - 1, 2, disk, capacity)
    backup = live["gpt"](table, capacity - 1, 1, capacity - 33, disk, capacity)
    with image.open("xb") as stream:
        stream.write(live["protective_mbr"](capacity))
        stream.write(primary)
        stream.write(table)
        stream.truncate((START + sectors) * 512)
    volume = partition(image)
    # A default 63-sector track rounds down the advertised partition size.
    # Append the secondary table after formatting exactly the FAT extent.
    subprocess.run(["mkfs.fat", "--offset", str(START), "-h", str(START), "-F", "32",
                    "-g", "64/32", "-s", str(spc), "-n", "ORBITA", image],
                   check=True, timeout=30, stdout=subprocess.DEVNULL)
    with image.open("r+b") as stream:
        stream.seek((capacity - 33) * 512)
        stream.write(table)
        stream.write(backup)
    subprocess.run(["mmd", "-i", volume, "::/EFI", "::/EFI/BOOT", "::/programs", "::/system"],
                   check=True, timeout=30)
    files = list(files)
    for directory in program_directories(target for _, target in files)[1:]:
        subprocess.run(["mmd", "-i", volume, "::" + directory], check=True, timeout=30)
    for source, target in copy_order(efi, files, first):
        subprocess.run(["mcopy", "-i", volume, source.resolve(), "::" + target],
                       check=True, timeout=80)
    with image.open("rb") as stream:
        stream.seek(512)
        if stream.read(512) != primary or stream.read(len(table)) != table:
            raise ValueError("damaged primary GPT")
        stream.seek(START * 512)
        boot = stream.read(512)
        if (boot[510:] != b"\x55\xaa" or struct.unpack_from("<II", boot, 28) != (START, sectors)):
            raise ValueError("wrong FAT partition boundary")
        layout = verify_fat32(stream, boot, sectors) if compact else None
        stream.seek((capacity - 33) * 512)
        if stream.read(len(table)) != table or stream.read(513) != backup:
            raise ValueError("damaged backup GPT")
    copy = subprocess.run(["mcopy", "-i", volume, "::/EFI/BOOT/BOOTX64.EFI", "-"],
                          check=True, timeout=80, stdout=subprocess.PIPE)
    if copy.stdout != loader:
        raise ValueError("loader was changed on disk")
    return layout


def require_protected(log, *, sectors=SECTORS, programs=1):
    cluster_sectors(sectors)
    capacity = START + sectors + 2048
    lines = log.splitlines()
    native = (f"usb: protected BOT capacity={capacity} partition={START} sectors={sectors} "
              "lun=0 fixed=true wp=true")
    if (sum(line.startswith("usb: protected BOT ") for line in lines) != 1
            or native not in lines or "desktop-disk: fixture=" in log
            or "usb: protected source unavailable" in log or "desktop-usb: refused" in log
            or type(programs) is not int or programs not in (1, 2)
            or log.count("desktop-volume: programs=") != 1
            or log.count(f"desktop-volume: programs={programs} deferred=true") != 1
            or log.find(native) > log.find("desktop-volume: programs=")):
        raise ValueError("missing or inconsistent protected USB source")
