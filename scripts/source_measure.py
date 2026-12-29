#!/usr/bin/env python3
"""Collect comparable cold console intervals from verified source-plan boots."""
from pathlib import Path
import argparse
import json
import re
import statistics


CLOCK = re.compile(r"shell-clock: direct begin_us=([1-9]\d{0,18}) returned_us=([1-9]\d{0,18})")
TERMINAL = re.compile(r"terminal-result: begin_us=([1-9]\d{0,18}) ready_us=([1-9]\d{0,18})"
                      r" status=23 commands=1 returned_us=([1-9]\d{0,18})")
ENTRY = re.compile(r"native: console entry pid=([1-9]\d*) reader=(true|false)"
                   r" prepare_us=(\d{1,19}) entering_us=([1-9]\d{0,18})")
STACK = re.compile(r"v2-stack: pid=([1-9]\d{0,9}) initial_bytes=([1-9]\d{0,6}) "
                   r"committed_bytes=([1-9]\d{0,6}) faults=(0|[1-9]\d{0,9}) "
                   r"install_us=(0|[1-9]\d{0,18}) setup_us=(0|[1-9]\d{0,18})")


def command_stack(log, profile, source, trial, *, demand_growth=(0, 0), extent=False):
    """Validate the actual target stack separately from the two-page reader.

    The four-syscall control never grows its stack. Real commands may
    supply an exact (additional bytes, faults) pair for the demand profile.
    """
    if extent and (not source or profile != "demand" or demand_growth != (0, 0)):
        raise ValueError("wrong extent workload")
    if profile is None:
        if "v2-stack:" in log:
            raise ValueError("unexpected stack profile")
        return
    if profile not in ("eager", "demand") or log.count("v2-stack:") != 1:
        raise ValueError("need one command stack measurement")
    lines = log.splitlines()
    marks = [i for i, line in enumerate(lines) if line.startswith("v2-stack:")]
    ends = [i for i, line in enumerate(lines) if line.startswith("shell-clock:")]
    if len(marks) != 1 or len(ends) != 1 or marks[0] >= ends[0]:
        raise ValueError("stack marker outside the first command")
    record = STACK.fullmatch(lines[marks[0]])
    if not record:
        raise ValueError("malformed command stack measurement")
    pid, initial, committed, faults, install, setup = map(int, record.groups())
    size = (52 if extent else 32) << 10 if profile == "demand" else 2 << 20
    growth, count = demand_growth if profile == "demand" else (0, 0)
    if (pid != (2 if source else 1) or (initial, committed, faults) != (size, size + growth, count)
            or not install <= setup <= trial["dispatch_to_entry_us"]):
        raise ValueError("unexpected target stack, PID or cost")
    trial.update(stack_initial_bytes=initial, stack_committed_bytes=committed,
                 stack_faults=faults, install_us=install, setup_us=setup)


def command_root(log, requested, source, trial, *, compact=False):
    """Accept only the target's root after stack accounting and before shell return."""
    if compact and not requested:
        raise ValueError("a compact fixed mapping requires the private client root")
    if not compact and "v2-fixed:" in log:
        raise ValueError("unexpected single-table command mapping")
    if not requested:
        if "v2-root:" in log:
            raise ValueError("unexpected command root")
        return
    pid = 2 if source else 1
    expected = f"v2-root: pid={pid} tables=3 supervisor_2m=8 fixed=1"
    lines = log.splitlines()
    if log.count("v2-root:") != 1 or lines.count(expected) != 1:
        raise ValueError("missing or wrong command root")
    pos = lines.index(expected)
    if (pos < 1 or not lines[pos - 1].startswith(f"v2-stack: pid={pid} ")
            or not any(line.startswith("shell-clock:") for line in lines[pos + 1:])):
        raise ValueError("misplaced command root")
    if compact:
        marker = re.fullmatch(rf"v2-fixed: pid={pid} tables=1 shadows=(0|[1-9]\d{{0,2}})", lines[pos + 1])
        if log.count("v2-fixed:") != 1 or not marker or int(marker[1]) > 512:
            raise ValueError("missing or inconsistent single-table command mapping")
        trial.update(fixed_tables=1, fixed_shadows=int(marker[1]))
    trial.update(command_root_tables=3, supervisor_large_pages=8, fixed_image=True)


def command_install(log, requested, source, trial):
    """The small stdout test and its control each have three one-page regions."""
    if not requested:
        if "v2-image:" in log:
            raise ValueError("unexpected batched image")
        return
    lines = log.splitlines()
    pid = 2 if source else 1
    expected = f"v2-image: pid={pid} regions=3 pages=3 image_flushes=1"
    if (trial.get("fixed_tables") != 1 or log.count("v2-image:") != 1
            or lines.count(expected) != 1):
        raise ValueError("missing or inconsistent batched image")
    pos = lines.index(expected)
    if not pos or not lines[pos - 1].startswith(f"v2-fixed: pid={pid} "):
        raise ValueError("image outside the private mapping")
    trial.update(image_regions=3, image_pages=3, image_flushes=1)


