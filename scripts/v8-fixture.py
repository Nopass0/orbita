#!/usr/bin/env python3
"""Build an offline V8 probe for the x86-64 Orbita ELF fixture.

This packages trusted, pinned Debian libraries. Only the guest runs the probe.
Do not use this test-only image for normal system installation.
"""

import argparse
import gzip
from hashlib import sha256
import io
import os
from pathlib import Path
import re
import runpy
import subprocess
import tarfile
import tempfile
from urllib.parse import urlparse

FIXTURES = Path(__file__).resolve().parent / "fixtures" / "elf"
DOWNLOAD = runpy.run_path(str(Path(__file__).with_name("elf-fixture.py")))["download"]
SONAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9.+_-]{0,95}")
LOADER = "ld-linux-x86-64.so.2"
ENGINE = "libnode.so.115"
PACKAGES = frozenset("""
    libnode-dev libnode115 libbrotli1 libc6 libcares2 libgcc-s1 libicu76
    libnghttp2-14 libssl3t64 libstdc++6 libuv1t64 libzstd1 zlib1g
""".split())


def catalog():
    rows = {}
    for line in (FIXTURES / "v8-debs.lock").read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        key, group, length, digest, url = line.split()
        name = key.removeprefix("deb-")
        parts = urlparse(url)
        if (key != "deb-" + name or group != "v8" or name not in PACKAGES
                or name in rows or not 0 < int(length) < 20 << 20
                or not re.fullmatch("[0-9a-f]{64}", digest)
                or parts.scheme != "https" or parts.netloc != "deb.debian.org"
                or parts.query or parts.params or parts.fragment
                or not parts.path.startswith("/debian/pool/main/")
                or ".." in Path(parts.path).parts
                or not Path(parts.path).name.startswith(name + "_")
                or not parts.path.endswith("_amd64.deb")):
            raise ValueError("invalid V8 package entry")
        rows[name] = int(length), digest, url
    if rows.keys() != PACKAGES:
        raise ValueError("incomplete V8 package set")
    return rows


def dependencies(path):
    report = subprocess.check_output(
        ["readelf", "-dW", path], env=dict(os.environ, LC_ALL="C"), text=True)
    names = re.findall(r"\(NEEDED\)\s+Shared library: \[([^]]+)\]", report)
    if not all(SONAME.fullmatch(name) and ".." not in name for name in names):
        raise ValueError("unexpected ELF dependency")
    return names


def libraries(binary, folder, expected=None):
    pending = set(dependencies(binary))
    if expected is None and ENGINE not in pending:
        raise ValueError("expected a direct V8 library dependency")
    pending.add(LOADER)
    found = {}
    while pending:
        name = pending.pop()
        if name in found:
            continue
        source = (folder / name).resolve(strict=True)
        if source.parent != folder.resolve() or not source.is_file() or len(found) >= 32:
            raise ValueError("invalid or excessive set of guest libraries")
        found[name] = source
        pending.update(dependencies(source))
    if expected is not None and expected != found.keys():
        raise ValueError("unapproved worker dependency set")
    return found


VUE_SHA256 = "370d04e6832c40b8a5557cd40b1d34bf1413195fb1d42f37106f2b50f6b07bc0"


def dom_sources(vue):
    # The offline fixture only runs reviewed sources. A user-provided path
    # cannot select a different framework build or inject arbitrary code.
    if vue.is_symlink() or not vue.is_file() or vue.stat().st_size != 562_700:
        raise ValueError("expected vue@3.5.13/dist/vue.global.js")
    with vue.open("rb") as source:
        payload = source.read(562_701)
    if sha256(payload).hexdigest() != VUE_SHA256:
        raise ValueError("incorrect SHA-256 for vue.global.js")
    browser = runpy.run_path(str(Path(__file__).with_name("build-js.py")))
    return dict(bootstrap=browser["browser_source"](), framework=payload,
                counter=(FIXTURES / "v8-counter.js").read_bytes())


def dom_header(vue=None):
    header = bytearray()
    if vue is None:
        browser = runpy.run_path(str(Path(__file__).with_name("build-js.py")))
        sources = dict(bootstrap=browser["browser_source"]())
    else:
        sources = dom_sources(vue)
    for name, data in sources.items():
        if len(data) > 1 << 20 or b"\x00" in data or b')orbitaV8"' in data:
            raise ValueError("invalid V8 DOM fixture source")
        header.extend(b'constexpr char ' + name.encode('ascii') + b'[] = R"orbitaV8(')
        header.extend(data)
        header.extend(b')orbitaV8";\n')
    return header


