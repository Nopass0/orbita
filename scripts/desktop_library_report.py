"""Report only the validated mapping records of one pinned private library."""
import hashlib
from pathlib import Path
import struct
import subprocess
import tempfile

import deb_command as deb
from yandex_inventory import DIRECTORY

NAME = "widgets/common.so"
LENGTH = 9_585_568


def mappings(source, module, *, addon=False):
    """Describe the ORBIMG directory, excluding all application payload."""
    if (len(module) != len(source) or len(module) < 64
            or not module.startswith(b"ORBIMG\x04\x01")
            or not source.startswith(b"\x7fELF\x02\x01\x01")):
        raise ValueError("bad private module")
    phnum = int.from_bytes(source[56:58], "little")
    entry, length, count, size = struct.unpack_from("<4I", module, 8)
    first = 64 + phnum * 56
    if (length != len(module) or not 1 <= count <= phnum <= 24
            or size != 64 + count * 28 or first > length or any(module[24:64])
            or any(module[size:first])):
        raise ValueError("bad private directory size")
    rows = list(struct.iter_unpack("<7I", module[64:size]))
    original_entry = int.from_bytes(source[24:32], "little")
    if entry != original_entry or (entry and not addon):
        raise ValueError("unexpected private entry")
    if entry:
        # The host reader allows an entry in a file-backed RX load. Match
        # the same load in both directories. Never enter the library.
        originals = struct.iter_unpack("<II6Q", source[64:first])
        executable = {(1, 5, off, addr, files, total, align)
                      for tag, rights, off, addr, _, files, total, align in originals
                      if tag == 1 and rights == 5 and files <= total and off + files <= length
                      and addr <= entry < addr + files}
        if executable.isdisjoint(rows):
            raise ValueError("private entry outside executable file data")
    last = max(off + files for _, _, off, _, files, _, _ in rows)
    if (not first <= last <= length or any(module[last:])
            or module[first:last] != source[first:last]):
        raise ValueError("unexpected changes to private segments")
    return dict(source_sha256=hashlib.sha256(source).hexdigest(),
                module_sha256=hashlib.sha256(module).hexdigest(),
                phnum=phnum, last=last, records=rows)


def inspect(package, pin, tool):
    """Use the host reader on a reviewed member without running vendor code."""
    if deb.digest(package) != pin:
        raise ValueError("private library requires the reviewed archive")
    with tempfile.TemporaryDirectory() as scratch:
        path = Path(scratch) / "module"

        def accept(key, item, stream):
            if key != DIRECTORY / NAME:
                return
            if (path.exists() or not item.isreg() or item.issparse()
                    or item.size != LENGTH or item.mode & 0o7777 != 0o644):
                raise ValueError("unexpected private library")
            with stream.extractfile(item) as data, path.open("xb") as output:
                output.write(data.read(LENGTH + 1))

        deb.archive_members(package, accept)
        if not path.is_file() or path.stat().st_size != LENGTH or deb.digest(package) != pin:
            raise ValueError("private library missing or package changed")
        needed = deb.needed(path, NAME, role="private")
        source = path.read_bytes()
        result = subprocess.run([tool.resolve(strict=True), "library"], input=source,
                                stdout=subprocess.PIPE, timeout=60, check=True)
        return dict(mappings(source, result.stdout), needed=sorted(needed))
