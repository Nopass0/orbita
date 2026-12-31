#!/usr/bin/env bash
# Boot one trusted std fixture in an isolated QEMU guest and verify guest output.
set -euo pipefail
if [[ $# != 5 ]]; then
  echo "Usage: $0 EFI STD_PACKAGE_IMG OVMF_CODE OVMF_VARS NEW_OUTPUT_DIR" >&2
  exit 2
fi
if [[ ! -r /dev/kvm || ! -w /dev/kvm ]]; then
  echo "Hardware acceleration required: /dev/kvm unavailable" >&2
  exit 1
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
python3 -B "$(dirname "$0")/orbita_disk.py" "$out/disk.img" 16
sha256sum "$efi" "$packages" "$code" "$vars" > "$out/input.sha"
# Start the fixed DNS responder on the QEMU host's private alias port.
python3 "$here/orbita-test-dns.py" 5399 "$out/dns.ready" >"$out/dns.log" 2>&1 &
dns_pid=$!
server_pid=""
pid=""
cleanup() {
  for process in "$pid" "$server_pid" "$dns_pid"; do
    [[ -n "$process" ]] || continue
    kill "$process" 2>/dev/null || true
    wait "$process" 2>/dev/null || true
  done
}
trap cleanup EXIT
for _ in {1..50}; do
  [[ -e "$out/dns.ready" ]] && break
  kill -0 "$dns_pid" 2>/dev/null || break
  sleep .05
done
if [[ ! -e "$out/dns.ready" ]]; then
  cat "$out/dns.log" >&2
  echo "The isolated DNS fixture did not bind" >&2
  exit 1
fi
# The std net probe is a TCP client; echo one payload back from the host.
port=47321
python3 - "$port" <<'PYCODE' &
import socket, sys
port = int(sys.argv[1])
server = socket.socket()
server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
server.bind(("127.0.0.1", port))
server.listen(1)
client, _ = server.accept()
data = client.recv(64)
client.sendall(data)
client.close()
server.close()
PYCODE
server_pid=$!
qemu=("${QEMU_BIN:-qemu-system-x86_64}")
if [[ -n "${QEMU_DATA:-}" ]]; then qemu+=(-L "$QEMU_DATA"); fi
timeout --signal=TERM --kill-after=5s 100s "${qemu[@]}" -machine q35 -accel kvm -cpu host -m 512 -smp 2 \
  -drive "file=$out/disk.img,format=raw,if=none,id=orbita" -device ich9-ahci,id=orbita_ahci \
  -device ide-hd,drive=orbita,bus=orbita_ahci.0 \
  -drive "file=$out/pkgs.img,format=raw,if=none,id=pkgs" -device ide-hd,drive=pkgs,bus=orbita_ahci.1 \
  -drive "if=pflash,format=raw,readonly=on,file=$code" -drive "if=pflash,format=raw,file=$out/vars.fd" \
  -drive "format=raw,file=fat:rw:$out/esp" -display none -monitor "unix:$out/monitor,server=on,wait=off" -serial "file:$out/serial.log" \
  -netdev user,id=orbitanet -device e1000,netdev=orbitanet -no-reboot >"$out/qemu.log" 2>&1 &
pid=$!
# Wait for the last probe before stdin, then type into the guest PS/2 keyboard.
python3 - "$out" <<'PYCODE'
from pathlib import Path
import socket, sys, time
out = Path(sys.argv[1])
serial = out / "serial.log"
deadline = time.monotonic() + 85
while not serial.exists() or b"argv and environment from PROCESS_START passed" not in serial.read_bytes():
    if time.monotonic() >= deadline:
        # Report bounded boot diagnostics even when no PS/2 prompt arrived.
        for file in (out / "qemu.log", serial):
            if file.is_file():
                with file.open("rb") as log:
                    log.seek(max(0, file.stat().st_size - 8192))
                    print(f"--- {file.name} ---", file=sys.stderr)
                    print(log.read(8192).decode(errors="replace"), file=sys.stderr)
        raise SystemExit("stdin probe did not start")
    time.sleep(.05)
with socket.socket(socket.AF_UNIX) as monitor:
    monitor.settimeout(3)
    monitor.connect(str(out / "monitor"))
    for key in ("a", "b", "c"):
        monitor.sendall(f"sendkey {key} 30\n".encode())
        time.sleep(.08)
PYCODE
frame_seen=0
for _ in {1..180}; do
  if ! kill -0 "$pid" 2>/dev/null; then
    cat "$out/qemu.log" >&2
    python3 "$here/check-kernel-fault-log.py" "$out/serial.log" >&2 || true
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
  python3 "$here/check-kernel-fault-log.py" "$out/serial.log" >&2 || true
  echo "Timed out waiting for the Orbita software frame" >&2
  exit 1
fi
cleanup
trap - EXIT
grep -aFq "upstream std: console input received" "$out/serial.log"
python3 "$here/check-upstream-std.py" "$out/serial.log"
grep -aFq "gui first frame (software)" "$out/serial.log"
sha256sum -c "$out/input.sha"
