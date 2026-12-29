#!/usr/bin/env python3
"""Exercise a trusted local V8 stdio build with generated scripts only.

Keep the aggregate sizes of the first 109 and next five external scripts
from the navigation measurement. The distribution within each group is
synthetic. The remaining eleven fill the large document's 18 MiB pool.
This tests execution and retention. It does not replay network traffic,
exercise the Rust request broker or show a media player.
"""
import argparse
import json
import mmap
import struct
import subprocess
from pathlib import Path

from check_v8_inspector import require
from check_v8_timing import BOOT, FLUSH, LOOKUP, REPLY, TIMING, REPORT, request

ENV = {"ORBITA_V8_DOCUMENT_HEAP": "96", "ORBITA_V8_CLASSIC_MIB": "12"}
ADD = """
if (inlines !== 11 || parts !== 109) throw Error("missing dependency");
globalThis.received = globalThis.loads = 0;
for (let i = 0; i < 16; ++i) {
    const tag = document.createElement("script");
    tag.async = false;
    tag.setAttribute("src", "/follow-" + i + ".js");
    tag.onload = () => {
        if (loads++ !== i) throw Error("load sequence");
        if (loads === 16 && received === 16) document.title = "Loaded 16";
    };
    document.head.appendChild(tag);
}
"""


def sizes(total, count):
    size, rest = divmod(total, count)
    return [size + (i < rest) for i in range(count)]


EARLY = [928_096, 570_000, 463_797]
EARLY.extend(sizes(5_863_762 - sum(EARLY), 106))
LATE = [163_271, 5_717_377]
LATE.extend(sizes(11_767_455 - sum(EARLY) - sum(LATE), 3))
LATE.extend(sizes((18 << 20) - sum(EARLY) - sum(LATE), 11))


def replies(data, expected):
    require(data.startswith(LOOKUP), "unexpected initial lookup")
    offset = len(LOOKUP)
    rows = []
    for index in range(1, expected + 1):
        require(offset + 17 <= len(data), "incomplete OBV1 response")
        size, magic, seq, kind, errors = struct.unpack_from("<I4sIBI", data, offset)
        end = offset + 4 + size
        require(13 <= size <= 512 << 10 and end <= len(data)
                and seq == index and magic == b"OBV1" and not kind and not errors,
                "invalid response or V8 exception")
        body = data[offset + 17:end]
        if index == 1:
            require(len(body) >= REPORT.size, "missing timing report")
            timing = REPORT.unpack_from(body, len(body) - REPORT.size)
            require(timing[3] == 121 and timing[-1] == 255, "missing initial script steps")
            body = body[:-REPORT.size]
        message = json.loads(body)
        require(isinstance(message, list) and 8 <= len(message) <= 11
                and message[2] == [] and message[7] == 0, "DOM error or extra request")
        rows.append(message)
        offset = end
    require(offset == len(data), "unexpected worker output")
    return rows


def handles(message):
    require(len(message) == 11 and isinstance(message[10], list) and len(message[10]) == 16,
            "expected exactly 16 dynamic tags")
    nodes = []
    for row in message[10]:
        require(isinstance(row, list) and len(row) == 2 and row[1] is False
                and type(row[0]) is int and 3 < row[0] <= 0xffff_ffff and row[0] not in nodes,
                "expected distinct ordered script handles")
        nodes.append(row[0])
    return nodes


def exchange(worker, stream, expected):
    process = subprocess.run([worker], input=stream, capture_output=True, env=ENV,
                             check=True, timeout=75)
    require(not process.stderr, "unexpected worker diagnostics")
    return replies(process.stdout, expected)


def check(worker, word):
    retained = 0
    chunk = f'globalThis.savedFns.push(function item(){{return "{word}"}});'
    chunk += "/*" + "x" * (512 - len(chunk.encode()) - 4) + "*/"

    def source(size, prefix):
        nonlocal retained
        count, padding = divmod(size - len(prefix.encode()), 512)
        retained += count
        result = prefix + chunk * count + " " * padding
        require(len(result.encode()) == size, "invalid source padding")
        return result

    steps = BOOT + [(0, "globalThis.inlines=(globalThis.inlines||0)+1;globalThis.savedFns??=[];")] * 11
    steps += [(0, source(size, "globalThis.parts=(globalThis.parts||0)+1;")) for size in EARLY]
    first = request(1, FLUSH | TIMING, steps + [(0, ADD), (4, "[2]")]) + REPLY
    del steps
    nodes = handles(exchange(worker, first, 1)[0])
    stream = [first]
    for i, (key, size) in enumerate(zip(nodes, LATE, strict=True)):
        body = source(size, f"if(globalThis.received++!=={i})throw Error('order');")
        stream.append(request(i + 2, FLUSH, [
            (4, f"[1,{key},false,true]"), (5, f"https://example.test/follow-{i}.js"), (0, body)]))
    assertion = (f'if (document.title!=="Loaded 16" || received!==16 || loads!==16 || '
                 f'savedFns.length!=={retained} || savedFns[0]()!=="{word}" || '
                 f'savedFns.at(-1)()!=="{word}") throw Error("lost source")')
    stream.append(request(18, FLUSH, [(0, assertion)]))
    # The first run discovers handles. Every assertion applies to a second
    # process with a fresh realm and the entire sequence of 18 packets.
    rows = exchange(worker, b"".join(stream), 18)
    require(handles(rows[0]) == nodes and all(len(m) < 11 or m[10] == [] for m in rows[1:]),
            "unstable handles or unexpected additional elements")
    print("V8_FANOUT_PASS", "ASCII" if word.isascii() else "UTF8",
          f"initial={len(EARLY) + 12} late={len(LATE)} external_bytes={sum(EARLY) + sum(LATE)}",
          f"retained={retained} loads=16 replies={len(rows)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path, help="trusted, locally built V8 test executable")
    worker = parser.parse_args().worker.resolve(strict=True)
    with worker.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as image:
        for mib in ("08", "12"):
            require(image.find(f"OBV1:CLASSIC{mib}MB".encode()) % 16 == 0,
                    "missing negotiated classic capacity")
    for word in ("frame", "кадр"):
        check(worker, word)


if __name__ == "__main__":
    main()
