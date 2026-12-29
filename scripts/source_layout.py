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


def owner(spans, start, width, field="relative"):
    """Expose only distances within one fully file-backed owner."""
    if width <= 0:
        return None
    rows = []
    for i, span in enumerate(spans):
        before = start - span[field]
        after = span["stored"] - before - width
        if before >= 0 and after >= 0:
            rows.append(dict(owner=i, before=before, after=after))
    return rows[0] if len(rows) == 1 else None


def header_placement(spans, base, offset, virtual, width):
    """File and virtual coordinates must resolve independently to one load."""
    file = owner(spans, offset, width, "offset")
    address = owner(spans, virtual-base, width)
    return dict(file=file, address=address, equal=offset == virtual-base,
                same_delta=file is not None and file == address)


def writable_placement(spans, base, offset, virtual, stored, memory):
    """Measure file and memory bounds independently, even for an empty TLS template.

    Only report distances relative to a containing load. An empty interval at
    the boundary of two loads has no unique file owner. The memory owner
    still determines whether both deltas agree with the reader's rule.
    """
    if not memory or stored > memory:
        return None
    rows = []
    for i, span in enumerate(spans):
        delta = virtual - base - span["relative"]
        after = span["memory"] - delta - memory
        if delta < 0 or after < 0:
            continue
        file_delta = offset - span["offset"]
        rows.append(dict(owner=i, writable=span["flags"] == 6, before=delta, after=after,
                         same_delta=delta == file_delta, template_fits=(
                             0 <= file_delta <= span["stored"] - stored),
                         zero_fill=delta >= span["stored"]))
    return rows[0] if len(rows) == 1 else None


def version_groups(block, spans, fields, offsets):
    """Inspect relative distances within one bounded, read-only requirement list."""
    if not {10, 0x6ffffffe, 0x6fffffff}.issubset(fields):
        return None
    start, groups = fields[0x6ffffffe], fields[0x6fffffff]
    stops = [fields[t] for t in (0x6ffffef5, 7) if t in fields and fields[t] > start]
    if not stops or not 1 <= groups <= min(37, len(offsets)):
        return None
    length = min(stops)-start
    interval = owner(spans, start, length)
    if interval is None or not 32 <= length <= 3584 or start % 4:
        return None
    span = spans[interval["owner"]]
    if span["flags"] != 4:
        return None
    data = block(span["offset"] + interval["before"], length)
    need, aux = Struct("<HHIII"), Struct("<IHHII")
    counts, nexts, distances = [], [], []
    available = set(offsets)
    occupied = set()
    at, packed_cursor = 0, 16 * groups
    adjacent = packed = True
    result = dict(shape="other", counts=counts, header_next=nexts, aux_delta=distances)

    def claim(pos):
        if pos % 16 or pos + 16 > length or pos in occupied:
            return False
        occupied.add(pos)
        return True

    for i in range(groups):
        if not claim(at):
            return result
        version, n, name, delta, step = need.unpack_from(data, at)
        if (version != 1 or not 1 <= n <= 64 or name not in available
                or delta < 16 or at + delta + n*16 > length
                or (step == 0) != (i == groups-1) or at + step > length):
            return result
        available.remove(name)
        counts.append(n)
        nexts.append(step)
        distances.append(delta)
        adjacent &= delta == 16 and step in (0, 16*(1+n))
        packed &= at == i*16 and at+delta == packed_cursor and step in (0, 16)
        packed_cursor += n*16
        for j in range(n):
            pos = at + delta + j*16
            if not claim(pos):
                return result
            _, _, _, label, jump = aux.unpack_from(data, pos)
            if not 0 < label < fields[10] or jump != (16 if j+1 < n else 0):
                return result
        at += step
    end = len(occupied) * 16
    if max(occupied) + 16 == end and 0 <= length-end <= 7 and not any(data[end:]):
        result.update(shape="adjacent" if adjacent else "packed" if packed else "other",
                      padding=length-end)
    return result


def inspect(stream, length):
    """At most 64 + 64*56 + 32768 + 28 + 3584 bytes, independent of the file size."""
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
    phdr = interp = tls = None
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
            dynamic_header = (offset, virtual, stored, memory)
        elif code == 6:
            if phdr is not None:
                raise ValueError("duplicate PHDR")
            phdr = (flags, offset, virtual, stored, memory, alignment)
        elif code in (3, 7, 0x6474e551, 0x6474e552):
            key = {3: "interpreter", 7: "tls", 0x6474e551: "stack", 0x6474e552: "relro"}[code]
            if key in extra:
                raise ValueError("duplicate header")
            extra[key] = dict(flags=flags, stored=stored, memory=memory, align=alignment)
            if code == 3:
                interp = (offset, virtual, stored)
            elif code == 7:
                tls = (offset, virtual, stored, memory)
    if not spans:
        raise ValueError("no load")
    report = dict(bytes=length, pie=kind == 3, abi=ident[7], header_count=count, table_offset=table,
                  mapped_span=(top - base + PAGE - 1) // PAGE * PAGE, spans=spans, **extra)
    if phdr:
        flags, offset, virtual, stored, memory, align = phdr
        placement = header_placement(spans, base, offset, virtual, stored)
        report["phdr"] = dict(placement, align=align, aligned_8=not (offset | virtual) % 8,
                              matches=(flags == 4 and offset == virtual-base == table == 64
                                       and stored == memory == count*stride and align == 8
                                       and placement["same_delta"]))
    if interp:
        offset, virtual, stored = interp
        placement = header_placement(spans, base, offset, virtual, stored)
        placement["canonical"] = (stored == 28 and placement["file"] is not None
                                  and block(offset, stored) == b"/lib64/ld-linux-x86-64.so.2\0")
        report["interpreter"]["placement"] = placement
    if tls:
        report["tls"]["placement"] = writable_placement(spans, base, *tls)
    if dynamic:
        report["dynamic_header"] = writable_placement(spans, base, *dynamic_header)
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

        if kind == 3 and base == 0:
            if 6 in fields:
                report["dynamic"]["symbols"] = dict(
                    row=owner(spans, fields[6], 24), aligned_8=not fields[6] % 8,
                    entry_24=fields.get(11) == 24)
            versions = version_groups(block, spans, fields, offsets)
            if versions is not None:
                report["dynamic"]["version_groups"] = versions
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
