"""Host tests for the graphical smoke-test helpers (no QEMU required)."""

import importlib.util
from pathlib import Path
import tempfile
import unittest


spec = importlib.util.spec_from_file_location(
    "gui_smoke", Path(__file__).with_name("gui-smoke.py")
)
gui_smoke = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gui_smoke)


class GuiSmokeTests(unittest.TestCase):
    def test_ppm_preserves_a_whitespace_first_pixel(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "frame.ppm"
            rgb = b"\n \t"
            path.write_bytes(b"P6\n# QEMU\n1 1\n255\n" + rgb)
            self.assertEqual(gui_smoke.read_ppm(path), (1, 1, rgb))

    def test_ppm_rejects_a_truncated_frame(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "frame.ppm"
            path.write_bytes(b"P6\n1 1\n255\n\x00")
            with self.assertRaisesRegex(ValueError, "incomplete"):
                gui_smoke.read_ppm(path)

    def test_difference_rejects_a_resolution_change(self):
        with self.assertRaisesRegex(ValueError, "resized"):
            gui_smoke.sample_diff((100, 100, b""), (50, 50, b""))

    def test_difference_distinguishes_blank_and_bright(self):
        dark = (100, 100, bytes(30_000))
        bright = (100, 100, b"\xff" * 30_000)
        self.assertEqual(gui_smoke.sample_diff(dark, dark), 0.0)
        self.assertEqual(gui_smoke.sample_diff(dark, bright), 1.0)


if __name__ == "__main__":
    unittest.main()
