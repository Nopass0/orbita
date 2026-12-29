#!/usr/bin/env python3
"""Check a fixed x64 command from a real Orbita home file and its launch counters."""
from hashlib import sha256
import json
from pathlib import Path
import re
import runpy
import subprocess
import tempfile
from typing import NamedTuple

HERE = Path(__file__).resolve().parent
FIXTURE = HERE.parent / "crates/orbita-compat/tests/examples/hello.elf"
REFERENCE = HERE.parent / "assets/test-kit/hello.orbimg"
OUTPUT = b"Hello from Linuxorbita\n"


class FileCommand(NamedTuple):
    """Expected observations for a raw static executable reading one named file."""
    name: str
    program: bytes
    data: bytes
    output: bytes
    calls: int
    headers: int
    regions: int
    metadata_bytes: int = 0
    shifted: tuple[int, int, int] | None = None


PROFILES = ("baseline", "root", "high", "both")


def reader_arguments(parser):
    parser.add_argument("--reader-profile", choices=PROFILES, default="baseline",
                        help="require exactly the selected direct root and sparse RX markers")


def metrics(serial, *, source, copy_bytes=None, collision=False, require_compact_stack=False,
            embedded=False, file_command=None, reader_profile="baseline"):
    """Check the entire selected launch, without printing paths or log contents."""
    if any(tag in serial for tag in ("PANIC:", "Exception Type", "compat offloaded", "desktop: load elf")):
        raise ValueError("unexpected launch or failure")
    lines = [line for line in serial.splitlines() if line.startswith("native: ")]
    readers = [line for line in serial.splitlines() if line.startswith("source-reader:")]
    if len(readers) != int(embedded) or embedded and not source:
        raise ValueError("wrong reader delivery mode")
    if reader_profile not in PROFILES:
        raise ValueError("invalid reader profile")
    roots = [line for line in serial.splitlines() if line.startswith("source-root:")]
    pages = [line for line in serial.splitlines() if line.startswith("source-code:")]
    if (len(roots) != int(reader_profile in ("root", "both"))
            or len(pages) != int(reader_profile in ("high", "both"))):
        raise ValueError("unexpected source reader profile")
    extra = file_command.metadata_bytes if file_command is not None else 0
    metadata = [line for line in serial.splitlines() if line.startswith("source-extra:")]
    if len(metadata) != int(bool(extra)) or extra and (not 32 <= extra <= 3584 or extra % 16):
        raise ValueError("wrong source metadata profile")
    prefixed = [line for line in serial.splitlines() if line.startswith("source-prefix:")]
    shifted = file_command.shifted if file_command is not None else None
    if len(prefixed) != int(shifted is not None) or shifted is not None and not extra:
        raise ValueError("wrong private image profile")
    require_compact_stack |= embedded or reader_profile != "baseline" or bool(extra)
    stacks = [line for line in serial.splitlines() if line.startswith("source-stack:")]
    if (not source and (stacks or copy_bytes or require_compact_stack)
            or collision and not copy_bytes or len(stacks) > 1 or require_compact_stack and not stacks):
        raise ValueError("unexpected reader stack markers or launch mode")
    expected = 7 if source else 4
    if len(lines) != expected:
        raise ValueError("unexpected number of launch markers")

    def take(pattern):
        found = re.fullmatch("native: " + pattern, lines.pop(0))
        if found is None:
            raise ValueError("invalid or reordered source execution marker")
        return tuple(map(int, found.groups()))

    def process(reader, status, calls=4):
        pid, = take(r"Linux ring3 pid=([1-9]\d*) " + f"calls={calls} exit={status}"
                    + r" load_ms=\d+ run_ms=\d+ peak_threads=1 unknown=0")
        elapsed, entered = take(f"console entry pid={pid} reader={str(reader).lower()}"
                                + r" prepare_us=(\d+) entering_us=([1-9]\d*)")
        return pid, elapsed, entered

    if source:
        reader_pid, reader_prepare, reader_enter = process(True, 0, 5 if extra else 4)
    kind = "source" if source else "ORBIMG"
    used, regions = 288, 3
    if file_command is not None:
        if not source or copy_bytes is not None or collision:
            raise ValueError("invalid file command mode")
        size = len(file_command.program)
        status, output, calls = 0, file_command.output, file_command.calls
        used, regions = 64 + 56 * file_command.headers, file_command.regions
    elif copy_bytes is None:
        size = (FIXTURE if source else REFERENCE).stat().st_size
        status, output, calls = 23, OUTPUT, 4
    else:
        # Two opens, two reads with data, EOF, two file writes, two closes,
        # a short stdout confirmation and exit. EEXIST closes its input.
        size = copy_bytes
        status, output, calls = (4, b"", 4) if collision else (0, b"Copied\n", 11)
    take(f"{kind} console bytes={size} regions={regions}")
    pid, prepare, enter = process(False, status, calls)
    take(f"{kind} streams stdout={len(output)} stderr=0")
    result = dict(kind=kind, bytes=size, command_prepare_us=prepare, stdout_bytes=len(output),
                  exit_code=status, entering_us=enter)
    if source:
        begin, access, opening, reading, checking, ready = take(
            f"source reader_pid={reader_pid} bytes={size} header_bytes={used} regions={regions} "
            r"begin_us=([1-9]\d*) access_us=(\d+) reader_open_us=(\d+) reader_run_us=(\d+) "
            r"check_us=(\d+) ready_us=([1-9]\d*)")
        if (pid == reader_pid or ready != begin + access + opening + reading + checking
                or not begin + access + opening <= reader_enter - reader_prepare <= reader_enter
                or not reader_enter <= ready - checking <= ready <= enter - prepare <= enter
                or enter == begin):
            raise ValueError("inconsistent reader identity or timing")
        result.update(header_bytes=used, access_us=access, reader_open_us=opening, reader_run_us=reading,
                      reader_prepare_us=reader_prepare, check_us=checking, source_to_enter_us=enter - begin)
        if stacks:
            match = re.fullmatch(f"source-stack: pid={reader_pid} committed_bytes=8192 "
                                 r"initial_bytes=([1-9]\d*) free_bytes=([1-9]\d*)", stacks[0])
            if not match:
                raise ValueError("invalid compact reader stack")
            initial, free = map(int, match.groups())
            if initial % 16 or initial + free != 8192 or free < 5120:
                raise ValueError("inconsistent reader stack bounds")
            result.update(reader_stack_bytes=8192, reader_initial_bytes=initial, reader_free_bytes=free)
        if extra:
            if metadata[0] != f"source-extra: pid={reader_pid} bytes={extra}":
                raise ValueError("invalid source metadata read")
            result.update(metadata_bytes=extra, reader_input_bytes=used + extra)
        if shifted is not None:
            spans, count, initialized = shifted
            if (not 0 < spans <= regions or not spans <= count <= 1024
                    or not 0 < initialized < count * 4096
                    or prefixed[0] != (f"source-prefix: pid={pid} spans={spans} pages={count} "
                                       f"initialized_bytes={initialized}")):
                raise ValueError("invalid private image counts")
            result.update(shifted_spans=spans, shifted_pages=count, shifted_initialized_bytes=initialized)
        if roots:
            if roots[0] != f"source-root: pid={reader_pid} tables=3 supervisor_2m=8":
                raise ValueError("invalid source reader root")
            result.update(reader_root_tables=3, reader_supervisor_pages_2m=8)
        if pages:
            if pages[0] != f"source-code: pid={reader_pid} sparse_rx_bytes=4096":
                raise ValueError("invalid sparse reader text")
            result.update(reader_sparse_rx_bytes=4096)
        result.update(reader_profile=reader_profile)
        if embedded:
            if readers[0] != f"source-reader: pid={reader_pid} embedded_bytes=4133":
                raise ValueError("wrong embedded reader identity or size")
            result.update(embedded_reader_bytes=4133)
    if file_command is not None:
        result.update(command=file_command.name, program_sha256=sha256(file_command.program).hexdigest(),
                      input_bytes=len(file_command.data), output_sha256=sha256(output).hexdigest(),
                      command_calls=calls, regions=regions)
    return result


