#!/usr/bin/env python3
"""Exercise the negotiated classic source ceiling in a trusted offline V8 pipe build."""
import argparse
import mmap
from pathlib import Path

from check_v8_client import batch as sdk_batch, run as sdk_run
from check_v8_inspector import require
from check_v8_timing import BOOT, DOM, FLUSH, LOOKUP, REPLY, TIMING, request, run, timed

CLASSIC = 8 << 20
ORDINARY = 512 << 10


def check(worker):
    with worker.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as image:
        require(image.find(b"OBV1:CLASSIC08MB") % 16 == 0, "missing aligned classic capability")

    # A check in the following command detects truncation of the end of
    # the source. Eight MiB are accepted only on the native classic path.
    tail = "globalThis.received=137;"
    src = " " * (CLASSIC - len(tail)) + tail
    steps = BOOT + [(0, src), (0, "if(globalThis.received!==137) throw 1")]
    result = run(worker, request(1, TIMING | FLUSH, steps) + REPLY)
    timed(result, LOOKUP, (1, 1, 2, 2, 0, 0, 1), data=DOM)

    for mode, size in [(0, CLASSIC + 1), (2, ORDINARY + 1), (6, ORDINARY + 1),
                       (4, ORDINARY + 1), (5, 2049)]:
        bad = request(1, FLUSH, BOOT + [(mode, " " * size)])
        require(not run(worker, bad), f"oversize mode {mode} reached installation")

    oversized = b" " * ((4 << 20) + 1)
    packet = sdk_batch(1, [(1, b"a", oversized), (0, b"b", b"1")])
    require(not sdk_run(worker, packet), "browser-only limit reached SDK client")
    print("V8_LARGE_CLASSIC_PASS  exact 8 MiB, timing, overflow, modules, DOM, URL and SDK limits")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    check(parser.parse_args().worker.resolve(strict=True))
