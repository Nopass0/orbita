#!/usr/bin/env python3
"""Build the original sbase echo utility for two independent console ABIs.

Requires local, checksum-pinned input archives described in docs/compat.md.
Only compilers, linkers and the Debian package extractor run on the host.
No target program or dependency-supplied build script is executed.
"""
import argparse
import hashlib
from pathlib import Path
import subprocess
import tarfile
import tempfile


REV = "b30fb56804bfed69b45ef0e944d2e029e4d26258"
HASHES = {
    f"sbase-{REV}.tar.gz": "053b27edf5e6864de31513446cbe46d9252ea74c4ffece41a54a121929c5506c",
    "libklibc-dev_2.0.14-1_amd64.deb": "00bba6613ceda27a2555a5e923f2aa74ed5b2472eb48415266bb4badbbbe6c3c",
    "mingw-w64-common_12.0.0-5_all.deb": "97dce5d0d8aff1cade4786ad4ef5078345477a598829afcac2e7f2fbc5399990",
}
SOURCES = ["echo.c", "libutil/eprintf.c", "libutil/fshut.c", "libutil/putword.c"]
LINUX = {
    "echo": SOURCES,
    "cat": ["cat.c", "libutil/eprintf.c", "libutil/concat.c", "libutil/writeall.c"],
    "cksum": ["cksum.c", "libutil/eprintf.c", "libutil/fshut.c"],
    "wc": ["wc.c", "libutil/eprintf.c", "libutil/fshut.c", "libutf/fgetrune.c",
           "libutf/isspacerune.c", "libutf/runetype.c", "libutf/rune.c"],
}
SHARED = [
    "-Os", "-fno-stack-protector", "-mno-sse", "-fno-asynchronous-unwind-tables",
    "-ffunction-sections", "-fdata-sections", "-I", "include",
]
CRT = Path(__file__).resolve().parents[1] / "crates/orbita-compat/tests/sbase-msvcrt"


def stage(archives, tmp, archive):
    source = archives / archive
    if source.stat().st_size > 16 * 1024 * 1024:
        raise ValueError(f"archive too large: {source.name}")
    content = source.read_bytes()
    if hashlib.sha256(content).hexdigest() != HASHES[archive]:
        raise ValueError(f"unrecognized archive: {source.name}")
    (tmp / archive).write_bytes(content)


def build_linux(archives, tmp, program, cc="gcc"):
    """Build one original C utility in a new private directory. Never execute it."""
    sources = LINUX[program]

    def run(*command):
        subprocess.run(command, cwd=tmp, check=True, timeout=45)

    stage(archives, tmp, f"sbase-{REV}.tar.gz")
    stage(archives, tmp, "libklibc-dev_2.0.14-1_amd64.deb")
    headers = ["utf.h", "libutf/runetype.h"] if program == "wc" else []
    with tarfile.open(tmp / f"sbase-{REV}.tar.gz") as src:
        for name in ["LICENSE", "arg.h", "compat.h", "util.h", *headers, *sources]:
            entry = src.getmember(f"sbase-{REV}/{name}")
            if not entry.isfile() or entry.size > 65536:
                raise ValueError(f"invalid source entry: {name}")
            file = tmp / name
            file.parent.mkdir(exist_ok=True)
            file.write_bytes(src.extractfile(entry).read())

    run("dpkg-deb", "-x", "libklibc-dev_2.0.14-1_amd64.deb", "klibc")
    lib = tmp / "klibc/usr/lib/klibc"
    # util.h declares unused regex helpers. Neither target libc ships regex.h.
    # An opaque declaration is sufficient. All upstream sources stay intact.
    (tmp / "include").mkdir()
    (tmp / "include/regex.h").write_text("typedef struct regex regex_t;\n")
    run(cc, *SHARED, "-D__KLIBC__=2", "-D__KLIBC_MINOR__=0", "-D_BITSIZE=64",
        "-fwrapv", "-fno-PIE", "-fno-builtin-bcmp", "-fcommon", "-m64", "-nostdinc",
        "-iwithprefix", "include", "-isystem", lib / "include/arch/x86_64",
        "-isystem", lib / "include/bits64", "-isystem", lib / "include",
        "-isystem", "/usr/include/x86_64-linux-gnu", "-isystem", "/usr/include",
        "-c", *sources)
    run("ld", "-m", "elf_x86_64", "-static", "--gc-sections", "--build-id=none",
        "-z", "noexecstack", lib / "lib/crt0.o", *sorted(Path(s).stem + ".o" for s in sources),
        lib / "lib/libc.a", "-o", program + ".elf")
    return tmp / (program + ".elf")


def build(args, tmp):
    def run(*command):
        subprocess.run(command, cwd=tmp, check=True, timeout=45)

    mingw = "mingw-w64-common_12.0.0-5_all.deb"
    stage(args.archives, tmp, mingw)
    build_linux(args.archives, tmp, "echo", args.cc)
    run("dpkg-deb", "-x", mingw, "mingw")
    for file in [*SOURCES, CRT / "crt.c"]:
        run(args.clang, "--target=x86_64-w64-windows-gnu", *SHARED, "-ffreestanding",
            "-fno-builtin", "-D__USE_MINGW_ANSI_STDIO=0", "-nostdlib", "-mno-sse2",
            "-isystem", "mingw/usr/share/mingw-w64/include",
            "-c", file, "-o", Path(file).stem + ".obj")
    run(args.link, "/lib", "/machine:x64", f"/def:{CRT / 'msvcrt.def'}", "/out:msvcrt.lib")
    run(args.link, "/subsystem:console", "/machine:x64", "/nodefaultlib", "/entry:mainCRTStartup",
        "/opt:ref", "/Brepro", "/out:echo.exe", *sorted(tmp.glob("*.obj")), "msvcrt.lib")

    args.out.mkdir(parents=True)
    for name in ["LICENSE", "echo.elf", "echo.exe"]:
        data = (tmp / name).read_bytes()
        with (args.out / name).open("xb") as file:
            file.write(data)
        print(name, len(data), "bytes", hashlib.sha256(data).hexdigest())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archives", type=Path, required=True,
                        help="directory containing three original archives")
    parser.add_argument("--out", type=Path, required=True, help="new local output directory")
    parser.add_argument("--cc", default="gcc")
    parser.add_argument("--clang", default="clang-19")
    parser.add_argument("--link", default="lld-link-19")
    with tempfile.TemporaryDirectory(prefix="orbita-sbase-") as work:
        build(parser.parse_args(), Path(work))
