#!/usr/bin/env python3
"""Resolve or build a static V8 worker for Orbita desktop, Live USB and Setup.

Use --v8-native or ORBITA_V8_NATIVE to build offline with a trusted worker.
Otherwise Linux x86-64 hosts can build the pinned V8 release from source
headers, a verified archive and the local browser bootstrap. No worker runs
on the build host.
"""
import argparse
import hashlib
import mmap
import os
from pathlib import Path
import platform
import runpy
import subprocess
from tempfile import TemporaryDirectory

SCRIPTS = Path(__file__).resolve().parent
ROOT = SCRIPTS.parent
SOURCES = SCRIPTS / "fixtures/elf"
CACHE = ROOT / "target/orbita-v8"
STATIC = runpy.run_path(str(SCRIPTS / "v8_static.py"))
download = runpy.run_path(str(SCRIPTS / "locked_download.py"))["download"]


def browser_source():
    source = runpy.run_path(str(SCRIPTS / "build-js.py"))["browser_source"]()
    if not source or len(source) > 1 << 20 or b"\x00" in source or b')orbitaV8"' in source:
        raise ValueError("invalid V8 browser bootstrap")
    return source


def bootstrap():
    source = browser_source()
    return b'constexpr char bootstrap[] = R"orbitaV8(' + source + b')orbitaV8";\n'


def key(header):
    """Include the runtime, wire protocol, imports, Temporal and linked V8 pins."""
    h = hashlib.sha256()
    h.update(header)
    temporal = SOURCES / "v8-temporal"
    files = [Path(__file__).resolve(), SCRIPTS / "v8_static.py", SOURCES / "v8-worker.cc",
             *SOURCES.glob("v8-*.h"), *SOURCES.glob("v8-*.inc"),
             temporal / "Cargo.toml", temporal / "Cargo.lock",
             *(temporal / "src").rglob("*.rs")]
    for item in sorted(files):
        h.update(item.relative_to(ROOT).as_posix().encode() + b"\0")
        h.update(hashlib.sha256(item.read_bytes()).digest())
    return h.hexdigest()


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def check_browser_source(path):
    """Compare the full embedded DOM with this checkout without starting V8.

    This catches a stale but otherwise valid worker, including a supplied
    offline build. The ORBIMG verifier and trusted provenance are still needed.
    """
    expected = browser_source() + b"\0"
    with path.open("rb") as stream:
        if os.fstat(stream.fileno()).st_size >= len(expected):
            with mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as image:
                if image.find(expected) >= 0:
                    return
    raise ValueError(f"V8 browser source mismatch for {path}. Rebuild the worker from this checkout.")


def local(path):
    if path.suffix != ".orbimg" or path.is_symlink() or not path.is_file():
        raise ValueError("--v8-native needs an ordinary local .orbimg file")
    check_browser_source(path)
    return path.resolve()


def compile_worker(output, header, cache, builder):
    cache.mkdir(parents=True, exist_ok=True)
    # Only the standalone process image survives the temporary link tree.
    with TemporaryDirectory(dir=output.parent) as tmp:
        binary = STATIC["compile_worker"](Path(tmp), cache, download, SOURCES, header, native=True)
        for args in (["import", binary, output], ["verify", output]):
            subprocess.run([*builder, *args], cwd=ROOT, check=True)


def select(path=None, *, cache=None, builder=None):
    """Resolve the worker before packing. Never select a different engine on failure."""
    if path is not None:
        return local(path)
    if os.environ.get("ORBITA_V8_NATIVE"):
        return local(Path(os.environ["ORBITA_V8_NATIVE"]))
    header = bootstrap()
    stamp = key(header)
    image = CACHE / (stamp + ".orbimg")
    checksum = image.with_suffix(".sha256")
    if image.is_file() and checksum.is_file():
        if (image.is_symlink() or checksum.is_symlink() or checksum.stat().st_size != 65
                or digest(image) + "\n" != checksum.read_text(encoding="ascii")):
            raise ValueError(f"V8 cache mismatch for {image}. Supply a trusted --v8-native image.")
        return local(image)
    if platform.system() != "Linux" or platform.machine().lower() not in ("x86_64", "amd64"):
        raise ValueError("supply --v8-native WORKER.orbimg or ORBITA_V8_NATIVE from a Linux x86-64 build")
    CACHE.mkdir(parents=True, exist_ok=True)
    if cache is None:
        cache = Path(os.environ.get("ORBITA_V8_CACHE", CACHE / "downloads"))
    if builder is None:
        builder = ["cargo", "run", "--release", "--locked", "-p", "orbita-build", "--"]
    with TemporaryDirectory(dir=CACHE) as tmp:
        worker = Path(tmp) / "v8-engine.orbimg"
        compile_worker(worker, header, cache, builder)
        local(worker)
        receipt = worker.with_suffix(".sha256")
        receipt.write_bytes((digest(worker) + "\n").encode("ascii"))
        worker.replace(image)
        receipt.replace(checksum)
    return image


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--v8-native", type=Path, help="use an existing trusted image")
    parser.add_argument("--import-using", type=Path, help="local orbita-build binary")
    parser.add_argument("--cache", type=Path, help="verified download cache")
    args = parser.parse_args()
    builder = [args.import_using.resolve()] if args.import_using else None
    try:
        worker = select(args.v8_native, cache=args.cache, builder=builder)
    except ValueError as exc:
        parser.error(str(exc))
    print(digest(worker), worker)


if __name__ == "__main__":
    main()
