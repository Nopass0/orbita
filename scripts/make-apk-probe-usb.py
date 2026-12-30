#!/usr/bin/env python3
"""Create a separate protected x86-64 test image for the original Telegram FOSS APK.

Never boots or translates any program, reuses an existing image or opens a
device for writing. Arrange hardware write protection before booting the image.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile

import desktop_usb

DESKTOP = runpy.run_path(str(Path(__file__).with_name("make-desktop-usb.py")))
LIVE = runpy.run_path(str(Path(__file__).with_name("make-live-usb.py")))
MARKER = b"apk-usb: Telegram FOSS deferred"
ENTRY = "/TGFOSS.APK"
PIN = (125_978_938, "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd")


def plan(efi, apk, program, system=None):
    """Validate the protected loader, existing desktop contract and pinned APK."""
    limit = LIVE["MAX_PROTECTED_LOADER"]
    if DESKTOP["file_size"](efi) > limit:
        raise ValueError("EFI exceeds the protected loader size")
    with efi.open("rb") as src:
        loader = src.read(limit + 1)
    LIVE["verify_protected_loader"](loader)
    if MARKER not in loader:
        raise ValueError("expected a test-android-source-usb EFI loader")
    if DESKTOP["file_size"](apk) != PIN[0] or DESKTOP["identify"](apk, PIN[0]) != PIN:
        raise ValueError("expected the original Telegram FOSS 10.14.3 APK")
    files, expected = DESKTOP["plan"](efi, system, None, [program])
    if expected[DESKTOP["LOADER"]] != (len(loader), hashlib.sha256(loader).hexdigest()):
        raise ValueError("loader changed during verification")
    files.append((apk, ENTRY))
    expected[ENTRY] = PIN
    if sum(size for size, _ in expected.values()) > desktop_usb.SECTORS * 512:
        raise ValueError("inputs exceed the desktop partition")
    return files, expected


def build(output, efi, apk, program, system=None):
    parent = output.parent.resolve(strict=True)
    if not output.name or output.name in (".", "..") or "@@" in str(parent):
        raise ValueError("invalid image path")
    output = parent / output.name
    if output.is_symlink() or output.exists():
        raise FileExistsError(f"destination already exists: {output}")
    files, expected = plan(efi, apk, program, system)
    with tempfile.TemporaryDirectory(dir=parent, prefix=".orbita-apk-") as temp:
        image = Path(temp) / "probe.img"
        # An explicit geometry also enables the full mirrored FAT32 readback.
        layout = desktop_usb.create(image, efi, files, sectors=desktop_usb.SECTORS)
        for name, pin in expected.items():
            if DESKTOP["readback"](image, name) != pin:
                raise ValueError(f"FAT readback mismatch for {name}")
        DESKTOP["require_archive_only"](desktop_usb.partition(image), embedded=system is None)
        with image.open("rb") as src:
            length, digest = DESKTOP["fingerprint"](src)
        if length != desktop_usb.CAPACITY * 512:
            raise ValueError("unexpected image size")
        # Never replace an existing path, including a concurrent creator.
        os.link(image, output)
    return dict(image=str(output), bytes=length, sha256=digest, fat32=layout,
                write_protection_required=True,
                files={k: dict(bytes=n, sha256=h) for k, (n, h) in expected.items()})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--efi", type=Path, required=True)
    parser.add_argument("--apk", type=Path, required=True)
    parser.add_argument("--program", type=Path, required=True,
                        help="one original desktop client for the protected program catalog")
    parser.add_argument("--system", type=Path, help="pinned desktop archive for clients >= 1 MiB")
    parser.add_argument("--out", type=Path, required=True, help="new image path")
    args = parser.parse_args()
    try:
        report = build(args.out, args.efi, args.apk, args.program, args.system)
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        parser.error(str(error))
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
