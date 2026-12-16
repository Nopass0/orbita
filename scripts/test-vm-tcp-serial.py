"""Exercise final replay independently of Python optimization flags."""
import unittest
from vm_tcp_serial import MAX_SERIAL_BYTES, decode_serial, require_completed_serial, serial_markers_ready

EXIT = "Orbita OS: autorun3 vm-tcp-client exit=0 ring3"
MARKERS = ("client ready", "client response", EXIT, "desktop")


class TestVmTcpSerial(unittest.TestCase):
    def test_incomplete_valid_prefix_only_allowed_while_running(self):
        self.assertFalse(serial_markers_ready(MARKERS[:2], "client", MARKERS))
        self.assertTrue(serial_markers_ready(MARKERS, "client", MARKERS))
        require_completed_serial(MARKERS, "client", MARKERS)
        with self.assertRaisesRegex(ValueError, "missing"):
            require_completed_serial(MARKERS[:2], "client", MARKERS)

    def test_rejects_duplicate_or_out_of_order_even_before_completion(self):
        for candidate in (("client ready", "client ready"), ("client response",)):
            with self.subTest(candidate=candidate), self.assertRaisesRegex(ValueError, "out-of-order"):
                serial_markers_ready(candidate, "client", MARKERS)

    def test_rejects_late_failures_after_all_expected_lines(self):
        for extra in ("PANIC: after frame", EXIT.replace("exit=0", "exit=00"),
                      "dhcp bound ok", "Orbita OS: autorun3 vm-tcp-server exit=0 ring3"):
            with self.subTest(extra=extra), self.assertRaises(ValueError):
                require_completed_serial((*MARKERS, extra), "client", MARKERS)

    def test_final_read_never_drops_an_incomplete_last_line(self):
        raw = b"client ready\r\nPANIC: partial tail"
        self.assertEqual(decode_serial(raw), ["client ready"])
        self.assertEqual(decode_serial(b"client ready\r\n", stopped=True), ["client ready"])
        with self.assertRaisesRegex(ValueError, "incomplete"):
            decode_serial(raw, stopped=True)
        with self.assertRaisesRegex(ValueError, "exceeded"):
            decode_serial(b"x" * (MAX_SERIAL_BYTES + 1), stopped=True)
