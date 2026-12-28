"""Controls for the live folder desktop probe. No QEMU required."""
from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).parent))
probe = runpy.run_path(str(Path(__file__).with_name("qemu-wayland-folder.py")))
check, coverage = probe["check"], probe["coverage"]
UPDATE = "linux: Wayland view updated after pointer input\r\n"
HEADER = ("Orbita OS: UEFI entry reached\r\n"
          "Orbita OS: smp AP bring-up started_cpus=2 firmware_aps=1\r\n"
          "desktop: load wayland pid=5 mapping+image=10ms sdk_pages=0\r\n"
          "linux: Wayland mapped private root sdk=0 network=offline name=orb-folder elapsed_ms=25\r\n"
          "linux: Wayland desktop decorations negotiated\r\n"
          "linux: Wayland view presented 960x600 elapsed_ms=94\r\n"
          "desktop: native window opened wayland pid=5 mount_ms=96\r\n")
STOP = ("linux: Wayland stop elapsed_ms=4839 calls=93 timers=0 enosys=0 clients=1 "
        "protocol_errors=0 frames=3 releases=3 notices=0 last=none\r\n"
        "linux: Wayland frame costs stop turns=133 active_ms=43 copy_ms=12 commits=3 "
        "replaced=0 reused=2 bytes=6912000 copied_bytes=6912000 partial_commits=0\r\n")
EXIT = "desktop job wayland exit={} slices=134 pid=5 ap_ticks=0 ap_calls=0\r\n"
CLOSED = HEADER + 2 * UPDATE + STOP + EXIT.format(0)
REVOKED = HEADER + 2 * UPDATE + EXIT.format(125)


class FolderChecks(unittest.TestCase):
    def test_close_and_revoke_are_distinct(self):
        closed = check(CLOSED, "close", 2)
        self.assertEqual((closed["pid"], closed["calls"], closed["exit"]), (5, 93, 0))
        self.assertEqual(check(REVOKED, "revoke", 2)["exit"], 125)
        for log, mode in [(CLOSED, "revoke"), (REVOKED, "close"),
                          (CLOSED.replace("exit=0", "exit=125"), "revoke"),
                          (REVOKED.replace("exit=125", "exit=0"), "close")]:
            with self.assertRaises(ValueError):
                check(log, mode, 2)

    def test_one_offline_private_window_and_actual_clicks_required(self):
        for log, mode in [(CLOSED, "close"), (REVOKED, "revoke")]:
            for old, new in [
                ("name=orb-folder", "name=orb-other"), ("offline", "tcp"), ("sdk=0", "sdk=4"),
                ("sdk_pages=0", "sdk_pages=3"), ("pid=5 ap_ticks", "pid=7 ap_ticks"),
                ("pid=5 mount_ms", "pid=4 mount_ms"), ("firmware_aps=1", "firmware_aps=3"),
                ("slices=134", "slices=1"), ("960x600", "1x1"), (UPDATE, ""),
                ("elapsed_ms=25", "elapsed_ms=125"), (UPDATE, UPDATE * 2),
                (UPDATE, UPDATE + "PANIC: broken\r\n"), ("exit=", "exit=139"),
            ]:
                with self.subTest(mode=mode, old=old, new=new), self.assertRaises(ValueError):
                    check(log.replace(old, new, 1), mode, 2)
            with self.assertRaises(ValueError):
                check(log, mode, 4)

    def test_no_spliced_boot_or_reordered_log(self):
        for log in [CLOSED + CLOSED, CLOSED + EXIT.format(0),
                    UPDATE + HEADER + UPDATE + STOP + EXIT.format(0),
                    HEADER + STOP + 2 * UPDATE + EXIT.format(0),
                    HEADER + 2 * UPDATE + EXIT.format(0) + STOP,
                    HEADER + 2 * UPDATE + 2 * STOP + EXIT.format(0)]:
            with self.assertRaises(ValueError):
                check(log, "close", 2)

    def test_all_three_frames_must_be_real(self):
        for old, new in [
            ("calls=93", "calls=0"), ("enosys=0", "enosys=1"),
            ("protocol_errors=0", "protocol_errors=1"), ("frames=3", "frames=2"),
            ("releases=3", "releases=2"), ("commits=3", "commits=5"),
            ("replaced=0", "replaced=1"), ("copied_bytes=6912000", "copied_bytes=42"),
            ("partial_commits=0", "partial_commits=1"), ("last=none", "last=timeout"),
        ]:
            with self.subTest(old=old), self.assertRaises(ValueError):
                check(CLOSED.replace(old, new), "close", 2)

    def test_each_panel_has_its_own_color_and_extent(self):
        def frame(color, w, h):
            return (w, h, color.to_bytes(3, "big") * (w * h))

        for i, color in enumerate(probe["COLORS"]):
            panel = frame(color, 816, 262)
            self.assertAlmostEqual(coverage(panel, color), 1, delta=.02)
            self.assertEqual(coverage(panel, probe["COLORS"][i-1]), 0)
            self.assertLess(coverage(frame(color, 16, 16), color), .01)
            self.assertGreater(coverage(frame(color, 960, 600), color), 1.2)
