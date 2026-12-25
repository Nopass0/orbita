#!/usr/bin/env python3
"""Check the trusted freestanding C-family fixture's package and guest serial log."""

import argparse
from pathlib import Path
import struct

PACKAGE = struct.Struct("<8sHHIII")
EXEC_HEADER = struct.Struct("<16sHHIQQQIHHHHHH")
PROGRAM_HEADER = struct.Struct("<IIQQQQQQ")
IMAGE_BASE = 0x1000_0000
IMAGE_LIMIT = 0x1008_0000
GUEST_MARKERS = (
    "c-sdk smoke: native freestanding C",
    "c-sdk fs smoke: binary roundtrip, short buffer, empty and missing",
    "c-sdk string smoke: copy, overlapping move, fill and compare",
    "c-sdk stdlib: fixed-C-locale wide conversion",
    "c-sdk wchar: restartable ASCII conversion",
    "c-sdk wchar: ASCII byte, wide strings and bounded searches",
    "c-sdk wchar: fixed C collation and exact wide keys",
    "c-sdk wchar: interleaved token cursors and variable separators",
    "c-sdk wchar: guarded copy, concat and overlap",
    "c-sdk wctype: fixed ASCII classes and case mapping",
    "c-sdk wctype: named ASCII descriptors",
    "c-sdk locale: fixed C categories and formatting conventions",
    "c-sdk wchar: integer bases, boundaries and end pointers",
    "c-sdk stdlib: shorthand decimal conversions",
    "c-sdk string: copy, padding and bounded concatenation",
    "c-sdk string: C locale collation and length-only transform",
    "c-sdk string: in-place tokenization and sequence reset",
    "c-sdk strings: case comparison in the C locale",
    "c-sdk string: copy returns exact destination end",
    "c-sdk string: bounded byte length",
    "c-sdk string: independent byte token cursors",
    "c-sdk string: split preserves empty fields",
    "c-sdk string: size-bounded copy and append",
    "c-sdk string: reverse bytes and terminator fallback",
    "c-sdk string: bounded binary and ASCII subsequences",
    "c-sdk heap: checked arrays and aligned output",
    "c-sdk time: bounded calendar text",
    "c-sdk time: bounded strftime subset",
    "c-sdk time: calendar week boundaries",
    "c-sdk time: fixed C locale formats",
    "c-sdk time: local calendar, mktime and ctime",
    "c-sdk time: RTC epoch seconds, C11 UTC and CLOCK_REALTIME",
    "c-sdk stdio: printf, puts, perror and stream output",
    "c-sdk printf: 42 console 0x2a",
    "c-sdk puts: line",
    "c-sdk perror: File not found",
    "c-sdk inttypes: greatest-width conversion and arithmetic",
    "c-sdk math: rounding, remainder, root and classes",
    "c-sdk math transcendental: exp, log, pow and trig",
    "c-sdk math long double: x87 extended rounding and functions",
    "c-sdk complex: arithmetic, magnitude and transcendental core",
    "c-sdk threads: cooperative create, join, mutex, condvar and once",
    "c-sdk unistd: descriptor read, seek, close and access",
    "c-sdk: stat, rename, environment, scandir and wide copies",
    "c-sdk dirent: directory stream and entry types",
    "c-sdk atomics: load, exchange, CAS, fetch and flag",
    "c-sdk uchar: UTF-16 and UTF-32 ASCII conversions",
    "c-sdk scanf: integers, scansets, %n and file stream",
    "c-sdk wchar io: byte streams, pushback and EOF",
    "c-sdk wprintf: wide formatting and stream output",
    "c-sdk wprintf: console 9",
    "c-sdk setjmp/signal: non-local jumps and synchronous handlers",
    "c-sdk strtod: decimal, hex, end pointer and range",
    "c-sdk ctype: C locale bytes and case",
    "c-sdk file errno: missing, short buffer and exact bytes",
    "c-sdk fs stat: exact size, directory kind and errors",
    "autorun c-hello exit=23",
    "c-sdk stat: exact size, types and permission metadata",
    "c-sdk stdio paths: rename and remove exact bytes",
    "autorun3 c-hello exit=23 ring3",
    "gui first frame (software)",
)


