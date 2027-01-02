#!/usr/bin/env python3
"""Run a Windows CPU and memory report from Files on a fresh OrbitaFS volume."""
from hashlib import sha256
from pathlib import Path
import re
import runpy
import subprocess
from tempfile import TemporaryDirectory

from gui_fixture import actions, arguments, changed, gui, move_pointer, run, touch

HERE = Path(__file__).resolve().parent
WINDOW = runpy.run_path(str(HERE / "qemu-compat-window.py"))
require = WINDOW["require"]
OUTPUT = "zzout.txt"
SYMBOLS = {
    "ExitProcess": 4, "GetLastError": 0, "GetNativeSystemInfo": 4,
    "GetStdHandle": 4, "GetSystemInfo": 4, "SetLastError": 4,
    "VirtualAlloc": 16, "VirtualFree": 12, "WriteFile": 20,
}


def build(work, *, short, cc="clang", linker="lld-link"):
    source = HERE.parent / "crates/orbita-compat/tests/examples/system.c"
    machine = "x86" if short else "x64"
    target = ("i686" if short else "x86_64") + "-pc-windows-msvc"
    name = "system32.exe" if short else "system.exe"
    definition = "LIBRARY KERNEL32.dll\nEXPORTS\n" + "\n".join(SYMBOLS) + "\n"
    (work / "KERNEL32.def").write_text(definition, encoding="ascii")
    # stdcall decorates COFF references on IA-32. Keep the actual PE import
    # names identical across the two ABIs.
    aliases = ([f"/alternatename:__imp__{n}@{size}=__imp__{n}" for n, size in SYMBOLS.items()]
               if short else [])

    def invoke(*args):
        subprocess.run(args, cwd=work, check=True, timeout=60)

    invoke(cc, f"--target={target}", "-std=c11", "-ffreestanding", "-fno-stack-protector",
           "-Oz", "-Wall", "-Wextra", "-Werror", "-c", source, "-o", "system.obj")
    invoke(linker, "/lib", f"/machine:{machine}", "/def:KERNEL32.def", "/out:KERNEL32.lib")
    invoke(linker, f"/machine:{machine}", "/nodefaultlib", "/subsystem:console",
           "/entry:mainCRTStartup", "/Brepro", f"/out:{name}", "system.obj", "KERNEL32.lib",
           *aliases)
    binary = (work / name).read_bytes()
    (work / OUTPUT).write_bytes(b"Ready\n")
    print("Windows system report", name, sha256(binary).hexdigest(), flush=True)
    return name, binary


def check_process(log, *, cpus, short, complete):
    WINDOW["check_document_boot"](log)
    # An initial desktop summary may be printed before AP startup. The
    # last summary must show the online count used by the kernel.
    counts = re.findall(r"^\[app\] Orbita OS [^\r\n]*\| cpus=(\d+) \|", log, re.M)
    require(counts and int(counts[-1]) == cpus, f"wrong CPU count in kernel summary {counts!r}")
    starts = re.findall(r"^Orbita OS: smp AP bring-up started_cpus=(\d+) firmware_aps=(\d+)\r?$",
                        log, re.M)
    if starts or cpus > 1:
        require(starts == [(str(cpus), str(cpus - 1))], f"wrong AP startup {starts!r}")
    if cpus > 1:
        require(re.search(rf"^Orbita OS: smp parallel self-test workers={cpus - 1} "
                          r"completed=2 foreign_cpus=[1-9]\d* checksum_ok=true\r?$", log, re.M),
                "secondary processors failed the kernel self-test")
    events = [line for line in log.splitlines()
              if line.startswith(("desktop: builtin terminal", "native:", "shell-clock:"))]
    require("compat offloaded" not in log, "unexpected interpreter")
    if not complete:
        require(not events, f"unexpected process before approval {events!r}")
        return
    require(len(events) == 1 + int(short), f"unexpected native events {events!r}")
    match = re.fullmatch(r"native: Windows ring3 pid=([1-9]\d*) calls=9 exit=0 "
                         r"load_ms=\d+ run_ms=\d+ peak_threads=1 unknown=0", events[-1])
    require(match, f"system report failed {events!r}")
    pid = match.group(1)
    if short:
        require(events[0] == f"native: PE32 ring3 pid={pid} imports=9 calls=9",
                "missing matching IA-32 process")
    return int(pid)