def compile_probe(directory, vue=None, worker=False):
    include = directory / "usr/include/node"
    libs = directory / "usr/lib/x86_64-linux-gnu"
    binary = directory / "v8"
    flags = []
    if vue is not None or worker:
        (directory / "v8-sources.inc").write_bytes(dom_header(vue))
        flags = ["-I" + str(directory)]
        if not worker:
            flags.append("-DORBITA_V8_DOM")
    source = "v8-worker.cc" if worker else "v8.cc"
    subprocess.run([
        "x86_64-linux-gnu-g++", "-std=c++17", "-O2", "-fPIE", "-pie", "-fno-rtti",
        "-Wall", "-Wextra", "-Werror", "-isystem", include, *flags, FIXTURES / source,
        "-L" + str(libs), "-Wl,-rpath-link," + str(libs),
        "-Wl,--build-id=none", "-Wl,-z,relro,-z,now", "-lnode", "-o", binary,
    ], check=True)
    data = binary.read_bytes()
    if data[:7] != b"\x7fELF\x02\x01\x01" or data[16:20] != b"\x03\0\x3e\0":
        raise ValueError("expected a position-independent x86-64 probe")
    return data, libraries(binary, libs)


def pack(output, binary, closure, trace=False, worker=False):
    if worker and trace:
        raise ValueError("V8 workers must not record script messages")
    # Fixed gzip FNAME describes the message size of this build. No path,
    # user data or timestamp enters the reproducible worker archive.
    label = "orbita-v8-4m" if worker else ""
    with gzip.GzipFile(filename=label, mode="wb", fileobj=output, compresslevel=1, mtime=0) as gz:
        with tarfile.open(fileobj=gz, mode="w|", format=tarfile.USTAR_FORMAT) as tar:
            def write(name, contents):
                item = tarfile.TarInfo(name)
                item.size = len(contents)
                tar.addfile(item, io.BytesIO(contents))

            if not worker:
                write("test.args", b"@offline\t/home/v8\n")
            if trace:
                write("debug.trace", b"")
            write("home/v8", binary)
            for name, source in sorted(closure.items()):
                prefix = "lib64/" if name == LOADER else "lib/x86_64-linux-gnu/"
                item = tarfile.TarInfo(prefix + name)
                item.size = source.stat().st_size
                with source.open("rb") as data:
                    tar.addfile(item, data)


def archive(output, cache, trace=False, vue=None, worker=False, static=False):
    if static and not worker:
        raise ValueError("V8 15.8 is only available for a private worker")
    if worker and (trace or vue is not None):
        raise ValueError("a V8 worker cannot contain test inputs")
    cache.mkdir(parents=True, exist_ok=True)
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        packages = catalog()
        if static:
            from v8_static import DEBIAN, SO, compile_worker
            packages = {k: packages[k] for k in DEBIAN}
        for entry in packages.values():
            source = DOWNLOAD(cache, *entry)
            subprocess.run(["dpkg-deb", "--extract", source, root], check=True)
        if static:
            image = compile_worker(root, cache, DOWNLOAD, FIXTURES, dom_header())
            binary = image.read_bytes()
            closure = libraries(image, root / "usr/lib/x86_64-linux-gnu", SO)
        else:
            binary, closure = compile_probe(root, vue, worker)
        with output.open("wb") as dest:
            pack(dest, binary, closure, trace, worker)
        kind = "worker" if worker else "probe"
        print(f"x86-64 V8 {kind} · {len(closure)} shared objects · {output.stat().st_size} bytes")


def native_worker(output, cache, builder):
    """Link all code at build time and ship only a standalone ORBIMG."""
    from v8_static import compile_worker

    if output.suffix != ".orbimg" or output.exists():
        raise ValueError("use a new .orbimg destination")
    cache.mkdir(parents=True, exist_ok=True)
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        image = compile_worker(root, cache, DOWNLOAD, FIXTURES, dom_header(), native=True)
        subprocess.run([builder, "import", image, output], check=True)
    subprocess.run([builder, "verify", output], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--cache", type=Path, default=Path("target/elf-cache"))
    parser.add_argument("--trace", action="store_true")
    parser.add_argument("--vue", type=Path, metavar="vue.global.js",
                        help="include the browser DOM and the pinned Vue 3.5.13 app")
    version = parser.add_mutually_exclusive_group()
    version.add_argument("--native-15", action="store_true",
                         help="build a static V8 15.8 ORBIMG with direct script calls")
    parser.add_argument("--import-using", type=Path, metavar="ORBITA_BUILD")
    version.add_argument("--worker-15", action="store_true",
                         help="build the private V8 15.8 worker with the static engine archive")
    version.add_argument("--worker", action="store_true",
                        help="build the private browser worker without any probe entry or Vue")
    args = parser.parse_args()
    if args.native_15:
        if args.trace or args.vue or not args.import_using:
            parser.error("--native-15 requires --import-using and excludes test inputs")
        native_worker(args.output, args.cache, args.import_using)
        return
    if args.import_using:
        parser.error("--import-using requires --native-15")
    archive(args.output, args.cache, args.trace, args.vue, args.worker or args.worker_15,
            static=args.worker_15)


if __name__ == "__main__":
    main()
