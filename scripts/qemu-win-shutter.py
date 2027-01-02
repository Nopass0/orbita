#!/usr/bin/env python3
"""Build an unmodified Nikon Shutter Count Reader and open a private test JPEG.

Pass windows/shuttercount.c from skeeto/scratch, commit
ffe8e8cc0748feaeb40303f5427ea36dbc9d32bb. Needs clang, lld-link and
tesseract-ocr-eng. Neither the user image nor any serial number is needed.
"""
from hashlib import sha256
from pathlib import Path
import runpy
from struct import pack
import subprocess
from tempfile import TemporaryDirectory

from gui_fixture import arguments, changed, run, touch

WINDOW = runpy.run_path(str(Path(__file__).with_name("qemu-compat-window.py")))
require = WINDOW["require"]
SOURCE = "ed7e6c523a77e375da3c60ea25f6a1c6912a8e2789fa44a83a019e982b99a6f8"
PROGRAM = "shuttercount.exe"
FILE = "drop/DSC 0123.jpg"
COUNT = 1_234_567
LIBS = {
    "KERNEL32": ("CloseHandle", "CreateFileW", "ExitProcess", "GetCommandLineW",
                 "ReadFile", "VirtualAlloc"),
    "SHELL32": ("CommandLineToArgvW",),
    "USER32": ("MessageBoxW",),
}

# Only two memory routines are needed from the build toolchain. Keep them
# local to the Windows executable so that it needs no C runtime DLL.
HEADER = """#include <stddef.h>
void *memset(void *, int, size_t);
void *memmove(void *, const void *, size_t);
"""
MEMORY = """#include <string.h>
void *memset(void *dest, int value, size_t length) {
    unsigned char *d = dest;
    for (size_t i = 0; i < length; ++i) d[i] = (unsigned char)value;
    return dest;
}
void *memmove(void *dest, const void *src, size_t length) {
    unsigned char *d = dest;
    const unsigned char *s = src;
    if ((size_t)d < (size_t)s) {
        for (size_t i = 0; i < length; ++i) d[i] = s[i];
    } else if (d != s) {
        while (length) {
            --length;
            d[length] = s[length];
        }
    }
    return dest;
}
"""


def build(work, source, cc, linker):
    if source.is_symlink() or not source.is_file() or source.stat().st_size != 4496:
        raise ValueError("expected original shuttercount.c")
    code = source.read_bytes()
    if sha256(code).hexdigest() != SOURCE:
        raise ValueError("unrecognized shuttercount.c")
    (work / "shuttercount.c").write_bytes(code)
    (work / "string.h").write_text(HEADER, encoding="ascii")
    (work / "memory.c").write_text(MEMORY, encoding="ascii")

    def execute(*args):
        subprocess.run(args, cwd=work, check=True, timeout=60)

    opts = ("--target=x86_64-pc-windows-msvc", "-std=c11", "-I.", "-O1", "-c")
    execute(cc, *opts, "shuttercount.c", "-o", "shuttercount.obj")
    execute(cc, *opts, "-ffreestanding", "memory.c", "-o", "memory.obj")
    for dll, names in LIBS.items():
        exports = [f"LIBRARY {dll}.dll", "EXPORTS", *names, ""]
        (work / (dll + ".def")).write_text("\n".join(exports), encoding="ascii")
        execute(linker, "/lib", "/machine:x64", f"/def:{dll}.def", f"/out:{dll}.lib")
    execute(linker, "/machine:x64", "/subsystem:windows", "/nodefaultlib", "/timestamp:0",
            "/entry:WinMainCRTStartup", f"/out:{PROGRAM}", "shuttercount.obj", "memory.obj",
            *(dll + ".lib" for dll in LIBS))
    return (work / PROGRAM).read_bytes()


