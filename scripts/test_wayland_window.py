"""Verify the guest window proof checks the whole process lifecycle."""
from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).parent))
probe = runpy.run_path(str(Path(__file__).with_name("qemu-wayland-window.py")))
check = probe["check"]


def session(pid):
    return (f"desktop: load wayland pid={pid} mapping+image=3ms sdk_pages=0\r\n"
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

    def test_interactive_clickdot_requires_two_releases_and_nonzero_frame_delivery(self):
        message = ("linux: Wayland frame costs stop turns=101 active_ms=56 copy_ms=23 "
                   "commits=22 replaced=0 reused=21 bytes=59834368\n")
        log = (self.log.replace(probe["NAME"], probe["CLICK"]).replace("960x600", "1024x664")
               .replace("releases=0", "releases=2").replace("desktop job", message + "desktop job"))
        row, = check(log, 1, probe["CLICK"])
        self.assertEqual(row["render"]["reused"], 21)
        suffix = "copied_bytes=43705200 partial_commits=13"
        measured = log.replace("bytes=59834368", f"bytes=59834368 {suffix}")
        actual, = check(measured, 1, probe["CLICK"])
        self.assertEqual(actual["render"]["partial_commits"], 13)
        for bad in ["copied_bytes=43705200", "copied_bytes=0 partial_commits=0",
                    "copied_bytes=59834369 partial_commits=0", "copied_bytes=59834368 partial_commits=1",
                    "copied_bytes=43705200 partial_commits=22", "copied_bytes=43705200 partial_commits=0"]:
            with self.assertRaises(ValueError):
                check(measured.replace(suffix, bad), 1, probe["CLICK"])
        with self.assertRaises(ValueError):
            check(log, 1)
        for before, after in [("releases=2", "releases=1"), ("commits=22", "commits=2"),
                              ("turns=101", "turns=0"), ("bytes=59834368", "bytes=0"),
                              ("reused=21", "reused=222"), ("replaced=0", "replaced=bad")]:
            with self.assertRaises(ValueError):
                check(log.replace(before, after), 1, probe["CLICK"])

    def test_click_target_excludes_cursor_trail_and_wrong_coordinates(self):
        def spot(color):
            image = bytearray(3 * 64 * 64)
            for x in range(22, 43):
                for i in [3 * (64 * x + 32), 3 * (64 * 32 + x)]:
                    image[i:i+3] = bytes(color)
            return 64, 64, image

        dot = probe["dot"]
        self.assertIsNone(dot(spot([255, 255, 255]), (32, 32)))
        self.assertIsNone(dot(spot([22, 230, 230]), (38, 32)))
        result = dot(spot([22, 230, 230]), (32, 32))
        self.assertEqual(result["center"], [32, 32])
        self.assertEqual(result["pixels"], 41)
