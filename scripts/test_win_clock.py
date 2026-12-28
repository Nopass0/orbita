"""Exercise the clock guest log checks without booting the OS."""
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
with patch.object(sys, "path", [str(HERE), *sys.path]):
    verify = runpy.run_path(str(HERE / "qemu-win-clock.py"))["verify"]


class ClockLog(unittest.TestCase):
    def test_pair_requires_two_real_native_completions_and_matching_pe32_records(self):
        cases = [("short", "compat run clock32.exe", 0)]
        common = "UEFI entry reached\n"
        short = common
        for pid in [1, 2]:
            record = (f"native: Windows ring3 pid={pid} calls=13 exit=0 load_ms=1 "
                      "run_ms=1 peak_threads=1 unknown=0\n")
            common += record
            short += f"native: PE32 ring3 pid={pid} imports=10 calls=13\n" + record
        self.assertEqual(verify(short, cases, True), verify(common, cases, False))
        for damaged in [
            common,
            short.replace("calls=13", "calls=12"),
            short.replace("imports=10", "imports=11"),
            short.replace("pid=1", "pid=2"),
            short.replace("exit=0", "exit=1"),
            short.replace("unknown=0", "unknown=1"),
            short.replace("PE32 ring3 pid=1", "PE32 ring3 pid=3"),
            short + "UEFI entry reached",
            short + "PANIC:",
            short + "compat offloaded to AP worker",
        ]:
            with self.subTest(log=damaged), self.assertRaises(RuntimeError):
                verify(damaged, cases, True)
        with self.assertRaises(RuntimeError):
            verify(short, cases, False)


if __name__ == "__main__":
    unittest.main()
