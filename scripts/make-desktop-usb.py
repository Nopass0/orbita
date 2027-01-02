#!/usr/bin/env python3
"""Assemble one bootable, write-protected desktop medium from ordinary files.

No application is run or translated. Only a new disk image is published, after
re-reading the loader, every program and the selected system files from the FAT volume.
Arrange hardware write protection before booting the resulting medium.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import tempfile

import desktop_tool
import desktop_usb


PROFILE = Path(__file__).resolve().parents[1] / "crates/orbita-linux-abi/profiles"
EXTRA_PROFILE = Path(__file__).resolve().parents[1] / "crates/orbita-compat/profiles"
VOLUME = "/system/desktop.tar"
DIRECTORY = "/system/desktop.idx"
LOADER = "/EFI/BOOT/BOOTX64.EFI"
MIB = 1024 * 1024
MIN_PROGRAM = 4096


def pinned(name):
    size, checksum = (PROFILE / name).read_text("ascii").split()
    return int(size), checksum


def file_size(path):
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode):
        raise ValueError(f"expected a regular input file for {path.name}")
    return info.st_size


def fingerprint(stream):
    digest = hashlib.sha256()
    size = 0
    while part := stream.read(MIB):
        size += len(part)
        digest.update(part)
    return size, digest.hexdigest()


def identify(path, size):
    with path.open("rb") as stream:
        result = fingerprint(stream)
    if result[0] != size:
        raise ValueError(f"size changed for {path.name}")
    return result


def program_path(source):
    """Match the kernel's mounted_program and delivery_name checks."""
    name = source.name
    if (not re.fullmatch(r"[A-Za-z0-9_+][A-Za-z0-9_.+-]{0,247}", name)
            or name.endswith(".") or name.lower().endswith(".orbimg")
            or name.lower() in ("elf", "v8-engine")):
        raise ValueError(f"invalid program name {name!r}")
    return "/programs/" + name


DATA_TYPES = {"conf", "ini", "json", "txt", "pak", "dat", "bin", "png", "jpg", "jpeg", "webp", "ico", "ttf", "otf"}


def resource_files(programs, resources, *, origin=False):
    """Exact spelling, no links. The private archive must match the full pinned medium."""
    if origin:
        import discord_client_release as bundle
    targets = {source.name for source in programs}
    files = {name.lower() for name in targets}
    directories = {}
    limits = {}
    result = []
    for owner, relative, source in resources:
        if owner not in targets or len(result) >= 128:
            raise ValueError("unknown program or too many resource files")
        parts = relative.split("/")
        archive = origin and owner == bundle.NAME and relative == bundle.ARCHIVE
        if (len(parts) > 2 or any(not re.fullmatch(r"[A-Za-z0-9_+][A-Za-z0-9_.+-]{0,95}", part)
                                  or part.endswith(".") for part in parts)
                or parts[0].lower() == owner.lower() or "." not in parts[-1]
                or not archive and parts[-1].rsplit(".", 1)[1].lower() not in DATA_TYPES):
            raise ValueError(f"invalid resource name {relative!r}")
        path = owner + ".files"
        for part in parts:
            key = path.lower()
            if key in files or directories.setdefault(key, path) != path:
                raise ValueError("ambiguous resource directory")
            path += "/" + part
        key = path.lower()
        if key in files or key in directories:
            raise ValueError("case-insensitive duplicate resource")
        files.add(key)
        source = Path(source)
        if ".." in source.parts or any(p.is_symlink() for p in source.parents):
            raise ValueError("resource input must have literal parents")
        size = file_size(source)
        count, total = limits.get(owner, (0, 0))
        if not 1 <= size <= 32 * MIB or count >= 32 or total + size > 96 * MIB:
            raise ValueError("resource size or count exceeds the per-program limit")
        limits[owner] = count + 1, total + size
        with source.open("rb") as stream:
            if stream.read(8).startswith((b"\x7fELF", b"MZ", b"#!", b"ORBIMG")):
                raise ValueError("executable resource input")
        result.append((source, "/programs/" + path))
    return result


