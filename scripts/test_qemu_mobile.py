"""Exercise the phone smoke checks with synthetic RGB frames."""
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    phone = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
finally:
    sys.path.pop(0)


def screen(value):
    return bytearray([value]) * (3 * phone["WIDTH"] * phone["HEIGHT"])


def paint(rgb, region, *levels):
    left, top, right, bottom = phone[region]
    row = b"".join(bytes([levels[x % len(levels)]]) * 3 for x in range(right - left))
    for y in range(top, bottom):
        start = 3 * (phone["WIDTH"] * y + left)
        rgb[start:start + len(row)] = row


class MobileTests(unittest.TestCase):
    def test_home_release_shares_one_report_with_the_lift(self):
        device = object.__new__(phone["Phone"])
        device.qmp = Mock()
        device.settle = Mock()
        with patch("time.sleep"):
            device.swipe_home()
        device.settle.assert_called_once_with()
        calls = device.qmp.call.call_args_list
        self.assertEqual(len(calls), 3)
        self.assertTrue(all(call.args == ("input-send-event",) for call in calls))
        self.assertEqual(calls[1].kwargs["events"][0]["data"], {"button": "left", "down": True})
        events = calls[2].kwargs["events"]
        self.assertEqual([event["type"] for event in events], ["abs", "abs", "btn"])
        self.assertEqual(events[1]["data"], {"axis": "y", "value": round(650 * 32767 / 1040)})
        self.assertEqual(events[-1]["data"], {"button": "left", "down": False})

    def test_brightness_uses_fill_position_and_the_independent_sound_rail(self):
        for top, base, volume, backdrop, full, dim in (
            (239, 238, 234, 70, True, False),
            (248, 248, 246, 211, True, False),
            (36, 144, 141, 42, False, True),
            (144, 144, 141, 42, False, False),  # uniformly dimmed, no level change
            (36, 144, 38, 42, False, False),   # moved the sound slider too
            (20, 20, 20, 20, False, False),
            (245, 245, 245, 245, False, False),
        ):
            with self.subTest(top=top, base=base, volume=volume):
                rgb = screen(backdrop)
                paint(rgb, "LEVEL_TOP", top)
                paint(rgb, "LEVEL_BASE", base)
                paint(rgb, "VOLUME_TOP", volume)
                self.assertEqual(phone["brightness_at"](rgb, dimmed=False), full)
                self.assertEqual(phone["brightness_at"](rgb, dimmed=True), dim)

    def test_matching_empty_centre_does_not_mean_the_terminal_returned(self):
        reference = screen(20)
        regions = ("TERMINAL_TITLE", "TERMINAL_TEXT", "TERMINAL_KEYS")
        for region in regions:
            paint(reference, region, 20, 225)
        self.assertTrue(phone["returned_to_terminal"](reference, reference))
        settings = screen(20)
        self.assertEqual(phone["fraction"](settings, reference, phone["GRID"]), 0)
        self.assertFalse(phone["returned_to_terminal"](settings, reference))
        for region in regions:
            with self.subTest(region=region):
                other = reference.copy()
                paint(other, region, 20)
                self.assertFalse(phone["terminal_content"](other))
                paint(other, region, 225, 20)
                self.assertTrue(phone["terminal_content"](other))
                self.assertFalse(phone["returned_to_terminal"](other, reference))

    def test_one_boot_and_no_exceptions_for_both_phone_scenarios(self):
        boot = "UEFI entry reached\n"
        phone["verify_boot"](boot)
        for log in ("", boot * 2, boot + "PANIC:", boot + "Exception Type"):
            with self.subTest(log=log), self.assertRaises(RuntimeError):
                phone["verify_boot"](log)


if __name__ == "__main__":
    unittest.main()
