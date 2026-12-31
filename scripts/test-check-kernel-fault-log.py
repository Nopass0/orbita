"""Cases for the smoke-log diagnosis, not guest exception triggers."""

import runpy
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

SCRIPT = Path(__file__).with_name("check-kernel-fault-log.py")
check = runpy.run_path(str(SCRIPT))["contains_kernel_fault"]


class KernelFaultLog(unittest.TestCase):
    def test_kernel_marker_is_classified(self):
        self.assertTrue(check(b"before\r\nOrbita OS FAULT: sample cs=0x8 placeholder\r\n"))

    def test_app_logs_user_faults_and_partial_lines_do_not_count(self):
        for line in (
            b"[app] Orbita OS FAULT: sample cs=0x8",
            b"Orbita OS FAULT: sample cs=0x2b placeholder",
            b"Orbita OS FAULT: sample cs=0x",
            b"Orbita OS FAULT: sample cs=0x80000 placeholder",
            b"gui first frame (software)",
        ):
            with self.subTest(line=line):
                self.assertFalse(check(line))

    def test_cli_explains_kernel_fault_without_echoing_record(self):
        with TemporaryDirectory() as root:
            log = Path(root) / "serial.log"
            log.write_bytes(b"Orbita OS FAULT: sample cs=0x8 PRIVATE-DIAGNOSTIC\r\n")
            result = subprocess.run([sys.executable, SCRIPT, log], capture_output=True, timeout=3)
            self.assertEqual(result.returncode, 0)
            self.assertIn(b"Kernel-mode fault recorded", result.stdout)
            self.assertNotIn(b"PRIVATE-DIAGNOSTIC", result.stdout)
            self.assertEqual(result.stderr, b"")
            log.write_bytes(b"x" * (2 * 1024 * 1024 + 1))
            result = subprocess.run([sys.executable, SCRIPT, log], capture_output=True, timeout=3)
            self.assertEqual(result.returncode, 2)
            self.assertEqual(result.stdout, b"")


if __name__ == "__main__":
    unittest.main()
