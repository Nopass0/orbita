#!/usr/bin/env bash
# Exercise the actual QEMU desktop, using a newly created fixture image.
set -euo pipefail

if [[ $# != 5 ]]; then
  echo "Usage: bash scripts/qemu-workspace.sh ESP PACKAGE_IMG OVMF_CODE OVMF_VARS_TEMPLATE OUTPUT_DIR" >&2
  exit 2
fi
esp="$1"
pkg="$2"
code="$3"
vars="$4"
out="$5"
repo="$(cd "$(dirname "$0")/.." && pwd)"
for path in "$pkg" "$code" "$vars"; do [[ -f "$path" ]] || { echo "Missing $path" >&2; exit 2; }; done
[[ -f "$esp/EFI/BOOT/BOOTX64.EFI" ]] || { echo "Missing guest EFI image in $esp" >&2; exit 2; }
mkdir -p "$out"
disk="$out/disk.img"
serial="$out/serial.log"
verifier="$repo/target/release/examples/gui_workflow_disk"
if [[ ! -x "$verifier" ]]; then
  echo "Build the verifier with: cargo build --release --locked -p orbita-build --example gui_workflow_disk" >&2
  exit 2
fi
"$verifier" seed "$disk" # refuses to overwrite any existing image
cp "$vars" "$out/vars.fd"
qemu=("${QEMU_BIN:-qemu-system-x86_64}")
if [[ -n "${QEMU_DATA:-}" ]]; then qemu+=(-L "$QEMU_DATA"); fi
args=()
keyboard=()
limit=240
if [[ "${ORBITA_GUI_LAYOUT:-0}" == 1 ]]; then
  args+=(--workspace-keyboard-layout)
  keyboard+=(-device virtio-tablet-pci -fw_cfg opt/ovmf/XResolution,string=1920 -fw_cfg opt/ovmf/YResolution,string=1080)
  limit=620
fi
if [[ "${ORBITA_GUI_CALCULATOR:-0}" == 1 ]]; then
  args+=(--workspace-calculator)
  limit=390
fi
if [[ "${ORBITA_GUI_TERMINAL:-0}" == 1 ]]; then
  args+=(--workspace-terminal-history)
  limit=$((limit + 300))
fi
network=(-netdev user,id=orbitanet -device e1000,netdev=orbitanet)
if [[ "${ORBITA_GUI_NATIVE_TERMINAL_PREVIEW:-0}" == 1 ]]; then
  args+=(--capture-terminal --terminal-package)
  network=(-nic none)
  # Tail/usage/help add real key events and frame observations.
  # Keep their per-command assertions; budget a longer whole run on TCG.
  limit=$((limit + 420))
fi
timeout "$limit" python3 "$repo/scripts/gui-smoke.py" "${args[@]}" \
  --serial "$serial" --output "$out" --workspace-disk "$disk" --workspace-verifier "$verifier" \
  --qemu "${qemu[@]}" -machine q35 -cpu "${QEMU_CPU:-qemu64}" -m "${QEMU_RAM:-512M}" -smp 4 "${keyboard[@]}" \
  -drive "file=$disk,format=raw,if=none,id=orbitadisk" \
  -device ich9-ahci,id=orbita_ahci -device ide-hd,drive=orbitadisk,bus=orbita_ahci.0 \
  -drive "format=raw,if=none,id=orbitapkg,file=$pkg" -device ide-hd,drive=orbitapkg,bus=orbita_ahci.1 \
  -drive "if=pflash,format=raw,readonly=on,file=$code" \
  -drive "if=pflash,format=raw,file=$out/vars.fd" -drive "format=raw,file=fat:rw:$esp" \
  "${network[@]}" \
  -display none -serial "file:$serial" -no-reboot


if [[ "${ORBITA_GUI_NATIVE_TERMINAL_PREVIEW:-0}" == 1 ]]; then
  "$verifier" verify-terminal-preview-source "$disk"
fi
