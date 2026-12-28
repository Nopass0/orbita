import os
import socket
import threading
import unittest

import bluetooth_hci_mouse as ble


class HciController(unittest.TestCase):
    def test_discovery_link_lengths_and_command_order(self):
        sequence = list(ble.discover())
        self.assertEqual([int.from_bytes(cmd[1:3], "little") for cmd, _ in sequence], [
            0x0c03, 0x0c01, 0x2001, 0x2002, 0x200b, 0x200c, 0x200c, 0x200d,
        ])
        for cmd, events in sequence:
            self.assertEqual(cmd[0], 1)
            self.assertEqual(cmd[3], len(cmd) - 4)
            while events:
                self.assertEqual(events[0], 4)
                size = events[2]
                self.assertLessEqual(size + 3, len(events))
                events = events[size + 3:]
        self.assertEqual(sequence[-1][0][10:16], ble.ADDRESS)
        self.assertEqual(sequence[-1][1][16:22], ble.ADDRESS)

    def test_read_blob_map_and_att_flow_control(self):
        profile = list(ble.attributes())
        self.assertEqual(profile[-1], (ble.SUBSCRIBED, b"\x13"))
        data = b""
        for query, response in profile:
            if query == bytes([10, 7, 0]):
                self.assertEqual(response[0], 11)
                data = response[1:]
            if query[0] == 12:
                self.assertEqual(int.from_bytes(query[3:], "little"), len(data))
                self.assertEqual(response[0], 13)
                data += response[1:]
            self.assertLessEqual(len(response), 23)
        self.assertEqual(data, ble.POINTER)
        for request, reply in ble.dialogue(False):
            if request[0] == 2:
                self.assertTrue(reply.startswith(ble.DONE))
                self.assertEqual(request[2], 0)
                self.assertEqual(reply[len(ble.DONE) + 2], 0x20)
        for invalid in (bytes(24), b""):
            with self.assertRaises(ValueError):
                ble.attribute(invalid)

    def test_split_acl_lengths_boundaries_and_interleaved_credit(self):
        for n in range(1, 24):
            data = bytes(range(n))
            whole = ble.attribute(data)
            self.assertEqual(ble.acl_frames(data, fragmented=False), [whole])
            frames = ble.acl_frames(data, fragmented=True)
            self.assertEqual(len(frames), (4 + n + 6) // 7)
            for i, frame in enumerate(frames):
                self.assertEqual(frame[:3], bytes([2, ble.HANDLE, 0x10 if i else 0x20]))
                self.assertEqual(frame[3:5], bytes([len(frame) - 5, 0]))
                self.assertTrue(1 <= len(frame) - 5 <= 7)
            self.assertEqual(b"".join(f[5:] for f in frames), whole[5:])
        for deny in (True, False):
            normal = ble.dialogue(deny)
            split = ble.dialogue(deny, fragmented=True)
            for (a, before), (b, after) in zip(normal, split, strict=True):
                self.assertEqual(a, b)
                if a[0] != 2 or len(before) <= len(ble.DONE) + 12:
                    self.assertEqual(before, after)
                else:
                    self.assertEqual(after[12:12 + len(ble.DONE)], ble.DONE)
                    self.assertEqual(after[12 + len(ble.DONE):15 + len(ble.DONE)],
                                     bytes([2, ble.HANDLE, 0x10]))

    @unittest.skipUnless(os.name == "posix", "requires private POSIX socket pairs")
    def test_mouse_report_uses_a_one_byte_final_acl_fragment(self):
        ctrl = ble.Controller(fragmented=True)
        self.addCleanup(ctrl.close)
        stream = ctrl.child.dup()
        self.addCleanup(stream.close)
        stream.settimeout(3)
        sequence = list(ble.dialogue(False, fragmented=True))
        stream.sendall(b"".join(request for request, _ in sequence))
        ctrl.serve()
        ctrl.move(-246, 160, left=True, wheel=-2)
        ctrl.disconnect()
        expected = b"".join(response for _, response in sequence)
        expected += bytes.fromhex("""
            02 2c 20 07 00 0b 00 04 00 1b 09 00
            02 2c 10 07 00 01 11 0a ff a0 00 fe
            02 2c 10 01 00 00
        """) + ble.DISCONNECT
        self.assertEqual(stream.recv(len(expected), socket.MSG_WAITALL), expected)

    @unittest.skipUnless(os.name == "posix", "requires private POSIX socket pairs")
    def test_reject_unexpected_command_and_pre_subscription_input(self):
        ctrl = ble.Controller()
        self.addCleanup(ctrl.close)
        with self.assertRaises(RuntimeError):
            ctrl.move(1, 0)
        ctrl.child.sendall(b"fake")
        with self.assertRaises(AssertionError):
            ctrl.serve()

    def test_authorization_failure_stops_before_any_write(self):
        sequence = list(ble.attributes(deny=True))
        self.assertEqual(sequence[-1][1], bytes([1, 10, 7, 0, 5]))
        self.assertFalse(any(request[0] == 18 for request, _ in sequence))

    @unittest.skipUnless(os.name == "posix", "requires private POSIX socket pairs")
    def test_private_socket_dialogue_and_report_packing(self):
        ctrl = ble.Controller()
        self.addCleanup(ctrl.close)
        stream = ctrl.child.dup()
        self.addCleanup(stream.close)
        stream.settimeout(3)

        def exercise():
            for request, _ in ble.dialogue(False):
                stream.sendall(request)

        writer = threading.Thread(target=exercise)
        writer.start()
        ctrl.serve()
        writer.join(3)
        self.assertFalse(writer.is_alive())
        ctrl.move(-246, 160, left=True, wheel=-2)
        ctrl.disconnect()
        expected = b"".join(response for _, response in ble.dialogue(False))
        expected += ble.attribute(bytes.fromhex("1b 09 00 01 11 0a ff a0 00 fe 00")) + ble.DISCONNECT
        self.assertEqual(stream.recv(len(expected), socket.MSG_WAITALL), expected)
        with self.assertRaises(RuntimeError):
            ctrl.move(0, 1)


if __name__ == "__main__":
    unittest.main()
