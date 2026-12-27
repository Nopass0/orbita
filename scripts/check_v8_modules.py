#!/usr/bin/env python3
"""Check module resolution and completion on a trusted V8 browser test worker."""
import argparse
from pathlib import Path
import struct
import subprocess

from check_v8_inspector import packet, require, step


def batch(seq, *steps):
    return packet(1, struct.pack("<BH", 0, len(steps)) + b"".join(
        step(mode, src, debug=False) for mode, src in steps), seq)


def expect(worker, data, expected, label):
    proc = subprocess.run([worker], input=data, capture_output=True, timeout=15, check=True, env={})
    require(not proc.stderr and proc.stdout == expected, f"unexpected V8 module reply for {label}")


def sized(data):
    return struct.pack("<I", len(data)) + data


def check_resolve(worker):
    # A redirected dependency exports its resolver. Detaching the function
    # and editing import.meta.url must leave the original referrer intact.
    page = "https://example.test/"
    target = b"https://example.test/lib.mjs"
    final = b"https://example.test/v2/lib.mjs"
    library = b'export const lookup=import.meta.resolve; import.meta.url="https://other.test/";'
    script = """
        import {lookup} from "lib";
        if (lookup({toString: () => "lit"}) !== "https://example.test/vendor/lit.js") throw 1;
        try { lookup("blocked"); throw 2; } catch (e) { if (!(e instanceof TypeError)) throw e; }
        try { lookup({toString(){throw 3}}); throw 4; } catch (e) { if (e !== 3) throw e; }
    """
    data = (batch(1, (3, ""), (5, page), (6, script))
            + packet(148, b"\x01" + target) + packet(149, b"\x01" + sized(final) + library)
            + packet(148, b"\x01https://example.test/vendor/lit.js") + packet(148, b"\0"))
    # Only the actual import may ask the browser for the module body.
    expected = (packet(20, sized(b"lib") + page.encode()) + packet(21, b"")
                + packet(20, sized(b"lit") + final) + packet(20, sized(b"blocked") + final)
                + packet(0, bytes(4)))
    expect(worker, data, expected, "import.meta.resolve")


def check_completion(worker, settle, event):
    url = "https://example.test/"
    mount = ('[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,2,"script",[],""],'
             '[4,1,"body",[],""]],"https://example.test/",[390,804,true,true,false,"en"],[],1]')
    listen = """
        const el = document.querySelector("script");
        let events = "";
        el.onload = el.onerror = e => {events += e.type};
    """
    wait = "await new Promise((ok,fail)=>{ globalThis.release=" + settle + "; });"
    first = batch(1, (3, ""), (4, mount), (5, url), (0, listen), (4, "[1,3,true,true]"), (2, wait))
    # A pending promise must survive a complete round trip without any event.
    second = batch(2, (0, "if(events) throw 1; release();"), (0, f'if(events!=="{event}") throw 2;'))
    data = first + packet(144, b"\x01" + url.encode()) + second
    expected = packet(16, sized(url.encode())) + packet(0, bytes(4)) + packet(0, bytes(4), 2)
    expect(worker, data, expected, f"top-level await {event}")


def check(worker):
    check_resolve(worker)
    check_completion(worker, "ok", "load")
    check_completion(worker, "fail", "error")
    print("V8_MODULES_PASS  detached resolver after redirect, denied import, async load and error")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    check(parser.parse_args().worker.resolve(strict=True))
