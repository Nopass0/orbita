"""Check ARM sound probes on the 480x1040 portrait control deck."""
from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    audio = runpy.run_path(str(Path(__file__).with_name("qemu-arm-audio.py")))
finally:
    sys.path.pop(0)


def fill(frame, x0, y0, x1, y1):
    row = bytes([238]) * (3 * (x1 - x0))
    for y in range(y0, y1):
        start = 3 * (480 * y + x0)
        frame[start:start + len(row)] = row


def controls(sound):
    frame = bytearray([54]) * (480 * 1040 * 3)
    fill(frame, 260, 369, 330, 579)
    fill(frame, 374, sound, 441, 579)
    return frame


class ArmSoundTests(unittest.TestCase):
    def test_prompt_uses_the_correct_line_and_preserves_the_ink_threshold(self):
        frame = bytearray(480 * 1040 * 3)

        def green(y, count):
            start = (y * 480 + 10) * 3
            frame[start:start + 3 * count] = bytes((64, 209, 144)) * count

        for x in (14, 172, 330):
            fill(frame, x + 6, 114, x + 58, 124)
        green(158, 69)
        green(209, 69)
        self.assertFalse(audio["prompt"](frame))
        fill(frame, 218, 18, 241, 30)
        fill(frame, 19, 951, 296, 962)
        self.assertTrue(audio["mobile"]["terminal_content"](frame))
        self.assertFalse(audio["prompt"](frame))
        green(158, 90)
        self.assertFalse(audio["prompt"](frame))
        green(209, 70)
        self.assertTrue(audio["prompt"](frame))
        frame[:] = bytes(len(frame))
        green(209, 90)
        self.assertFalse(audio["prompt"](frame))
        green(158, 70)
        self.assertTrue(audio["prompt"](frame))

    def test_transport_requires_both_bars_or_a_filled_centre(self):
        frame = controls(447)
        self.assertTrue(audio["initial_level"](frame))
        self.assertFalse(audio["playing"](frame))
        self.assertFalse(audio["paused"](frame))
        fill(frame, 289, 176, 295, 197)
        self.assertFalse(audio["playing"](frame))
        fill(frame, 301, 176, 307, 197)
        self.assertTrue(audio["playing"](frame))
        self.assertFalse(audio["paused"](frame))
        fill(frame, 295, 182, 301, 191)
        self.assertTrue(audio["paused"](frame))
        self.assertFalse(audio["playing"](frame))

    def test_disconnected_change_requires_an_eighty_percent_level(self):
        before = controls(447)
        self.assertTrue(audio["raised_level"](controls(410), before))
        for edge in (369, 447, 518):
            self.assertFalse(audio["raised_level"](controls(edge), before))
        self.assertFalse(audio["raised_level"](controls(410), controls(410)))

    def test_obsolete_lower_pixels_do_not_identify_the_panel(self):
        frame = bytearray(480 * 1040 * 3)
        fill(frame, 395, 747, 398, 750)
        fill(frame, 299, 744, 302, 747)
        self.assertFalse(audio["panel"](frame))
        self.assertFalse(audio["panel"](bytes([255]) * len(frame)))


if __name__ == "__main__":
    unittest.main()
