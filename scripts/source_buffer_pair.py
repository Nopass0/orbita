#!/usr/bin/env python3
"""Compare two cold console profiles on one KVM host. --efi selects the control."""
from copy import copy
from functools import partial
import hashlib
import json
from pathlib import Path
import runpy
from statistics import median
import subprocess
import tempfile

import gui_fixture


HERE = Path(__file__).resolve().parent
SBASE = runpy.run_path(str(HERE / "qemu-source-sbase.py"))
TOOLS = ("cat", "wc", "cksum")
POLICIES = ("heap", "inline")
LEAVES = ("split", "joined")
STACKS = ("stack32", "stack52")
LAYOUTS = ("baseline", "both")
STACK_USAGE = ("stack_initial_bytes", "stack_committed_bytes", "stack_faults")
ORDERS = (POLICIES, POLICIES[::-1], POLICIES)
INTERVALS = ("enter_to_dispatch_us", "enter_to_entry_us", "enter_to_return_us",
             "enter_to_terminal_us", "enter_to_present_us", "reader_prepare_us",
             "install_us", "setup_us")


def intervals(policies):
    if policies == LAYOUTS:
        return INTERVALS + ("reader_run_us", "dispatch_to_entry_us", "dispatch_to_return_us",
                            "dispatch_to_terminal_us", "terminal_to_present_us")
    if policies == STACKS:
        return INTERVALS + ("entry_to_return_us",) + STACK_USAGE
    return INTERVALS + (("reader_root_us", "reader_install_us") if policies == LEAVES else ())


def schedule(policies=POLICIES):
    """Keep each pair adjacent. Rotate the first tool between rounds."""
    for index, order in enumerate((policies, policies[::-1], policies)):
        for tool in TOOLS[index:] + TOOLS[:index]:
            for policy in order:
                yield index + 1, tool, policy


