#!/usr/bin/env python3
"""Run W64DevKit nroff.exe directly in an offline Orbita desktop with a scoped C drive."""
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


def records(log, statuses, pages):
    """Match each direct raw image to its ring-3 exit and captured raw stream sizes."""
    failure = ("PANIC:", "Exception Type", "paging: rejected unowned frame",
               "native: Windows rejected service=", "native: unsupported syscall",
               "compat offloaded to AP worker", "native: ORBIMG", "native: PE32 ")
    if log.count("UEFI entry reached") != 1 or any(message in log for message in failure):
        raise ValueError("boot, execution or fallback failure")
    lines = [line for line in log.splitlines()
             if "native: PE32+" in line or "native: Windows ring3" in line]
    if len(lines) != 3 * len(CASES) or len(statuses) != len(CASES):
        raise ValueError("expected one native Windows process per command")
    results = {}
    seen = set()
    for index, (label, _) in enumerate(CASES):
        image, exit_line, streams = (pattern.fullmatch(line) for pattern, line in
                                     zip((IMAGE, EXIT, STREAMS), lines[3*index:3*index+3]))
        if not (image and exit_line and streams):
            raise ValueError(f"{label} missing or invalid native evidence")
        size, regions = map(int, image.groups())
        pid, calls, code, load_ms, run_ms = map(int, exit_line.groups())
        stdout, stderr = map(int, streams.groups())
        if (size != PE_SIZE or regions != 9 or not pid or pid in seen or not calls
                or statuses[index].strip() != str(code).encode("ascii")):
            raise ValueError(f"{label} image, PID, calls or shell status mismatch")
        if index < 2:
            if code or stderr or stdout != len(pages[index][1]):
                raise ValueError(f"{label} file read failed")
        elif not (0 < code < 126 and not stdout and stderr):
            raise ValueError(f"{label} expected a clean file error with no stdout")
        seen.add(pid)
        results[label] = dict(pid=pid, calls=calls, exit=code, stdout=stdout, stderr=stderr,
                              bytes=size, regions=regions, load_ms=load_ms, run_ms=run_ms)
    return results


def exercise(qmp, out, root, verifier, *, pages, original):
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


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--nroff", type=Path, required=True,
                        help="original nroff.exe from W64DevKit x64 2.12.1")
    options = parser.parse_args()
    with TemporaryDirectory() as directory:
        work = Path(directory)
        pages = fixture(options.nroff, work)
        original = (work / "nroff.exe").read_bytes()
        run(options, lambda *ctx: exercise(*ctx, pages=pages, original=original),
            cpus=2, seed=f"seed-pe-folder={work}")
