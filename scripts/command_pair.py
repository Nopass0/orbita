"""Compare command loading in four separate boots on one KVM runner."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
from statistics import median
import subprocess
import sys

# Outer and inner pairs use opposite order. No guest or package cache is reused.
BOOTS = (("first", "paged"), ("second", "eager"), ("third", "eager"), ("fourth", "paged"))
FIELDS = ("read_us", "finish_us", "acquire_us", "prepare_us", "run_ms", "elapsed_ms", "open_to_exit_us")
MODES = {"pages": ("eager", "paged"), "pipeline": ("serial", "pipelined")}


def count(d, key, *, positive=False):
    v = d.get(key)
    if type(v) is not int or not int(positive) <= v < 10**18:
        raise ValueError(f"invalid {key}")
    return v


def compare(root, case, comparison="pages"):
    """Use only complete reports from individual, successful guest probes."""
    control, candidate = MODES[comparison]
    samples = []
    identity = None
    pages = None
    for name, mode in BOOTS:
        directory = root / name
        rows = json.loads((directory / "results.json").read_text())
        version = (directory / f"{case}.txt").read_bytes()
        if not isinstance(rows, list) or len(rows) != 1 or not isinstance(rows[0], dict):
            raise ValueError("expected one native process")
        row = rows[0]
        if (row.get("case") != case or count(row, "status") or count(row, "enosys")
                or count(row, "stderr") or count(row, "stdout", positive=True) != len(version)):
            raise ValueError("unexpected command result")
        acq = row.get("acquisition")
        if not isinstance(acq, dict):
            raise ValueError("missing cold read")
        command = (count(row, "bytes", positive=True), count(acq, "cluster", positive=True), version)
        if identity is None:
            identity = command
        if command != identity:
            raise ValueError("command or package changed")
        sample = dict(boot=name, mode=candidate if mode == "paged" else control,
                      read_us=count(acq, "read_us", positive=True),
                      finish_us=count(acq, "finish_us"), acquire_us=count(acq, "total_us"),
                      prepare_us=count(row, "prepare_us", positive=True), run_ms=count(row, "run_ms"),
                      elapsed_ms=count(row, "elapsed_ms", positive=True),
                      open_to_exit_us=count(row, "open_to_exit_us", positive=True))
        if (sample["acquire_us"] != sample["read_us"] + sample["finish_us"]
                or sample["prepare_us"] // 1000 != count(row, "prepare_ms")
                or row["prepare_ms"] + row["run_ms"] > row["elapsed_ms"]
                or sample["open_to_exit_us"] < sample["acquire_us"] + (row["elapsed_ms"] - 1) * 1000):
            raise ValueError("inconsistent guest timing")
        if comparison == "pipeline" and mode == "paged":
            callbacks = count(acq, "callback_bytes", positive=True)
            if callbacks % 512 or callbacks >= command[0]:
                raise ValueError("invalid callback byte count")
            sample["callback_bytes"] = callbacks
        elif "callback_bytes" in acq:
            raise ValueError("unexpected I/O pipeline activity")
        if mode == "paged" or comparison == "pipeline":
            p = row.get("command_pages")
            if not isinstance(p, dict) or count(p, "images") != 1:
                raise ValueError("expected one large paged program")
            deferred = count(p, "deferred", positive=True)
            used = count(p, "populated", positive=True)
            if ((deferred | used) % 4096 or not (2 << 20) <= deferred <= row["bytes"]
                    or used > deferred or not 0 < count(p, "reads") + count(p, "fetches") <= used // 4096
                    or pages not in (None, deferred)):
                raise ValueError("inconsistent page counts")
            pages = deferred
            sample["command_pages"] = p
        elif "command_pages" in row:
            raise ValueError("unexpected page measurements on baseline")
        samples.append(sample)
    centers = {mode: {k: median(s[k] for s in samples if s["mode"] == mode)
                       for k in FIELDS} for mode in (control, candidate)}
    delta = {k: centers[candidate][k] - centers[control][k] for k in FIELDS}
    return dict(suite="command-version", comparison=comparison, case=case, bytes=identity[0],
                version_sha256=sha256(identity[2]).hexdigest(), boots=samples, medians=centers,
                **{f"{candidate}_minus_{control}": delta})


def digest(path):
    value = sha256()
    with path.open("rb") as f:
        while chunk := f.read(1 << 20):
            value.update(chunk)
    return value.hexdigest()


def run_boot(case, efi, disk, out):
    # The hosted runner can recreate /dev/kvm after the previous VM exits.
    # Use the same checked selection before every launch, never a TCG fallback.
    selected = subprocess.run(["bash", Path(__file__).with_name("qemu-ci-cpu.sh"), "kvm"],
                              check=True, stdout=subprocess.PIPE, text=True, timeout=30)
    if selected.stdout.strip() != "kvm":
        raise ValueError("cold command timing requires KVM for every boot")
    subprocess.run([sys.executable, "-B", Path(__file__).with_name("qemu-linux-commands.py"),
                    "--short-names", "--cases", case, "--cpu-accelerator", "kvm",
                    "--efi", efi, "--pkg", disk, "--out", out], check=True, timeout=720)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--case", choices=("yandex", "chromium"), required=True)
    parser.add_argument("--comparison", choices=MODES, default="pages")
    parser.add_argument("--control", "--eager", required=True, type=Path)
    parser.add_argument("--candidate", "--paged", required=True, type=Path)
    for key in ("pkg", "out"):
        parser.add_argument(f"--{key}", required=True, type=Path)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    inputs = {k: getattr(args, k) for k in ("control", "candidate", "pkg")}
    fingerprints = {k: digest(v) for k, v in inputs.items()}
    if fingerprints["control"] == fingerprints["candidate"]:
        raise ValueError("both guest builds are identical")
    for name, mode in BOOTS:
        run_boot(args.case, args.candidate if mode == "paged" else args.control,
                 args.pkg, args.out / name)
    if {k: digest(v) for k, v in inputs.items()} != fingerprints:
        raise ValueError("builds or disk changed during comparison")
    report = compare(args.out, args.case, args.comparison)
    report.update(accelerator="kvm", cpus=1, memory_mib=4096, sha256=fingerprints)
    (args.out / "summary.json").write_text(json.dumps(report, indent=2) + "\n")
    print("COMMAND_PAIR_JSON", json.dumps(report, sort_keys=True), flush=True)


if __name__ == "__main__":
    main()
