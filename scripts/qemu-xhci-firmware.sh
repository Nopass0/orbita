#!/usr/bin/env bash
# Test read-only firmware reporting in an isolated q35/OVMF guest.
set -euo pipefail
if [[ $# != 4 && $# != 5 ]]; then
  echo "Usage: $0 PROBE_EFI OVMF_CODE OVMF_VARS NEW_OUTPUT [DEFAULT_EFI]" >&2
  exit 2
fi
# Invalid combinations would silently omit the requested observations.
for opt in ORBITA_XHCI_TABLE_AUDIT ORBITA_XHCI_PAT_AUDIT ORBITA_XHCI_MTRR_AUDIT ORBITA_XHCI_DUAL_ONLY; do
  case "${!opt:-0}" in
    0|1) ;;
    *) printf '%s must be 0 or 1\n' "$opt" >&2; exit 2 ;;
  esac
done
if [[ "${ORBITA_XHCI_PAT_AUDIT:-0}" == 1 && "${ORBITA_XHCI_TABLE_AUDIT:-0}" != 1 ]]; then
  echo "PAT audit requires the table audit" >&2
  exit 2
fi
if [[ "${ORBITA_XHCI_MTRR_AUDIT:-0}" == 1 && "${ORBITA_XHCI_PAT_AUDIT:-0}" != 1 ]]; then
  echo "MTRR audit requires the PAT audit" >&2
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
  local mode="$1" expected="$2" image="$3" devices=() pci_id="" bdf="" disk=() fw=() cpu=qemu64
  local d="$out/$mode"
  case "$mode" in
    present|relocated|port-shape|default|high-window|no-pat|no-mtrr|no-pat-mtrr)
      local slot=07 port_shape=""
      [[ "$mode" == port-shape ]] && port_shape=",p2=1,p3=2"
      [[ "$mode" == relocated ]] && slot=09
      [[ "$mode" == no-pat ]] && cpu=qemu64,-pat
      [[ "$mode" == no-mtrr ]] && cpu=qemu64,-mtrr
      [[ "$mode" == no-pat-mtrr ]] && cpu=qemu64,-pat,-mtrr
      devices=(-device "qemu-xhci,id=probe_xhci,bus=pcie.0,addr=0x$slot$port_shape" -device usb-kbd,bus=probe_xhci.0)
      pci_id="1b36:000d"
      bdf="0000:00:$slot.0"
      ;;
    dual-shape|dual-shape-swapped)
      local left='p2=1,p3=2' right='p2=2,p3=3'
      if [[ "$mode" == dual-shape-swapped ]]; then
        left='p2=2,p3=3'; right='p2=1,p3=2'
      fi
      devices=(-device "qemu-xhci,id=probe_left,bus=pcie.0,addr=0x07,$left"
               -device "qemu-xhci,id=probe_right,bus=pcie.0,addr=0x09,$right")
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
  if [[ "${ORBITA_XHCI_TABLE_AUDIT:-0}" == 1 ]]; then
    # The normal kernel installs its own CR3 when the disposable volume starts.
    truncate -s 16M "$d/scratch.img"
    disk=(-drive "file=$d/scratch.img,format=raw,if=none,id=orbitadisk"
          -device ich9-ahci,id=orbita_ahci -device ide-hd,drive=orbitadisk,bus=orbita_ahci.0)
    if [[ "$mode" == present || "$mode" == relocated || "$mode" == port-shape || "$mode" == dual-shape* || "$mode" == no-pat || "$mode" == no-mtrr || "$mode" == no-pat-mtrr ]]; then
      fw=(-fw_cfg name=opt/ovmf/X-PciMmio64Mb,string=0)
    fi
  fi
  "${qemu[@]}" -machine q35 -cpu "$cpu" -m 512 -smp 2 "${devices[@]}" "${disk[@]}" "${fw[@]}" \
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
  python3 -E - "$d/serial.log" "$expected" "$pci_id" "$bdf" "${ORBITA_XHCI_TABLE_AUDIT:-0}" "$mode" "${ORBITA_XHCI_PAT_AUDIT:-0}" "${ORBITA_XHCI_MTRR_AUDIT:-0}" <<'PY'
from pathlib import Path
import re
from sys import argv
log = Path(argv[1]).read_text(errors="replace")
probe = argv[2]
inventory = re.findall(r"^  pci xhci (\S+) ([0-9a-f]{4}:[0-9a-f]{4}) .*? \(inventory only\)$",
                       log, flags=re.MULTILINE)
address = argv[4]
reports = [line.strip() for line in log.splitlines() if "xhci firmware probe:" in line]
if argv[6] in ("dual-shape", "dual-shape-swapped"):
    # UEFI handle order is unspecified. Probe exactly one controller and
    # require its readout to match the geometry of the reported address.
    left, right = (5, 3) if argv[6] == "dual-shape-swapped" else (3, 5)
    count_by_address = {"0000:00:07.0": left, "0000:00:09.0": right}
    assert sorted(inventory) == [(bdf, "1b36:000d") for bdf in count_by_address], inventory
    assert len(reports) == 1, reports
    address = reports[0].rsplit(" bdf=", 1)[-1]
    assert address in count_by_address, reports
    probe = (
        "xhci firmware probe: 1b36:000d BAR0=16384 version=0100 slots=64 "
        f"interrupters=16 ports={count_by_address[address]} bdf={address}"
    )
