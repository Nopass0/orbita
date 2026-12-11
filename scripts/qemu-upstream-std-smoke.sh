#!/usr/bin/env bash
# Boot one trusted std fixture in an isolated QEMU guest and verify guest output.
set -euo pipefail
if [[ $# != 5 ]]; then
  echo "Usage: $0 EFI STD_PACKAGE_IMG OVMF_CODE OVMF_VARS NEW_OUTPUT_DIR" >&2
  exit 2
fi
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
# The std net probe is a TCP client; echo one payload back from the host.
port=47321
python3 - "$port" <<'PY' &
import socket, sys
port = int(sys.argv[1])
server = socket.socket()
server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
server.bind(("0.0.0.0", port))
server.listen(1)
client, _ = server.accept()
data = client.recv(64)
client.sendall(data)
client.close()
server.close()
PY
server_pid=$!
qemu=("${QEMU_BIN:-qemu-system-x86_64}")
if [[ -n "${QEMU_DATA:-}" ]]; then qemu+=(-L "$QEMU_DATA"); fi
timeout --signal=TERM --kill-after=5s 100s "${qemu[@]}" -machine q35 -accel tcg -cpu qemu64 -m 512 -smp 2 \
  -drive "file=$out/disk.img,format=raw,if=none,id=orbita" -device ich9-ahci,id=orbita_ahci \
  -device ide-hd,drive=orbita,bus=orbita_ahci.0 \
  -drive "file=$out/pkgs.img,format=raw,if=none,id=pkgs" -device ide-hd,drive=pkgs,bus=orbita_ahci.1 \
  -drive "if=pflash,format=raw,readonly=on,file=$code" -drive "if=pflash,format=raw,file=$out/vars.fd" \
  -drive "format=raw,file=fat:rw:$out/esp" -display none -monitor none -serial "file:$out/serial.log" \
  -netdev user,id=orbitanet -device e1000,netdev=orbitanet -no-reboot >"$out/qemu.log" 2>&1 &
pid=$!
cleanup() {
  kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true
  kill "$server_pid" 2>/dev/null || true; wait "$server_pid" 2>/dev/null || true
}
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
python3 "$here/check-upstream-std.py" "$out/serial.log"
grep -aFq "gui first frame (software)" "$out/serial.log"
sha256sum -c "$out/input.sha"
