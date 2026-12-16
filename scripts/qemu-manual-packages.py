#!/usr/bin/env python3
"""Install, restart without delivery media, run, remove, and restart again."""

import argparse
from hashlib import sha256
from pathlib import Path
import runpy
import shutil
import subprocess
import time

gui = runpy.run_path(str(Path(__file__).with_name("gui-smoke.py")))
Qmp = gui["Qmp"]
NAME = "terminal-session-probe"
APP_OK = "terminal session probe: split UTF-8, bounded scrollback and CR updates verified"
APP_CONTROL_OK = "terminal session probe: fragmented CSI and OSC skipped in preview"
APP_EXIT = f"app {NAME} exited with code 0"


def run_boot(args, boot, disk, guest_action=None):
    folder = args.output / f"boot-{boot}"
    folder.mkdir()
    serial = folder / "serial.log"
    vars_copy = folder / "vars.fd"
    shutil.copyfile(args.vars, vars_copy)
    qemu = [str(args.qemu)]
    if args.qemu_data:
        qemu += ["-L", str(args.qemu_data)]
    qemu += [
        "-machine", "q35", "-cpu", "qemu64", "-m", "512M", "-smp", "4",
        "-drive", f"file={disk},format=raw,if=none,id=orbitadisk",
        "-device", "ich9-ahci,id=orbita_ahci",
        "-device", "ide-hd,drive=orbitadisk,bus=orbita_ahci.0",
    ]
    if boot == 1:
        delivery_copy = folder / "delivery.img"
        shutil.copyfile(args.pkg, delivery_copy)
        qemu += [
            "-drive", f"file={delivery_copy},format=raw,if=none,id=orbitapkg",
            "-device", "ide-hd,drive=orbitapkg,bus=orbita_ahci.1",
        ]
    qemu += [
        "-drive", f"if=pflash,format=raw,readonly=on,file={args.code}",
        "-drive", f"if=pflash,format=raw,file={vars_copy}",
        "-drive", f"format=raw,file=fat:rw:{args.esp}",
        "-display", "none", "-serial", f"file:{serial}", "-no-reboot",
        "-qmp", "stdio",
    ]
    with subprocess.Popen(qemu, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as vm:
        try:
            qmp = Qmp(vm.stdout, vm.stdin)

            def send(*names, hold=110):
                qmp.call("send-key", keys=[{"type": "qcode", "data": name} for name in names],
                         **{"hold-time": hold})

            def frame():
                gui["wait_for_gui_cycles"](serial, count=1)

            def command(line):
                special = {
                    "$": ("shift", "4"), "?": ("shift", "slash"),
                    " ": ("spc",), "-": ("minus",), "/": ("slash",), ">": ("shift", "dot"),
                    ".": ("dot",),
                }
                for char in line:
                    send(*special.get(char, (char,)), hold=155)
                    time.sleep(.44)
                frame()
                send("ret")
                frame()

            gui["wait_ready"](serial, "software", 90)
            send("ctrl", "alt", "t")
            frame()
            frame()
            if guest_action is not None:
                guest_action(command, serial)
            elif boot == 1:
                command(f"pkg install {NAME}")
            elif boot == 2:
                command(f"run {NAME}")
                log = serial.read_text(errors="replace")
                expected = tuple(f"[app] {marker}" for marker in (APP_OK, APP_CONTROL_OK))
                markers = (*expected, f"Orbita OS: {APP_EXIT}")
                lines = log.splitlines()
                assert all(lines.count(marker) == 1 for marker in markers), "cold launch lacked exact native markers"
                offsets = [lines.index(marker) for marker in markers]
                assert offsets == sorted(offsets), "unexpected native marker order"
                prior_sync = gui["disk_sync_count"](serial)
                command(f"pkg remove {NAME}")
                command("echo $? > /home/del")
                gui["wait_for_disk_sync"](serial, prior_sync)
            else:
                prior_sync = gui["disk_sync_count"](serial)
                command(f"run {NAME}")
                command("echo $? > /home/last")
                gui["wait_for_disk_sync"](serial, prior_sync)
                log = serial.read_text(errors="replace")
                reported = any(marker in log for marker in (APP_OK, APP_CONTROL_OK, APP_EXIT))
                assert not reported, "removed package still executed"
            qmp.call("screendump", filename=str((folder / "terminal.ppm").resolve()))
            qmp.call("quit")
            assert vm.wait(timeout=10) == 0
        finally:
            if vm.poll() is None:
                vm.kill()
                vm.wait(timeout=10)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("qemu", "esp", "pkg", "code", "vars", "verifier", "output"):
        parser.add_argument(f"--{name}", required=True, type=Path)
    parser.add_argument("--qemu-data", type=Path)
    args = parser.parse_args()
    args.output.mkdir()
    disk = args.output / "disposable-system.img"
    protected = (args.pkg, args.code, args.vars, args.esp / "EFI/BOOT/BOOTX64.EFI")
    before = [sha256(path.read_bytes()).hexdigest() for path in protected]
    subprocess.run([args.verifier, "seed", disk], check=True)
    for boot, verification in enumerate(("installed", "removed", "reboot"), 1):
        run_boot(args, boot, disk)
        subprocess.run([args.verifier, f"verify-manual-{verification}", disk], check=True)
    assert before == [sha256(path.read_bytes()).hexdigest() for path in protected]
    print("ORB_MANUAL_THREE_COLD_BOOTS_PASS")


if __name__ == "__main__":
    main()
