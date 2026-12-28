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

    def test_combo_uses_one_endpoint_for_keyboard_buttons_and_motion(self):
        self.assertRaises(ValueError, self.device.keyboard)
        self.device = rx.Receiver(combo=True)
        self.addCleanup(self.device.close)
        self.device.send = lambda kind, data, tag=0: self.packets.append((kind, data, tag))
        self.assertEqual(self.control(6, 0x81, 0x2200, 1, 4096), (0, rx.COMBO_POINTER))
        self.device.handle(rx.START_INTERRUPT, 0, bytes([0x82]))
        self.device.keyboard(0x05, 0x17)
        self.device.keyboard()
        self.device.report(left=True)
        self.device.keyboard(2)
        self.device.report(32, 0, left=True)
        reports = [data for kind, data, _ in self.packets if kind == rx.INTERRUPT]
        self.assertEqual([packet[0] for packet in reports], [0x82] * 5)
        self.assertEqual([packet[4] for packet in reports], [13, 13, 12, 13, 11])
        self.assertEqual(reports[0][4:], bytes([13, 5, 0, 0x17, 0, 0, 0, 0, 0]))
        self.assertEqual(reports[1][4:], bytes([13]) + bytes(8))
        for modifiers, key in ((256, 0), (-1, 0), (0, 3), (0, 0x66)):
            self.assertRaises(ValueError, self.device.keyboard, modifiers, key)

    def test_pen_sends_independent_absolute_ranges_tilt_pressure_and_proximity(self):
        self.device = rx.Receiver(pen=True)
        self.addCleanup(self.device.close)
        self.device.send = lambda kind, data, tag=0: self.packets.append((kind, data, tag))
        self.assertEqual(self.control(6, 0x81, 0x2200, 1, 4096), (0, rx.PEN))
        result, config = self.control(6, 0x80, 0x0200, 0, 59)
        self.assertEqual((result, int.from_bytes(config[50:52], "little")), (0, len(rx.PEN)))
        self.device.handle(rx.START_INTERRUPT, 0, bytes([0x82]))
        self.device.report(0, -247)
        self.device.report(left=True)
        self.device.report(vendor=True)
        self.device.report(160, 0, left=True)
        self.device.report(leave=True)
        reports = [data for kind, data, _ in self.packets if kind == rx.INTERRUPT]
        self.assertEqual([packet[4] for packet in reports], [14, 14, 1, 14, 14])
        self.assertEqual([struct.unpack("<BBHBBHHbbH", p) for p in reports if p[4] == 14], [
            (0x82, 0, 10, 14, 16, 7680, 4688, 90, -90, 0),
            (0x82, 0, 10, 14, 17, 7680, 4688, 90, -90, 2048),
            (0x82, 0, 10, 14, 17, 8960, 4688, 90, -90, 2048),
            (0x82, 0, 10, 14, 1, 65535, 65535, 0, 0, 65535),
        ])

    def test_pen_pressure_and_tip_are_independent_even_at_zero_force(self):
        self.assertRaises(ValueError, self.device.report, left=True, pressure=20)
        device = rx.Receiver(pen=True)
        self.addCleanup(device.close)
        device.send = lambda kind, data, tag=0: self.packets.append((kind, data, tag))
        device.handle(rx.START_INTERRUPT, 0, bytes([0x82]))
        self.assertRaises(ValueError, device.report, pressure=1)
        for bad in (-1, 4096, True):
            self.assertRaises(ValueError, device.report, left=True, pressure=bad)
        for pressure in (0, 1, 1023, 4095):
            device.report(left=True, pressure=pressure)
            data = self.packets[-1][1]
            self.assertEqual(data[4:6], bytes([14, 17]))
            self.assertEqual(int.from_bytes(data[-2:], "little"), pressure)

    def test_pen_bounds_and_invalid_combinations(self):
        self.assertRaises(ValueError, rx.Receiver, combo=True, pen=True)
        self.assertRaises(ValueError, rx.Receiver, packed=True, pen=True)
        self.assertRaises(ValueError, self.device.report, leave=True)
        device = rx.Receiver(pen=True)
        self.addCleanup(device.close)
        device.send = lambda kind, data, tag=0: self.packets.append((kind, data, tag))
        device.handle(rx.START_INTERRUPT, 0, bytes([0x82]))
        self.assertRaises(ValueError, device.report, leave=True, left=True)
        device.report(-960, -540)
        self.assertRaises(ValueError, device.report, -1, 0)
        device.report(1919, 1079)
        self.assertRaises(ValueError, device.report, 0, 1)
        self.assertEqual(struct.unpack_from("<HH", self.packets[-1][1], 6), (15352, 17264))

    def test_speed_is_announced_in_connection_and_period_in_endpoint(self):
        for high_speed in (False, True):
            with self.subTest(high_speed=high_speed):
                device = rx.Receiver(combo=True, high_speed=high_speed)
                self.addCleanup(device.close)
                device.send = lambda kind, data, tag=0: self.packets.append((kind, data, tag))
                device.ready.set()
                device.attach()
                self.assertEqual(self.packets[-1][0], rx.CONNECT)
                self.assertEqual(self.packets[-1][1][0], 2 if high_speed else 1)
                self.assertEqual(self.packets[-2][0], rx.ENDPOINTS)
                self.assertEqual(self.packets[-2][1][32 + 18], 1)
                self.assertEqual(rx.configuration(device.pointer)[-1], 1)

    def test_oversized_frames_are_rejected_before_read(self):
        with self.assertRaises(ValueError):
            self.device.read(65537)


if __name__ == "__main__":
    unittest.main()
