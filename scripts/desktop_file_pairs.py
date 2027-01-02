"""Measure setup of fresh Linux and raw PE processes under paired stack or image policies."""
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
IMAGES = ("baseline", "compact")
# Reverse order within each successive pair to distribute machine drift.
ORDERS = (MODES, MODES[::-1]) * 2
IMAGE_ORDERS = (IMAGES, IMAGES[::-1]) * 2
BASE = ["--raw-pe", "--win-paths", "--win-args", "tabs"]
PROBE = ["--win-module", "--win-find", "mixed", "--win-offsets", "--allocate",
         "--timestamps", "--win-info", "--win-resize", "--win-tree"]


def mapping(log, row, compact):
    """Check the installation of the sole Linux command on this boot."""
    markers = ("v2-root:", "v2-fixed:", "v2-image:")
    if any(log.count(tag) != int(compact) for tag in markers):
        raise ValueError("unexpected command mapping records")
    if not compact:
        return
    lines = log.splitlines()
    pid = row["pid"]
    root = f"v2-root: pid={pid} tables=3 supervisor_2m=8 fixed=1"
    if lines.count(root) != 1:
        raise ValueError("missing private command root")
    pos = lines.index(root)
    if (pos < 2 or pos + 3 >= len(lines) or not lines[pos - 1].startswith(f"v2-stack: pid={pid} ")
            or not lines[pos + 3].startswith(f"native: Linux ring3 pid={pid} ")):
        raise ValueError("wrong installation boundary")
    program = re.fullmatch(r"native: ORBIMG console bytes=[1-9]\d* regions=([1-9]\d*)", lines[pos - 2])
    table = re.fullmatch(rf"v2-fixed: pid={pid} tables=1 shadows=(0|[1-9]\d{{0,2}})", lines[pos + 1])
    image = re.fullmatch(rf"v2-image: pid={pid} regions=([1-9]\d*) pages=([1-9]\d*) image_flushes=1",
                         lines[pos + 2])
    if (not program or not table or not image or int(table[1]) > 512 or program[1] != image[1]
            or not 1 <= int(image[1]) <= int(image[2]) <= 512):
        raise ValueError("invalid single-table image")
    row.update(image_pages=int(image[2]), image_regions=int(image[1]), fixed_shadows=int(table[1]))


