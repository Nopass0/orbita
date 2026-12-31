#!/usr/bin/env bash
# Check two separate ring-3 processes in a single temporary QEMU VM.
set -euo pipefail
if [[ $# != 5 ]]; then
    echo "Usage: bash scripts/qemu-fd-smoke.sh EFI PACKAGE_IMG OVMF_CODE OVMF_VARS NEW_OUTPUT" >&2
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
# A standalone local test Ethernet peer supplies only the known fixture
# resolver. No SLIRP, forwarding, TAP, host DNS or external routes are needed.
here=$(cd "$(dirname "$0")" && pwd)
pid=
python3 -B "$here/orbita-fd-peer.py" "$out/peer.port" >"$out/peer.log" 2>&1 &
peer_pid=$!
cleanup() {
    for child in "$pid" "$peer_pid"; do
        [[ -n "$child" ]] || continue
        kill "$child" 2>/dev/null || true
        wait "$child" 2>/dev/null || true
    done
}
trap cleanup EXIT
for _ in {1..60}; do
    [[ -s "$out/peer.port" ]] && break
    kill -0 "$peer_pid" 2>/dev/null || break
    sleep .05
done
if [[ ! -s "$out/peer.port" ]]; then
    cat "$out/peer.log" >&2
    echo "The isolated FD fixture peer did not start" >&2
    exit 1
fi
peer_port=$(<"$out/peer.port")
[[ "$peer_port" =~ ^[0-9]{1,5}$ ]] && (( peer_port >= 1 && peer_port <= 65535 ))
network=(-netdev "socket,id=fixture_net,connect=127.0.0.1:$peer_port" -device e1000,netdev=fixture_net)
# Keep CPU entropy instructions off for both profiles. UEFI may itself use
# the virtio device, in which case the kernel never needs to bind it.
rng=()
if [[ "${ORBITA_FD_VIRTIO_RNG:-0}" == 1 ]]; then rng=(-device virtio-rng-pci); fi
"${qemu[@]}" -machine q35 -cpu qemu64,-rdrand,-rdseed -m 512 -smp 2 "${rng[@]}" \
  -drive "file=$out/disk.img,format=raw,if=none,id=orbitadisk" -device ich9-ahci,id=orbita_ahci \
  -device ide-hd,drive=orbitadisk,bus=orbita_ahci.0 \
  -drive "file=$out/pkgs.img,format=raw,if=none,id=orbitapkg" -device ide-hd,drive=orbitapkg,bus=orbita_ahci.1 \
  -drive "if=pflash,format=raw,readonly=on,file=$code" \
  -drive "if=pflash,format=raw,file=$out/vars.fd" -drive "format=raw,file=fat:rw:$out/esp" \
  -display none -monitor none -serial "file:$out/serial.log" "${network[@]}" -no-reboot > "$out/qemu.log" 2>&1 &
pid=$!
terminal_marker='autorun3 cpp-hello exit='
if [[ "${ORBITA_FD_WITH_RUST:-0}" == 1 ]]; then terminal_marker='gui first frame (software)'; fi
for _ in {1..160}; do
    if ! kill -0 "$pid" 2>/dev/null; then cat "$out/qemu.log" >&2; break; fi
    if grep -Fq "$terminal_marker" "$out/serial.log" 2>/dev/null; then break; fi
    sleep .5
done
python3 - "$out/serial.log" "${ORBITA_FD_WITH_RUST:-0}" "${ORBITA_FD_VIRTIO_RNG:-0}" <<'PY'
import re
from pathlib import Path
from sys import argv

log = Path(argv[1]).read_text(errors="replace")
expected = [
    "c-sdk fd: exact chunks, EOF and descriptor limit",
    "autorun3 c-hello exit=23 ring3",
    "cpp-sdk fd: fresh chunk and EOF",
    "cpp-sdk fd: prior process token rejected and slots reclaimed",
    "autorun3 cpp-hello exit=27 ring3",
]
for marker in expected:
    assert log.count(marker) == 1, (marker, log[-5000:])
assert [log.index(s) for s in expected] == sorted(log.index(s) for s in expected)
assert not any(fault in log for fault in ("PANIC:", "Orbita OS panic", "Exception Type"))
# The same packages are briefly exercised before entering ring 3. Only
# accept the feature messages between the real ring-3 start and exit.
legacy, guest = log.split("ring3: fault-kill ok=true", 1)
assert log.count('autorun parsed wait-child auto=Some("0")') == 1
assert "autorun3 wait-child" not in guest
seeded = "Orbita OS: TLS entropy from " in legacy
assert seeded != ("Orbita OS: no secure entropy, HTTPS disabled" in legacy)
if argv[3] == "1":
    assert seeded, "virtio-rng enabled but no usable entropy"
entropy = "guarded getrandom and getentropy passed" if seeded else "kernel source unavailable"
device = "available" if seeded else "unavailable"
assert [line for line in guest.splitlines() if line.startswith("[app] cpp-sdk random_device:")] == [
    f"[app] cpp-sdk random_device: secure source {device}"
]
for lang, package, status in (("c", "c-hello", 23), ("cpp", "cpp-hello", 27)):
    prefix = f"[app] {lang}-sdk entropy: "
    for phase in (legacy, guest):
        assert [line for line in phase.splitlines() if line.startswith(prefix)] == [prefix + entropy], package
    assert legacy.splitlines().count(f"Orbita OS: autorun {package} exit={status}") == 1, package
    marker = f"[app] {lang}-sdk assert: repeated inclusion and NDEBUG"
    assert guest.count(marker) == 1, (marker, guest)
    start = guest.index(marker)
    end = guest.index(f"autorun3 {package} exit={status} ring3")
    assert start < end
    assert guest[start:end].splitlines().count("[app] exit ring3 code=42") == 2, package
print(f"Verified getrandom, getentropy and random_device with kernel source {device}")
position = 0
for marker in ("[app] c-sdk stdlib: fixed-C-locale wide conversion",
               "[app] c-sdk wchar: restartable ASCII conversion",
               "[app] c-sdk wchar: restartable ASCII strings",
               "[app] c-sdk wchar: ASCII byte, wide strings and bounded searches",
               "[app] c-sdk wchar: fixed C collation and exact wide keys",
               "[app] c-sdk wchar: interleaved token cursors and variable separators",
               "[app] c-sdk wchar: guarded copy, concat and overlap",
               "[app] c-sdk wctype: fixed ASCII classes and case mapping",
               "[app] c-sdk wctype: named ASCII descriptors",
               "[app] c-sdk locale: fixed C categories and formatting conventions",
               "[app] c-sdk wchar: integer bases, boundaries and end pointers",
               "[app] c-sdk stdlib: shorthand decimal conversions",
               "[app] c-sdk string: copy, padding and bounded concatenation",
               "[app] c-sdk string: C locale collation and length-only transform",
               "[app] c-sdk string: in-place tokenization and sequence reset",
               "[app] c-sdk strings: case comparison in the C locale",
               "[app] c-sdk string: copy returns exact destination end",
               "[app] c-sdk string: bounded byte length",
               "[app] c-sdk string: independent byte token cursors",
               "[app] c-sdk string: split preserves empty fields",
               "[app] c-sdk string: size-bounded copy and append",
               "[app] c-sdk string: reverse bytes and terminator fallback",
               "[app] c-sdk string: bounded binary and ASCII subsequences",
               "[app] c-sdk heap: checked arrays and aligned output",
               "[app] c-sdk stdlib: seeded deterministic rand and default reset",
               "[app] c-sdk string: bounded delimiter copy and untouched tail",
               "[app] c-sdk string: explicit fill preserved",
               "[app] c-sdk string: owned duplication, ENOMEM and heap recovery",
               "[app] c-sdk time: monotonic milliseconds advanced",
               "[app] c-sdk time: UTC calendar and wide difference",
               "[app] c-sdk time: RTC epoch seconds, C11 UTC and CLOCK_REALTIME",
               "[app] c-sdk time: clock_getres verified",
               "[app] c-sdk time: timespec_getres verified",
               "[app] c-sdk unistd: sleep confirmed by monotonic ticks",
               "[app] c-sdk time: bounded calendar text",
               "[app] c-sdk time: bounded strftime subset",
               "[app] c-sdk time: calendar week boundaries",
               "[app] c-sdk time: fixed C locale formats",
               "[app] c-sdk stdlib: signed integer magnitude and quotient/remainder",
               "[app] c-sdk atomics: load, exchange, CAS, fetch and flag",
               "[app] c-sdk inttypes: greatest-width conversion and arithmetic",
               "[app] c-sdk stdio: bounded integer and byte formatting",
               "[app] c-sdk stdio: sequential binary output and truncation",
               "[app] c-sdk stdio: append creates and preserves exact cursor",
               "[app] c-sdk stdio: binary streams, EOF, errors and slot reuse",
               "[app] c-sdk stdio: bounded lines, pushback and unchanged file",
               "[app] c-sdk stdio: 4 KiB line, binary tail and reopen",
               "[app] c-sdk stdio: logical seek and tell with unchanged bytes",
               "[app] c-sdk stdio: saved position, rewind and same-file stream",
               "[app] c-sdk stat: exact size, types and permission metadata",
               "[app] c-sdk stdio paths: rename and remove exact bytes",
               "autorun3 c-hello exit=23 ring3",
               "[app] cpp-sdk stdlib: fixed-C-locale wide conversion",
               "[app] cpp-sdk wchar: restartable ASCII conversion",
               "[app] cpp-sdk wchar: restartable ASCII strings",
               "[app] cpp-sdk wchar: ASCII byte, wide strings and bounded searches",
               "[app] cpp-sdk wchar: fixed C collation and exact wide keys",
               "[app] cpp-sdk wchar: interleaved token cursors and variable separators",
               "[app] cpp-sdk wchar: guarded copy, concat and overlap",
               "[app] cpp-sdk wctype: fixed ASCII classes and case mapping",
               "[app] cpp-sdk wctype: named ASCII descriptors",
               "[app] cpp-sdk locale: fixed C categories and formatting conventions",
               "[app] cpp-sdk wchar: integer bases, boundaries and end pointers",
               "[app] cpp-sdk stdlib: shorthand decimal conversions",
               "[app] cpp-sdk string: copy, padding and bounded concatenation",
               "[app] cpp-sdk string: C locale collation and length-only transform",
               "[app] cpp-sdk string: in-place tokenization and sequence reset",
               "[app] cpp-sdk strings: case comparison in the C locale",
               "[app] cpp-sdk string: copy returns exact destination end",
               "[app] cpp-sdk string: bounded byte length",
               "[app] cpp-sdk string: independent byte token cursors",
               "[app] cpp-sdk string: split preserves empty fields",
               "[app] cpp-sdk string: size-bounded copy and append",
               "[app] cpp-sdk string: reverse bytes and terminator fallback",
               "[app] cpp-sdk string: bounded binary and ASCII subsequences",
               "[app] cpp-sdk heap: checked arrays and aligned output",
               "[app] cpp-sdk stdlib: seeded deterministic rand and default reset",
               "[app] cpp-sdk string: bounded delimiter copy and untouched tail",
               "[app] cpp-sdk string: explicit fill preserved",
               "[app] cpp-sdk string: owned duplication, ENOMEM and heap recovery",
               "[app] cpp-sdk time: monotonic milliseconds advanced",
               "[app] cpp-sdk time: UTC calendar and wide difference",
               "[app] cpp-sdk time: RTC epoch seconds, C11 UTC and CLOCK_REALTIME",
               "[app] cpp-sdk time: clock_getres verified",
               "[app] cpp-sdk time: timespec_getres verified",
               "[app] cpp-sdk time: bounded calendar text",
               "[app] cpp-sdk time: bounded strftime subset",
               "[app] cpp-sdk time: calendar week boundaries",
               "[app] cpp-sdk time: fixed C locale formats",
               "[app] cpp-sdk stdlib: signed integer magnitude and quotient/remainder",
               "[app] cpp-sdk atomics: load, exchange, CAS, fetch and flag",
               "[app] cpp-sdk inttypes: greatest-width conversion and arithmetic",
               "[app] cpp-sdk stdio: bounded integer and byte formatting",
               "[app] cpp-sdk stdio: sequential binary output and truncation",
               "[app] cpp-sdk stdio: append creates and preserves exact cursor",
               "[app] cpp-sdk stdio: binary streams, EOF, errors and slot reuse",
               "[app] cpp-sdk stdio: bounded lines, pushback and unchanged file",
               "[app] cpp-sdk stdio: 4 KiB line, binary tail and reopen",
               "[app] cpp-sdk stdio: logical seek and tell with unchanged bytes",
               "[app] cpp-sdk stdio: saved position, rewind and same-file stream",
               "[app] cpp-sdk stat: exact size, types and permission metadata",
               "[app] cpp-sdk stdio paths: rename and remove exact bytes",
               "autorun3 cpp-hello exit=27 ring3"):
    assert guest.count(marker) == 1, (marker, guest[-5000:])
    position = guest.index(marker, position) + len(marker)
print("Verified C and C++ bounded delimiter copy and untouched tail in ring 3")
print("Verified C and C++ explicit fills in ring 3")
print("Verified C and C++ owned duplication, ENOMEM and heap recovery in ring 3")
print("Verified C and C++ restartable ASCII conversion in ring 3")
print("Verified C and C++ restartable ASCII strings in ring 3")
print("Verified C and C++ fixed C wide collation in ring 3")
print("Verified C and C++ wide integer conversion in ring 3")
print("Verified C and C++ fixed locale selection and formatting in ring 3")
print("Verified C and C++ named wide classifiers and transformations in ring 3")
print("Verified C and C++ shorthand decimal conversions in ring 3")
print("Verified C and C++ string copy, padding and bounded concatenation in ring 3")
print("Verified C and C++ fixed-C-locale collation and transform sizing in ring 3")
print("Verified C and C++ in-place tokenization and restart in ring 3")
print("Verified greatest-width C and C++ conversions and arithmetic in ring 3")
print("Verified integer quotient/remainder and live read-only stdio (including lines and pushback) in native C and C++ ring 3")
print("Verified C and C++ bounded integer and byte formatting in native ring 3")
print("Verified atomics explicitly in both native ring-3 packages")
print("Verified sequential C and C++ ring 3, exact bytes, append cursors, EOF and restored descriptor budget")
if argv[2] == "1":
    for package in ("calculator", "hello", "serde-smoke", "sysinfo", "c-hello", "cpp-hello"):
        assert log.count(f"autorun candidate /pkg/{package}.orbpkg") == 1, package
    for package in ("calculator", "hello", "serde-smoke", "sysinfo"):
        assert log.count(f"autorun3 {package} exit=0 ring3") == 1, package
    assert legacy.splitlines().count("Orbita OS: user vector state avx=false avx2=false xcr0=off") == 1
    assert guest.count("[app] fork-probe: timer child=") == 1
    assert [s for s in guest.splitlines() if s.startswith("[app] fork-probe: AVX_STATE_")] == [
        "[app] fork-probe: AVX_STATE_SKIP"
    ]
    assert guest.count("autorun3 fork-probe exit=0 ring3") == 1
    gate = "[app] fork-probe: waitpid gate released after EINTR, exit=43"
    signal_done = "[app] fork-probe: async SIGALRM EINTR/SA_RESTART waitpid kill cpu-loop ok"
    assert guest.count(gate) == 1 and guest.count(signal_done) == 1
    assert guest.index(gate) < guest.index(signal_done) < guest.index("autorun3 fork-probe exit=0 ring3")
    assert guest.count("exec-probe: FD_CLOEXEC shared offset pipe locks ok") == 1
    assert guest.count("autorun3 exec-probe exit=0 ring3") == 1
    assert guest.count("[app] fork-probe: COW three generations ok") == 1
    assert guest.count("[app] fork-probe: groups sessions adoption kill SIGCHLD SIGPIPE ok") == 1
    assert guest.count("[app] fork-probe: SIGSTOP SIGCONT WUNTRACED WCONTINUED ok") == 1
    assert guest.count("[app] fork-probe: orphan survived root exit") == 1
    # Each fork clones PML4, PDPT, PD, then one PT per 512 app pages.
    # Read the region size from the kernel so both 8 and 16 MiB images work.
    regions = re.findall(r"ring3: user address space ready .*?, (\d+) USER pages at ", log)
    assert len(regions) == 1, regions
    pages = int(regions[0])
    assert pages >= 2048 and pages % 512 == 0, pages
    forks = [line for line in guest.splitlines() if line.startswith("cow: fork ")]
    assert len(forks) >= 6, forks
    assert set(forks) == {f"cow: fork tables={3 + pages // 512} shared={pages}"}, forks
    reports = [line.split() for line in guest.splitlines() if line.startswith("cow: copies=")]
    assert len(reports) >= 2, reports
    for report in reports:
        stats = dict(item.split("=") for item in report[1:])
        assert stats["frames_restored"] == "true", report
        assert 0 < int(stats["copies"]) < pages, report
    assert any(int(row[2].split("=")[1]) > 0 for row in reports)
    print("Verified timer preemption, COW isolation, frame reclamation and exec in ring 3")
    assert log.count("gui first frame (software)") == 1
    print("Verified six named packages across FAT directory clusters, ring-3 exit and GOP desktop")
PY
for probe in A AAAA PTR4 PTR6; do
    if [[ "$(grep -Fxc "FD_FIXTURE_DNS_ANSWER $probe" "$out/peer.log")" != 2 ]]; then
        cat "$out/peer.log" >&2
        echo "Expected two separate C/C++ DNS responses for $probe" >&2
        exit 1
    fi
done
echo "Verified independent C and C++ IPv4 and IPv6 lookups in both directions"
sha256sum -c "$out/sources.sha"
