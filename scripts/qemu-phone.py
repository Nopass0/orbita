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


def difference(before, after, rect, *, dx=0, dy=0):
    """Fraction of changed RGB samples inside the guest portrait viewport."""
    left, top, right, bottom = rect
    changed = count = 0
    for y in range(top, bottom, 3):
        for x in range(left, right, 3):
            i = 3 * ((y + 28) * 1920 + x + 660)
            j = i + (dy * 1920 + dx) * 3
            changed += sum(abs(before[i + n] - after[j + n]) for n in range(3)) >= 50
            count += 1
    return changed / count


def tile_error(before, after, rect):
    """Minimum mean absolute RGB error under one rigid offset per tile.

    The edit animation resamples the icon at fractional pixel offsets. Its
    sharp compass markings cross a binary threshold even when they match.
    Compare all channels and verify exact positions again on leaving edit.
    """
    left, top, right, bottom = rect
    samples = [3 * ((y + 28) * 1920 + x + 660) + channel
               for y in range(top, bottom, 2) for x in range(left, right, 2)
               for channel in range(3)]
    return min(sum(abs(before[i] - after[i + delta]) for i in samples) / len(samples)
               for delta in (3 * (1920 * y + x) for x in (-1, 0, 1) for y in (-1, 0, 1)))


def bright_ink(data, rect):
    """Foreground pixels only. A changed wallpaper is not evidence of text."""
    left, top, right, bottom = rect
    return sum(min(data[i:i+3]) >= 140 for y in range(top, bottom)
               for i in range(3 * ((28 + y) * 1920 + 660 + left),
                              3 * ((28 + y) * 1920 + 660 + right), 3))


def active_tab(data, column):
    """The selected card has two continuous accent rails in the 600×1024 GOP view."""
    def edge(x):
        hits = 0
        for y in range(115, 283, 3):
            start = 3 * ((y + 28) * 1920 + 660 + x - 1)
            for offset in range(start, start + 12, 3):
                r, g, b = data[offset:offset+3]
                if b > 188 and b - r > 76 and b - g > 54:
                    hits += 1
                    break
        return hits >= 48

    left, right = ((14, 291), (307, 584))[column]
    return edge(left) and edge(right)


def echoed(data):
    """Compare the six bright monospace letters after 'echo ' to the output row."""
    def ink(x0, y0):
        return {(x, y) for y in range(16) for x in range(52)
                if data[3 * ((28 + y0 + y) * 1920 + 660 + x0 + x)] > 100}

    output = ink(13, 170)
    if len(output) < 120 or ink(65, 170):
        return False
    # Allow one pixel of rounding in the rasterized origin of the argument.
    return any(2 * len(output & arg) > len(output | arg) for arg in (ink(189, 149), ink(190, 149)))


