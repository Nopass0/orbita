"""The APK GUI tests must prove a protected, metered AArch64 execution path."""
from contextlib import redirect_stdout
import io
from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    apps = runpy.run_path(str(Path(__file__).with_name("qemu-arm-apps.py")))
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


if __name__ == "__main__":
    unittest.main()
