#!/usr/bin/env python3
"""Boot the live USB, compile in RAM and check two disposable internal disks."""
import argparse
import hashlib
from pathlib import Path
import runpy
import shutil
import subprocess
import time

ui = runpy.run_path(str(Path(__file__).with_name("qemu-workspaces.py")))


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def exercise(q, log, out):
    def keys(*codes):
        q.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes], **{"hold-time": 35})
        time.sleep(.145)

    def wait(marker, offset=0):
        return ui["wait_for"](log, 100, lambda s: marker in s[offset:], marker)

    def command(line, expected):
        pos = len(ui["read_serial"](log))
        for char in line:
            keys(*{" ": ("spc",), ".": ("dot",), "-": ("minus",)}.get(char, (char,)))
        keys("ret")
        result = wait("[app] exit ring3 code=", pos)[pos:]
        assert "[app] exit ring3 code=0" in result and expected in result, result[-800:]
        print(line, expected, flush=True)
        time.sleep(.7)

    boot = wait("gui timings backend=gop")
    assert "live USB (RAM-only; storage drivers disabled, changes are not saved)" in boot
    assert "pkg delivery staged 16 bundle(s) from embedded live image" in boot
    keys("ctrl", "alt", "t")
    wait("desktop: workspace terminal pid=")
    time.sleep(1)
    q.call("screendump", filename=str((out / "terminal.ppm").resolve()))
    time.sleep(1)
    command("cc --memory", "24 MiB, 6144 pages OK!")
    command("cc --demo", "demo.c -> demo.orbexec")
    command("run demo.orbexec", "[app] Orbita native compiler OK")
    q.call("screendump", filename=str((out / "compiler.ppm").resolve()))
    text = ui["read_serial"](log)
    assert text.count("UEFI entry reached") == 1
    for forbidden in ["driver ahci-storage bound", "orbitafs medium=", "vfs sync wrote",
                      "package staging failed", "panic", "exit=139"]:
        assert forbidden not in text.lower(), forbidden


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("code", type=Path)
    parser.add_argument("variables", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--qemu", default="qemu-system-x86_64")
    parser.add_argument("--accel", default="tcg")
    args = parser.parse_args()
    out = args.output
    if not all(p.is_file() and "," not in str(p) for p in [args.image, args.code, args.variables]):
        parser.error("use regular input files, without commas")
    if "," in str(out):
        parser.error("invalid output path")
    out.mkdir(parents=True, exist_ok=False)
    sata, nvme = out / "sata.raw", out / "nvme.raw"
    for file in (sata, nvme):
        with file.open("xb") as f:
            f.write((file.name.encode() * 512)[:2048])
            f.seek(3 * 1024 * 1024)
            f.write(b"preserve my data")
            f.truncate(24 * 1024 * 1024)
    before = list(map(digest, (sata, nvme, args.image)))
    shutil.copyfile(args.variables, out / "vars.fd")
    log = out / "serial.log"
    qemu = [
        args.qemu, "-machine", "q35", "-accel", args.accel, "-cpu", "max", "-m", "768M", "-smp", "4",
        "-vga", "std", "-fw_cfg", "opt/ovmf/XResolution,string=1920", "-fw_cfg", "opt/ovmf/YResolution,string=1080",
        "-drive", f"if=pflash,format=raw,readonly=on,file={args.code}",
        "-drive", f"if=pflash,format=raw,file={out}/vars.fd",
        "-device", "qemu-xhci,id=xhci", "-drive", f"file={args.image},format=raw,if=none,readonly=on,id=live",
        "-device", "usb-storage,bus=xhci.0,drive=live,bootindex=1",
        "-drive", f"file={sata},format=raw,if=none,id=sata", "-device", "ich9-ahci,id=extra",
        "-device", "ide-hd,drive=sata,bus=extra.0",
        "-drive", f"file={nvme},format=raw,if=none,id=nv", "-device", "nvme,drive=nv,serial=orbita-guard",
        "-netdev", "user,id=net", "-device", "e1000,netdev=net", "-display", "none",
        "-serial", f"file:{log}", "-boot", "strict=on", "-no-reboot", "-qmp", "stdio",
    ]
    try:
        with subprocess.Popen(qemu, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
            try:
                q = ui["Qmp"](proc.stdout, proc.stdin)
                exercise(q, log, out)
                q.call("quit")
            finally:
                if proc.poll() is None:
                    proc.terminate()
    finally:
        after = list(map(digest, (sata, nvme, args.image)))
        assert before == after, "Live USB or disposable disk was modified"
        print("unchanged SHA-256 (SATA, NVMe, USB)", *after)


if __name__ == "__main__":
    main()
