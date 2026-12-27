#!/usr/bin/env python3
"""Exercise a locally built V8 15.8 stdio worker with fixed offline sources.

Pass the trusted, freshly linked host test binary, never a downloaded page or
an ORBIMG. No server, site, account or browser data is involved.
"""
from pathlib import Path
import argparse
import struct
import subprocess

CODE = """function sum(first, second) {
    const total = first + second;
    const label = "Орбита";
    const object = { get secret() { touched = true; return 100; } };
    debugger;
    return total + 1;
}
let touched = false;
if (sum(19,23) !== 43 || touched) throw Error();
"""
NESTED = """function inner(x) {
 const result = x + 1;
 return result;
}
function outer(a) {
 const y = inner(a);
 const z = y + 1;
 return z;
}
if (outer(40) !== 42) throw Error();
"""
HEADER = b"OBV1\x01\x00\x00\x00"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def packet(kind, body, sequence=1):
    return struct.pack("<I4sIB", len(body) + 9, b"OBV1", sequence, kind) + body


def controls(flags=1, line=0):
    return bytes([flags, int(bool(line))]) + (struct.pack("<HI", 1, line) if line else b"")


def step(mode, text="", source=0, debug=True):
    data = text.encode("utf-8")
    return struct.pack("<BI", mode, len(data)) + (struct.pack("<H", source) if debug else b"") + data


def batch(options, code=CODE, mode=0):
    debug = options is not None
    return packet(1, bytes([128 if debug else 0, 3, 0]) + (options or b"")
                  + step(3, debug=debug) + step(5, "https://example.test/a", debug=debug)
                  + step(mode, code, 1, debug))


def execute(worker, initial, replies=()):
    actions = [initial] + [packet(150, b"\x01" + option) for option in replies]
    proc = subprocess.run([worker], input=b"".join(actions), capture_output=True,
                          timeout=15, check=True)
    require(not proc.stderr, "unexpected worker diagnostics")
    data = proc.stdout
    records = []
    while data:
        n, = struct.unpack_from("<I", data)
        require(9 <= n <= len(data) - 4 and data[4:12] == HEADER, "invalid response")
        records.append(data[12:4+n])
        data = data[n+4:]
    return records


def decode(raw):
    data = memoryview(raw)

    def read(n):
        nonlocal data
        require(n <= len(data), "truncated pause")
        item, data = data[:n], data[n:]
        return bytes(item)

    def label():
        n = read(1)[0]
        require(0 < n <= 96, "bad label length")
        return read(n).decode("utf-8")

    require(read(3) == b"\x16\x01\x00", "wrong position")
    size = read(1)[0]
    require(1 <= size <= 8, "bad stack bound")
    frames = [(int.from_bytes(read(4), "little"), label()) for _ in range(size)]
    count = read(1)[0]
    require(count <= 16, "bad locals bound")
    variables = {label(): label() for _ in range(count)}
    require(not data, "trailing pause data")
    return frames, variables


def check_depth(worker, mode):
    start = batch(controls(line=6), NESTED, mode)
    result = execute(worker, start, [controls(5), controls(9), controls()])
    require(len(result) == 4 and result[-1] == bytes(5), "incomplete step into/out")
    caller, nested, back = map(decode, result[:3])
    require(caller == ([(6, "outer"), (10, "(script)")], {"a": "40"}), "wrong caller")
    require(nested == ([(2, "inner"), *caller[0]], {"x": "40"}), "missing inner frame")
    require(back == ([(7, "outer"), (10, "(script)")], {"a": "40", "y": "41"}),
            "step out lost caller or locals")
    over = execute(worker, start, [controls(3), controls()])
    require(over == [result[0], result[2], result[3]], "step over entered inner frame")
    if mode == 0:
        for flags in (4, 5, 7, 8, 9, 11, 13, 15, 17):
            require(not execute(worker, batch(controls(flags), NESTED)),
                    f"accepted initial stack action {flags}")
            if flags not in (5, 9):
                require(execute(worker, start, [controls(flags)]) == [result[0]],
                        f"accepted invalid resume action {flags}")
    print(f"mode={mode}  outer:6 -> inner:2 (x=40) -> outer:7 (y=41)  over:6->7  PASS")


