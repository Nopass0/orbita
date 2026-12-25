#!/usr/bin/env bash
set -euo pipefail
# Boot one trusted, write-only exclusive creation fixture in disposable media.
if (( $# != 6 )); then
    echo "Usage: $0 EFI STD_EXCLUSIVE_IMAGE OVMF_CODE OVMF_VARS DISK_VERIFIER NEW_OUTPUT_DIR" >&2
    exit 2
fi
efi=$(realpath "$1"); packages=$(realpath "$2"); code=$(realpath "$3"); vars=$(realpath "$4"); verifier=$(realpath "$5")
[[ -f "$efi" && -f "$packages" && -f "$code" && -f "$vars" && -x "$verifier" ]]
mkdir "$6"; out=$(realpath "$6"); mkdir -p "$out/esp/EFI/BOOT"
here=$(cd "$(dirname "$0")" && pwd)
qemu=("${QEMU_BIN:-qemu-system-x86_64}")
if [[ -n "${QEMU_DATA:-}" ]]; then qemu+=(-L "$QEMU_DATA"); fi
cp "$efi" "$out/esp/EFI/BOOT/BOOTX64.EFI"; cp "$packages" "$out/pkgs.img"; cp "$vars" "$out/vars.fd"
printf 'fs0:\\EFI\\BOOT\\BOOTX64.EFI\n' > "$out/esp/startup.nsh"
python3 "$here/orbita_disk.py" "$out/disk.img" 16
sha256sum "$efi" "$packages" "$code" "$vars" > "$out/input.sha"
"${qemu[@]}" -machine q35 -accel tcg -cpu qemu64 -m 512 -smp 2 \
  -drive "file=$out/disk.img,format=raw,if=none,id=orbita" -device ich9-ahci,id=orbita_ahci -device ide-hd,drive=orbita,bus=orbita_ahci.0 \
  -drive "file=$out/pkgs.img,format=raw,if=none,id=pkgs" -device ide-hd,drive=pkgs,bus=orbita_ahci.1 \
  -drive "if=pflash,format=raw,readonly=on,file=$code" -drive "if=pflash,format=raw,file=$out/vars.fd" \
  -drive "format=raw,file=fat:rw:$out/esp" -display none -monitor none -serial "file:$out/serial.log" \
  -nic none -no-reboot > "$out/qemu.log" 2>&1 &
pid=$!
cleanup(){ kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; }
trap cleanup EXIT
python3 - "$out/serial.log" "$pid" <<'PY'
import os,re,sys,time
from pathlib import Path
p=Path(sys.argv[1]);pid=int(sys.argv[2]);deadline=time.monotonic()+120
marks=['STD_EXCLUSIVE_WRITE_ONLY_PASS','STD_EXCLUSIVE_LIVE_RENAME_RESIZE_PASS','STD_EXCLUSIVE_DESCRIPTOR_RETRY_PASS']
while time.monotonic()<deadline:
 s=p.read_text(errors='replace') if p.exists() else ''
 if re.search(r'autorun3 std-exclusive exit=(?!0 ring3)\d+ ring3',s): raise SystemExit('fixture failed')
 if 'autorun3 std-exclusive exit=0 ring3' in s and re.search(r'gui first frame \(software\).*\n[\s\S]*vfs sync wrote [1-9]\d*',s):
  end='autorun3 std-exclusive exit=0 ring3'
  assert s.count(end)==1
  assert s.count('autorun candidate /pkg/std-exclusive.orbpkg')==1
  before=s.split(end,1)[0].partition('ring3: fault-kill ok=true')[2]
  keys=['[app] '+m for m in marks]
  assert all(before.count(k)==1 for k in keys), 'missing or duplicate ring3 markers'
  assert sorted(before.index(k) for k in keys)==[before.index(k) for k in keys]
  break
 try: os.kill(pid,0)
 except ProcessLookupError: raise SystemExit('QEMU exited before sync')
 time.sleep(.1)
else: raise SystemExit('timeout before complete markers/sync')
print('EXISTING_EXCLUSIVE_RING3_PASS')
PY
cleanup; trap - EXIT
cmp "$packages" "$out/pkgs.img"; cmp "$efi" "$out/esp/EFI/BOOT/BOOTX64.EFI"; sha256sum -c "$out/input.sha"
python3 - "$verifier" "$out/disk.img" <<'PY'
import hashlib, subprocess, sys
verifier,disk=sys.argv[1:]
root='/home/проверка std/'
for path,expected in [('прежнее имя.bin',bytes([255,10,13,128,0,127])),('новое имя.bin',bytes([0,127,128,0,0,0,0])),('сосед.txt',b'preserved\r\n'),('после освобождения.bin',bytes([0,127,128,10,255]))]:
 actual=subprocess.check_output([verifier,'read',disk,root+path]);assert actual==expected,(path,actual.hex(),expected.hex()); print(path, actual.hex())
print('EXISTING_EXCLUSIVE_STOPPED_DISK_PASS')
PY
