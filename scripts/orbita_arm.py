#!/usr/bin/env python3
"""Run Orbita Phone on QEMU virt. The Image in this bundle is for QEMU only."""
import argparse
import os
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import time

import orbita_devices
from orbita_disk import create

ROOT = Path(__file__).resolve().parent
MIB = 1024 * 1024
VOLUME = "phone-arm64.img"


def image(path):
    """Reject ELF, EFI and unrelated images before launching QEMU."""
    if not path.is_file() or not 64 < path.stat().st_size <= 64*MIB:
        raise ValueError(f"Missing or invalid Image: {path}")
    with path.open("rb") as source:
        header = source.read(64)
    offset, extent, flags = struct.unpack_from("<3Q", header, 8)
    if header[56:60] != b"ARM\x64" or offset != 0x80000 or flags != 2 \
            or not path.stat().st_size <= extent <= 127*MIB:
        raise ValueError("Expected the ARM64 virt Image")
    return path


def volume(folder):
    """Only a private 64 MiB OrbitaFS volume can be reused. Never reformat."""
    path = folder / VOLUME
    if folder.is_symlink() or path.is_symlink():
        raise ValueError("A saved session cannot be a symlink")
    folder.mkdir(exist_ok=True)
    if not path.exists():
        create(path, 64)
    if not path.is_file() or path.stat().st_size != 64*MIB or path.stat().st_nlink != 1:
        raise ValueError("Unexpected phone volume")
    with path.open("rb") as f:
        header = f.read(36)
    magic, version, blocks = struct.unpack_from("<8sII", header)
    checksum, = struct.unpack_from("<I", header, 32)
    if (magic, version, blocks) != (b"ORBFS1\0\0", 1, 64*2048) or checksum != sum(header[:32]):
        raise ValueError("Unrecognized volume. Back up state/ and use a new folder")
    return path


def machine(qemu, ram, kernel, disk):
    executable = shutil.which(qemu)
    if not executable:
        raise FileNotFoundError(f"QEMU executable missing: {qemu}")
    if not 384 <= ram <= 1024:
        raise ValueError("Expected 384..1024 MiB RAM")
    return [
        str(Path(executable).resolve()), "-machine", "virt,gic-version=2,highmem=off",
        "-accel", "tcg", "-cpu", "cortex-a72", "-smp", "1", "-m", str(ram),
        "-nodefaults", "-global", "virtio-mmio.force-legacy=false", "-no-reboot",
        "-kernel", str(image(kernel).resolve()), "-serial", "file:serial.log", "-monitor", "none",
        "-device", "virtio-gpu-device,xres=480,yres=1040",
        "-device", "virtio-tablet-device", "-device", "virtio-keyboard-device",
        "-drive", "if=none,file=" + str(disk.resolve()).replace(",", ",,") + ",format=raw,id=phone",
        "-device", "virtio-blk-device,drive=phone", "-device", "virtio-rng-device",
    ]


def modem_args(device):
    return ["-device", "virtio-serial-device,id=handset,max_ports=2", "-chardev", device,
            "-device", "virtconsole,bus=handset.0,nr=0,chardev=at"]


def network_args(enabled):
    if enabled:
        return ["-netdev", "user,id=phone_net", "-device", "virtio-net-device,netdev=phone_net"]
    return ["-nic", "none"]


def smoke(guest, log, radio, network):
    required = ["ARM64 first frame 480x1040", "ARM64 OrbitaFS restored=0 failed=0",
                "WFI=true", "flushed=true", "ARM64 virtio-rng online=true", "abs=true", "abs=false"]
    if radio.battery is not None:
        required.append("ARM64 battery Some")
    if radio.sim != "off":
        required.append("ARM64 radio sim=")
    if network:
        required.append("ARM64 DHCP bound")
    until = time.monotonic() + 120
    while time.monotonic() < until:
        data = log.read_text(errors="replace") if log.exists() else ""
        if guest.poll() is not None or any(s in data for s in ("panic", "fault", "incomplete")):
            raise RuntimeError(data[-2048:])
        if all(s in data for s in required):
            print(data.rstrip())
            print("ARM64_BUNDLE_PASS")
            return
        time.sleep(0.2)
    raise TimeoutError("ARM64 boot timeout\n" + data[-2048:])


def run(args, work):
    if args.smoke and args.devices:
        raise ValueError("Choose --devices only for an interactive session")
    radio = orbita_devices.Modem(args.battery, args.sim, args.signal, args.ring)
    kernel = image(args.image)
    disk = volume(ROOT / "state" if args.save else work)
    command = machine(args.qemu, args.ram, kernel, disk) + network_args(args.network)
    if args.smoke:
        command += ["-display", "none"]
    streams = {}
    if radio.enabled or args.devices:
        command += modem_args("stdio,id=at,signal=off")
        streams = dict(stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    with subprocess.Popen(command, cwd=work, **streams) as guest:
        try:
            if streams:
                radio.start(guest)
            if args.devices:
                orbita_devices.console(guest, radio, None)
            if args.smoke:
                smoke(guest, work / "serial.log", radio, args.network)
            elif guest.wait():
                raise RuntimeError(f"QEMU stopped with {guest.returncode}")
        finally:
            if guest.poll() is None:
                guest.terminate()
                try:
                    guest.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    guest.kill()
                    guest.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", default=ROOT / "orbita-phone-arm64.Image", type=Path)
    parser.add_argument("--qemu", default=os.getenv("QEMU_ARM_BIN", "qemu-system-aarch64"))
    parser.add_argument("--ram", default=768, type=int, help="384..1024 MiB")
    parser.add_argument("--network", action="store_true", help="opt into QEMU user mode networking")
    parser.add_argument("--devices", action="store_true", help="local modem controls on stdin")
    parser.add_argument("--battery", default="87", help="none or 0..100, add + for charging")
    parser.add_argument("--sim", choices=orbita_devices.SLOTS, default="4g")
    parser.add_argument("--signal", type=int, default=18)
    parser.add_argument("--ring", help="simulate a call from this number")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--save", action="store_true", help="reuse the 64 MiB disk in state/")
    mode.add_argument("--smoke", action="store_true", help="test a temporary headless guest and stop")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="orbita-arm64-") as tmp:
        try:
            run(args, Path(tmp))
        except (ValueError, RuntimeError, OSError) as error:
            parser.error(str(error))


if __name__ == "__main__":
    main()
