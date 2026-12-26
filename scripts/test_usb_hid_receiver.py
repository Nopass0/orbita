"""Check the private QEMU receiver protocol without a guest or physical USB."""
import struct
import unittest

import usb_hid_receiver as rx


class ReceiverTest(unittest.TestCase):
    def setUp(self):
        self.device = rx.Receiver()
        self.addCleanup(self.device.close)
        self.packets = []
        self.device.send = lambda kind, data, tag=0: self.packets.append((kind, data, tag))

    def control(self, request, request_type, value, index, size):
        setup = rx.CONTROL_HEADER.pack(request_type & 128, request, request_type, 0, value, index, size)
        self.device.handle(rx.CONTROL, 101, setup)
        kind, packet, tag = self.packets.pop()
        self.assertEqual((kind, tag), (rx.CONTROL, 101))
        header = rx.CONTROL_HEADER.unpack_from(packet)
        payload = packet[rx.CONTROL_HEADER.size:]
        self.assertEqual(header[-1], len(payload))
        return header[3], payload

    def test_configuration_matches_report_descriptors(self):
        result, header = self.control(6, 0x80, 0x0200, 0, 9)
        self.assertEqual((result, len(header), header[4]), (0, 9, 2))
        size = int.from_bytes(header[2:4], "little")
        result, data = self.control(6, 0x80, 0x0200, 0, size)
        self.assertEqual((result, len(data), data[:9]), (0, size, header))
        for index, layout in enumerate((rx.KEYBOARD, rx.POINTER)):
            section = data[9 + 25 * index:]
            self.assertEqual(section[2], index)
            self.assertEqual(int.from_bytes(section[16:18], "little"), len(layout))
            self.assertEqual(section[20], 0x81 + index)
            self.assertEqual(self.control(6, 0x81, 0x2200, index, len(layout)), (0, layout))

    def test_refusal_on_keyboard_does_not_poison_another_interface(self):
        self.assertEqual(self.control(11, 0x21, 0, 0, 0), (4, b""))
        self.assertEqual(self.control(6, 0x81, 0x2200, 1, 3), (0, rx.POINTER[:3]))
        self.assertEqual(self.control(6, 0x81, 0x2200, 2, 3), (4, b""))

    def test_mouse_interrupts_require_subscription_and_preserve_signed_motion(self):
        requested = self.device.interrupt
        self.assertFalse(requested.is_set())
        self.device.handle(rx.START_INTERRUPT, 10, b"\x81")
        self.assertFalse(requested.is_set())
        self.device.handle(rx.START_INTERRUPT, 11, b"\x82")
        self.assertTrue(requested.is_set())
        self.device.report(vendor=True)
        self.device.report(160, -247, True)
        self.assertEqual(self.packets[-2][1][:5], bytes((0x82, 0, 17, 0, 1)))
        self.assertEqual(self.packets[-1], (rx.INTERRUPT,
                         struct.pack("<BBHBBBhhbb", 0x82, 0, 9, 7, 1, 0x11, 160, -247, 0, 0), 0))
        self.device.handle(rx.STOP_INTERRUPT, 12, b"\x82")
        self.assertFalse(requested.is_set())

    def test_packed_profile_has_separate_buttons_and_signed_axes(self):
        self.device = rx.Receiver(packed=True)
        self.addCleanup(self.device.close)
        self.device.send = lambda kind, data, tag=0: self.packets.append((kind, data, tag))
        result, data = self.control(6, 0x80, 0x0200, 0, 59)
        self.assertEqual(result, 0)
        self.assertEqual(int.from_bytes(data[50:52], "little"), len(rx.PACKED_POINTER))
        self.assertEqual(self.control(6, 0x81, 0x2200, 1, 4096), (0, rx.PACKED_POINTER))
        self.device.handle(rx.START_INTERRUPT, 0, bytes([0x82]))
        self.device.report(left=True)
        self.device.report(2047, -2048, left=True)
        self.device.report(-2048, 2047, left=True)
        self.device.report()
        self.assertEqual([d[4:] for k, d, _ in self.packets if k == rx.INTERRUPT], [
            bytes([12, 1]),
            bytes.fromhex("0b ff 11 7f a5 00 f8 7f"),
            bytes.fromhex("0b ff 11 7f a5 ff 07 80"),
            bytes([12, 0]),
        ])
        for x, y in ((2048, 0), (-2049, 0), (0, 2048), (0, -2049)):
            self.assertRaises(ValueError, self.device.report, x, y)

    def test_oversized_frames_are_rejected_before_read(self):
        with self.assertRaises(ValueError):
            self.device.read(65537)


if __name__ == "__main__":
    unittest.main()
