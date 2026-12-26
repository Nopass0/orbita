#!/usr/bin/env python3
"""Measure repeated orbita-compat invocations in a disposable UEFI guest.

Linux host, QEMU TCG with icount, one vCPU. Report median virtual TSC
ticks and QEMU process CPU time per invocation. Virtual ticks measure work
in this guest, not time on physical hardware. Excludes disk reads, UI work,
boot and the initial warm-up.
No downloaded binary is run by the host. All inputs are verified upstream
fixtures and remain under a temporary directory for the duration of the test.
"""
import argparse
import json
import os
from pathlib import Path
import runpy
import select
import shutil
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
UPSTREAM = runpy.run_path(str(HERE / "qemu-compat-upstream.py"))
STEPS = {"gunzip": 55231, "xxd": 2478, "pkg-config": 35756}
NAMES = tuple(STEPS)


def build(work, args):
    source = work / "src"
    source.mkdir()
    UPSTREAM["prepare_debian"](args.gunzip, source, True)
    UPSTREAM["prepare_windows"](args.xxd, source, "xxd")
    UPSTREAM["prepare_windows"](args.pkg_config, source, "project")
    shutil.copyfile(HERE / "fixtures" / "compat_cli.rs", source / "main.rs")
    crate = json.dumps(str(ROOT / "crates" / "orbita-compat"))
    manifest = work / "Cargo.toml"
    manifest.write_text(
        '[package]\nname="orbita-compat-sample"\nversion="0.0.0"\nedition="2024"\n'
        f'[dependencies]\norbita-compat={{path={crate}}}\n'
        '[profile.release]\npanic="abort"\ncodegen-units=1\nopt-level=2\nlto="thin"\n'
    )
    # Never leave a guest containing upstream programs in the workspace
    # target tree, even if CARGO_TARGET_DIR is exported by the caller.
    target = work / "target"
    subprocess.run(["cargo", "build", "--offline", "--release", "--manifest-path", manifest,
                    "--target-dir", target, "--target", "x86_64-unknown-uefi"], check=True, cwd=ROOT)
    boot = work / "esp/EFI/BOOT"
    boot.mkdir(parents=True)
    shutil.copyfile(target / "x86_64-unknown-uefi/release/orbita-compat-sample.efi",
                    boot / "BOOTX64.EFI")


class Samples:
    def __init__(self):
        self.next = 0
        self.ready = False
        self.series = {}

    def record(self, line, stamp):
        parts = line.strip().split()
        if not parts or not parts[0].startswith("COMPAT_"):
            return
        if parts == ["COMPAT_BENCH_PASS"]:
            if self.ready or self.next != len(NAMES):
                raise ValueError("incomplete or duplicate benchmark")
            self.ready = True
            return
        if self.next >= len(NAMES) or len(parts) != 4 or parts[1] != NAMES[self.next]:
            raise ValueError("unexpected sample")
        name = parts[1]
        if parts[0] == "COMPAT_BATCH" and name not in self.series:
            count, runs = map(int, parts[2:])
            if count != STEPS[name] or runs != 6:
                raise ValueError("unrecognized workload")
            self.series[name] = dict(steps=count, runs=runs, cpu_ns=[], tcg_ticks=[])
            self.start = stamp
            return
        if parts[0] != "COMPAT_TICK" or name not in self.series:
            raise ValueError("unexpected sample boundary")
        data = self.series[name]
        if int(parts[2]) != len(data["cpu_ns"]) + 1 or stamp - self.start < data["runs"]:
            raise ValueError("overlapping or missing CPU samples")
        if int(parts[3]) < data["runs"]:
            raise ValueError("invalid guest clock")
        data["tcg_ticks"].append(int(parts[3]) // data["runs"])
        data["cpu_ns"].append((stamp - self.start) // data["runs"])
        self.start = stamp
        if len(data["cpu_ns"]) == 9:
            self.next += 1
            data["median_cpu_ns"] = median(data["cpu_ns"])
            data["median_tcg_ticks"] = median(data["tcg_ticks"])


def measure(work, args):
    shutil.copyfile(args.vars, work / "vars.fd")
    shutil.copyfile(args.code, work / "code.fd")
    cmd = [args.qemu, "-machine", "q35", "-accel", "tcg", "-cpu", "max",
           "-icount", "shift=0,align=off,sleep=off",
           "-smp", "1", "-m", "256", "-no-reboot", "-display", "none", "-vga", "none",
           "-nic", "none", "-monitor", "none", "-serial", "stdio",
           "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
           "-drive", "if=pflash,format=raw,file=vars.fd",
           "-drive", "file=fat:ro:esp,if=virtio,format=raw,readonly=on"]
    if data := os.environ.get("QEMU_DATA"):
        cmd += ["-L", str(Path(data).resolve())]
    samples = Samples()
    with subprocess.Popen(cmd, cwd=work, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE) as vm:
        # Linux MAKE_PROCESS_CPUCLOCK(pid, CPUCLOCK_SCHED) for this child only.
        clock = (~vm.pid << 3) | 2
        deadline = time.monotonic() + 150
        pending = b""
        try:
            while not samples.ready:
                wait = deadline - time.monotonic()
                if wait <= 0 or not select.select([vm.stdout], [], [], wait)[0]:
                    raise TimeoutError("benchmark guest did not finish")
                data = os.read(vm.stdout.fileno(), 8192)
                if not data:
                    raise RuntimeError("guest stopped before reporting every sample")
                stamp = time.clock_gettime_ns(clock)
                *lines, pending = (pending + data).split(b"\n")
                if len(pending) > 8192:
                    raise RuntimeError("unexpectedly long guest message")
                for raw in lines:
                    line = raw.decode(errors="replace")
                    if "panicked" in line or "Exception Type" in line:
                        raise RuntimeError(line)
                    samples.record(line, stamp)
        finally:
            if vm.poll() is None:
                vm.kill()
            vm.wait(timeout=5)
    return samples.series


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("gunzip", "xxd", "pkg-config", "out"):
        parser.add_argument("--" + arg, type=Path, required=True)
    parser.add_argument("--qemu", default=os.getenv("QEMU_BIN", "qemu-system-x86_64"))
    parser.add_argument("--code", type=Path, default=os.getenv("ORBITA_VM_OVMF_CODE", "/usr/share/OVMF/OVMF_CODE_4M.fd"))
    parser.add_argument("--vars", type=Path, default=os.getenv("ORBITA_VM_OVMF_VARS", "/usr/share/OVMF/OVMF_VARS_4M.fd"))
    args = parser.parse_args()
    if not sys.platform.startswith("linux"):
        parser.error("Linux per-process CPU clocks are required")
    if os.sep in args.qemu:
        args.qemu = str(Path(args.qemu).resolve())
    if args.out.exists():
        parser.error("output already exists")
    with TemporaryDirectory(prefix="orbita-cli-bench-") as tmp:
        work = Path(tmp)
        build(work, args)
        result = measure(work, args)
    print(json.dumps(result))
    with args.out.open("x") as stream:
        json.dump(result, stream, indent=2)
        stream.write("\n")


if __name__ == "__main__":
    main()
