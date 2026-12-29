#!/usr/bin/env python3
"""Compare heap and inline on one KVM host. The --efi argument selects the heap kernel."""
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
ORDERS = (POLICIES, POLICIES[::-1], POLICIES)
INTERVALS = ("enter_to_dispatch_us", "enter_to_entry_us", "enter_to_return_us",
             "enter_to_terminal_us", "enter_to_present_us", "reader_prepare_us",
             "install_us", "setup_us")


def schedule():
    """Keep each pair adjacent. Rotate the first tool between rounds."""
    for index, order in enumerate(ORDERS):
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
    result = SBASE["first_metrics"](log, case, True, profile, policy)
    raw = (out / "results.json").read_bytes()
    if raw != (json.dumps(result, indent=2) + "\n").encode():
        raise ValueError(f"{out.name}: live and final observations disagree")
    # Shared geometry and workload must be identical across all six boots.
    # first_metrics already checked both sets of policy-dependent counters.
    fixed = {k: v for k, v in result.items()
             if not k.endswith("_us") and k not in ("install_buffers", "buffer_profile")}
    result["enter_to_return_us"] = result["enter_to_dispatch_us"] + result["dispatch_to_return_us"]
    return fixed, dict(results_sha256=hashlib.sha256(raw).hexdigest(),
                       **{k: result[k] for k in INTERVALS})


def summarize(pairs):
    """Signed differences are within pairs, even when inline ran first."""
    if len(pairs) != len(ORDERS) or tuple(map(tuple, pairs)) != ORDERS:
        raise ValueError("incomplete or reordered trials")
    deltas = [{k: pair["inline"][k] - pair["heap"][k] for k in INTERVALS}
              for pair in pairs]
    medians = {policy: {k: median(pair[policy][k] for pair in pairs) for k in INTERVALS}
               for policy in POLICIES}
    return dict(pairs=[dict(**pair, inline_minus_heap=delta) for pair, delta in zip(pairs, deltas)],
                medians=medians, median_inline_minus_heap={k: median(d[k] for d in deltas) for k in INTERVALS})


def compare(args):
    if args.cpu_accelerator != "kvm":
        raise ValueError("paired timings require KVM")
    kernels = {"heap": args.efi, "inline": args.inline_efi}
    digests = {key: fingerprint(path) for key, path in kernels.items()}
    if digests["heap"] == digests["inline"]:
        raise ValueError("expected two distinct kernels")
    SBASE["DRIVER"]["inspect"](args.pkg, embedded=True)
    report = args.out / "buffer-pairs.json"
    if report.exists() or any(args.out.glob("first-*")):
        raise FileExistsError("refusing to mix first-use trials with previous results")
    pairs = {tool: [{} for _ in ORDERS] for tool in TOOLS}
    reference = {}
    with tempfile.TemporaryDirectory() as temp:
        cases = {}
        for tool in TOOLS:
            root = Path(temp).resolve() / tool
            root.mkdir()
            cases[tool] = SBASE["fixture"](args.archives, tool, root, first_command=True)
        for boot, (number, tool, policy) in enumerate(schedule(), 1):
            guest = copy(args)
            guest.efi = kernels[policy]
            guest.out = args.out / f"first-{tool}-{number}-{policy}"
            print(f"Boot {boot}: {guest.out.name}", flush=True)
            subprocess.run(["bash", HERE / "qemu-ci-cpu.sh", "kvm"], check=True)
            exercise = partial(SBASE["first"], case=cases[tool], command_image=True,
                               command_files=args.command_files, command_buffers=policy)
            # Only the immutable host files are shared. run creates a new
            # UEFI variable store, ESP, OrbitaFS volume and QEMU process.
            gui_fixture.run(guest, exercise, cpus=1,
                            seed="seed-source-sbase-cold=" + str(Path(temp).resolve() / tool))
            fixed, sample = verify(guest.out, cases[tool], args.command_files, policy)
            if reference.setdefault(tool, fixed) != fixed:
                raise ValueError(f"{guest.out.name}: changed command, output or memory layout")
            pairs[tool][number - 1][policy] = dict(
                boot=boot, path=guest.out.name + "/results.json", **sample)
    results = dict(accelerator="kvm", cpus=1, command_files=args.command_files, kernel_sha256=digests,
                   commands={tool: summarize(pairs[tool]) for tool in TOOLS})
    with report.open("x") as stream:
        json.dump(results, stream, indent=2)
        stream.write("\n")


if __name__ == "__main__":
    parser = gui_fixture.arguments(__doc__)
    parser.add_argument("--archives", type=Path, required=True)
    parser.add_argument("--inline-efi", type=Path, required=True)
    parser.add_argument("--command-files", choices=("eager", "demand"), required=True)
    compare(parser.parse_args())