def exercise(qmp, out, serial):
    gui["wait_ready"](serial, "software", 90)
    gui["wait_for_gui_cycles"](serial, count=1)
    boot = serial.read_text(errors="replace")
    for marker in (
        "Orbita OS: phone shell ready",
        "pointer = virtio-tablet",
        "paging: cr3 switched",
        "smp AP bring-up started_cpus=2",
    ):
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
    touch(95, 355)
    gui["wait_for_gui_cycles"](serial, count=2)
    browser = capture("browser", lambda data: difference(home, data, GRID) > 0.65)
    touch(557, 936)
    gui["wait_for_gui_cycles"](serial, count=1)
    # The start page and the overview share a dark gradient. Require the
    # selected first card, its title and the browser glyph in the preview.
    overview = capture("browser-tabs", lambda data:
                       active_tab(data, 0) and not active_tab(data, 1)
                       and bright_ink(data, (51, 75, 154, 96)) > 170
                       and difference(browser, data, (130, 185, 181, 238)) > 0.30)
    touch(34, 936)
    gui["wait_for_gui_cycles"](serial, count=2)
    type_here = capture("browser-address", lambda data: difference(overview, data, (8, 736, 590, 955)) > 0.10)
    # Submit a literal OrbitaFS path through the compact keyboard. This
    # navigation does not require network access or PS/2 keyboard events.
    for ch in "/home/user/readme.md":
        for index, row in enumerate(("qwertyuiop", "asdfghjkl", "zxcvbnm./")):
            if ch in row:
                touch(6 + (row.index(ch) + 0.5) * 588 / len(row), 759 + 59 * index)
                break
    touch(556, 937)
    gui["wait_for_gui_cycles"](serial, count=2)
    capture("browser-document", lambda data:
            difference(type_here, data, (8, 736, 590, 955)) > 0.10 and
            difference(browser, data, (18, 64, 298, 202)) > 0.50 and
            bright_ink(data, (14, 66, 108, 85)) > 130 and
            bright_ink(data, (14, 109, 474, 129)) > 650)
    touch(557, 936)
    gui["wait_for_gui_cycles"](serial, count=1)
    # The dark card and its backdrop differ by only a few shades. Require
    # the new active border at both edges and the first line of the document.
    capture("browser-two-tabs", lambda data:
            active_tab(data, 1) and not active_tab(data, 0) and
            bright_ink(data, (319, 110, 430, 135)) > 130 and
            difference(overview, data, (319, 110, 445, 140)) > 0.05)
    touch(110, 174)
    gui["wait_for_gui_cycles"](serial, count=1)
    capture("browser-return", lambda data:
            difference(browser, data, (10, 66, 580, 164)) < 0.025 and
            difference(browser, data, (18, 913, 582, 964)) < 0.025)
    touch(300, 1000, -205)
    capture("return", lambda data: difference(home, data, GRID) < 0.03)
    # Open the terminal exclusively through Settings, using real taps.
    touch(365, 918)
    gui["wait_for_gui_cycles"](serial, count=2)
    index = capture("settings-index", lambda data: difference(home, data, GRID) > 0.30)
    touch(165, 784)
    gui["wait_for_gui_cycles"](serial, count=1)
    developer = capture("developer", lambda data:
                        difference(index, data, (40, 155, 559, 460)) > 0.09)
    touch(525, 195)
    gui["wait_for_gui_cycles"](serial, count=1)
    capture("developer-on", lambda data: difference(developer, data, (505, 169, 578, 221)) > 0.1)
    touch(200, 296)
    gui["wait_for_gui_cycles"](serial, count=1)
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
    capture("typed", lambda data: difference(keyboard, data, (148, 147, 258, 168)) > 0.06)
    touch(556, 937)
    result = capture("command", echoed)
    touch(524, 15, 340)
    # Wait beyond the slide-in. The first visible tint can exceed the area's
    # difference threshold well before controls reach their final opacity.
    gui["wait_for_gui_cycles"](serial, count=2)
    capture("center", lambda data: difference(result, data, (260, 90, 560, 275)) > 0.45)

    # An upward edge swipe first dismisses the sheet. It must not
    # navigate home or lose the terminal's on-screen keyboard.
    touch(300, 1000, -385)
    capture("center-dismissed", lambda data: difference(result, data, (12, 705, 588, 952)) < 0.04)
    # Home, then a long press. Move the browser into the first dock slot.
    # Require two independent changes and check that a third tile stays put.
    touch(300, 1000, -205)
    capture("second-return", lambda data: difference(home, data, GRID) < 0.03)
    move(95, 355)
    qmp.call("input-send-event", events=[
        {"type": "btn", "data": {"button": "left", "down": True}}
    ])
    gui["wait_for_gui_cycles"](serial, count=2)
    move(105, 938)
    time.sleep(0.22)
    qmp.call("input-send-event", events=[
        {"type": "btn", "data": {"button": "left", "down": False}}
    ])
    origin = (62, 325, 130, 388)
    dest = (74, 912, 137, 976)
    fixed = (197, 319, 264, 391)
    capture("arrange", lambda data: tile_error(home, data, origin) > 30
            and tile_error(home, data, dest) > 30 and tile_error(home, data, fixed) < 14)
    touch(210, 824)
    capture("restored", lambda data: tile_error(home, data, origin) < 14
            and tile_error(home, data, dest) < 14)
    touch(387, 824)
    capture("done", lambda data: difference(home, data, (180, 809, 420, 846)) < 0.03
            and all(difference(home, data, tile) < 0.03 for tile in (origin, dest, fixed)))

    # Open Settings and use the phone index instead of a desktop sidebar.
    touch(371, 905)
    gui["wait_for_gui_cycles"](serial, count=2)
    # Returning to Settings preserves the previous developer page.
    touch(36, 71)
    gui["wait_for_gui_cycles"](serial, count=1)
    settings = capture("settings", lambda data: difference(home, data, GRID) > 0.65)
    gui["wait_for_gui_cycles"](serial, count=1)
    touch(206, 436)
    capture("appearance", lambda data: difference(settings, data, (22, 150, 579, 258)) > 0.45)
    gui["wait_for_gui_cycles"](serial, count=1)
    touch(36, 71)
    capture("back", lambda data: difference(settings, data, GRID) < 0.08)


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
            "-vga", "std", "-device", "virtio-tablet-pci", "-device", "virtio-rng-pci",
            "-net", "none", "-no-reboot",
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
