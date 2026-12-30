"""Identify the script and initial client in two pinned Steam packages.

Diagnostic only. Match fixed member names in the archive stream, without
following a link, materializing a file tree or invoking any supplied code.
"""
import hashlib
import lzma
import struct
import tarfile

import steam_runtime as runtime

PINS = {
    "steam-installer": ("1:1.0.0.83~ds-3", 61_644,
                        "f71e9406349f43fd86563e99b893d89f46a9d8d83a439aade6bc3efb60c685e4"),
    "steam-launcher": ("1:1.0.0.87", 20_379_390,
                       "765aba9a0ed339a50226ceb614fcc9879a991ba184098bc8de920efb12c714a4"),
}
LINK = "usr/bin/steam"
SCRIPT = "usr/lib/steam/bin_steam.sh"
DEBIAN = "usr/games/steam"
ARCHIVES = frozenset("usr/lib/steam/" + name for name in (
    "bootstraplinux_ubuntu12_32.tar.xz", "bootstraplinux_ubuntu12_64.tar.xz", "bootstrap.tar.xz"))
FILES = frozenset(("steam.sh", "ubuntu12_32/steam", "ubuntu12_64/steam",
                   "ubuntu12_32/steam-runtime/run.sh", "ubuntu12_32/steam-runtime/setup.sh",
                   "ubuntu12_64/steamwebhelper"))
MAX_UNPACKED = 256 << 20


class XzReader:
    """A single bounded XZ stream with checksum and end-of-input checking."""
    def __init__(self, source):
        self.source = source
        self.decoder = lzma.LZMADecompressor(format=lzma.FORMAT_XZ, memlimit=128 << 20)
        self.total = 0

    def read(self, n):
        if n == 0:
            return b""
        while not self.decoder.eof:
            buf = b""
            if self.decoder.needs_input:
                buf = self.source.read(65536)
                if not buf:
                    raise ValueError("truncated Steam bootstrap")
            out = self.decoder.decompress(buf, max_length=min(n, MAX_UNPACKED + 1 - self.total))
            self.total += len(out)
            if self.total > MAX_UNPACKED:
                raise ValueError("excessive Steam bootstrap")
            if out:
                return out
        if self.decoder.unused_data or self.source.read(1):
            raise ValueError("unexpected data following Steam bootstrap")
        return b""


def executable(header, size):
    """Describe a little-endian x86 client, never issue an execution plan."""
    if header.startswith(b"#!"):
        shell = header.partition(b"\n")[0][2:].strip()
        allowed = (b"/bin/sh", b"/bin/bash", b"/usr/bin/bash", b"/usr/bin/env bash")
        return dict(format="script", shell=shell.decode() if shell in allowed else "other")
    if len(header) < 52 or not header.startswith(b"\x7fELF") or header[5:7] != b"\x01\x01":
        return dict(format="other")
    kind, machine, version = struct.unpack_from("<HHI", header, 16)
    bits = {(1, 3): 32, (2, 62): 64}.get((header[4], machine))
    if bits is None or kind not in (2, 3) or version != 1:
        return dict(format="other")
    if bits == 32:
        start, width, count = struct.unpack_from("<I10xHH", header, 28)
        record = struct.Struct("<II8xII8x")
    else:
        if len(header) < 64:
            raise ValueError("truncated Steam client header")
        start, width, count = struct.unpack_from("<Q14xHH", header, 32)
        record = struct.Struct("<I4xQ16xQQ8x")
    if width != record.size or not 0 < count <= 256 or start + count * width > len(header):
        raise ValueError("invalid Steam program table")
    loader = None
    loads = 0
    for i in range(count):
        segment, offset, length, memory = record.unpack_from(header, start + i * width)
        if segment == 1:
            if length > memory or (length and offset + length > size):
                raise ValueError("invalid Steam load segment")
            loads += 1
        if segment == 3:
            if loader is not None or not 1 <= length <= 256 or offset + length > len(header):
                raise ValueError("invalid Steam interpreter")
            path = header[offset:offset + length]
            known = (b"/lib/ld-linux.so.2\0", b"/lib64/ld-linux-x86-64.so.2\0")
            loader = path[:-1].decode() if path in known else "other"
    if not loads:
        raise ValueError("Steam client has no loadable segments")
    return dict(format="i386" if bits == 32 else "x86-64", bits=bits,
                interpreter=loader, load_segments=loads)


