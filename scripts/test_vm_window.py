"""Host-only checks for the native Orbita VM X11 resize smoke."""
from pathlib import Path
import runpy
import unittest

SCRIPT = runpy.run_path(str(Path(__file__).with_name("vm-window.py")))


class WindowTests(unittest.TestCase):
    def test_x11_uses_top_level_physical_coordinates_including_negative_origins(self):
        info = """
          Absolute upper-left X:  -108
          Absolute upper-left Y:  117
          Relative upper-left X:  0
          Relative upper-left Y:  0
          Width: 1288
          Height: 840
          Border width: 2
        """
        self.assertEqual(SCRIPT["geometry"](info), (-108, 117, 1288, 840))
        with self.assertRaisesRegex(ValueError, "Height"):
            SCRIPT["geometry"](info.replace("Height:", "Depth:"))

    def test_expected_modes_distinguish_maximized_from_fullscreen(self):
        size = SCRIPT["guest_size"]
        for scale, monitor in SCRIPT["MONITORS"].items():
            client = (1280 + 8 * scale, 800 + 40 * scale)
            self.assertEqual(size(client, scale), SCRIPT["DESKTOP"])
            self.assertEqual(size(monitor, scale, maximized=True),
                             (monitor[0], monitor[1] - 36 * scale))
            self.assertEqual(size(monitor, scale, maximized=True, fullscreen=True), monitor)
            self.assertLessEqual(monitor[0] * monitor[1], 2 * 1024 * 1024)
            self.assertLessEqual(client[1], monitor[1] // 10 * 8)

    def test_composition_requires_both_ends_and_rejects_a_later_cpu_fallback(self):
        check = SCRIPT["composed"]
        guest = "Orbita OS: gui first frame on Vulkan (Orbita VM)\r\n"
        host = "Orbita VM: Vulkan UI submitted 480x1040 layers=2 scene=97472 textures=20111234\n"
        cpu = "Orbita OS: gui first frame (software)\r\n"
        self.assertTrue(check(guest + host, SCRIPT["PHONE"]))
        self.assertTrue(check(cpu, SCRIPT["DESKTOP"], True))
        self.assertFalse(check(host + cpu, SCRIPT["PHONE"], True))
        self.assertFalse(check(host + guest, SCRIPT["DESKTOP"]))
        for bad in (guest, host, cpu, guest + host.replace("layers=2", "layers=0"),
                    guest + host + cpu, guest + host + "PANIC:",
                    guest + host + "native VM canvas resize failed",
                    guest + host + "native VM composition declined"):
            self.assertFalse(check(bad, SCRIPT["PHONE"]), bad)

    def test_two_fresh_acks_and_a_matching_title_are_necessary(self):
        expected = (1920, 1044)
        title = 'Orbita VM   ·   Рабочий стол   ·   1920×1044   ·   Правый Ctrl + H'
        guest = "Orbita OS: native VM display resized to 1920x1044\r\n"
        host = "Orbita VM: guest frame 1920x1044 after resize\n"
        confirmed = SCRIPT["confirmed"]
        self.assertTrue(confirmed(guest + host, title, expected))
        for stale in ("", guest, host, guest + host.replace("after resize", "first frame"),
                      guest.replace("1044", "10440") + host, guest + host + host.replace("1044", "1080"),
                      guest + host + guest.replace("1044", "1080")):
            self.assertFalse(confirmed(stale, title, expected), stale)
        self.assertFalse(confirmed(guest + host, title.replace("1044", "1080"), expected))


if __name__ == "__main__":
    unittest.main()
