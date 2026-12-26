"""Synthetic checks of the guest screen observer. No network or video codec."""
from unittest import TestCase, main

from web_playback import chart_transport, transport, thumb


class PlaybackTests(TestCase):
    @staticmethod
    def picture(pillars, position):
        w, h = 720, 540
        rgb = bytearray(b"\x22" * w * h * 3)

        def draw(x, y, width, height, value):
            for line in range(y, y + height):
                i = (line * w + x) * 3
                rgb[i:i+width*3] = bytes([value]) * (width * 3)

        draw(120 - pillars, 80, 480 + 2 * pillars, 360, 0)
        draw(120, 80, 480, 360, 255)
        draw(360, 270, 10, 10, 0)
        draw(126 - pillars, 396, 468 + 2 * pillars, 38, 22)
        draw(170, 413, 225, 5, 233)
        draw(position - 10, 409, 21, 13, 246)
        return w, h, rgb

    def test_play_button_and_handle_use_the_full_viewport(self):
        for bars in (0, 80):
            for x in (180, 260, 470):
                frame = self.picture(bars, x)
                box = transport(frame)
                self.assertEqual(box, (120 - bars, 600 + bars, 415))
                self.assertEqual(thumb(frame, box), x)

    def test_hls_chart_requires_all_six_bars_and_accounts_for_pillars(self):
        w, h = 720, 540
        rgb = bytearray(b"\x22" * (3 * w * h))
        chart = b"".join(bytes.fromhex(c) * 80 for c in
                         ("ff0000", "00ff00", "ffff00", "0000ff", "ff00ff", "00ffff"))
        row = bytes(3 * 80) + chart + bytes(3 * 80)
        for y in range(80, 400):
            i = (y * w + 40) * 3
            rgb[i:i+len(row)] = row
        self.assertEqual(chart_transport((w, h, rgb)), (40, 680, 375))
        rgb[:] = rgb.replace(bytes.fromhex("ff0000"), bytes.fromhex("ff00ff"))
        self.assertIsNone(chart_transport((w, h, rgb)))

    def test_blank_pages_and_missing_controls_are_not_frames(self):
        for colour in (0, 255):
            frame = 480, 1040, bytes([colour]) * (480 * 1040 * 3)
            self.assertIsNone(transport(frame))
            self.assertIsNone(chart_transport(frame))
            self.assertIsNone(thumb(frame, (0, 480, 640)))


if __name__ == "__main__":
    main()
