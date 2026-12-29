#!/usr/bin/env python3
"""Check a bounded heap-limit exit using only a trusted native V8 pipe fixture."""
import argparse
from pathlib import Path
import resource
import subprocess

from check_v8_inspector import require
from check_v8_timing import BOOT, DOM, FLUSH, LOOKUP, REPLY, done, request
from native_v8 import check_browser_source


def check(worker):
    check_browser_source(worker)
    start = request(1, FLUSH, BOOT) + REPLY
    first = LOOKUP + done(1, data=DOM)
    # The same 300 rows retain 37.5 MiB even with compressed pointers
    # and 75 MiB without compression. An invalid value must stay compact.
    wide = {"ORBITA_V8_DOCUMENT_HEAP": "96"}
    cases = [({}, 4, 0), ({}, 300, 121), (wide, 300, 0),
             ({"ORBITA_V8_DOCUMENT_HEAP": "960"}, 300, 121),
             (wide, 960, 121), ({}, 4, 0)]
    for env, rows, expected in cases:
        source = f"globalThis.rows=Array.from({{length:{rows}}},()=>Array(32768).fill(42));"
        data = start + request(2, FLUSH, [(0, source)])
        # V8 itself can emit data to stderr before its OOM callback. The
        # guest has no descriptors. Discard host diagnostics unconditionally.
        child = subprocess.run([worker], input=data, env=env, stdout=subprocess.PIPE,
                               stderr=subprocess.DEVNULL, timeout=45, check=False)
        require(child.returncode == expected, f"unexpected V8 exit status {child.returncode} at {rows} rows")
        require(child.stdout == first + (done(2, data=DOM) if not expected else b""),
                "missing prior flush or unexpected reply after exhaustion")
    print("V8_DOCUMENT_FAILURE_PASS  compact and wide limits, recovery, no fabricated reply")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    check(parser.parse_args().worker.resolve(strict=True))