def check_exception_kinds(worker):
    """Only numeric counters may accompany the initial browser flush."""
    url = "https://example.test/"
    dom = b"[null,[],[],null,false,null,null,0]"
    mount = ('[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],'
             '"https://example.test/",[390,804,true,true,false,"en"],[],125]')
    bootstrap = [(3, ""), (4, mount), (5, url)]
    url_request = packet(16, struct.pack("<I", len(url)) + url.encode())
    url_reply = packet(144, b"\x01" + url.encode())

    def request(seq, flags, steps):
        inspected = bool(flags & 128)
        body = struct.pack("<BH", flags, len(steps)) + (controls() if inspected else b"")
        return packet(1, body + b"".join(step(mode, src, debug=inspected)
                                        for mode, src in steps), seq)

    def expect(data, reply):
        proc = subprocess.run([worker], input=data, capture_output=True, timeout=15, check=True)
        require(not proc.stderr and proc.stdout == reply, "unexpected V8 exception diagnostics")

    def done(seq, count, payload=b""):
        return packet(0, struct.pack("<I", count) + payload, seq)

    poison = """
        let touched = 0;
        const trap = () => { touched++; return null; };
        const hostile = {get:trap, getPrototypeOf:trap, getOwnPropertyDescriptor:trap};
        const fake = Object.create(TypeError.prototype);
        const sample = new TypeError("private");
        for (const key of ["stack","name","message","constructor","toString",Symbol.toPrimitive])
            Object.defineProperty(sample,key,{get:trap});
        Object.defineProperty(globalThis,"TypeError",{get:trap});
        Error.prepareStackTrace = trap;
        throw sample;
    """
    part = bootstrap + [(0, "("), (6, "throw 1"), (0, "missingPrivateName"), (0, poison)]
    last = [(0, src) for src in (
        "null.bad()", "new Array(-1)", "JSON.parse('!')",
        "throw new Proxy(new Error(),hostile)",
        "throw Object.setPrototypeOf(new Error(),new Proxy({},hostile))",
        "throw fake", "throw 'private'", "throw Error('private')", "if(touched) throw 1",
    )]
    # One counter per failed author step, across a callback and two packets.
    # The later batch and the same page on the original protocol use plain DONE.
    first = request(1, 64, part) + url_reply
    second = request(2, 65, last)
    trailer = struct.pack("<7IB", 1, 1, 1, 2, 1, 1, 5, 0)
    expected = url_request + done(1, 4) + done(2, 8, dom + trailer)
    expect(first + second + request(3, 1, [(0, "throw 1")]), expected + done(3, 1, dom))
    expect(first + request(2, 1, last), url_request + done(1, 4))
    expect(first + second + request(3, 65, []), expected)
    expect(request(1, 1, bootstrap + [(0, "throw 1")]) + url_reply, url_request + done(1, 1, dom))
    expect(request(1, 193, bootstrap) + url_reply, url_request + done(1, 0, dom + bytes(29)))
    expect(request(1, 33, bootstrap), b"")
    # The counters cannot take space away from the DOM, even at the exact
    # byte immediately before the trailer fits in the original message limit.
    flat = (b'[[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],'
            b'[4,3,"#text",[],"!"]],[],[],null,false,null,null,0]')
    for free in (0, 28, 29):
        size = (512 << 10) - 13 - len(flat) + 1 - free
        steps = bootstrap + [(0, f'document.body.textContent="x".repeat({size})')]
        data = flat.replace(b"!", b"x" * size) + (bytes(29) if free >= 29 else b"")
        expect(request(1, 65, steps) + url_reply, url_request + done(1, 0, data))
    print("V8_EXCEPTION_KINDS_PASS  fixed counters, inert errors, fragments and legacy frames")


def check(worker):
    done = bytes(5)
    for mode in (0, 2, 6):
        check_depth(worker, mode)
        result = execute(worker, batch(controls(line=2), mode=mode),
                         [controls(3), controls(), controls()])
        require(len(result) == 4 and result[-1] == done, "missing step, pause or completion")
        first, second, last = map(decode, result[:3])
        require(first[0] == [(2, "sum"), (9, "(script)")], "wrong frames")
        require(first[1] == {"first": "19", "second": "23"}, "wrong arguments")
        require(second[0][0] == (3, "sum") and second[1]["total"] == "42", "wrong step")
        require(last[0][0] == (5, "sum") and last[1]["object"] == "[object]"
                and last[1]["label"] == '"Орбита"', "bad inert previews")
        print(f"mode={mode}  sum(19, 23)  breakpoint=2  step=3  total=42  debugger=5  PASS")
    # Simulate the size boundary between the bootstrap and the first script.
    hello = packet(1, bytes([128, 1, 0]) + controls(3) + step(3))
    author = packet(1, bytes([128, 2, 0]) + controls() + step(5, "https://example.test/a")
                    + step(0, "let first = 41;\nfirst += 1;", 1), 2)
    resume = packet(150, b"\x01" + controls(), 2)
    split = subprocess.run([worker], input=hello + author + resume, capture_output=True,
                           timeout=15, check=True)
    require(not split.stderr and split.stdout.startswith(packet(0, bytes(4)))
            and split.stdout.endswith(packet(0, bytes(4), 2)), "split batch did not finish")
    stop = split.stdout[17:-17]
    require(len(stop) > 12 and stop[4:12] == b"OBV1\x02\0\0\0"
            and decode(stop[12:])[0][0][0] == 1, "entry pause lost at packet boundary")
    result = execute(worker, batch(controls(3)), [controls(0)])
    require(len(result) == 2 and result[-1] == done, "detach did not suppress debugger statement")
    decode(result[0])
    require(execute(worker, batch(None)) == [done], "unsolicited debugging on normal page")
    require(execute(worker, batch(controls(), "eval('debugger');")) == [done], "unknown script id")
    for invalid in [b"", b"\x01\x11", b"\x02\x00", b"\x01\x01" + bytes(6)]:
        require(not execute(worker, batch(invalid)), "accepted invalid controls")
    print("V8_INSPECTOR_PASS  detach, ordinary batch, unknown script, malformed controls")
    check_exception_kinds(worker)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    check(parser.parse_args().worker.resolve(strict=True))
