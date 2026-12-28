"""Validate the Album guest probe with synthetic logs and control positions."""
from contextlib import redirect_stdout
import io
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    probe = runpy.run_path(str(Path(__file__).with_name("qemu-apk-chooser.py")))
finally:
    sys.path.pop(0)


def audit(arm, count, calls, extra=""):
    if arm:
        lines = ["Orbita Phone ARM64 EL1", probe["arm_fixture"].READY]
    else:
        lines = ["UEFI entry reached", "android offloaded to AP worker 0"]
    for pid, n in enumerate(calls, 3):
        record = f"code=1440 calls={n} steps={n + 2}"
        lines.append(f"ARM64 APK EL0 {record}" if arm else
                     f"native: Android ring3 pid={pid} {record} elapsed_ms=7")
    with redirect_stdout(io.StringIO()):
        probe["audit"]("\r\n".join([*lines, extra]), arm, count)


class AlbumTests(unittest.TestCase):
    def test_before_install_link_cancel_and_review_must_not_run_an_extra_event(self):
        # Arbitrary call counts for the parser. Only the two camera requests
        # share a branch, and the picture result costs more than cancellation.
        events = (2, 11, 8, 9, 6, 7, 3, 7, 13)
        for arm in (True, False):
            for count in (0, 2, 3, 4, 5, 6, 7, 8, 9):
                with self.subTest(arm=arm, count=count):
                    audit(arm, count, events[:count])
                    with self.assertRaises((RuntimeError, ValueError)):
                        audit(arm, count, events[:count] + (4,))
            for wrong in (events[:8], events[:7] + (6, 13), events[:8] + (3,)):
                with self.subTest(arm=arm, wrong=wrong), self.assertRaises(RuntimeError):
                    audit(arm, 9, wrong)
            error = "ARM64 fault" if arm else "PANIC:"
            with self.assertRaises((RuntimeError, ValueError)):
                audit(arm, 9, events, error)

    def test_both_platforms_use_one_signed_album_and_the_same_local_media(self):
        release = probe["web"]["release"]
        for arm in (True, False):
            argv = ["probe", "--out", "tmp"] + (["--arm", "--cpus", "2"] if arm else [])
            callback = Mock()
            with patch.object(sys, "argv", argv), patch.dict(probe["camera"], run=callback):
                args = release["parse"](release["phone_arguments"]("test"))
                probe["run"](args)
            self.assertEqual(args.arm, arm)
            callback.assert_called_once_with(
                args, package=probe["apk"], installed="/home/user/Android/dev.orbita.album.apk",
                runner=probe["exercise"], seed="seed-apk-media")

    def test_buttons_reject_a_partial_layout_or_an_unrelated_patch_of_image(self):
        screen = bytearray(480 * 1040 * 3)

        def band(y):
            for row in range(y - 24, y + 24):
                at = 3 * (480 * row + 92)
                screen[at:at + 3] = bytes((24, 40, 76))

        band(384)
        band(446)
        self.assertIsNone(probe["buttons"](screen))
        band(563)
        self.assertIsNone(probe["buttons"](screen))
        band(508)
        self.assertEqual(probe["buttons"](screen), (384, 446, 508))


if __name__ == "__main__":
    unittest.main()
