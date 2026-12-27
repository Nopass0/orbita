#!/usr/bin/env python3
"""Check binary redirection and direct x86-64 pipes on a single Orbita boot.

The package disk must contain xxd and cat from Debian in ORBIMG v5,
xxd-win, pkg-config, make2compdb from w64devkit and klibc gunzip in v2.
Only the QEMU guest runs the commands. A separate disposable OrbitaFS volume
is read after each real keyboard submission.
"""
import gzip
import json
from pathlib import Path
import re
import subprocess

from gui_fixture import actions, arguments, gui, run

RAW = bytes.fromhex("00ff4180001782")
TEXT = b"Orbita pipes\n"
ARCHIVE = gzip.compress(TEXT, mtime=0)
UPPER = RAW.hex().upper().encode("ascii") + b"\n"
# Each step is associated with its direct process names, in execution order.
CASES = {
    "bytes": (f"echo {RAW.hex()} | /pkg/xxd-win.orbimg -r -p", RAW, ("xxd-win",)),
    "hex": ("/pkg/xxd.orbimg -p < bytes", RAW.hex().encode() + b"\n", ("xxd",)),
    "mixed": ("/pkg/cat.orbimg < bytes | /pkg/xxd-win.orbimg -p -u", UPPER, ("cat", "xxd-win")),
    "exact": ("cat hex | /pkg/xxd-win.orbimg -r -p | /pkg/cat.orbimg", RAW, ("xxd-win", "cat")),
    "config": ("/pkg/pkg-config.orbimg --modversion pkg-config", b"0.35.0\n", ("pkg-config",)),
    "make": ("/pkg/make2compdb.orbimg --version", b"Version: 2026-09-15\n\n", ("make2compdb",)),
    "compressed": (f"echo {ARCHIVE.hex()} | /pkg/xxd.orbimg -r -p", ARCHIVE, ("xxd",)),
    "plain": ("/pkg/gunzip.orbimg -c < compressed", TEXT, ("gunzip",)),
}
WINDOWS = {"make2compdb", "pkg-config", "xxd-win"}
V2 = WINDOWS | {"gunzip"}
RECORD = re.compile(
    r"^native: (?:(?P<platform>Windows|Linux) ring3 pid=(?P<pid>\d+) calls=(?P<calls>\d+) "
    r"exit=0 load_ms=(?P<load>\d+) run_ms=(?P<run>\d+) peak_threads=1 unknown=0"
    r"|ORBIMG console bytes=(?P<length>\d+) regions=(?P<regions>\d+)"
    r"|ORBIMG streams stdout=(?P<out>\d+) stderr=0"
    r"|ORBIMG command pid=(?P<vpid>\d+) bytes=(?P<size>\d+) sdk=0 network=offline exit=0 "
    r"calls=(?P<vcalls>\d+) timers=\d+ enosys=0 stdout=(?P<vout>\d+) stderr=0 elapsed_ms=(?P<ms>\d+))\r?$",
    re.M)


