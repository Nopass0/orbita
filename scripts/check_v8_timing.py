#!/usr/bin/env python3
"""Exercise the initial timing report on a trusted V8 test worker, offline."""
import argparse
import mmap
from pathlib import Path
import struct
import subprocess

from check_v8_inspector import controls, packet, require, step

TIMING, KINDS, INSPECTOR, FLUSH = 32, 64, 128, 1
REPORT = struct.Struct("<7I7IB")
URL = "https://example.test/"
MOUNT = ('[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],'
         '"https://example.test/",[390,804,true,true,false,"en"],[],125]')
BOOT = [(3, ""), (4, MOUNT), (5, URL)]
DOM = b"[null,[],[],null,false,null,null,0]"
LOOKUP = packet(16, struct.pack("<I", len(URL)) + URL.encode())
REPLY = packet(144, b"\x01" + URL.encode())


def request(seq, flags, steps=()):
    debug = bool(flags & INSPECTOR)
    body = struct.pack("<BH", flags, len(steps)) + (controls() if debug else b"")
    return packet(1, body + b"".join(step(mode, src, debug=debug) for mode, src in steps), seq)


def done(seq, errors=0, data=b""):
    return packet(0, struct.pack("<I", errors) + data, seq)


def run(worker, data):
    child = subprocess.run([worker], input=data, capture_output=True, timeout=15, check=True, env={})
    require(not child.stderr, "unexpected worker diagnostics")
    return child.stdout


def timed(output, prefix, calls, *, seq=1, data=DOM, suffix=b""):
    head = prefix + done(seq, data=data + bytes(REPORT.size))[:-REPORT.size]
    require(len(output) == len(head) + REPORT.size + len(suffix)
            and output.startswith(head) and output.endswith(suffix), "unexpected timing frame")
    profile = REPORT.unpack_from(output, len(head))
    require(profile[:7] == calls and profile[-1] == 255, "wrong call counts or marker")
    us = profile[7:14]
    require(us[1] > 0 and all(n or not elapsed for n, elapsed in zip(calls, us)),
            "missing bootstrap duration or time assigned to an absent phase")


def check_fragments(worker):
    flags = TIMING | KINDS | INSPECTOR
    scripts = [
        (0, "if (typeof __orbitaTiming !== 'undefined') throw 1; globalThis.n=1"),
        (0, "throw new TypeError('private')"),
        (2, "globalThis.n+=1"),
    ]
    first = request(1, flags, BOOT + scripts) + REPLY
    second = request(2, flags | FLUSH, [(6, "globalThis.n+=1"), (4, "[ 2 ]"), (4, "[2]")])
    later = request(3, FLUSH, [(0, "if (n!==3 || document.readyState!=='complete') throw 1")])
    # A failed script counts once. Only the exact [2] message is ready.
    # There must be no counters in the partial DONE or any later turn.
    kinds = struct.pack("<7IB", 0, 0, 0, 1, 0, 0, 0, 0)
    output = run(worker, first + second + later + request(4, TIMING | FLUSH))
    timed(output, LOOKUP + done(1, 1), (1, 1, 3, 2, 2, 1, 1),
          seq=2, data=DOM + kinds, suffix=done(3, data=DOM))

    for initial, final in ((TIMING, 0), (0, TIMING)):
        stream = request(1, initial, BOOT) + REPLY + request(2, final | FLUSH)
        require(run(worker, stream) == LOOKUP + done(1), "timing flag changed between fragments")
    plain = request(1, FLUSH, BOOT) + REPLY
    require(run(worker, plain) == LOOKUP + done(1, data=DOM), "unsolicited timing report")


def check_capacity(worker):
    flat = (b'[[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],'
            b'[4,3,"#text",[],"!"]],[],[],null,false,null,null,0]')
    for flags, free in ((0, 0), (0, 56), (0, 57), (KINDS, 57), (KINDS, 85), (KINDS, 86)):
        size = (512 << 10) - 13 - len(flat) + 1 - free
        steps = BOOT + [(0, f'document.body.textContent="x".repeat({size})')]
        output = run(worker, request(1, flags | TIMING | FLUSH, steps) + REPLY)
        kinds = bytes(29) if flags & KINDS else b""
        data = flat.replace(b"!", b"x" * size) + kinds
        if free >= len(kinds) + REPORT.size:
            timed(output, LOOKUP, (1, 1, 2, 1, 0, 0, 1), data=data)
        else:
            require(output == LOOKUP + done(1, data=data), "timing displaced DOM or exceptions")


def check(worker):
    with Path(worker).open("rb") as source, mmap.mmap(source.fileno(), 0, access=mmap.ACCESS_READ) as image:
        require(image.find(b"OBV1:TIMING__001") % 16 == 0, "missing aligned timing capability")
    check_fragments(worker)
    check_capacity(worker)
    print("V8_TIMING_PASS  seven phases, fragmented startup, opt-in and full DOM priority")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    check(parser.parse_args().worker.resolve(strict=True))
