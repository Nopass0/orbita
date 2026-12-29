"""Offline checks for a release desktop without an external system catalog."""
from pathlib import Path
import runpy
from types import SimpleNamespace
import unittest
from unittest.mock import patch

DRIVER = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-source.py")))
BOOT = """Orbita OS: UEFI entry reached
desktop: load wayland pid=2 mapping+image=5ms sdk_pages=0
desktop: native window opened wayland pid=2 mount_ms=1381
desktop job wayland exit=0 slices=636 pid=2 ap_ticks=0 ap_calls=0
"""


class DesktopSource(unittest.TestCase):
    def test_only_one_complete_release_job(self):
        verify = DRIVER["verify_release"]
        row = verify(BOOT, .35)
        self.assertEqual((row["pid"], row["mount_ms"], row["exit"]), (2, 1381, 0))
        self.assertEqual(verify(BOOT.replace("\n", "\r\n"), .35), row)
        for ratio in (0, .012, 1.01, float("nan")):
            with self.assertRaises(ValueError):
                verify(BOOT, ratio)
        for line in BOOT.splitlines(keepends=True):
            for bad in (BOOT.replace(line, ""), BOOT + line):
                with self.assertRaises(ValueError):
                    verify(bad, .35)
        for marker in ("desktop: builtin terminal", "source-window: pid=2", "linux: Wayland stop",
                       "desktop: files source queued pid=2", "native: Linux ring3 pid=1",
                       "packages: read on demand bytes=42", "shell-clock: direct", "Exception Type"):
            with self.subTest(marker=marker), self.assertRaises(ValueError):
                verify(BOOT + marker, .35)
        for old, new in (("pid=2 mount", "pid=4 mount"), ("sdk_pages=0", "sdk_pages=1"),
                         ("exit=0", "exit=125"), ("slices=636", "slices=0"), ("pid=2", "pid=0")):
            with self.assertRaises(ValueError):
                verify(BOOT.replace(old, new), .35)

    def test_module_presence_and_absence_of_both_applications(self):
        donor = bytes(16) + bytes([2, 0, 0, 0, 7, 0, 0, 0]) + b"xyexample"
        modules = [b"linker", b"libc", b"ffi", b"wl"]
        efi = b"/".join([*modules, b"reader"])
        verify = DRIVER["verify_payload"]
        verify(efi, b"client", donor, modules, b"reader")
        for bad in (efi + b"client", efi + b"example", efi + b"ffi", efi[:-1], efi[1:]):
            with self.assertRaises(ValueError):
                verify(bad, b"client", donor, modules, b"reader")

    @patch("subprocess.run")
    def test_only_explicit_absence_is_accepted(self, call):
        for code, output, err in ((0, b"", b""), (1, b"", b""), (3, b"dir", b""), (3, b"", b"bad")):
            call.return_value = SimpleNamespace(returncode=code, stdout=output, stderr=err)
            with self.assertRaises(ValueError):
                DRIVER["no_external_system"]("verify", "disk.img")
        call.return_value = SimpleNamespace(returncode=3, stdout=b"", stderr=b"")
        DRIVER["no_external_system"]("verify", "disk.img")
