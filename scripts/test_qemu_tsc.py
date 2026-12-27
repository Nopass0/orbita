"""Protocol and timing checks for the boot clock regression test."""
from pathlib import Path
import runpy
import struct
import unittest


check = runpy.run_path(str(Path(__file__).with_name("qemu-tsc.py")))["check"]


def report(source=b"P", last=2_794_000_000):
    prefix = struct.pack("<cQ", source, 2_793_000_000)
    return b"CLK1" + 8 * prefix + struct.pack("<cQ", source, last) + b"[]"


class ClockReport(unittest.TestCase):
    def test_requires_real_clock_and_bounded_scatter(self):
        for source, name in [(b"P", "PIT"), (b"C", "crystal")]:
            kind, hz, spread = check(report(source), 2.001)
            self.assertEqual((kind, hz), (name, 2_793_000_000))
            self.assertLess(spread, .001)
        for bad in (report(b"E"), report(b"?"), report(last=0), report(last=7_095_000_000),
                    report()[:13] + report(b"C")[13:]):
            with self.assertRaises(ValueError):
                check(bad, 2.0)

    def test_requires_complete_reply_and_host_elapsed_time(self):
        for bad in (report()[:-1], report() + b"\x00", report()[1:], report()[:-2] + b"]["):
            with self.assertRaises(ValueError):
                check(bad, 2.0)
        for duration in (0.0, 0.8, 2.5, 5.08, float("nan")):
            with self.assertRaises(ValueError):
                check(report(), duration)
