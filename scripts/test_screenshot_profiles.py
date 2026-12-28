"""Verify the actual Cargo features used by desktop, Setup, and Live boots."""
from pathlib import Path
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[1]


def kernel_features(*options):
    command = [
        "cargo", "tree", "--locked", "--offline", "-p", "orbita-kernel",
        "--depth", "0", "--edges", "normal", "--format", "{f}", "--color", "never", *options,
    ]
    row, = subprocess.check_output(command, cwd=ROOT, text=True, timeout=60).strip().splitlines()
    return set(row.split(","))


class ScreenshotProfiles(unittest.TestCase):
    def check_controls(self, features):
        self.assertIn("screenshot-preview", features)
        self.assertIn("screenshot-clipboard-pilot", features)
        self.assertIn("screenshot-notice-open-pilot", features)
        self.assertNotIn("screenshot-file-pilot", features, "automatic file writes")

    def test_default_desktop_and_installed_system_save_only_by_choice(self):
        for opts in [(), ("--no-default-features", "--features", "installed,v8-browser"),
                     ("--no-default-features", "--features", "installed,test-kit,v8-browser")]:
            with self.subTest(opts=opts):
                features = kernel_features(*opts)
                self.check_controls(features)
                self.assertIn("screenshot-notice-save-pilot", features)
                self.assertNotIn("live-usb", features)

    def test_setup_demo_and_live_images_have_no_save_action(self):
        for mode in ["live-usb-ram-only", "live-usb", "live-telegram"]:
            for debug in ["", ",test-kit"]:
                with self.subTest(mode=mode, debug=debug):
                    opts = "--no-default-features", "--features", mode + ",v8-browser" + debug
                    features = kernel_features(*opts)
                    self.check_controls(features)
                    self.assertIn("live-usb", features)
                    self.assertNotIn("screenshot-notice-save-pilot", features)

    def test_minimal_build_can_omit_capture(self):
        for mode in ["v8-browser", "server"]:
            features = kernel_features("--no-default-features", "--features", mode)
            self.assertFalse(any(key.startswith("screenshot-") for key in features))


if __name__ == "__main__":
    unittest.main()
