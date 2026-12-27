"""Build the pinned V8 15.8 worker. No Node headers or Node runtime."""
import gzip
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tarfile

STATIC = (
    41_726_845, "c5182b69b5530da17d086a99deb595509af439cc26cc3612713087ebd75b7894",
    "https://github.com/denoland/rusty_v8/releases/download/v158.1.0/"
    "librusty_v8_release_x86_64-unknown-linux-gnu.a.gz",
)
CRATE = (
    37_807_635, "9d75077d9df3edb43e4826380649c15c228af8f3d4b4fa1f9565341e8bff6d0f",
    "https://static.crates.io/crates/v8/v8-158.1.0.crate",
)
LIB_SIZE = 209_471_970
LIB_SHA256 = "5ca01bfadbdfe887340ce138c97ec59b2f1efa2c554509e8027c990086dd7c97"
DEBIAN = ("libc6", "libgcc-s1", "libstdc++6")
SO = frozenset(("libc.so.6", "libgcc_s.so.1", "libstdc++.so.6",
                "libm.so.6", "ld-linux-x86-64.so.2"))


def library(source, dest):
    digest = hashlib.sha256()
    left = LIB_SIZE
    with gzip.open(source, "rb") as compressed, dest.open("xb") as target:
        while left:
            data = compressed.read(min(left, 1 << 20))
            if not data:
                raise ValueError("short V8 archive")
            target.write(data)
            digest.update(data)
            left -= len(data)
        if compressed.read(1) or digest.hexdigest() != LIB_SHA256:
            raise ValueError("incorrect V8 archive")


def headers(source, dest):
    """Only copy ordinary headers, never symlinks or archive metadata."""
    prefix = "v8-158.1.0/v8/include/"
    room = 16 << 20
    with tarfile.open(source, "r|gz") as archive:
        for item in archive:
            if not item.name.startswith(prefix) or item.isdir():
                continue
            relative = Path(item.name[len(prefix):])
            if (not item.isfile() or not relative.parts or relative.is_absolute()
                    or ".." in relative.parts or not 0 <= item.size <= room):
                raise ValueError("invalid V8 header")
            room -= item.size
            target = dest / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            with archive.extractfile(item) as body, target.open("xb") as output:
                shutil.copyfileobj(body, output)
    if not (dest / "v8.h").is_file():
        raise ValueError("missing V8 header")


def compile_worker(root, cache, download, fixtures, bootstrap, *, native=False, test_pipe=False):
    """The lock pins the same temporal_capi as the matching v8 crate."""
    if test_pipe and not native:
        raise ValueError("the SDK client test requires the standalone worker")
    includes = root / "v8-headers"
    engine = root / "libv8.a"
    library(download(cache, *STATIC), engine)
    headers(download(cache, *CRATE), includes)
    (root / "v8-sources.inc").write_bytes(bootstrap)
    build = root / "temporal"
    subprocess.run([
        "cargo", "build", "--locked", "--release", "--target-dir", build,
        "--manifest-path", fixtures / "v8-temporal/Cargo.toml",
    ], check=True)
    link = (["-DORBITA_NATIVE_V8", "-fPIE", "-static-pie"]
            if native else ["-fPIE", "-pie"])
    if test_pipe:
        link.append("-DORBITA_V8_TEST_PIPE")
    # The .cc extension selects C++ in both drivers. For static linking
    # keep the bundled runtime and omit the automatic -lstdc++.
    compiler = os.environ.get("ORBITA_V8_CC", "x86_64-linux-gnu-gcc") if native else "x86_64-linux-gnu-g++"
    subprocess.run([
        compiler, "-DORBITA_V8_STATIC", "-std=c++20", "-O2",
        *link, "-fno-rtti", "-fno-exceptions", "-ffunction-sections",
        "-fdata-sections", "-Wall", "-Wextra", "-Werror", "-isystem", includes,
        "-I", root, fixtures / "v8-worker.cc", engine, build / "release/liborb_temporal.a",
        "-Wl,--gc-sections", "-Wl,--build-id=none", "-Wl,-z,relro,-z,now",
        "-s", "-ldl", "-lm", "-pthread", "-o", root / "v8",
    ], check=True)
    return root / "v8"
