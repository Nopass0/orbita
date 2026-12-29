"""Exact detector checks, independent of host timing and external screenshots."""
from pathlib import Path
import random
import runpy
import unittest

TELEGRAM = runpy.run_path(str(Path(__file__).with_name("elf_telegram.py")))
detect = TELEGRAM["welcome_button"]
blue_flags = TELEGRAM["_blue_flags"]
BLUE = bytes([69, 102, 170])


def put(frame, x, y, colour):
    width, height, rgb = frame
    assert 0 <= x < width and 0 <= y < height
    i = (y * width + x) * 3
    rgb[i:i+3] = colour


def panel(width=760, height=420):
    return width, height, bytearray([220]) * (3 * width * height)


def button(frame, left=267, top=303, size=216, thickness=36, colour=BLUE):
    width, height, rgb = frame
    assert left % 3 == size % 3 == 0
    assert left + size < width and top + thickness < height
    x, y = left + size // 2, top + (thickness - 1) // 2
    for row in range(top, top + thickness):
        start = (row * width + left) * 3
        rgb[start:start+3*size] = colour * size
    for dx in (-1.15, -0.8, 0.8, 1.15):
        put(frame, x + int(size * dx), y - size, BLUE)
    return x, y, size


class Welcome(unittest.TestCase):
    def test_all_rgb_triples_match_the_scalar_thresholds(self):
        # Hold red and blue fixed, vary green in the 256 lanes. The three
        # scalar predicate tables cover all 2**24 colours without a slow
        # Python loop over the full Cartesian product.
        def flags(test):
            return int.from_bytes(bytes(128 if test(g) else 0 for g in range(256)), "little")

        red = [flags(lambda g: 4 <= r <= 120 and g > r + 32) for r in range(256)]
        green = flags(lambda g: 102 <= g <= 205)
        blue = [flags(lambda g: 170 <= b <= 255 and b > g + 22) for b in range(256)]
        row = bytearray(9 * 256)
        row[1::9] = bytes(range(256))
        for r, red_flags in enumerate(red):
            row[0::9] = bytes([r]) * 256
            for b, allowed in enumerate(blue):
                row[2::9] = bytes([b]) * 256
                self.assertEqual(blue_flags(row, 0, 256, 9), (red_flags & green & allowed).to_bytes(256, "little"))

    def test_stride_ends_at_the_last_pixel_in_each_row(self):
        rng = random.Random(1701)
        for width in (260, 261, 262, 1919, 1920, 1921, 3840):
            line = 3 * width
            data = rng.randbytes(3 * line)
            expected = bytearray()
            for i in range(line, line * 2, 9):
                r, g, b = data[i:i+3]
                ok = 4 <= r <= 120 and 102 <= g <= 205 and 170 <= b <= 255 and b > g + 22 and g > r + 32
                expected.append(128 if ok else 0)
            self.assertEqual(blue_flags(data, line, len(expected), 9), expected)

    def test_exact_geometry_and_row_major_order_for_multiple_buttons(self):
        for width in (1440, 1441, 1442):
            frame = panel(width, 600)
            first = button(frame, 270, 271)
            second = button(frame, 960, 271)
            for kind in (bytes, bytearray, memoryview):
                self.assertEqual(detect((width, 600, kind(frame[2]))), first)
            # An earlier row wins regardless of the column.
            earlier = button(frame, 960, 219)
            self.assertEqual(detect(frame), earlier)
            x, y, size = earlier
            put(frame, x + int(1.15 * size), y - size, b"\xff" * 3)
            self.assertEqual(detect(frame), first)
            x, y, size = first
            put(frame, x - size // 2 - size // 20, y, bytes([220, 219, 220]))
            self.assertEqual(detect(frame), second)

    def test_vertical_walk_excludes_the_centre_between_horizontal_samples(self):
        frame = panel()
        expected = button(frame)
        x, y, size = expected
        side = x - size // 2 + size // 5
        self.assertNotEqual(side % 3, 0)
        put(frame, side, y, b"\0" * 3)
        self.assertEqual(detect(frame), expected)
        put(frame, side, y + 1, b"\0" * 3)
        self.assertIsNone(detect(frame))

    def test_thresholds_and_oversized_runs_never_accept_a_partial_button(self):
        for size, thickness, accepted in [(72, 10, False), (75, 10, True), (216, 24, False),
                                          (216, 42, False), (519, 81, True), (522, 81, False)]:
            frame = panel(1600, 780)
            result = button(frame, 531, 620, size, thickness)
            self.assertEqual(detect(frame), result if accepted else None)
        for colour, accepted in [(BLUE, True), (bytes([4, 205, 228]), True),
                                 (bytes([3, 205, 228]), False), (bytes([4, 205, 227]), False),
                                 (bytes([70, 102, 170]), False), (bytes([120, 205, 255]), True)]:
            frame = panel()
            result = button(frame, colour=colour)
            self.assertEqual(detect(frame), result if accepted else None)

    def test_no_tail_wrap_and_no_detection_for_invalid_or_truncated_geometry(self):
        for w in (760, 761, 762):
            frame = panel(w)
            frame[2][:] = BLUE * (w * 420)
            self.assertIsNone(detect(frame))
        w, h, rgb = panel()
        for bad in ((w, h, rgb[:-1]), (w, h, rgb + b"x"), (259, h, rgb), (w, 159, rgb),
                    (3841, h, rgb), (w, 2161, rgb)):
            self.assertIsNone(detect(bad))


if __name__ == "__main__":
    unittest.main()