def check_output(data, *, cpus, short):
    # The program reads the CPU signature directly in ring 3. Compute the
    # expected family and revision independently of the kernel response.
    line = re.search(rb"^CPUID 0x([0-9A-F]{1,8})  family ", data, re.M)
    require(line, "missing CPUID signature")
    signature = int(line.group(1), 16)
    family, model, step = signature >> 8 & 15, signature >> 4 & 15, signature & 15
    require(family >= 6, "unexpected x86-64 signature")
    if family in (6, 15):
        model += 16 * (signature >> 16 & 15)
    if family == 15:
        family += signature >> 20 & 255
    revision = model * 256 + step
    # These are fixed bounds of the Orbita PE32/PE32+ profiles, inclusive.
    first, last = (0x200000, 0x9FFFFFF) if short else (0x280000000000, 0x28000BFFFFFF)
    base = 0x4000000 if short else 0x280004000000
    expected = (
        f"Windows x{86 if short else 64}  arch {0 if short else 9}  native 9\n"
        f"CPU {cpus}  mask 0x{(1 << cpus) - 1:X}  type {586 if short else 8664} / 8664\n"
        "Page 4096  granularity 65536\n"
        f"First 0x{first:X}  last 0x{last:X}\n"
        f"VirtualAlloc 0x{base:X}\n"
        f"CPUID 0x{signature:X}  family {family}  revision 0x{revision:X}"
    ).encode("ascii")
    require(data == expected, f"wrong system report {data!r}, expected {expected!r}")


def exercise(qmp, out, root, verifier, *, inputs, cpus, short):
    name, code = inputs
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "system")
    gui["wait_ready"](serial, "software", 120)

    def check(complete=False):
        return check_process(serial.read_text(errors="replace"),
                             cpus=cpus, short=short, complete=complete)

    def select(filename, label):
        def send(*codes, hold):
            qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                     **{"hold-time": hold})
        key("ctrl", "f")
        key("ctrl", "a")
        gui["type_console_text"](filename, send)
        capture(label)
        key("ret")

    check()
    move_pointer(qmp, 1770, 120)
    key("ctrl", "shift", "n")
    capture("files")
    select(name, "selected")
    review = capture("review")
    check()
    touch(qmp, 1024, 755)
    result = capture("result")
    pid = check(complete=True)
    require(changed(review, result, (635, 380, 1230, 727)) > 0.02, "no report card")
    touch(qmp, 960, 755)
    gui["wait_for_gui_cycles"](serial, 2)
    touch(qmp, 568, 249)
    gui["wait_for_gui_cycles"](serial, 2)
    select(OUTPUT, "target")
    capture("editor")
    key("ctrl", "a")
    key("ctrl", "v")
    gui["wait_for_gui_cycles"](serial, 2)
    synced = gui["disk_sync_count"](serial)
    key("ctrl", "s")
    gui["wait_for_disk_sync"](serial, synced, timeout=70)
    capture("saved")
    output = persisted(OUTPUT)
    check_output(output, cpus=cpus, short=short)
    require(persisted(name) == code, "original executable changed")
    require(check(complete=True) == pid, "unexpected second process")
    WINDOW["verify_guest"](serial)
    print("FILES_WIN_SYSTEM_PASS", name, cpus, pid, sha256(output).hexdigest(), flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--cc", default="clang")
    parser.add_argument("--linker", default="lld-link")
    parser.add_argument("--cpus", type=int, choices=(1, 4), required=True)
    parser.add_argument("--x86", action="store_true", help="test the 32-bit caller layout")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="orbita-system-") as temp:
        work = Path(temp).resolve()
        inputs = build(work, short=args.x86, cc=args.cc, linker=args.linker)
        seed = "seed-system32=" if args.x86 else "seed-system="
        run(args, lambda *a: exercise(*a, inputs=inputs, cpus=args.cpus, short=args.x86),
            cpus=args.cpus, seed=seed + str(work))
