#!/usr/bin/env python3
"""Check nine independent calibrations and an externally timed delay in QEMU."""

import argparse
import os
from pathlib import Path
import select
import shutil
import statistics
import struct
import subprocess
import tempfile
import time


def check(output, elapsed):
    if (len(output) != 87 or not output.startswith(b"CLK1") or not output.endswith(b"[]")):
        raise ValueError("incomplete clock proof")
    samples = list(struct.iter_unpack("<cQ", output[4:-2]))
    sources = {source for source, _ in samples}
    rates = [rate for _, rate in samples]
    if sources not in ({b"P"}, {b"C"}) or not all(100_000_000 <= h <= 20_000_000_000 for h in rates):
        raise ValueError(f"unusable clock source or reading {samples}")
    median = statistics.median(rates)
    spread = (max(rates) - min(rates)) / median
    if spread > .01:
        raise ValueError(f"inconsistent rate across calibration attempts {rates}")
    if not 1.90 <= elapsed <= 2.10:
        raise ValueError(f"two-second guest interval measured {elapsed:.3f}s on host")
    return "PIT" if b"P" in sources else "crystal", median, spread


def collect(proc):
    output = bytearray()
    start = end = None
    deadline = time.monotonic() + 120
    stream = proc.stdout.fileno()
    while len(output) < 87:
        left = deadline - time.monotonic()
        if left <= 0 or not select.select([stream], [], [], left)[0]:
            raise TimeoutError("clock probe did not complete")
        data = os.read(stream, 128)
        seen = time.monotonic()
        if not data:
            break
        output.extend(data)
        if len(output) >= 86 and start is None:
            start = seen
        if len(output) >= 87:
            end = seen
    status = proc.wait(timeout=10)
    if status != 1 or start is None or end is None or proc.stdout.read(1):
        raise RuntimeError(f"unexpected probe exit {status}, bytes={len(output)}")
    return bytes(output), end - start


def run(args, cpu):
    with tempfile.TemporaryDirectory(prefix="orbita-clock-") as directory:
        root = Path(directory)
        boot = root / "esp/EFI/BOOT"
        boot.mkdir(parents=True)
        shutil.copyfile(args.image, boot / "BOOTX64.EFI")
        shutil.copyfile(args.variables, root / "vars.fd")
        cmd = [
            args.qemu, "-machine", "q35", "-accel", "tcg", "-cpu", cpu,
            "-m", "256", "-display", "none", "-no-reboot", "-nodefaults",
            "-monitor", "none", "-serial", "none", "-net", "none",
            "-device", "isa-debug-exit,iobase=0xf4,iosize=0x04", "-debugcon", "stdio",
            "-drive", f"if=pflash,format=raw,readonly=on,file={args.code.resolve()}",
            "-drive", "if=pflash,format=raw,file=vars.fd",
            "-drive", "format=raw,file=fat:rw:esp",
        ]
        with subprocess.Popen(cmd, cwd=root, stdout=subprocess.PIPE, bufsize=0) as proc:
            try:
                output, elapsed = collect(proc)
            finally:
                if proc.poll() is None:
                    proc.kill()
        source, hz, spread = check(output, elapsed)
        print(f"{cpu:8} {source:7} median={hz} Hz spread={spread:.4%} "
              f"guest=2.000s host={elapsed:.3f}s", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("code", type=Path)
    parser.add_argument("variables", type=Path)
    parser.add_argument("--qemu", default="qemu-system-x86_64")
    args = parser.parse_args()
    for cpu in ("max", "qemu64"):
        run(args, cpu)
    print("TSC_CALIBRATION_PASS 18 samples, 2 host intervals")


if __name__ == "__main__":
    main()