def check(serial, completed, sizes):
    records = list(RECORD.finditer(serial))
    if (serial.count("UEFI entry reached") != 1
            or sum(line.startswith("native: ") for line in serial.splitlines()) != len(records)
            or any(t in serial for t in ("PANIC:", "Exception Type", "kernel fault", "unowned frame",
                                         "desktop: load elf", "[app] elf:", "native stderr:",
                                         "compat offloaded", "app elf exited"))):
        raise ValueError("unexpected kernel record, boot, diagnostic, exit or execution path")
    reports = []
    pos = 0

    def take():
        nonlocal pos
        if pos >= len(records):
            raise ValueError("missing native process record")
        pos += 1
        return records[pos - 1]

    for label, disk_bytes in completed:
        _, expected, commands = CASES[label]
        if disk_bytes != expected:
            raise ValueError(f"{label}: wrong disk bytes {disk_bytes[:80]!r}")
        for i, name in enumerate(commands):
            wanted = len(expected if i + 1 == len(commands) else RAW)
            first = take()
            if name in V2:
                cpu, output = take(), take()
                platform = "Windows" if name in WINDOWS else "Linux"
                if (first["length"] != str(sizes[name]) or not 1 <= int(first["regions"]) <= 128
                        or cpu["platform"] != platform or output["out"] != str(wanted)):
                    raise ValueError(f"{label}: invalid v2 stream or process identity")
                pid, calls, elapsed = int(cpu["pid"]), int(cpu["calls"]), int(cpu["load"]) + int(cpu["run"])
            else:
                if first["size"] != str(sizes[name]) or first["vout"] != str(wanted):
                    raise ValueError(f"{label}: invalid v5 stream or process identity")
                pid, calls, elapsed = int(first["vpid"]), int(first["vcalls"]), int(first["ms"])
                platform = "Linux"
            if not pid or not calls or any(row["pid"] == pid for row in reports):
                raise ValueError(f"{label}: missing calls or reused PID")
            reports.append(dict(case=label, name=name, platform=platform, pid=pid,
                                calls=calls, elapsed_ms=elapsed, stdout=wanted))
    if pos != len(records):
        raise ValueError("unexpected extra process")
    return reports


def inspect(disk):
    names = {Path(p).name.lower() for p in subprocess.check_output(
        ["mdir", "-b", "-i", disk, "::/pkg/"], text=True).splitlines()}
    if "elf.orbpkg" in names:
        raise ValueError("external program handler on the disk")
    sizes = {}
    for program in sorted({p for _, _, commands in CASES.values() for p in commands}):
        with subprocess.Popen(["mcopy", "-i", disk, f"::/pkg/{program}.orbimg", "-"],
                              stdout=subprocess.PIPE) as stream:
            magic = stream.stdout.read(8)
            size = len(magic)
            while chunk := stream.stdout.read(65536):
                size += len(chunk)
            if stream.wait() or magic != b"ORBIMG" + bytes([2 if program in V2 else 5, 1]):
                raise ValueError(f"{program}: missing or incorrect ORBIMG")
            sizes[program] = size
    return sizes


def short_command(line):
    """Preserve the shell's cat builtin while explicitly selecting Debian cat."""
    return re.sub(r"/pkg/([a-z0-9-]+)\.orbimg\b",
                  lambda m: "run cat" if m[1] == "cat" else m[1], line)


def exercise(qmp, out, root, verifier, *, sizes, short_names):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "pipe")

    def send(*codes, hold):
        if len(codes) == 1:
            ch, = codes
            codes = ("shift", ch.lower()) if ch.isupper() else {
                ";": ("semicolon",), "|": ("shift", "backslash"), "<": ("shift", "comma"),
            }.get(ch, codes)
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                 **{"hold-time": hold})

    gui["wait_ready"](serial, "software", 300)
    key("ctrl", "alt", "t")
    capture("terminal")
    completed = []
    for label, (line, expected, _) in CASES.items():
        if short_names:
            line = short_command(line)
        cmd = f"{line} > {label}"
        if expected not in (RAW, ARCHIVE):
            cmd += f"; cat {label}"
        print(f"running {label}: {cmd}", flush=True)
        gui["type_console_text"](cmd, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 1, timeout=100)
        capture(label)
        data = persisted(label)
        (out / f"{label}.bin").write_bytes(data)
        completed.append((label, data))
        reports = check(serial.read_text(errors="replace"), completed, sizes)
        (out / "results.json").write_text(json.dumps(reports, indent=2) + "\n")
        print(reports[-1], flush=True)
    print("ORBITA_NATIVE_STREAMS_PASS", len(reports), flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--short-names", action="store_true", help="Resolve delivered commands by name")
    options = parser.parse_args()
    sizes = inspect(options.pkg)
    run(options, lambda *ctx: exercise(*ctx, sizes=sizes, short_names=options.short_names),
        cpus=1, memory_mib=1536)
