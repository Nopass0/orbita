#!/usr/bin/env bash
# Read-only boot probe. QEMU writes only its disposable copy of the fixture disk.
set -euo pipefail
if [[ $# != 5 ]]; then
    echo "Usage: bash scripts/qemu-installed-layout-check.sh PROBE_EFI DEFAULT_EFI OVMF_CODE OVMF_VARS NEW_OUTPUT" >&2
    exit 2
fi
probe="$(realpath "$1")"; default="$(realpath "$2")"
code="$(realpath "$3")"; vars="$(realpath "$4")"
mkdir "$5"; out="$(realpath "$5")"
repo="$(cd "$(dirname "$0")/.." && pwd)"
disk_tool="$repo/target/release/examples/gui_workflow_disk"
[[ -x "$disk_tool" ]] || { echo "Build gui_workflow_disk first." >&2; exit 2; }
sha256sum "$probe" "$default" "$code" "$vars" > "$out/inputs.sha"
qemu=("${QEMU_BIN:-qemu-system-x86_64}")
if [[ -n "${QEMU_DATA:-}" ]]; then qemu+=(-L "$QEMU_DATA"); fi
pid=""
stop_guest() {
    if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; pid=""; fi
}
trap stop_guest EXIT
function run_profile() {
    local name="$1" efi="$2" fixture="$3" expected="$4" layout="$5"
    local path="$out/$name" booted=0
    mkdir -p "$path/esp/EFI/BOOT"
    cp "$efi" "$path/esp/EFI/BOOT/BOOTX64.EFI"
    cp "$vars" "$path/vars.fd"
    "$disk_tool" "$fixture" "$path/disk.img"
    "${qemu[@]}" -machine q35 -cpu qemu64 -smp 2 -m 512 \
      -drive "file=$path/disk.img,format=raw,if=none,id=orbitadisk" -device ich9-ahci,id=orbita_ahci \
      -device ide-hd,drive=orbitadisk,bus=orbita_ahci.0 \
      -drive "if=pflash,format=raw,readonly=on,file=$code" \
      -drive "if=pflash,format=raw,file=$path/vars.fd" -drive "format=raw,file=fat:rw:$path/esp" \
      -display none -monitor none -serial "file:$path/serial.log" -net none -no-reboot > "$path/qemu.log" 2>&1 &
    pid=$!
    for _ in {1..160}; do
        kill -0 "$pid" 2>/dev/null || break
        if grep -Fq 'gui first frame (software)' "$path/serial.log" 2>/dev/null; then
            booted=1
            break
        fi
        sleep .5
    done
    stop_guest
    [[ "$booted" == 1 ]] || { tail -50 "$path/serial.log" >&2; return 1; }
    ! grep -Eq 'PANIC:|Orbita OS panic|Exception Type' "$path/serial.log" || return 1
    grep -Fq "$layout" "$path/serial.log"
    if [[ -n "$expected" ]]; then
        [[ "$(grep -Fc "$expected" "$path/serial.log")" == 1 ]]
        if [[ "$name" != valid ]]; then ! grep -Fq 'installed layouts verified' "$path/serial.log" || return 1; fi
    else
        ! grep -Eq 'installed (layouts (absent|verified)|index rejected|pack [0-9]+ rejected)' "$path/serial.log" || return 1
    fi
    if [[ "$fixture" == seed-installed-layouts ]]; then
        "$disk_tool" verify-installed-layouts "$path/disk.img"
    fi
    printf 'Installed layout probe profile passed: %s\n' "$name"
}

run_profile valid "$probe" seed-installed-layouts \
    'installed layouts verified count=2 requested=es-demo (not applied)' 'keyboard layout startup=RU source=disk'
run_profile mismatch "$probe" seed-installed-layouts-mismatch \
    'installed pack 1 rejected: ID mismatch' 'keyboard layout startup=RU source=disk'
run_profile oversize "$probe" seed-installed-layouts-oversize \
    'installed index rejected: TooLarge' 'keyboard layout startup=RU source=disk'
run_profile absent "$probe" seed 'installed layouts absent (not applied)' 'keyboard layout startup=EN source=default'
run_profile feature-off "$default" seed-installed-layouts '' 'keyboard layout startup=RU source=disk'
sha256sum -c "$out/inputs.sha"