def inspect(pkg, *, embedded=False):
    tools = runpy.run_path(str(HERE / "build-source-plan.py"))
    with tempfile.TemporaryDirectory() as temp:
        expected = {} if embedded else {"source-reader.orbimg": tools["reader"](temp)}
        expected["fixture-mode.orbimg"] = tools["build"](temp, tools["SOURCE"].with_name("mode.S"))
        if embedded:
            entries = subprocess.check_output(["mdir", "-i", pkg, "-b", "::/pkg"]).splitlines()
            if entries != [b"::/pkg/fixture-mode.orbimg"]:
                raise ValueError("embedded fixture must contain only the mode-setting command")
        for name, data in expected.items():
            if subprocess.check_output(["mcopy", "-i", pkg, "::/pkg/" + name, "-"]) != data:
                raise ValueError("wrong test package")


def check_permissions(before, granted, revoked):
    """Only the reader and target may run, between grant and revocation."""
    if (not granted.startswith(before) or not revoked.startswith(granted)
            or revoked.count("UEFI entry reached") != 1 or "native: " in before
            or "native: " in revoked[len(granted):] or "PANIC:" in revoked or "Exception Type" in revoked):
        raise ValueError("unexpected executable outside the permission grant")
    entries = re.findall(r"^native: Linux ring3 pid=(\d+) ", granted, re.M)
    if entries != ["1", "2"]:
        raise ValueError("expected the reader and the command only")


