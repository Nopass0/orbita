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


BUTTONS = {"yes-retry": (6, 4), "no-cancel": (7, 2),
           "yes-cancel": (6, 2), "no-retry": (7, 4)}


def build(work, *, short, cc="clang", linker="lld-link", questions=False, split=False, query=False):
    require(not query or split, "query needs split memory")
    require(not split or questions, "split memory requires both questions")
    source = HERE.parent / "crates/orbita-compat/tests/examples/system.c"
    machine = "x86" if short else "x64"
    target = ("i686" if short else "x86_64") + "-pc-windows-msvc"
    name = "system32.exe" if short else "system.exe"
    definitions = {"KERNEL32": SYMBOLS | ({"VirtualQuery": 12} if query else {})}
    if questions:
        definitions["USER32"] = {"MessageBoxA": 16, "MessageBoxW": 16}

    def invoke(*args):
        subprocess.run(args, cwd=work, check=True, timeout=60)

    libraries, aliases = [], []
    for module, symbols in definitions.items():
        definition = f"LIBRARY {module}.dll\nEXPORTS\n" + "\n".join(symbols) + "\n"
        (work / f"{module}.def").write_text(definition, encoding="ascii")
        invoke(linker, "/lib", f"/machine:{machine}", f"/def:{module}.def", f"/out:{module}.lib")
        libraries.append(f"{module}.lib")
        # stdcall decorates COFF references on IA-32. The actual PE
        # import names remain identical across the two ABIs.
        if short:
            aliases.extend(f"/alternatename:__imp__{n}@{size}=__imp__{n}"
                           for n, size in symbols.items())
    invoke(cc, f"--target={target}", "-std=c11", "-ffreestanding", "-fno-stack-protector",
           "-Oz", "-Wall", "-Wextra", "-Werror", *(["-DREPORT_QUESTIONS"] if questions else []),
           *(["-DREPORT_SPLIT"] if split else []), *(["-DREPORT_QUERY"] if query else []),
           "-c", source, "-o", "system.obj")
    invoke(linker, f"/machine:{machine}", "/nodefaultlib", "/subsystem:console",
           "/entry:mainCRTStartup", "/Brepro", f"/out:{name}", "system.obj", *libraries, *aliases)
    binary = (work / name).read_bytes()
    (work / OUTPUT).write_bytes(b"Ready\n")
    print("Windows system report", name, sha256(binary).hexdigest(), flush=True)
    return name, binary


def check_dialog_events(events, *, short, stage, split=False, query=False):
    """One PID, two full snapshots and a matching return at each gate."""
    require(stage in (1, 2, 3), "wrong question stage")
    if query:
        first, second, total = 17, 20, 38
    else:
        first, second, total = (10, 12, 25) if split else (6, 7, 11)
    expected = [("dialog parked", first), ("dialog resumed", first),
                ("dialog parked", second), ("dialog resumed", second), ("ring3", total)]
    wanted = expected[:2 * stage - 1]
    native = [s for s in events if s.startswith("native: Windows ")]
    expected_events = []
    require(len(native) == len(wanted),
            f"unexpected report events {events!r}")
    pid = None
    for line, (kind, calls) in zip(native, wanted):
        match = re.fullmatch(rf"native: Windows {kind} pid=([1-9]\d*) calls={calls}(.*)", line)
        require(match and (pid is None or pid == match.group(1)), f"unexpected gate {line!r}")
        pid, rest = match.groups()
        if short and kind != "dialog resumed":
            expected_events.append(f"native: PE32 ring3 pid={pid} imports={12 if query else 11} calls={calls}")
        expected_events.append(line)
        if kind == "dialog parked":
            amount = re.fullmatch(r" saved_bytes=(\d+)", rest)
            # The query count lives on an additional writable image page.
            pages = 3 + int(query) + int(split and calls == second)
            require(amount and int(amount[1]) >= pages * 4096, "incomplete saved pages")
        elif kind == "dialog resumed":
            require(not rest, "unexpected resume")
        else:
            require(re.fullmatch(r" exit=0 load_ms=\d+ run_ms=\d+ peak_threads=1 unknown=0", rest),
                    "unexpected report result")
    require(events == expected_events, f"unexpected program or wrong ABI {events!r}")
    return int(pid)


