"""Audit native user-mode sbase records without a running guest."""
from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).parent))
launches = runpy.run_path(str(Path(__file__).with_name("qemu-compat-sbase.py")))["launches"]


class ConsoleLaunches(unittest.TestCase):
    def test_require_the_whole_transcript_and_distinct_native_owners(self):
        log = "".join(
            f"native: {profile} ring3 pid={n} calls=8 exit=0 load_ms=9 run_ms=3 peak_threads=1 unknown=0\r\n"
            for n, profile in enumerate(["Linux"]*3 + ["Windows"]*3, 10))
        self.assertEqual(len(launches(log)), 6)
        for bad in (log + "compat offloaded to AP worker", log.replace("pid=10", "pid=11"),
                    log.replace("Linux", "Windows", 1), log.replace("calls=8", "calls=0", 1),
                    log.replace("exit=0", "exit=1", 1), log.replace("unknown=0", "unknown=2", 1),
                    log + log, log.split("\n", 1)[1]):
            with self.assertRaises(RuntimeError):
                launches(bad)
