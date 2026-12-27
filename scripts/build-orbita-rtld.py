#!/usr/bin/env python3
"""Build a pinned x86-64 Orbita dynamic linker from verified Debian sources.

This is an opt-in host build. No make install and no execution of package
programs. A private source directory and separate object directory are used.
"""
import argparse
from hashlib import sha256
import os
from pathlib import Path
import subprocess
import tempfile
from urllib.request import urlopen

from orbita_rtld import adapt

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "target/orbita-rtld/ld-orbita.so"
PIN = ROOT / "crates/orbita-linux-abi/profiles/rtld.lock"
VERSION = "2.41-12+deb13u5"
BASE = "https://deb.debian.org/debian/pool/main/g/glibc/"
DSC = f"glibc_{VERSION}.dsc"
SOURCES = {
    DSC: (7576, "eba607a62d96947f8b7dbef8606d2e0c87f115393105bcf0f5bc1cee882a1e63"),
    "glibc_2.41.orig.tar.xz": (20323540, "f24aa441021121a79266f0d75242706cab8843a47901fefe74527491807f1998"),
    f"glibc_{VERSION}.debian.tar.xz": (522972, "9f2cc9eaafec40954c7120e593376d6c964f531d596005529409dbaffdba16a6"),
}


def verify(source, size, digest):
    """The streaming cap applies equally to downloads, cache and build outputs."""
    with source:
        data = source.read(size + 1)
    if len(data) != size or sha256(data).hexdigest() != digest:
        raise ValueError(f"failed size or SHA-256 verification, expected {size} bytes and {digest}")
    return data


def sources(cache, output, offline):
    for name, spec in SOURCES.items():
        local = cache / name
        if local.is_file():
            handle = local.open("rb")
        elif offline:
            raise FileNotFoundError(local)
        else:
            print(f"Downloading {name}", flush=True)
            handle = urlopen(BASE + name, timeout=180)
        data = verify(handle, *spec)
        # Work only on verified, private copies, even if the cache changes.
        (output / name).write_bytes(data)
        if not offline and not local.exists():
            cache.mkdir(parents=True, exist_ok=True)
            with local.open("xb") as f:
                f.write(data)


def compile_linker(work, jobs):
    src, build, headers = work / "glibc-source", work / "glibc-build", work / "headers"
    build.mkdir()
    headers.mkdir()
    for subdir in ["linux", "asm-generic", "x86_64-linux-gnu/asm"]:
        source = Path("/usr/include") / subdir
        if not source.is_dir():
            raise ValueError(f"missing Linux development headers: {source}")
        (headers / source.name).symlink_to(source, target_is_directory=True)
    env = dict(os.environ, LC_ALL="C", SOURCE_DATE_EPOCH="1770000000")
    for key in ("MAKEFLAGS", "CFLAGS", "CPPFLAGS", "CXXFLAGS", "LDFLAGS", "LD_PRELOAD"):
        env.pop(key, None)

    def run(*cmd, cwd=build):
        subprocess.run(cmd, check=True, cwd=cwd, env=env)

    # Exact SHA-256 pins above cover the dsc, original and Debian patches.
    run("dpkg-source", "--no-check", "-x", DSC, src, cwd=work)
    adapt(src)
    run("../glibc-source/configure", "--prefix=/usr", "--libdir=/usr/lib/x86_64-linux-gnu",
        "--enable-multi-arch", "--disable-werror", "--disable-profile", "--disable-nscd",
        "--disable-static-pie", "--enable-bind-now", "--enable-stack-protector=strong",
        f"--with-headers={headers}", f"--with-pkgversion=Orbita {VERSION}",
        "libc_cv_slibdir=/lib/x86_64-linux-gnu", "libc_cv_rtlddir=/lib64",
        f"CFLAGS=-O2 -ffile-prefix-map={src}=glibc")
    run("make", "-s", f"-j{jobs}", "lib")
    result = work / "ld-orbita.so"
    run("strip", "--strip-unneeded", "-o", result, "elf/ld.so")
    size, digest = PIN.read_text(encoding="ascii").split()
    print("Link editor:", result.stat().st_size, sha256(result.read_bytes()).hexdigest(), flush=True)
    return verify(result.open("rb"), int(size), digest)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache", type=Path, default=ROOT / "target/rtld-cache")
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--jobs", type=int, default=min(4, os.cpu_count() or 1))
    args = parser.parse_args()
    if args.jobs < 1:
        parser.error("--jobs must be positive")
    OUT.parent.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(prefix="build-", dir=OUT.parent) as tmp:
        work = Path(tmp).resolve()
        sources(args.cache, work, args.offline)
        data = compile_linker(work, args.jobs)
        dest = work / "verified"
        dest.write_bytes(data)
        dest.replace(OUT)
    print("Verified Orbita link editor for the desktop packer:", OUT)


if __name__ == "__main__":
    main()