def fingerprint(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def verify(out, case, profile, policy):
    # Review the complete boot log after shutdown as well as the live
    # observation. A second boot or late panic invalidates the whole pair.
    log = (out / "serial.log").read_text(errors="replace")
    leaves = policy if policy in LEAVES else None
    stack = policy if policy in STACKS else None
    layout = policy if policy in LAYOUTS else None
    buffers = None if layout else "inline" if leaves or stack else policy
    result = SBASE["first_metrics"](log, case, True, profile, buffers, leaves, stack, layout or "both")
    raw = (out / "results.json").read_bytes()
    if raw != (json.dumps(result, indent=2) + "\n").encode():
        raise ValueError(f"{out.name}: live and final observations disagree")
    # Shared geometry and workload must be identical across all six boots.
    # first_metrics already checked both sets of policy-dependent counters.
    fixed = {k: v for k, v in result.items()
             if not k.endswith("_us") and k not in ("install_buffers", "buffer_profile")}
    if layout:
        # metrics already checked the exact presence, values and reader PID.
        fixed.pop("reader_profile")
        if layout == "both":
            for key in ("reader_root_tables", "reader_supervisor_pages_2m", "reader_sparse_rx_bytes"):
                fixed.pop(key)
    if leaves:
        fixed.pop("reader_leaves")
        fixed["command_buffers"] = result["install_buffers"]["command"]
    result["enter_to_return_us"] = result["enter_to_dispatch_us"] + result["dispatch_to_return_us"]
    if stack:
        # first_metrics has independently checked all pages and counts.
        # Preserve the reader's exact geometry across every launch.
        for field in ("stack_trial", *STACK_USAGE):
            fixed.pop(field)
        fixed["reader_buffers"] = result["install_buffers"]["reader"]
        result["entry_to_return_us"] = result["enter_to_return_us"] - result["enter_to_entry_us"]
    keys = intervals(LAYOUTS if layout else STACKS if stack else LEAVES if leaves else POLICIES)
    return fixed, dict(results_sha256=hashlib.sha256(raw).hexdigest(), **{k: result[k] for k in keys})


def summarize(pairs, policies=POLICIES):
    """Subtract the control within each pair, including the reversed round."""
    if (policies not in (POLICIES, LEAVES, STACKS, LAYOUTS)
            or tuple(map(tuple, pairs)) != (policies, policies[::-1], policies)):
        raise ValueError("incomplete or reordered trials")
    before, after = policies
    keys = intervals(policies)
    change = f"{after}_minus_{before}"
    deltas = [{k: pair[after][k] - pair[before][k] for k in keys} for pair in pairs]
    medians = {p: {k: median(pair[p][k] for pair in pairs) for k in keys} for p in policies}
    return {"pairs": [{**pair, change: delta} for pair, delta in zip(pairs, deltas, strict=True)],
            "medians": medians, f"median_{change}": {k: median(d[k] for d in deltas) for k in keys}}


def compare(args):
    if args.cpu_accelerator != "kvm":
        raise ValueError("paired timings require KVM")
    joined = getattr(args, "joined_efi", None)
    stack = getattr(args, "stack_efi", None)
    layout = getattr(args, "layout_efi", None)
    if sum(path is not None for path in (stack, joined, layout, args.inline_efi)) != 1:
        raise ValueError("expected exactly one candidate kernel")
    profile = None if layout and args.command_files == "standard" else args.command_files
    if profile not in ("eager", "demand") and not (layout and profile is None):
        raise ValueError("standard files require the layout pair")
    policies = LAYOUTS if layout else STACKS if stack else LEAVES if joined else POLICIES
    kernels = {policies[0]: args.efi, policies[1]: layout or stack or joined or args.inline_efi}
    digests = {key: fingerprint(path) for key, path in kernels.items()}
    if len(set(digests.values())) != 2:
        raise ValueError("expected two distinct kernels")
    SBASE["DRIVER"]["inspect"](args.pkg, embedded=True)
    name = "layout" if layout else "stack" if stack else "reader" if joined else "buffer"
    report = args.out / f"{name}-pairs.json"
    if any(args.out.glob("*-pairs.json")) or any(args.out.glob("first-*")):
        raise FileExistsError("refusing to mix first-use trials with previous results")
    pairs = {tool: [{} for _ in ORDERS] for tool in TOOLS}
    reference = {}
    with tempfile.TemporaryDirectory() as temp:
        cases = {}
        for tool in TOOLS:
            root = Path(temp).resolve() / tool
            root.mkdir()
            cases[tool] = SBASE["fixture"](args.archives, tool, root, first_command=True)
        for boot, (number, tool, policy) in enumerate(schedule(policies), 1):
            guest = copy(args)
            guest.efi = kernels[policy]
            guest.out = args.out / f"first-{tool}-{number}-{policy}"
            print(f"Boot {boot}: {guest.out.name}", flush=True)
            subprocess.run(["bash", HERE / "qemu-ci-cpu.sh", "kvm"], check=True)
            buffers = None if layout else "inline" if joined or stack else policy
            exercise = partial(SBASE["first"], case=cases[tool], command_image=True,
                               command_files=profile, command_buffers=buffers,
                               reader_profile=policy if layout else "both",
                               reader_leaves=policy if joined else None, stack_trial=policy if stack else None)
            # Only the immutable host files are shared. run creates a new
            # UEFI variable store, ESP, OrbitaFS volume and QEMU process.
            gui_fixture.run(guest, exercise, cpus=1,
                            seed="seed-source-sbase-cold=" + str(Path(temp).resolve() / tool))
            fixed, sample = verify(guest.out, cases[tool], profile, policy)
            if reference.setdefault(tool, fixed) != fixed:
                raise ValueError(f"{guest.out.name}: changed command, output or memory layout")
            pairs[tool][number - 1][policy] = dict(
                boot=boot, path=guest.out.name + "/results.json", **sample)
    results = dict(accelerator="kvm", cpus=1, command_files=args.command_files, kernel_sha256=digests,
                   commands={tool: summarize(pairs[tool], policies) for tool in TOOLS})
    if joined or stack:
        results["command_buffers"] = "inline"
    with report.open("x") as stream:
        json.dump(results, stream, indent=2)
        stream.write("\n")


if __name__ == "__main__":
    parser = gui_fixture.arguments(__doc__)
    parser.add_argument("--archives", type=Path, required=True)
    variant = parser.add_mutually_exclusive_group(required=True)
    variant.add_argument("--inline-efi", type=Path, help="compare heap with inline buffers")
    variant.add_argument("--joined-efi", type=Path, help="compare two inline reader installations")
    variant.add_argument("--stack-efi", type=Path, help="compare 32 and 52 KiB initial private stacks")
    variant.add_argument("--layout-efi", type=Path, help="compare baseline with both reader layout changes")
    parser.add_argument("--command-files", choices=("standard", "eager", "demand"), required=True)
    compare(parser.parse_args())
