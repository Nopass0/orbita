#!/usr/bin/env python3
"""Check an explicitly selected, trusted static V8 build on its Linux build host."""
import argparse
from pathlib import Path
import subprocess


def check(worker):
    def run(script, expected, *, expr=True, library=b"", raw=None, mode=None, error=b""):
        data = len(library).to_bytes(4, "little") + library + script if raw is None else raw
        flag = mode or ("--js-expression" if expr else "--js-script")
        result = subprocess.run([worker, flag], input=data, capture_output=True, timeout=15)
        if expected is None:
            if not result.returncode or result.stdout:
                raise ValueError(f"{flag} accepted bad request or exposed output")
            if error and (error not in result.stderr or result.stderr.count(b"\n") != 1
                          or len(result.stderr) > 1025):
                raise ValueError(f"{flag} unexpected diagnostic {result.stderr[:120]!r}")
        elif result.returncode != 0 or result.stderr or result.stdout != expected:
            raise ValueError(f"{flag} rc={result.returncode} unexpected result: "
                             f"{result.stdout[:120]!r} {result.stderr[:120]!r}")

    run(b"6n * 7n", b"42\n")
    run(b"typeof process + '-' + typeof require + '-' + typeof document",
        b"undefined-undefined-undefined\n")
    run(b"({value: 42}).value", b"42\n")
    run(b"Object.groupBy([1, 2, 3], n => n % 2)[1].join('-')", b"1-3\n")
    run("console.log('мир'); Promise.resolve(42).then(print)".encode(),
        "мир\n42\n".encode(), expr=False)
    run(b"answer", b"42\n", library=b"const answer = 42;")
    run(b"typeof answer", b"undefined\n")
    run(b"print(7);throw Error('line1\\nline2')", None, expr=False, error=b"line1 line2")
    run(b"(", None, error=b"SyntaxError")
    run(b"null.bad()", None, error=b"TypeError")
    run(b"const __lines = [42]; globalThis.console.log(__lines[0]); globalThis.print(43)",
        b"42\n43\n", expr=False)
    run(b"typeof __lines", b"undefined\n")
    run(b"({toString(){ throw Error('conversion') }})", None, error=b"conversion")
    run(b"0", None, raw=b"\x04\x00\x00\x00ab")
    run(b"0", None, raw=b"\xff\xff\xff\xff")
    run(b"0", None, raw=b"\x00")
    run(b"0", None, mode="--unknown")
    run(b" " * (1 + (512 << 10)), None)
    run(b"1", None, library=b" " * (1 + (320 << 10)))
    run(b"'x'.repeat(524289)", None)
    print("V8_CONSOLE_HOST_PASS 20 requests including UTF-8, promises, fresh globals and errors")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path, help="locally built static executable before import")
    check(parser.parse_args().worker.resolve())