CPP_MARKERS = (
    "cpp-sdk smoke: template and binary file",
    "cpp-sdk string smoke: C linkage",
    "cpp-sdk stdlib: fixed-C-locale wide conversion",
    "cpp-sdk wchar: restartable ASCII conversion",
    "cpp-sdk wchar: ASCII byte, wide strings and bounded searches",
    "cpp-sdk wchar: fixed C collation and exact wide keys",
    "cpp-sdk wchar: interleaved token cursors and variable separators",
    "cpp-sdk wchar: guarded copy, concat and overlap",
    "cpp-sdk wctype: fixed ASCII classes and case mapping",
    "cpp-sdk wctype: named ASCII descriptors",
    "cpp-sdk locale: fixed C categories and formatting conventions",
    "cpp-sdk wchar: integer bases, boundaries and end pointers",
    "cpp-sdk stdlib: shorthand decimal conversions",
    "cpp-sdk string: copy, padding and bounded concatenation",
    "cpp-sdk string: C locale collation and length-only transform",
    "cpp-sdk string: in-place tokenization and sequence reset",
    "cpp-sdk strings: case comparison in the C locale",
    "cpp-sdk string: copy returns exact destination end",
    "cpp-sdk string: bounded byte length",
    "cpp-sdk string: independent byte token cursors",
    "cpp-sdk string: split preserves empty fields",
    "cpp-sdk string: size-bounded copy and append",
    "cpp-sdk string: reverse bytes and terminator fallback",
    "cpp-sdk string: bounded binary and ASCII subsequences",
    "cpp-sdk heap: checked arrays and aligned output",
    "cpp-sdk time: bounded calendar text",
    "cpp-sdk time: bounded strftime subset",
    "cpp-sdk time: calendar week boundaries",
    "cpp-sdk time: fixed C locale formats",
    "cpp-sdk time: local calendar, mktime and ctime",
    "cpp-sdk time: RTC epoch seconds, C11 UTC and CLOCK_REALTIME",
    "cpp-sdk inttypes: greatest-width conversion and arithmetic",
    "cpp-sdk math: rounding, remainder, root and classes",
    "cpp-sdk math transcendental: exp, log, pow and trig",
    "cpp-sdk math long double: x87 extended rounding and functions",
    "cpp-sdk scanf: integers, scansets, %n and file stream",
    "cpp-sdk wchar io: byte streams, pushback and EOF",
    "cpp-sdk wprintf: wide formatting and stream output",
    "cpp-sdk setjmp/signal: non-local jumps and synchronous handlers",
    "cpp-sdk strtod: decimal, hex, end pointer and range",
    "cpp-sdk atomics: load, exchange, CAS, fetch and flag",
    "cpp-sdk uchar: UTF-16 and UTF-32 ASCII conversions",
    "cpp-sdk ctype: C locale bytes and case",
    "cpp-sdk file errno: missing, short buffer and exact bytes",
    "cpp-sdk fstream: file input, output and append",
    "cpp-sdk stl containers: set, multiset, deque, list, bitset, adapters, numeric, iterator and limits",
    "autorun cpp-hello exit=27",
    "cpp-sdk stat: exact size, types and permission metadata",
    "cpp-sdk stdio paths: rename and remove exact bytes",
    "autorun3 cpp-hello exit=27 ring3",
    "gui first frame (software)",
)


def require(condition, message):
    """Reject a failed fixture check with its explanation."""
    if not condition:
        raise ValueError(message)


