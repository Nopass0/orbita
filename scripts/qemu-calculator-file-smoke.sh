#!/usr/bin/env bash
# Verify native calculator file input against four isolated QEMU boots.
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
    local mode="$1" expected="$2" status="$3" d="$out/$1"
    mkdir -p "$d/esp/EFI/BOOT"
    cp "$efi" "$d/esp/EFI/BOOT/BOOTX64.EFI"
    cp "$packages" "$d/pkg.img"
    cp "$vars" "$d/vars.fd"
    printf 'fs0:\\EFI\\BOOT\\BOOTX64.EFI\n' >"$d/esp/startup.nsh"
    "$verifier" seed "$mode" "$d/disk.img"
    # Boot autorun deliberately precedes disk-to-VFS import. Invoke the
    # normal terminal command afterwards so it sees the seeded input.
    timeout --kill-after=5s 110s python3 - "$here" "$d" "$expected" "$status"         "${qemu[@]}" -machine q35 -accel tcg -cpu qemu64 -m 512 -smp 2 \
        -drive "file=$d/disk.img,format=raw,if=none,id=disk" -device ich9-ahci,id=orbita_ahci \
        -device ide-hd,drive=disk,bus=orbita_ahci.0 \
        -drive "file=$d/pkg.img,format=raw,if=none,id=pkg" -device ide-hd,drive=pkg,bus=orbita_ahci.1 \
        -drive "if=pflash,format=raw,readonly=on,file=$code" -drive "if=pflash,format=raw,file=$d/vars.fd" \
        -drive "format=raw,file=fat:rw:$d/esp" -display none -monitor none -net none -no-reboot \
        -serial "file:$d/serial.log" -qmp stdio <<'PYTHON'
from pathlib import Path
import runpy
import subprocess
import sys
import time

here, out = map(Path, sys.argv[1:3])
expected, status = sys.argv[3:5]
serial = out / "serial.log"
gui = runpy.run_path(str(here / "gui-smoke.py"))
with (out / "qemu.log").open("wb") as errors:
    proc = subprocess.Popen(sys.argv[5:], stdin=subprocess.PIPE,
                            stdout=subprocess.PIPE, stderr=errors)
    try:
        qmp = gui["Qmp"](proc.stdout, proc.stdin)
        gui["wait_ready"](serial, "software", 60)

        def key(*names):
            qmp.call("send-key", keys=[{"type": "qcode", "data": n} for n in names],
                     **{"hold-time": 120})

        def command(line):
            gui["wait_for_gui_cycles"](serial)
            for ch in line:
                key("spc" if ch == " " else ch)
                time.sleep(.30)
            gui["wait_for_gui_cycles"](serial, count=1)
            key("ret")

        time.sleep(1.6)
        key("ctrl", "alt", "t")
        command("pkg install calculator")
        gui["wait_for_gui_cycles"](serial)
        command("run calculator")
        deadline = time.monotonic() + 15
        end = f"Orbita OS: app calculator exited with code {status}"
        while time.monotonic() < deadline:
            lines = serial.read_text(errors="replace").splitlines()
            if end in lines:
                break
            time.sleep(.2)
        markers = ["Orbita OS: gui first frame (software)",
                   f"[app] calculator: {expected}", end]
        if not all(lines.count(x) == 1 for x in markers):
            qmp.call("screendump", filename=str(out / "failed-terminal.ppm"))
            raise AssertionError(lines[-80:])
        assert list(map(lines.index, markers)) == sorted(map(lines.index, markers)), lines[-80:]
        assert not any("PANIC:" in x for x in lines), lines[-80:]
        qmp.call("quit")
        assert proc.wait(timeout=8) == 0
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=5)
PYTHON
    "$verifier" verify "$mode" "$d/disk.img"
    printf '%s: calculator exit %s; input bytes unchanged\n' "$mode" "$status"
)
run plain 0.3 0
run bom-crlf 0.3 0
run too-long 'expression must fit in 128 bytes' 2
run mid-bom 'unsupported input' 2
sha256sum -c "$out/sources.sha"
