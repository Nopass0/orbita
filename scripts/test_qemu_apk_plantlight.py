"""Negative checks on Plant Light traces. No guest or external APK required."""
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    guest = runpy.run_path(str(Path(__file__).with_name("qemu-apk-plantlight.py")))
finally:
    sys.path.pop(0)

START, BLOCKED = guest["START"], guest["BLOCKED"]
SENSOR, NO_DATA = guest["SENSOR"], guest["NO_DATA"]


def check(history, enabled=True):
    return guest["check_stream"]([(10_000, *item) for item in history], enabled)


class PlantLightTrace(unittest.TestCase):
    def test_no_callbacks_without_a_grant_or_device(self):
        history = BLOCKED + (NO_DATA, NO_DATA)
        self.assertEqual(check(history, False), (0, 0, 0, 0))
        for extra in (SENSOR, (97, 112)):
            with self.assertRaises(RuntimeError):
                check(history + (extra,), False)
        with self.assertRaises(RuntimeError):
            check(history, True)

    def test_callbacks_update_the_view_only_on_a_subsequent_tick(self):
        history = START + (NO_DATA, SENSOR, (166, 262))
        self.assertEqual(check(history), (1, 1, 1, 1))
        self.assertEqual(check(history + (SENSOR,)), (2, 1, 1, 1))
        for wrong in (NO_DATA, (166, 262), (97, 112)):
            with self.assertRaises(RuntimeError):
                check(history + (SENSOR, wrong))
        history += (SENSOR, (100, 121), SENSOR) + ((97, 112),) * 3
        self.assertEqual(check(history + ((195, 337),)), (3, 6, 3, 2))
        with self.assertRaises(RuntimeError):
            check(history + ((97, 112),))

    def test_full_graph_and_rollover_are_bounded(self):
        cost = guest["graph_cost"]
        self.assertEqual(cost(2), (81, 203))
        self.assertEqual(cost(120), (1261, 3389))
        for size in (0, 121):
            with self.assertRaises(ValueError):
                cost(size)
        history = list(START) + [SENSOR]
        for n in range(1, 121):
            calls, steps = cost(n)
            history.append((114 + calls, 134 + steps))
            history.extend([(97, 112)] * 4)
        self.assertEqual(check(history + [(1373, 3520)]), (1, 601, 1, 121))

    def test_start_stop_and_both_spinners_have_distinct_returns(self):
        def actions(path):
            return guest["check_controls"]([(10_000, *step) for step in path], 11)

        begin, stop, source, plant = guest["ACTIONS"]
        prefix = [begin, (181, 211), stop, (128, 152)]
        self.assertEqual(actions(prefix), (2, 1))
        self.assertEqual(actions(prefix + [source, plant, (195, 229)]), (4, 1))
        for path in ([begin, stop], prefix + [plant], prefix + [SENSOR],
                     prefix + [source, source], prefix + [source, plant, (128, 152)]):
            with self.assertRaises(RuntimeError):
                actions(path)

    def test_private_selections_are_distinct_and_bound_to_every_signed_byte(self):
        first = guest["selection"](0, 0)
        led = guest["selection"](1, 0)
        fern = guest["selection"](1, 1)
        self.assertEqual(len({first, led, fern}), 3)
        self.assertIn(bytes.fromhex(guest["APK"][2]), first)
        self.assertEqual(led[-4:], b"\x01\x00\x00\x00")
        self.assertEqual(first[-4:], bytes(4))
        guest["verify_selection"](lambda _: fern, fern, led)
        for malformed in (None, first, fern[:-1], fern + b"!", led[:34] + fern[35:]):
            with self.assertRaisesRegex(RuntimeError, "inconsistent"):
                guest["verify_selection"](lambda _: malformed, fern, led)

    def test_reject_same_size_replacement_before_signature_tool(self):
        with TemporaryDirectory() as path:
            folder = Path(path)
            file = folder / "different.apk"
            file.write_bytes(bytes(guest["APK"][1]))
            args = SimpleNamespace(apk=file, apksig=None, download=False)
            with self.assertRaisesRegex(RuntimeError, "unexpected bytes for PlantLight.apk"):
                guest["verify"](folder, args)
            self.assertFalse((folder / "PlantLight.apk").exists())


if __name__ == "__main__":
    unittest.main()
