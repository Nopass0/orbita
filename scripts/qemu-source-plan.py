#!/usr/bin/env python3
"""Check a fixed x64 command from a real Orbita home file and its launch counters."""
import json
from pathlib import Path
import re
import runpy
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
FIXTURE = HERE.parent / "crates/orbita-compat/tests/examples/hello.elf"
REFERENCE = HERE.parent / "assets/test-kit/hello.orbimg"
OUTPUT = b"Hello from Linuxorbita\n"


def metrics(serial, *, source):
    """Check the entire selected launch, without printing paths or log contents."""
    if any(tag in serial for tag in ("PANIC:", "Exception Type", "compat offloaded", "desktop: load elf")):
        raise ValueError("unexpected launch or failure")
    lines = [line for line in serial.splitlines() if line.startswith("native: ")]
    expected = 7 if source else 4
    if len(lines) != expected:
        raise ValueError("unexpected number of launch markers")

    def take(pattern):
        found = re.fullmatch("native: " + pattern, lines.pop(0))
        if found is None:
            raise ValueError("invalid or reordered source execution marker")
        return tuple(map(int, found.groups()))

    def process(reader, status):
        pid, = take(r"Linux ring3 pid=([1-9]\d*) calls=4 exit=" + str(status)
                    + r" load_ms=\d+ run_ms=\d+ peak_threads=1 unknown=0")
        elapsed, entered = take(f"console entry pid={pid} reader={str(reader).lower()}"
                                + r" prepare_us=(\d+) entering_us=([1-9]\d*)")
        return pid, elapsed, entered

    if source:
        reader_pid, reader_prepare, reader_enter = process(True, 0)
    kind = "source" if source else "ORBIMG"
    size = (FIXTURE if source else REFERENCE).stat().st_size
    take(f"{kind} console bytes={size} regions=3")
    pid, prepare, enter = process(False, 23)
    take(f"{kind} streams stdout={len(OUTPUT)} stderr=0")
    result = dict(kind=kind, bytes=size, command_prepare_us=prepare, stdout_bytes=len(OUTPUT),
                  exit_code=23, entering_us=enter)
    if source:
        begin, access, opening, reading, checking, ready = take(
            f"source reader_pid={reader_pid} bytes={size} header_bytes=288 regions=3 "
            r"begin_us=([1-9]\d*) access_us=(\d+) reader_open_us=(\d+) reader_run_us=(\d+) "
            r"check_us=(\d+) ready_us=([1-9]\d*)")
        if (pid == reader_pid or ready != begin + access + opening + reading + checking
                or not begin + access + opening <= reader_enter - reader_prepare <= reader_enter
                or not reader_enter <= ready - checking <= ready <= enter - prepare <= enter
                or enter == begin):
            raise ValueError("inconsistent reader identity or timing")
        result.update(header_bytes=288, access_us=access, reader_open_us=opening, reader_run_us=reading,
                      reader_prepare_us=reader_prepare, check_us=checking, source_to_enter_us=enter - begin)
    return result


def inspect(pkg):
    tools = runpy.run_path(str(HERE / "build-source-plan.py"))
    with tempfile.TemporaryDirectory() as temp:
        expected = {"source-reader.orbimg": tools["reader"](temp),
                    "fixture-mode.orbimg": tools["build"](temp, tools["SOURCE"].with_name("mode.S"))}
        for name, data in expected.items():
            if subprocess.check_output(["mcopy", "-i", pkg, "::/pkg/" + name, "-"]) != data:
                raise ValueError("wrong test package")


def exercise(qmp, out, root, verifier, *, control):
    from gui_fixture import actions, gui
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "source")

    def send(*codes, hold):
        if len(codes) == 1:
            codes = {";": ("semicolon",), "$": ("shift", "4"),
                     "?": ("shift", "slash")}.get(codes[0], codes)
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes], **{"hold-time": hold})

    def command(line):
        gui["type_console_text"](line, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 1, timeout=120)

    gui["wait_ready"](serial, "software", 180)
    key("ctrl", "alt", "t")
    capture("terminal")
    # The existing negative fixture restores ordinary files without +x.
    # These two rejections must not start a reader or a client.
    for label, path in (("noexec", "old"), ("renamed", "renamed.orbimg")):
        command("./" + path)
        command("echo $? > " + label)
        if persisted(label).strip() != b"1":
            raise ValueError("unprivileged source unexpectedly launched")
    if "native: " in serial.read_text(errors="replace"):
        raise ValueError("an executable ran before the permission grant")
    capture("refused")
    # Fixture setup only. This executable issues chmod(0700) and exit.
    # It never opens or stages the input and is identical in both runs.
    command("/pkg/fixture-mode.orbimg")
    command("echo $? > grant")
    if persisted("grant").strip() != b"0":
        raise ValueError("failed to set owner mode on the test file")
    before = serial.read_text(errors="replace")
    if not re.search(r"^native: Linux ring3 pid=\d+ calls=2 exit=0 ", before, re.M):
        raise ValueError("missing mode-setting command")
    command(("./hello.orbimg" if control else "./old") + " orbita > answer")
    command("echo $? > status")
    if persisted("status").strip() != b"23" or persisted("answer") != OUTPUT:
        raise ValueError("wrong command output or return code")
    command("cat answer")
    capture("control" if control else "executed")
    persisted("old", FIXTURE.read_bytes())
    persisted("renamed.orbimg", FIXTURE.read_bytes())
    log = serial.read_text(errors="replace")
    if not log.startswith(before) or log.count("UEFI entry reached") != 1:
        raise ValueError("source launch spans two boots")
    result = metrics(log[len(before):], source=not control)
    (out / "results.json").write_text(json.dumps(result, indent=2) + "\n")
    print("ORBITA_SOURCE_PLAN_PASS", json.dumps(result), flush=True)


if __name__ == "__main__":
    from gui_fixture import arguments, run
    parser = arguments(__doc__)
    parser.add_argument("--control", action="store_true", help="execute the matching v2 control on a fresh boot")
    args = parser.parse_args()
    inspect(args.pkg)
    run(args, lambda *a: exercise(*a, control=args.control), cpus=1, seed="seed-compat-reject")
