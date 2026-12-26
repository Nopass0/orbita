"""Bound the icon detector used only with the verified Windows launcher."""
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import patch

HERE = Path(__file__).parent
with patch.object(sys, "path", [str(HERE), *sys.path]):
    shortcut = runpy.run_path(str(HERE / "qemu-compat-shortcut.py"))


class ShortcutFixture(unittest.TestCase):
    def frame(self, bands=(), bright=0):
        # Synthetic unit-test pixels. Only the QEMU workflow records frames.
        pixels = bytearray((40, 50, 70) * (100 * 128))
        for start, stop in bands:
            for y in range(start, stop):
                at = (100 * y + 28) * 3
                pixels[at:at + 40 * 3] = bytes(40 * 3)
        for i in range(bright):
            at = ((42 + i // 14) * 100 + 30 + i % 14) * 3
            pixels[at:at + 3] = bytes((251, 240, 240))
        return 100, 128, pixels

    def test_one_bounded_symbol_in_the_first_result_column(self):
        found = shortcut["check_symbol"](self.frame([(40, 76)], 25), 50, 8, 107)
        self.assertEqual(found, (40, 75, 25))

    def test_no_glyph_detached_rows_and_flat_black_tiles_fail(self):
        for bands, bright in (
            ([], 0), ([(40, 76)], 0), ([(40, 76)], 170), ([(40, 51)], 20),
            ([(40, 100)], 24), ([(40, 55), (90, 113)], 17),
        ):
            with self.assertRaises(RuntimeError):
                shortcut["check_symbol"](self.frame(bands, bright), 50, 8, 120)

    def test_truncated_frames_and_out_of_bounds_rectangles_fail(self):
        for frame, x, bottom in (
            ((100, 128, bytes(5)), 50, 98),
            (self.frame(), 10, 100),
            (self.frame(), 90, 100),
            (self.frame(), 50, 150),
        ):
            with self.assertRaises(RuntimeError):
                shortcut["check_symbol"](frame, x, 5, bottom)


if __name__ == "__main__":
    unittest.main()
