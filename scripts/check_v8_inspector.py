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


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    check(parser.parse_args().worker.resolve(strict=True))
