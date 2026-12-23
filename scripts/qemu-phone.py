#!/usr/bin/env python3
"""Exercise the portrait Orbita shell with one absolute tablet and no host devices."""

import argparse
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import time

gui = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))
GRID = (24, 288, 576, 756)


def difference(before, after, rect):
    """Fraction of changed RGB samples inside the guest portrait viewport."""
    left, top, right, bottom = rect
    changed = count = 0
    for y in range(top, bottom, 3):
        for x in range(left, right, 3):
            i = 3 * ((y + 28) * 1920 + x + 660)
            changed += sum(abs(before[i + n] - after[i + n]) for n in range(3)) >= 50
            count += 1
    return changed / count


def echoed(data):
    """Compare the six bright monospace letters after 'echo ' to the output row."""
    def ink(x0, y0):
        return {(x, y) for y in range(16) for x in range(52)
                if data[3 * ((28 + y0 + y) * 1920 + 660 + x0 + x)] > 100}

    output = ink(20, 167)
    if len(output) < 120 or ink(72, 167):
        return False
    # Allow one pixel of rounding in the rasterized origin of the argument.
    return any(2 * len(output & arg) > len(output | arg) for arg in (ink(196, 145), ink(197, 145)))


def exercise(qmp, out, serial):
    gui["wait_ready"](serial, "software", 90)
    gui["wait_for_gui_cycles"](serial, count=1)
    boot = serial.read_text(errors="replace")
    for marker in ("Orbita OS: phone shell ready", "pointer = virtio-tablet"):
        if marker not in boot:
            raise RuntimeError(f"missing {marker}")

    def move(x, y):
        qmp.call("input-send-event", events=[
            {"type": "abs", "data": {"axis": axis, "value": round(value * 32767 / size)}}
            for axis, value, size in (("x", x + 660, 1920), ("y", y + 28, 1080))
        ])

    def touch(x, y, swipe=0):
        move(x, y)
        time.sleep(0.09)
        for down in (True, False):
            qmp.call("input-send-event", events=[
                {"type": "btn", "data": {"button": "left", "down": down}}
            ])
            time.sleep(0.12)
            if down and swipe:
                move(x, y + swipe)
                time.sleep(0.09)

    def capture(name, accept=lambda data: True):
        path = out / f"{name}.ppm"
        move(600, 10)
        deadline = time.monotonic() + 25
        while time.monotonic() < deadline:
            time.sleep(0.45)
            qmp.call("screendump", filename=str(path))
            width, height, data = gui["read_ppm"](path)
            if (width, height) != (1920, 1080):
                raise RuntimeError("tablet test requires 1920×1080 GOP")
            if accept(data):
                print(f"confirmed {name}", flush=True)
                return data
        raise TimeoutError(f"visual check failed at {name}")

    home = capture("home")
    touch(120, 344)
    capture("browser", lambda data: difference(home, data, GRID) > 0.12)
    touch(300, 1000, -205)
    capture("return", lambda data: difference(home, data, GRID) < 0.03)
    touch(480, 507)
    term = capture("terminal", lambda data: difference(home, data, GRID) > 0.10)
    touch(550, 998)
    keyboard = capture("keyboard", lambda data: difference(term, data, (8, 736, 590, 955)) > 0.10)

    # Use only on-screen keys, including Enter. Check the prompt and echo.
    for ch in "echo orbita":
        if ch == " ":
            touch(320, 937)
        else:
            for index, row in enumerate(("qwertyuiop", "asdfghjkl", "zxcvbnm./")):
                if ch in row:
                    touch(6 + (row.index(ch) + 0.5) * 588 / len(row), 759 + 59 * index)
                    break
    capture("typed", lambda data: difference(keyboard, data, (155, 137, 268, 167)) > 0.06)
    touch(556, 937)
    result = capture("command", echoed)
    touch(280, 15, 300)
    capture("center", lambda data: difference(result, data, (260, 90, 560, 275)) > 0.45)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--efi", type=Path, default=Path("target/orbita-vm-phone/x86_64-orbita-uefi/release/orbita-kernel.efi"))
    parser.add_argument("--qemu", default=os.getenv("QEMU_BIN", "qemu-system-x86_64"))
    parser.add_argument("--code", type=Path, default=os.getenv("ORBITA_VM_OVMF_CODE", "/usr/share/OVMF/OVMF_CODE_4M.fd"))
    parser.add_argument("--vars", type=Path, default=os.getenv("ORBITA_VM_OVMF_VARS", "/usr/share/OVMF/OVMF_VARS_4M.fd"))
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        boot = root / "esp/EFI/BOOT"
        boot.mkdir(parents=True)
        shutil.copyfile(args.efi, boot / "BOOTX64.EFI")
        shutil.copyfile(args.code, root / "code.fd")
        shutil.copyfile(args.vars, root / "vars.fd")
        executable = shutil.which(args.qemu)
        if executable is None:
            raise FileNotFoundError(args.qemu)
        command = [str(Path(executable).resolve())]
        if data := os.getenv("QEMU_DATA"):
            command += ["-L", str(Path(data).resolve())]
        command += [
            "-machine", "q35", "-accel", "tcg", "-cpu", "qemu64", "-smp", "2", "-m", "512",
            "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
            "-drive", "if=pflash,format=raw,file=vars.fd", "-drive", "format=raw,file=fat:rw:esp",
            "-fw_cfg", "opt/ovmf/XResolution,string=1920", "-fw_cfg", "opt/ovmf/YResolution,string=1080",
            "-vga", "std", "-device", "virtio-tablet-pci", "-net", "none", "-no-reboot",
            "-display", "none", "-monitor", "none", "-qmp", "stdio", "-serial", "file:serial.log",
        ]
        with subprocess.Popen(command, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as vm:
            try:
                # Keep the serial trace alongside the unmodified QMP frames.
                exercise(gui["Qmp"](vm.stdout, vm.stdin), out, root / "serial.log")
            finally:
                if vm.poll() is None:
                    vm.kill()
                vm.wait(timeout=10)
                if (root / "serial.log").is_file():
                    shutil.copyfile(root / "serial.log", out / "serial.log")


if __name__ == "__main__":
    main()
