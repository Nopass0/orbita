"""Check the media smoke's sampling region without starting QEMU."""
from pathlib import Path
import runpy
import unittest
import tempfile
import wave

media = runpy.run_path(str(Path(__file__).with_name("qemu-media-ui.py")))
picture, changed = media["picture"], media["changed"]


class MediaTests(unittest.TestCase):
    def test_pcm_before_video_does_not_pass_a_silent_playback(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "cue.wav"
            with wave.open(str(path), "wb") as stream:
                stream.setparams((2, 2, 48000, 0, "NONE", ""))
                stream.writeframes(b"\x10\x01"*9000 + b"\0"*32000)
            media["check_wave"](path)
            end = path.stat().st_size
            with self.assertRaises(AssertionError):
                media["check_wave"](path, (end-32000, end))

    def test_line_out_rejects_empty_and_silent_dma(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "capture.wav"
            for block in (b"", b"\0" * 20000, b"\x10\x01" * 10000):
                with wave.open(str(path), "wb") as stream:
                    stream.setparams((2, 2, 48000, 0, "NONE", ""))
                    stream.writeframes(block)
                if any(block):
                    media["check_wave"](path)
                else:
                    with self.assertRaises(AssertionError):
                        media["check_wave"](path)

    def test_video_excludes_chrome_timeline_and_background(self):
        screen = bytearray(1920 * 1080 * 3)

        def sample():
            return picture(screen, *media["VIDEO"])

        def paint(x, y):
            i = (y * 1920 + x) * 3
            screen[i:i + 3] = bytes((180, 120, 80))

        before = sample()
        self.assertEqual(len(before), 540 * 273 * 3)
        for p in [(440, 320), (940, 276), (970, 698), (1020, 762)]:
            paint(*p)
        self.assertEqual(before, sample())
        paint(960, 450)
        self.assertEqual(changed(before, sample()), 3)

    def test_motion_requires_visible_change(self):
        self.assertEqual(changed(b"\x00\x04\x20", b"\x08\x06\x19"), 0)
        self.assertEqual(changed(b"\x00\x00\x20", b"\x09\x00\x16"), 2)
        with self.assertRaises(AssertionError):
            changed(b"\x00", b"")


if __name__ == "__main__":
    unittest.main()
