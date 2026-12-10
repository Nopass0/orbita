#!/usr/bin/env bash
# Boot one trusted std fixture in an isolated QEMU guest and verify guest output.
set -euo pipefail
if [[ $# != 5 ]]; then
  echo "Usage: $0 EFI STD_PACKAGE_IMG OVMF_CODE OVMF_VARS NEW_OUTPUT_DIR" >&2
  exit 2
fi
# Keep the original verifier as the default; the image fixture is explicit.
case "${ORBITA_STD_SMOKE_CASE:-std-demo}" in
  std-demo) checker=check-upstream-std.py ;;
  image-info) checker=check-image-info-smoke.py ;;
  *) echo "Unknown ORBITA_STD_SMOKE_CASE" >&2; exit 2 ;;
esac
efi=$(realpath "$1"); packages=$(realpath "$2"); code=$(realpath "$3"); vars=$(realpath "$4")
[[ -f "$efi" && -f "$packages" && -f "$code" && -f "$vars" ]]
mkdir "$5"; out=$(realpath "$5")
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$out/esp/EFI/BOOT"
cp "$efi" "$out/esp/EFI/BOOT/BOOTX64.EFI"
cp "$packages" "$out/pkgs.img"
cp "$vars" "$out/vars.fd"
printf 'fs0:\\EFI\\BOOT\\BOOTX64.EFI\n' > "$out/esp/startup.nsh"
truncate -s 16M "$out/disk.img"
sha256sum "$efi" "$packages" "$code" "$vars" > "$out/input.sha"
qemu=("${QEMU_BIN:-qemu-system-x86_64}")
if [[ -n "${QEMU_DATA:-}" ]]; then qemu+=(-L "$QEMU_DATA"); fi
timeout --signal=TERM --kill-after=5s 100s "${qemu[@]}" -machine q35 -accel tcg -cpu qemu64 -m 512 -smp 2 \
  -drive "file=$out/disk.img,format=raw,if=none,id=orbita" -device ich9-ahci,id=orbita_ahci \
  -device ide-hd,drive=orbita,bus=orbita_ahci.0 \
  -drive "file=$out/pkgs.img,format=raw,if=none,id=pkgs" -device ide-hd,drive=pkgs,bus=orbita_ahci.1 \
  -drive "if=pflash,format=raw,readonly=on,file=$code" -drive "if=pflash,format=raw,file=$out/vars.fd" \
  -drive "format=raw,file=fat:rw:$out/esp" -display none -monitor none -serial "file:$out/serial.log" \
  -net none -no-reboot >"$out/qemu.log" 2>&1 &
pid=$!
cleanup() { kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; }
trap cleanup EXIT
frame_seen=0
for _ in {1..180}; do
  if ! kill -0 "$pid" 2>/dev/null; then
    cat "$out/qemu.log" >&2
    echo "QEMU stopped before the smoke check completed" >&2
    exit 1
  fi
  if grep -aFq "gui first frame (software)" "$out/serial.log" 2>/dev/null; then
    frame_seen=1
    break
  fi
  sleep .5
done
if [[ "$frame_seen" != 1 ]]; then
  echo "Timed out waiting for the Orbita software frame" >&2
  exit 1
fi
cleanup
trap - EXIT
python3 "$here/$checker" "$out/serial.log"
grep -aFq "gui first frame (software)" "$out/serial.log"
sha256sum -c "$out/input.sha"
