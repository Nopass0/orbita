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


def run_boot(args, boot, disk):
    name = "hello" if args.default_hello else NAME
    app_ok = "hello from a native rust app on orbita" if args.default_hello else APP_OK
    app_control_ok = "signed filesystem count smoke passed" if args.default_hello else APP_CONTROL_OK
    app_exit = f"app {name} exited with code 0"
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
        "-display", "none", "-nic", "none", "-serial", f"file:{serial}", "-no-reboot",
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
            if boot == 1:
                command(f"pkg install {name}")
            elif boot == 2:
                command(f"run {name}")
                log = serial.read_text(errors="replace")
                expected = tuple(f"[app] {marker}" for marker in (app_ok, app_control_ok))
                markers = (*expected, f"Orbita OS: {app_exit}")
                lines = log.splitlines()
                assert all(lines.count(marker) == 1 for marker in markers), "cold launch lacked exact native markers"
                offsets = [lines.index(marker) for marker in markers]
                assert offsets == sorted(offsets), "unexpected native marker order"
                prior_sync = gui["disk_sync_count"](serial)
                command(f"pkg remove {name}")
                command("echo $? > /home/del")
                gui["wait_for_disk_sync"](serial, prior_sync)
            else:
                prior_sync = gui["disk_sync_count"](serial)
                command(f"run {name}")
                command("echo $? > /home/last")
                gui["wait_for_disk_sync"](serial, prior_sync)
                log = serial.read_text(errors="replace")
                reported = any(marker in log for marker in (app_ok, app_control_ok, app_exit))
                assert not reported, "removed package still executed"
            qmp.call("screendump", filename=str((folder / "terminal.ppm").resolve()))
            qmp.call("quit")
            assert vm.wait(timeout=10) == 0
        finally:
            if vm.poll() is None:
                vm.kill()
                vm.wait(timeout=10)

    if boot == 1:
        assert sha256(delivery_copy.read_bytes()).digest() == sha256(args.pkg.read_bytes()).digest(), "delivery copy changed"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("qemu", "esp", "pkg", "code", "vars", "verifier", "output"):
        parser.add_argument(f"--{name}", required=True, type=Path)
    parser.add_argument("--qemu-data", type=Path)
    parser.add_argument("--default-hello", action="store_true",
                        help="use the default pack-all hello fixture with its own exact markers")
    args = parser.parse_args()
    args.output.mkdir()
    disk = args.output / "disposable-system.img"
    protected = (args.pkg, args.code, args.vars, args.esp / "EFI/BOOT/BOOTX64.EFI")
    before = [sha256(path.read_bytes()).hexdigest() for path in protected]
    subprocess.run([args.verifier, "seed", disk], check=True)
    for boot, verification in enumerate(("installed", "removed", "reboot"), 1):
        run_boot(args, boot, disk)
        prefix = "verify-manual-hello" if args.default_hello else "verify-manual"
        subprocess.run([args.verifier, f"{prefix}-{verification}", disk], check=True)
    assert before == [sha256(path.read_bytes()).hexdigest() for path in protected]
    print("ORB_MANUAL_HELLO_THREE_COLD_BOOTS_PASS" if args.default_hello else "ORB_MANUAL_THREE_COLD_BOOTS_PASS")


if __name__ == "__main__":
    main()
