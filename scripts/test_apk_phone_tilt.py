"""Guest geometry and stale-mode rejection without an emulator."""
import unittest

import apk_phone_tilt as tilt


class Tilt(unittest.TestCase):
    def test_every_physical_corner_and_tap_pixel_maps_both_ways(self):
        for angle in (0, 90, 270):
            w, h = tilt.size(angle)
            frame = bytearray(480 * 1040 * 3)
            points = [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1), (133, 209)]
            for i, p in enumerate(points):
                x, y = tilt.physical(angle, *p)
                frame[3 * (480 * y + x)] = i + 1
            img = tilt.logical(bytes(frame), angle)
            self.assertEqual(img.size, (w, h))
            for i, p in enumerate(points):
                self.assertEqual(img.getpixel(p), (i + 1, 0, 0))
            with self.assertRaises(ValueError):
                tilt.physical(angle, w, 0)
            with self.assertRaises(ValueError):
                tilt.physical(angle, 0, h)
        with self.assertRaises(ValueError):
            tilt.logical(b"", 0)
        with self.assertRaises(ValueError):
            tilt.size(12)

    def test_a_previous_frame_cannot_acknowledge_the_new_pose(self):
        marker = "ARM64 panel rot=90 fps=60\n"
        frame = "ARM64 phone scanout=1040x480 presented\n"
        self.assertTrue(tilt.presented(marker + frame, 90))
        self.assertFalse(tilt.presented(frame + marker, 90))
        self.assertFalse(tilt.presented(marker + frame, 270))
        self.assertFalse(tilt.presented(marker + frame.replace("1040x480", "480x1040"), 90))
        self.assertTrue(tilt.presented("Orbita OS: head 0 480x1040 at 0,0 rot=0 scale=1\n"
                                       "Orbita OS: phone scanout=480x1040 presented", 0))
