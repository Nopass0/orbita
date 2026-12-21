#!/usr/bin/env python3
"""Exercise the live image, optionally across two cold boots on an isolated copy."""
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


def exercise(q, log, out, phase=0):
    def keys(*codes):
        q.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes], **{"hold-time": 60})
        time.sleep(.19)

    def wait(marker, offset=0):
        return ui["wait_for"](log, 100, lambda s: marker in s[offset:], marker)

    def command(line, expected=None):
        pos = len(ui["read_serial"](log))
        for char in line:
            keys(*{" ": ("spc",), ".": ("dot",), "-": ("minus",)}.get(char, (char,)))
        keys("ret")
        if not expected:
            time.sleep(.6)
            return pos
        result = wait("[app] exit ring3 code=", pos)[pos:]
        assert "[app] exit ring3 code=0" in result and expected in result, result[-800:]
        print(line, expected, flush=True)
        time.sleep(.7)

    boot = wait("gui timings backend=gop")
    assert "live USB (internal storage disabled; verified USB profile only)" in boot
    assert "pkg delivery staged 16 bundle(s) from embedded live image" in boot
    if phase in (1, 2, 4):
        assert "usb: persistent generation=" in boot, boot[-1500:]
    if "firmware_aps=3" in boot:
        assert "smp AP bring-up started_cpus=4" in boot
        assert "smp parallel self-test workers=3" in boot and "checksum_ok=true" in boot
        assert "gui parallel raster complete" in boot
    if phase in (1, 2):
        assert "usb: Keyboard port=" in boot and "usb: Mouse port=" in boot
    if phase == 3:
        assert "usb: enumeration complete disks=2" in boot
        assert "usb: RAM only: ambiguous USB storage" in boot
    if phase == 2:
        assert "theme=light wallpaper=lagoon cursor=42" in boot, boot[-1900:]
        assert "usb: persistent generation=0 " not in boot
    keys("ctrl", "alt", "t")
    wait("desktop: workspace terminal pid=")
    time.sleep(1)
    q.call("screendump", filename=str((out / "terminal.ppm").resolve()))
    time.sleep(1)
    if phase == 4:
        # Same port, controller, partition, contents and installation marker,
        # but a new enumeration must not inherit the old session's access.
        pos = len(ui["read_serial"](log))
        q.call("device_del", id="bootusb")
        wait("usb: detach port=1 ", pos)
        q.call("device_add", driver="usb-storage", drive="second",
               bus="xhci.0", id="replacement", port="1")
        wait("usb: Storage port=1 ", pos)
    if phase != 2:
        command("cc --memory", "24 MiB, 6144 pages OK!")
        command("cc --demo", "demo.c -> demo.orbexec")
    command("run demo.orbexec", "[app] Orbita native compiler OK")
    if phase == 4:
        wait("usb: USB save failed: no USB disk. RAM only", pos)
    if phase == 1:
        # TCG may spend several seconds on the first uncached background.
        # Drive the test from guest acknowledgements so the next keystrokes
        # cannot queue up during a repaint or hide an unsaved preference.
        for change in ("theme light", "cursor 42", "wallpaper lagoon", "usb sync"):
            wait("usb: saved generation=", command(change))
            print(change, "saved", flush=True)
    if phase == 2:
        command("usb status")
        wait("usb: Keyboard first input")
        wait("usb: ejected generation=", command("usb eject"))
        time.sleep(.3)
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
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--persistent", action="store_true",
                        help="boot a writable COPY twice with USB HID and no PS/2")
    mode.add_argument("--ambiguous", action="store_true",
                      help="attach a second identical writable USB copy, require RAM fallback")
    mode.add_argument("--replace", action="store_true",
                      help="replace the boot drive at runtime with an identical writable clone")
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
    image = args.image
    if args.persistent or args.ambiguous or args.replace:
        image = out / "stick.img"
        shutil.copyfile(args.image, image)
    shutil.copyfile(args.variables, out / "vars.fd")
    log = out / "serial.log"
    qemu = [
        args.qemu, "-machine", "q35,i8042=off" if args.persistent else "q35", "-accel", args.accel, "-cpu", "max", "-m", "768M", "-smp", "4",
        "-vga", "std", "-fw_cfg", "opt/ovmf/XResolution,string=1920", "-fw_cfg", "opt/ovmf/YResolution,string=1080",
        "-drive", f"if=pflash,format=raw,readonly=on,file={args.code}",
        "-drive", f"if=pflash,format=raw,file={out}/vars.fd",
        "-device", "qemu-xhci,id=xhci", "-drive", f"file={image},format=raw,if=none,readonly={'on' if image == args.image else 'off'},id=live",
        "-device", "usb-storage,id=bootusb,bus=xhci.0,drive=live,port=1,bootindex=1",
        "-drive", f"file={sata},format=raw,if=none,id=sata", "-device", "ich9-ahci,id=extra",
        "-device", "ide-hd,drive=sata,bus=extra.0",
        "-drive", f"file={nvme},format=raw,if=none,id=nv", "-device", "nvme,drive=nv,serial=orbita-guard",
        "-netdev", "user,id=net", "-device", "e1000,netdev=net", "-display", "none",
        "-serial", f"file:{log}", "-boot", "strict=on", "-no-reboot", "-qmp", "stdio",
    ]
    if args.persistent:
        qemu.extend(["-device", "usb-kbd,bus=xhci.0,port=2", "-device", "usb-mouse,bus=xhci.0,port=3"])
    if args.ambiguous or args.replace:
        clone = out / "second.img"
        shutil.copyfile(args.image, clone)
        qemu.extend(["-drive", f"file={clone},format=raw,if=none,id=second"])
        if args.ambiguous:
            qemu.extend(["-device", "usb-storage,bus=xhci.0,drive=second,port=4"])

    def boot(phase):
        current = out if phase != 2 else out / "restart"
        if phase == 2:
            current.mkdir()
            shutil.copyfile(args.variables, out / "vars.fd")
            qemu[qemu.index(f"file:{log}")] = f"file:{current}/serial.log"
        with subprocess.Popen(qemu, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
            try:
                q = ui["Qmp"](proc.stdout, proc.stdin)
                exercise(q, current / "serial.log", current, phase)
                q.call("quit")
                proc.wait(timeout=90)
            finally:
                if proc.poll() is None:
                    proc.terminate()
    try:
        boot(1 if args.persistent else 3 if args.ambiguous else 4 if args.replace else 0)
        if args.persistent:
            assert digest(image) != before[2]
            # The prepared FAT volume has one contiguous ORBITA.DAT entry.
            # Compare the entire device except the writable banks (including
            # the marker, FAT copies, EFI, GPT and the unused trailing sector).
            layout = runpy.run_path(str(Path(__file__).with_name("make-live-usb.py")))
            data = (layout["ESP_START"] + layout["DATA"]) * 512
            with args.image.open("rb") as source, image.open("rb") as stick:
                source.seek(data + 96)
                record = source.read(32)
                assert record[:11] == b"ORBITA  DAT"
                cluster = int.from_bytes(record[20:22],"little") << 16 | int.from_bytes(record[26:28],"little")
                first = data + (cluster - 2) * 512
                last = first + int.from_bytes(record[28:32],"little") - 512
                source.seek(0)
                assert source.read(first + 512) == stick.read(first + 512)
                source.seek(last)
                stick.seek(last)
                assert source.read() == stick.read()
            boot(2)
            print("USB profile and compiled program restored after cold restart")
    finally:
        after = list(map(digest, (sata, nvme, args.image)))
        assert before == after, "Live USB or disposable disk was modified"
        if args.ambiguous or args.replace:
            assert digest(image) == digest(clone) == before[2]
            print("Both writable USB clones unchanged, RAM fallback confirmed")
        print("unchanged SHA-256 (SATA, NVMe, USB)", *after)


if __name__ == "__main__":
    main()
