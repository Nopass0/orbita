import unittest

import usb_hid_receiver as wire
from usb_hid_keyboard import Keyboard, bitmap, chord


class SyntheticKeyboard(unittest.TestCase):
    def test_bitmap_covers_the_declared_range_and_tolerates_repeats(self):
        self.assertEqual(bitmap(2, [0x73, 4, 4]), b"\x09\x02\x01" + bytes(12) + b"\x80")
        self.assertEqual(bitmap(0, range(4, 12)), b"\x09\x00\xff" + bytes(13))
        self.assertEqual(bitmap(), b"\x09" + bytes(15))
        for usage in (0, 3, 0x74, 0xe0):
            with self.assertRaises(ValueError):
                bitmap(0, [usage])

    def test_console_chords_match_a_us_keyboard(self):
        self.assertEqual(chord("t"), (0, 0x17))
        self.assertEqual(chord(">"), (2, 0x37))
        self.assertEqual(chord("/"), (0, 0x38))
        with self.assertRaises(KeyError):
            chord("?")

    def test_protocol_stall_and_independent_interrupt_pipes(self):
        kb = Keyboard()
        try:
            sent = []
            kb.send = lambda kind, data, tag=0: sent.append((kind, data, tag))
            kb.handle(wire.CONTROL, 41, wire.CONTROL_HEADER.pack(0, 11, 0x21, 0, 0, 0, 0))
            self.assertEqual(wire.CONTROL_HEADER.unpack(sent.pop()[1])[3], 4)
            kb.handle(wire.CONTROL, 42, wire.CONTROL_HEADER.pack(0x80, 6, 0x81, 0, 0x2200, 0, 255))
            self.assertEqual(sent.pop()[1][wire.CONTROL_HEADER.size:], wire.KEYBOARD)
            self.assertEqual(kb.protocol, ["boot-stall", "report-layout"])
            for ep in (0x81, 0x82):
                kb.handle(wire.START_INTERRUPT, ep, bytes([ep]))
            kb.array(5, 0x17)
            self.assertEqual(sent.pop()[1], b"\x81\0\x08\0\x05\0\x17" + bytes(5))
            kb.bitmap(2, [4])
            self.assertEqual(sent.pop()[1], b"\x82\0\x10\0" + bitmap(2, [4]))
            kb.handle(wire.STOP_INTERRUPT, 0x81, b"\x81")
            self.assertFalse(kb.array_ready.is_set())
            self.assertTrue(kb.interrupt.is_set())
            kb.handle(wire.RESET, 0, b"")
            self.assertFalse(kb.interrupt.is_set())
        finally:
            kb.close()
