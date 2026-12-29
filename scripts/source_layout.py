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


def table_order(spans, fields, offsets):
    """Describe distances in a single R span, never raw dynamic pointers."""
    labels = {4: "hash", 5: "strings", 6: "symbols", 7: "rela", 23: "plt",
              0x6ffffef5: "gnu_hash", 0x6ffffff0: "versym", 0x6ffffffe: "versions"}
    keys = (5, 6, 7, 10, 0x6ffffff0, 0x6ffffffe, 0x6fffffff)
    if any(key not in fields for key in keys) or not offsets or max(offsets) >= fields[10]:
        return None
    order = sorted((fields[k], label) for k, label in labels.items() if k in fields)
    first = order[0][0]
    end = max(order[-1][0] + 1, fields[5] + fields[10])
    if not any(s["flags"] == 4 and s["relative"] <= first and end <= s["relative"] + s["stored"]
               for s in spans):
        return None
    order.append((fields[5] + min(offsets), "first_name"))
    order.append((fields[5] + fields[10], "strings_end"))
    order.sort()
    return dict(order=[name for _, name in order],
                gaps=[b[0] - a[0] for a, b in zip(order, order[1:])],
                groups=fields[0x6fffffff])


def placements(spans, fields, offsets):
    """Identify every owner by its ordinal; never publish the pointer value.

    Some linkers place a hash table away from the symbol names, so the
    single-R table_order measurement can be absent for a valid package.
    """
    if not offsets or not {5, 6, 7, 10}.issubset(fields):
        return None
    labels = {3: "got", 4: "hash", 5: "strings", 6: "symbols", 7: "rela",
              12: "init", 13: "fini", 23: "plt", 25: "init_array", 26: "fini_array",
              0x6ffffef5: "gnu_hash", 0x6ffffff0: "versym", 0x6ffffffe: "versions"}
    widths = {3: 8, 4: 8, 5: fields[10], 6: 24, 7: fields.get(8, 24),
              23: fields.get(2, 24), 25: fields.get(27, 8), 26: fields.get(28, 8),
              0x6ffffef5: 16, 0x6ffffff0: 2, 0x6ffffffe: 16}
    owners = {}
    for tag, label in labels.items():
        if tag not in fields:
            continue
        width = widths.get(tag, 1)
        start = fields[tag]
        owners[label] = next((i for i, span in enumerate(spans)
                              if width and span["relative"] <= start
                              and start + width <= span["relative"] + span["stored"]), None)
    # Distances only within a validated span. Useful when comparing the
    # two possible orders of VERSYM, VERNEED and the strings table.
    tables = {}
    for i, span in enumerate(spans):
        entries = [(fields[k], name) for k, name in labels.items()
                   if owners.get(name) == i and k not in (3, 12, 13, 25, 26)]
        if owners["strings"] == i and max(offsets) < fields[10]:
            entries.extend(((fields[5] + min(offsets), "first_name"),
                            (fields[5] + fields[10], "strings_end")))
        if len(entries) > 1:
            entries.sort()
            tables[str(i)] = {"order": [name for _, name in entries],
                              "gaps": [b[0] - a[0] for a, b in zip(entries, entries[1:])]}
    return dict(owners=owners, tables=tables, pie=bool(fields.get(0x6ffffffb, 0) & 0x08000000),
                other_flags=bool(fields.get(30, 0) & ~8 or fields.get(0x6ffffffb, 0) & ~0x08000001))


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
        tags, offsets, fields = [], [], {}
        for tag, value in TAG.iter_unpack(block(*dynamic)):
            if tag == 0:
                break
            if tag == 1:
                offsets.append(value)
            else:
                tags.append(tag)
                fields[tag] = value
        else:
            raise ValueError("unterminated dynamic table")
        report["dynamic"] = dict(offset=dynamic[0], bytes=dynamic[1], needed=len(offsets),
                                 tags=sorted(set(tags)), names_span=max(offsets) - min(offsets) if offsets else 0)

        order = table_order(spans, fields, offsets) if kind == 3 and base == 0 else None
        if order:
            report["dynamic"]["tables"] = order
        elif kind == 3 and base == 0:
            split = placements(spans, fields, offsets)
            if split:
                report["dynamic"]["placement"] = split
    return report


def summarize(path):
    """A failed observation must never make an unsupported client eligible."""
    try:
        with path.open("rb") as stream:
            return inspect(stream, path.stat().st_size)
    except (OSError, ValueError):
        return None
