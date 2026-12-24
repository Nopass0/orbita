#!/usr/bin/env python3
"""Run a packaged x86-64 Orbita build with QEMU and OVMF, without Rust.

Copy this script as run.py alongside orbita_disk.py, desktop/, phone/, server/ and orbita-pkg.img.
By default all writable drives live in a temporary directory. --save retains a
separate 64 MiB OrbitaFS disk for each profile in the extracted bundle.
"""
import argparse
import os
from pathlib import Path
from orbita_disk import create as create_orbitafs
import shutil
import subprocess
import tempfile
import time


MARKERS = {
    "desktop": b"Orbita OS: gui first frame (software)",
    "phone": b"Orbita OS: phone scanout=480x1040 presented",
    "server": b"Orbita OS: server ready (COM1, HTTP stopped)",
}
DISK_BYTES = 64 * 1024 * 1024


def disk_image(directory, name):
    path = directory / (name + ".img")
    if directory.is_symlink() or path.is_symlink():
        raise ValueError("Use a dedicated directory of disk image files")
    directory.mkdir(exist_ok=True)
    if path.exists():
        if not path.is_file() or path.stat().st_size != DISK_BYTES or path.stat().st_nlink != 1:
            raise ValueError(f"Unexpected disk file {path}")
    else:
        create_orbitafs(path, DISK_BYTES >> 20)
    return path


def smoke(command, work, marker, resolution):
    with subprocess.Popen(command, cwd=work) as guest:
        try:
            end = time.monotonic() + 120
            log = work / "serial.log"
            while time.monotonic() < end:
                data = log.read_bytes() if log.exists() else b""
                if guest.poll() is not None or b"panic" in data.lower():
                    raise RuntimeError(data[-1600:].decode(errors="replace"))
                if marker in data:
                    if resolution:
                        selected = f"selected GOP mode {resolution} (orbita-mode.txt)".encode()
                        if selected not in data:
                            raise RuntimeError(f"No supported GOP mode {resolution}")
                        print(selected.decode())
                    print(marker.decode())
                    return
                time.sleep(0.3)
            raise TimeoutError("Boot marker missing after 120 seconds")
        finally:
            guest.terminate()
            try:
                guest.wait(timeout=5)
            except subprocess.TimeoutExpired:
                guest.kill()
                guest.wait()


def run(args, work):
    root = args.bundle.resolve()
    boot = work / "esp/EFI/BOOT"
    boot.mkdir(parents=True)
    shutil.copyfile(root / args.profile / "EFI/BOOT/BOOTX64.EFI", boot / "BOOTX64.EFI")
    if args.resolution:
        (work / "esp/orbita-mode.txt").write_bytes(args.resolution.encode("ascii"))
    shutil.copyfile(args.code, work / "code.fd")
    shutil.copyfile(args.vars, work / "vars.fd")
    disk = disk_image(root / "state" if args.save else work, args.profile)
    # Escape commas in the one absolute QEMU option value.
    image = str(disk).replace(",", ",,")
    qemu = shutil.which(args.qemu)
    if not qemu:
        raise FileNotFoundError(f"QEMU executable missing: {args.qemu}")
    command = [
        str(Path(qemu).resolve()), "-machine", "q35", "-m", "768M", "-smp", "4", "-no-reboot",
        "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
        "-drive", "if=pflash,format=raw,file=vars.fd",
        "-drive", f"file={image},format=raw,if=none,id=system",
        "-device", "ich9-ahci,id=storage", "-device", "ide-hd,drive=system,bus=storage.0",
        "-drive", "format=raw,file=fat:rw:esp",
        "-netdev", "user,id=lan", "-device", "e1000,netdev=lan",
        "-device", "virtio-rng-pci",
        "-monitor", "none",
    ]
    if args.profile == "server":
        command += ["-display", "none", "-vga", "none"]
    else:
        shutil.copyfile(root / "orbita-pkg.img", work / "packages.img")
        command += [
            "-drive", "file=packages.img,format=raw,if=none,id=packages",
            "-device", "ide-hd,drive=packages,bus=storage.1",
            "-device", "virtio-tablet-pci",
        ]
        if args.profile == "phone":
            command += ["-vga", "none", "-device", "virtio-vga,id=video,max_outputs=1,xres=480,yres=1040"]
        if args.smoke:
            command += ["-display", "none"]
        if args.audio:
            command += ["-device", "AC97"]
    if args.smoke:
        smoke(command + ["-serial", "file:serial.log"], work, MARKERS[args.profile], args.resolution)
    else:
        subprocess.run(command + ["-serial", "stdio"], cwd=work, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profile", choices=MARKERS, nargs="?", default="desktop")
    parser.add_argument("--bundle", type=Path, default=Path(__file__).resolve().parent)
    parser.add_argument("--qemu", default=os.getenv("QEMU_BIN", "qemu-system-x86_64"))
    parser.add_argument("--code", type=Path, default=os.getenv("ORBITA_VM_OVMF_CODE", "/usr/share/OVMF/OVMF_CODE_4M.fd"))
    parser.add_argument("--vars", type=Path, default=os.getenv("ORBITA_VM_OVMF_VARS", "/usr/share/OVMF/OVMF_VARS_4M.fd"))
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--save", action="store_true", help="keep the profile disk in state/")
    mode.add_argument("--smoke", action="store_true", help="verify a temporary headless boot and quit")
    parser.add_argument("--audio", action="store_true", help="attach a virtual AC97 device")
    parser.add_argument("--resolution", choices=["1024x768", "1280x720", "1366x768", "1600x900", "1920x1080"],
                        help="request a desktop GOP mode from the firmware")
    args = parser.parse_args()
    if args.resolution and args.profile != "desktop":
        parser.error("--resolution applies to the desktop profile")
    with tempfile.TemporaryDirectory(prefix="orbita-bundle-") as temp:
        run(args, Path(temp))


if __name__ == "__main__":
    main()
