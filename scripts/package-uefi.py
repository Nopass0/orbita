#!/usr/bin/env python3
"""Create and verify a portable Orbita UEFI ZIP from prebuilt guest files."""

import argparse
from hashlib import sha256
from io import BytesIO
import mmap
import os
from pathlib import Path
import shutil
import struct
from zipfile import BadZipFile, ZIP_DEFLATED, ZipFile, ZipInfo

try:
    import check_firmware_sources as firmware
    from orbita_camera import load as camera_frames
except ModuleNotFoundError:
    from scripts import check_firmware_sources as firmware
    from scripts.orbita_camera import load as camera_frames


HERE = Path(__file__).resolve().parent
VALIDATED = HERE.parent / "target" / "validated"
PROFILES = ("desktop", "phone", "server")
EFI = "EFI/BOOT/BOOTX64.EFI"
PACKAGES = "orbita-pkg.img"
CHUNK = 1024 * 1024
DEMO = HERE.parent / 'crates/orbita-ui/src/apps/video/spiral.avi'


def digest(stream):
    result = sha256()
    for chunk in iter(lambda: stream.read(CHUNK), b""):
        result.update(chunk)
    return result.digest()


def check_source(path, name):
    """Reject obvious wrong formats or truncated images before creating output."""
    if not path.is_file() or path.stat().st_size == 0:
        raise ValueError(f"Missing or empty input: {path}")
    with path.open("rb") as src:
        head = src.read(512)
        if name.endswith(".EFI"):
            if len(head) < 64 or head[:2] != b"MZ":
                raise ValueError(f"Missing PE header: {path}")
            src.seek(struct.unpack_from("<I", head, 60)[0])
            pe = src.read(94)
            # PE signature, AMD64 machine, PE32+ optional header, EFI application.
            if (pe[:6] != b"PE\0\0\x64\x86" or pe[24:26] != b"\x0b\x02"
                    or pe[92:94] != b"\x0a\0"):
                raise ValueError(f"Expected an x86-64 UEFI application: {path}")
            with mmap.mmap(src.fileno(), 0, access=mmap.ACCESS_READ) as data:
                firmware.inspect(data)
        elif name == PACKAGES:
            if head[510:] != b"\x55\xaa" or head[11:13] != b"\0\x02":
                raise ValueError(f"Invalid package volume boot sector: {path}")
            sectors = struct.unpack_from("<H", head, 19)[0] or struct.unpack_from("<I", head, 32)[0]
            if sectors * 512 != os.fstat(src.fileno()).st_size:
                raise ValueError(f"Package image length disagrees with its FAT header: {path}")


def open_source(source):
    return BytesIO(source) if isinstance(source, bytes) else source.open("rb")


def assemble(output, profiles, packages):
    """Write only a new archive. Never include saved disks or firmware."""
    files = {f"{p}/{EFI}": profiles[p] for p in PROFILES}
    files[PACKAGES] = packages
    files["run.py"] = HERE / "qemu-bundle.py"
    files["orbita_disk.py"] = HERE / "orbita_disk.py"
    files["orbita_devices.py"] = HERE / "orbita_devices.py"
    files["orbita_port.py"] = HERE / "orbita_port.py"
    files["orbita_sensors.py"] = HERE / "orbita_sensors.py"
    files["orbita_camera.py"] = HERE / "orbita_camera.py"
    files["README.txt"] = HERE / "bundle-readme.txt"
    for name, path in files.items():
        check_source(path, name)
    # JPEG chunks only. Do not copy audio, host files or a saved session.
    files["camera.mjpg"] = b"".join(camera_frames(DEMO))

    return write_archive(output, files)


def write_archive(output, files):
    """Stream a deterministic ZIP and compare each member to the source."""
    output.parent.mkdir(parents=True, exist_ok=True)
    dest = output.open("x+b")
    try:
        with dest:
            with ZipFile(dest, "w") as archive:
                for name, source in files.items():
                    # No local timestamps, permissions or host path in the ZIP.
                    info = ZipInfo(name)
                    info.compress_type = ZIP_DEFLATED
                    info.create_system = 3
                    info.external_attr = 0o100644 << 16
                    with open_source(source) as src, archive.open(info, "w") as member:
                        shutil.copyfileobj(src, member, CHUNK)
            with ZipFile(dest, "r") as archive:
                if archive.namelist() != list(files):
                    raise BadZipFile("Unexpected bundle contents")
                for name, source in files.items():
                    # A complete read checks ZIP CRCs as well as source equality.
                    with archive.open(name) as member, open_source(source) as src:
                        if digest(member) != digest(src):
                            raise BadZipFile(f"Bundle differs from input: {source}")
            dest.seek(0)
            return digest(dest).hex()
    except BaseException:
        output.unlink(missing_ok=True)
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for profile in PROFILES:
        parser.add_argument(f"--{profile}", type=Path, default=VALIDATED / profile / EFI,
                            metavar="EFI", help=f"{profile} loader (default: %(default)s)")
    parser.add_argument("--packages", type=Path, default=VALIDATED / PACKAGES,
                        help="FAT package image (default: %(default)s)")
    parser.add_argument("--out", required=True, type=Path, help="new output ZIP path")
    args = parser.parse_args()
    try:
        checksum = assemble(args.out, {p: getattr(args, p) for p in PROFILES}, args.packages)
    except (OSError, ValueError, BadZipFile) as error:
        parser.error(str(error))
    print(f"{checksum}  {args.out.name}")


if __name__ == "__main__":
    main()
