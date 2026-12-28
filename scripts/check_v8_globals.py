#!/usr/bin/env python3
"""Verify fixed Web API hints on a trusted V8 stdio worker with offline fixtures."""
import argparse
import hashlib
import mmap
from pathlib import Path
import re
import struct

from check_v8_inspector import require
from check_v8_timing import (BOOT, DOM, FLUSH, INSPECTOR, KINDS, LOOKUP, REPLY,
                             REPORT, TIMING, done, request, run)

GLOBALS = 0x10
FLAGS = GLOBALS | KINDS
LIST = Path(__file__).resolve().parent / "fixtures/elf/v8-globals.h"
ORDER = "0898af2182abb6dc448e675c99a295b7cf39ac352a78dc3d88830d4be6f4b800"


def kinds(refs=0, types=0, others=0, compile_errors=0, modules=0):
    return struct.pack("<7IB", compile_errors, modules, refs, types, 0, 0, others, 0)


def mask(bits):
    return struct.pack("<QB", bits, 0xfe)


def expect_timed(output, before, calls, *, seq=1, errors=0, data, trailer=b"", after=b""):
    expected = before + done(seq, errors, data + bytes(REPORT.size) + trailer) + after
    offset = len(expected) - len(after) - len(trailer) - REPORT.size
    require(len(output) == len(expected) and output[:offset] == expected[:offset]
            and output[offset + REPORT.size:] == expected[offset + REPORT.size:],
            "unexpected combined V8 diagnostic frame")
    timing = REPORT.unpack_from(output, offset)
    require(timing[:7] == calls and timing[-1] == 255, "wrong timing before Web API hints")


def check_order(worker):
    names = re.findall(r"^WEB_API\(([a-zA-Z][a-zA-Z0-9]*)\)$", LIST.read_text("ascii"), re.M)
    require(len(set(names)) == len(names) == 64
            and hashlib.sha256(" ".join(names).encode("ascii")).hexdigest() == ORDER,
            "REFGLOBALS1 bit order changed")
    # Test every bit and distinguish every pair of bit positions in seven runs.
    # Synthetic errors also demonstrate why the mask is only a hint.
    for selector in (0, 1, 2, 4, 8, 16, 32):
        chosen = [i for i in range(64) if selector == 0 or i & selector]
        steps = [(0, f'throw new ReferenceError("{names[i]} is not defined")') for i in chosen]
        output = run(worker, request(1, FLAGS | FLUSH, BOOT + steps) + REPLY)
        data = DOM + kinds(len(steps)) + mask(sum(1 << i for i in chosen))
        require(output == LOOKUP + done(1, len(steps), data), "incorrect Web API bit mapping")


def check_fragments(worker):
    flags = FLAGS | INSPECTOR | TIMING
    # Force ordinary V8 lookup failures even after these globals are implemented.
    a = (0, "delete globalThis.IntersectionObserver; void IntersectionObserver")
    b = (0, "delete globalThis.Blob; void Blob")
    first = request(1, flags, BOOT + [a]) + REPLY
    second = request(2, flags | FLUSH, [a, b])
    later = request(3, FLUSH, [b])
    output = run(worker, first + second + later + request(4, FLAGS | FLUSH))
    expect_timed(output, LOOKUP + done(1, 1), (1, 1, 2, 3, 0, 0, 1),
                 seq=2, errors=2, data=DOM + kinds(3), trailer=mask((1 << 9) | (1 << 32)),
                 after=done(3, 1, DOM))

    for flags, data in ((0, DOM), (KINDS, DOM + kinds(1))):
        output = run(worker, request(1, flags | FLUSH, BOOT + [a]) + REPLY)
        require(output == LOOKUP + done(1, 1, data), "unsolicited Web API mask")
    for flags in (GLOBALS, GLOBALS | TIMING, FLAGS | 2, FLAGS | 4, FLAGS | 8):
        require(not run(worker, request(1, flags | FLUSH, BOOT)), "invalid flags accepted")
    for initial, final in ((KINDS, FLAGS), (FLAGS, KINDS), (0, FLAGS), (FLAGS, 0)):
        stream = request(1, initial, BOOT) + REPLY + request(2, final | FLUSH)
        require(run(worker, stream) == LOOKUP + done(1), "changed flags accepted")


