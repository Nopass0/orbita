import os
from pathlib import Path
import runpy
import struct
import unittest

import usb_hci_adapter as model
import usb_hid_receiver as wire


class HciTests(unittest.TestCase):
    def test_explicit_hci_endpoints(self):
        config = model.configuration()
        self.assertEqual(model.DEVICE[4:7], model.CLASS)
        self.assertEqual(int.from_bytes(config[2:4], "little"), len(config))
        self.assertEqual(config[14:17], model.CLASS)
        self.assertEqual(config[20::7], bytes([0x81, 0x82, 2]))
        endpoints = model.endpoints()
        self.assertEqual((endpoints[17], endpoints[18], endpoints[2]), (3, 2, 2))
        sizes = struct.unpack_from("<32H", endpoints, 96)
        self.assertEqual((sizes[17], sizes[18], sizes[2]), (8, 64, 64))

    @unittest.skipUnless(os.name == "posix", "requires private POSIX socket pairs")
    def test_only_the_authorized_read_pair_and_real_interrupt_lengths(self):
        ctrl = model.Adapter()
        self.addCleanup(ctrl.close)
        sent = []
        ctrl.send = lambda kind, data, tag=0: sent.append((kind, data, tag))
        prefix = wire.CONTROL_HEADER.pack(0, 0, 0x20, 0, 0, 0, 3)
        with self.assertRaises(ValueError):
            ctrl.handle(wire.CONTROL, 1, prefix + bytes([1, 16, 0]))
        ctrl.allow = True
        with self.assertRaises(ValueError):
            ctrl.handle(wire.CONTROL, 1, prefix + bytes([3, 12, 0]))  # Reset
        ctrl.handle(wire.CONTROL, 1, prefix + bytes([1, 16, 0]))
        self.assertFalse(ctrl.packets)
        ctrl.handle(wire.START_INTERRUPT, 2, bytes([0x81]))
        ctrl.handle(wire.CONTROL, 3, prefix + bytes([3, 16, 0]))
        self.assertEqual(ctrl.packets, [8, 6, 8, 6])
        packets = [data[4:] for kind, data, _ in sent if kind == wire.INTERRUPT]
        self.assertEqual(b"".join(packets), model.VERSION + model.FEATURES)
        with self.assertRaises(ValueError):
            ctrl.handle(wire.CONTROL, 4, prefix + bytes([1, 16, 0]))

    @unittest.skipUnless(os.name == "posix", "requires private POSIX socket pairs")
    def test_refusal_and_timeout_never_allow_a_second_query(self):
        for mode in ["refused", "timeout"]:
            ctrl = model.Adapter(mode)
            self.addCleanup(ctrl.close)
            ctrl.allow = True
            ctrl.query(bytes([1, 16, 0]))
            self.assertEqual(ctrl.pending, [model.REFUSED] if mode == "refused" else [])
            with self.assertRaises(ValueError):
                ctrl.query(bytes([3, 16, 0]))
            ctrl.handle(wire.RESET, 0, b"")
            self.assertFalse(ctrl.allow)

    def test_same_vid_and_pid_do_not_prove_permission(self):
        inspect = runpy.run_path(str(Path(__file__).with_name("qemu-usb-hci.py")))["inspect_report"]
        row = b"  port=6 slot=2 speed=1 1209:0070 BluetoothHCI instance=2 state=idle"
        inspect(row, "idle", 2)
        for invalid in (row.replace(b"=2 state", b"=1 state"), row.replace(b"idle", b"reading"),
                        row + b"\n" + row):
            with self.assertRaises(AssertionError):
                inspect(invalid, "idle", 2)


if __name__ == "__main__":
    unittest.main()