else:
    assert [identity for _, identity in inventory] == ([argv[3]] if argv[3] else []), inventory
    if address:
        assert [found for found, _ in inventory] == [address], inventory
        if probe:
            probe += f" bdf={address}"
assert reports == ([probe] if probe else []), reports
handoff = f"xhci post-firmware: inventory=match bdf={address} (diagnostic only)" if probe and address else ""
assert [line for line in log.splitlines() if "xhci post-firmware:" in line] == (
    [handoff] if handoff else []
), log[-4000:]
markers = ([probe] if probe else []) + ["Orbita OS: boot services exited"]
if handoff:
    markers.append(handoff)
audit = [line for line in log.splitlines() if "xhci page-root audit:" in line]
if argv[5] == "1" and handoff:
    if argv[6] == "high-window":
        expected_audit = "xhci page-root audit: refused window shape"
    else:
        expected_audit = (
            f"xhci page-root audit: bdf={address} bytes=16384 selector=0 "
            "writable=[true, true] xd=[false, false] (table-only)"
        )
    assert audit == [expected_audit], audit
    assert log.index("paging: cr3 switched") < log.index(expected_audit), log[-4000:]
    markers.append(expected_audit)
else:
    assert not audit, audit
pat_reports = [line for line in log.splitlines() if "xhci PAT entry audit:" in line]
if argv[7] == "1" and argv[5] == "1" and handoff and argv[6] in ("present", "relocated", "port-shape", "dual-shape", "dual-shape-swapped", "no-pat", "no-mtrr", "no-pat-mtrr"):
    if argv[6] in ("no-pat", "no-pat-mtrr"):
        pat = "xhci PAT entry audit: unsupported CPU (no MSR read)"
    else:
        pat = "xhci PAT entry audit: selector=0 type=WriteBack (PAT only; effective type unknown)"
    assert pat_reports == [pat], pat_reports
    markers.append(pat)
else:
    assert not pat_reports, pat_reports
mtrr = [line for line in log.splitlines() if "xhci MTRR default audit:" in line]
# Missing PAT must short-circuit even when the MTRR feature is compiled in.
if argv[8] == "1" and pat_reports and argv[6] not in ("no-pat", "no-pat-mtrr"):
    assert len(mtrr) == 1, mtrr
    if argv[6] == "no-mtrr":
        assert mtrr[0] == "xhci MTRR default audit: unsupported CPU (no MTRR MSR read)", mtrr
    else:
        assert re.fullmatch(
            r"xhci MTRR default audit: enabled=(true|false) fixed_active=(true|false) "
            r"variable_capacity=\d+ fallback=(None|Some\((Uncacheable|WriteCombining|WriteThrough|WriteProtected|WriteBack)\)) "
            r"\(default only; effective type unknown\)", mtrr[0]
        ), mtrr
    markers.extend(mtrr)
else:
    assert not mtrr, mtrr
markers.append("gui first frame (software)")
assert all(log.count(marker) == 1 for marker in markers), log[-4000:]
assert [log.index(marker) for marker in markers] == sorted(log.index(marker) for marker in markers)
assert not any(marker in log for marker in ("PANIC:", "Exception Type"))
print(probe or "default EFI: no firmware probe", "→ software desktop")
PY
)
if [[ "${ORBITA_XHCI_DUAL_ONLY:-0}" == 1 ]]; then
  run dual-shape '' "$efi"
  run dual-shape-swapped '' "$efi"
  sha256sum -c "$out/sources.sha"
  exit 0
fi
run present 'xhci firmware probe: 1b36:000d BAR0=16384 version=0100 slots=64 interrupters=16 ports=8' "$efi"
run relocated 'xhci firmware probe: 1b36:000d BAR0=16384 version=0100 slots=64 interrupters=16 ports=8' "$efi"
# Different port geometry must be read from capabilities, not a default constant.
run port-shape 'xhci firmware probe: 1b36:000d BAR0=16384 version=0100 slots=64 interrupters=16 ports=3' "$efi"
run dual-shape '' "$efi"
if [[ "${ORBITA_XHCI_TABLE_AUDIT:-0}" == 1 ]]; then
  run high-window 'xhci firmware probe: 1b36:000d BAR0=16384 version=0100 slots=64 interrupters=16 ports=8' "$efi"
fi
if [[ "${ORBITA_XHCI_TABLE_AUDIT:-0}" == 1 && "${ORBITA_XHCI_PAT_AUDIT:-0}" == 1 ]]; then
  run no-pat 'xhci firmware probe: 1b36:000d BAR0=16384 version=0100 slots=64 interrupters=16 ports=8' "$efi"
fi
if [[ "${ORBITA_XHCI_MTRR_AUDIT:-0}" == 1 ]]; then
  run no-mtrr 'xhci firmware probe: 1b36:000d BAR0=16384 version=0100 slots=64 interrupters=16 ports=8' "$efi"
  run no-pat-mtrr 'xhci firmware probe: 1b36:000d BAR0=16384 version=0100 slots=64 interrupters=16 ports=8' "$efi"
fi
run absent 'xhci firmware probe: no QEMU xHCI controller' "$efi"
run foreign 'xhci firmware probe: no QEMU xHCI controller' "$efi"
if [[ -n "$default_efi" ]]; then
  run default '' "$default_efi"
fi
sha256sum -c "$out/sources.sha"
