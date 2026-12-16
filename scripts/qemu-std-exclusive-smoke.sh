#!/usr/bin/env bash
# Run the separate std-exclusive fixture and verify the stopped workspace.
set -euo pipefail
if (( $# != 6 )); then
    echo "Usage: $0 EFI STD_EXCLUSIVE_IMAGE OVMF_CODE OVMF_VARS DISK_VERIFIER NEW_OUTPUT_DIR" >&2
    exit 2
fi
efi=$(realpath "$1")
packages=$(realpath "$2")
code=$(realpath "$3")
vars=$(realpath "$4")
verifier=$(realpath "$5")
[[ -f "$efi" && -f "$packages" && -f "$code" && -f "$vars" && -x "$verifier" ]]
mkdir "$6"
out=$(realpath "$6")
mkdir -p "$out/esp/EFI/BOOT"
cp "$efi" "$out/esp/EFI/BOOT/BOOTX64.EFI"
cp "$packages" "$out/pkgs.img"
cp "$vars" "$out/vars.fd"
chmod u+w "$out/pkgs.img" "$out/vars.fd"
printf 'fs0:\\EFI\\BOOT\\BOOTX64.EFI\n' > "$out/esp/startup.nsh"
"$verifier" seed-std-exclusive-slot "$out/disk.img"
sha256sum "$efi" "$packages" "$code" "$vars" > "$out/input.sha"

qemu=("${QEMU_BIN:-qemu-system-x86_64}")
if [[ -n "${QEMU_DATA:-}" ]]; then qemu+=(-L "$QEMU_DATA"); fi
pid=
cleanup() {
    if [[ -n "$pid" ]]; then
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    fi
}
trap cleanup EXIT
"${qemu[@]}" -machine q35 -accel tcg -cpu qemu64 -m 512 -smp 2 \
    -drive "file=$out/disk.img,format=raw,if=none,id=orbita" -device ich9-ahci,id=orbita_ahci \
    -device ide-hd,drive=orbita,bus=orbita_ahci.0 \
    -drive "file=$out/pkgs.img,format=raw,if=none,id=pkgs" -device ide-hd,drive=pkgs,bus=orbita_ahci.1 \
    -drive "if=pflash,format=raw,readonly=on,file=$code" -drive "if=pflash,format=raw,file=$out/vars.fd" \
    -drive "format=raw,file=fat:rw:$out/esp" \
    -display none -monitor none -serial "file:$out/serial.log" -nic none -no-reboot > "$out/qemu.log" 2>&1 &
pid=$!
python3 - "$out/serial.log" "$pid" <<'PY'
import os
import re
import sys
import time
from pathlib import Path

path, pid = Path(sys.argv[1]), int(sys.argv[2])
deadline = time.monotonic() + 100
while time.monotonic() < deadline:
    if path.is_file():
        serial = path.read_text(errors="replace")
        if re.search(r"autorun3 std-exclusive exit=(?!0 ring3)\d+ ring3", serial):
            sys.exit("std-exclusive exited unsuccessfully; see serial.log")
        if re.search(r"gui first frame \(software\).*\n[\s\S]*vfs sync wrote [1-9]\d*", serial):
            break
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        sys.exit("QEMU exited before the workspace was synchronized")
    time.sleep(0.1)
else:
    sys.exit("Timed out waiting for the software frame and written VFS sync")

markers = ["CREATE_NEW_APPEND_BOUNDARY", "CREATE_NEW_LIVE_RENAME",
           "CREATE_NEW_LIVE_RENAME_WRITE", "CREATE_NEW_LIVE_RENAME_RESIZE",
           "SET_LEN_READ_ONLY", "SET_LEN_EXPLICIT_EXTEND",
           "CREATE_NEW_RENAME", "CREATE_NEW_UTF8", "CREATE_NEW_SLOT", "CREATE_NEW"]
region = serial.partition("ring3: fault-kill ok=true")[2]
end = "autorun3 std-exclusive exit=0 ring3"
if region.count(end) != 1:
    sys.exit("Missing or repeated successful ring-3 exit")
proof = region.split(end, 1)[0]
indices = []
for marker in markers:
    expected = "[app] ORB_UPSTREAM_STD_" + marker + "_PASS"
    if proof.count(expected) != 1:
        sys.exit(f"Missing or repeated ring-3 marker: {marker}")
    indices.append(proof.index(expected))
if indices != sorted(indices) or serial.count("autorun candidate /pkg/std-exclusive.orbpkg") != 1:
    sys.exit("Out-of-order fixture markers")
PY
cleanup
pid=
trap - EXIT
"$verifier" verify-std-exclusive-slot "$out/disk.img"
cmp "$packages" "$out/pkgs.img"
cmp "$efi" "$out/esp/EFI/BOOT/BOOTX64.EFI"
sha256sum -c "$out/input.sha"
echo "std-exclusive ring-3 and stopped-workspace check passed"
