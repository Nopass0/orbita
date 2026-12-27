#!/usr/bin/env bash
# Check the real guest's language/theme setting, SDK snapshot and disk restore.
set -euo pipefail
if [[ $# != 5 ]]; then
    echo "Usage: $0 EFI PACKAGE_IMG OVMF_CODE OVMF_VARS NEW_OUTPUT" >&2
    exit 2
fi
efi=$(realpath "$1"); package=$(realpath "$2"); code=$(realpath "$3"); vars=$(realpath "$4")
[[ -f "$efi" && -f "$package" && -f "$code" && -f "$vars" ]]
mkdir "$5"; out=$(realpath "$5")
scripts=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$out/esp/EFI/BOOT"
cp "$efi" "$out/esp/EFI/BOOT/BOOTX64.EFI"
cp "$package" "$out/packages.img"
printf 'fs0:\\EFI\\BOOT\\BOOTX64.EFI\n' >"$out/esp/startup.nsh"
verifier="$(dirname "$scripts")/target/release/examples/gui_workflow_disk"
[[ -x "$verifier" ]] || { echo "Build the gui_workflow_disk example first" >&2; exit 2; }
"$verifier" seed-appearance "$out/disk.img"
sha256sum "$efi" "$package" "$code" "$vars" >"$out/sources.sha"
qemu=("${QEMU_BIN:-qemu-system-x86_64}")
if [[ -n "${QEMU_DATA:-}" ]]; then qemu+=(-L "$QEMU_DATA"); fi
base=(-machine q35 -accel tcg -cpu qemu64 -m 512 -smp 2 -display none -nic none -no-reboot
      -drive "file=$out/disk.img,format=raw,if=none,id=orbitadisk" -device ich9-ahci,id=orbita_ahci
      -device ide-hd,drive=orbitadisk,bus=orbita_ahci.0
      -drive "file=$out/packages.img,format=raw,if=none,id=orbitapkg" -device ide-hd,drive=orbitapkg,bus=orbita_ahci.1
      -drive "if=pflash,format=raw,readonly=on,file=$code"
      -drive "format=raw,file=fat:rw:$out/esp")
cp "$vars" "$out/vars-first.fd"
# The final 22 characters are paced by guest frames, including spaces.
timeout 420 python3 "$scripts/gui-smoke.py" --serial "$out/first.log" --output "$out/first" \
    --capture-terminal --appearance-session --qemu "${qemu[@]}" "${base[@]}" \
    -drive "if=pflash,format=raw,file=$out/vars-first.fd" -serial "file:$out/first.log"
cp "$vars" "$out/vars-second.fd"
"${qemu[@]}" "${base[@]}" -drive "if=pflash,format=raw,file=$out/vars-second.fd" \
    -serial "file:$out/second.log" -monitor none >"$out/qemu-second.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
for _ in {1..160}; do
    kill -0 "$pid" 2>/dev/null || { cat "$out/qemu-second.log" >&2; exit 1; }
    if grep -aFq 'gui first frame (software)' "$out/second.log" 2>/dev/null; then break; fi
    sleep .5
done
python3 - "$out" <<'PY'
from pathlib import Path
import sys
root = Path(sys.argv[1])
first = (root / "first.log").read_text(errors="replace")
second = (root / "second.log").read_text(errors="replace")
marker = "ring3: fault-kill ok=true"
assert marker in first and marker in second
first = first.split(marker, 1)[1]
second = second.split(marker, 1)[1]
for term in ("[app] appearance SDK: theme=dark lang=ru revision=0",
             "[app] appearance SDK: theme=light lang=en revision=2",
             "Orbita OS: app sysinfo exited with code 0",
             "desktop: builtin settings opened section=language window=",
             "Orbita OS: appearance saved"):
    assert term in first, term
assert "[app] appearance SDK: theme=light lang=en revision=1" in second
override = "[app] appearance SDK override: independent, inherited and reset correctly"
assert first.count(override) >= 2, "expected initial and updated app-local verification"
assert second.count(override) == 1, "expected one app-local verification after fresh boot"
assert "autorun3 sysinfo exit=0 ring3" in second
assert "gui first frame (software)" in second
assert not any(tag in first + second for tag in ("PANIC:", "Orbita OS panic", "Exception Type",
                                                "Orbita OS: allocation failure"))
print("Verified native SDK appearance, app-local overrides and persisted settings on a fresh boot")
PY
sha256sum -c "$out/sources.sha"
