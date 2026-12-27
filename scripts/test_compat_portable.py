"""Guard offline deployment assertions against false positives or unverified bytes."""
from pathlib import Path
import runpy
from subprocess import CompletedProcess
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

HERE = Path(__file__).parent
with patch.object(sys, "path", [str(HERE), *sys.path]):
    portable = runpy.run_path(str(HERE / "qemu-compat-portable.py"))


class PortableFixture(unittest.TestCase):
    def test_personal_copy_requires_the_entire_imported_console_plan(self):
        class Disk:
            def persisted(self, path):
                self.path = path
                return self.data

        disk = Disk()
        for header in (b"\x7fELF", b"ORBIMG\x01\x01", b"ORBIMG\x02\x01"):
            disk.data = header.ljust(29612, b"\0")
            with self.assertRaises(RuntimeError):
                portable["native_copy"](disk)
            self.assertEqual(disk.path, "Portable/gunzip.orbimg")

    def test_only_an_explicit_missing_file_is_accepted(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "serial.log").write_text("UEFI entry reached\n")
            for code in (0, 1, 2, 4, -1):
                with patch("subprocess.run", return_value=CompletedProcess([], code)):
                    with self.assertRaises(RuntimeError):
                        portable["absent"](root, root / "verifier", portable["PE"])
            with patch("subprocess.run", return_value=CompletedProcess([], 3)) as read:
                portable["absent"](root, root / "verifier", portable["PE"])
                self.assertEqual(read.call_args.args[0], [
                    root / "verifier", "read", root / "disk.img", "/home/user/Portable/xxd.exe",
                ])

    def test_invalid_deb_is_blocked_before_seeding(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "wrong.deb"
            source.write_bytes(b"x" * 95068)
            with self.assertRaises(ValueError):
                portable["prepare"](root, source, root / "xxd")
            self.assertFalse((root / "input.deb").exists())
            self.assertFalse((root / "gunzip").exists())

    def test_unconfirmed_execution_fails_even_on_a_clean_shutdown(self):
        with TemporaryDirectory() as tmp:
            desktop = portable["Desktop"].__new__(portable["Desktop"])
            desktop.serial = Path(tmp) / "serial.log"
            desktop.serial.write_text("UEFI entry reached\n")
            desktop.no_worker()
            for marker in ("compat offloaded to AP worker", "native: Linux ring3", "native: Windows ring3"):
                desktop.serial.write_text(f"UEFI entry reached\n{marker}\n")
                with self.assertRaises(RuntimeError):
                    desktop.no_worker()