def identity(archive, item, *, client=False):
    if client and item.size != runtime.SIZE:
        raise ValueError("wrong inner Steam client size")
    if item.issym() or item.islnk():
        return dict(format="link")
    if (item.type not in (tarfile.REGTYPE, tarfile.AREGTYPE) or item.issparse()
            or item.mode & 0o6000 or not item.mode & 0o100 or not 0 < item.size <= 64 << 20):
        raise ValueError("invalid Steam executable member")
    with archive.extractfile(item) as src:
        if client:
            data = runtime.client(src)
            return dict(bytes=len(data), sha256=runtime.DIGEST, **executable(data[:65536], len(data)),
                        **runtime.describe(data))
        header = src.read(65536)
        h = hashlib.sha256(header)
        total = len(header)
        while block := src.read(65536):
            h.update(block)
            total += len(block)
    if total != item.size:
        raise ValueError("incomplete Steam member")
    return dict(bytes=total, sha256=h.hexdigest(), **executable(header, total))


def bootstrap(source):
    stream = XzReader(source)
    files = {}
    names = runtime.Names()
    try:
        with tarfile.open(fileobj=stream, mode="r|") as archive:
            for index, item in enumerate(archive):
                if index >= 32768:
                    raise ValueError("excessive Steam bootstrap entries")
                key = item.name.removeprefix("./")
                names.observe(key, item)
                if key not in FILES:
                    continue
                if key in files:
                    raise ValueError("ambiguous Steam bootstrap member")
                files[key] = identity(archive, item, client=key == runtime.CLIENT)
        # tarfile may stop at the first end marker, before the XZ checksum.
        while stream.read(65536):
            pass
    except (tarfile.TarError, lzma.LZMAError, EOFError) as exc:
        raise ValueError("invalid Steam bootstrap stream") from exc
    client = files.get(runtime.CLIENT)
    if not client or "needed" not in client:
        raise ValueError("missing regular Steam client")
    client["name_matches"] = names.report(client["needed"])
    return dict(unpacked=stream.total, files=files)


def inspect(package, info, archive_members, digest):
    name = info["Package"]
    if PINS.get(name) != (info["Version"], package.stat().st_size, info["sha256"]):
        return None
    is_debian = name == "steam-installer"
    script = DEBIAN if is_debian else SCRIPT
    report = {"script_path": "/" + script}

    def accept(path, item, archive):
        key = str(path)
        if key == script:
            if "script" in report:
                raise ValueError("duplicate Steam script")
            report["script"] = identity(archive, item)
        elif not is_debian and key == LINK:
            if ("link" in report or not item.issym() or item.size
                    or item.linkname not in ("../lib/steam/bin_steam.sh", "/" + SCRIPT)):
                raise ValueError("unexpected Steam entry link")
            report["link"] = "/" + LINK
        elif not is_debian and key in ARCHIVES:
            if ("archive" in report or item.type not in (tarfile.REGTYPE, tarfile.AREGTYPE)
                    or item.issparse() or item.mode & 0o6111 or not 0 < item.size <= 32 << 20):
                raise ValueError("invalid Steam bootstrap member")
            with archive.extractfile(item) as source:
                report["archive"] = dict(path="/" + key, bytes=item.size, **bootstrap(source))

    archive_members(package, accept)
    if (report.get("script", {}).get("format") != "script"
            or (not is_debian and ("link" not in report or "archive" not in report))
            or digest(package) != info["sha256"]):
        raise ValueError("inconsistent Steam package")
    return report
