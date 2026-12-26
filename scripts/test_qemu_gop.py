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

    def test_single_direct_and_stretched_scanout_have_different_paths(self):
        direct = "selected GOP mode 64x64\ngui first frame\ndirect GOP canvas=64x64"
        check(direct, [FRAME], (64, 64))
        with self.assertRaisesRegex(AssertionError, "unexpected composition"):
            check(direct + LOG, [FRAME], (64, 64))
        panel = """selected GOP mode 1920x1080
gui first frame
desktop outputs=1 primary=0 canvas=2560x720 scanout=gop
head 0 Extend 1920x1080 at 0,0 rot=0 scale=100 cap=0 aspect=32:9
gop presented 1 heads"""
        frame = (1920, 1080, FRAME[2] * 507)
        check(panel, [frame], frame[:2], panel="5120x1440")
        for bad in (panel.replace("32:9", "16:9"), panel.replace("2560", "1920"),
                    panel.replace("presented", "requested")):
            with self.assertRaises(AssertionError):
                check(bad, [frame], frame[:2], panel="5120x1440")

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
