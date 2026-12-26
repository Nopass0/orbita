"""Verify that the desktop USB diagnostic test rejects stale or partial output."""
from pathlib import Path
import runpy
import unittest

check_report = runpy.run_path(str(Path(__file__).with_name("qemu-usb-diagnostics.py")))["check_report"]
ACTIVE = b"""xHCI 00:02.0 ports=8
  port=6.3.2 slot=4 speed=1 1209:0069 Mouse Keyboard#13 if=1 report-id max=64 id=11 bytes=8 XY=12/12
  unbound port=6.5 speed=1 0403:6001 if=0 class=ff:ff:ff reason=class
  unbound port=6.3.2 speed=1 1209:0069 if=0 class=03:01:01 reason=boot-stall
"""
REPLACED = b"  port=6.5 slot=4 speed=1 0627:0001 Mouse if=0 report max=4 id=0 bytes=4 XY=8/8\n"


class ReportTest(unittest.TestCase):
    def test_partial_bind_requires_both_functions_and_the_unbound_peer(self):
        check_report(ACTIVE, attached=True)
        for old, new in ((b"boot-stall", b"setup"), (b" Keyboard#13", b""),
                         (b"0403:6001", b"unknown"), (b"6.3.2", b"6.2")):
            self.assertRaises(AssertionError, check_report, ACTIVE.replace(old, new), attached=True)
        self.assertRaises(AssertionError, check_report, ACTIVE + ACTIVE, attached=True)

    def test_removal_requires_a_clean_path_without_storage(self):
        check_report(REPLACED, attached=False)
        for extra in (ACTIVE, b"0403:6001", b"1209:0069", b"disk=9"):
            self.assertRaises(AssertionError, check_report, REPLACED + extra, attached=False)


if __name__ == "__main__":
    unittest.main()
