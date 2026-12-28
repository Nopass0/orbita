"""Cold launch proof must identify the process as well as visible paint."""
from pathlib import Path
import runpy
import unittest
from unittest.mock import Mock

from gui_fixture import cpu_args

paint = runpy.run_path(str(Path(__file__).with_name("qemu-paint.py")))
PALETTE = b"".join(bytes.fromhex(c) * 8 for c in ("233554", "8764de", "3758d7", "ffbd2c"))
FRAME = (8, 4, PALETTE)
FIRST = "desktop: native window opened paint pid=12\r\n"
SECOND = FIRST + "desktop job paint exit=0 pid=12\r\n" + FIRST.replace("12", "13")


class PaintLaunch(unittest.TestCase):
    def test_waits_for_a_new_owner_and_for_pixels_from_the_client(self):
        serial, capture = Mock(), Mock()
        serial.read_text.side_effect = [FIRST, SECOND, SECOND]
        capture.side_effect = [(8, 4, bytes(len(PALETTE))), FRAME]
        got = paint["mounted"](serial, 2, capture, "reopened")
        self.assertEqual(got, FRAME)
        self.assertEqual(capture.call_count, 2)
        self.assertEqual(serial.read_text.call_count, 3)

    def test_rejects_repeated_pid_exit_before_paint_and_fault(self):
        serial, capture = Mock(), Mock()
        for bad in [FIRST * 2, SECOND + "desktop job paint exit=1\r\n",
                    SECOND + "kernel fault\r\n", SECOND + FIRST.replace("12", "14")]:
            serial.read_text.return_value = bad
            with self.assertRaises(RuntimeError):
                paint["mounted"](serial, 2, capture, "reopened")
        capture.assert_not_called()

    def test_swatches_must_be_contiguous_pixel_aligned_and_in_one_row(self):
        visible = paint["palette_visible"]
        self.assertTrue(visible(FRAME))
        for bad in [(8, 4, PALETTE[:-1]), (8, 4, bytes(24) + PALETTE[24:]),
                    (8, 5, bytes(1) + PALETTE + bytes(23)),
                    (8, 5, bytes(3) + PALETTE + bytes(21))]:
            self.assertFalse(visible(bad))

    def test_pressure_proof_requires_independent_saved_widths_and_clean_lift(self):
        layer = bytearray(640 * 416 * 4)
        check = paint["pressure_widths"]
        for y in (70, 190, 310):
            for x, radius in zip((100, 310, 500), (1, 10, 18) if y == 70 else (18, 18, 18)):
                for row in range(y - radius, y + radius + 1):
                    layer[4 * (640 * row + x) + 3] = 200
        self.assertEqual(check(layer), [[3, 21, 37], [37, 37, 37], [37, 37, 37]])
        for x, y in [(100, 71), (500, 70), (100, 190), (310, 310), (70, 250)]:
            i = 4 * (640 * y + x) + 3
            layer[i] ^= 200
            with self.assertRaises(AssertionError):
                check(layer)
            layer[i] ^= 200
        with self.assertRaises(ValueError):
            check(layer[:-1])

    def test_software_target_unchanged_and_kvm_never_silently_emulated(self):
        self.assertEqual(cpu_args("tcg"), ["-accel", "tcg", "-cpu", "qemu64"])
        self.assertEqual(cpu_args("kvm"), ["-accel", "kvm", "-cpu", "host"])
        with self.assertRaises(ValueError):
            cpu_args("kvm:tcg")


if __name__ == "__main__":
    unittest.main()
