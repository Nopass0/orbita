"""Host checks for a silent QMP navigation clip. No network or site login."""
import json
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
import threading
from types import SimpleNamespace
import unittest

from web_recording import FrameStream, SharedQmp, recording, validate


class NavigationCapture(unittest.TestCase):
    def test_holds_real_pixels_during_delays_and_bounds_work(self):
        frames = []
        stream = FrameStream(frames.append, fps=4, limit_s=2)
        self.assertTrue(stream.sample(100., b"one"))
        self.assertTrue(stream.sample(100.25, b"two"))
        self.assertTrue(stream.sample(101., b"three"))
        self.assertFalse(stream.sample(500., b"late"))
        self.assertEqual(frames, [b"one"] + [b"two"] * 3 + [b"three"] * 4)
        with self.assertRaises(ValueError):
            stream.sample(499., b"earlier")

    def test_fixed_targets_only(self):
        normal = dict(watch_pages=True, origins=False, origin_site="youtube",
                      phone=False, proxy=None, ca=None, domain=[])
        for overrides in ({}, dict(watch_pages=False, origins=True, origin_site="twitch")):
            validate(SimpleNamespace(**{**normal, **overrides}))
        for name, value in (("watch_pages", False), ("origin_site", "both"),
                            ("origin_site", "other"), ("phone", True), ("proxy", "test"),
                            ("ca", "test.der"), ("domain", ["other.test"])):
            with self.subTest(name=name), self.assertRaises(ValueError):
                validate(SimpleNamespace(**{**normal, name: value}))

    def test_commands_never_share_a_pending_qmp_response(self):
        entered = threading.Event()
        release = threading.Event()
        order = []

        def call(name, value):
            order.append(name)
            if name == "first":
                entered.set()
                release.wait(2)
            order.append(value)

        channel = SharedQmp(SimpleNamespace(call=call))
        a = threading.Thread(target=channel.call, args=("first", 1))
        b = threading.Thread(target=channel.call, args=("second", 2))
        a.start()
        self.assertTrue(entered.wait(2))
        b.start()
        release.set()
        a.join(3)
        b.join(3)
        self.assertEqual(order, ["first", 1, "second", 2])

    @unittest.skipUnless(shutil.which("ffmpeg") and shutil.which("ffprobe"), "needs ffmpeg")
    def test_failed_navigation_still_has_a_silent_file_and_no_screen_dump(self):
        ready = threading.Event()

        def read(path):
            self.assertEqual(path.name, "screen.ppm")
            ready.set()
            return 1920, 1080, bytes(1920 * 1080 * 3)

        def dump(name, *, filename):
            self.assertEqual(name, "screendump")
            Path(filename).touch()

        with TemporaryDirectory() as work:
            out = Path(work)
            target = out / "navigation.mp4"
            with self.assertRaisesRegex(RuntimeError, "page failed"):
                with recording(SimpleNamespace(call=dump), out, read):
                    self.assertTrue(ready.wait(10))
                    raise RuntimeError("page failed")
            self.assertEqual(list(out.iterdir()), [target])
            info = json.loads(subprocess.check_output([
                "ffprobe", "-v", "error", "-show_streams", "-of", "json", str(target),
            ]))
            self.assertEqual([(s["codec_type"], s["codec_name"]) for s in info["streams"]],
                             [("video", "h264")])
            original = target.read_bytes()
            with self.assertRaises(FileExistsError):
                with recording(None, out, None):
                    self.fail("must refuse reuse")
            self.assertEqual(target.read_bytes(), original)

    @unittest.skipUnless(shutil.which("ffmpeg"), "needs ffmpeg")
    def test_wrong_display_is_not_published(self):
        got = threading.Event()

        def read(_):
            got.set()
            return 1024, 768, b""

        with TemporaryDirectory() as work:
            with self.assertRaisesRegex(RuntimeError, "could not record"):
                with recording(SimpleNamespace(call=lambda *a, **kw: None), work, read):
                    self.assertTrue(got.wait(5))
            self.assertEqual(list(Path(work).iterdir()), [])


if __name__ == "__main__":
    unittest.main()
