"""Check an ultrawide UEFI desktop and an independent firmware scanout.

Two VGA adapters, no VirtIO GPU, no network and no physical disks.
This tests UEFI handoff and software composition, not GPU vendor drivers.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from gui_fixture import arguments, create, gui


def check_desktop(log, frames, expected, mirror=False):
    """Check actual PPM bytes as well as the driver and output topology."""
    required = [f"selected GOP mode {expected[0]}x{expected[1]}", "gui first frame"]
    if len(frames) == 2:
        required.extend(["independent=2", "desktop outputs=2", "scanout=gop",
                         "gop presented 2 heads"])
    if "PANIC:" in log or "Exception Type" in log:
        raise AssertionError("boot failed")
    for mark in required:
        if mark not in log:
            raise AssertionError(f"missing serial marker {mark!r}")
    if frames[0][:2] != expected:
        raise AssertionError(f"expected {expected}, received {frames[0][:2]}")
    for index, (w, h, rgb) in enumerate(frames):
        if len(frames) == 2:
            role = "Mirror" if index == 1 and mirror else "Extend"
            if not re.search(rf"head {index} {role} {w}x{h} at ", log):
                raise AssertionError(f"unexpected layout for head {index}")
        # Sample across rows. Text, a mouse cursor or the top bar on an
        # otherwise black output must not pass as a complete background.
        colors = set()
        lit = 0
        for y in range(1, 13):
            for x in range(1, 17):
                off = 3 * ((h * y // 13) * w + w * x // 17)
                color = rgb[off:off + 3]
                colors.add(color)
                lit += max(color) > 16
        if lit < 144 or len(colors) < 10:
            raise AssertionError(f"head {index} is blank or incomplete ({lit} samples)")
        print(f"head {index} {w}x{h} {lit}/192 lit, {len(colors)} colors")


def test_guest(args, root, out):
    boot = root / "esp/EFI/BOOT"
    boot.mkdir(parents=True)
    shutil.copyfile(args.efi, boot / "BOOTX64.EFI")
    shutil.copyfile(args.pkg, root / "packages.img")
    shutil.copyfile(args.code, root / "code.fd")
    shutil.copyfile(args.vars, root / "vars.fd")
    create(root / "disk.img", 32)
    expected = (args.width, args.height)
    if args.request:
        if not re.fullmatch(r"[0-9]{3,4}x[0-9]{3,4}", args.request):
            raise ValueError("expected a WIDTHxHEIGHT request")
        (root / "esp/orbita-mode.txt").write_text(args.request, encoding="ascii")
        expected = tuple(map(int, args.request.split("x")))
    names = ["primary"]
    command = [args.qemu]
    if data := os.getenv("QEMU_DATA"):
        command.extend(["-L", str(Path(data).resolve())])
    command.extend(["-machine", "q35", "-accel", "tcg", "-cpu", "qemu64", "-smp", "4",
                    "-m", str(args.mb), "-vga", "none", "-display", "none",
                    "-device", f"VGA,id=primary,vgamem_mb=64,xres={args.width},yres={args.height}"])
    if not args.single:
        names.append("secondary")
        command.extend(["-device", "secondary-vga,id=secondary,vgamem_mb=32,xres=1280,yres=720"])
    command.extend([
        "-drive", "file=disk.img,format=raw,if=none,id=orbita", "-device", "ich9-ahci,id=controller",
        "-device", "ide-hd,drive=orbita,bus=controller.0", "-drive", "file=packages.img,format=raw,if=none,id=pkg",
        "-device", "ide-hd,drive=pkg,bus=controller.1", "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
        "-drive", "if=pflash,format=raw,file=vars.fd", "-drive", "format=raw,file=fat:rw:esp",
        "-fw_cfg", f"opt/ovmf/XResolution,string={args.width}",
        "-fw_cfg", f"opt/ovmf/YResolution,string={args.height}",
        "-device", "virtio-rng-pci", "-device", "virtio-tablet-pci", "-nic", "none", "-no-reboot",
        "-monitor", "none", "-qmp", "stdio", "-serial", "file:serial.log",
    ])
    serial = root / "serial.log"
    with subprocess.Popen(command, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as vm:
        try:
            qmp = gui["Qmp"](vm.stdout, vm.stdin)
            gui["wait_ready"](serial, "software", args.timeout)
            gui["wait_for_gui_cycles"](serial, 2, args.timeout)
            frames = []
            for name in names:
                path = out / f"{name}.ppm"
                qmp.call("screendump", filename=str(path), device=name)
                frames.append(gui["read_ppm"](path))
            check_desktop(serial.read_text(errors="replace"), frames, expected, args.mirror)
        finally:
            if vm.poll() is None:
                vm.kill()
            vm.wait(timeout=15)
            if serial.exists():
                shutil.copyfile(serial, out / "serial.log")


def main():
    parser = arguments(__doc__)
    parser.add_argument("--width", type=int, default=3440)
    parser.add_argument("--height", type=int, default=1440)
    display = parser.add_mutually_exclusive_group()
    display.add_argument("--single", action="store_true")
    display.add_argument("--mirror", action="store_true", help="expect low-memory mirroring")
    parser.add_argument("--request", help="also supply orbita-mode.txt, and expect it to win")
    parser.add_argument("--mb", type=int, default=1600)
    parser.add_argument("--timeout", type=int, default=185)
    args = parser.parse_args()
    if not 640 <= args.width <= 7680 or not 480 <= args.height <= 4320:
        parser.error("invalid firmware dimensions")
    if not 512 <= args.mb <= 8192 or not 1 <= args.timeout <= 1200:
        parser.error("invalid memory or timeout")
    args.qemu = shutil.which(args.qemu)
    if not args.qemu:
        parser.error("QEMU executable not found")
    args.qemu = str(Path(args.qemu).resolve())
    out = args.out.resolve()
    out.mkdir(parents=True)
    with tempfile.TemporaryDirectory() as t:
        test_guest(args, Path(t), out)


if __name__ == "__main__":
    main()
