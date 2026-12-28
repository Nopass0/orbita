"""Build a reproducible single-threaded PE32+ TLS probe with the repository toolchain."""
import argparse
from hashlib import sha256
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    dest = parser.parse_args().out.resolve()
    if dest.exists():
        parser.error("choose a new output directory")
    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
    linker = sysroot / "lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld"
    with TemporaryDirectory(prefix="win64-tls-") as work:
        def run(*args):
            subprocess.run(args, cwd=work, check=True, timeout=60)

        run(linker, "-flavor", "link", "/lib", "/machine:x64", f"/def:{HERE / 'kernel32.def'}",
            "/out:kernel32.lib")
        run(sysroot / "bin/rustc", "--edition=2024", "--crate-type=lib", "--emit=obj",
            "-C", "panic=abort", "-C", "opt-level=s", "-C", "codegen-units=1",
            "--target", "x86_64-pc-windows-msvc", HERE / "tls.rs", "--out-dir", ".")
        run(linker, "-flavor", "link", "/subsystem:console", "/machine:x64", "/nodefaultlib",
            "/entry:mainCRTStartup", "/include:_tls_used", "/Brepro", "/out:tls.exe",
            "tls.o", "kernel32.lib")
        data = (Path(work) / "tls.exe").read_bytes()
        if not data.startswith(b"MZ") or len(data) != 4096:
            raise ValueError("unexpected probe image")
        dest.mkdir(parents=True)
        (dest / "tls.exe").write_bytes(data)
        print(sha256(data).hexdigest(), dest / "tls.exe")


if __name__ == "__main__":
    main()
