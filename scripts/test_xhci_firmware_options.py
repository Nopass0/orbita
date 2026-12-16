"""Check that invalid firmware test options fail before touching fixtures."""
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest

DRIVER = Path(__file__).with_name("qemu-xhci-firmware.sh").resolve()
NAMES = tuple(f"ORBITA_XHCI_{kind}_AUDIT" for kind in ("TABLE", "PAT", "MTRR")) + ("ORBITA_XHCI_DUAL_ONLY",)


class Options(unittest.TestCase):
    def test_invalid_combinations_fail_before_opening_files(self):
        with TemporaryDirectory() as temporary:
            root = Path(temporary)
            command = ["bash", str(DRIVER), "missing.efi", "missing.code", "missing.vars", "must-not-exist"]
            defaults = {k: v for k, v in os.environ.items() if k not in NAMES}
            for flags, reason in [
                ({"PAT": "1"}, b"PAT audit requires the table audit"),
                ({"MTRR": "1"}, b"MTRR audit requires the PAT audit"),
                ({"TABLE": "1", "MTRR": "1"}, b"MTRR audit requires the PAT audit"),
                ({"TABLE": "yes"}, b"ORBITA_XHCI_TABLE_AUDIT must be 0 or 1"),
                ({"PAT": "2"}, b"ORBITA_XHCI_PAT_AUDIT must be 0 or 1"),
                ({"MTRR": "false"}, b"ORBITA_XHCI_MTRR_AUDIT must be 0 or 1"),
                ({"DUAL_ONLY": "yes"}, b"ORBITA_XHCI_DUAL_ONLY must be 0 or 1"),
            ]:
                with self.subTest(flags=flags):
                    env = {**defaults, **{f"ORBITA_XHCI_{k if k == "DUAL_ONLY" else k + "_AUDIT"}": v for k, v in flags.items()}}
                    result = subprocess.run(command, cwd=root, env=env, capture_output=True, timeout=3)
                    self.assertEqual((result.returncode, result.stdout), (2, b""))
                    self.assertEqual(result.stderr.strip(), reason)
                    self.assertEqual(list(root.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
