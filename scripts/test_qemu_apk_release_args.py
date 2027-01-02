"""Pure signature checks never require a screenshot directory."""
from contextlib import redirect_stderr
import io
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    release = runpy.run_path(str(Path(__file__).with_name("qemu-apk-release.py")))
finally:
    sys.path.pop(0)


def options(*args):
    with patch.object(sys, "argv", ["release.py", *args]):
        return release["parse"](release["arguments"]("Test release"))


class ReleaseArguments(unittest.TestCase):
    def test_signature_only_has_no_output_side_effects(self):
        args = options("--verify-only")
        self.assertTrue(args.verify_only)
        self.assertIsNone(args.out)

    def test_guest_still_needs_a_destination(self):
        with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            options("--arm")
        self.assertEqual(options("--arm", "--out", "screens").out, Path("screens"))
