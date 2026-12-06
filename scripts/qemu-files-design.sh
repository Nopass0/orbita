#!/usr/bin/env bash
# Real keyboard/pointer and disk assertions for live Files design editing.
set -euo pipefail
if [[ $# != 5 && ($# != 6 || ( "$6" != --sidebar-width && "$6" != --sidebar-hidden && "$6" != --css-comments )) ]]; then
    echo "Usage: bash scripts/qemu-files-design.sh ESP PACKAGE_IMG OVMF_CODE OVMF_VARS NEW_OUTPUT_DIR [--sidebar-width|--sidebar-hidden|--css-comments]" >&2
    exit 2
fi
esp="$(realpath "$1")"; pkg="$(realpath "$2")"
code="$(realpath "$3")"; vars="$(realpath "$4")"
repo="$(cd "$(dirname "$0")/.." && pwd)"
verifier="$repo/target/release/examples/files_design_disk"
for path in "$esp/EFI/BOOT/BOOTX64.EFI" "$pkg" "$code" "$vars"; do
    if [[ ! -f "$path" ]]; then echo "Missing $path" >&2; exit 2; fi
done
if [[ ! -x "$verifier" ]]; then
    echo "Build: cargo build --release --locked -p orbita-build --example files_design_disk" >&2
    exit 2
fi
mkdir "$5"
out="$(realpath "$5")"
disk="$out/disk.img"
"$verifier" seed "$disk"
cp "$vars" "$out/vars.fd"
sha256sum "$esp/EFI/BOOT/BOOTX64.EFI" "$pkg" "$code" "$vars" > "$out/sources.sha"
qemu=("${QEMU_BIN:-qemu-system-x86_64}")
if [[ -n "${QEMU_DATA:-}" ]]; then qemu+=(-L "$QEMU_DATA"); fi
args=()
if [[ $# == 6 ]]; then args+=("$6"); fi
timeout 780 python3 -u "$repo/scripts/qemu-files-design.py" \
  --output "$out" --disk "$disk" --verifier "$verifier" "${args[@]}" \
  --qemu "${qemu[@]}" -machine q35 -cpu qemu64 -m 512 -smp 4 -device virtio-tablet-pci \
  -drive "file=$disk,format=raw,if=none,id=orbitadisk" -device ich9-ahci,id=orbita_ahci \
  -device ide-hd,drive=orbitadisk,bus=orbita_ahci.0 \
  -drive "format=raw,if=none,id=orbitapkg,file=$pkg" -device ide-hd,drive=orbitapkg,bus=orbita_ahci.1 \
  -drive "if=pflash,format=raw,readonly=on,file=$code" \
  -drive "if=pflash,format=raw,file=$out/vars.fd" -drive "format=raw,file=fat:rw:$esp" \
  -netdev user,id=orbitanet -device e1000,netdev=orbitanet -display none \
  -serial "file:$out/serial.log" -no-reboot
sha256sum -c "$out/sources.sha"
