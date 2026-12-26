"""Regression checks for real two-head guest capture acceptance."""
from pathlib import Path
import runpy
import unittest

check = runpy.run_path(str(Path(__file__).with_name("qemu-gop.py")))["check_desktop"]
LOG = """selected GOP mode 64x64
GOP handles=3 independent=2
desktop outputs=2 primary=0 canvas=128x64 scanout=gop
head 0 Extend 64x64 at 0,0 rot=0
head 1 Extend 64x64 at 64,0 rot=0
gui first frame (software)
gop presented 2 heads
"""
FRAME = (64, 64, b"".join(bytes([20 + x, 20 + y, 42]) for y in range(64) for x in range(64)))


class ScanoutTests(unittest.TestCase):
    def test_visible_heads_and_confirmed_layout(self):
        check(LOG, [FRAME, FRAME], (64, 64))
        with self.assertRaisesRegex(AssertionError, "layout"):
            check(LOG, [FRAME, FRAME], (64, 64), True)
        mirrored = LOG.replace("head 1 Extend", "head 1 Mirror").replace("at 64,0", "at 0,0")
        check(mirrored, [FRAME, FRAME], (64, 64), True)

    def test_log_alone_does_not_count_as_a_second_desktop(self):
        for b in (bytes(64 * 64 * 3), bytes([255]) * 64 * 64 * 3):
            with self.assertRaisesRegex(AssertionError, "head 1 is blank"):
                check(LOG, [FRAME, (64, 64, b)], (64, 64))

    def test_wrong_resolution_missing_presentation_or_panic_fail(self):
        for log in (LOG + "PANIC: at shutdown", LOG.replace("gop presented", "selected"),
                    LOG.replace("mode 64x64", "mode 128x128")):
            with self.assertRaises(AssertionError):
                check(log, [FRAME, FRAME], (64, 64))


if __name__ == "__main__":
    unittest.main()
