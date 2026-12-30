#!/usr/bin/env bash
# Verify calculator argv and file fallback using real Orbita terminal input.
set -euo pipefail
[[ $# == 5 ]] || { echo "Usage: $0 EFI PACKAGES OVMF_CODE OVMF_VARS NEW_OUTPUT" >&2; exit 2; }
efi=$(realpath "$1"); packages=$(realpath "$2"); code=$(realpath "$3"); vars=$(realpath "$4")
mkdir "$5"; out=$(realpath "$5")
here=$(cd "$(dirname "$0")" && pwd)
verifier="${ORBITA_CALC_DISK_VERIFIER:-$here/../target/release/examples/calculator_input_disk}"
[[ -x "$verifier" ]]
sha256sum "$efi" "$packages" "$code" "$vars" >"$out/sources.sha"
qemu=("${QEMU_BIN:-qemu-system-x86_64}")
if [[ -n "${QEMU_DATA:-}" ]]; then qemu+=(-L "$QEMU_DATA"); fi
run() (
    local mode="$1" d="$out/$1"
    mkdir -p "$d/esp/EFI/BOOT"
    cp "$efi" "$d/esp/EFI/BOOT/BOOTX64.EFI"
    cp "$packages" "$d/pkg.img"
    cp "$vars" "$d/vars.fd"
    printf 'fs0:\\EFI\\BOOT\\BOOTX64.EFI\n' >"$d/esp/startup.nsh"
    "$verifier" seed "$mode" "$d/disk.img"
    # Boot autorun deliberately precedes disk-to-VFS import. Invoke the
    # normal terminal command afterwards so it sees the seeded input.
    timeout --kill-after=5s 220s python3 - "$here" "$d" "$mode" "${qemu[@]}" -machine q35 -accel tcg -cpu qemu64 -m 512 -smp 2 \
        -drive "file=$d/disk.img,format=raw,if=none,id=disk" -device ich9-ahci,id=orbita_ahci \
        -device ide-hd,drive=disk,bus=orbita_ahci.0 \
        -drive "file=$d/pkg.img,format=raw,if=none,id=pkg" -device ide-hd,drive=pkg,bus=orbita_ahci.1 \
        -drive "if=pflash,format=raw,readonly=on,file=$code" -drive "if=pflash,format=raw,file=$d/vars.fd" \
        -drive "format=raw,file=fat:rw:$d/esp" -fw_cfg opt/ovmf/XResolution,string=1920 -fw_cfg opt/ovmf/YResolution,string=1080 -display none -monitor none -nic none -no-reboot \
        -serial "file:$d/serial.log" -qmp stdio <<'PYTHON'
from pathlib import Path
import runpy
import subprocess
import sys
import time

here, out = map(Path, sys.argv[1:3])
mode = sys.argv[3]
serial = out / "serial.log"
gui = runpy.run_path(str(here / "gui-smoke.py"))
with (out / "qemu.log").open("wb") as errors:
    proc = subprocess.Popen(sys.argv[4:], stdin=subprocess.PIPE,
                            stdout=subprocess.PIPE, stderr=errors)
    try:
        qmp = gui["Qmp"](proc.stdout, proc.stdin)
        gui["wait_ready"](serial, "software", 60)

        def key(*names):
            qmp.call("send-key", keys=[{"type": "qcode", "data": n} for n in names],
                     **{"hold-time": 120})

        def lines():
            result = serial.read_text(errors="replace").splitlines()
            assert not any("PANIC:" in x or "Exception Type" in x for x in result)
            return result

        def command(line):
            gui["wait_for_gui_cycles"](serial, count=1)
            special = {" ": ("spc",), '"': ("shift", "apostrophe"),
                       "(": ("shift", "9"), ")": ("shift", "0"), "+": ("shift", "equal"),
                       "*": ("shift", "8"), "-": ("minus",), "/": ("slash",),
                       ",": ("comma",), ".": ("dot",), ":": ("shift", "semicolon")}
            for char in line:
                key(*special.get(char, (char,)))
                time.sleep(.23)
            key("ret")

        time.sleep(1.6)
        key("ctrl", "alt", "t")
        command("pkg install calculator")
        usage = 'calculator usage: run calculator "expression" or run calculator --help'
        cases = [
            ("run calculator --help", usage, 0),
            ("run calculator --help 2", "calculator: unsupported input", 2),
            ('run calculator "-(3 + 4) * 2"', "calculator: -14", 0),
            ('run calculator "deg:sin(30)+sqrt(9)"', "calculator: 3.5", 0),
            ("run calculator 1/0", "calculator: division by zero", 1),
            ("run calculator 1 2", "calculator: unsupported input", 2),
            ('run calculator ""', "calculator: expected a number", 1),
            ("run calculator", "calculator: 0.3", 0),
        ] if mode == "bom-crlf" else [
            ("run calculator -h", usage, 0),
            ('run calculator "0,1 + 0.2"', "calculator: 0.3", 0),
            ("run calculator", "calculator view smoke: reflow, verified hit and exact 0.3", 0),
        ] if mode == "absent" else [
            ('run calculator --file "/home/user/total price.txt"', "calculator: 42", 0),
            ("run calculator --file /home/user/missing.txt", "calculator: cannot read the input file", 2),
            ("run calculator --file", "calculator: unsupported input", 2),
            ("run calculator", "calculator: 0.3", 0),
        ] if mode == "explicit-file" else [
            ('cd "/home/user/sales desk"', None, None),
            ('run calculator --file "total price.txt"', "calculator: 42", 0),
            ("run calculator --file missing.txt", "calculator: cannot read the input file", 2),
            ("cd /home/user", None, None),
            ('run calculator --file "total price.txt"', "calculator: 16", 0),
            ("run calculator", "calculator: 0.3", 0),
        ] if mode == "relative-file" else [
            ("run calculator", "calculator: 1", 0) if mode == "at-limit" else
            ("run calculator", "calculator: expression must fit in 128 bytes", 2),
            ("run calculator 2+3", "calculator: 5", 0),
        ]
        for invocation, expected, status in cases:
            start = len(lines())
            command(invocation)
            if expected is None:
                # The following package result proves the working directory:
                # both folders contain the same literal name with different bytes.
                continue
            answer = f"[app] {expected}"
            ended = f"Orbita OS: app calculator exited with code {status}"
            deadline = time.monotonic() + 18
            while ended not in (new := lines()[start:]) and time.monotonic() < deadline:
                time.sleep(.2)
            if new.count(answer) != 1 or new.count(ended) != 1:
                qmp.call("screendump", filename=str(out / "failed-terminal.ppm"))
                raise AssertionError(new)
            assert new.index(answer) < new.index(ended), new
            assert new.count(f"[app] {usage}") == (1 if expected == usage else 0), new
            print(f"{invocation!r}: {expected}; exit {status}", flush=True)
        qmp.call("screendump", filename=str(out / "terminal.ppm"))
        qmp.call("quit")
        assert proc.wait(timeout=8) == 0
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=5)
PYTHON
    "$verifier" verify "$mode" "$d/disk.img"
    cmp "$efi" "$d/esp/EFI/BOOT/BOOTX64.EFI"
    cmp "$packages" "$d/pkg.img"
)
run bom-crlf
run absent
run at-limit
run too-long
run explicit-file
run relative-file
sha256sum -c "$out/sources.sha"
echo ORB_CALCULATOR_ARGV_PASS
