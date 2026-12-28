"""Exercise the independent scaled-region oracle without a running guest."""
import unittest

from paint_capture import check_capture


class CaptureTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        desktop = bytearray(1920 * 1080 * 3)
        layer = bytearray(640 * 416 * 4)
        for y in range(540):
            i = ((368 + y) * 1920 + 455) * 3
            desktop[i:i+2880:3] = (bytes(range(256)) * 4)[:960]
            desktop[i+1:i+2880:3] = bytes([y % 256]) * 960
        for y in range(360):
            i = (y + 28) * 640 * 4
            layer[i:i+2560:4] = bytes(((3 * x + 1) // 2) % 256 for x in range(640))
            layer[i+1:i+2560:4] = bytes([((3 * y + 1) // 2) % 256]) * 640
            layer[i+3:i+2560:4] = b"\xff" * 640
        cls.frame = (1920, 1080, bytes(desktop))
        cls.layer = bytes(layer)
        cls.blank = bytes(len(layer))

    def test_exact_source_and_downscaled_foreground(self):
        self.assertEqual(check_capture(self.blank, self.layer, self.frame, (960, 540)),
                         dict(origin=[455, 368], layer=[640, 360], matched_pixels=206976))

    def test_corrupt_interior_or_margin_or_alpha(self):
        for offset in (600_000, 640 * 32 * 4 + 3, 0):
            changed = bytearray(self.layer)
            changed[offset] ^= 1
            with self.assertRaises(ValueError):
                check_capture(self.blank, changed, self.frame, (960, 540))

    def test_wrong_source_or_modified_background(self):
        for background, size in ((self.layer, (960, 540)), (self.blank, (15, 12))):
            with self.assertRaises(ValueError):
                check_capture(background, self.layer, self.frame, size)


if __name__ == "__main__":
    unittest.main()
