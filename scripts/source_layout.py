"""Read bounded metadata from a package member during host QA.

This is not an admission check. Never run the source file, assume an address
from its header is a file offset, or copy bytes from it into the report.
"""
from struct import Struct

HEADER = Struct("<16sHHIQQQIHHHHHH")
PROGRAM = Struct("<II6Q")
TAG = Struct("<qQ")
LIMIT = 512 << 20
PAGE = 4096


def inspect(stream, length):
    """Summarize a regular input in at most 64 + 64*56 + 32768 bytes."""
    def block(start, size):
        if not 0 <= start <= length or not 0 <= size <= length - start:
            raise ValueError("outside input")
        stream.seek(start)
        data = stream.read(size)
        if len(data) != size:
            raise ValueError("short read")
        return data

    if not HEADER.size <= length <= LIMIT:
        raise ValueError("length")
    ident, kind, cpu, version, _, table, _, _, size, stride, count, *_ = HEADER.unpack(block(0, HEADER.size))
    if (ident[:7] != b"\x7fELF\x02\x01\x01" or cpu != 62 or kind not in (2, 3) or version != 1
            or size != HEADER.size or stride != PROGRAM.size or table < size or not 1 <= count <= 64):
        raise ValueError("header")
    headers = block(table, count * stride)
    spans, dynamic, extra = [], None, {}
    top, base = 0, None
    for code, flags, offset, virtual, _, stored, memory, alignment in PROGRAM.iter_unpack(headers):
        if (stored and (offset > length or stored > length - offset)) or virtual + memory > 1 << 64:
            raise ValueError("member range")
        if code == 1:
            if (not memory or stored > memory or flags & ~7 or offset % PAGE != virtual % PAGE
                    or alignment > 1 and (alignment & (alignment - 1) or offset % alignment != virtual % alignment)):
                raise ValueError("span")
            if base is None:
                base = virtual // PAGE * PAGE
            if virtual < top:
                raise ValueError("overlap")
            top = virtual + memory
            spans.append(dict(flags=flags, offset=offset, relative=virtual - base,
                              stored=stored, memory=memory, align=alignment))
        elif code == 2:
            if dynamic is not None or not 0 < stored <= 32768 or stored % TAG.size:
                raise ValueError("dynamic")
            dynamic = (offset, stored)
        elif code in (3, 7, 0x6474e551, 0x6474e552):
            key = {3: "interpreter", 7: "tls", 0x6474e551: "stack", 0x6474e552: "relro"}[code]
            if key in extra:
                raise ValueError("duplicate header")
            extra[key] = dict(flags=flags, stored=stored, memory=memory, align=alignment)
    if not spans:
        raise ValueError("no load")
    report = dict(bytes=length, pie=kind == 3, abi=ident[7], header_count=count, table_offset=table,
                  mapped_span=(top - base + PAGE - 1) // PAGE * PAGE, spans=spans, **extra)
    if dynamic:
        tags, offsets = [], []
        for tag, value in TAG.iter_unpack(block(*dynamic)):
            if tag == 0:
                break
            if tag == 1:
                offsets.append(value)
            else:
                tags.append(tag)
        else:
            raise ValueError("unterminated dynamic table")
        report["dynamic"] = dict(offset=dynamic[0], bytes=dynamic[1], needed=len(offsets),
                                 tags=sorted(set(tags)), names_span=max(offsets) - min(offsets) if offsets else 0)
    return report


def summarize(path):
    """A failed observation must never make an unsupported client eligible."""
    try:
        with path.open("rb") as stream:
            return inspect(stream, path.stat().st_size)
    except (OSError, ValueError):
        return None
