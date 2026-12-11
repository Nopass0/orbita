#!/usr/bin/env bash
# Test read-only firmware reporting in an isolated q35/OVMF guest.
set -euo pipefail
if [[ $# != 4 && $# != 5 ]]; then
  echo "Usage: $0 PROBE_EFI OVMF_CODE OVMF_VARS NEW_OUTPUT [DEFAULT_EFI]" >&2
  exit 2
fi
efi="$(realpath "$1")"; code="$(realpath "$2")"; vars="$(realpath "$3")"
sources=("$efi" "$code" "$vars")
default_efi=""
if [[ $# == 5 ]]; then
  default_efi="$(realpath "$5")"
  sources+=("$default_efi")
fi
mkdir "$4"; out="$(realpath "$4")"
sha256sum "${sources[@]}" >"$out/sources.sha"
qemu=("${QEMU_BIN:-qemu-system-x86_64}")
if [[ -n "${QEMU_DATA:-}" ]]; then qemu+=(-L "$QEMU_DATA"); fi
run() (
  local mode="$1" expected="$2" image="$3" devices=() pci_id="" bdf=""
  local d="$out/$mode"
  case "$mode" in
    present|relocated|default)
      local slot=07
      [[ "$mode" == relocated ]] && slot=09
      devices=(-device "qemu-xhci,id=probe_xhci,bus=pcie.0,addr=0x$slot" -device usb-kbd,bus=probe_xhci.0)
      pci_id="1b36:000d"
      bdf="0000:00:$slot.0"
      ;;
    foreign)
      devices=(-device nec-usb-xhci,id=probe_xhci -device usb-kbd,bus=probe_xhci.0)
      pci_id="1033:0194"
      ;;
    absent) ;;
    *) return 2 ;;
  esac
  mkdir -p "$d/esp/EFI/BOOT"
  cp "$image" "$d/esp/EFI/BOOT/BOOTX64.EFI"
  cp "$vars" "$d/vars.fd"
  "${qemu[@]}" -machine q35 -cpu qemu64 -m 512 -smp 2 "${devices[@]}" \
    -drive "if=pflash,format=raw,readonly=on,file=$code" \
    -drive "if=pflash,format=raw,file=$d/vars.fd" \
    -drive "format=raw,file=fat:rw:$d/esp" -display none -monitor none \
    -net none -serial "file:$d/serial.log" -no-reboot >"$d/qemu.log" 2>&1 &
  local pid=$!
  trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
  for _ in {1..240}; do
    kill -0 "$pid" 2>/dev/null || break
    grep -Fq 'gui first frame (software)' "$d/serial.log" 2>/dev/null && break
    sleep .25
  done
  python3 - "$d/serial.log" "$expected" "$pci_id" "$bdf" <<'PY'
from pathlib import Path
import re
from sys import argv
log = Path(argv[1]).read_text(errors="replace")
probe = argv[2]
inventory = re.findall(r"^  pci xhci (\S+) ([0-9a-f]{4}:[0-9a-f]{4}) .*? \(inventory only\)$",
                       log, flags=re.MULTILINE)
assert [identity for _, identity in inventory] == ([argv[3]] if argv[3] else []), inventory
if argv[4]:
    assert [address for address, _ in inventory] == [argv[4]], inventory
    if probe:
        probe += f" bdf={argv[4]}"
reports = [line.strip() for line in log.splitlines() if "xhci firmware probe:" in line]
assert reports == ([probe] if probe else []), reports
handoff = f"xhci post-firmware: inventory=match bdf={argv[4]} (diagnostic only)" if probe and argv[4] else ""
assert [line for line in log.splitlines() if "xhci post-firmware:" in line] == (
    [handoff] if handoff else []
), log[-4000:]
markers = ([probe] if probe else []) + ["Orbita OS: boot services exited"]
if handoff:
    markers.append(handoff)
markers.append("gui first frame (software)")
assert all(log.count(marker) == 1 for marker in markers), log[-4000:]
assert [log.index(marker) for marker in markers] == sorted(log.index(marker) for marker in markers)
assert "PANIC:" not in log
print(probe or "default EFI: no firmware probe", "→ software desktop")
PY
)
run present 'xhci firmware probe: 1b36:000d BAR0=16384 version=0100 slots=64 interrupters=16 ports=8' "$efi"
run relocated 'xhci firmware probe: 1b36:000d BAR0=16384 version=0100 slots=64 interrupters=16 ports=8' "$efi"
run absent 'xhci firmware probe: no QEMU xHCI controller' "$efi"
run foreign 'xhci firmware probe: no QEMU xHCI controller' "$efi"
if [[ -n "$default_efi" ]]; then
  run default '' "$default_efi"
fi
sha256sum -c "$out/sources.sha"
