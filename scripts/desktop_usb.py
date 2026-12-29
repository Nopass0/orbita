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
CAPACITY = START + SECTORS + 2048


def partition(image):
    return f"{image}@@{START * 512}"


def create(image, efi, files):
    live = runpy.run_path(str(Path(__file__).with_name("make-live-usb.py")))
    if not efi.is_file() or efi.is_symlink() or efi.stat().st_size > live["MAX_LOADER"]:
        raise ValueError("expected an ordinary Live EFI file")
    loader = efi.read_bytes()
    live["verify_loader"](loader)
    if b"usb: protected BOT capacity=" not in loader:
        raise ValueError("expected the protected USB source profile")
    disk = uuid.uuid4()
    table = bytearray(128 * 128)
    struct.pack_into("<16s16sQQQ", table, 0, live["ESP_GUID"].bytes_le,
                     uuid.uuid5(disk, "efi").bytes_le, START, START + SECTORS - 1, 0)
    primary = live["gpt"](table, 1, CAPACITY - 1, 2, disk, CAPACITY)
    backup = live["gpt"](table, CAPACITY - 1, 1, CAPACITY - 33, disk, CAPACITY)
    with image.open("xb") as stream:
        stream.write(live["protective_mbr"](CAPACITY))
        stream.write(primary)
        stream.write(table)
        stream.truncate((START + SECTORS) * 512)
    volume = partition(image)
    # A default 63-sector track rounds down the advertised partition size.
    # Append the secondary table after formatting exactly the FAT extent.
    subprocess.run(["mkfs.fat", "--offset", str(START), "-h", str(START), "-F", "32",
                    "-g", "64/32", "-s", "8", "-n", "ORBITA", image],
                   check=True, timeout=30, stdout=subprocess.DEVNULL)
    with image.open("r+b") as stream:
        stream.seek((CAPACITY - 33) * 512)
        stream.write(table)
        stream.write(backup)
    subprocess.run(["mmd", "-i", volume, "::/EFI", "::/EFI/BOOT", "::/programs", "::/system"],
                   check=True, timeout=30)
    for source, target in [(efi, "/EFI/BOOT/BOOTX64.EFI"), *files]:
        subprocess.run(["mcopy", "-i", volume, source.resolve(), "::" + target],
                       check=True, timeout=80)
    with image.open("rb") as stream:
        stream.seek(512)
        if stream.read(512) != primary or stream.read(len(table)) != table:
            raise ValueError("damaged primary GPT")
        stream.seek(START * 512)
        boot = stream.read(512)
        if (boot[510:] != b"\x55\xaa" or struct.unpack_from("<II", boot, 28) != (START, SECTORS)):
            raise ValueError("wrong FAT partition boundary")
        stream.seek((CAPACITY - 33) * 512)
        if stream.read(len(table)) != table or stream.read(513) != backup:
            raise ValueError("damaged backup GPT")
    copy = subprocess.run(["mcopy", "-i", volume, "::/EFI/BOOT/BOOTX64.EFI", "-"],
                          check=True, timeout=80, stdout=subprocess.PIPE)
    if copy.stdout != loader:
        raise ValueError("loader was changed on disk")


def require_protected(log):
    lines = log.splitlines()
    native = (f"usb: protected BOT capacity={CAPACITY} partition={START} sectors={SECTORS} "
              "lun=0 fixed=true wp=true")
    if (sum(line.startswith("usb: protected BOT ") for line in lines) != 1
            or native not in lines or "desktop-disk: fixture=" in log
            or "usb: protected source unavailable" in log or "desktop-usb: refused" in log
            or log.count("desktop-volume: programs=1 deferred=true") != 1
            or log.find(native) > log.find("desktop-volume: programs=")):
        raise ValueError("missing or inconsistent protected USB source")
