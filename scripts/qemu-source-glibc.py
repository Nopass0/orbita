#!/usr/bin/env python3
"""Execute a static glibc directory and file reader on a fresh OrbitaFS home volume."""
from pathlib import Path
import runpy
import struct
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
DRIVER = runpy.run_path(str(HERE / "qemu-source-plan.py"))
SOURCE = HERE / "fixtures/source-command/filebytes.c"
DATA = b"Orbita copy\n" + bytes(range(256)) * 20


def fixture(root, *, pie=False, require_prefix=False):
    """Use the host C toolchain to produce a regular static x64 test command."""
    program = root / "old"
    link = ["-fPIE", "-static-pie"] if pie else ["-static", "-fno-pie", "-no-pie"]
    subprocess.run(["gcc", "-std=gnu11", "-Wall", "-Wextra", "-Werror", "-Os", *link,
                    "-s", "-fstack-protector-strong",
                    "-Wl,-z,relro,-z,noexecstack,--build-id=none", "-o", program, SOURCE],
                   check=True, timeout=60)
    raw = program.read_bytes()
    if (not 64 <= len(raw) <= 1 << 20 or raw[:7] != b"\x7fELF\x02\x01\x01"
            or struct.unpack_from("<HH", raw, 16) != (3 if pie else 2, 62)
            or struct.unpack_from("<Q", raw, 32)[0] != 64
            or struct.unpack_from("<HH", raw, 52) != (64, 56)):
        raise ValueError("expected the static x64 glibc fixture")
    count, = struct.unpack_from("<H", raw, 56)
    if not 1 <= count <= 64 or 64 + 56 * count > len(raw):
        raise ValueError("bad program header count")
    rows = [struct.unpack_from("<II6Q", raw, 64 + i * 56) for i in range(count)]
    tls = [row for row in rows if row[0] == 7]
    tables = [row for row in rows if row[0] == 2]
    if (any(row[0] == 3 for row in rows) or len(tables) != int(pie)
            or [row[1] for row in rows if row[0] == 1] != [4, 5, 4, 6]
            or [row[1] for row in rows if row[0] == 0x6474e551] != [6]
            or len(tls) != 1 or tls[0][1] != 4 or not 8 <= tls[0][5] <= tls[0][6] - 4096):
        raise ValueError("expected static TLS with the initialized tag and the zeroed input buffer")
    extra = 0
    if pie:
        _, flags, off, addr, _, extra, memory, align = tables[0]
        if (flags != 6 or align != 8 or off % 8 or off < 64 + 56 * count
                or extra != memory or not 32 <= extra <= 3584 or extra % 16
                or off + extra > len(raw)
                or not any(kind == 1 and rights == 6 and addr - va == off - file >= 0
                           and off + extra <= file + size
                           for kind, rights, file, va, _, size, _, _ in rows)):
            raise ValueError("invalid static PIE metadata geometry")
        records = list(struct.iter_unpack("<QQ", raw[off:off + extra]))
        if ((0, 0) not in records or any(tag in (1, 22, 0x7ffffffd, 0x7fffffff)
                                          for tag, _ in records)
                or [v & ~1 for tag, v in records if tag == 0x6ffffffb] != [0x08000000]):
            raise ValueError("the PIE fixture must be self-contained")
    with (root / "sample").open("xb") as f:
        f.write(DATA)
    output = f"sample {len(DATA)} {sum(DATA)}\n".encode("ascii")
    # Measured on x86-64 Debian glibc 2.41 including initialization and exit.
    name = "glibc-pie-filebytes" if pie else "glibc-filebytes"
    shifted = None
    if require_prefix:
        if not pie:
            raise ValueError("only sparse PIE ranges use the private prefix path")
        spans = pages = initialized = 0
        for kind, _, file, va, _, size, memory, _ in rows:
            if kind != 1:
                continue
            padding = va % 4096
            header = 64 if file == 0 and size else 0
            if header or padding:
                spans += 1
                pages += (memory + padding + 4095) // 4096
                initialized += size - header
        shifted = spans, pages, initialized
    return DRIVER["FileCommand"](name, raw, DATA, output, 27, count, 4, extra, shifted)


if __name__ == "__main__":
    from gui_fixture import arguments, run
    parser = arguments(__doc__)
    parser.add_argument("--embedded", action="store_true", help="use the built-in reader and mode-only fixture")
    parser.add_argument("--pie", action="store_true", help="launch the self-relocating static PIE fixture")
    parser.add_argument("--require-prefix", action="store_true", help="check private sparse prefix mappings")
    DRIVER["reader_arguments"](parser)
    args = parser.parse_args()
    if args.require_prefix and not args.pie:
        parser.error("--require-prefix needs --pie")
    DRIVER["inspect"](args.pkg, embedded=args.embedded)
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp).resolve()
        case = fixture(root, pie=args.pie, require_prefix=args.require_prefix)
        run(args, lambda *a: DRIVER["exercise"](*a, control=False, require_compact_stack=True,
                                               reader_profile=args.reader_profile,
                                               embedded=args.embedded, file_command=case),
            cpus=1, seed="seed-source-copy=" + str(root))
