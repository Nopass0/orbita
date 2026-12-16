"""Host-only contract tests for the installed-package guest log check."""
from pathlib import Path
import runpy
import unittest

verify = runpy.run_path(str(Path(__file__).with_name("qemu-installed-info-retry.py")))["verify_launches"]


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

    def test_does_not_match_partial_or_similar_codes(self):
        for line in ("Orbita OS: app hello exited with code 01",
                     "Orbita OS: app hello exited with code 0 extra",
                     "prefix Orbita OS: app hello exited with code 0"):
            with self.subTest(line=line), self.assertRaises(AssertionError):
                verify([line], ("hello",), "retry")


if __name__ == "__main__":
    unittest.main()
