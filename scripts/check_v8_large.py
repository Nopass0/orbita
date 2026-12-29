#!/usr/bin/env python3
"""Exercise the negotiated classic source ceiling in a trusted offline V8 pipe build."""
import argparse
import mmap
import subprocess
from pathlib import Path

from check_v8_client import batch as sdk_batch, run as sdk_run
from check_v8_inspector import require
from check_v8_timing import BOOT, DOM, FLUSH, LOOKUP, REPLY, TIMING, done, request, run, timed

CLASSIC = 8 << 20
ORDINARY = 512 << 10


def retained_source(worker):
    # Later batches must not invalidate the source backing a live function.
    # Keep the aggregate within the same 14 MiB external classic budget.
    end = "globalThis.saved=function keep(){return 42};"
    source = " " * (CLASSIC - len(end)) + end
    first = request(1, FLUSH, BOOT) + REPLY
    setup = [(4, "[1,4,false,true]"), (5, "https://example.test/s.js")]
    second = request(2, FLUSH, setup + [(0, source)])
    # When the owner budget is full the next source takes the original path.
    extra = " " * (1 << 20)
    third = request(3, FLUSH, [(0, extra + "globalThis.more=23;")])
    fourth = request(4, FLUSH, [(0, extra + 'globalThis.label="рендер★";')])
    check = ('if(saved()!==42||more!==23||label!=="рендер★"||'
             '!saved.toString().includes("function keep"))throw 1;')
    fifth = request(5, FLUSH, [(0, extra + "saved();"), (0, check)])
    expected = LOOKUP + b"".join(done(index, data=DOM) for index in range(1, 6))
    require(run(worker, first + second + third + fourth + fifth) == expected,
            "retained source changed after another packet or UTF-8 fallback")


def unicode_source(worker):
    # Force two-, three- and four-byte characters across a 16 KiB block.
    # Keep all functions observable after subsequent packets, including
    # the first packet that does not fit the remaining external quota.
    stream = [request(1, FLUSH, BOOT) + REPLY]
    checks = []
    cases = [("é", 1), ("★", 1), ("★", 2), ("😀", 1), ("😀", 2), ("😀", 3), ("я", 1)]
    for index, (char, left) in enumerate(cases):
        lead = f'globalThis.fn{index}=function(){{return "'
        body = lead.rjust((16 << 10) - left) + char + '";};'
        source = body + " " * ((1 << 20) - len(body.encode()))
        stream.append(request(index + 2, FLUSH, [(0, source)]))
        checks.append(f'if(fn{index}()!=="{char}"||!fn{index}.toString().includes("{char}"))throw 1;')
    stream.append(request(len(stream) + 1, FLUSH, [(0, "".join(checks))]))
    expected = LOOKUP + b"".join(done(i + 1, data=DOM) for i in range(len(stream)))
    require(run(worker, b"".join(stream)) == expected, "UTF-8 split or source lifetime error")


def large_document(worker):
    cap = 12 << 20
    profile = {"ORBITA_V8_DOCUMENT_HEAP": "96", "ORBITA_V8_CLASSIC_MIB": "12"}

    def exchange(data, env=profile):
        p = subprocess.run([worker], input=data, capture_output=True, timeout=30, check=True, env=env)
        require(not p.stderr, "unexpected native worker diagnostics")
        return p.stdout

    start = request(1, FLUSH, BOOT) + REPLY
    expected = LOOKUP + done(1, data=DOM)
    for word in ("test", "Привет★"):
        tail = 'globalThis.keep=function(){return "' + word + '"};'
        source = " " * (cap - len(tail.encode())) + tail
        # Deliver as a late script, then observe its last bytes in a new frame.
        late = request(2, FLUSH, [(5, "https://example.test/app.js"), (0, source)])
        check = request(3, FLUSH, [(0, 'if(keep()!=="' + word + '")throw 1;')])
        require(exchange(start + late + check) == expected + done(2, data=DOM) + done(3, data=DOM),
                "late 12 MiB source changed or was truncated")

    # Use all 18 MiB over separate batches. Local code must retain early
    # functions without renewing the per-source or per-packet allowance.
    def padded(size, tail):
        return " " * (size - len(tail.encode())) + tail

    before = 5_387_327
    early = padded(before, 'globalThis.saved=function early(){return "начало"};')
    late = padded(cap, 'globalThis.extra=function late(){return 17};')
    last = padded((18 << 20) - before - cap,
                  'if(saved()!=="начало"||extra()!==17||!saved.toString().includes("early"))throw 1;')
    stream = start + b"".join(request(i, FLUSH, [(0, src)])
                               for i, src in enumerate((early, late, last), start=2))
    require(exchange(stream) == expected + b"".join(done(i, data=DOM) for i in range(2, 5)),
            "lost retained code after a full late source on a large document")

    for mode, size in ((0, cap + 1), (2, ORDINARY + 1), (6, ORDINARY + 1),
                       (4, ORDINARY + 1), (5, 2049)):
        invalid = request(1, FLUSH, BOOT + [(mode, " " * size)])
        require(not exchange(invalid), f"oversized mode {mode} on large document")
    invalid = request(1, FLUSH, BOOT + [(0, " " * (CLASSIC + 1))])
    for env in ({}, {"ORBITA_V8_DOCUMENT_HEAP": "96"}, {"ORBITA_V8_CLASSIC_MIB": "12"},
                profile | {"ORBITA_V8_CLASSIC_MIB": "120"}):
        require(not exchange(invalid, env), "missing or invalid memory grant accepted")


def check(worker):
    with worker.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as image:
        require(image.find(b"OBV1:CLASSIC08MB") % 16 == 0, "missing aligned classic capability")
        require(image.find(b"OBV1:CLASSIC12MB") % 16 == 0, "missing aligned large classic capability")

    # A check in the following command detects truncation of the end of
    # the source. Eight MiB are accepted only on the native classic path.
    tail = "globalThis.received=137;"
    src = " " * (CLASSIC - len(tail)) + tail
    steps = BOOT + [(0, src), (0, "if(globalThis.received!==137) throw 1")]
    result = run(worker, request(1, TIMING | FLUSH, steps) + REPLY)
    timed(result, LOOKUP, (1, 1, 2, 2, 0, 0, 1), data=DOM)

    large_document(worker)
    retained_source(worker)
    unicode_source(worker)
    for mode, size in [(0, CLASSIC + 1), (2, ORDINARY + 1), (6, ORDINARY + 1),
                       (4, ORDINARY + 1), (5, 2049)]:
        bad = request(1, FLUSH, BOOT + [(mode, " " * size)])
        require(not run(worker, bad), f"oversize mode {mode} reached installation")

    oversized = b" " * ((4 << 20) + 1)
    packet = sdk_batch(1, [(1, b"a", oversized), (0, b"b", b"1")])
    require(not sdk_run(worker, packet), "browser-only limit reached SDK client")
    print("V8_LARGE_CLASSIC_PASS  exact 8 and 12 MiB, timing, overflow, modules, DOM, URL and SDK limits")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    check(parser.parse_args().worker.resolve(strict=True))
