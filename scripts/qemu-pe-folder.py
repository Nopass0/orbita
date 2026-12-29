#!/usr/bin/env python3
"""Run W64DevKit nroff.exe or xxd.exe directly in an offline Orbita desktop with a scoped C drive."""
from hashlib import sha256
import json
from pathlib import Path
import re
import runpy
import secrets
from tempfile import TemporaryDirectory

from gui_fixture import actions, arguments, gui, run


UPSTREAM = runpy.run_path(str(Path(__file__).with_name("qemu-compat-upstream.py")))
PE_SIZE = UPSTREAM["WINDOWS"]["nroff"][1]
CASES = (
    ("first", "page.1"),
    ("second", "page.1"),
    ("missing", "missing.1"),
    ("outside", "private.1"),
    ("parent", "../private.1"),
)
TOKEN = b"orbita manual test"
IMAGE = re.compile(r"native: PE32\+ console bytes=(\d+) regions=(\d+)")
EXIT = re.compile(r"native: Windows ring3 pid=(\d+) calls=(\d+) exit=(-?\d+) load_ms=(\d+) "
                  r"run_ms=(\d+) peak_threads=1 unknown=0")
STREAMS = re.compile(r"native: PE32\+ streams stdout=(\d+) stderr=(\d+)")


def fixture(source, work):
    """Copy a pinned original and three distinct manual pages without executing any input."""
    UPSTREAM["prepare_windows"](source, work, "nroff")
    (work / "grant").mkdir()
    pages = {}
    for path in ("grant/page.1", "next.1", "private.1"):
        marker = secrets.token_hex(9).encode("ascii")
        manual = UPSTREAM["MANUAL"].replace(TOKEN, marker)
        rendered = UPSTREAM["NROFF_PAGE"].replace(TOKEN, marker)
        if marker not in rendered or marker not in manual or marker in pages:
            raise ValueError("missing or repeated page marker")
        pages[marker] = (manual, rendered)
        (work / path).write_bytes(manual)
    return tuple(pages.values())


def processes(log, statuses, cases, expected_size, expected_regions):
    """Match each direct raw image to its ring-3 exit and captured raw stream sizes."""
    failure = ("PANIC:", "Exception Type", "paging: rejected unowned frame",
               "native: Windows rejected service=", "native: unsupported syscall",
               "compat offloaded to AP worker", "native: ORBIMG", "native: PE32 ")
    if log.count("UEFI entry reached") != 1 or any(message in log for message in failure):
        raise ValueError("boot, execution or fallback failure")
    lines = [line for line in log.splitlines()
             if "native: PE32+" in line or "native: Windows ring3" in line]
    if len(lines) != 3 * len(cases) or len(statuses) != len(cases):
        raise ValueError("expected one native Windows process per command")
    results = {}
    seen = set()
    for index, (label, _) in enumerate(cases):
        image, exit_line, streams = (pattern.fullmatch(line) for pattern, line in
                                     zip((IMAGE, EXIT, STREAMS), lines[3*index:3*index+3]))
        if not (image and exit_line and streams):
            raise ValueError(f"{label} missing or invalid native evidence")
        size, regions = map(int, image.groups())
        pid, calls, code, load_ms, run_ms = map(int, exit_line.groups())
        stdout, stderr = map(int, streams.groups())
        if (size != expected_size or regions != expected_regions or not pid or pid in seen or not calls
                or statuses[index].strip() != str(code).encode("ascii")):
            raise ValueError(f"{label} image, PID, calls or shell status mismatch")
        seen.add(pid)
        results[label] = dict(pid=pid, calls=calls, exit=code, stdout=stdout, stderr=stderr,
                              bytes=size, regions=regions, load_ms=load_ms, run_ms=run_ms)
    return results


def records(log, statuses, pages):
    results = processes(log, statuses, CASES, PE_SIZE, 9)
    for index, (label, row) in enumerate(results.items()):
        code, stdout, stderr = row["exit"], row["stdout"], row["stderr"]
        if index < 2:
            if code or stderr or stdout != len(pages[index][1]):
                raise ValueError(f"{label} file read failed")
        elif not (0 < code < 126 and not stdout and stderr):
            raise ValueError(f"{label} expected a clean file error with no stdout")
    return results


def terminal(qmp, out, root, verifier):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "pe-folder")

    def send(*codes, hold):
        if codes == ("$",):
            codes = ("shift", "4")
        elif codes == ("?",):
            codes = ("shift", "slash")
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                 **{"hold-time": hold})

    def command(text):
        print(text, flush=True)
        gui["type_console_text"](text, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 2, timeout=100)

    gui["wait_ready"](serial, "software", 240)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    return command, capture, persisted, serial


