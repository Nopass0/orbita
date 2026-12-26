#!/usr/bin/env python3
"""Rebuild the local console and Win32 window fixtures without running any target binaries.

Use the project's pinned Rust toolchain, its COFF backend and bundled LLVM
linker, plus GNU binutils on a Linux x86-64 development machine. No downloaded
executables, platform SDKs, guest files or third-party applications are used.
"""
import argparse
from pathlib import Path
import subprocess
import tempfile

SAMPLES = Path(__file__).resolve().parents[1] / "crates/orbita-compat/tests/examples"


def build(output, verify, win32=False):
    def run(*args):
        subprocess.run(args, cwd=tmp, check=True, timeout=40)

    sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip()
    linker = Path(sysroot) / "lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld"
    output = output.resolve()
    with tempfile.TemporaryDirectory(prefix="orbita-compat-") as tmp:
        run("as", "--64", SAMPLES / "linux.S", "-o", "linux.o")
        run("ld", "-m", "elf_x86_64", "-static", "--build-id=none",
            "-z", "noexecstack", "-o", "hello.elf", "linux.o")
        # Rust's installed x86-64 UEFI target can emit freestanding COFF
        # objects. The final image is linked separately for the Windows
        # console subsystem and uses the Microsoft x64 calling convention.
        run(Path(sysroot) / "bin/rustc", "--edition=2024", "--crate-type=lib", "--emit=obj",
            "-C", "panic=abort", "-C", "opt-level=s", "-C", "codegen-units=1",
            "--target", "x86_64-unknown-uefi", SAMPLES / "windows.rs", "-o", "windows.obj")
        run(linker, "-flavor", "link", "/lib", "/machine:x64",
            f"/def:{SAMPLES / 'kernel32.def'}", "/out:kernel32.lib")
        run(linker, "-flavor", "link", "/subsystem:console", "/machine:x64",
            "/nodefaultlib", "/entry:mainCRTStartup", "/Brepro", "/out:hello.exe",
            "windows.obj", "kernel32.lib")
        run(Path(sysroot) / "bin/rustc", "--edition=2024", "--crate-type=lib", "--emit=obj",
            "-C", "panic=abort", "-C", "opt-level=s", "-C", "codegen-units=1",
            "--target", "x86_64-unknown-uefi", SAMPLES / "window.rs", "-o", "window.obj")
        run(linker, "-flavor", "link", "/lib", "/machine:x64",
            f"/def:{SAMPLES / 'user32.def'}", "/out:user32.lib")
        run(linker, "-flavor", "link", "/subsystem:windows", "/machine:x64",
            "/nodefaultlib", "/entry:WinMainCRTStartup", "/Brepro", "/out:window.exe",
            "window.obj", "kernel32.lib", "user32.lib")
        files = ("hello.elf", "hello.exe", "window.exe")
        if win32:
            # Keep the standard undecorated PE import names, mapping LLVM's
            # stdcall symbol names to the import-library thunks at link time.
            for lib in ("kernel32", "user32"):
                run(linker, "-flavor", "link", "/lib", "/machine:x86",
                    f"/def:{SAMPLES / (lib + '.def')}", f"/out:{lib}-x86.lib")
            library = ["kernel32-x86.lib", "user32-x86.lib"]
            imports = {"GetStdHandle": 4, "WriteFile": 20, "ExitProcess": 4, "MessageBoxW": 16}
            aliases = [f"/alternatename:_{name}@{size}=_{name}" for name, size in imports.items()]
            for source, target, subsystem, entry in (
                ("windows", "hello32", "console", "mainCRTStartup"),
                ("window", "window32", "windows", "WinMainCRTStartup"),
            ):
                run(Path(sysroot) / "bin/rustc", "--edition=2024", "--crate-type=lib",
                    "--emit=obj", "-C", "panic=abort", "-C", "opt-level=s",
                    "-C", "codegen-units=1", "--target", "i686-pc-windows-msvc",
                    SAMPLES / (source + ".rs"), "-o", target + ".obj")
                run(linker, "-flavor", "link", f"/subsystem:{subsystem}", "/machine:x86",
                    "/nodefaultlib", f"/entry:{entry}", "/Brepro", f"/out:{target}.exe",
                    target + ".obj", *library, *aliases)
                files += (target + ".exe",)
        if not verify:
            output.mkdir(parents=True, exist_ok=True)
            if any((output / name).exists() for name in files):
                raise FileExistsError("Choose a new destination or use --verify.")
        for name in files:
            data = (Path(tmp) / name).read_bytes()
            if verify:
                if data != (output / name).read_bytes():
                    raise RuntimeError(f"{name} differs from the local build")
            else:
                with (output / name).open("xb") as dest:
                    dest.write(data)
            print(f"{name} {len(data)} bytes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=Path("target/compat-examples"))
    parser.add_argument("--verify", action="store_true", help="check a prior build")
    parser.add_argument("--win32", action="store_true",
                        help="also build x86 variants (requires rustup target add i686-pc-windows-msvc)")
    args = parser.parse_args()
    build(args.out, args.verify, args.win32)