def check_untrusted(worker):
    hostile = """
        const R = ReferenceError, exact = "window is not defined";
        let touched = 0;
        const trap = () => { touched++; return exact; };
        const handler = {get:trap, getPrototypeOf:trap, getOwnPropertyDescriptor:trap, has:trap};
        const sample = new R(exact), indirect = new R();
        const boxed = new Proxy(new String(exact), handler);
        const inherited = new R(), revoked = Proxy.revocable(new R(exact), handler);
        revoked.revoke();
        Object.defineProperty(indirect, "message", {value:boxed});
        for (const key of ["stack","message","name","constructor","toString",Symbol.toPrimitive])
            Object.defineProperty(sample, key, {get:trap});
        Object.defineProperty(R.prototype, "message", {value:exact});
        Object.defineProperty(globalThis, "ReferenceError", {get:trap});
        Error.prepareStackTrace = trap;
        throw sample;
    """
    refs = [
        hostile, "throw indirect", "throw inherited",
        "throw new R('x'+exact)", "throw new R(exact+'\\x00')",
        "throw new R(exact+'\\n')", "throw new R(exact.toUpperCase())",
        "throw new R('x'.repeat(500000))", "void __unlistedOfflineFixture",
    ]
    others = [
        "throw new Proxy(new R(exact),handler)", "throw revoked.proxy",
        "throw Object.setPrototypeOf(new R(exact),new Proxy({},handler))",
        "throw Object.create(R.prototype,{message:{value:exact}})", "throw exact",
    ]
    steps = [(0, src) for src in refs + others + ["throw new TypeError(exact)"]]
    steps += [(0, "("), (6, "throw new R(exact)"), (0, "if (touched) throw 1")]
    output = run(worker, request(1, FLAGS | FLUSH, BOOT + steps) + REPLY)
    counters = kinds(len(refs), 1, len(others), 1, 1)
    require(output == LOOKUP + done(1, len(steps) - 1, DOM + counters + mask(0)),
            "unexpected Web API hint, callback or error count")


def check_capacity(worker):
    flat = (b'[[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],'
            b'[4,3,"#text",[],"!"]],[],[],null,false,null,null,0]')
    for timing, boundaries in ((0, (0, 9, 28, 29, 37, 38)), (TIMING, (38, 85, 86, 94, 95))):
        for free in boundaries:
            size = (512 << 10) - 13 - len(flat) + 1 - free
            steps = BOOT + [(0, f'document.body.textContent="x".repeat({size})')]
            output = run(worker, request(1, FLAGS | timing | FLUSH, steps) + REPLY)
            data = flat.replace(b"!", b"x" * size) + (kinds() if free >= 29 else b"")
            trailer = mask(0) if free >= (95 if timing else 38) else b""
            if timing and free >= 86:
                expect_timed(output, LOOKUP, (1, 1, 2, 1, 0, 0, 1), data=data, trailer=trailer)
            else:
                require(output == LOOKUP + done(1, data=data + trailer), "Web API trailer priority")


def check(worker):
    with Path(worker).open("rb") as source, mmap.mmap(source.fileno(), 0, access=mmap.ACCESS_READ) as image:
        require(image.find(b"OBV1:REFGLOBALS1") % 16 == 0, "missing aligned Web API capability")
    check_order(worker)
    check_fragments(worker)
    check_untrusted(worker)
    check_capacity(worker)
    print("V8_GLOBALS_PASS  64 fixed Web APIs, inert errors, opt-in and trailer priority")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    check(parser.parse_args().worker.resolve(strict=True))
