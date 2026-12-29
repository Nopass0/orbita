#!/usr/bin/env python3
"""Check exact and unrelated constructor reads on a trusted V8 test worker, offline."""
import argparse
from pathlib import Path
import struct

from check_v8_globals import (BOOT, CLUES, DOM, FLAGS, FLUSH, LOOKUP, MISSES, RECEIVER, REPLY,
                              clues, done, kinds, mask, require, run, site_request)


def check(worker):
    def fragment(seq, flags, steps, mode):
        packet = bytearray(site_request(seq, flags, steps))
        packet[15] |= mode
        return bytes(packet)

    # Define the names and the wrapper in a different source from the caller.
    # No literal near the throw is evidence for a missing property.
    helpers = """
        function absent(){return 'HTML'+'Marquee'+'Element'}
        function svg(){return 'SVG'+'Title'+'Element'}
        function unknown(){return 'private'+'Identifier'}
        function listed(){return 'HTML'+'Dialog'+'Element'}
        function implemented(){return 'HTML'+'Button'+'Element'}
        function present(){return 'unde'+'fined'}
        function middle(k){const x=window[k];return Object.create(x.prototype)}
        function relay(k){return middle(k)}
        let reads=0;
    """
    flags = FLAGS | CLUES | RECEIVER | MISSES
    setup = BOOT + [(0, helpers)] + [(0, "1")] * 7
    before = DOM + kinds(types=1) + mask(0) + clues(0, 9 << 16 | 3 << 12 | 573)
    before += bytes([1, 0xfc])
    for script, legacy, stop, code in (
        ("const x=window[absent()];Object.create(x.prototype)", 14, 14, 0),
        ("relay(svg())", 14, 14, 0),
        ("middle(unknown())", 14, 14, 0),
        ("middle(listed())", 18, 0, 98),
        ("delete window[implemented()];middle(implemented())", 18, 19, 0),
        ("try{middle(unknown())}catch{}middle(present())", 14, 16, 0),
        ("try{relay(absent())}catch{}relay(present())", 14, 16, 0),
        ("window[unknown()];const x=window[present()];Object.create(x.prototype)", 14, 17, 0),
        ("const x=window[listed()];window[absent()];Object.create(x.prototype)", 14, 17, 0),
        ("const x=window[unknown()];window[absent()];Object.create(x.prototype)", 14, 17, 0),
        ("const x=window[{toString(){++reads;return absent()}}];Object.create(x.prototype)", 14, 14, 0),
        ("const x=window[unknown()]||undefined;Object.create(x.prototype)", 14, 17, 0),
        ("for(let i=0;i<16;i++)window[unknown()];middle(unknown())", 14, 13, 0),
        ("for(let i=0;i<16;i++)window[unknown()];middle(listed())", 18, 0, 98),
        ("for(let i=0;i<2048;i++)window[unknown()];middle(listed())", 12, 12, 0),
    ):
        steps = [(0, script), (0, "if(reads!==" + str(int("++reads" in script)) + ")throw 1")]
        for mode, reason, name in ((0x40, legacy, 0), (0x60, stop, code)):
            expected = before + struct.pack("<4HB", name, 0, 0, 0, 0xfb)
            expected += struct.pack("<3BHB", 0 if name else 6, 0 if name else 6, reason, 0, 0xfa)
            first = fragment(1, flags, setup, mode) + REPLY
            data = run(worker, first + fragment(2, flags | FLUSH, steps, mode))
            require(data == LOOKUP + done(1) + done(2, 1, expected),
                    f"unexpected read binding for mode {mode} and category {reason}")
    # An untouched, supported constructor must not trigger a diagnosis.
    empty = DOM + kinds() + mask(0) + clues() + bytes([0, 0xfc]) + bytes(8) + bytes([0xfb])
    empty += bytes(5) + bytes([0xfa])
    first = fragment(1, flags, setup, 0x60) + REPLY
    data = run(worker, first + fragment(2, flags | FLUSH, [(0, "middle(implemented())")], 0x60))
    require(data == LOOKUP + done(1) + done(2, 0, empty), "changed supported DOM constructor")
    print("V8_BINDING_PASS  31 offline constructor, caller and trace-budget checks")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    check(parser.parse_args().worker)
