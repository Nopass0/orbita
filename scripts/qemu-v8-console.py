#!/usr/bin/env python3
"""Exercise the V8 terminal from a fresh Orbita desktop, without SDK browser dispatch."""
import json
import re
from gui_fixture import actions, arguments, gui, run

CASES = (
    ("bigint", "js -e '6n*7n'", b"42\n", 0, True),
    ("file", "echo 'Promise.resolve(43).then(print)' > t.js; js t.js", b"43\n", 0, False),
    ("pipe", "echo 'console.log(44)' | js -", b"44\n", 0, False),
    ("exception", "js -e 'null.bad()'", b"", 1, True),
    ("clean", "js -e 'typeof document'", b"undefined\n", 0, True),
    ("alias", "run browser --js -e 'typeof __lines'", b"undefined\n", 0, True),
)
START = re.compile(r"^native: V8 terminal input_bytes=(\d+) expression=(true|false) sdk=0 network=offline\r?$", re.M)
RING3 = re.compile(
    r"^native: Linux ring3 pid=(\d+) calls=(\d+) exit=(-?\d+) load_ms=(\d+) "
    r"run_ms=(\d+) peak_threads=(\d+) unknown=(\d+)\r?$", re.M)
STREAMS = re.compile(r"^native: ORBIMG streams stdout=(\d+) stderr=(\d+)\r?$", re.M)


def check(serial, completed):
    if (serial.count("UEFI entry reached") != 1
            or serial.count("desktop: v8 terminal protocol enabled") != 1
            or "desktop: v8 runtime pinned (direct ORBIMG)" not in serial
            or any(t in serial for t in ["PANIC:", "Exception Type", "desktop: load browser ",
                                         "desktop: load elf ", "desktop: v8 worker started",
                                         "native: unsupported syscall"])):
        raise ValueError("unexpected boot, fallback, browser channel or syscall")
    launches = list(START.finditer(serial))
    if not 0 < len(completed) <= len(CASES) or len(launches) != len(completed):
        raise ValueError("expected exactly one native process per command")
    report = []
    pids = set()
    for i, data in enumerate(completed):
        label, _, expected, status, expression = CASES[i]
        start = launches[i]
        end = launches[i + 1].start() if i + 1 < len(launches) else len(serial)
        segment = serial[start.end():end]
        rows = list(RING3.finditer(segment))
        streams = list(STREAMS.finditer(segment))
        if (len(rows) != 1 or len(streams) != 1 or rows[0].end() > streams[0].start()
                or segment.count("native: ORBIMG console bytes=") != 1):
            raise ValueError(f"{label}: missing native process receipts")
        pid, calls, code, load, elapsed, threads, unknown = map(int, rows[0].groups())
        out, err = map(int, streams[0].groups())
        if (data != expected or code != status or not calls or not pid or pid in pids
                or threads != 1 or out != len(expected) or bool(err) != bool(status)
                or unknown or int(start[1]) <= 4 or start[2] != str(expression).lower()):
            raise ValueError(f"{label}: {data[:80]!r}, {rows[0][0]}, {streams[0][0]}")
        pids.add(pid)
        report.append(dict(case=label, pid=pid, calls=calls, status=code, load_ms=load,
                           run_ms=elapsed, threads=threads, unsupported=unknown, stdout=out, stderr=err))
    return report


def exercise(qmp, out, root, verifier):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "v8-console")

    def send(*codes, hold):
        more = {";": ("semicolon",), "'": ("apostrophe",), "|": ("shift", "backslash"),
                "_": ("shift", "minus")}
        if len(codes) == 1:
            ch, = codes
            codes = ("shift", ch.lower()) if ch.isupper() else more.get(ch, codes)
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                 **{"hold-time": hold})

    gui["wait_ready"](serial, "software", 300)
    key("ctrl", "alt", "t")
    capture("terminal")
    completed = []
    for i, (label, cmd, _, status, _) in enumerate(CASES):
        dest = f"result{i}"
        command = f"{cmd} > {dest}" + ("" if status else f"; cat {dest}")
        print(f"running {label}: {command}", flush=True)
        gui["type_console_text"](command, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 1, timeout=100)
        capture(label)
        completed.append(persisted(dest))
        rows = check(serial.read_text(errors="replace"), completed)
        (out / "results.json").write_text(json.dumps(rows, indent=2) + "\n")
        print(rows[-1], flush=True)
    print("V8_CONSOLE_GUEST_PASS", len(completed), flush=True)


if __name__ == "__main__":
    opts = arguments(__doc__).parse_args()
    run(opts, exercise, cpus=1, memory_mib=1536)
