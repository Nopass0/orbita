"""Measure immutable app pages in four separate boots on one KVM runner."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
from statistics import median
import subprocess
import sys

# Outer and inner pairs use opposite order. No guest or package cache is reused.
BOOTS = (("first", "paged"), ("second", "eager"), ("third", "eager"), ("fourth", "paged"))
FIELDS = ("read_us", "finish_us", "acquire_us", "prepare_us", "run_ms", "elapsed_ms")


def count(d, key, *, positive=False):
    v = d.get(key)
    if type(v) is not int or not int(positive) <= v < 10**18:
        raise ValueError(f"invalid {key}")
    return v


def compare(root, case):
    """Use only complete reports from individual, successful guest probes."""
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
        sample = dict(boot=name, mode=mode, read_us=count(acq, "read_us", positive=True),
                      finish_us=count(acq, "finish_us"), acquire_us=count(acq, "total_us"),
                      prepare_us=count(row, "prepare_us", positive=True), run_ms=count(row, "run_ms"),
                      elapsed_ms=count(row, "elapsed_ms", positive=True))
        if (sample["acquire_us"] != sample["read_us"] + sample["finish_us"]
                or sample["prepare_us"] // 1000 != count(row, "prepare_ms")
                or row["prepare_ms"] + row["run_ms"] > row["elapsed_ms"]):
            raise ValueError("inconsistent guest timing")
        if mode == "paged":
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
                       for k in FIELDS} for mode in ("eager", "paged")}
    return dict(suite="command-version", case=case, bytes=identity[0], version_sha256=sha256(identity[2]).hexdigest(),
                boots=samples, medians=centers, paged_minus_eager={
                    k: centers["paged"][k] - centers["eager"][k] for k in FIELDS})


def digest(path):
    value = sha256()
    with path.open("rb") as f:
        while chunk := f.read(1 << 20):
            value.update(chunk)
    return value.hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--case", choices=("yandex", "chromium"), required=True)
    for key in ("eager", "paged", "pkg", "out"):
        parser.add_argument(f"--{key}", required=True, type=Path)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    inputs = {k: getattr(args, k) for k in ("eager", "paged", "pkg")}
    fingerprints = {k: digest(v) for k, v in inputs.items()}
    if fingerprints["eager"] == fingerprints["paged"]:
        raise ValueError("both guest builds are identical")
    for name, mode in BOOTS:
        subprocess.run([sys.executable, "-B", Path(__file__).with_name("qemu-linux-commands.py"),
                        "--short-names", "--cases", args.case, "--cpu-accelerator", "kvm",
                        "--efi", inputs[mode], "--pkg", args.pkg, "--out", args.out / name],
                       check=True, timeout=720)
    if {k: digest(v) for k, v in inputs.items()} != fingerprints:
        raise ValueError("builds or disk changed during comparison")
    report = compare(args.out, args.case)
    report.update(accelerator="kvm", cpus=1, memory_mib=4096, sha256=fingerprints)
    (args.out / "summary.json").write_text(json.dumps(report, indent=2) + "\n")
    print("COMMAND_PAIR_JSON", json.dumps(report, sort_keys=True), flush=True)


if __name__ == "__main__":
    main()