def authorize(qmp, out, root, verifier, *, check_renamed, first_command=False, chmod=False):
    """Prove an ordinary home file is inert, then grant owner execute permission."""
    from gui_fixture import actions, gui
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "source")

    def send(*codes, hold):
        if len(codes) == 1:
            codes = {";": ("semicolon",), "=": ("equal",), "$": ("shift", "4"),
                     "?": ("shift", "slash")}.get(codes[0], codes)
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes], **{"hold-time": hold})

    def command(line):
        gui["type_console_text"](line, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial, 1, timeout=120)

    gui["wait_ready"](serial, "software", 180)
    key("ctrl", "alt", "t")
    capture("terminal")
    if first_command:
        # A normal executable file is already marked by its owner on disk.
        # Do not issue a chmod helper, a denial probe or any other command.
        before = serial.read_text(errors="replace")
        if "native: " in before or "shell-clock:" in before:
            raise ValueError("the measured command must be the first process from the shell")
        return command, capture, persisted, serial, before
    # Neither negative fixture supplies execute permission.
    checks = [("noexec", "old")]
    if check_renamed:
        checks.append(("renamed", "renamed.orbimg"))
    for label, path in checks:
        command("./" + path)
        command("echo $? > " + label)
        if persisted(label).strip() != b"1":
            raise ValueError("unprivileged source unexpectedly launched")
    if "native: " in serial.read_text(errors="replace"):
        raise ValueError("an executable ran before the permission grant")
    capture("refused")
    # Fixture setup only. This executable issues chmod(0700) and exit.
    # It never opens or stages the input and is identical in both runs.
    command("chmod 700 old" if chmod else "/pkg/fixture-mode.orbimg")
    command("echo $? > grant")
    if persisted("grant").strip() != b"0":
        raise ValueError("failed to set owner mode on the test file")
    before = serial.read_text(errors="replace")
    if chmod:
        if "native: " in before:
            raise ValueError("chmod must not launch a helper")
        capture("allowed")
    elif not re.search(r"^native: Linux ring3 pid=\d+ calls=2 exit=0 ", before, re.M):
        raise ValueError("missing mode-setting command")
    return command, capture, persisted, serial, before


