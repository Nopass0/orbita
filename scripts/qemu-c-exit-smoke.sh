#!/usr/bin/env bash
# Check ring-3-only C/C++ exit fixtures in a fresh temporary QEMU VM.
set -euo pipefail
if [[ $# != 5 ]]; then
    echo "Usage: bash scripts/qemu-c-exit-smoke.sh EFI PACKAGE_IMG OVMF_CODE OVMF_VARS NEW_OUTPUT" >&2
    exit 2
fi
efi="$(realpath "$1")"; packages="$(realpath "$2")"
code="$(realpath "$3")"; vars="$(realpath "$4")"
mkdir "$5"; out="$(realpath "$5")"
mkdir -p "$out/esp/EFI/BOOT"
cp "$efi" "$out/esp/EFI/BOOT/BOOTX64.EFI"
cp "$packages" "$out/pkgs.img"
cp "$vars" "$out/vars.fd"
printf 'fs0:\\EFI\\BOOT\\BOOTX64.EFI\n' > "$out/esp/startup.nsh"
python3 -B "$(dirname "$0")/orbita_disk.py" "$out/disk.img" 16
sha256sum "$efi" "$packages" "$code" "$vars" > "$out/sources.sha"
qemu=("${QEMU_BIN:-qemu-system-x86_64}")
if [[ -n "${QEMU_DATA:-}" ]]; then qemu+=(-L "$QEMU_DATA"); fi
"${qemu[@]}" -machine q35 -cpu qemu64 -m 512 -smp 2 \
  -drive "file=$out/disk.img,format=raw,if=none,id=orbitadisk" -device ich9-ahci,id=orbita_ahci \
  -device ide-hd,drive=orbitadisk,bus=orbita_ahci.0 \
  -drive "file=$out/pkgs.img,format=raw,if=none,id=orbitapkg" -device ide-hd,drive=orbitapkg,bus=orbita_ahci.1 \
  -drive "if=pflash,format=raw,readonly=on,file=$code" \
  -drive "if=pflash,format=raw,file=$out/vars.fd" -drive "format=raw,file=fat:rw:$out/esp" \
  -display none -monitor none -serial "file:$out/serial.log" -net none -no-reboot > "$out/qemu.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
for _ in {1..160}; do
    if ! kill -0 "$pid" 2>/dev/null; then cat "$out/qemu.log" >&2; break; fi
    if grep -Fq 'gui first frame (software)' "$out/serial.log" 2>/dev/null; then break; fi
    sleep .5
done
python3 - "$out/serial.log" <<'PY'
from pathlib import Path
from sys import argv

log = Path(argv[1]).read_text(errors="strict")
before, marker, after = log.partition("ring3: fault-kill ok=true")
assert marker and "gui first frame (software)" in after, log[-4000:]
assert not any(fault in log for fault in ("PANIC:", "Orbita OS panic", "Exception Type"))
lines = after.splitlines()
suites = (
    ("exit-c", 23, ("returning", "install", "newest", "oldest")),
    ("exit-cpp", 27, ("construct", "calling exit", "reenter", "oldest", "destroy")),
    ("exit-fast", 29, ("calling _Exit",)),
)
for package, status, messages in suites:
    prefix = f"[app] {package}: "
    assert prefix not in before, f"{package} executed before ring 3"
    actual = [line for line in lines if line.startswith(prefix)]
    expected = [prefix + message for message in messages]
    assert actual == expected, (package, actual, expected)
    exit_line = f"Orbita OS: autorun3 {package} exit={status} ring3"
    assert lines.count(exit_line) == 1, (exit_line, log[-4000:])
    assert max(map(lines.index, expected)) < lines.index(exit_line), package
print("C_EXIT_SMOKE_PASS (C 23, C++ 27, _Exit 29)")
PY
sha256sum -c "$out/sources.sha"
