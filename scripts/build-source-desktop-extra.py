#!/usr/bin/env python3
"""Build a separate indexed volume of pinned desktop system libraries only.

The user application, original desktop volume and linker are never inputs.
No package member runs. The caller supplies a local DEB cache and Orbita's
source_module host tool. A fresh output directory receives one verified pair.
"""
import argparse
import hashlib
import io
import os
from pathlib import Path
import re
import runpy
import subprocess
import tarfile
import tempfile

from deb_command import label, needed
from elf_ready import deb_data


HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
INDEX = runpy.run_path(str(HERE / "build-source-desktop-index.py"))
PORTS = ROOT / "tests/linux-packages/ports.lock"
MANIFEST = ROOT / "crates/orbita-linux-abi/profiles/source-desktop-extra.list"
LIB = "usr/lib/x86_64-linux-gnu/"
BASE = {"libc.so.6", "libcap.so.2", "libdbus-1.so.3", "libexpat.so.1",
        "libffi.so.8", "libm.so.6", "libresolv.so.2", "libz.so.1"}
DIRECT = {21, 25, 28, 29, 30, 31, 32, 33, 34}


def profile():
    rows = {}
    roots = {}
    for line in MANIFEST.read_text(encoding="ascii").splitlines():
        if line.startswith("#"):
            continue
        bit, key, name, *deps = line.split()
        if (not re.fullmatch(r"deb-[a-z0-9.+-]+", key)
                or name in rows or name in BASE or name in deps
                or deps != sorted(set(deps)) or not deps
                or not all(label(n) and n.startswith("lib") and ".so" in n for n in [name, *deps])):
            raise ValueError("invalid library specification")
        rows[name] = key, set(deps)
        if bit != "-":
            if int(bit) in roots:
                raise ValueError("duplicate reader ID")
            roots[int(bit)] = name
    if set(roots) != DIRECT or len(rows) != 28 or list(rows) != sorted(rows):
        raise ValueError("unexpected desktop supply set")
    seen = set()
    todo = list(roots.values())
    while todo:
        name = todo.pop()
        if name in seen:
            continue
        seen.add(name)
        if name in rows:
            todo.extend(rows[name][1])
        elif name not in BASE:
            raise ValueError("unresolved dependency")
    if seen != rows.keys() | BASE:
        raise ValueError("unreachable dependency")
    return rows


def packages(keys):
    pins = {}
    for line in PORTS.read_text(encoding="ascii").splitlines():
        if not line or line.startswith("#"):
            continue
        key, _, size, digest, url = line.split()
        if key not in keys:
            continue
        name = url.rsplit("/", 1)[1]
        if (key in pins or not 0 < int(size) <= 16 << 20
                or not re.fullmatch(r"[0-9a-f]{64}", digest)
                or not url.startswith("https://deb.debian.org/debian/pool/main/")
                or not label(name.replace("~", "-"))
                or not name.startswith(key[4:] + "_") or not name.endswith("_amd64.deb")):
            raise ValueError("invalid dependency pin")
        pins[key] = name, int(size), digest
    if pins.keys() != keys:
        raise ValueError("missing dependency pin")
    return pins


def contents(cache, pin):
    name, size, digest = pin
    path = cache / name
    if path.is_symlink() or not path.is_file() or path.stat().st_size != size:
        raise ValueError("missing or changed package")
    with path.open("rb") as stream:
        data = stream.read(size + 1)
    if len(data) != size or hashlib.sha256(data).hexdigest() != digest:
        raise ValueError("changed package")
    return deb_data(data)[1]


def member(package, name):
    with tarfile.open(fileobj=io.BytesIO(package), mode="r:*") as tar:
        files = {}
        for item in tar:
            path = item.name.removeprefix("./")
            if not path.startswith(LIB):
                continue
            leaf = path[len(LIB):]
            if "/" in leaf or item.isdir():
                continue
            if leaf in files:
                raise ValueError("ambiguous system module")
            files[leaf] = item
        for _ in range(8):
            item = files.get(name)
            if item is None:
                break
            if item.isfile() and 0 < item.size <= 16 << 20:
                with tar.extractfile(item) as stream:
                    data = stream.read(item.size)
                if len(data) == item.size:
                    return data
            if not item.issym() or item.size or not label(item.linkname):
                break
            name = item.linkname
    raise ValueError("unavailable system module")


def convert(tool, name, deps, source):
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "module"
        path.write_bytes(source)
        if needed(path, name, role="dlopen") != deps:
            raise ValueError("different library dependencies")
    result = subprocess.run([tool.resolve(strict=True), "library"], input=source,
                            stdout=subprocess.PIPE, check=True, timeout=60).stdout
    if len(result) != len(source) or result[:8] != b"ORBIMG\x04\x01":
        raise ValueError("incorrect module type")
    return result


def build(cache, tool):
    rows = profile()
    pins = packages({key for key, _ in rows.values()})
    volume = io.BytesIO()
    previous = None
    with tarfile.open(fileobj=volume, mode="w:", format=tarfile.USTAR_FORMAT) as tar:
        for name, (key, deps) in rows.items():
            if previous != key:
                package = contents(cache, pins[key])
                previous = key
            data = convert(tool, name, deps, member(package, name))
            info = tarfile.TarInfo(LIB + name)
            info.mode = 0o555
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
    # The page indexer verifies the complete volume and every prefix read.
    volume.seek(0)
    index = INDEX["encode"](volume, extra=True)
    if (len(index), INDEX["digest"](index)) != INDEX["pinned"](INDEX["EXTRA_INDEX"], 256 << 10):
        raise ValueError("different desktop supplement index")
    return volume.getvalue(), index


def publish(cache, tool, output):
    data, index = build(cache, tool)
    # Create both files in a new private directory. Never touch the base
    # archive, existing files or an existing output directory.
    output.mkdir(mode=0o700)
    made = []
    try:
        for name, payload in (("extra.tar", data), ("extra.idx", index)):
            path = output / name
            with path.open("xb") as stream:
                made.append(path)
                stream.write(payload)
                stream.flush()
                os.fsync(stream.fileno())
    except BaseException:
        for path in reversed(made):
            path.unlink(missing_ok=True)
        output.rmdir()
        raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cache", type=Path)
    parser.add_argument("output", type=Path, help="new directory containing extra.tar and extra.idx")
    parser.add_argument("--modules", type=Path, required=True, help="source_module binary")
    args = parser.parse_args()
    publish(args.cache, args.modules, args.output)
