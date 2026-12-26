#!/usr/bin/env bash
# Exercise the real read-descriptor ABI with a separate test-only package.
set -euo pipefail
if [[ $# != 5 ]]; then
    echo "Usage: bash scripts/qemu-layout-read.sh EFI PACKAGE_IMG OVMF_CODE OVMF_VARS NEW_OUTPUT" >&2
    exit 2
fi
efi="$(realpath "$1")"; packages="$(realpath "$2")"
code="$(realpath "$3")"; vars="$(realpath "$4")"
repo="$(cd "$(dirname "$0")/.." && pwd)"
verifier="$repo/target/release/examples/gui_workflow_disk"
[[ -x "$verifier" ]] || { echo 'Build the gui_workflow_disk example first' >&2; exit 2; }
mkdir "$5"; out="$(realpath "$5")"
mkdir -p "$out/esp/EFI/BOOT"
cp "$efi" "$out/esp/EFI/BOOT/BOOTX64.EFI"
cp "$packages" "$out/pkgs.img"
cp "$vars" "$out/vars.fd"
case "${ORBITA_LAYOUT_CANDIDATE:-off}" in
    off) "$verifier" seed-layout-read "$out/disk.img" ;;
    present|ignored) "$verifier" seed-layout-candidate "$out/disk.img" ;;
    malformed|oversize|reserved)
        "$verifier" "seed-layout-candidate-${ORBITA_LAYOUT_CANDIDATE}" "$out/disk.img" ;;
    missing) "$verifier" seed-layout-read "$out/disk.img" ;;
    *) echo 'Unknown ORBITA_LAYOUT_CANDIDATE profile' >&2; exit 2 ;;
esac
sha256sum "$efi" "$packages" "$code" "$vars" > "$out/sources.sha"
qemu=("${QEMU_BIN:-qemu-system-x86_64}")
if [[ -n "${QEMU_DATA:-}" ]]; then qemu+=(-L "$QEMU_DATA"); fi
timeout 240 python3 - "$repo" "$out" "${qemu[@]}" -machine q35 -cpu qemu64 -m 512 -smp 2 \
    -drive "file=$out/disk.img,format=raw,if=none,id=orbitadisk" -device ich9-ahci,id=orbita_ahci \
    -device ide-hd,drive=orbitadisk,bus=orbita_ahci.0 \
    -drive "file=$out/pkgs.img,format=raw,if=none,id=orbitapkg" -device ide-hd,drive=orbitapkg,bus=orbita_ahci.1 \
    -drive "if=pflash,format=raw,readonly=on,file=$code" \
    -drive "if=pflash,format=raw,file=$out/vars.fd" -drive "format=raw,file=fat:rw:$out/esp" \
    -display none -monitor none -serial "file:$out/serial.log" -net none -no-reboot -qmp stdio <<'PY'
from os import environ
from pathlib import Path
import runpy
import subprocess
from sys import argv
import time

repo, out = map(Path, argv[1:3])
serial = out / "serial.log"
gui = runpy.run_path(str(repo / "scripts/gui-smoke.py"))
with (out / "qemu.log").open("wb") as errors:
    vm = subprocess.Popen(argv[3:], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=errors)
    try:
        qmp = gui["Qmp"](vm.stdout, vm.stdin)

        def send(*names):
            keys = [{"type": "qcode", "data": name} for name in names]
            qmp.call("send-key", keys=keys, **{"hold-time": 155})

        def frame():
            gui["wait_for_gui_cycles"](serial, count=1)

        def command(line):
            names = {" ": "spc", "-": "minus"}
            for char in line:
                send(names.get(char, char))
                time.sleep(.44)
            frame()
            send("ret")
            frame()

        gui["wait_ready"](serial, "software", 90)
        send("ctrl", "alt", "t")
        frame()
        frame()
        command("pkg install layout-read-probe")
        command("run layout-read-probe")
        log = serial.read_text(errors="replace")
        markers = (
            "gui first frame (software)",
            "[app] layout read SDK: closed-file mapping, oversize, malformed and missing verified",
            "[app] layout registry SDK: reorder, duplicate guard and fallback verified",
            "app layout-read-probe exited with code 0",
        )
        assert all(log.count(marker) == 1 for marker in markers), log[-6500:]
        assert [log.index(marker) for marker in markers] == sorted(log.index(marker) for marker in markers)
        mode = environ.get("ORBITA_LAYOUT_CANDIDATE", "off")
        lines = log.splitlines()
        candidate = [line for line in lines if line.startswith("Orbita OS: keyboard candidate:")]
        expected = {
            "off": [],
            "ignored": [],
            "present": ["Orbita OS: keyboard candidate: validated fr-demo (not applied)"],
            "missing": ["Orbita OS: keyboard candidate: unavailable"],
            "malformed": ["Orbita OS: keyboard candidate: rejected"],
            "oversize": ["Orbita OS: keyboard candidate: unavailable"],
            "reserved": ["Orbita OS: keyboard candidate: rejected"],
        }
        assert candidate == expected[mode], candidate
        assert lines.count("Orbita OS: keyboard layout startup=EN source=default") == 1
        assert "autorun3 layout-read-probe" not in log, log[-6500:]
        assert not any(fault in log.split(markers[0], 1)[1] for fault in ("PANIC:", "Orbita OS FAULT:"))
        qmp.call("quit")
        assert vm.wait(timeout=10) == 0
    finally:
        if vm.poll() is None:
            vm.kill()
            vm.wait(timeout=10)
print("Orbita: bounded keyboard layout reads verified after manual package launch")
PY
sha256sum -c "$out/sources.sha"
