from pathlib import Path
import runpy
import unittest

indicators = runpy.run_path(str(Path(__file__).with_name("qemu-bluetooth-settings.py")))["indicators"]


class BluetoothSettings(unittest.TestCase):
    def test_distinct_rows_are_visible_together_and_change_on_completion(self):
        w, h = 1280, 800
        frame = bytearray(w * h * 3)
        shot = (w, h, frame)

        def dot(y0, colour):
            for y in range(y0 - 3, y0 + 4):
                for x in range(459, 466):
                    i = (y * w + x) * 3
                    frame[i:i + 3] = bytes.fromhex(colour)

        dot(415, "8db8ff")
        with self.assertRaises(AssertionError):
            indicators(shot, False)
        dot(479, "4cc38a")
        self.assertEqual(indicators(shot, False), (462, 415))
        with self.assertRaises(AssertionError):
            indicators(shot, True)
        dot(415, "4cc38a")
        self.assertEqual(indicators(shot, True), (462, 415))
        with self.assertRaises(AssertionError):
            indicators(shot, False)
