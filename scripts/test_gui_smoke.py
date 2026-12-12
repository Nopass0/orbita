"""Host tests for the graphical smoke-test helpers (no QEMU required)."""

import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest import mock


spec = importlib.util.spec_from_file_location(
    "gui_smoke", Path(__file__).with_name("gui-smoke.py")
)
gui_smoke = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gui_smoke)


class GuiSmokeTests(unittest.TestCase):
    def test_appearance_ignores_stale_echo_wrong_revision_and_partial_record(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "serial"
            event = b"Orbita OS: appearance theme=light lang=ru revision=1"
            stale = event + b"\r\n"
            path.write_bytes(stale + b"echo " + stale + event + b"0\n" + event)
            with mock.patch.object(gui_smoke.time, "monotonic", side_effect=(0, 0, 2)):
                with mock.patch.object(gui_smoke.time, "sleep") as sleep:
                    with self.assertRaisesRegex(TimeoutError, "revision=1"):
                        gui_smoke.wait_for_workspace_appearance(path, len(stale), "light", "ru", 1, timeout=1)
                    sleep.assert_called_once()
            with path.open("ab") as log:
                log.write(b"\r\n")
            gui_smoke.wait_for_workspace_appearance(path, len(stale), "light", "ru", 1)

    def test_appearance_rejects_lost_log_and_guest_crash(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "serial"
            path.write_bytes(b"PANIC: synthetic guest fault\n")
            with self.assertRaisesRegex(RuntimeError, "guest stopped"):
                gui_smoke.wait_for_workspace_appearance(path, 0, "light", "en", 2)
            with self.assertRaisesRegex(RuntimeError, "truncated"):
                gui_smoke.wait_for_workspace_appearance(path, 200, "light", "en", 2)

    def test_appearance_ignores_the_suffix_of_a_prior_partial_line(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "serial"
            event = b"Orbita OS: appearance theme=light lang=en revision=2"
            partial_prefix = b"echo "
            path.write_bytes(partial_prefix + event + b"\r\n")
            with mock.patch.object(gui_smoke.time, "monotonic", side_effect=(0, 0, 2)):
                with mock.patch.object(gui_smoke.time, "sleep"):
                    with self.assertRaises(TimeoutError):
                        gui_smoke.wait_for_workspace_appearance(
                            path, len(partial_prefix), "light", "en", 2, timeout=1,
                        )
            with path.open("ab") as log:
                log.write(event + b"\r\n")
            gui_smoke.wait_for_workspace_appearance(path, len(partial_prefix), "light", "en", 2)

    def test_appearance_rejects_a_fresh_boot_even_if_a_valid_event_follows(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "serial"
            path.write_bytes(
                b"old output\r\nOrbita OS: UEFI entry reached\r\n"
                b"Orbita OS: appearance theme=light lang=en revision=2\r\n"
            )
            with self.assertRaisesRegex(RuntimeError, "guest rebooted"):
                gui_smoke.wait_for_workspace_appearance(path, len(b"old output\r\n"), "light", "en", 2)

    def test_appearance_rejects_over_budget_log_even_with_matching_record(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "serial"
            expected = b"Orbita OS: appearance theme=light lang=en revision=2\r\n"
            path.write_bytes(expected + b"x" * (1 << 19))
            with self.assertRaisesRegex(RuntimeError, "exceeded the event budget"):
                gui_smoke.wait_for_workspace_appearance(path, 0, "light", "en", 2)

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
