#!/usr/bin/env python3
"""Verify Orbita keyboard layout persistence using only disposable QEMU disks."""

import argparse
from hashlib import sha256
from pathlib import Path
import runpy
import shutil
import subprocess
import time

gui = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def wait_line(serial, marker, timeout=40):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        log = serial.read_text(errors="replace") if serial.exists() else ""
        assert not any(tag in log for tag in ("PANIC:", "Orbita OS panic", "Exception Type"))
        if marker in log.splitlines():
            return
        time.sleep(.20)
    raise TimeoutError(f"missing guest marker: {marker}")


def test_boot(args, phase, disk, esp):
    out = args.output / phase
    out.mkdir()
    serial, variables = out / "serial.log", out / "vars.fd"
    shutil.copyfile(args.vars, variables)
    qemu = [str(args.qemu)]
    if args.qemu_data:
        qemu += ["-L", str(args.qemu_data)]
    qemu += [
        "-machine", "q35", "-accel", "tcg", "-cpu", "qemu64", "-m", "768M", "-smp", "2",
        "-display", "none", "-nic", "none", "-no-reboot", "-qmp", "stdio",
        "-drive", f"if=pflash,format=raw,readonly=on,file={args.code}",
        "-drive", f"if=pflash,format=raw,file={variables}",
        "-serial", f"file:{serial}",
        "-device", "virtio-tablet-pci",
        "-fw_cfg", "opt/ovmf/XResolution,string=1920",
        "-fw_cfg", "opt/ovmf/YResolution,string=1080",
    ]
    if phase == "live":
        protected = (disk, out / "sentinel-nvme.img", args.live)
        with protected[1].open("xb") as image:
            image.write(b"Orbita NVMe guard")
            image.truncate(16 * 1024 * 1024)
        before = list(map(digest, protected))
        qemu += [
            "-device", "qemu-xhci,id=usb",
            "-drive", f"file={args.live},format=raw,if=none,readonly=on,id=live",
            "-device", "usb-storage,bus=usb.0,drive=live,bootindex=1",
            "-drive", f"file={disk},format=raw,if=none,id=sata",
            "-device", "ide-hd,drive=sata,bus=ide.0",
            "-drive", f"file={protected[1]},format=raw,if=none,id=nv",
            "-device", "nvme,drive=nv,serial=orbita-layout-guard", "-boot", "strict=on",
        ]
    else:
        qemu += [
            "-drive", f"file={disk},format=raw,if=none,id=sata",
            "-device", "ich9-ahci,id=orbita_ahci",
            "-device", "ide-hd,drive=sata,bus=orbita_ahci.0",
            "-drive", f"format=raw,file=fat:rw:{esp}",
        ]
    with subprocess.Popen(qemu, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as vm:
        try:
            qmp = gui["Qmp"](vm.stdout, vm.stdin)

            def tick():
                gui["wait_for_gui_cycles"](serial, count=1)

            def send(*names, hold=155):
                qmp.call("send-key", keys=[{"type": "qcode", "data": name} for name in names],
                         **{"hold-time": hold})

            def click(x, y):
                qmp.call("input-send-event", events=[
                    {"type": "abs", "data": {"axis": axis, "value": round(pos * 32767 / size)}}
                    for axis, pos, size in (("x", x, 1920), ("y", y, 1080))
                ])
                tick()
                qmp.call("input-send-event", events=[
                    {"type": "btn", "data": {"button": "left", "down": True}},
                ])
                tick()
                qmp.call("input-send-event", events=[
                    {"type": "btn", "data": {"button": "left", "down": False}},
                ])
                tick()

            def shot(name):
                path = out / (name + ".ppm")
                qmp.call("screendump", filename=str(path))
                assert gui["read_ppm"](path)[:2] == (1920, 1080)

            gui["wait_ready"](serial, "software", 90)
            marker = "RU source=disk" if phase == "restore" else "EN source=default"
            wait_line(serial, "Orbita OS: keyboard layout startup=" + marker)
            if phase == "store":
                shot("desktop")
                click(1692, 20)
                click(1750, 104)   # Русская (ЙЦУКЕН), the second row.
                wait_line(serial, "Orbita OS: keyboard layout saved=RU")
                shot("russian-selected")
            elif phase == "restore":
                shot("russian-restored")
                send("ctrl", "alt", "t")
                tick()
                send("f")           # Physical F must be Cyrillic а immediately after reboot.
                tick()
                send("alt", "shift")
                wait_line(serial, "Orbita OS: keyboard layout active=EN")
                send("home")
                tick()
                gui["type_console_text"]("echo ", send)
                tick()
                send("end")
                tick()
                gui["type_console_text"](" > /home/kbd.txt", send)
                tick()
                previous = gui["disk_sync_count"](serial)
                send("ret")
                gui["wait_for_disk_sync"](serial, previous)
                wait_line(serial, "Orbita OS: keyboard layout saved=EN")
            elif phase == "live":
                wait_line(serial, "Orbita OS: live USB (RAM-only; storage drivers disabled, changes are not saved)")
                send("alt", "shift")
                wait_line(serial, "Orbita OS: keyboard layout active=RU")
                tick()
                tick()
            else:
                tick()
            log = serial.read_text(errors="replace")
            if phase in ("live", "invalid"):
                assert "keyboard layout saved=" not in log
            qmp.call("quit")
            assert vm.wait(timeout=10) == 0
        finally:
            if vm.poll() is None:
                vm.kill()
                vm.wait(timeout=10)
    if phase == "live":
        assert before == list(map(digest, protected)), "Live changed an internal disk or USB"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("qemu", "efi", "live", "code", "vars", "verifier", "output"):
        parser.add_argument(f"--{name}", required=True, type=Path)
    parser.add_argument("--qemu-data", type=Path)
    args = parser.parse_args()
    args.output = args.output.resolve()
    args.output.mkdir()
    disk, esp = args.output / "test-disk.img", args.output / "esp"
    (esp / "EFI/BOOT").mkdir(parents=True)
    shutil.copyfile(args.efi, esp / "EFI/BOOT/BOOTX64.EFI")
    (esp / "startup.nsh").write_text("fs0:\\EFI\\BOOT\\BOOTX64.EFI\n", encoding="ascii")
    protected = (args.efi, args.live, args.code, args.vars)
    before = list(map(digest, protected))

    def verify(mode):
        subprocess.run([args.verifier, mode, disk], check=True)

    verify("seed")
    test_boot(args, "store", disk, esp)
    verify("verify-stored-layout-ru")
    # Supply an actual disk with RU saved to Live; it must ignore and not modify it.
    live_disk = args.output / "live-sata-guard.img"
    shutil.copyfile(disk, live_disk)
    test_boot(args, "restore", disk, esp)
    verify("verify-restored-layout-text")
    verify("seed-invalid-layout")
    test_boot(args, "invalid", disk, esp)
    verify("verify-invalid-layout")
    test_boot(args, "live", live_disk, esp)
    assert before == list(map(digest, protected)), "host source changed"
    print("Verified exact layout bytes, Cyrillic input after cold restart, invalid fallback, and Live no-write")


if __name__ == "__main__":
    main()
