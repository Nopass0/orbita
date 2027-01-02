#!/usr/bin/env python3
"""Exercise the trusted V8 SDK worker built with the host transport."""
import argparse
import os
from pathlib import Path
import struct
import subprocess
from tempfile import TemporaryDirectory

import native_v8 as v8


def build(path, cache):
    """Make a *test* executable. It must not be imported into a delivery."""
    if path.suffix.casefold() in (".orbimg", ".orbpkg") or path.is_symlink() or path.exists():
        raise ValueError("select a new, non-package file for the host executable")
    cache.mkdir(parents=True, exist_ok=True)
    path.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=path.parent) as tmp:
        worker = v8.STATIC["compile_worker"](Path(tmp), cache, v8.download, v8.SOURCES,
                                               v8.bootstrap(), native=True, test_pipe=True)
        v8.check_browser_source(worker)
        # A concurrent build cannot overwrite the selected destination.
        os.link(worker, path)


def batch(seq, steps, web=True):
    packet = bytearray(struct.pack("<4sIBBH", b"OBV1", seq, 1, web, len(steps)))
    for kind, name, source in steps:
        packet += struct.pack("<BII", kind, len(name), len(source))
        packet += name + source
    return bytes(packet)


def run(worker, *requests):
    inputs = b"".join(struct.pack("<I", len(p)) + p for p in requests)
    result = subprocess.run([worker, "--sdk-client"], input=inputs, capture_output=True,
                            timeout=10, check=True, env={})
    replies = []
    data = result.stdout
    while data:
        size, = struct.unpack_from("<I", data)
        if not 9 <= size <= 524288 or len(data) < size + 4:
            raise ValueError(f"invalid SDK reply length {size}")
        replies.append(data[4:4 + size])
        data = data[4 + size:]
    return replies


def check(worker):
    def reply(seq, value, kind=0):
        return struct.pack("<4sIB", b"OBV1", seq, kind) + value

    def expect(inputs, outputs):
        actual = run(worker, *inputs)
        if actual != outputs:
            raise ValueError(f"unexpected reply {repr(actual)[:140]}, expected {repr(outputs)[:140]}")

    first = batch(1, [(0, b"init", b"globalThis.n=1; Promise.resolve(6).then(i=>{n=i*7});"),
                      (0, b"result", b"n")])
    second = batch(2, [(0, b"result", b"++n")])
    expect([first, second], [reply(1, b"42"), reply(2, b"43")])
    expect([batch(1, [(0, b"r", b"typeof n")])], [reply(1, b"undefined")])
    expect([batch(1, [(0, b"r", b"typeof __parseWeb + '-' + typeof process")], False)],
           [reply(1, b"undefined-undefined")])
    # Write only the selected typed-array view. This also covers both V8's
    # inline backing store and a separately allocated ArrayBuffer.
    entropy = reply(1, struct.pack("<I", 3), 18)
    sample = reply(1, b"\x01\x05\x06\x07", 18 | 128)
    for array in (b"new Uint8Array(5)", b"new Uint8Array(new ArrayBuffer(5))"):
        expr = (b"(()=>{const a=" + array + b";a.fill(9);"
                b"return [__orbitaRandom(a.subarray(1,4)),...a].join(',')})()")
        query = batch(1, [(0, b"r", expr)])
        expect([query, sample], [entropy, reply(1, b"0,9,5,6,7,9")])
        expect([query, sample[:-1]], [entropy, reply(1, b"2,9,9,9,9,9")])
        expect([query, reply(1, b"\0", 18 | 128)], [entropy, reply(1, b"2,9,9,9,9,9")])
    expect([batch(1, [(0, b"r", b"__orbitaRandom(new Uint8Array(65537))")])],
           [reply(1, b"1")])
    expect([batch(1, [(0, b"r", b"__orbitaRandom(new Uint8Array(0))")])],
           [reply(1, b"0")])
    expect([batch(1, [(0, b"init", b"globalThis.n=0;globalThis.__reportError=()=>n++;"),
                      (3, b"html", b"x</script>"),
                      (1, b"bad", b"null.bad()"),
                      (0, b"step", b"globalThis.f=()=>{Promise.resolve().then(()=>n++);return false}"),
                      (4, b"task", b"f"), (0, b"result", b"__html+n")])],
           [reply(1, b"x</script>2")])
    expect([batch(1, [(0, b"bad", b"null.bad()")]), second], [reply(1, b"", 2)])
    expect([first, first], [reply(1, b"42")])
    expect([first, batch(2, [(0, b"r", b"1")], False)], [reply(1, b"42")])
    for malformed in [b"", first[:-1], first + b"\0", second, batch(1, []),
                      batch(1, [(3, b"markup", b"1")]), batch(1, [(0, b"", b"42")]),
                      batch(1, [(3, b"html", b"x"), (0, b"r", b"1")], False),
                      batch(1, [(99, b"a", b"x"), (0, b"r", b"1")]),
                      first[:13] + b"\xff" * 4 + first[17:]]:
        expect([malformed], [])
    print("V8_SDK_HOST_PASS 25 cases, documents, CLI, tasks, typed arrays, errors and framing")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path, help="static test executable with host transport")
    parser.add_argument("--browser", action="store_true",
                        help="require this checkout's DOM in an existing host test worker")
    parser.add_argument("--build", action="store_true", help="build a new test executable first")
    parser.add_argument("--cache", type=Path, default=Path(os.environ.get(
        "ORBITA_V8_CACHE", v8.CACHE / "downloads")))
    args = parser.parse_args()
    if args.build:
        build(args.worker, args.cache)
    elif args.browser:
        try:
            v8.check_browser_source(args.worker.resolve())
        except ValueError as error:
            parser.error(str(error))
    check(args.worker.resolve())
    if args.build:
        # A freshly built test worker also carries the optional browser
        # extension. Pre-existing SDK workers need only the original wire API.
        from check_v8_inspector import check_exception_kinds
        from check_v8_modules import check as check_modules
        from check_v8_timing import check as check_timing
        from check_v8_globals import check as check_globals
        from check_v8_packed import check as check_packed
        from check_v8_playback import check_dom
        from check_v8_workers import check_workers
        check_exception_kinds(args.worker.resolve())
        check_modules(args.worker.resolve())
        check_timing(args.worker.resolve())
        check_globals(args.worker.resolve())
        check_packed(args.worker.resolve())
        check_dom(args.worker.resolve(), False)
        check_dom(args.worker.resolve(), True)
        check_workers(args.worker.resolve())
