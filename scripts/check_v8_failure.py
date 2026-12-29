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
    # At least 48 MiB of retained tagged elements even with compressed
    # pointers. Bound both dimensions and keep normal worker limits.
    for rows, expected in ((4, 0), (384, 121), (4, 0)):
        source = f"globalThis.rows=Array.from({{length:{rows}}},()=>Array(32768).fill(42));"
        data = start + request(2, FLUSH, [(0, source)])
        # V8 itself can emit data to stderr before its OOM callback. The
        # guest has no descriptors. Discard host diagnostics unconditionally.
        child = subprocess.run([worker], input=data, env={}, stdout=subprocess.PIPE,
                               stderr=subprocess.DEVNULL, timeout=45, check=False)
        require(child.returncode == expected, "unexpected V8 exit status")
        require(child.stdout == first + (done(2, data=DOM) if not expected else b""),
                "missing prior flush or unexpected reply after exhaustion")
    print("V8_DOCUMENT_FAILURE_PASS  trusted controls, heap limit, no fabricated reply")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    check(parser.parse_args().worker.resolve(strict=True))
