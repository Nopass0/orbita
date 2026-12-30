#!/usr/bin/env python3
"""Run the offline Phone scenarios on one build. Export only verified counters and PNGs."""
import argparse
import hashlib
from io import BytesIO
import json
import os
from pathlib import Path
import runpy
import signal
import subprocess
import sys
import tempfile

from PIL import Image

import apk_phone_trace as trace
import gui_fixture

HERE = Path(__file__).resolve().parent
DEVICES = runpy.run_path(str(HERE / "qemu-apk-devices.py"))
COUNTERS = {
    "pocket": ("--pocket", "Pocket.apk", "780e36fb451aab09aa0eaac88ba39f6a011e81fed7b1ca577a33d6e715cb52b7"),
    "selfapk": ("--self-apk", "SelfApk.apk", "422c00469ffb41b0c3a5e6b35009824c849c5d7dbc9c6145cc3988c8d5c865c8"),
}
WINDOWS = runpy.run_path(str(HERE / "qemu-apk-window.py"))
FRAGMENTS = runpy.run_path(str(HERE / "qemu-apk-fragment.py"))
CASES = ("members", *COUNTERS, "classpath", "typenames", "sessionowner", "palette", "frame", "shade", "fragment", "args", "choice", "caption", "fields", "toolbar", "bootslots", "apkpaths", "opentext", "folio", "leaf", "panels", "byline", "voyage", "margin", "timepiece", "epoch", "origin")
TARGETS = ("x86_64", "arm64")
# Leave room for thirty-one small JSON reports and archive headers below 24 MB.
PNG_BUDGET = 23_000_000
PUBLIC_COUNTERS = frozenset({"boots", "code_bytes", "events", "calls", "steps"})


def scenario(name):
    if name in COUNTERS:
        flag, filename, digest = COUNTERS[name]
        apk = DEVICES["pin"]["FIXTURES"] / name / filename
        args = ["qemu-apk-devices.py", flag, "--offline"]
        frames = ("initial", "counter-1", "restored", "counter-2")
        sequence = None
    else:
        if name in FRAGMENTS["DIGESTS"]:
            args = ["qemu-apk-fragment.py", "--app", name]
            apk, _, _ = FRAGMENTS["inputs"](name)
            digest, steps = FRAGMENTS["DIGESTS"][name], FRAGMENTS["steps"](name)
        elif name in WINDOWS["DIGESTS"]:
            args = ["qemu-apk-window.py", "--app", name]
            apk, _, _ = WINDOWS["inputs"](name)
            digest, steps = WINDOWS["DIGESTS"][name], WINDOWS["STEPS"][name]
        else:
            args = [f"qemu-apk-{name}.py"]
            case = runpy.run_path(str(HERE / args[0]))
            apk, digest, steps = case["APK"], case["SHA256"], case["STEPS"]
        frames = tuple(row[0] for row in steps)
        sequence = tuple(event for row in steps for event in row[-1])
    if hashlib.sha256(apk.read_bytes()).hexdigest() != digest:
        raise ValueError("unexpected repository APK")
    return args, frames, sequence


def command(arch, args, raw):
    target = (["--arm", "--image", "target/orbita-phone-arm64.Image", "--ram", "768"]
              if arch == "arm64" else
              ["--cpu-accelerator", "kvm", "--efi", "target/x86_64-orbita-uefi/release/orbita-kernel.efi",
               "--pkg", "target/phone-pkg.img"])
    return [sys.executable, "-B", HERE / args[0], *args[1:], *target, "--verifier",
            "target/release/examples/gui_workflow_disk", "--out", raw]


def invoke(argv):
    # Neither guest diagnostics nor raw result.json belong in a CI log.
    # Stop the entire QEMU process group before removing its private files.
    with subprocess.Popen(argv, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                          start_new_session=True) as test:
        try:
            return test.wait(timeout=420)
        except subprocess.TimeoutExpired:
            os.killpg(test.pid, signal.SIGKILL)
            test.wait()
            return 124


