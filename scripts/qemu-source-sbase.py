#!/usr/bin/env python3
"""Run an original static sbase x86-64 C utility directly from a disposable OrbitaFS home file."""
from pathlib import Path
import json
import re
import runpy
import struct
import tempfile

HERE = Path(__file__).resolve().parent
DRIVER = runpy.run_path(str(HERE / "qemu-source-plan.py"))
TOOLS = runpy.run_path(str(HERE / "build-compat-sbase.py"))
DATA = b"Orbita copy\n" + bytes(range(256)) * 20
# One Linux klibc mmap, three terminal probes, the file operations and exit.
# wc additionally allocates a stdio buffer and closes stdin.
EXPECTED = {
    "cat": (DATA, 10),
    "cksum": (b"1893513747 5132 sample\n", 11),
    "wc": (b"21 43 5132 sample\n", 15),
}


# A short, printable sample shared by all three direct terminal fixtures.
# The original permission and binary I/O trials retain their full input.
FIRST_DATA = b"Orbita copy\n"
FIRST_OUTPUT = {
    "cat": (FIRST_DATA, 1),
    "cksum": (b"2338217840 12 sample\n", 2),
    "wc": (b"1 2 12 sample\n", 3),
}


def fixture(archives, tool, root, *, first_command=False):
    """Compile trusted upstream sources on the host. The guest receives the raw command."""
    output, calls = EXPECTED[tool]
    sample = DATA
    if first_command:
        sample = FIRST_DATA
        output = FIRST_OUTPUT[tool][0]
    with tempfile.TemporaryDirectory() as build:
        path = TOOLS["build_linux"](archives, Path(build), tool)
        program = path.read_bytes()
    if (not 344 <= len(program) <= 1 << 20 or program[:7] != b"\x7fELF\x02\x01\x01"
            or struct.unpack_from("<HH", program, 16) != (2, 62)
            or struct.unpack_from("<Q", program, 32)[0] != 64
            or struct.unpack_from("<HHH", program, 52) != (64, 56, 5)):
        raise ValueError("expected a static x64 command with five program headers")
    rows = [struct.unpack_from("<II", program, 64 + 56 * i) for i in range(5)]
    if rows != [(1, 4), (1, 5), (1, 4), (1, 6), (0x6474e551, 6)]:
        raise ValueError("unexpected static utility mappings")
    for filename, data in (("old", program), ("sample", sample)):
        with (root / filename).open("xb") as f:
            f.write(data)
    return DRIVER["FileCommand"]("sbase-" + tool, program, sample, output, calls, 5, 4)


TIMING = runpy.run_path(str(HERE / "source_measure.py"))
STAMP = r"([1-9]\d{0,18})"
TERMINAL = re.compile(rf"terminal-result: begin_us={STAMP} ready_us={STAMP} status=0 commands=1 returned_us={STAMP}")
INPUT = re.compile(rf"terminal-input: poll_us={STAMP} enter_us={STAMP} frame_us={STAMP} begin_us={STAMP} "
                   rf"ready_us={STAMP} submitted_us={STAMP} sample=([1-3])")


def image_pages(raw):
    """Cross-check the page count against the pinned fixture's four LOADs."""
    extent = 0
    previous = None
    for i, rights in enumerate((4, 5, 4, 6)):
        tag, prot, offset, address, _, file_size, size, _ = struct.unpack_from("<II6Q", raw, 64 + 56 * i)
        lo, end = address // 4096, (address + size + 4095) // 4096
        if (tag != 1 or prot != rights or not 0 < size <= 2 << 20
                or not file_size <= size or offset + file_size > len(raw)
                or not 0x400000 // 4096 <= lo < end <= 0x600000 // 4096
                or previous is not None and lo < previous):
            raise ValueError("unexpected sbase region")
        previous = end
        extent += end - lo
    return extent