def check_package(package, name=b"c-hello"):
    """Check ORBEXEC bytes, auto=0, and a static x86-64 executable in the app region."""
    magic, version, flags, abi, manifest_len, elf_len = PACKAGE.unpack_from(package)
    require((magic, version, flags, abi) == (b"ORBEXEC\0", 1, 0, 1), "unexpected ORBEXEC header")
    elf_offset = PACKAGE.size + manifest_len
    require(elf_offset + elf_len == len(package), "incorrect ORBEXEC length")
    manifest = package[PACKAGE.size:elf_offset].splitlines()
    for line in (b"name=" + name, b"entry=orb_main", b"base=0x10000000", b"auto=0", b"requires=ring3"):
        require(manifest.count(line) == 1, f"incorrect manifest field: {line!r}")
    elf = package[elf_offset:]
    ident, kind, machine, _, entry, phoff, _, _, _, entsize, count, *_ = EXEC_HEADER.unpack_from(elf)
    require(ident[:7] == b"\x7fELF\x02\x01\x01", "not little-endian ELF64")
    require(kind == 2 and machine == 62, "not an x86-64 executable")
    require(entsize == PROGRAM_HEADER.size and 0 < count <= 32, "invalid program headers")
    require(phoff + count * entsize <= len(elf), "program headers outside the file")
    entry_is_executable = False
    writable_pages = []
    executable_pages = []
    for index in range(count):
        kind, flags, offset, address, _, filesz, memsz, _ = PROGRAM_HEADER.unpack_from(
            elf, phoff + index * entsize
        )
        require(kind not in (2, 3), "dynamic linking is not expected")
        if kind == 1:
            require(IMAGE_BASE <= address <= address + memsz <= IMAGE_LIMIT, "load outside app region")
            require(filesz <= memsz and offset + filesz <= len(elf), "load outside ELF payload")
            require(flags & 3 != 3, "writable executable segment is not expected")
            pages = (address // 4096, (address + memsz + 4095) // 4096)
            if memsz and flags & 2:
                writable_pages.append(pages)
            if memsz and flags & 1:
                executable_pages.append(pages)
            entry_is_executable |= bool(flags & 1 and address <= entry < address + filesz)
    require(entry_is_executable, "entry is not backed by executable bytes")
    require(writable_pages, "expected writable storage for errno")
    require(all(b <= c or d <= a for a, b in writable_pages for c, d in executable_pages),
            "writable and executable segments share a page")


def check_serial(serial, markers=GUEST_MARKERS):
    """Check the boot's observable C fixture behavior, including a ring-3 exit."""
    require(serial.count("UEFI entry reached") == 1, "expected exactly one Orbita boot")
    # Standalone C and C++ images add one parent and its wait helper to
    # the 13 stock apps. The WHPX mixed image includes seven port fixtures.
    mixed = "autorun candidate /pkg/fork-probe.orbpkg" in serial
    expected = 20 if mixed else 15
    require(serial.count(f"pkg delivery staged {expected} bundle(s) from esp") == 1,
            f"expected {expected} staged packages")
    require(serial.count('autorun parsed wait-child auto=Some("0")') == 1,
            "missing non-autorun wait-child")
    for marker in markers:
        require(marker in serial, f"missing guest marker: {marker}")
    for marker in ("[panic]", "PANIC:", "Exception Type"):
        require(marker not in serial, f"guest reported {marker}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path, help="normal C fixture package with auto=0")
    parser.add_argument("--cpp", action="store_true", help="validate the C++ fixture instead of C")
    parser.add_argument("--serial", type=Path, help="serial log from the separate C smoke image")
    args = parser.parse_args()
    try:
        check_package(args.package.read_bytes(), b"cpp-hello" if args.cpp else b"c-hello")
        if args.serial:
            check_serial(args.serial.read_text(errors="replace"), CPP_MARKERS if args.cpp else GUEST_MARKERS)
    except (OSError, ValueError, struct.error) as exc:
        parser.exit(1, f"C port smoke failed: {exc}\n")
    print("C port smoke OK")


if __name__ == "__main__":
    main()
