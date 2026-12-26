#!/usr/bin/env python3
"""Cross-build the official NSIS dialog preview from verified source files.

Use the upstream commit named in REV, MinGW-w64 GCC and windres and the
repository's pinned Rust compiler. No makefiles, installers or output
programs are run. The generated PE stays outside the source tree.
"""
from argparse import ArgumentParser
from hashlib import sha256
from pathlib import Path
from shutil import which
import subprocess
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
REV = "a96303eae3115221471bb127fa916a13d8bf9ecd"
FILES = {
    "Contrib/UIs/ui.c": "333ff33618269efdf613f434c1e74449c173e4569aabaded775f8c022168cf66",
    "Contrib/UIs/resource.h": "0d0990f53debb9f27efbae7e9b4e4645558aa9efb6a1540a27e50856027a540b",
    "Contrib/UIs/default.rc": "83ff4b5bcc4259fccbdfb554a8a7a1aa94acd3f115d04debaa3ec4711b536b77",
    "Source/Platform.h": "e7c3ccf8144748b138a2d2237287441da3064533595494373046109a145a514e",
}
DLLS = {
    "kernel32": ("LoadLibraryW", "ExitProcess"),
    "user32": ("CreateDialogParamW", "DestroyWindow", "DialogBoxParamW", "EndDialog",
               "GetDlgItem", "GetWindowRect", "PostQuitMessage", "ScreenToClient",
               "SendMessageW", "SetWindowPos", "SetWindowTextW", "ShowWindow"),
    "gdi32": ("CreateBrushIndirect",),
    "comctl32": ("InitCommonControls",),
}


def source_files(source, work):
    for name, digest in FILES.items():
        path = source / name
        if path.is_symlink() or not path.is_file():
            raise ValueError(f"expected an ordinary file at {name}")
        with path.open("rb") as stream:
            data = stream.read(32769)
        if len(data) > 32768 or sha256(data).hexdigest() != digest:
            raise ValueError(f"expected NSIS {REV} at {name}")
        target = work / name
        target.parent.mkdir(exist_ok=True, parents=True)
        target.write_bytes(data)


def build(work, source, cc, windres):
    source_files(source, work)
    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], cwd=HERE.parent,
                                           timeout=15, text=True).strip())
    linker = sysroot / "lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld"

    def run(*cmd):
        subprocess.run(cmd, check=True, cwd=work, timeout=45)

    run(cc, "-Os", "-ffreestanding", "-DUNICODE", "-D_UNICODE",
        "-c", "Contrib/UIs/ui.c", "-o", "ui.obj")
    run(windres, "--preprocessor=" + cc, "--preprocessor-arg=-E", "--preprocessor-arg=-xc",
        "--preprocessor-arg=-DRC_INVOKED", "-DUNICODE", "-D_UNICODE", "-I", "Contrib/UIs",
        "-i", "Contrib/UIs/default.rc", "-o", "dialog.obj", "-O", "coff")
    run(sysroot / "bin/rustc", "--edition=2024", "--target", "x86_64-pc-windows-msvc",
        "--emit=obj", "--crate-type=lib", "-C", "panic=abort", "-C", "opt-level=s",
        "-C", "codegen-units=1", HERE / "fixtures/nsis_start.rs", "-o", "start.obj")
    for dll, exports in DLLS.items():
        (work / f"{dll}.def").write_text(f"LIBRARY {dll}.dll\nEXPORTS\n" + "\n".join(exports) + "\n")
        run(linker, "-flavor", "link", "/lib", "/machine:x64", f"/def:{dll}.def", f"/out:{dll}.lib")
    output = work / "sample.data"
    run(linker, "-flavor", "link", "/machine:x64", "/subsystem:windows", "/nodefaultlib",
        "/entry:WinMainCRTStartup", "/Brepro", "/out:sample.data", "start.obj", "ui.obj",
        "dialog.obj", *(name + ".lib" for name in DLLS))
    return output.read_bytes()


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--cc", default="x86_64-w64-mingw32-gcc")
    parser.add_argument("--windres", default="x86_64-w64-mingw32-windres")
    args = parser.parse_args()
    cc, windres = which(args.cc), which(args.windres)
    if not cc or not windres:
        parser.error("MinGW-w64 GCC and windres are required")
    if args.out.exists():
        parser.error("choose a new output file")
    with TemporaryDirectory(prefix="orbita-nsis-") as tmp:
        data = build(Path(tmp), args.source, str(Path(cc).absolute()), str(Path(windres).absolute()))
    args.out.parent.mkdir(parents=True, exist_ok=True)
    with args.out.open("xb") as stream:
        stream.write(data)
    print(f"NSIS preview {REV}: {len(data)} bytes SHA-256 {sha256(data).hexdigest()}")


if __name__ == "__main__":
    main()