def first_metrics(log, case, command_image, command_files=None, command_buffers=None,
                  reader_leaves=None, stack_trial=None, reader_profile="both"):
    """Admit one boot, one typed command and one matching presentation."""
    if reader_profile not in ("baseline", "both") or (reader_profile == "baseline" and
            any(v is not None for v in (command_buffers, reader_leaves, stack_trial))):
        raise ValueError("invalid first-use reader profile")
    if log.count("UEFI entry reached") != 1 or case.data != FIRST_DATA:
        raise ValueError("missing clean boot or wrong terminal input")
    tool = case.name.removeprefix("sbase-")
    output, proof = FIRST_OUTPUT[tool]
    if (case.output, case.calls) != (output, EXPECTED[tool][1]):
        raise ValueError("inconsistent sbase expectation")
    result = DRIVER["metrics"](log, source=True, file_command=case, require_compact_stack=True,
                               embedded=True, reader_profile=reader_profile)
    lines = log.splitlines()

    def marker(prefix, pattern):
        if log.count(prefix) == 1:
            for idx, line in enumerate(lines):
                if line.startswith(prefix) and (match := pattern.fullmatch(line)):
                    return idx, tuple(map(int, match.groups()))
        raise ValueError("missing, repeated or malformed terminal marker")

    clock_at, (begin, returned) = marker("shell-clock:", TIMING["CLOCK"])
    result_at, (start, ready, end) = marker("terminal-result:", TERMINAL)
    shown_at, (poll, enter, frame, observed, done, submitted, sample) = marker("terminal-input:", INPUT)
    entries = [(idx, m) for idx, line in enumerate(lines) if (m := TIMING["ENTRY"].fullmatch(line))]
    if (len(entries) != 2 or entries[0][1].group(1, 2) != ("1", "true")
            or entries[1][1].group(1, 2) != ("2", "false")):
        raise ValueError("not the first reader and command")
    target = result["entering_us"]
    source = target - result["source_to_enter_us"]
    reader = int(entries[0][1][4])
    if (not entries[1][0] < clock_at < result_at < shown_at
            or (begin, returned, begin, ready, proof) != (start, end, observed, done, sample)
            or not poll <= enter <= frame <= begin <= source <= reader - result["reader_prepare_us"]
            or not reader <= target - result["command_prepare_us"] < target < returned <= ready <= submitted):
        raise ValueError("inconsistent source or terminal intervals")
    result.update(first_command=True, verified_stdout=True, single_frame=True,
                  keyboard_poll_us=enter - poll, enter_to_frame_us=frame - enter,
                  enter_to_dispatch_us=begin - enter, enter_to_entry_us=target - enter,
                  dispatch_to_entry_us=target - begin, dispatch_to_return_us=returned - begin,
                  dispatch_to_terminal_us=ready - begin, return_to_terminal_us=ready - returned,
                  enter_to_terminal_us=ready - enter, terminal_to_present_us=submitted - ready,
                  enter_to_present_us=submitted - enter, poll_to_present_us=submitted - poll)
    if stack_trial is not None and (stack_trial not in ("stack32", "stack52")
            or not command_image or command_files not in ("demand", "eager")
            or command_buffers != "inline" or reader_leaves is not None):
        raise ValueError("invalid command stack comparison")
    extent = stack_trial == "stack52"
    # The original 32 KiB groups grow once on both formatted outputs.
    # Reject a fallback to those groups when testing the 52 KiB suffix.
    growth = (0, 0) if extent or tool == "cat" else (32 << 10, 1)
    TIMING["command_stack"](log, "demand", True, result, demand_growth=growth, extent=extent)
    if stack_trial is not None:
        result["stack_trial"] = stack_trial
    TIMING["command_root"](log, True, True, result, compact=True)
    expected_pages = image_pages(case.program)
    if command_image:
        at, _ = marker("v2-image:", re.compile(
            rf"v2-image: pid=2 regions=4 pages={expected_pages} image_flushes=1"))
        if at == 0 or not lines[at - 1].startswith("v2-fixed: pid=2 ") or at >= clock_at:
            raise ValueError("misplaced command publication")
        result.update(image_regions=case.regions, image_pages=expected_pages, image_flushes=1)
    elif "v2-image:" in log:
        raise ValueError("unexpected command publication")
    TIMING["command_files"](log, command_files, True, result)
    TIMING["command_buffers"](log, command_buffers, True, result, result,
                              reader_leaves=reader_leaves, extent=extent)
    if command_files:
        # Exact sizes for the three pinned fixtures. No fixture grows brk.
        count = 2 if tool == "wc" else 1
        bit = int(command_files == "demand")
        before, usage = marker("v2-brk:", re.compile(
            r"v2-brk: pid=2 pages=0 bytes=([1-9][0-9]{0,8}) capacity=([1-9][0-9]{0,8}) split=([01])"))
        after, commits = marker("v2-commit:", re.compile(
            r"v2-commit: pid=2 batches=([1-9]) pages=([1-9][0-9]{0,3}) combined=([0-9])"))
        size, capacity, split = usage
        if (not before + 1 < after < clock_at or not lines[before + 1].startswith("v2-stack:")
                or not lines[after - 1].startswith("v2-files:")
                or not size == count * 16 <= capacity or split != bit
                or commits != (count, count * 16, count * bit)):
            raise ValueError("unexpected first command heap profile")
        result.update(ledger_bytes=size, ledger_capacity=capacity, split_brk=bool(split),
                      commit_batches=count, commit_pages=16 * count, combined_commits=count * bit)
    elif "v2-brk:" in log or "v2-commit:" in log:
        raise ValueError("unexpected heap profile")
    return result


