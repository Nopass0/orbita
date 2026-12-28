"""Build the freestanding PE32+ probe with the same flags as build-compat-examples.py."""
import argparse
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    dst = parser.parse_args().out.resolve()
    if dst.exists():
        parser.error("choose a new output directory")
    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
    linker = sysroot / "lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld"
    with TemporaryDirectory(prefix="win64-finfo-") as tmp:
        def run(*args):
            subprocess.run(args, cwd=tmp, check=True, timeout=40)
        run(linker, "-flavor", "link", "/lib", "/machine:x64", f"/def:{HERE / 'kernel32.def'}",
            "/out:kernel32.lib")
        run(sysroot / "bin/rustc", "--edition=2024", "--crate-type=lib", "--emit=obj",
            "-C", "panic=abort", "-C", "opt-level=s", "-C", "codegen-units=1",
            "--target", "x86_64-unknown-uefi", HERE / "finfo.rs", "-o", "finfo.obj")
        run(linker, "-flavor", "link", "/subsystem:console", "/machine:x64", "/nodefaultlib",
            "/entry:mainCRTStartup", "/Brepro", "/out:finfo.exe", "finfo.obj", "kernel32.lib")
        image = (Path(tmp) / "finfo.exe").read_bytes()
        if not image.startswith(b"MZ") or len(image) > 1_048_576:
            raise ValueError("invalid PE image")
        dst.mkdir(parents=True)
        for name, data in [("finfo.exe", image), ("source.txt", b"Orbita\n"), ("hidden.txt", b"Hidden\n")]:
            with (dst / name).open("xb") as file:
                file.write(data)
            print(dst / name, len(data), "bytes")


if __name__ == "__main__":
    main()
