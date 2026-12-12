#!/usr/bin/env bash
# Test live Copy actions on a fresh disposable OrbitaFS image.
set -euo pipefail
if [[ $# != 5 ]]; then
    echo "Usage: $0 EFI PACKAGE_IMG OVMF_CODE OVMF_VARS NEW_OUTPUT" >&2
    exit 2
fi
efi="$(realpath "$1")"; pkg="$(realpath "$2")"
code="$(realpath "$3")"; vars="$(realpath "$4")"
repo="$(cd "$(dirname "$0")/.." && pwd)"
verifier="$repo/target/release/examples/calculator_copy_disk"
[[ -f "$efi" && -f "$pkg" && -f "$code" && -f "$vars" && -x "$verifier" ]]
mkdir "$5"; out="$(realpath "$5")"
mkdir -p "$out/esp/EFI/BOOT"
sha256sum "$efi" "$pkg" "$code" "$vars" > "$out/sources.sha"
cp "$efi" "$out/esp/EFI/BOOT/BOOTX64.EFI"
cp "$pkg" "$out/pkgs.img"
cp "$vars" "$out/vars.fd"
"$verifier" seed "$out/disk.img"
qemu=("${QEMU_BIN:-qemu-system-x86_64}")
if [[ -n "${QEMU_DATA:-}" ]]; then qemu+=(-L "$QEMU_DATA"); fi
timeout 540 python3 -u "$repo/scripts/qemu-calculator-copy.py" \
  --output "$out" --disk "$out/disk.img" --verifier "$verifier" --qemu \
  "${qemu[@]}" -machine q35 -accel tcg -cpu qemu64 -m 512 -smp 4 -device virtio-tablet-pci \
  -drive "file=$out/disk.img,format=raw,if=none,id=orbitadisk" -device ich9-ahci,id=orbita_ahci \
  -device ide-hd,drive=orbitadisk,bus=orbita_ahci.0 \
  -drive "format=raw,if=none,id=orbitapkg,file=$out/pkgs.img" -device ide-hd,drive=orbitapkg,bus=orbita_ahci.1 \
  -drive "if=pflash,format=raw,readonly=on,file=$code" -drive "if=pflash,format=raw,file=$out/vars.fd" \
  -drive "format=raw,file=fat:rw:$out/esp" -net none -display none -serial "file:$out/serial.log" -no-reboot
sha256sum -c "$out/sources.sha"
