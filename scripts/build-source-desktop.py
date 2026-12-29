"""Build a pinned system-only tar for linked desktop programs, without extraction."""
import argparse
from collections import Counter
import hashlib
import io
import os
from pathlib import Path
import posixpath
import re
import runpy
import subprocess
import tarfile
import tempfile

PROFILES = Path(__file__).resolve().parents[1] / "crates/orbita-linux-abi/profiles"
SOURCE_LOCK = PROFILES / "telegram-desktop.lock"
VOLUME_LOCK = PROFILES / "source-desktop.lock"
BLOCK = 256 << 10
LIB = "usr/lib/x86_64-linux-gnu"
LOADER = LIB + "/ld-linux-x86-64.so.2"
ALIAS = "usr/lib64/ld-linux-x86-64.so.2"
MODULES = {LIB, LIB + "/gconv", LIB + "/gdk-pixbuf-2.0/2.10.0/loaders",
           LIB + "/gtk-3.0/3.0.0/immodules", LIB + "/gtk-3.0/3.0.0/printbackends"}
FONTS = {"usr/share/fonts/truetype/dejavu/DejaVu" + name + ".ttf"
         for name in ("Sans", "Sans-Bold", "Serif", "Serif-Bold")}
LOCALE = {"usr/lib/locale/C.utf8/LC_" + name for name in (
    "ADDRESS", "COLLATE", "CTYPE", "IDENTIFICATION", "MEASUREMENT", "MESSAGES/SYS_LC_MESSAGES",
    "MONETARY", "NAME", "NUMERIC", "PAPER", "TELEPHONE", "TIME")}
GCONV = {LIB + "/gconv/" + name for name in (
    "gconv-modules", "gconv-modules.cache", "gconv-modules.d/gconv-modules-extra.conf")}
XKB = "usr/share/X11/xkb/"
# This pin binds all selected names, roles and symlink targets, including
# individual keyboard data paths. No open-ended directory copy is allowed.
DIRECTORY_SHA256 = "26017afa995241e8869ca2015822de4f82fc25651c17d104115351da43376b4b"
COUNTS = {"library": 369, "linker": 1, "data": 310, "link": 76}


def lock(path, limit):
    size, digest = path.read_text(encoding="ascii").split()
    if (not re.fullmatch(r"[1-9][0-9]{0,8}", size) or not re.fullmatch(r"[0-9a-f]{64}", digest)
            or int(size) > limit or int(size) % 512):
        raise ValueError("invalid volume lock")
    return int(size), digest


class Checked:
    """Verify every block up front and again on access if the input changed."""
    def __init__(self, source):
        self.file = source
        self.size, digest = lock(SOURCE_LOCK, 384 << 20)
        blocks = (self.size + BLOCK - 1) // BLOCK
        self.first = 48 + blocks * 32
        if os.fstat(source.fileno()).st_size != self.first + self.size:
            raise ValueError("unexpected source size")
        self.table = source.read(self.first)
        if (self.table[:8] != b"ORBRDY01" or int.from_bytes(self.table[8:16], "little") != self.size
                or hashlib.sha256(self.table).hexdigest() != digest):
            raise ValueError("invalid source block table")
        for i in range(blocks):
            self.verify(i)
        self.pos = 0
        self.cached = None

    def verify(self, index):
        at = index * BLOCK
        self.file.seek(self.first + at)
        length = min(BLOCK, self.size - at)
        data = self.file.read(length)
        slot = 48 + 32 * index
        if len(data) != length or hashlib.sha256(data).digest() != self.table[slot:slot + 32]:
            raise ValueError("invalid profile block")
        return data

    def tell(self):
        return self.pos

    def seekable(self):
        return True

    def seek(self, at, whence=0):
        if whence != 0 or not 0 <= at <= self.size:
            raise ValueError("outside verified body")
        self.pos = at
        return at

    def read(self, size):
        if not 0 <= size <= BLOCK:
            raise ValueError("invalid archive read")
        end = min(self.size, self.pos + size)
        out = bytearray()
        while self.pos < end:
            index, offset = divmod(self.pos, BLOCK)
            if self.cached != index:
                self.data = self.verify(index)
                self.cached = index
            take = min(end - self.pos, BLOCK - offset)
            out.extend(self.data[offset:offset + take])
            self.pos += take
        return bytes(out)


def role(name):
    parent, leaf = posixpath.split(name)
    if name in (LOADER, ALIAS):
        return "linker"
    if parent in MODULES and re.fullmatch(r"[A-Za-z0-9_+.-]+\.so(?:\.[A-Za-z0-9_-]+)*", leaf):
        return "library"
    if name in FONTS | LOCALE | GCONV:
        return "data"
    if name.startswith(XKB) and name[len(XKB):].split("/")[0] in (
            "compat", "geometry", "keycodes", "rules", "symbols", "types"):
        return "data"
    return None


def directory(rows):
    pins = []
    for name, (kind, link, _) in sorted(rows.items()):
        pins.append(f"{kind}\t{name}\t{link}\n")
        current = name
        for _ in range(8):
            if current not in rows:
                raise ValueError("dangling system link")
            target = rows[current][1]
            if not target:
                break
            current = posixpath.normpath(posixpath.join(posixpath.dirname(current), target))
        else:
            raise ValueError("system link loop")
    return hashlib.sha256("".join(pins).encode("ascii")).hexdigest()