def plan(loader, system, index, programs, *, extra=None, resources=(), tools=(), widget=None, origin=None, addon=None, reporter=None):
    if not programs:
        raise ValueError("at least one executable is required")
    locks = {}
    entries = [(loader, LOADER)]
    if system is not None:
        locks[VOLUME] = pinned("source-desktop.lock")
        entries.append((system, VOLUME))
    elif index is not None:
        raise ValueError("a system index requires its archive")
    if index is not None:
        locks[DIRECTORY] = pinned("source-desktop-index.lock")
        entries.append((index, DIRECTORY))
    if extra is not None:
        if index is None or system is None:
            raise ValueError("--extra requires both --system and --index")
        if extra.is_symlink() or not extra.is_dir():
            raise ValueError("--extra requires a directory with the pinned pair")
        for name, lock in (("extra.tar", "source-desktop-extra.lock"),
                           ("extra.idx", "source-desktop-extra-index.lock")):
            target = "/system/" + name
            size, checksum = (EXTRA_PROFILE / lock).read_text("ascii").split()
            locks[target] = int(size), checksum
            entries.append((extra / name, target))
    first_program = len(entries)
    seen = set()
    for source in programs:
        target = program_path(source)
        if target.lower() in seen:
            raise ValueError(f"case-insensitive duplicate {target}")
        seen.add(target.lower())
        entries.append((source, target))
    executables = entries[first_program:]
    if resources:
        entries.extend(resource_files([file for file, _ in executables], resources, origin=origin is not None))
    if tools:
        item, pins = desktop_tool.binding([source for source, _ in executables], tools)
        entries.append(item)
        locks.update(pins)
    if widget is not None:
        if not resources:
            raise ValueError("private module requires browser data")
        item = desktop_tool.widget_binding([source for source, _ in executables], tools, widget)
        entries.append(item)
        locks[item[1]] = desktop_tool.WIDGET_PIN
    if reporter is not None and addon is None:
        raise ValueError("the reporting child requires the exact private addon")
    if addon is not None and origin is None:
        raise ValueError("addon requires the exact private origin")
    if origin is not None:
        import discord_client_release as bundle
        if not resources or tools or widget is not None or extra is None:
            raise ValueError("the standalone client requires both indexes, all data and no helper")
        entries.append(bundle.binding([source for source, _ in executables], origin))
        locks[bundle.LIBRARY_PATH] = bundle.LIBRARY_PIN
        if addon is not None:
            entries.append(bundle.binding([source for source, _ in executables], addon, addon=True))
            locks[bundle.ADDON_PATH] = bundle.ADDON_PIN
        if reporter is not None:
            entries.append(bundle.binding([source for source, _ in executables], reporter, reporter=True))
            locks[bundle.REPORTER_PATH] = bundle.REPORTER_PIN
    sizes = {target: file_size(source) for source, target in entries}
    if any(sizes[name] != pin[0] for name, pin in locks.items()):
        raise ValueError("system file size does not match this Orbita build")
    if any(not MIN_PROGRAM <= sizes[target] <= 320 * MIB for _, target in executables):
        raise ValueError("desktop executables must each be 4096 bytes to 320 MiB")
    if system is None and any(sizes[target] >= MIB for _, target in executables):
        raise ValueError("programs of 1 MiB or more require a system archive")
    # Reject impossible sets before formatting anything. mkfs/mcopy still
    # enforce the true allocation limits including both FATs and directories.
    sectors = desktop_usb.LARGE_SECTORS if widget is not None else desktop_usb.SECTORS
    if sum(sizes.values()) > sectors * 512:
        raise ValueError("inputs exceed the desktop partition")
    expected = {}
    for source, target in entries:
        value = identify(source, sizes[target])
        if target in locks and value != locks[target]:
            raise ValueError(f"wrong pinned content for {target}")
        expected[target] = value
    if origin is not None:
        bundle.check_medium({k: v for k, v in expected.items() if k.startswith("/programs/")},
                            resources, origin=True, addon=addon is not None, reporter=reporter is not None)
    return entries[1:], expected


def readback(image, name):
    command = ["mcopy", "-i", desktop_usb.partition(image), "::" + name, "-"]
    with subprocess.Popen(command, stdout=subprocess.PIPE, stdin=subprocess.DEVNULL) as copy:
        result = fingerprint(copy.stdout)
        if copy.wait(timeout=60):
            raise ValueError(f"could not read {name} from image")
    return result


def require_archive_only(volume, *, embedded=False):
    # mdir -a also lists hidden entries. A command error cannot prove absence.
    listing = subprocess.check_output(["mdir", "-a", "-b", "-i", volume, "::/system/"], timeout=20)
    expected = [] if embedded else [("::" + VOLUME).encode("ascii")]
    if listing.lower().splitlines() != expected:
        raise ValueError("unexpected system directory contents")


