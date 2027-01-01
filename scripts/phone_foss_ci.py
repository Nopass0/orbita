"""Measure a pinned signed Telegram FOSS APK in fresh, offline x86-64 Phone boots."""
import argparse
import json
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile

import phone_apk_ci

ROOT = Path(__file__).resolve().parent
PROBE = runpy.run_path(str(ROOT / "qemu-apk-prologue.py"))
CASES = {
    "two": (2, ("--stream-launch", "--check-scan", "--check-input")),
    "four": (4, ("--stream-launch", "--check-parallel-hashes")),
    "providers": (3, ("--contract", "19", "--providers")),
}
STREAM = ("card", "digest", "linked", "providers-1", "reopened", "providers-2", "unlinked")
CONTRACT = ("ordinary", "providers")


def command(name, apk, raw):
    """Only the accelerator, standard guest tools and the pinned source can be used."""
    cpus, flags = CASES[name]
    script = "qemu-apk-contract.py" if name == "providers" else "qemu-apk-prologue.py"
    return [sys.executable, "-B", str(ROOT / script), "--cpu-accelerator", "kvm",
            "--pkg", "target/phone-pkg.img", "--cpus", str(cpus),
            "--out", str(raw), "--apk", str(apk), *flags]


def read_case(name, raw):
    """The command already validates the DEX trace. Check the measurement scope again."""
    contract = name == "providers"
    report = raw / ("contract.json" if contract else "stream.json")
    if report.is_symlink() or not report.is_file() or report.stat().st_size > 65536:
        raise ValueError("missing or invalid Phone result")
    data = json.loads(report.read_bytes())
    if (data["architecture"] != "x86_64" or data["file_sha256"] != PROBE["APK"][2]
            or data["activity"] is not False):
        raise ValueError("different Phone, input file, or Activity outcome")
    if contract:
        times = [data["ordinary_guest_open_ms"]]
    else:
        cpus = CASES[name][0]
        if (data["dex_files"] != 6 or data["apk_bytes"] != PROBE["APK"][1]
                or data["guest_scan"]["online_workers"] != cpus - 1):
            raise ValueError("mismatched APK scan")
        times = data["guest_open_ms"]
        if type(times) is not list or len(times) != 2:
            raise ValueError("need two launches from one registration")
    if any(type(x) is not int or not 0 <= x < 2**63 for x in times):
        raise ValueError("bad guest clock")
    return data


def save(raw, dest, names):
    """Export only named screenshots, excluding disk images, APK bytes and serial logs."""
    for frame in names:
        data = phone_apk_ci.png(raw / (frame + ".ppm"), 1_500_000)
        (dest / (frame + ".png")).write_bytes(data)


def run(out):
    out.mkdir(parents=True)
    with tempfile.TemporaryDirectory(prefix="orbita-phone-foss-") as folder:
        work = Path(folder)
        apk = work / "release.apk"
        PROBE["release"]["materialize"](PROBE["APK"], apk, None, True)
        expected = None
        for name, (cpus, _) in CASES.items():
            raw = work / name
            dest = out / name
            dest.mkdir()
            try:
                subprocess.run(command(name, apk, raw), check=True, timeout=900)
                data = read_case(name, raw)
                if name != "providers":
                    trace = tuple(data[k] for k in ("code_bytes", "calls", "steps", "attach_api"))
                    if expected is not None and trace != expected:
                        raise ValueError("parallel scan changed the executed path")
                    expected = trace
                save(raw, dest, CONTRACT if name == "providers" else STREAM)
            except (subprocess.SubprocessError, OSError, KeyError, ValueError):
                save(raw, dest, (s for s in ("failure", "timeout") if (raw / (s + ".ppm")).is_file()))
                raise
            report = {"cpus": cpus, "accelerator": "kvm", "network": False, "guest": data}
            (dest / "report.json").write_text(json.dumps(report, indent=2) + "\n")
            print(f"PHONE_FOSS_STAGE_PASS {name} cpus={cpus} activity=false", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--download", required=True, action="store_true", help="obtain the pinned upstream APK")
    parser.parse_args()
    run(Path("target/phone-foss"))