def exercise(qmp, out, root, verifier, *, control, copy=None, require_compact_stack=False,
             embedded=False, file_command=None, reader_profile="baseline", first_command=False, chmod=False,
             command_fixed=False, command_image=False):
    command, capture, persisted, serial, before = authorize(
        qmp, out, root, verifier, check_renamed=not copy and file_command is None,
        first_command=first_command, chmod=chmod)

    def measured(before, **extra):
        log = serial.read_text(errors="replace")
        if not log.startswith(before) or log.count("UEFI entry reached") != 1:
            raise ValueError("source launch spans two boots")
        return metrics(log[len(before):], source=not control,
                       require_compact_stack=require_compact_stack, embedded=embedded,
                       reader_profile=reader_profile, **extra), log

    if file_command is not None:
        command("./old sample > answer")
        command("echo $? > status")
        if persisted("status").strip() != b"0" or persisted("answer") != file_command.output:
            raise ValueError("file command failed or output differs")
        persisted("sample", file_command.data)
        persisted("old", file_command.program)
        # Never print arbitrary binary data in the guest terminal.
        command("cat status" if file_command.output == file_command.data else "cat answer")
        capture(file_command.name)
        result, _ = measured(before, file_command=file_command)
    elif copy:
        program, data = copy
        command("./old sample clone > answer")
        command("echo $? > status")
        if persisted("status").strip() != b"0" or persisted("answer") != b"Copied\n":
            raise ValueError("unexpected copy output")
        persisted("clone", data)
        persisted("sample", data)
        persisted("old", program)
        command("cat answer")
        capture("copied")
        result, previous = measured(before, copy_bytes=len(program))
        command("./old answer clone")
        command("echo $? > collision")
        if persisted("collision").strip() != b"4":
            raise ValueError("copy overwrote a file or failed for the wrong reason")
        persisted("clone", data)
        persisted("sample", data)
        persisted("old", program)
        command("cat collision")
        capture("exclusive")
        refused, _ = measured(previous, copy_bytes=len(program), collision=True)
        if refused["entering_us"] <= result["entering_us"]:
            raise ValueError("collision launch precedes the tested copy")
        result.update(copied_bytes=len(data), collision_exit_code=refused["exit_code"])
    else:
        command(("./hello.orbimg" if control else "./old") + " orbita > answer")
        command("echo $? > status")
        if persisted("status").strip() != b"23" or persisted("answer") != OUTPUT:
            raise ValueError("wrong command output or return code")
        command("cat answer")
        capture("control" if control else "executed")
        persisted("old", FIXTURE.read_bytes())
        persisted("renamed.orbimg", FIXTURE.read_bytes())
        result, _ = measured(before)
    if chmod:
        granted = serial.read_text(errors="replace")
        command("chmod 600 old")
        command("echo $? > revoke")
        if persisted("revoke").strip() != b"0":
            raise ValueError("chmod 600 failed")
        command("./old orbita")
        command("echo $? > denied")
        if persisted("denied").strip() != b"1":
            raise ValueError("execute permission survived revocation")
        persisted("old", FIXTURE.read_bytes())
        check_permissions(before, granted, serial.read_text(errors="replace"))
        capture("revoked")
        result["owner_grant_revoked"] = True
    if first_command:
        from source_measure import command_root, measure
        result["first_command"] = True
        log = serial.read_text(errors="replace")
        measure(log, result)
        if command_fixed:
            command_root(log, True, not control, result, compact=True)
            if command_image:
                from source_measure import command_install
                command_install(log, True, not control, result)
    (out / "results.json").write_text(json.dumps(result, indent=2) + "\n")
    print("ORBITA_SOURCE_PLAN_PASS", json.dumps(result), flush=True)


if __name__ == "__main__":
    from gui_fixture import arguments, run
    parser = arguments(__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--control", action="store_true", help="run the matching v2 control")
    mode.add_argument("--copy", action="store_true", help="copy a binary home file using an unaligned static command")
    mode.add_argument("--chmod", action="store_true",
                      help="grant and revoke execute with the shell builtin, without a helper")
    parser.add_argument("--first-command", action="store_true",
                        help="boot with persisted owner permissions and run no prior shell command")
    parser.add_argument("--command-image", action="store_true",
                        help="also verify a single installation of all three image pages")
    parser.add_argument("--command-fixed", action="store_true",
                        help="require the first fixed command to use one split page table")
    parser.add_argument("--require-compact-stack", action="store_true", help="require the measured two-page reader")
    parser.add_argument("--embedded", action="store_true",
                        help="verify the reader-free package and, except in the control, require the built-in reader")
    reader_arguments(parser)
    args = parser.parse_args()
    if args.command_image:
        args.command_fixed = True
    if args.command_fixed and not args.first_command:
        parser.error("a compact root comparison needs the first command")
    if args.first_command and args.chmod:
        parser.error("a permission change cannot precede a first-command trial")
    if args.first_command and args.copy:
        parser.error("the copy trial checks permission denial before execution")
    if args.control and (args.require_compact_stack or args.reader_profile != "baseline"):
        parser.error("the v2 control has no reader")
    # The control sees the identical package disk, but must never execute a reader.
    inspect(args.pkg, embedded=args.embedded)
    with tempfile.TemporaryDirectory() as temp:
        copy, seed = None, "seed-source-cold" if args.first_command else "seed-compat-reject"
        if args.copy:
            tools = runpy.run_path(str(HERE / "build-source-plan.py"))
            copy = tools["copy_fixture"](temp)
            seed = "seed-source-copy=" + str(Path(temp).resolve())
        run(args, lambda *a: exercise(*a, control=args.control, copy=copy, first_command=args.first_command,
                                      chmod=args.chmod, command_fixed=args.command_fixed,
                                      command_image=args.command_image,
                                      require_compact_stack=args.require_compact_stack,
                                      reader_profile=args.reader_profile,
                                      embedded=args.embedded and not args.control), cpus=1, seed=seed)
