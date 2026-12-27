#!/usr/bin/env python3
"""Two cold boots of a strict RAM-only USB image on a disposable writable copy.

Requires QEMU/OVMF and Tesseract for assertions on the actual guest terminal,
whose ordinary shell output is not exported to serial. Never opens a device.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import runpy
import shutil
import subprocess
import time

HERE = Path(__file__).resolve().parent
ui = runpy.run_path(str(HERE / "qemu-workspaces.py"))
helper = runpy.run_path(str(HERE / "qemu-live-compiler.py"))
wait_for, read_serial, Qmp = ui["wait_for"], ui["read_serial"], ui["Qmp"]


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def exercise(q, log, out, first_boot, tesseract, extra_commands=0):
    """Use real QMP keyboard events, serial markers and terminal captures."""
    wait_for(log, 100, helper["started"], "UEFI entry")
    stats_before = helper["internal_stats"](q)
    writes_before = helper["live_writes"](q)

    def wait(marker, offset=0):
        return wait_for(log, 100, lambda s: marker in s[offset:], marker)

    boot = wait("gui timings backend=gop")
    assert "Orbita OS: live USB (internal storage disabled; USB profile disabled; RAM-only session)" in boot
    assert "usb: RAM-only build, portable profile disabled" in boot
    assert f"pkg delivery staged {15 + extra_commands} bundle(s) from embedded live image" in boot, boot[-2000:]
    assert "desktop: v8 runtime pinned (direct ORBIMG)" in boot
    assert "desktop: v8 terminal protocol enabled" in boot

    def keys(*codes):
        q.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
               **{"hold-time": 60})
        time.sleep(.19)

    def command(line, marker=None, status=None):
        offset = len(read_serial(log))
        translation = {" ": ("spc",), ".": ("dot",), "-": ("minus",), ">": ("shift", "dot")}
        for char in line:
            keys(*translation.get(char, (char,)))
        keys("ret")
        if marker:
            wait(marker, offset)
        if status:
            wait(status, offset)
        time.sleep(1)
        return offset

    def snapshot(name):
        path = out / f"{name}.ppm"
        q.call("screendump", filename=str(path.resolve()))
        result = subprocess.run(
            [tesseract, str(path), "stdout", "--psm", "11"],
            capture_output=True, text=True, check=True, timeout=30,
        )
        (out / f"{name}.ocr.txt").write_text(result.stdout, encoding="utf-8")
        return result.stdout.lower()

    keys("ctrl", "alt", "t")
    wait("desktop: builtin terminal opened window=")
    time.sleep(.8)
    command("usb status")
    status = snapshot("status")
    assert "ram only: strict ram-only build" in status, status

    if first_boot:
        command("run calculator", "[app] calculator smoke:", "app calculator exited with code 0")
        snapshot("calculator")
        command("run hello", "[app] signed filesystem count smoke passed", "app hello exited with code 0")
        snapshot("signed-files")
        command("cc --demo", "demo.c -> demo.orbexec", "[app] exit ring3 code=0")
        command("run demo.orbexec", "[app] Orbita native compiler OK", "[app] exit ring3 code=0")
        snapshot("compiler-ran")
        command("echo ramonlyproof > proof.txt")
        command("cat proof.txt")
        present = snapshot("file-present")
        assert re.search(r"(?m)^\s*ramonlyproof\s*$", present), present
        command("usb sync")
        refused = snapshot("sync-refused")
        assert "usb profile unavailable, ram only" in refused, refused
    else:
        command("cat proof.txt")
        absent = snapshot("file-absent")
        assert "proof.txt" in absent and ("notfound" in absent.replace(" ", "") or "not found" in absent), absent
        assert not re.search(r"(?m)^\s*ramonlyproof\s*$", absent), absent
        before = command("run demo.orbexec")
        missing_program = snapshot("compiler-absent")
        assert "not found" in missing_program and "demo" in missing_program, missing_program
        assert "[app] Orbita native compiler OK" not in read_serial(log)[before:]
        command("cc --demo", "demo.c -> demo.orbexec", "[app] exit ring3 code=0")
        command("run demo.orbexec", "[app] Orbita native compiler OK", "[app] exit ring3 code=0")
        snapshot("compiler-reran")

    stats_after = helper["internal_stats"](q)
    writes_after = helper["live_writes"](q)
    assert stats_before == stats_after, (stats_before, stats_after)
    assert writes_before == writes_after == 0, (writes_before, writes_after)
    (out / "disk-stats.json").write_text(json.dumps({
        "entry": stats_before, "end": stats_after,
        "usb_wr_bytes": [writes_before, writes_after],
    }, indent=2) + "\n", encoding="ascii")
    text = read_serial(log)
    for forbidden in (
        "driver ahci-storage bound", "orbitafs medium=", "vfs sync wrote",
        "usb: persistent generation=", "usb: saving generation=", "usb: saved generation=",
        "Orbita OS panic", "PANIC:", "Exception Type",
    ):
        assert forbidden not in text, forbidden


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("code", type=Path)
    parser.add_argument("variables", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--qemu", default="qemu-system-x86_64")
    parser.add_argument("--extra-commands", type=int, default=0,
                        help="additional ORBIMG tools beyond the stock 14 packages and V8")
    parser.add_argument("--qemu-data", type=Path)
    parser.add_argument("--tesseract", default="tesseract")
    args = parser.parse_args()
    if args.extra_commands < 0:
        parser.error("--extra-commands cannot be negative")
    image, code, variables = (p.resolve(strict=True) for p in (args.image, args.code, args.variables))
    out = args.output.resolve()
    if not all(p.is_file() and "," not in str(p) for p in (image, code, variables)) or "," in str(out):
        parser.error("use only regular local input files and paths without commas")
    if args.qemu_data is not None and not args.qemu_data.is_dir():
        parser.error("QEMU data path must be a directory")
    for tool in (args.qemu, args.tesseract):
        if shutil.which(tool) is None:
            parser.error(f"missing executable: {tool}")

    out.mkdir(parents=True, exist_ok=False)
    stick = out / "stick.img"
    shutil.copyfile(image, stick)
    guards = [out / "sata.raw", out / "nvme.raw", out / "virtio.raw"]
    for path in guards:
        with path.open("xb") as stream:
            stream.write((path.name.encode() * 512)[:2048])
            stream.seek(3 * 1024 * 1024)
            stream.write(b"preserve sentinel bytes")
            stream.truncate(24 * 1024 * 1024)
    hashes = {path: digest(path) for path in [image, stick, *guards, code, variables]}

    def cold_boot(step):
        current = out / f"boot{step}"
        current.mkdir()
        vars_copy = current / "vars.fd"
        shutil.copyfile(variables, vars_copy)
        log = current / "serial.log"
        qemu = [args.qemu]
        if args.qemu_data is not None:
            qemu.extend(["-L", str(args.qemu_data.resolve())])
        qemu.extend([
            "-machine", "q35", "-accel", "tcg", "-cpu", "max", "-m", "768M", "-smp", "4",
            "-vga", "std", "-fw_cfg", "opt/ovmf/XResolution,string=1920",
            "-fw_cfg", "opt/ovmf/YResolution,string=1080",
            "-drive", f"if=pflash,format=raw,readonly=on,file={code}",
            "-drive", f"if=pflash,format=raw,file={vars_copy}",
            "-device", "qemu-xhci,id=xhci", "-device", "usb-ehci,id=ehci",
            "-drive", f"file={stick},format=raw,if=none,id=live",
            "-device", "usb-storage,id=bootusb,bus=xhci.0,drive=live,port=1,bootindex=1",
            "-drive", f"file={guards[0]},format=raw,if=none,id=sata", "-device", "ich9-ahci,id=extra",
            "-device", "ide-hd,drive=sata,bus=extra.0",
            "-drive", f"file={guards[1]},format=raw,if=none,id=nv", "-device", "nvme,drive=nv,serial=orbita-guard",
            "-drive", f"file={guards[2]},format=raw,if=none,id=vblk",
            "-device", "virtio-blk-pci,drive=vblk,disable-legacy=on",
            "-netdev", "user,id=net,restrict=on", "-device", "e1000,netdev=net",
            "-device", "virtio-rng-pci", "-display", "none", "-serial", f"file:{log}",
            "-boot", "strict=on", "-no-reboot", "-qmp", "stdio",
        ])
        with (current / "qemu.log").open("wb") as errors:
            proc = subprocess.Popen(qemu, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=errors)
            try:
                q = Qmp(proc.stdout, proc.stdin)
                exercise(q, log, current, step == 1, args.tesseract, args.extra_commands)
                q.call("quit")
                proc.wait(timeout=15)
                print(f"BOOT {step}: zero USB writes; no internal I/O after UEFI", flush=True)
            finally:
                if proc.poll() is None:
                    proc.terminate()
                    try:
                        proc.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        proc.kill()
                        proc.wait()
                for path, expected in hashes.items():
                    assert digest(path) == expected, path
                print("USB, three internal disk images and original firmware hashes unchanged", flush=True)

    cold_boot(1)
    cold_boot(2)
    print("STRICT_RAM_ONLY_TWO_BOOT_PASS", flush=True)


if __name__ == "__main__":
    main()