def summary(records, *, image=False, windows_first=False):
    """Fail closed if a cold boot, program, argument or memory check is missing."""
    if windows_first and not image:
        raise ValueError("fresh PE comparison requires both image policies")
    modes, orders = (IMAGES, IMAGE_ORDERS) if image else (MODES, ORDERS)
    expected = [(n, mode) for n, order in enumerate(orders, 1) for mode in order]
    if [(n, mode) for n, mode, _ in records] != expected:
        raise ValueError("missing or reordered pair")
    challenges = set()
    for _, mode, result in records:
        expected_keys = {"Linux", "Windows", "boots"} if windows_first else {"Linux", "Windows"}
        if set(result) != expected_keys:
            raise ValueError("expected both foreground processes")
        pe = result["Windows"]
        if windows_first:
            if (result["boots"] != 2 or pe.get("after_reboot") is not True
                    or result["Linux"].get("pid") != 1 or pe.get("pid") != 1
                    or "after_reboot" in result["Linux"]):
                raise ValueError("expected one first command on each of two boots")
        elif "after_reboot" in pe:
            raise ValueError("unexpected separate Windows boot")
        words = pe["sent_arguments"]
        if (pe["direct"] is not True or pe["source"] != "/pkg/winhome.exe"
                or pe["checked_arguments"] is not True or len(words) != 4
                or words[1:] != ["two words", "two\twords", ""]
                or not re.fullmatch("[a-f0-9]{16}", words[0]) or words[0] in challenges):
            raise ValueError("unverified PE path or repeated challenge")
        challenges.add(words[0])
        size = 2 << 20 if mode == "eager" else 32768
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
            series = {mode: [r[app][field] for _, m, r in records if m == mode] for mode in modes}
            diff = [b - a for a, b in zip(*series.values())]
            report[app][field] = dict(samples=series, median={k: median(v) for k, v in series.items()},
                                      median_difference=median(diff))
            report[app][field][f"{modes[1]}_minus_{modes[0]}"] = diff
    return report


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def measure(args):
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    image = bool(getattr(args, "compact", None))
    windows_first = getattr(args, "windows_first", False)
    if windows_first and not image:
        raise ValueError("--windows-first needs --baseline and --compact")
    modes, orders = (IMAGES, IMAGE_ORDERS) if image else (MODES, ORDERS)
    paths = {k: getattr(args, k).resolve() for k in (*modes, "plain", "probe")}
    pins = {k: digest(v) for k, v in paths.items()}
    if len(set(pins.values())) != 4:
        raise ValueError("expected distinct kernels and command disks")
    (out / "inputs.json").write_text(json.dumps(pins, indent=2) + "\n")

    mappings = {}
    def boot(number, mode, probe=False):
        label = f"{number}-{mode}"
        dest = out / label
        disk = "probe" if probe else "plain"
        stack = "demand" if image else mode
        extra = PROBE + ["--reboot"] if probe else (["--reboot"] if windows_first else [])
        subprocess.run(["bash", HERE / "qemu-ci-cpu.sh", "kvm"], check=True)
        subprocess.run([sys.executable, "-B", HERE / "qemu-desktop-files.py",
                        "--efi", paths[mode], "--pkg", paths[disk], "--cpu-accelerator", "kvm",
                        "--out", dest, *BASE, *extra,
                        "--stack-profile", stack if probe else "plain-" + stack],
                       check=True, timeout=350)
        if digest(paths[disk]) != pins[disk] or digest(paths[mode]) != pins[mode]:
            raise ValueError(f"input changed during {label}")
        result = json.loads((dest / "desktop-files.json").read_text())
        if image:
            mapping((dest / "serial.log").read_text(errors="replace"), result["Linux"], mode == "compact")
            if probe:
                mapping((dest / "reboot.log").read_text(errors="replace"), result["LinuxReader"], mode == "compact")
            elif windows_first:
                # After the disk changes hands a clean kernel sees only the PE.
                # The normal growth probe still ends with the Linux reader.
                reboot = (dest / "reboot.log").read_text(errors="replace")
                mapping(reboot, result["Windows"], False)
                if (reboot.count("native: Windows ring3 pid=1 ") != 1
                        or "native: Linux ring3" in reboot):
                    raise ValueError("expected Windows first on the second boot")
            if mode == "compact":
                mappings[label] = {
                    app: {key: result[app][key] for key in ("image_pages", "image_regions", "fixed_shadows")}
                    for app in ("Linux", "LinuxReader") if app in result
                }
        return result

    rows = [(n, m, boot(n, m)) for n, order in enumerate(orders, 1) for m in order]
    comparison = summary(rows, image=image, windows_first=windows_first)
    # Preserve the completed cold measurements independently. Never claim
    # a successful reboot or publish comparison.json before both readers.
    (out / "cold.json").write_text(json.dumps(comparison, indent=2) + "\n")
    for mode in modes:
        if "LinuxReader" not in boot("growth", mode, probe=True):
            raise ValueError("missing independent reader after reboot")
    report = dict(accelerator="kvm", cpus=1, memory_mib=1536, orders=orders,
                  pairs=comparison, hashes=pins)
    if image:
        report["compact_mappings"] = mappings
        if windows_first:
            report["windows_first"] = True
    text = json.dumps(report, indent=2) + "\n"
    (out / "comparison.json").write_text(text)
    print(text)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("plain", "probe", "out"):
        parser.add_argument("--" + flag, type=Path, required=True)
    for flag in (*MODES, *IMAGES):
        parser.add_argument("--" + flag, type=Path)
    parser.add_argument("--windows-first", action="store_true",
                        help="reboot before each plain PE, preserving the Linux-written input")
    args = parser.parse_args()
    if {name for name in (*MODES, *IMAGES) if getattr(args, name)} not in (set(MODES), set(IMAGES)):
        parser.error("compare --eager with --demand or --baseline with --compact")
    measure(args)