def exercise(qmp, out, root, verifier, *, pages, original):
    command, capture, persisted, serial = terminal(qmp, out, root, verifier)
    # No installation or warm-up. Only a name crosses the command line.
    statuses = []
    for index, (label, file) in enumerate(CASES):
        if index == 1:
            command("cp next.1 grant/page.1")
            persisted("grant/page.1", pages[1][0])
        command(f"run --folder /home/user/grant ./nroff.exe -man {file} > {label}")
        command(f"echo $? > rc{label}")
        statuses.append(persisted("rc" + label))
        expected = pages[index][1] if index < 2 else b""
        try:
            data = persisted(label, expected)
        except TimeoutError:
            capture("failed-" + label)
            raise
        if index < 2:
            (out / f"pe-folder-{label}.txt").write_bytes(data)
        print(f"{label} status {statuses[-1]!r}", flush=True)
    capture("denied")
    command("cat first second")
    capture("results")
    persisted("nroff.exe", original)
    persisted("grant/page.1", pages[1][0])
    persisted("next.1", pages[1][0])
    persisted("private.1", pages[2][0])
    evidence = records(serial.read_text(errors="replace"), statuses, pages)
    (out / "pe-folder.json").write_text(json.dumps(evidence, indent=2) + "\n")
    print("PE_FOLDER_NROFF_PASS", flush=True)


XXD_CASES = (
    ("encode", "-p -u -c 8 sample.bin dump.hex"),
    ("decode", "-r -p dump.hex copy.bin"),
    ("tail", "-p -s -5 copy.bin > tail"),
    ("read", "-p ../source.hex"),
    ("write", "-p sample.bin ../source.hex"),
)


def xxd_records(log, statuses):
    results = processes(log, statuses, XXD_CASES, UPSTREAM["WINDOWS"]["xxd"][1], 8)
    expected = {
        "encode": (0, 0, 0),
        "decode": (0, 0, 0),
        "tail": (0, 11, 0),
        "read": (2, 0, len(b"xxd: error opening input file: ../source.hex\n")),
        "write": (3, 0, len(b"xxd: error opening output file: ../source.hex\n")),
    }
    for label, row in results.items():
        if (row["exit"], row["stdout"], row["stderr"]) != expected[label]:
            raise ValueError(f"{label}: unexpected xxd exit or streams")
    return results


def exercise_xxd(qmp, out, root, verifier, *, original, sample, protected):
    command, capture, persisted, serial = terminal(qmp, out, root, verifier)
    # The guest starts with no output files. Only create the directory and
    # copy the input. xxd itself opens both destination files via CreateFileW.
    command("mkdir grant")
    command("cp sample.bin grant/sample.bin")
    persisted("grant/sample.bin", sample)
    encoded = b"".join(sample[i:i+8].hex().upper().encode("ascii") + b"\n"
                       for i in range(0, len(sample), 8))
    tail = sample[-5:].hex().encode("ascii") + b"\n"
    checks = {"encode": ("grant/dump.hex", encoded), "decode": ("grant/copy.bin", sample),
              "tail": ("tail", tail), "read": ("source.hex", protected), "write": ("source.hex", protected)}
    statuses = []
    for label, args in XXD_CASES:
        command(f"run --folder /home/user/grant ./xxd.exe {args}")
        command(f"echo $? > rc{label}")
        statuses.append(persisted("rc" + label))
        persisted(*checks[label])
        if label == "tail":
            command("cat grant/dump.hex tail")
            capture("roundtrip")
    capture("protected")
    for path in ("sample.bin", "grant/sample.bin", "grant/copy.bin"):
        persisted(path, sample)
    persisted("grant/dump.hex", encoded)
    persisted("xxd.exe", original)
    results = xxd_records(serial.read_text(errors="replace"), statuses)
    evidence = dict(processes=results, program_sha256=sha256(original).hexdigest(),
                    sample_bytes=len(sample), sample_sha256=sha256(sample).hexdigest(),
                    encoded_sha256=sha256(encoded).hexdigest(), protected_sha256=sha256(protected).hexdigest())
    (out / "pe-xxd.json").write_text(json.dumps(evidence, indent=2) + "\n")
    print("PE_FOLDER_XXD_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument("--nroff", type=Path, help="original nroff.exe from W64DevKit x64 2.12.1")
    target.add_argument("--xxd", type=Path, help="original xxd.exe from W64DevKit x64 2.12.1")
    options = parser.parse_args()
    with TemporaryDirectory() as directory:
        work = Path(directory)
        if options.xxd:
            UPSTREAM["prepare_windows"](options.xxd, work, "xxd")
            original = (work / "xxd.exe").read_bytes()
            sample = UPSTREAM["XXD_BINARY"] + secrets.token_bytes(10)
            (work / "sample.bin").write_bytes(sample)
            protected = (work / "source.hex").read_bytes()
            run(options, lambda *ctx: exercise_xxd(*ctx, original=original, sample=sample, protected=protected),
                cpus=2, seed=f"seed-xxd={work}")
        else:
            pages = fixture(options.nroff, work)
            original = (work / "nroff.exe").read_bytes()
            run(options, lambda *ctx: exercise(*ctx, pages=pages, original=original),
                cpus=2, seed=f"seed-pe-folder={work}")
