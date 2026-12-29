#!/usr/bin/env python3
"""Collect comparable cold console intervals from verified source-plan boots."""
from pathlib import Path
import argparse
import json
import re
import statistics


CLOCK = re.compile(r"shell-clock: direct begin_us=([1-9]\d{0,18}) returned_us=([1-9]\d{0,18})")
ENTRY = re.compile(r"native: console entry pid=([1-9]\d*) reader=(true|false)"
                   r" prepare_us=(\d{1,19}) entering_us=([1-9]\d{0,18})")
STACK = re.compile(r"v2-stack: pid=([1-9]\d{0,9}) initial_bytes=([1-9]\d{0,6}) "
                   r"committed_bytes=([1-9]\d{0,6}) faults=(0|[1-9]\d{0,9}) "
                   r"install_us=(0|[1-9]\d{0,18}) setup_us=(0|[1-9]\d{0,18})")


def command_stack(log, profile, source, trial):
    """Validate the actual target stack separately from the two-page reader.

    The four-syscall test command has no deep stack accesses. A missing
    marker or extra growth would make this comparison ambiguous.
    """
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
    size = 32 << 10 if profile == "demand" else 2 << 20
    if (pid != (2 if source else 1) or (initial, committed, faults) != (size, size, 0)
            or not install <= setup <= trial["dispatch_to_entry_us"]):
        raise ValueError("unexpected target stack, PID or cost")
    trial.update(stack_initial_bytes=initial, stack_committed_bytes=committed,
                 stack_faults=faults, install_us=install, setup_us=setup)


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


def compare(paths, reader_profile="baseline", *, first_command=False, stack_profile=None):
    """Require four independently booted trials in a fixed order."""
    if len(paths) != 4 or len({p.resolve() for p in paths}) != 4:
        raise ValueError("need four different boot directories")
    if reader_profile not in ("baseline", "root", "high", "both"):
        raise ValueError("unknown reader profile")
    if stack_profile is not None and not first_command:
        raise ValueError("a stack comparison requires a true first command")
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
    args = parser.parse_args()
    table = compare(args.boots, args.reader_profile, first_command=args.first_command,
                    stack_profile=args.command_stack)
    table.update(accelerator=args.accelerator, cpus=1)
    with args.output.open("x") as dest:
        json.dump(table, dest, indent=2)
        dest.write("\n")
    print(json.dumps(table["median_dispatch_to_entry_us"]))
