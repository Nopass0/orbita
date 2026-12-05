#!/usr/bin/env bash
# Boot a trusted compiled fixture with fresh local files; never reuse a disk.
set -euo pipefail
if [[ $# != 5 && ( $# != 6 || $6 != --serde ) ]]; then
  echo 'Usage: smoke.sh FIXTURE_ELF MAIN_EFI OVMF_CODE OVMF_VARS NEW_PROOF_DIRECTORY [--serde]' >&2
  exit 2
fi
elf="$(realpath "$1")"; kernel="$(realpath "$2")"
code="$(realpath "$3")"; vars="$(realpath "$4")"
mkdir "$5"; out="$(cd "$5" && pwd)"
root="$(cd "$(dirname "$0")"/../.. && pwd)"
[[ -f "$elf" && -f "$kernel" && -f "$code" && -f "$vars" ]]
qemu=( "${QEMU_BIN:-qemu-system-x86_64}" )
if [[ -n "${QEMU_DATA:-}" ]]; then qemu+=( -L "$QEMU_DATA" ); fi
mkdir -p "$out/esp/EFI/BOOT"
cp "$kernel" "$out/esp/EFI/BOOT/BOOTX64.EFI"
cp "$vars" "$out/vars.fd"
cp "$code" "$out/code.fd"
sha256sum "$elf" "$kernel" "$code" "$vars" > "$out/sources.sha"
(
  cd "$root"
  cargo +nightly run --release --locked -p orbita-build --example rust_std_probe_image -- "$elf" "$out/pkgs.img"
)
cd "$out"
truncate -s 32M disk.img
"${qemu[@]}" -machine q35 -cpu qemu64 -accel tcg -m 512 -smp 2 -net none \
  -drive if=pflash,format=raw,readonly=on,file=code.fd \
  -drive if=pflash,format=raw,file=vars.fd \
  -drive format=raw,file=fat:rw:esp \
  -device ich9-ahci,id=orbita_ahci \
  -drive file=disk.img,format=raw,if=none,id=orbitadisk \
  -device ide-hd,drive=orbitadisk,bus=orbita_ahci.0 \
  -drive file=pkgs.img,format=raw,if=none,id=orbitapkg \
  -device ide-hd,drive=orbitapkg,bus=orbita_ahci.1 \
  -display none -monitor none -no-reboot -serial file:serial.log   >qemu.log 2>&1 &
pid=$!
cleanup() { kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; }
trap cleanup EXIT
for _ in {1..96}; do
  if [[ -f serial.log ]] && grep -Fq 'Orbita OS: autorun3 std-probe exit=37 ring3' serial.log; then
    python3 - "${6:-}" <<'PY'
from pathlib import Path
from sys import argv

data = Path("serial.log").read_bytes().replace(b"\r\n", b"\n")
start = data.index(b"Orbita OS: autorun std-probe exit=37")
stop = data.index(b"Orbita OS: autorun3 std-probe exit=37 ring3", start)
native = data[start:stop].splitlines()
for line in [
    "[app] std-probe stdout: Строка Orbita".encode(),
    b"[app] std-probe stderr shared",
]:
    assert native.count(line) == 1, f"missing or duplicated ring-3 record: {line!r}"
if argv[1] == "--serde":
    assert native.count(b"[app] std-probe serde: std HashMap, exact UTF-8 round trip and rejected truncation") == 1
    print("Verified Serde std-only HashMap round trip in ring 3")
print("Exact std stdout and shared stderr records, no silent stdin, exit=37 ring3")
PY
    sha256sum -c sources.sha
    exit 0
  fi
  kill -0 "$pid" 2>/dev/null || { cat qemu.log >&2; break; }
  sleep 1
done
tail -75 serial.log >&2 || true
cat qemu.log >&2
exit 1
