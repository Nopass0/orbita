#!/usr/bin/env python3
"""Boot with disposable writable AHCI images and verify the entire disk.

No host device, existing image, or package disk is passed through. The test
also exercises two cold boots of a newly provisioned persistent filesystem.
"""
import argparse
import hashlib
import os
from pathlib import Path
import runpy
import shutil
import subprocess

from orbita_disk import create

GUI = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").digest()


def boot(args, name, disk, expected):
    out = args.out / name
    firmware = out / "esp/EFI/BOOT"
    firmware.mkdir(parents=True)
    shutil.copyfile(args.efi, firmware / "BOOTX64.EFI")
    shutil.copyfile(args.vars, out / "vars.fd")
    shutil.copyfile(args.code, out / "code.fd")
    command = [
        args.qemu, "-machine", "q35", "-cpu", "qemu64", "-accel", "tcg", "-m", "512M", "-smp", "2",
        "-nodefaults", "-device", "VGA", "-display", "none", "-no-reboot",
        "-serial", "file:serial.log", "-monitor", "none", "-net", "none",
        "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
        "-drive", "if=pflash,format=raw,file=vars.fd", "-drive", "format=raw,file=fat:rw:esp",
        "-device", "ich9-ahci,id=data", "-drive", f"file=../{disk.name},format=raw,if=none,id=disk",
        "-device", "ide-hd,drive=disk,bus=data.0",
    ]
    if os.environ.get("QEMU_DATA"):
        command.extend(["-L", os.environ["QEMU_DATA"]])
    log = out / "serial.log"
    with subprocess.Popen(command, cwd=out) as proc:
        try:
            GUI["wait_ready"](log, "software", 90)
            text = log.read_text(errors="replace")
            if expected not in text or text.count("UEFI entry reached") != 1 or "panic" in text.lower():
                raise RuntimeError(f"Missing {expected} or failed boot in {log}")
        finally:
            proc.terminate()
            proc.wait(timeout=15)


def check(args):
    args.out.mkdir(parents=True)
    for case in ("empty", "other", "short", "bad-root", "persistent"):
        disk = args.out / (case + ".img")
        if case in ("empty", "other"):
            with disk.open("xb") as f:
                f.truncate(16 << 20)
                if case == "other":
                    for pos, data in [(510, b"\x55\xaaEFI PART"), (1 << 20, b"untouched"), ((16 << 20)-512, b"EFI PART")]:
                        f.seek(pos)
                        f.write(data)
        else:
            create(disk, 16)
            if case == "short":
                with disk.open("r+b") as f:
                    f.truncate(8 << 20)
            if case == "bad-root":
                with disk.open("r+b") as f:
                    f.seek(24)
                    table = int.from_bytes(f.read(4), "little")
                    f.seek(512*table)
                    f.write(b"\0")
        if case == "persistent":
            boot(args, "first", disk, " boots=1 files=")
            boot(args, "second", disk, " boots=2 files=")
            print("Verified cold boots 1 and 2 of the same OrbitaFS image", flush=True)
        else:
            old = digest(disk)
            boot(args, case, disk, "persistent disk unchanged")
            if digest(disk) != old:
                raise RuntimeError(f"Unexpected write on {case}")
            print("Unchanged after boot:", case, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--qemu", default=os.environ.get("QEMU_BIN", "qemu-system-x86_64"))
    for arg in ("efi", "code", "vars", "out"):
        parser.add_argument("--"+arg, required=True, type=Path)
    check(parser.parse_args())