def select(archive):
    rows = {}
    for entry in archive:
        name = entry.name.removeprefix("./")
        kind = role(name)
        if kind is None or entry.isdir():
            continue
        if (name in rows or not name.isascii() or any(part in ("", ".", "..") for part in name.split("/"))
                or any(ord(c) < 32 for c in name)):
            raise ValueError("invalid system member")
        if entry.issym():
            link = entry.linkname
            if (not link or link.startswith("/") or entry.size
                    or ("/" in link and (name != ALIAS or link != "../lib/x86_64-linux-gnu/ld-linux-x86-64.so.2"))):
                raise ValueError("invalid system link")
            rows[name] = ("link", link, entry)
        elif entry.isfile() and 0 < entry.size <= 16 << 20:
            rows[name] = (kind, "", entry)
        else:
            raise ValueError("unexpected system member type")
    if Counter(k for k, _, _ in rows.values()) != COUNTS or directory(rows) != DIRECTORY_SHA256:
        raise ValueError("different system component set")
    return rows


def emit(source, output, convert=None):
    # Debian package tars are concatenated in the authenticated body.
    with tarfile.open(fileobj=source, mode="r:", ignore_zeros=True) as archive:
        rows = select(archive)
        with tarfile.open(fileobj=output, mode="w", format=tarfile.USTAR_FORMAT) as tar:
            for name, (kind, target, entry) in sorted(rows.items()):
                info = tarfile.TarInfo(name)
                if target:
                    info.type = tarfile.SYMTYPE
                    info.mode = 0o777
                    info.linkname = target
                    tar.addfile(info)
                    continue
                source.seek(entry.offset_data)
                header = source.read(8)
                if convert and kind != "data":
                    source.seek(entry.offset_data)
                    payload = convert(kind, source.read(entry.size))
                    if len(payload) != entry.size:
                        raise ValueError("changed module slot length")
                    header = payload[:8]
                if kind == "data":
                    if header.startswith((b"ORBIMG", b"\x7fELF", b"#!", b"MZ")):
                        raise ValueError("executable in data tree")
                    info.mode = 0o444
                else:
                    if header != (b"ORBIMG\x03\x01" if kind == "linker" else b"ORBIMG\x04\x01"):
                        raise ValueError("incorrect module kind")
                    info.mode = 0o555
                info.size = entry.size
                if convert and kind != "data":
                    tar.addfile(info, io.BytesIO(payload))
                else:
                    with archive.extractfile(entry) as stream:
                        tar.addfile(info, stream)


def publish(source, destination, convert=None):
    """Publish only a complete volume that matches both pins."""
    expected = lock(VOLUME_LOCK, 64 << 20)
    output = tempfile.NamedTemporaryFile(dir=destination.parent, delete=False)
    temporary = Path(output.name)
    try:
        with output as out:
            emit(source, out, convert)
            length = out.tell()
            out.seek(0)
            digest = hashlib.file_digest(out, "sha256").hexdigest()
            if (length, digest) != expected:
                raise ValueError("different desktop system volume")
        os.link(temporary, destination)
    finally:
        temporary.unlink()
    return expected


def build(source, destination):
    with source.open("rb") as raw:
        return publish(Checked(raw), destination)


def system_packages(catalog):
    """Return only pinned Debian packages. The client archive is never fetched."""
    for key, size, digest, url in catalog:
        if key == "telegram":
            continue
        if not (key.startswith("deb-") and url.startswith("https://deb.debian.org/debian/")
                and url.endswith(".deb") and 0 < size <= 64 << 20):
            raise ValueError("unexpected system input")
        yield key, size, digest, url


def from_packages(cache, destination, tool, editor):
    """Build directly from the original Debian packages and the Orbita linker."""
    here = Path(__file__).resolve().parent
    api = runpy.run_path(str(here / "elf-fixture.py"))
    ready = runpy.run_path(str(here / "elf_ready.py"))
    cache.mkdir(parents=True, exist_ok=True)
    data = bytearray()
    for _, size, digest, url in system_packages(api["catalog"](["telegram"])):
        path = api["download"](cache, size, digest, url)
        content = path.read_bytes()
        if len(content) != size or hashlib.sha256(content).hexdigest() != digest:
            raise ValueError("changed system package")
        label, archive = ready["deb_data"](content)
        ready["append_tar"](data, archive, label)

    def convert(kind, payload):
        if kind == "linker":
            payload = editor.read_bytes()
        return subprocess.run([tool.resolve(), kind], input=payload, stdout=subprocess.PIPE,
                              check=True, timeout=30).stdout

    return publish(io.BytesIO(data), destination, convert)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="local ORBRDY01 input or a package cache with --modules")
    parser.add_argument("output", type=Path, help="new system-only tar")
    parser.add_argument("--modules", type=Path, help="build directly from Debian using the source_module host tool")
    parser.add_argument("--editor", type=Path, default=Path("target/orbita-rtld/ld-orbita.so"))
    args = parser.parse_args()
    if args.modules:
        size, digest = from_packages(args.source, args.output, args.modules, args.editor)
    else:
        size, digest = build(args.source, args.output)
    print(f"{size} {digest}  {args.output}")
