#!/usr/bin/env bash
# Boot a feature-built kernel in a fresh QEMU guest and run one native UI smoke.
# Usage: qemu-native-ui-smoke.sh APP KERNEL_EFI PACKAGE_IMG QEMU OVMF_CODE OVMF_VARS NEW_OUTPUT_DIR
set -euo pipefail

if [[ $# != 7 ]]; then
  echo "Usage: $0 APP KERNEL_EFI PACKAGE_IMG QEMU OVMF_CODE OVMF_VARS NEW_OUTPUT_DIR" >&2
  exit 2
fi

app="$1"
efi="$2"
pkg="$3"
qemu="$4"
code="$5"
vars="$6"
out="$7"
repo="$(cd "$(dirname "$0")/.." && pwd)"

for path in "$efi" "$pkg" "$code" "$vars"; do
  [[ -f "$path" ]] || { echo "Missing $path" >&2; exit 2; }
done
[[ -x "$qemu" ]] || { echo "QEMU is not executable: $qemu" >&2; exit 2; }

case "$app" in
  calculator|about|monitor|files|settings|images|parallel|persistence|smp|measure|load|media-ui|workspaces|browser) ;;
  *) echo "Unsupported native app: $app" >&2; exit 2 ;;
esac

# Every run owns a new directory; do not discard an older run or the user's files.
mkdir -p -- "$(dirname -- "$out")"
if ! mkdir -- "$out"; then
  echo "Cannot create a fresh output directory: $out" >&2
  exit 2
fi
mkdir -p -- "$out/esp/EFI/BOOT"
cp "$efi" "$out/esp/EFI/BOOT/BOOTX64.EFI"
printf 'fs0:\\EFI\\BOOT\\BOOTX64.EFI\n' > "$out/esp/startup.nsh"
cp "$vars" "$out/vars.fd"
python3 - "$out/disk.img" <<'PY'
import sys
with open(sys.argv[1], "wb") as image:
    image.truncate(32 * 1024 * 1024)
PY

accel=()
if [[ -n "${ORBITA_QEMU_ACCEL:-}" ]]; then
  accel=(-accel "$ORBITA_QEMU_ACCEL")
elif [[ -c /dev/kvm && -w /dev/kvm ]]; then
  accel=(-accel kvm -cpu host)
fi

common=(
  -machine q35 -m 512M -smp 4 "${accel[@]}"
  -device virtio-tablet-pci
  -fw_cfg opt/ovmf/XResolution,string=1920 -fw_cfg opt/ovmf/YResolution,string=1080
  -drive "file=$out/disk.img,format=raw,if=none,id=orbitadisk"
  -device ich9-ahci,id=orbita_ahci
  -device ide-hd,drive=orbitadisk,bus=orbita_ahci.0
  -drive "format=raw,if=none,id=orbitapkg,file=$pkg"
  -device ide-hd,drive=orbitapkg,bus=orbita_ahci.1
  -drive "if=pflash,format=raw,readonly=on,file=$code"
  -drive "if=pflash,format=raw,file=$out/vars.fd"
  -drive "format=raw,file=fat:rw:$out/esp"
  -netdev user,id=orbitanet -device e1000,netdev=orbitanet
  -display none -serial "file:$out/serial.log" -no-reboot
)

if [[ "$app" == parallel || "$app" == persistence || "$app" == smp || "$app" == measure || "$app" == load ]]; then
  flags=()
  if [[ "$app" == persistence ]]; then flags+=(--persistence); fi
  if [[ "$app" == smp ]]; then flags+=(--smp); fi
  if [[ "$app" == measure ]]; then flags+=(--measure); fi
  if [[ "$app" == load ]]; then flags+=(--load); fi
  timeout 300 python3 "$repo/scripts/qemu-parallel-ui.py" \
    "${flags[@]}" --serial "$out/serial.log" --output "$out" --qemu "$qemu" "${common[@]}"
elif [[ "$app" == media-ui || "$app" == workspaces || "$app" == browser ]]; then
  flags=()
  if [[ "$app" == media-ui ]]; then flags+=(--audio); fi
  timeout 300 python3 "$repo/scripts/qemu-$app.py" \
    "${flags[@]}" --serial "$out/serial.log" --output "$out" --qemu "$qemu" "${common[@]}"
elif [[ "$app" == calculator ]]; then
  timeout 300 python3 "$repo/scripts/qemu-native-calculator.py" \
    --serial "$out/serial.log" --output "$out" --timeout 180 --qemu "$qemu" "${common[@]}"
else
  timeout 300 python3 "$repo/scripts/qemu-native-app.py" \
    --app "$app" --serial "$out/serial.log" --output "$out" --timeout 180 \
    --qemu "$qemu" "${common[@]}"
fi
