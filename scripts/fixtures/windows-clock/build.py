"""Build freestanding Windows clock probes. Do not run any target executable."""
import argparse
from hashlib import sha256
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
ARGS = {
    "QueryPerformanceCounter": 4, "QueryPerformanceFrequency": 4,
    "GetTickCount": 0, "GetTickCount64": 0, "GetSystemTimeAsFileTime": 4,
    "GetLastError": 0, "SetLastError": 4, "GetStdHandle": 4,
    "WriteFile": 20, "ExitProcess": 4,
}


def build(work, sysroot, x86):
    machine = "/machine:x86" if x86 else "/machine:x64"
    target = "i686-pc-windows-msvc" if x86 else "x86_64-pc-windows-msvc"
    lld = sysroot / "lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld"
    # Only object symbols use stdcall decoration. The DLL imports are plain names.
    aliases = [f"/alternatename:_{name}@{size}=_{name}" for name, size in ARGS.items()] if x86 else []
    image = "clock32.exe" if x86 else "clock.exe"

    def run(*args):
        subprocess.run(args, cwd=work, check=True, timeout=60)

    run(lld, "-flavor", "link", "/lib", machine, f"/def:{HERE / 'kernel32.def'}",
        "/out:kernel32.lib")
    run(sysroot / "bin/rustc", "--edition=2024", "--crate-type=lib", "--emit=obj",
        "-Cpanic=abort", "-Copt-level=s", "-Ccodegen-units=1", "--target", target,
        HERE / "clock.rs", "-o", "clock.o")
    run(lld, "-flavor", "link", "/subsystem:console", machine, "/nodefaultlib",
        "/entry:mainCRTStartup", "/Brepro", f"/out:{image}", "clock.o", "kernel32.lib", *aliases)
    return image, (work / image).read_bytes()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--win32", action="store_true", help="also build the PE32 probe")
    args = parser.parse_args()
    if args.out.exists():
        parser.error("choose a new output directory")
    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
    with TemporaryDirectory(prefix="windows-clock-") as tmp:
        images = [build(Path(tmp), sysroot, False)]
        if args.win32:
            images.append(build(Path(tmp), sysroot, True))
    args.out.mkdir(parents=True)
    for name, data in images:
        with (args.out / name).open("xb") as file:
            file.write(data)
        print(name, len(data), sha256(data).hexdigest())


if __name__ == "__main__":
    main()