def first(qmp, out, root, verifier, *, case, command_image, command_files, command_buffers,
          reader_leaves=None, stack_trial=None, reader_profile="both"):
    """No chmod, helper or output redirection precedes the first command."""
    command, capture, persisted, serial, before = DRIVER["authorize"](
        qmp, out, root, verifier, check_renamed=False, first_command=True)
    command("./old sample")
    capture(case.name)
    log = serial.read_text(errors="replace")
    if not log.startswith(before):
        raise ValueError("terminal boot changed")
    result = first_metrics(log, case, command_image, command_files, command_buffers,
                           reader_leaves, stack_trial, reader_profile)
    persisted("sample", case.data)
    persisted("old", case.program)
    with (out / "results.json").open("x") as report:
        json.dump(result, report, indent=2)
        report.write("\n")
    print("ORBITA_SBASE_FIRST_PASS", json.dumps(result), flush=True)


if __name__ == "__main__":
    from gui_fixture import arguments, run
    parser = arguments(__doc__)
    parser.add_argument("--archives", type=Path, required=True, help="local pinned sbase and Debian klibc archives")
    parser.add_argument("--sbase", choices=tuple(EXPECTED), default="cksum")
    parser.add_argument("--embedded", action="store_true", help="use the built-in reader and mode-only fixture")
    parser.add_argument("--first-command", action="store_true",
                        help="measure a first interactive command including its verified terminal frame")
    parser.add_argument("--command-image", action="store_true",
                        help="require publication in one step with final access rights")
    parser.add_argument("--command-files", choices=("eager", "demand"),
                        help="verify private file mount and state after reading a home file")
    parser.add_argument("--command-buffers", choices=("heap", "inline"))
    parser.add_argument("--reader-leaves", choices=("split", "joined"))
    DRIVER["reader_arguments"](parser)
    args = parser.parse_args()
    if args.first_command and (not args.embedded or args.reader_profile != "both"):
        parser.error("--first-command requires --embedded --reader-profile both")
    if args.command_image and not args.first_command:
        parser.error("--command-image requires --first-command")
    if args.command_files and not args.first_command:
        parser.error("--command-files requires --first-command")
    if args.command_buffers and not args.command_image:
        parser.error("--command-buffers requires --command-image")
    if args.reader_leaves and args.command_buffers != "inline":
        parser.error("--reader-leaves requires --command-buffers inline")
    DRIVER["inspect"](args.pkg, embedded=args.embedded)
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp).resolve()
        case = fixture(args.archives, args.sbase, root, first_command=args.first_command)
        if args.first_command:
            run(args, lambda *a: first(*a, case=case, command_image=args.command_image,
                                       command_files=args.command_files, command_buffers=args.command_buffers,
                                       reader_leaves=args.reader_leaves),
                cpus=1, seed="seed-source-sbase-cold=" + str(root))
        else:
            run(args, lambda *a: DRIVER["exercise"](*a, control=False, require_compact_stack=True,
                                                   reader_profile=args.reader_profile,
                                                   embedded=args.embedded, file_command=case),
                cpus=1, seed="seed-source-copy=" + str(root))