def build(output, loader, system, index, programs, *, compact_fat=False, extra=None, resources=(), tools=(), first=(), widget=None, origin=None, addon=None, reporter=None):
    # Resolve only the parent. Never follow a link or open a device at output.
    parent = output.parent.resolve(strict=True)
    if not output.name or output.name in (".", "..") or "@@" in str(parent):
        raise ValueError("invalid image path")
    output = parent / output.name
    if output.is_symlink() or output.exists():
        raise FileExistsError(f"destination already exists: {output}")
    files, expected = plan(loader, system, index, programs, extra=extra,
                           resources=resources, tools=tools, widget=widget, origin=origin, addon=addon, reporter=reporter)
    with tempfile.TemporaryDirectory(dir=parent, prefix=".orbita-") as temp:
        image = Path(temp) / "desktop.img"
        report = {}
        capacity = desktop_usb.CAPACITY
        # A full widget volume can compare the entire common payload before
        # the varying loader. No partial reorder or smaller partition.
        if widget is not None and (compact_fat or first and tuple(first) != tuple(name for _, name in files)):
            raise ValueError("private browser module requires its full-size layout")
        if first and compact_fat:
            raise ValueError("fixed payload order requires the full-size comparison medium")
        if compact_fat or widget is not None:
            sectors = (desktop_usb.LARGE_SECTORS if widget is not None else
                       desktop_usb.compact_sectors({name: size for name, (size, _) in expected.items()}))
            report["fat32"] = desktop_usb.create(image, loader, files, sectors=sectors, first=first)
            capacity = report["fat32"]["capacity"]
        elif first:
            desktop_usb.create(image, loader, files, first=first)
        else:
            desktop_usb.create(image, loader, files)
        for name, pin in expected.items():
            if readback(image, name) != pin:
                raise ValueError(f"FAT readback mismatch for {name}")
        if index is None:
            require_archive_only(desktop_usb.partition(image), embedded=system is None)
        with image.open("rb") as stream:
            length, digest = fingerprint(stream)
        if length != capacity * 512:
            raise ValueError("unexpected image size")
        # A concurrent creator wins. No existing output, including a symlink,
        # can be overwritten between our initial check and final publication.
        os.link(image, output)
    return dict(image=str(output), bytes=length, sha256=digest, write_protection_required=True, **report,
                files={name: dict(bytes=size, sha256=sha) for name, (size, sha) in expected.items()})


def system_mode(parser, *, embedded=False):
    mode = parser.add_mutually_exclusive_group(required=True)
    if embedded:
        mode.add_argument("--embedded-system", action="store_true",
                          help="only programs under 1 MiB using the libraries in the EFI loader")
    mode.add_argument("--full-system", action="store_true",
                      help="use only the archive with desktop-usb-release, desktop-usb-fast or desktop-usb-files (without desktop-usb-index)")
    mode.add_argument("--index", type=Path, help="include the pinned system page index")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--efi", required=True, type=Path, help="desktop-usb-release, desktop-usb-fast or desktop-usb-files UEFI loader")
    parser.add_argument("--system", type=Path, help="pinned system tar for --full-system or --index")
    system_mode(parser, embedded=True)
    parser.add_argument("--extra", type=Path,
                        help="directory with extra.tar and extra.idx for desktop-usb-extra, requires --index")
    parser.add_argument("--program", required=True, action="append", type=Path,
                        help="original Linux executable (4096 bytes to 320 MiB), repeat to add another")
    parser.add_argument("--resource", nargs=3, action="append", default=[],
                        metavar=("PROGRAM", "RELATIVE_NAME", "FILE"),
                        help="attach one private data file for desktop-usb-resources, repeat as needed")
    parser.add_argument("--compact-fat", action="store_true",
                        help="select a smaller mirrored FAT32 partition if the ordinary files fit")
    parser.add_argument("--out", required=True, type=Path, help="path to a new image file")
    args = parser.parse_args()
    if args.embedded_system and args.system is not None:
        parser.error("--embedded-system excludes --system")
    if not args.embedded_system and args.system is None:
        parser.error("--full-system and --index require --system")
    try:
        result = build(args.out, args.efi, args.system, args.index, args.program,
                       compact_fat=args.compact_fat, extra=args.extra, resources=args.resource)
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        parser.error(str(error))
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
