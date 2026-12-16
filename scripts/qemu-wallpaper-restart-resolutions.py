#!/usr/bin/env python3
"""Apply and restore one built-in wallpaper on an isolated disk across GOP resolutions."""
import argparse
from hashlib import file_digest
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import time


HERE = Path(__file__).resolve().parent
PHOTO = runpy.run_path(str(HERE / "qemu-wallpaper.py"))
Qmp = PHOTO["Qmp"]
PRESETS = {"alpine": 7, "glacier-arc": 12, "umbra-station": 13}
FIRST = (1920, 1080)
SECOND = (832, 624)


def digest(path):
    with path.open("rb") as data:
        return file_digest(data, "sha256").hexdigest()


def compare_bilinear(actual, asset, decoded):
    """Sample independent PNG decoding using a continuous center-cover transform."""
    subprocess.run(["convert", str(asset), "-depth", "8", f"PPM:{decoded}"], check=True)
    sw, sh, source = PHOTO["read_ppm"](decoded)
    width, height, pixels = actual
    zoom = max(width / sw, height / sh)

    def axis(position, output, original):
        coord = (position + 0.5 - output / 2) / zoom + original / 2 - 0.5
        coord = max(0, min(original - 1, coord))
        lower = int(coord)
        return lower, min(original - 1, lower + 1), coord - lower

    total = close = 0
    for y in range(height * 39 // 100, height * 72 // 100, 13):
        y0, y1, fy = axis(y, height, sh)
        for x in range(width * 79 // 100, width * 95 // 100, 9):
            x0, x1, fx = axis(x, width, sw)
            observed = (y * width + x) * 3
            delta = 0
            for channel in range(3):
                top_left = source[(y0 * sw + x0) * 3 + channel]
                top_right = source[(y0 * sw + x1) * 3 + channel]
                bottom_left = source[(y1 * sw + x0) * 3 + channel]
                bottom_right = source[(y1 * sw + x1) * 3 + channel]
                top = top_left * (1 - fx) + top_right * fx
                bottom = bottom_left * (1 - fx) + bottom_right * fx
                expected = top * (1 - fy) + bottom * fy
                delta += abs(pixels[observed + channel] - expected)
            total += 1
            close += delta <= 12
    assert total > 0
    return close / total


def boot(args, disk, esp, name, resolution, change):
    """Inspect a real GOP framebuffer, without reselecting on restart."""
    run = args.out / name
    run.mkdir()
    vars_copy = run / "vars.fd"
    shutil.copyfile(args.vars, vars_copy)
    serial = run / "serial.log"
    width, height = resolution
    qemu = [os.environ.get("QEMU_BIN", "qemu-system-x86_64")]
    if data := os.environ.get("QEMU_DATA"):
        qemu.extend(("-L", data))
    qemu.extend([
        "-machine", "q35", "-accel", "tcg", "-cpu", "qemu64", "-smp", "2", "-m", "512",
        "-drive", f"if=pflash,format=raw,readonly=on,file={args.code}",
        "-drive", f"if=pflash,format=raw,file={vars_copy}",
        "-drive", f"file={disk},format=raw,if=none,id=scratch",
        "-device", "ich9-ahci,id=test_ahci", "-device", "ide-hd,bus=test_ahci.0,drive=scratch",
        "-drive", f"format=raw,file=fat:rw:{esp}", "-fw_cfg", f"opt/ovmf/XResolution,string={width}",
        "-fw_cfg", f"opt/ovmf/YResolution,string={height}", "-net", "none",
        "-display", "none", "-monitor", "none", "-qmp", "stdio", "-no-reboot",
        "-serial", f"file:{serial}",
    ])
    if not change:
        # A smaller video aperture makes Full HD unavailable to GOP; changing
        # only its preferred mode would not override Orbita's boot ranking.
        qemu.extend(("-vga", "none", "-device", "VGA,vgamem_mb=2"))
    with (run / "qemu.log").open("wb") as errors, subprocess.Popen(
        qemu, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=errors,
    ) as proc:
        try:
            qmp = Qmp(proc.stdout, proc.stdin)
            PHOTO["wait_ready"](serial, "software", 80)

            def send(*keys, hold=120):
                qmp.call("send-key", keys=[{"type": "qcode", "data": key} for key in keys],
                         **{"hold-time": hold})

            def capture(filename):
                path = run / filename
                qmp.call("screendump", filename=str(path))
                image = PHOTO["read_ppm"](path)
                assert image[:2] == resolution, (name, image[:2], resolution)
                return image

            if change:
                raw = capture("before.ppm")
                assert compare_bilinear(raw, args.asset, run / "source.ppm") < 0.5
                send("ctrl", "alt", "t")
                PHOTO["wait_for_gui_cycles"](serial, count=1)
                PHOTO["type_console_text"](f"wallpaper {PRESETS[args.preset]}", send)
                PHOTO["wait_for_gui_cycles"](serial, count=1)
                send("ret")
                PHOTO["wait_for_gui_cycles"](serial, count=1)
                send("ctrl", "w")
                deadline = time.monotonic() + 25
                while args.saved_marker not in serial.read_text(errors="replace"):
                    assert time.monotonic() < deadline, "wallpaper record was not saved"
                    time.sleep(.2)
            image = capture("applied.ppm" if change else "restored.ppm")
            score = compare_bilinear(image, args.asset, run / "source.ppm")
            assert score >= .95, (name, score)
            text = serial.read_text(errors="replace")
            assert text.count(args.saved_marker) == int(change), text[-5000:]
            assert not any(tag in text for tag in ("PANIC:", "Exception Type", "Orbita OS panic"))
            qmp.call("quit")
            assert proc.wait(timeout=10) == 0
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=5)
    print(f"{name}: {width}x{height}, {score:.2%} matching sampled pixels", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("efi", "code", "vars", "out"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--preset", choices=PRESETS, default="alpine")
    args = parser.parse_args()
    args.saved_marker = f"Orbita OS: wallpaper saved={args.preset}"
    args.out = args.out.resolve()
    args.out.mkdir()
    args.asset = HERE.parent / "assets" / "wallpapers" / f"{args.preset}.png"
    sources = {p: digest(p) for p in (args.efi, args.code, args.vars, args.asset)}
    esp = args.out / "esp"
    image = esp / "EFI" / "BOOT"
    image.mkdir(parents=True)
    shutil.copyfile(args.efi, image / "BOOTX64.EFI")
    (esp / "startup.nsh").write_text("fs0:\\EFI\\BOOT\\BOOTX64.EFI\n", encoding="ascii")
    disk = args.out / "installed.img"
    with disk.open("xb") as stream:
        stream.truncate(16 * 1024 * 1024)
    boot(args, disk, esp, "commit", FIRST, True)
    key = args.preset.encode("ascii")
    record = (b"OWP\x01" + bytes([len(key)]) + key).ljust(32, b"\0")
    assert disk.read_bytes().count(record) == 1, "saved record differs"
    boot(args, disk, esp, "restore", SECOND, False)
    assert disk.read_bytes().count(record) == 1, "restore changed the saved record"
    assert {p: digest(p) for p in sources} == sources, "source artifact changed"


if __name__ == "__main__":
    main()
