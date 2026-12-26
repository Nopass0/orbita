"""Check guest controls without a VM, network or third-party site data."""
from pathlib import Path
from unittest import TestCase, main
from unittest.mock import patch

from web_actions import CRATES, PYPI, complete, controls_visible, delta, probe, search_line, viewport


def frame(mobile, page, active):
    width, height = (480, 1040) if mobile else (1920, 1080)
    img = width, height, bytearray(b"\xec" * width * height * 3)
    x, y, w, _ = viewport(img)

    def fill(left, top, columns, rows, rgb):
        for row in range(y + top, y + top + rows):
            offset = (row * width + left + x) * 3
            img[2][offset:offset + columns * 3] = rgb * columns

    if page == PYPI:
        blue = b"\x00\x6d\xad"
        fill(0, 0, w, 80, blue)
        if mobile:
            fill(20, 525 if active else 407, 440, 3, blue)
        else:
            fill(180 if active else 30, 370, 120, 3, blue)
        if active:
            fill(60, 680 if mobile else 420, 160, 14, bytes(3))
    elif page == CRATES:
        end = 456 if mobile else 750
        fill(w - end, 205, end * 2 - w, 34, b"\xff\xff\xff")
        fill(end - 44, 205, 44, 34, b"\xff\xc9\x33")
        if active:
            fill(w - end + 16, 215, 34, 13, bytes(3))
    return img


class ActionTests(TestCase):
    def test_hover_shadow_is_allowed_but_a_solid_masthead_is_not(self):
        from web_actions import pypi_line
        shot = frame(False, PYPI, True)
        x, y, _, _ = viewport(shot)
        for row in range(y + 360, y + 370):
            i = 3 * (row * shot[0] + x + 180)
            shot[2][i:i+360] = bytes([225]) * 360
        self.assertIsNotNone(pypi_line(shot, True))
        for row in range(y + 360, y + 370):
            i = 3 * (row * shot[0] + x + 180)
            shot[2][i:i+360] = b"\x00\x6d\xad" * 120
        self.assertIsNone(pypi_line(shot, True))

    @patch("web_actions.time.sleep")
    def test_roundtrip_between_two_distinct_tabs(self, _):
        for mobile in (True, False):
            closed = frame(mobile, PYPI, False)
            opened = frame(mobile, PYPI, True)
            shots = iter((closed, closed, frame(mobile, "", False), opened, closed))
            taps, keys = [], []
            report = probe(PYPI, Path("."), lambda _: next(shots),
                           lambda *point: taps.append(point), lambda *k: keys.append(k))
            if mobile:
                self.assertEqual(taps[1:], [(43, 955)])
                self.assertEqual(keys, [("home",)])
            else:
                self.assertEqual(keys, [("home",), ("alt", "left")])
            self.assertGreater(report["opened"], 250)
            self.assertEqual(report["opened"], report["restored"])
            self.assertEqual(len(taps), 2 if mobile else 1)

    @patch("web_actions.time.sleep")
    def test_search_stays_within_the_page_and_does_not_submit(self, _):
        for mobile in (True, False):
            initial = frame(mobile, CRATES, False)
            typed = frame(mobile, CRATES, True)
            shots = iter((initial, typed, typed, initial))
            taps, keys = [], []
            report = probe(CRATES, Path("."), lambda _: next(shots),
                           lambda *p: taps.append(p), lambda *k: keys.append(k))
            self.assertEqual(taps, [(240, 269) if mobile else (932, 535)])
            self.assertEqual(keys, [(c,) for c in "serde"] + [("ctrl", "a"), ("backspace",)])
            self.assertEqual(report["remaining"], 0)

    def test_script_completion_requires_a_painted_control(self):
        for mobile in (True, False):
            for url in (CRATES, PYPI):
                with self.subTest(mobile=mobile, url=url):
                    self.assertFalse(controls_visible(url, frame(mobile, "", False)))
                    self.assertTrue(controls_visible(url, frame(mobile, url, False)))
        self.assertFalse(complete(32, 90, 31, True, None))
        self.assertFalse(complete(60, 90, 31, True, 59.5))
        self.assertTrue(complete(61, 90, 31, True, 59.5))
        self.assertTrue(complete(91, 90, 31, True, None))
        self.assertFalse(complete(9, 90, None, True, 2))
        self.assertTrue(complete(32, 90, 31, False, None))

    def test_unrecognized_pages_are_never_tapped(self):
        blank = frame(True, "", False)
        with self.assertRaises(ValueError):
            search_line(blank)
        for url in ("https://example.com/", PYPI, CRATES):
            with self.assertRaises((RuntimeError, ValueError)):
                probe(url, Path("."), lambda _: blank, self.fail, self.fail)
        with self.assertRaises(ValueError):
            viewport((640, 480, b""))
        with self.assertRaises(ValueError):
            delta(blank, frame(False, "", False), (0, 0, 1, 1))

    @patch("web_actions.time.sleep")
    @patch("web_actions.time.monotonic", side_effect=(0, 1, 25))
    def test_unchanged_page_is_a_failure(self, *_):
        initial = frame(False, PYPI, False)
        with self.assertRaisesRegex(RuntimeError, "did not update"):
            probe(PYPI, Path("."), lambda _: initial, lambda *_: None, self.fail)


if __name__ == "__main__":
    main()
