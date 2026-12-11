#!/usr/bin/env bash
# Boots a raw Orbita USB image while two sacrificial writable disks are attached.
set -euo pipefail
if [[ $# != 4 ]]; then
  echo "Usage: bash scripts/qemu-live-usb.sh IMAGE OVMF_CODE OVMF_VARS NEW_OUTPUT_DIR" >&2
  exit 2
fi
image=$(realpath "$1")
code=$(realpath "$2")
vars=$(realpath "$3")
mkdir "$4"
out=$(realpath "$4")
[[ -f "$image" && -f "$code" && -f "$vars" ]]
here=$(cd "$(dirname "$0")" && pwd)
cp "$vars" "$out/vars.fd"
python3 - "$out" <<'PY'
from pathlib import Path
import sys
p = Path(sys.argv[1])
for name, seed in [('internal-sata.raw', b'ORBITA SATA SENTINEL'), ('internal-nvme.raw', b'ORBITA NVME SENTINEL')]:
    with (p / name).open('xb') as f:
        f.write((seed * 512)[:4096])
        f.seek(11 * 1024 * 1024)
        f.write((seed * 512)[:4096])
        f.truncate(24 * 1024 * 1024)
PY
(cd "$out" && sha256sum internal-sata.raw internal-nvme.raw > before.sha256)
qemu=("${QEMU_BIN:-qemu-system-x86_64}")
if [[ -n "${QEMU_DATA:-}" ]]; then qemu+=(-L "$QEMU_DATA"); fi
result=0
extra=()
if [[ "${ORBITA_LIVE_PACKAGE_LIFECYCLE:-1}" == 1 ]]; then
  extra+=(--live-package-lifecycle)
fi
timeout 300 python3 "$here/gui-smoke.py" --serial "$out/serial.log" --output "$out/gui" --backend software --capture-terminal --live-app "${extra[@]}" --qemu \
  "${qemu[@]}" -machine q35 -cpu "${QEMU_CPU:-qemu64}" -m "${QEMU_RAM:-768M}" -smp 4 \
  -drive "if=pflash,format=raw,readonly=on,file=$code" -drive "if=pflash,format=raw,file=$out/vars.fd" \
  -device qemu-xhci,id=xhci -device usb-ehci,id=ehci -drive "file=$image,format=raw,if=none,readonly=on,id=live" \
  -device usb-storage,bus=xhci.0,drive=live,bootindex=1 \
  -drive "file=$out/internal-sata.raw,format=raw,if=none,id=sata" -device ide-hd,drive=sata,bus=ide.0 \
  -drive "file=$out/internal-nvme.raw,format=raw,if=none,id=nv" -device nvme,drive=nv,serial=orbita-guard \
  -netdev user,id=net -device e1000,netdev=net -display none -serial "file:$out/serial.log" \
  -boot strict=on -no-reboot || result=$?
(cd "$out" && sha256sum -c before.sha256) || result=1
grep -aFq 'Orbita OS: live USB (RAM-only; storage drivers disabled, changes are not saved)' "$out/serial.log" || result=1
# Assert exactly one xHCI observation with the separate EHCI present.
[[ $(grep -acF '  pci xhci ' "$out/serial.log" || true) == 1 ]] || result=1
grep -aEq 'pci xhci [0-9a-f:]+\.[0-7] 1b36:000d mmio64 BAR0=0x[1-9a-f][0-9a-f]* \(inventory only\)' "$out/serial.log" || result=1
[[ $(grep -acF 'class=usb-controller (0c:03)' "$out/serial.log" || true) == 2 ]] || result=1
if grep -aEi 'xhci (firmware probe|page-root audit|PAT entry audit|MTRR default audit):' "$out/serial.log"; then
  echo "Live USB must keep xHCI extended diagnostics disabled" >&2
  result=1
fi
if grep -aEi 'driver ahci-storage bound|orbitafs medium=|vfs sync wrote|Orbita OS panic|PANIC:|Exception Type' "$out/serial.log"; then
  echo "Unexpected physical storage access or crash" >&2
  result=1
fi
exit "$result"
