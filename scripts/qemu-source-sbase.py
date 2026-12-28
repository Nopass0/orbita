#!/usr/bin/env python3
"""Run an original static sbase x86-64 C utility directly from a disposable OrbitaFS home file."""
from pathlib import Path
import runpy
import struct
import tempfile

HERE = Path(__file__).resolve().parent
DRIVER = runpy.run_path(str(HERE / "qemu-source-plan.py"))
TOOLS = runpy.run_path(str(HERE / "build-compat-sbase.py"))
DATA = b"Orbita copy\n" + bytes(range(256)) * 20
# One Linux klibc mmap, three terminal probes, the file operations and exit.
# wc additionally allocates a stdio buffer and closes stdin.
EXPECTED = {
    "cat": (DATA, 10),
    "cksum": (b"1893513747 5132 sample\n", 11),
    "wc": (b"21 43 5132 sample\n", 15),
}


def fixture(archives, tool, root):
    """Compile trusted upstream sources on the host. The guest receives the raw command."""
    output, calls = EXPECTED[tool]
    with tempfile.TemporaryDirectory() as build:
        path = TOOLS["build_linux"](archives, Path(build), tool)
        program = path.read_bytes()
    if (not 344 <= len(program) <= 1 << 20 or program[:7] != b"\x7fELF\x02\x01\x01"
            or struct.unpack_from("<HH", program, 16) != (2, 62)
            or struct.unpack_from("<Q", program, 32)[0] != 64
            or struct.unpack_from("<HHH", program, 52) != (64, 56, 5)):
        raise ValueError("expected a static x64 command with five program headers")
    rows = [struct.unpack_from("<II", program, 64 + 56 * i) for i in range(5)]
    if rows != [(1, 4), (1, 5), (1, 4), (1, 6), (0x6474e551, 6)]:
        raise ValueError("unexpected static utility mappings")
    for filename, data in (("old", program), ("sample", DATA)):
        with (root / filename).open("xb") as f:
            f.write(data)
    return DRIVER["FileCommand"]("sbase-" + tool, program, DATA, output, calls, 5, 4)


if __name__ == "__main__":
    from gui_fixture import arguments, run
    parser = arguments(__doc__)
    parser.add_argument("--archives", type=Path, required=True, help="local pinned sbase and Debian klibc archives")
    parser.add_argument("--sbase", choices=tuple(EXPECTED), default="cksum")
    parser.add_argument("--embedded", action="store_true", help="use the built-in reader and mode-only fixture")
    DRIVER["reader_arguments"](parser)
    args = parser.parse_args()
    DRIVER["inspect"](args.pkg, embedded=args.embedded)
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp).resolve()
        case = fixture(args.archives, args.sbase, root)
        run(args, lambda *a: DRIVER["exercise"](*a, control=False, require_compact_stack=True,
                                               reader_profile=args.reader_profile,
                                               embedded=args.embedded, file_command=case),
            cpus=1, seed="seed-source-copy=" + str(root))
