"""Measure the known i386 dependency boundary without executing the client.

PT_DYNAMIC and the string table must each belong to one complete file
range. Do not expose addresses, dependency path strings, or archive bytes.
"""
import hashlib
import re
import struct
import tarfile


CLIENT = "ubuntu12_32/steam"
SIZE = 10_599_244
DIGEST = "edae4158ad600e1f2fff711cd2335dc377eb12afbfbbf0048f9485565c1c177b"
LIBRARY = re.compile(rb"[a-zA-Z0-9_+][a-zA-Z0-9_.+-]{0,200}\.so(?:\.[0-9]+)*")
PROGRAM = struct.Struct("<8I")
DYNAMIC = struct.Struct("<II")


def describe(data):
    """Read direct DT_NEEDED entries from the initial 32-bit program."""
    if len(data) < 52 or data[:7] != b"\x7fELF\x01\x01\x01":
        raise ValueError("expected the little-endian 32-bit Steam client")
    kind, machine, version, entry, start = struct.unpack_from("<HHIII", data, 16)
    header, width, count = struct.unpack_from("<HHH", data, 40)
    if (kind not in (2, 3) or machine != 3 or version != 1 or header != 52
            or start < header or width != PROGRAM.size or not 1 <= count <= 256
            or start + width * count > len(data)):
        raise ValueError("invalid Steam i386 program table")
    loads, dynamic, interp = [], [], []
    for i in range(count):
        tag, off, addr, _, size, mem, flags, _ = PROGRAM.unpack_from(data, start + width * i)
        if tag not in (1, 2, 3):
            continue
        if off + size > len(data) or addr + mem > 1 << 32 or size > mem:
            raise ValueError("invalid Steam i386 segment")
        if tag == 1:
            loads.append((addr, off, size, flags))
        elif tag == 2:
            dynamic.append((addr, off, size))
        elif size <= 256:
            interp.append(data[off:off + size])
        else:
            raise ValueError("invalid Steam loader length")

    def offset(address, length):
        owners = [o + address - v for v, o, n, flags in loads
                  if flags & 4 and v <= address and address + length <= v + n]
        if len(owners) != 1:
            raise ValueError("unmapped or ambiguous Steam metadata")
        return owners[0]

    if (interp != [b"/lib/ld-linux.so.2\0"] or len(dynamic) != 1
            or sum(v <= entry < v + n for v, _, n, flags in loads if flags & 1) != 1):
        raise ValueError("unexpected Steam i386 entry layout")
    addr, off, size = dynamic[0]
    if not 0 < size <= 65536 or size % DYNAMIC.size or offset(addr, size) != off:
        raise ValueError("invalid Steam i386 dynamic segment")
    fields, needed = {}, []
    for pos in range(off, off + size, DYNAMIC.size):
        tag, value = DYNAMIC.unpack_from(data, pos)
        if tag == 0:
            break
        if tag == 1:
            needed.append(value)
        elif tag in (5, 10):
            if tag in fields:
                raise ValueError("ambiguous Steam string table")
            fields[tag] = value
    else:
        raise ValueError("unterminated Steam dynamic segment")
    if not 0 < len(needed) <= 128 or 5 not in fields or not 0 < fields.get(10, 0) <= 4 << 20:
        raise ValueError("missing or excessive Steam dynamic metadata")
    base = offset(fields[5], fields[10])
    end = base + fields[10]
    names = []
    for index in needed:
        first = base + index
        stop = data.find(b"\0", first, min(end, first + 256))
        if index == 0 or stop < 0 or not LIBRARY.fullmatch(data[first:stop]):
            raise ValueError("invalid Steam dependency name")
        names.append(data[first:stop].decode("ascii"))
    return dict(needed=sorted(set(names)), executable_segments=sum(bool(f & 1) for _, _, _, f in loads),
                writable_executable_segments=sum(f & 3 == 3 for _, _, _, f in loads))


def client(source):
    data = source.read(SIZE + 1)
    if len(data) != SIZE or hashlib.sha256(data).hexdigest() != DIGEST:
        raise ValueError("unexpected inner Steam client")
    return data


class Names:
    """Report filename matches only. Links and regular files remain distinct."""
    def __init__(self):
        self.regular = set()
        self.links = set()

    def observe(self, key, item):
        if not key.startswith("ubuntu12_32/") or any(x in ("", ".", "..") for x in key.split("/")):
            return
        name = key.rsplit("/", 1)[-1]
        if not name.isascii() or not LIBRARY.fullmatch(name.encode("ascii")):
            return
        if item.issym() or item.islnk():
            self.links.add(name)
        elif item.type in (tarfile.REGTYPE, tarfile.AREGTYPE) and not item.issparse() and item.size:
            self.regular.add(name)

    def report(self, needed):
        names = set(needed) | {"ld-linux.so.2"}
        return dict(regular=sorted(names & self.regular), links_only=sorted(names & self.links - self.regular),
                    absent=sorted(names - self.regular - self.links))