def command_buffers(log, profile, source, trial, reader, *, reader_leaves=None, extent=False):
    """Verify the observed scratch allocations against the actual mapped extents."""
    count = log.count("v2-buffers:")
    if (log.count("source-leaves:") != int(reader_leaves is not None)
            or reader_leaves is not None and (not source or profile != "inline"
                                              or reader_leaves not in ("split", "joined"))):
        raise ValueError("unexpected or missing reader installation measurement")
    if profile is None:
        if count:
            raise ValueError("unexpected scratch profile")
        return
    if extent and (not source or profile != "inline" or reader_leaves is not None):
        raise ValueError("wrong extent buffer profile")
    if (profile not in ("heap", "inline") or count != 1 + int(source)
            or trial.get("fixed_tables") != 1 or trial.get("stack_initial_bytes") != (53248 if extent else 32768)
            or not 1 <= trial.get("image_regions", 0) <= 512
            or not 0 <= trial.get("fixed_shadows", -1) <= 512):
        raise ValueError("missing scratch records or different mappings")
    lines = log.splitlines()
    entries = [(i, hit) for i, line in enumerate(lines) if (hit := ENTRY.fullmatch(line))]
    clocks = [i for i, line in enumerate(lines) if CLOCK.fullmatch(line)]
    if len(entries) != count or len(clocks) != 1:
        raise ValueError("ambiguous scratch record owner")
    observed = {}
    for pid, (i, hit) in enumerate(entries, 1):
        reading = source and pid == 1
        if hit.group(1, 2) != (str(pid), str(reading).lower()) or i + 1 >= clocks[0]:
            raise ValueError("scratch record outside the measured installation")
        if reading:
            if (reader.get("reader_stack_bytes"), reader.get("reader_sparse_rx_bytes")) != (8192, 4096):
                raise ValueError("unexpected reader mappings")
            # The first page needs three ancestors. The stack shares two.
            batches = (3 + reader["reader_sparse_rx_bytes"] // 4096, 1 + reader["reader_stack_bytes"] // 4096)
            if reader_leaves:
                if i + 2 >= entries[1][0]:
                    raise ValueError("misplaced reader installation")
                row = re.fullmatch(r"source-leaves: pid=1 joined=([01]) root_us=(0|[1-9][0-9]{0,18}) "
                                   r"install_us=(0|[1-9][0-9]{0,18})", lines[i + 2])
                if not row:
                    raise ValueError("malformed reader installation")
                joined, root_us, install_us = map(int, row.groups())
                if joined != int(reader_leaves == "joined") or root_us + install_us > int(hit[3]):
                    raise ValueError("inconsistent reader installation")
                if joined:
                    batches = (sum(batches),)
                trial.update(reader_leaves=reader_leaves, reader_root_us=root_us, reader_install_us=install_us)
            spans = 0
        else:
            # Only one of the first batch is a table. Firmware holes also
            # occupy a slot. The fresh sparse stack needs three tables.
            batches = (1 + trial["fixed_shadows"], 3 + trial["stack_initial_bytes"] // 4096)
            spans = trial["image_regions"]
        small = (sum(n <= 16 for n in batches) + int(0 < spans <= 8)) if profile == "inline" else 0
        expected = dict(frames=sum(batches), tables=4, spans=spans, inline=small,
                        heap=len(batches) + int(bool(spans)) - small)
        value = r"(0|[1-9][0-9]{0,4})"
        fields = " ".join(f"{key}={value}" for key in expected)
        log_entry = re.fullmatch(f"v2-buffers: pid={pid} {fields}", lines[i + 1])
        if not log_entry:
            raise ValueError("missing or malformed scratch storage record")
        actual = dict(zip(expected, map(int, log_entry.groups())))
        if actual != expected:
            raise ValueError("scratch storage or size mismatch")
        observed["reader" if reading else "command"] = actual
    trial.update(buffer_profile=profile, install_buffers=observed)


def command_files(log, profile, source, trial):
    """Validate both the launch decision and the state left by stdout-only code."""
    if profile is None:
        if "v2-files:" in log:
            raise ValueError("unexpected private file timing")
        return
    if profile not in ("eager", "demand") or "install_us" not in trial:
        raise ValueError("private file timing requires the command stack profile")
    lines = log.splitlines()
    marks = [i for i, line in enumerate(lines) if line.startswith("v2-files:")]
    clocks = [i for i, line in enumerate(lines) if CLOCK.fullmatch(line)]
    if (log.count("v2-files:") != 1 or len(marks) != 1 or len(clocks) != 1
            or not 0 < marks[0] < clocks[0]):
        raise ValueError("missing or misplaced private file timing")
    pid = 2 if source else 1
    expected = ("image" if "image_pages" in trial else "fixed" if "fixed_tables" in trial
                else "root" if "command_root_tables" in trial else "stack")
    if not lines[marks[0] - 1].startswith(f"v2-{expected}: pid={pid} "):
        raise ValueError("file timing does not follow the command mapping")
    hit = re.fullmatch(
        rf"v2-files: pid={pid} leader_us=(0|[1-9][0-9]{{0,9}}) mount_us=(0|[1-9][0-9]{{0,9}}) "
        r"deferred=([01]) pending=([01])", lines[marks[0]])
    if not hit:
        raise ValueError("malformed private file timing")
    leader, mount, deferred, pending = map(int, hit.groups())
    target = int(profile == "demand")
    if (deferred, pending) != (target, target) or leader + mount + trial["install_us"] > trial["setup_us"]:
        raise ValueError("private file profile or cost mismatch")
    trial.update(linux_leader_us=leader, private_mount_us=mount,
                 private_deferred=bool(deferred), private_pending=bool(pending))


def measure(log, result):
    """Start after path resolution, before reading the selected file version."""
    if log.count("UEFI entry reached") != 1 or "PANIC:" in log or "Exception Type" in log:
        raise ValueError("not a single successful boot")
    source = result["kind"] == "source"
    if not source and result["kind"] != "ORBIMG":
        raise ValueError("wrong image type")
    if result.get("exit_code") != 23 or result.get("stdout_bytes") != 23:
        raise ValueError("unexpected command outcome")
    entries = []
    first = result.get("first_command", False)
    if type(first) is not bool:
        raise ValueError("invalid first-command flag")
    dispatches = 0
    last = 0
    candidate = None
    for line in log.splitlines():
        if line.startswith("native: console entry"):
            hit = ENTRY.fullmatch(line)
            if not hit:
                raise ValueError("invalid entry record")
            entries.append((int(hit[1]), hit[2] == "true", int(hit[3]), int(hit[4])))
            continue
        if not line.startswith("shell-clock:"):
            continue
        marker = CLOCK.fullmatch(line)
        if not marker:
            raise ValueError("invalid time record")
        dispatches += 1
        begin, returned = map(int, marker.groups())
        if not last <= begin <= returned:
            raise ValueError("overlapping dispatches")
        last = returned
        prev = begin
        for _, _, prepare, enter in entries:
            if not prev <= enter - prepare <= enter <= returned:
                raise ValueError("entry outside its dispatch")
            prev = enter
        if any(enter == result["entering_us"] for _, _, _, enter in entries):
            if candidate is not None or [e[1] for e in entries] != ([True, False] if source else [False]):
                raise ValueError("duplicate or wrong process sequence")
            if first and (dispatches != 1 or [e[0] for e in entries] != ([1, 2] if source else [1])):
                raise ValueError("earlier process or command on the first-command path")
            pid, _, setup, enter = entries[-1]
            if enter != result["entering_us"] or setup != result["command_prepare_us"]:
                raise ValueError("wrong command time")
            if source:
                reader, _, prep, reader_entry = entries[0]
                if (pid == reader or prep != result["reader_prepare_us"]
                        or not begin <= enter - result["source_to_enter_us"] <= reader_entry - prep):
                    raise ValueError("reader outside command")
            if begin == enter:
                raise ValueError("zero sample")
            candidate = dict(kind=result["kind"], dispatch_to_entry_us=enter - begin,
                             dispatch_to_return_us=returned - begin, command_prepare_us=setup)
        entries = []
    if entries or candidate is None:
        raise ValueError("missing dispatch time")
    return candidate


def terminal_timing(log, requested, trial):
    """Match a single completed line to the direct dispatch. No raster or input time."""
    if not requested:
        if "terminal-result:" in log:
            raise ValueError("unexpected terminal timing")
        return
    if log.count("terminal-result:") != 1 or log.count("shell-clock:") != 1:
        raise ValueError("expected exactly one dispatch and one terminal result")
    lines = log.splitlines()
    clocks = [(i, hit) for i, line in enumerate(lines) if (hit := CLOCK.fullmatch(line))]
    results = [(i, hit) for i, line in enumerate(lines) if (hit := TERMINAL.fullmatch(line))]
    if not clocks or not results or clocks[0][0] >= results[0][0]:
        raise ValueError("missing, malformed or misplaced terminal result")
    begin, returned = map(int, clocks[0][1].groups())
    start, ready, end = map(int, results[0][1].groups())
    if ((start, end) != (begin, returned) or ready < returned
            or returned - begin != trial["dispatch_to_return_us"]):
        raise ValueError("terminal result outside the measured dispatch")
    trial.update(dispatch_to_terminal_us=ready - begin, return_to_terminal_us=ready - returned)


def compare(paths, reader_profile="baseline", *, first_command=False, stack_profile=None, terminal_return=False,
            direct_root=False, compact=False, image=False, files=None, buffers=None):
    """Require four independently booted trials in a fixed order."""
    if len(paths) != 4 or len({p.resolve() for p in paths}) != 4:
        raise ValueError("need four different boot directories")
    if reader_profile not in ("baseline", "root", "high", "both"):
        raise ValueError("unknown reader profile")
    if direct_root and stack_profile is None:
        raise ValueError("command root comparison requires a stack profile")
    if (stack_profile is not None or terminal_return) and not first_command:
        raise ValueError("stack and terminal comparisons require a true first command")
    trials = []
    for p, kind in zip(paths, ("ORBIMG", "source", "source", "ORBIMG")):
        result = json.loads((p / "results.json").read_text())
        if result.get("first_command", False) is not first_command:
            raise ValueError("wrong first-command profile")
        if result["kind"] != kind:
            raise ValueError("unexpected comparison order")
        if ((kind == "source" and result.get("reader_profile", "baseline") != reader_profile)
                or (kind == "ORBIMG" and "reader_profile" in result)):
            raise ValueError("reader mode does not match the comparison")
        log = (p / "serial.log").read_text(errors="replace")
        trial = measure(log, result)
        command_stack(log, stack_profile, kind == "source", trial)
        command_root(log, direct_root, kind == "source", trial, compact=compact)
        command_install(log, image, kind == "source", trial)
        command_files(log, files, kind == "source", trial)
        command_buffers(log, buffers, kind == "source", trial, result)
        terminal_timing(log, terminal_return, trial)
        trials.append(trial)
    medians = {kind: statistics.median(t["dispatch_to_entry_us"] for t in trials if t["kind"] == kind)
               for kind in ("ORBIMG", "source")}
    table = dict(trials=trials, median_dispatch_to_entry_us=medians, reader_profile=reader_profile)
    table["median_dispatch_to_return_us"] = {
        kind: statistics.median(t["dispatch_to_return_us"] for t in trials if t["kind"] == kind)
        for kind in medians
    }
    if stack_profile is not None:
        table["command_stack"] = stack_profile
    if direct_root:
        table["command_root"] = "direct"
    if compact:
        table["command_fixed"] = "single"
    if image:
        table["command_image"] = "batch"
    if buffers is not None:
        table["command_buffers"] = buffers
    if files is not None:
        table["command_files"] = files
        table["median_private_mount_us"] = {
            kind: statistics.median(t["private_mount_us"] for t in trials if t["kind"] == kind)
            for kind in medians
        }
    if terminal_return:
        table["median_dispatch_to_terminal_us"] = {
            kind: statistics.median(t["dispatch_to_terminal_us"] for t in trials if t["kind"] == kind)
            for kind in medians
        }
    if first_command:
        table["first_command"] = True
    return table


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("boots", nargs=4, type=Path)
    parser.add_argument("--accelerator", choices=["tcg", "kvm"], required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--reader-profile", choices=("baseline", "root", "high", "both"), default="baseline")
    parser.add_argument("--first-command", action="store_true")
    parser.add_argument("--command-stack", choices=("eager", "demand"))
    parser.add_argument("--command-root", action="store_true")
    parser.add_argument("--command-fixed", action="store_true")
    parser.add_argument("--command-image", action="store_true")
    parser.add_argument("--command-files", choices=("eager", "demand"))
    parser.add_argument("--command-buffers", choices=("heap", "inline"))
    parser.add_argument("--terminal-return", action="store_true")
    args = parser.parse_args()
    table = compare(args.boots, args.reader_profile, first_command=args.first_command,
                    stack_profile=args.command_stack, terminal_return=args.terminal_return,
                    direct_root=args.command_root or args.command_fixed or args.command_image,
                    compact=args.command_fixed or args.command_image, image=args.command_image,
                    files=args.command_files, buffers=args.command_buffers)
    table.update(accelerator=args.accelerator, cpus=1)
    with args.output.open("x") as dest:
        json.dump(table, dest, indent=2)
        dest.write("\n")
    print(json.dumps(table["median_dispatch_to_entry_us"]))
