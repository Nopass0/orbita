#!/usr/bin/env python3
"""Boot the same Orbita SHA-256 and DEX checksum UEFI test binary with five CPU configurations."""

import argparse
import hashlib
from pathlib import Path
import shutil
import subprocess
import tempfile

LENGTHS = (0, 1, 55, 56, 63, 64, 65, 4095, 4096, 4097, 262144, 4194304)
CASES = (
    ("max", "hardware"),
    ("max,sha-ni=off", "portable"),
    ("max,ssse3=off", "portable"),
    ("max,sse4.1=off", "portable"),
    ("qemu64", "portable"),
)


def run(args, cpu, mode, digests):
    with tempfile.TemporaryDirectory(prefix="orbita-sha-") as directory:
        root = Path(directory)
        boot = root / "esp/EFI/BOOT"
        boot.mkdir(parents=True)
        shutil.copyfile(args.image, boot / "BOOTX64.EFI")
        shutil.copyfile(args.variables, root / "vars.fd")
        # No networking or attached host disks. Each boot gets fresh NVRAM.
        cmd = [
            args.qemu, "-machine", "q35", "-accel", "tcg", "-cpu", cpu,
            "-m", "256", "-display", "none", "-no-reboot", "-nodefaults",
            "-serial", "none", "-net", "none",
            "-device", "isa-debug-exit,iobase=0xf4,iosize=0x04",
            "-debugcon", "file:result.bin",
            "-drive", f"if=pflash,format=raw,readonly=on,file={args.code.resolve()}",
            "-drive", "if=pflash,format=raw,file=vars.fd",
            "-drive", "format=raw,file=fat:rw:esp",
        ]
        status = subprocess.run(cmd, cwd=root, timeout=120).returncode
        path = root / "result.bin"
        # isa-debug-exit maps the guest value x to the status (2*x+1).
        if status != 1 or not path.is_file():
            raise RuntimeError(f"{cpu} failed to return from probe, status={status}")
        result = path.read_bytes()
        if result != mode.encode("ascii") + b"\n" + digests:
            raise RuntimeError(f"{cpu} unexpected CPU dispatch or digest, {len(result)} bytes")
        print(f"{cpu:20} {mode:9} {len(LENGTHS)} SHA-256 and SHA-1 pairs verified", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("code", type=Path)
    parser.add_argument("variables", type=Path)
    parser.add_argument("--qemu", default="qemu-system-x86_64")
    args = parser.parse_args()
    digests = b"".join(
        hashlib.sha256(data).digest() + hashlib.sha1(data, usedforsecurity=False).digest()
        for data in (b"\xa5" * n for n in LENGTHS)
    )
    for cpu, mode in CASES:
        run(args, cpu, mode, digests)
    print(f"SHA256_DISPATCH_PASS {len(CASES) * len(LENGTHS)} comparisons")
    print(f"SHA1_DISPATCH_PASS {len(CASES) * len(LENGTHS)} comparisons")


if __name__ == "__main__":
    main()
