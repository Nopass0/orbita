"""Checks on offline window, process identity and files from cold mounts."""
from pathlib import Path
import runpy
import subprocess
import unittest
from unittest.mock import patch


probe = runpy.run_path(str(Path(__file__).with_name("qemu-telegram-folder.py")))
CHECK = probe["check"]
REGISTRATIONS = probe["registration_files"]

CLEAN = """UEFI entry reached
desktop: load telegram pid=3 mapping+image=6ms
desktop: native window opened telegram pid=3 mount_ms=23
linux: Telegram demand inventory requests=1
linux: Telegram demand loading requests=2
linux: Telegram demand mapped requests=3
linux: Telegram mapped private root sdk=0 network=offline elapsed_ms=3
linux: Telegram demand first requests=4
linux: Telegram first elapsed_ms=8 calls=9 timers=5 enosys=0 clients=1 protocol_errors=0 frames=1
linux: Wayland view presented x=1
linux: Wayland view updated after pointer input
linux: Telegram demand stop requests=6
linux: Telegram stop elapsed_ms=21 calls=85 timers=50 enosys=0 clients=2 protocol_errors=0 frames=10
desktop job telegram exit=0 slices=5 pid=3 ap_ticks=0
"""


class Folder(unittest.TestCase):
    def test_clean_launch(self):
        data = CHECK(CLEAN)
        self.assertEqual(data["pid"], 3)
        self.assertEqual(data["stop"], dict(elapsed_ms=21, calls=85, frames=10))
        self.assertTrue(data["demand"])

    def test_no_fallback_crash_duplicate_pid_or_network(self):
        for old, new in (
            ("load telegram pid=3", "load telegram pid=4"),
            ("slices=5 pid=3", "slices=7 pid=1"),
            ("exit=0", "exit=139"),
            ("frames=10", "frames=1"),
            ("protocol_errors=0", "protocol_errors=1"),
            ("network=offline", "network=tcp"),
            ("enosys=0", "enosys=1"),
            ("after pointer input", "without input"),
            ("UEFI entry reached", "UEFI entry reached\nUEFI entry reached"),
            ("slices=5", "slices=5 pid=3\ndesktop job telegram exit=0 slices=5"),
            ("requests=1", "requests=1\nlinux: verified profile=telegram "),
        ):
            with self.subTest(new=new), self.assertRaises(ValueError):
                CHECK(CLEAN.replace(old, new, 1))

    @staticmethod
    def check_files(first, second, payload=b"data"):
        listing = iter((first, payload, second, payload))

        def run(args, **options):
            return subprocess.CompletedProcess(args, 0, next(listing), b"")

        with patch("subprocess.run", side_effect=run):
            return REGISTRATIONS("verifier", Path("test.img"))

    def test_both_complete_registrations_are_required(self):
        name = b"org.telegram.desktop._" + b"1" * 32
        app, service = name + b".desktop\0", name + b".service\0"
        result = self.check_files(app, service)
        self.assertEqual(result["desktop"], {"name_bytes": len(app) - 1, "file_bytes": 4})
        self.assertNotIn("11111", str(result))
        for one, two, data in [
            (app[:56] + b"\0", service, b"x"),
            (app, service.replace(b"1", b"2"), b"x"),
            (app, service + service, b"x"),
            (app, service[:-1], b"x"),
            (app, service, b""),
            (app.replace(b"1", b"/"), service, b"x"),
        ]:
            with self.subTest(one=one, two=two), self.assertRaises(ValueError):
                self.check_files(one, two, data)


if __name__ == "__main__":
    unittest.main()
