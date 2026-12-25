"""Shared phone input and read-only disk assertions for isolated ARM QEMU tests."""
import argparse
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import time

from gui_fixture import actions, gui

arm = runpy.run_path(str(Path(__file__).with_name("qemu-arm-phone.py")))


def require(ok, detail):
    if not ok:
        raise RuntimeError(detail)


class InteractivePhone(arm["Handset"]):
    def settle(self, count=1):
        # Clocks, the root countdown and a terminal caret may continue to
        # update. Require a stable viewport, tolerating only small changes.
        path = self.out / "sample.ppm"
        previous, stable = None, 0
        deadline = time.monotonic() + 40
        while time.monotonic() < deadline:
            time.sleep(0.32)
            self.qmp.call("screendump", filename=str(path))
            width, height, current = gui["read_ppm"](path)
            require((width, height) == (480, 1040), "incorrect ARM64 scanout")
            # Subsample one channel, omitting clock and home indicator.
            current = current[3*480*55+1:3*480*987:21]
            quiet = (previous is not None
                     and sum(abs(a-b) > 18 for a, b in zip(current, previous)) * 300 <= len(current))
            stable = stable + 1 if quiet else 0
            if stable >= count + 1:
                return
            previous = current
        raise TimeoutError("ARM64 scanout did not settle")


class Guest:
    def __init__(self, args, root, phone, *, rng=True):
        self.disk = root / "phone.img"
        self.verifier = args.verifier.resolve(strict=True)
        self.phone = InteractivePhone(phone.qmp, phone.out, root, phone.proc)
        self.key, self.line, _, _ = actions(phone.qmp, phone.out, root, self.verifier, "arm")
        if rng:
            phone.wait_for("ARM64 virtio-rng online=true")
        else:
            require("virtio-rng" not in phone.log.read_text(errors="replace"), "unexpected RNG")

    def read(self, path):
        data = subprocess.run([self.verifier, "read", self.disk, path],
                              capture_output=True, timeout=6)
        require(data.returncode in (0, 3), "unable to read test volume")
        return data.stdout if data.returncode == 0 else None

    def expect(self, path, valid):
        deadline = time.monotonic() + 70
        while time.monotonic() < deadline:
            result = self.read(path)
            if result is not None and valid(result):
                return result
            time.sleep(0.25)
        raise TimeoutError("expected bytes missing from temporary volume")


def arguments(description):
    parser = argparse.ArgumentParser(description=description)
    parser.add_argument("--qemu", default=os.environ.get("QEMU_ARM_BIN", "qemu-system-aarch64"))
    parser.add_argument("--image", type=Path, default=Path("target/orbita-phone-arm64.Image"))
    parser.add_argument("--cpus", type=int, choices=range(1, 5), default=1)
    parser.add_argument("--ram", type=int, choices=(384, 512, 768, 1024), default=384)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--verifier", type=Path, default=Path("target/release/examples/gui_workflow_disk"))
    return parser


def parse(parser):
    args = parser.parse_args()
    if not shutil.which(args.qemu) or not args.verifier.is_file():
        parser.error("provide --qemu and the built gui_workflow_disk verifier")
    return args