def jpeg(counter):
    """A single neutral 8x8 block, optionally with a synthetic Nikon MakerNote."""
    def marker(tag, payload):
        return pack(">BBH", 255, tag, len(payload) + 2) + payload

    def entry(tag, kind, count, value):
        return pack("<HHII", tag, kind, count, value)

    def directory(*values):
        return pack("<H", len(values)) + b"".join(values) + bytes(4)

    image = b"\xff\xd8"
    if counter is not None:
        tiff = b"II*\0\x08\0\0\0"
        note = b"Nikon\0\x02\0\0\0" + tiff + directory(entry(0xA7, 4, 1, counter))
        root = directory(entry(0x10F, 2, 6, 50), entry(0x110, 2, 10, 56),
                         entry(0x8769, 4, 1, 66))
        exif = directory(entry(0x927C, 7, len(note), 84))
        image += marker(0xE1, b"Exif\0\0" + tiff + root + b"NIKON\0NIKON D80\0" + exif + note)
    # Baseline JPEG, one component, DC zero and AC end-of-block.
    image += marker(0xDB, b"\0" + bytes([1]) * 64)
    image += marker(0xC0, bytes([8, 0, 8, 0, 8, 1, 1, 17, 0]))
    table = bytes([1]) + bytes(16)
    image += marker(0xC4, b"\0" + table + b"\x10" + table)
    image += marker(0xDA, bytes([1, 1, 0, 0, 63, 0])) + b"\x3f\xff\xd9"
    return image


def check_process(log, *, empty, pending):
    WINDOW["check_document_boot"](log)
    WINDOW["check_dialog"](log, [] if pending else [int(empty)], pending=pending)
    events = [line for line in log.splitlines()
              if line.startswith(("desktop: builtin terminal", "native:", "shell-clock:"))]
    require(len(events) == (1 if pending else 3)
            and all(line.startswith("native: Windows ") for line in events),
            "unexpected terminal or second process")
    # Allocation, command line, argument parsing, CreateFileW, ReadFile,
    # optional EOF read, MessageBoxW. CloseHandle and ExitProcess follow.
    parked = 7 if empty else 6
    require(f" calls={parked} " in events[0], "unexpected read or dialog count")
    if not pending:
        require(f" calls={parked + 2} " in events[-1], "unexpected final call count")


def check_message(text, *, empty):
    body = "could not determine value!" if empty else f"shutter count: {COUNT:,}"
    expected = f"{Path(FILE).name.lower()} {body}"
    require(text == expected, f"expected {expected!r}, got {text!r}")


def finish(qmp, serial, capture, persisted, prompt, *, code, data, empty):
    check_process(serial.read_text(errors="replace"), empty=empty, pending=True)
    touch(qmp, 1640, WINDOW["button_row"](prompt, (1597, 532, 1701, 717)))
    result = capture("document-result")
    require(changed(prompt, result, (1275, 379, 1815, 724)) > 0.02, "no reader result")
    check_process(serial.read_text(errors="replace"), empty=empty, pending=False)
    require(persisted(PROGRAM) == code, "executable changed")
    require(persisted(FILE) == data, "selected JPEG changed")
    WINDOW["verify_guest"](serial)
    text = WINDOW["recognize"](prompt, (1316, 549, 1753, 620))
    print("Shutter Count Reader:", text, flush=True)
    check_message(text, empty=empty)
    print("SHUTTER_COUNT_WIN64_PASS", sha256(code).hexdigest(), sha256(data).hexdigest(),
          "missing" if empty else COUNT, flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--source", required=True, type=Path, help="original shuttercount.c")
    parser.add_argument("--cc", default="clang")
    parser.add_argument("--linker", default="lld-link")
    parser.add_argument("--empty", action="store_true", help="JPEG without Nikon metadata")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="orbita-shutter-") as temp:
        work = Path(temp).resolve()
        code = build(work, args.source, args.cc, args.linker)
        data = jpeg(None if args.empty else COUNT)
        (work / FILE).parent.mkdir()
        (work / FILE).write_bytes(data)
        digest = sha256(code).hexdigest()
        print("Nikon Shutter Count Reader", SOURCE, digest, sha256(data).hexdigest(), flush=True)

        def exercise(*params):
            def verify(*event):
                finish(*event, code=code, data=data, empty=args.empty)

            WINDOW["exercise"](*params, direct=True, from_files=True, document=digest,
                               document_program=PROGRAM, finish_document=verify)

        run(args, exercise, cpus=2, seed=f"seed-shutter={work}")
