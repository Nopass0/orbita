"""The toolbar probe must reject flat bars, absent controls and tap-through."""
from types import SimpleNamespace
from unittest import TestCase, main

from web_toolbar import covered_link, underlay


def frame(stripe=True, address=True):
    w, h = 480, 1040
    data = bytearray(w * h * 3)
    if stripe:
        for y in range(915, 925):
            i = y * w * 3
            data[i:i + w * 3] = bytes((20, 73, 96)) * w
        for y in range(925, 990):
            i = y * w * 3
            data[i:i + w * 3] = bytes((48, 224, 191)) * w
            if address:
                data[i + 80 * 3:i + 400 * 3] = bytes((23, 67, 84)) * 320
    return w, h, bytes(data)


class ToolbarTests(TestCase):
    def test_toolbar_and_page_coexist_in_the_same_band(self):
        underlay(frame())
        with self.assertRaisesRegex(RuntimeError, "stripe"):
            underlay(frame(stripe=False))
        with self.assertRaisesRegex(RuntimeError, "address"):
            underlay(frame(address=False))

    def test_matching_flat_stripe_is_not_an_underlay(self):
        w, h, pixels = frame()
        data = bytearray(pixels)
        data[915 * w * 3:925 * w * 3] = bytes((49, 225, 192)) * w * 10
        with self.assertRaisesRegex(RuntimeError, "flattened"):
            underlay((w, h, data))

    def test_page_must_reach_both_sides_of_the_phone(self):
        w, h, pixels = frame()
        data = bytearray(pixels)
        for y in range(940, 965):
            i = (y * w + 460) * 3
            data[i:i + 60] = bytes(60)
        with self.assertRaisesRegex(RuntimeError, "stripe"):
            underlay((w, h, data))
        with self.assertRaisesRegex(RuntimeError, "480x1040"):
            underlay((w, 720, data))

    def test_tapping_a_control_must_not_navigate_or_reload(self):
        covered_link(SimpleNamespace(seen=["/coast"]))
        for extra in ["/pier", "/coast", "/arrival"]:
            with self.assertRaisesRegex(RuntimeError, "link"):
                covered_link(SimpleNamespace(seen=["/coast", extra]))


if __name__ == "__main__":
    main()
