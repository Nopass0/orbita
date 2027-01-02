#!/usr/bin/env python3
"""Open an unchanged W64DevKit program from Files and supply one input.

The application reads a copy of the chosen bytes on stdin. Copy the
displayed text into the guest editor, save, and inspect the volume.
No command, installation, executable conversion or host execution.
"""
from hashlib import sha256
from pathlib import Path
import re
import runpy
from tempfile import TemporaryDirectory

from gui_fixture import actions, arguments, changed, gui, move_pointer, run, touch

HERE = Path(__file__).resolve().parent
UPSTREAM = runpy.run_path(str(HERE / "qemu-compat-upstream.py"))
WINDOW = runpy.run_path(str(HERE / "qemu-compat-window.py"))
require = WINDOW["require"]
MANUAL_SHA = "5a905a200dd11cf01814d87f7fb2319bd3745623e05e7d429800419954da6ecb"
INPUTS = {"nroff": ("0-vimtutor.1", "-man"), "xxd": ("0-sample.bin", "-p -u -c 8")}
OUTPUT = "zzout.txt"
EMPTY = b"Ready\n"


def verified(path, length, digest):
    if path.is_symlink() or not path.is_file() or path.stat().st_size != length:
        raise ValueError(f"expected an original W64DevKit 2.12.1 file: {path}")
    with path.open("rb") as stream:
        data = stream.read(length + 1)
    if len(data) != length or sha256(data).hexdigest() != digest:
        raise ValueError(f"unexpected W64DevKit input: {path}")
    return data


def prepare(work, program, profile, manual):
    if (profile == "nroff") != (manual is not None):
        raise ValueError("--manual is required for nroff only")
    name, size, digest = UPSTREAM["WINDOWS"][profile]
    code = verified(program, size, digest)
    data = (verified(manual, 1058, MANUAL_SHA) if profile == "nroff"
            else UPSTREAM["XXD_BINARY"])
    filename, _ = INPUTS[profile]
    for file, content in [(name, code), (filename, data), (OUTPUT, EMPTY)]:
        (work / file).write_bytes(content)
    print("Files inputs", name, digest, filename, sha256(data).hexdigest(), flush=True)
    return name, code, data


def process(log, *, complete=False):
    WINDOW["check_document_boot"](log)
    events = [line for line in log.splitlines()
              if line.startswith(("desktop: builtin terminal", "native:", "shell-clock:"))]
    require("compat offloaded to AP worker" not in log, "unexpected interpreter")
    if not complete:
        require(not events, f"ran before approval {events!r}")
        return
    require(len(events) == 1, f"expected one process and no terminal {events!r}")
    match = re.fullmatch(r"native: Windows ring3 pid=([1-9]\d*) calls=([1-9]\d*) exit=0 "
                         r"load_ms=\d+ run_ms=\d+ peak_threads=1 unknown=0", events[0])
    require(match, f"expected successful native Win64 process {events!r}")
    return tuple(map(int, match.groups()))


def verify_output(profile, data):
    if profile == "xxd":
        require(UPSTREAM["verify"](data, "columns", "xxd"), "wrong hex dump or line boundaries")
        return
    text = b" ".join(data.split())
    require(800 < len(data) < 2400 and b"\x1b" not in data and b".TH " not in data,
            "expected a formatted manual in plain text")
    phrases = (b"VIMTUTOR(1)", b"NAME", b"start the Vim tutor on a scratch copy", b"SYNOPSIS",
               b"DESCRIPTION", b"original is never changed", b"OPTIONS", b"ENVIRONMENT",
               b"NOTES", b"SEE ALSO", b"VIMTUTOR(1)")
    position = 0
    for phrase in phrases:
        start = text.find(phrase, position)
        require(start >= 0, f"missing or misplaced manual entry {phrase!r}")
        position = start + len(phrase)


def exercise(qmp, out, root, verifier, *, profile, inputs):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "stock")
    name, code, data = inputs
    filename, flags = INPUTS[profile]
    gui["wait_ready"](serial, "software", 120)

    def check(complete=False):
        return process(serial.read_text(errors="replace"), complete=complete)

    def settle():
        gui["wait_for_gui_cycles"](serial, 2)

    def type_text(text):
        def send(*codes, hold):
            qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                     **{"hold-time": hold})
        gui["type_console_text"](text, send)

    def select(text, shot):
        key("ctrl", "f")
        key("ctrl", "a")
        type_text(text)
        capture(shot)
        key("ret")

    check()
    move_pointer(qmp, 1770, 120)
    key("ctrl", "shift", "n")
    capture("files")
    select(name, "selected")
    review = capture("review")
    check()
    touch(qmp, 910, 641)
    type_text(flags)
    typed = capture("arguments")
    require(changed(review, typed, (635, 622, 1228, 663)) > 0.001, "missing arguments")
    touch(qmp, 1158, 700)
    picker = capture("input")
    require(changed(typed, picker, (632, 380, 1232, 726)) > 0.02, "no input picker")
    # The fixed '0-' prefix places this file first on the new test volume.
    touch(qmp, 865, 462)
    approval = capture("approval")
    require(changed(typed, approval, (635, 674, 1228, 726)) > 0.002, "missing stdin caption")
    check()
    touch(qmp, 1024, 755)
    result = capture("result")
    pid, calls = check(complete=True)
    require(changed(approval, result, (635, 380, 1230, 727)) > 0.02, "no result card")
    # Paste the transcript only into a pre-existing text document.
    # The Files title bar is exposed above the second window.
    touch(qmp, 960, 755)
    settle()
    touch(qmp, 568, 249)
    settle()
    select(OUTPUT, "target")
    capture("editor")
    key("ctrl", "a")
    key("ctrl", "v")
    settle()
    synced = gui["disk_sync_count"](serial)
    key("ctrl", "s")
    gui["wait_for_disk_sync"](serial, synced, timeout=70)
    capture("saved")
    output = persisted(OUTPUT)
    verify_output(profile, output)
    require(persisted(name) == code, "original executable changed")
    require(persisted(filename) == data, "stdin document changed")
    require(check(complete=True) == (pid, calls), "unexpected second process")
    WINDOW["verify_guest"](serial)
    print("FILES_STOCK_WIN64_PASS", name, pid, calls, sha256(output).hexdigest(), flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument("--nroff", type=Path, help="original W64DevKit nroff.exe")
    target.add_argument("--xxd", type=Path, help="original W64DevKit xxd.exe")
    parser.add_argument("--manual", type=Path, help="W64DevKit share/man/man1/vimtutor.1")
    args = parser.parse_args()
    profile = "nroff" if args.nroff else "xxd"
    with TemporaryDirectory(prefix="orbita-files-") as temp:
        work = Path(temp).resolve()
        inputs = prepare(work, args.nroff or args.xxd, profile, args.manual)
        run(args, lambda *a: exercise(*a, profile=profile, inputs=inputs),
            cpus=2, seed=f"seed-files-{profile}={work}")
