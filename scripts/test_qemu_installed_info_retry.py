"""Host-only contract tests for the installed-package guest log check."""
from pathlib import Path
import runpy
import unittest

oracle = runpy.run_path(str(Path(__file__).with_name("qemu-installed-info-retry.py")))
verify = oracle["verify_launches"]
appended_lines = oracle["appended_lines"]


class LaunchCheck(unittest.TestCase):
    def test_empty_phase_and_single_success(self):
        verify(["Orbita OS: autorun3 sysinfo exit=0 ring3"], (), "first boot")
        verify(["Orbita OS: app hello exited with code 0"], ("hello",), "retry")

    def test_does_not_hide_failed_or_repeated_launch_after_success(self):
        valid = "Orbita OS: app hello exited with code 0"
        for additional in (valid, "Orbita OS: app hello exited with code 19",
                           "Orbita OS: app sysinfo exited with code -1"):
            with self.subTest(extra=additional), self.assertRaises(AssertionError):
                verify([valid, additional], ("hello",), "retry")

    def test_unexpected_native_app_is_not_hidden_by_a_successful_hello(self):
        lines = [
            "Orbita OS: app hello exited with code 0",
            "Orbita OS: app calculator exited with code 0",
        ]
        with self.assertRaises(AssertionError):
            verify(lines, ("hello",), "retry")

    def test_phase_ignores_boot_entries_and_partial_tail_margins(self):
        before = b"Orbita OS: app previous exited with code 0\r\nboot suffix"
        after = before + b" finishes\r\nOrbita OS: app hello exited with code 0\r\npartial"
        self.assertEqual(appended_lines(before, after, "retry"),
                         ["Orbita OS: app hello exited with code 0"])
        verify(appended_lines(before, after, "retry"), ("hello",), "retry")
        with self.assertRaisesRegex(AssertionError, "serial log changed"):
            appended_lines(before, b"different log\n", "retry")

    def test_does_not_match_partial_or_similar_codes(self):
        for line in ("Orbita OS: app hello exited with code 01",
                     "Orbita OS: app hello exited with code 0 extra",
                     "prefix Orbita OS: app hello exited with code 0"):
            with self.subTest(line=line), self.assertRaises(AssertionError):
                verify([line], ("hello",), "retry")


if __name__ == "__main__":
    unittest.main()
