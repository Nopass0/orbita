#!/usr/bin/env python3
"""Build and test a local, optional QEMU 10 observer. No downloads or guest startup."""
import argparse
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--header", type=Path, required=True, help="path to QEMU's qemu-plugin.h")
    parser.add_argument("--output", type=Path, required=True, help="new directory for page-window.so")
    parser.add_argument("--glib-include", type=Path, action="append", help="replace pkg-config include lookup")
    parser.add_argument("--sanitize", action="store_true", help="ASan and UBSan on the host test only")
    args = parser.parse_args()
    header = args.header.resolve(strict=True)
    if header.name != "qemu-plugin.h" or not header.is_file():
        parser.error("--header must point to a local qemu-plugin.h")
    out = args.output.resolve()
    out.parent.mkdir(parents=True, exist_ok=True)
    if out.exists() or "," in str(out):
        parser.error("--output must be new and contain no comma")
    if args.glib_include:
        glib = [f"-I{p.resolve(strict=True)}" for p in args.glib_include]
    else:
        glib = shlex.split(subprocess.check_output(["pkg-config", "--cflags-only-I", "glib-2.0"], text=True))
    cc = [os.environ.get("CC", "cc"), "-std=c11", "-Wall", "-Wextra", "-Werror",
          "-g0", f"-I{header.parent}", *glib]
    sanitizer = ["-fsanitize=address,undefined", "-fno-omit-frame-pointer", "-no-pie"] if args.sanitize else []
    with tempfile.TemporaryDirectory(dir=out.parent) as temp:
        folder = Path(temp)
        plugin = folder / "page-window.so"
        harness = folder / "host-test"
        subprocess.run([*cc, "-O3", "-fPIC", "-shared", "-fvisibility=hidden",
                        HERE / "page-window.c", "-o", plugin], check=True)
        subprocess.run([*cc, "-O1", *sanitizer, HERE / "host-test.c", "-o", harness], check=True)
        env = {**os.environ, "ORBITA_PAGE_PLUGIN": str(plugin)}
        subprocess.run([sys.executable, "-B", HERE / "test-plugin.py", harness], env=env, check=True)
        out.mkdir()
        plugin.rename(out / plugin.name)
    print(f"Built {out / 'page-window.so'}")

if __name__ == "__main__":
    main()