def check_process(log, *, cpus, short, complete, stage=0, split=False, query=False):
    require(not query or split, "query needs split memory")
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
    if stage:
        require(complete == (stage == 3), "mismatched completion flag")
        return check_dialog_events(events, short=short, stage=stage, split=split, query=query)
    if not complete:
        require(not events, f"unexpected process before approval {events!r}")
        return
    require(not split, "missing private memory checks")
    require(len(events) == 1 + int(short), f"unexpected native events {events!r}")
    match = re.fullmatch(r"native: Windows ring3 pid=([1-9]\d*) calls=9 exit=0 "
                         r"load_ms=\d+ run_ms=\d+ peak_threads=1 unknown=0", events[-1])
    require(match, f"system report failed {events!r}")
    pid = match.group(1)
    if short:
        require(events[0] == f"native: PE32 ring3 pid={pid} imports=9 calls=9",
                "missing matching IA-32 process")
    return int(pid)


def check_output(data, *, cpus, short, questions=None, split=False, query=False):
    require(not query or split, "query needs split memory")
    require(not split or questions, "split memory requires both questions")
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
    address = (f"First 0x{first:X}  last 0x{last:X}\n"
               f"VirtualAlloc 0x{base:X}\n")
    if questions:
        detail, retry = BUTTONS[questions]
        result = f"Answers {detail} / {retry}  checks {2 if retry == 4 else 1}\n"
        if split:
            result += "Reserved 5  reset 5" + ("  queries 13" if query else "") + "\n"
        address = result + (address if detail == 6 else "")
    expected = (
        f"Windows x{86 if short else 64}  arch {0 if short else 9}  native 9\n"
        f"CPU {cpus}  mask 0x{(1 << cpus) - 1:X}  type {586 if short else 8664} / 8664\n"
        "Page 4096  granularity 65536\n"
        f"{address}"
        f"CPUID 0x{signature:X}  family {family}  revision 0x{revision:X}"
    ).encode("ascii")
    require(data == expected, f"wrong system report {data!r}, expected {expected!r}")


def exercise(qmp, out, root, verifier, *, inputs, cpus, short, questions=None, split=False, query=False):
    name, code = inputs
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "system")
    gui["wait_ready"](serial, "software", 120)

    def check(complete=False, stage=0):
        return check_process(serial.read_text(errors="replace"),
                             cpus=cpus, short=short, complete=complete, stage=stage, split=split, query=query)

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
    if questions:
        detail, retry = BUTTONS[questions]
        prompt = capture("detail")
        check(stage=1)
        area = (675, 379, 1215, 724)
        require(changed(review, prompt, area) > 0.01, "missing Yes/No question")
        row = WINDOW["button_row"](prompt, (997, 532, 1101, 717))
        touch(qmp, 1040 if detail == 6 else 827, row)
        second = capture("retry")
        check(stage=2)
        require(changed(prompt, second, area) > 0.001, "missing Retry/Cancel question")
        row = WINDOW["button_row"](second, (997, 532, 1101, 717))
        touch(qmp, 1040 if retry == 4 else 827, row)
    result = capture("result")
    final = 3 if questions else 0
    pid = check(complete=True, stage=final)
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
    check_output(output, cpus=cpus, short=short, questions=questions, split=split, query=query)
    require(persisted(name) == code, "original executable changed")
    require(check(complete=True, stage=final) == pid, "unexpected second process")
    WINDOW["verify_guest"](serial)
    print("FILES_WIN_SYSTEM_PASS", name, cpus, pid, sha256(output).hexdigest(), flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--cc", default="clang")
    parser.add_argument("--linker", default="lld-link")
    parser.add_argument("--cpus", type=int, choices=(1, 4), required=True)
    parser.add_argument("--x86", action="store_true", help="test the 32-bit caller layout")
    parser.add_argument("--questions", choices=BUTTONS,
                        help="exercise Yes/No and Retry/Cancel on the same two pages")
    parser.add_argument("--split-memory", action="store_true",
                        help="reserve addresses and commit sparse pages across both questions")
    parser.add_argument("--query-memory", action="store_true",
                        help="include --split-memory and verify VirtualQuery before and after both dialogs")
    args = parser.parse_args()
    if args.query_memory:
        args.split_memory = True
    if args.split_memory and not args.questions:
        parser.error("--split-memory requires --questions")
    with TemporaryDirectory(prefix="orbita-system-") as temp:
        work = Path(temp).resolve()
        inputs = build(work, short=args.x86, cc=args.cc, linker=args.linker,
                       questions=bool(args.questions), split=args.split_memory, query=args.query_memory)
        seed = "seed-system32=" if args.x86 else "seed-system="
        run(args, lambda *a: exercise(*a, inputs=inputs, cpus=args.cpus,
                                      short=args.x86, questions=args.questions,
                                      split=args.split_memory, query=args.query_memory),
            cpus=args.cpus, seed=seed + str(work))
