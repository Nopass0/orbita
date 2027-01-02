"""Evidence for one full-archive vs indexed comparison on a fresh, protected USB.

Check the common allocation using mtools and both FAT mirrors after the run.
No extra QMP, guest log or application access occurs in the measurement window.
"""
import re
import struct
import subprocess

import desktop_usb as disk


def payloads(client, shared_index):
    files = {"archive": ("LIBRARIES", "SYSTEM"), "program": ("MAIN", "PROGRAM")}
    if shared_index:
        files["index"] = ("DIRECTORY", "INDEX")
    return {name: (client[path], client[pin][0]) for name, (path, pin) in files.items()}


def inputs(client, *, shared_index=False):
    return tuple(path for path, _ in payloads(client, shared_index).values())


def metadata(client, indexed):
    """The archive and program are identical. Only the indexed side has the page table."""
    archive = dict(zip(("bytes", "sha256"), client["SYSTEM"], strict=True))
    table = dict(zip(("bytes", "sha256"), client["INDEX"], strict=True)) if indexed else None
    return dict(archive=archive, index=table)


def check_files(client, files, loader, indexed):
    pins = metadata(client, indexed)
    expected = {client["LIBRARIES"]: pins["archive"],
                client["MAIN"]: dict(zip(("bytes", "sha256"), client["PROGRAM"], strict=True))}
    if indexed:
        expected[client["DIRECTORY"]] = pins["index"]
    if loader not in files or expected != {k: f for k, f in files.items() if k != loader}:
        raise ValueError("different system bytes or unexpected files on the comparison medium")


def chain(volume, key):
    line = subprocess.check_output(["mshowfat", "-i", volume, "::" + key], timeout=20)
    prefix = re.escape(("::" + key).encode("ascii"))
    # mshowfat prints <n> for a one-cluster file, including build_info.json.
    # checked_files still requires the exact cluster count for its pinned size.
    match = re.fullmatch(prefix + rb" <([1-9]\d{0,8})(?:-([1-9]\d{0,8}))?>\r?\n", line)
    if not match:
        raise ValueError("expected exactly one contiguous FAT chain")
    return [int(match[1]), int(match[2] or match[1])]


def checked(value, client, *, shared_index=False):
    """Check the physical addressing as well as the cluster numbers."""
    return checked_files(value, payloads(client, shared_index))


def checked_files(value, files, *, sectors=disk.SECTORS):
    """Check one contiguous ordered set of shared files and its FAT geometry."""
    if type(sectors) is not int or sectors not in (disk.SECTORS, disk.LARGE_SECTORS):
        raise ValueError("unsupported comparison geometry")
    fields = {"sectors_per_cluster", "first_data_lba", *files}
    if (type(value) is not dict or set(value) != fields
            or type(value["sectors_per_cluster"]) is not int
            or value["sectors_per_cluster"] != disk.cluster_sectors(sectors)
            or type(value["first_data_lba"]) is not int):
        raise ValueError("missing USB geometry")
    spc = value["sectors_per_cluster"]
    first_data = value["first_data_lba"]
    fats = first_data - disk.START - 32
    clusters = (disk.START + sectors - first_data) // spc
    if fats <= 0 or fats % 2 or clusters < 65525 or (clusters + 2) * 4 > min(fats * 256, 16 << 20):
        raise ValueError("invalid USB data region")
    prior = None
    for key, (_, length) in files.items():
        run = value[key]
        if (type(run) is not list or len(run) != 2 or any(type(n) is not int for n in run)
                or not 2 <= run[0] <= run[1] < clusters + 2
                or run[1] - run[0] != (length - 1) // (spc * 512)
                or prior is not None and run[0] != prior + 1):
            raise ValueError("wrong, fragmented or non-adjacent comparison payload")
        prior = run[1]
    return value


def allocation(image, client, *, shared_index=False):
    return allocation_for(image, payloads(client, shared_index))


def allocation_for(image, files, *, sectors=disk.SECTORS):
    """Read the locations of every named comparison file, including data and helpers."""
    if image.stat().st_size != (disk.START + sectors + 2048) * 512:
        raise ValueError("different USB capacity")
    with image.open("rb") as stream:
        stream.seek(disk.START * 512)
        boot = stream.read(512)
        physical = disk.verify_fat32(stream, boot, sectors)
        first_data = disk.START + 32 + 2 * struct.unpack_from("<I", boot, 36)[0]
    volume = disk.partition(image)
    runs = {key: chain(volume, path) for key, (path, _) in files.items()}
    return checked_files(dict(sectors_per_cluster=physical["sectors_per_cluster"],
                              first_data_lba=first_data, **runs), files, sectors=sectors)


def read_floor(client, indexed):
    """Lower bound only. Whole-device counters include more than library payloads."""
    # A successful indexed launch must also fetch archive data.
    return client["INDEX"][0] + 512 if indexed else client["SYSTEM"][0]
