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
        # Emit freestanding COFF for the Microsoft x64 ABI or 32-bit stdcall.
        # The file and console samples deliberately use identical Rust sources.
        files = ["hello.elf"]
        targets = [("x64", "x86_64-unknown-uefi", "")]
        if win32:
            targets.append(("x86", "i686-pc-windows-msvc", "32"))
        for arch, triple, suffix in targets:
            libraries = []
            for lib in ("kernel32", "user32"):
                archive = f"{lib}-{arch}.lib"
                run(linker, "-flavor", "link", "/lib", f"/machine:{arch}",
                    f"/def:{SAMPLES / (lib + '.def')}", f"/out:{archive}")
                libraries.append(archive)
            aliases = []
            if arch == "x86":
                # The object uses decorated stdcall names, the PE import table
                # uses ordinary KERNEL32 and USER32 export names.
                imports = {"GetStdHandle": 4, "WriteFile": 20, "ExitProcess": 4, "MessageBoxW": 16,
                           "CreateFileW": 28, "ReadFile": 20, "CloseHandle": 4}
                aliases = [f"/alternatename:_{name}@{size}=_{name}" for name, size in imports.items()]
            for source, target, subsystem, entry in (
                ("windows", "hello", "console", "mainCRTStartup"),
                ("window", "window", "windows", "WinMainCRTStartup"),
                ("reader", "reader", "console", "mainCRTStartup"),
            ):
                image = target + suffix + ".exe"
                obj = source + ".obj"
                run(Path(sysroot) / "bin/rustc", "--edition=2024", "--crate-type=lib",
                    "--emit=obj", "-C", "panic=abort", "-C", "opt-level=s",
                    "-C", "codegen-units=1", "--target", triple, SAMPLES / (source + ".rs"),
                    "-o", obj)
                run(linker, "-flavor", "link", f"/subsystem:{subsystem}", f"/machine:{arch}",
                    "/nodefaultlib", f"/entry:{entry}", "/Brepro", f"/out:{image}",
                    obj, *libraries, *aliases)
                files.append(image)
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
