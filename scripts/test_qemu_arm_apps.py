"""The APK GUI tests must prove a protected, metered AArch64 execution path."""
from contextlib import redirect_stderr, redirect_stdout
import io
import os
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    apps = runpy.run_path(str(Path(__file__).with_name("qemu-arm-apps.py")))
    release = runpy.run_path(str(Path(__file__).with_name("qemu-apk-release.py")))
finally:
    sys.path.pop(0)


READY = "ARM64 APK EL0 ready SVC=ok kernel=private text=RX slots=RW-NX guard=ok"
EVENT = "ARM64 APK EL0 code=472 calls=3 steps=16"


def check(*lines):
    output = io.StringIO()
    with redirect_stdout(output):
        apps["check_native"]("\r\n".join(lines))
    return output.getvalue()


class ArmAppsTests(unittest.TestCase):
    def test_setup_and_multiple_events(self):
        self.assertIn("events=2", check("boot", READY, EVENT, "frame",
                                       "ARM64 APK EL0 code=4194304 calls=4096 steps=4096"))

    def test_launch_alone_or_failure_is_not_a_pass(self):
        for lines in ((READY,), (READY, EVENT), (EVENT, EVENT), (EVENT, READY, EVENT),
                      (READY, EVENT, READY, EVENT), (READY, EVENT, EVENT, "ARM64 APK EL0 unavailable"),
                      (READY.replace("RX", "RWX"), EVENT, EVENT)):
            with self.subTest(lines=lines), self.assertRaises(RuntimeError):
                check(*lines)

    def test_no_execution_before_open_and_compute_after_interaction(self):
        apps["check_native"](READY, review_only=True)
        with self.assertRaises(RuntimeError):
            apps["check_native"](READY + "\n" + EVENT, review_only=True)
        service = EVENT.replace("steps=16", "steps=3")
        with self.assertRaises(RuntimeError):
            check(READY, service, service)
        with redirect_stdout(io.StringIO()):
            apps["check_native"]("\n".join((READY, service, service)), require_compute=False)

    def test_invalid_span_or_accounting(self):
        for invalid in ("code=0", "code=17", "code=4194308", "calls=17", "calls=-1",
                        "calls=0", "calls=3 again", "steps=4097", "steps=00000"):
            key = invalid.split("=")[0]
            line = " ".join(invalid if part.startswith(key + "=") else part
                            for part in EVENT.split())
            with self.subTest(invalid=invalid), self.assertRaises(RuntimeError):
                check(READY, EVENT, line, EVENT)


class PhoneArguments(unittest.TestCase):
    def parse(self, *args):
        with patch.object(sys, "argv", ["camera", "--out", "target/test", *args]), \
                patch.dict(os.environ, {"QEMU_BIN": "pc", "QEMU_ARM_BIN": "arm"}):
            return release["parse"](release["phone_arguments"]("camera"))

    def test_guest_architecture(self):
        for flags, machine, cpus in (([], "pc", None), (["--arm"], "arm", 1),
                                     (["--arm", "--cpus", "4", "--qemu", "local"], "local", 4)):
            with self.subTest(flags=flags):
                args = self.parse(*flags)
                self.assertEqual((args.qemu, args.cpus), (machine, cpus))

    def test_bad_arguments(self):
        for flags in (["--cpus", "2"], ["--arm", "--cpus", "0"], ["--arm", "--ram", "0"],
                      ["--download"], ["--verify-only"]):
            with self.subTest(flags=flags), redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as exc:
                self.parse(*flags)
            self.assertEqual(exc.exception.code, 2)


if __name__ == "__main__":
    unittest.main()
