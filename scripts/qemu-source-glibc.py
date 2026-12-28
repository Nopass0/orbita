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


def fixture(root):
    """Use the host C toolchain to produce a regular static x64 test command."""
    program = root / "old"
    subprocess.run(["gcc", "-std=gnu11", "-Wall", "-Wextra", "-Werror", "-Os", "-static",
                    "-fno-pie", "-no-pie", "-s", "-fstack-protector-strong",
                    "-Wl,-z,relro,-z,noexecstack,--build-id=none", "-o", program, SOURCE],
                   check=True, timeout=60)
    raw = program.read_bytes()
    if (not 64 <= len(raw) <= 1 << 20 or raw[:7] != b"\x7fELF\x02\x01\x01"
            or struct.unpack_from("<HH", raw, 16) != (2, 62)
            or struct.unpack_from("<Q", raw, 32)[0] != 64
            or struct.unpack_from("<HH", raw, 52) != (64, 56)):
        raise ValueError("expected the static x64 glibc fixture")
    count, = struct.unpack_from("<H", raw, 56)
    if not 1 <= count <= 64 or 64 + 56 * count > len(raw):
        raise ValueError("bad program header count")
    rows = [struct.unpack_from("<II6Q", raw, 64 + i * 56) for i in range(count)]
    tls = [row for row in rows if row[0] == 7]
    if (any(row[0] in (2, 3) for row in rows)
            or [row[1] for row in rows if row[0] == 1] != [4, 5, 4, 6]
            or [row[1] for row in rows if row[0] == 0x6474e551] != [6]
            or len(tls) != 1 or tls[0][1] != 4 or not 8 <= tls[0][5] <= tls[0][6] - 4096):
        raise ValueError("expected static TLS with the initialized tag and the zeroed input buffer")
    with (root / "sample").open("xb") as f:
        f.write(DATA)
    output = f"sample {len(DATA)} {sum(DATA)}\n".encode("ascii")
    # Measured on x86-64 Debian glibc 2.41 including initialization and exit.
    return DRIVER["FileCommand"]("glibc-filebytes", raw, DATA, output, 27, count, 4)


if __name__ == "__main__":
    from gui_fixture import arguments, run
    parser = arguments(__doc__)
    parser.add_argument("--embedded", action="store_true", help="use the built-in reader and mode-only fixture")
    DRIVER["reader_arguments"](parser)
    args = parser.parse_args()
    DRIVER["inspect"](args.pkg, embedded=args.embedded)
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp).resolve()
        case = fixture(root)
        run(args, lambda *a: DRIVER["exercise"](*a, control=False, require_compact_stack=True,
                                               reader_profile=args.reader_profile,
                                               embedded=args.embedded, file_command=case),
            cpus=1, seed="seed-source-copy=" + str(root))
