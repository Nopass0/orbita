"""Offline safeguards for the Windows browser compatibility check."""
import hashlib
from io import BytesIO
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import patch

probe = runpy.run_path(str(Path(__file__).with_name("windows-browser.py")))


class WindowsBrowser(unittest.TestCase):
    def test_whole_stream_and_bound(self):
        data = b"PE" * 200000
        digest = hashlib.sha256(data).hexdigest()
        self.assertEqual(probe["verify"](BytesIO(data), digest, len(data)), len(data))
        for invalid in (b"", data[:-1], data + b"x"):
            with self.assertRaises(ValueError):
                probe["verify"](BytesIO(invalid), digest, len(data))

    def test_different_package_is_never_passed_to_any_program(self):
        with tempfile.TemporaryDirectory() as tmp, patch("subprocess.run") as call:
            bad = Path(tmp) / "setup.exe"
            bad.write_bytes(b"MZ")
            with self.assertRaises(ValueError):
                probe["run"](bad, bad)
            call.assert_not_called()


if __name__ == "__main__":
    unittest.main()
