"""Verify the guest window proof checks the whole process lifecycle."""
from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).parent))
probe = runpy.run_path(str(Path(__file__).with_name("qemu-wayland-window.py")))
check = probe["check"]


def session(pid):
    return (f"desktop: load wayland pid={pid} mapping+image=3ms warm=0 sdk_pages=0\r\n"
            f"{probe['MAPPED']}82\r\n"
            "linux: Wayland desktop decorations negotiated\r\n"
            "linux: Wayland view presented 960x600 elapsed_ms=208\r\n"
            f"desktop: native window opened wayland pid={pid} mount_ms=339\r\n"
            "linux: Wayland stop elapsed_ms=910 calls=803 timers=232 enosys=0 clients=1 "
            "protocol_errors=0 frames=22 releases=0 notices=0 last=none\r\n"
            f"desktop job wayland exit=0 slices=43 pid={pid} ap_ticks=0 ap_calls=0\r\n")


class WindowChecks(unittest.TestCase):
    def setUp(self):
        self.entry = "Orbita OS: UEFI entry reached\r\n"
        self.log = self.entry + session(42)

    def test_two_independent_processes(self):
        rows = check(self.log + session(43), 2)
        self.assertEqual([row["pid"] for row in rows], [42, 43])
        self.assertEqual((rows[0]["frames"], rows[0]["first_ms"]), (22, 208))

    def test_window_must_have_private_pages_one_launch_and_a_clean_exit_per_pid(self):
        for bad in [self.log * 2, self.log + session(42), self.log + self.entry + session(43),
                    self.log + session(43).replace("slices=43 pid=43", "slices=43 pid=42"),
                    self.log + session(43).replace("opened wayland pid=43", "opened wayland pid=98")]:
            with self.assertRaises(ValueError):
                check(bad, 2)
        for text in probe["BAD"]:
            with self.assertRaises(ValueError):
                check(self.log + text, 1)
        for before, after in [
            ("sdk_pages=0", "sdk_pages=4096"), ("sdk=0", "sdk=1"),
            ("exit=0", "exit=1"), ("network=offline", "network=tcp"),
            ("frames=22", "frames=1"), ("960x600", "720x500"),
            ("elapsed_ms=208", "elapsed_ms=999"), ("enosys=0", "enosys=1"),
            ("errors=0", "errors=1"), ("last=none", "last=error"), ("clients=1", "clients=0"),
            ("timers=232", "timers=0"), ("calls=803", "calls=0"),
        ]:
            with self.subTest(before=before), self.assertRaises(ValueError):
                check(self.log.replace(before, after), 1)
