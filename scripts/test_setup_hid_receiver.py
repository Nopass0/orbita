"""The UEFI fixture must not lose or double a pending click between polls."""
from contextlib import redirect_stdout
from io import StringIO
import struct
import tempfile
from pathlib import Path
import unittest
from queue import Full

from setup_hid_receiver import PollingReceiver
from usb_hid_receiver import INTERRUPT, START_INTERRUPT, STOP_INTERRUPT


class PollingReceiverTest(unittest.TestCase):
    def setUp(self):
        self.rx = PollingReceiver()
        self.addCleanup(self.rx.close)
        self.data = []

        def send(kind, payload, tag=0):
            if kind == INTERRUPT:
                self.data.append(payload)

        self.rx.send = send

    def test_pending_movement_survives_stop_and_is_sent_only_once(self):
        self.rx.handle(START_INTERRUPT, 0, b"\x82")
        ready = self.rx.enqueue(-180, 42, left=True)
        self.rx.handle(STOP_INTERRUPT, 1, b"\x82")
        self.rx.handle(START_INTERRUPT, 2, b"\x81")
        self.assertFalse(ready.is_set())
        self.assertEqual(self.data, [])
        self.rx.handle(START_INTERRUPT, 3, b"\x82")
        self.assertTrue(ready.is_set())
        self.rx.handle(STOP_INTERRUPT, 4, b"\x82")
        self.rx.handle(START_INTERRUPT, 5, b"\x82")
        self.assertEqual(self.data, [
            struct.pack("<BBHBBBhhbb", 0x82, 0, 9, 7, 1, 0x11, -180, 42, 0, 0)
        ])

    def test_transport_refusal_is_distinct_from_a_guest_timeout(self):
        with tempfile.TemporaryDirectory() as folder:
            self.rx.log = Path(folder) / "qemu.log"
            rejection = b"usb-redir: received int packet while not started ep 82\n"
            accepted = b"usb-redir: interrupt-token-in ep 82 summary status 0 len 9\n"
            self.rx.log.write_bytes(accepted + rejection)
            self.assertTrue(self.rx.dropped(len(accepted)))
            self.assertFalse(self.rx.dropped(0))
            self.rx.log.write_bytes(rejection + accepted)
            self.assertFalse(self.rx.dropped(len(rejection)))
            self.rx.log.write_bytes(b"usb-redir: interrupt recv stopped ep 82\n")
            self.assertFalse(self.rx.dropped(0))

    def test_retry_only_on_explicit_transport_rejection_and_bounded(self):
        seen = []

        class Delivered:
            def wait(self, _timeout):
                return True

        def send(*args):
            seen.append(args)
            return Delivered()

        self.rx.enqueue = send
        self.rx.dropped = lambda _offset: len(seen) == 1
        with redirect_stdout(StringIO()):
            self.rx.report(7, 9, True)
            self.assertEqual(seen, [(7, 9, True, False)] * 2)
            self.rx.dropped = lambda _offset: True
            with self.assertRaisesRegex(RuntimeError, "ten consecutive"):
                self.rx.report(7, 9, False)
        self.assertEqual(len(seen), 12)

    def test_pending_button_is_never_overwritten(self):
        pressed = self.rx.enqueue(left=True)
        self.assertRaises(Full, self.rx.enqueue, left=False)
        self.rx.handle(START_INTERRUPT, 0, b"\x82")
        self.assertTrue(pressed.is_set())
        released = self.rx.enqueue(left=False)
        self.rx.handle(STOP_INTERRUPT, 1, b"\x82")
        self.rx.handle(START_INTERRUPT, 2, b"\x82")
        self.assertTrue(released.is_set())
        self.assertEqual([packet[5] for packet in self.data], [1, 0])