def inspect(raw, arch, name, sequence):
    arm = arch == "arm64"
    boots = []
    if name in COUNTERS:
        logs = (f"{name}-install", f"{name}-reopen") if arm else ("serial", "reboot")
    else:
        logs = ("android_" + name if arm else "serial",)
    for log in logs:
        path = raw / (log + ".log")
        if path.is_symlink() or not path.is_file() or path.stat().st_size > 16 << 20:
            raise ValueError("missing or oversized boot log")
        text = path.read_text(errors="replace")
        if any(token in text for token in ("DHCP bound", "e1000 up", "ARM64 virtio-net",
                                           "ARM64 panic", "ARM64 fault", "flushed=false", "disk error")):
            raise ValueError("unexpected NIC or guest error")
        if arm and text.count("Orbita Phone ARM64 EL1") != 1:
            raise ValueError("unexpected ARM64 restart")
        if sequence is None:
            rows = DEVICES["counter_events"](trace.events(text, arm))
            expected = tuple(row[1:] for row in rows)
        else:
            expected = sequence
        boots.extend(trace.audit(text, arm, expected))
    if len({row[0] for row in boots}) != 1:
        raise ValueError("native code changed across boots")
    return dict(boots=len(logs), code_bytes=boots[0][0], events=len(boots),
                calls=sum(row[1] for row in boots), steps=sum(row[2] for row in boots))


def png(path, budget):
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 1_500_000:
        raise ValueError("unexpected screen file")
    width, height, data = gui_fixture.gui["read_ppm"](path)
    if (width, height) != (480, 1040):
        raise ValueError("wrong scanout")
    output = BytesIO()
    Image.frombytes("RGB", (width, height), data).save(output, format="PNG")
    if output.tell() > budget:
        raise ValueError("PNG budget exhausted")
    return output.getvalue()


def run(arch, out, *, defaults=False, logbook=False, notesize=False, tune=False):
    optional = (("defaults", defaults), ("logbook", logbook), ("notesize", notesize), ("tune", tune))
    cases = CASES + tuple(name for name, enabled in optional if enabled)
    out.mkdir(parents=True)
    budget = PNG_BUDGET
    passed = 0
    for name in cases:
        dest = out / name
        dest.mkdir()
        report = dict(ok=0, phase=1, exit=-1, frames=0)
        try:
            args, frames, sequence = scenario(name)
            with tempfile.TemporaryDirectory(prefix="phone-" + name + "-") as folder:
                # gui_fixture creates --out exclusively on x86-64.
                raw = Path(folder) / "raw"
                report["phase"] = 2
                report["exit"] = invoke(command(arch, args, raw))
                if report["exit"] == 0:
                    report["phase"] = 3
                    counters = inspect(raw, arch, name, sequence)
                    # Keep private values (including clock samples) out of
                    # report.json and stdout even if a new inspector adds them.
                    if counters.keys() != PUBLIC_COUNTERS or any(
                            type(n) is not int or not 0 < n < 2**64 for n in counters.values()):
                        raise ValueError("unexpected public counters")
                    report.update(counters)
                    report["phase"] = 4
                else:
                    # A failed case may still have a useful last scanout.
                    frames = tuple(f for f in (*frames, "failure", "timeout") if (raw / (f + ".ppm")).is_file())
                for frame in frames:
                    data = png(raw / (frame + ".ppm"), budget)
                    (dest / (frame + ".png")).write_bytes(data)
                    budget -= len(data)
                    report["frames"] += 1
                if report["exit"] == 0:
                    report.update(ok=1, phase=0)
                    passed += 1
        except (OSError, ValueError, RuntimeError, subprocess.SubprocessError):
            # The phase is trusted host data. Never serialize exception text.
            pass
        line = json.dumps(report, sort_keys=True)
        (dest / "report.json").write_text(line + "\n", encoding="ascii")
        print(arch, name, line, flush=True)
    return int(passed != len(cases))


def arguments(argv=None):
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("arch", choices=TARGETS)
    cli.add_argument("--defaults", action="store_true",
                     default=os.environ.get("PHONE_APK_DEFAULTS") == "true",
                     help="also check Android default preferences")
    cli.add_argument("--logbook", action="store_true",
                     default=os.environ.get("PHONE_APK_LOGBOOK") == "true",
                     help="also check app-local debug messages and stored flags")
    cli.add_argument("--notesize", action="store_true",
                     default=os.environ.get("PHONE_APK_NOTESIZE") == "true",
                     help="also check typed decimal recovery before Activity launch")
    cli.add_argument("--tune", action="store_true",
                     default=os.environ.get("PHONE_APK_TUNE") == "true",
                     help="also verify nested preference listeners")
    return cli.parse_args(argv)


if __name__ == "__main__":
    args = arguments()
    sys.exit(run(args.arch, Path("target") / ("phone-proof-" + args.arch),
                 defaults=args.defaults, logbook=args.logbook, notesize=args.notesize, tune=args.tune))
