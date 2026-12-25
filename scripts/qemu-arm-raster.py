"""Compare real row assignments on one ARM64 boot of the raster-probe build.

No host interfaces, network, saved disk, camera or audio devices are attached.
Only the virtual timer inside the guest is used to time the two draw paths.
"""
import argparse
import os
from pathlib import Path
import re
import statistics
import subprocess
import tempfile
import time

try:
    import orbita_arm as arm
except ModuleNotFoundError:
    from scripts import orbita_arm as arm


def summarize(data, cpus):
    """Accept only a complete pair of verified 480x1040 frame samples."""
    markers = ("Orbita Phone ARM64 EL1", f"ARM64 CPUs online={cpus}\n",
               f"ARM64 raster start cpus={cpus} pixels=499200\n",
               "ARM64_RASTER_PASS count=24 warm=4 pixels=499200\n")
    if any(data.count(token) != 1 for token in markers):
        raise ValueError("incomplete raster run or unexpected restart")
    if not re.search(rf"^ARM64 raster helpers={cpus - 1} strips=[1-9]\d*$", data, re.M):
        raise ValueError("no work reported by an additional CPU")
    if "panic" in data or "ARM64 fault" in data:
        raise ValueError("guest fault during the probe")
    summary = {}
    for label in ("one", "parallel"):
        matches = re.findall(rf"^ARM64 raster {label} us=\[([0-9, ]+)\]$", data, re.M)
        if len(matches) != 1:
            raise ValueError(f"expected exactly one {label} measurement")
        samples = sorted(int(item) for item in matches[0].split(","))
        if len(samples) != 24 or samples[0] < 1:
            raise ValueError("invalid raster samples")
        rank = (95 * len(samples) + 99) // 100
        summary[label] = (statistics.median(samples), samples[rank - 1])
    return summary


def run(qemu, cpus, image):
    with tempfile.TemporaryDirectory(prefix="orbita-raster-") as folder:
        root = Path(folder)
        command = arm.machine(qemu, 384, image, arm.volume(root), cpus)
        command += ["-nic", "none", "-display", "none"]
        path = root / "serial.log"
        with subprocess.Popen(command, cwd=root, stdin=subprocess.DEVNULL) as guest:
            try:
                until = time.monotonic() + 240
                while time.monotonic() < until:
                    data = path.read_text(errors="replace") if path.exists() else ""
                    if "ARM64 first frame " in data and "ARM64_RASTER_PASS" not in data:
                        raise ValueError("use a handset compiled with --features raster-probe")
                    if "ARM64_RASTER_PASS" in data and data.endswith("\n"):
                        return data, summarize(data, cpus)
                    if guest.poll() is not None or "panic" in data or "ARM64 fault" in data:
                        raise RuntimeError(data[-2048:])
                    time.sleep(0.10)
                raise TimeoutError(data[-2048:])
            finally:
                if guest.poll() is None:
                    guest.terminate()
                    try:
                        guest.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        guest.kill()
                        guest.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--qemu", default=os.getenv("QEMU_ARM_BIN", "qemu-system-aarch64"))
    parser.add_argument("--cpus", type=int, choices=(2, 3, 4), default=4)
    parser.add_argument("--image", required=True, type=Path)
    args = parser.parse_args()
    trace, values = run(args.qemu, args.cpus, args.image)
    print(trace.rstrip())
    for name, (middle, high) in values.items():
        print(f"{name} median={middle/1000:.3f}ms p95={high/1000:.3f}ms")
    print(f"same-guest median one/parallel={values['one'][0] / values['parallel'][0]:.3f}")
