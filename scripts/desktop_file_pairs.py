"""Measure setup of fresh Linux and raw PE processes under both stack policies."""
import argparse
import hashlib
import json
from pathlib import Path
import re
from statistics import median
import subprocess
import sys

HERE = Path(__file__).resolve().parent
MODES = ("eager", "demand")
# Reverse order within each successive pair to distribute machine drift.
ORDERS = (MODES, MODES[::-1]) * 2
BASE = ["--raw-pe", "--win-paths", "--win-args", "tabs"]
PROBE = ["--win-module", "--win-find", "mixed", "--win-offsets", "--allocate",
         "--timestamps", "--win-info", "--win-resize", "--win-tree"]


def summary(records):
    """Fail closed if a cold boot, program, argument or memory check is missing."""
    expected = [(n, mode) for n, order in enumerate(ORDERS, 1) for mode in order]
    if [(n, mode) for n, mode, _ in records] != expected:
        raise ValueError("missing or reordered pair")
    challenges = set()
    for _, mode, result in records:
        if set(result) != {"Linux", "Windows"}:
            raise ValueError("expected both foreground processes")
        pe = result["Windows"]
        words = pe["sent_arguments"]
        if (pe["direct"] is not True or pe["source"] != "/pkg/winhome.exe"
                or pe["checked_arguments"] is not True or len(words) != 4
                or words[1:] != ["two words", "two\twords", ""]
                or not re.fullmatch("[a-f0-9]{16}", words[0]) or words[0] in challenges):
            raise ValueError("unverified PE path or repeated challenge")
        challenges.add(words[0])
        size = 32768 if mode == "demand" else 2 << 20
        for app in ("Linux", "Windows"):
            row = result[app]
            if (row["exit"] != 0 or row["faults"] != 0 or row["initial_bytes"] != size
                    or row["committed_bytes"] != size or not 0 <= row["install_us"] <= row["setup_us"]
                    or not row["setup_us"] or row["calls"] < 10
                    or row["calls"] != records[0][2][app]["calls"]):
                raise ValueError(f"inconsistent {mode} measurement for {app}")
    report = {}
    for app in ("Linux", "Windows"):
        report[app] = {}
        for field in ("setup_us", "install_us", "load_ms", "run_ms"):
            series = {mode: [r[app][field] for _, m, r in records if m == mode] for mode in MODES}
            diff = [b - a for a, b in zip(*series.values())]
            report[app][field] = dict(samples=series, median={k: median(v) for k, v in series.items()},
                                      demand_minus_eager=diff, median_difference=median(diff))
    return report


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def measure(args):
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    paths = {k: getattr(args, k).resolve() for k in (*MODES, "plain", "probe")}
    pins = {k: digest(v) for k, v in paths.items()}
    if len(set(pins.values())) != 4:
        raise ValueError("expected distinct kernels and command disks")
    (out / "inputs.json").write_text(json.dumps(pins, indent=2) + "\n")

    def boot(number, mode, probe=False):
        label = f"{number}-{mode}"
        dest = out / label
        disk = "probe" if probe else "plain"
        subprocess.run(["bash", HERE / "qemu-ci-cpu.sh", "kvm"], check=True)
        subprocess.run([sys.executable, "-B", HERE / "qemu-desktop-files.py",
                        "--efi", paths[mode], "--pkg", paths[disk], "--cpu-accelerator", "kvm",
                        "--out", dest, *BASE, *(PROBE + ["--reboot"] if probe else []),
                        "--stack-profile", mode if probe else "plain-" + mode],
                       check=True, timeout=350)
        if digest(paths[disk]) != pins[disk] or digest(paths[mode]) != pins[mode]:
            raise ValueError(f"input changed during {label}")
        return json.loads((dest / "desktop-files.json").read_text())

    rows = [(n, m, boot(n, m)) for n, order in enumerate(ORDERS, 1) for m in order]
    comparison = summary(rows)
    # Preserve the completed cold measurements independently. Never claim
    # a successful reboot or publish comparison.json before both readers.
    (out / "cold.json").write_text(json.dumps(comparison, indent=2) + "\n")
    for mode in MODES:
        if "LinuxReader" not in boot("growth", mode, probe=True):
            raise ValueError("missing independent reader after reboot")
    report = dict(accelerator="kvm", cpus=1, memory_mib=1536, orders=ORDERS,
                  pairs=comparison, hashes=pins)
    text = json.dumps(report, indent=2) + "\n"
    (out / "comparison.json").write_text(text)
    print(text)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in (*MODES, "plain", "probe", "out"):
        parser.add_argument("--" + flag, type=Path, required=True)
    measure(parser.parse_args())
