"""Strict event and signed-input checks for qemu-apk-sensors.py."""
import hashlib
from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    guest = runpy.run_path(str(Path(__file__).with_name("qemu-apk-sensors.py")))
finally:
    sys.path.pop(0)


def prefix(case):
    return tuple(item for *_, group in guest["steps"](case) for item in group)


def records(history):
    return [(4096, calls, steps) for calls, steps in history]


class ForegroundSensors(unittest.TestCase):
    def test_image_is_fixed_and_only_approved_plan_has_a_callback(self):
        self.assertEqual(hashlib.sha256(guest["APK"].read_bytes()).hexdigest(), guest["DIGEST"])
        self.assertEqual(guest["steps"]("allow")[0][-1], ())
        self.assertEqual(guest["steps"]("deny")[0][-1], ())
        self.assertEqual(guest["steps"]("absent")[0][-1], guest["OPEN"])
        self.assertEqual(prefix("deny"), prefix("absent"))
        self.assertNotIn(guest["LIGHT"], prefix("deny"))
        self.assertNotIn(guest["MOTION"], prefix("deny"))
        self.assertEqual(prefix("allow")[-1], guest["LIGHT"])

    def test_stream_rejects_injected_or_missing_callbacks_and_late_events(self):
        check = guest["check_stream"]
        base = prefix("allow") + (guest["LIGHT"],) * 2
        start = base + ((19, 28),)
        light, motion, stop = guest["LIGHT"], guest["MOTION"], guest["STOP"]
        for n in (1, 2, 39):
            stream = start + (motion,) * n
            self.assertEqual(check(records(stream), base, False), n)
            self.assertEqual(check(records(stream + (stop,)), base, True), n)
        for stream in (start, start + (stop,), start + (motion,),
                       start + (motion, stop, motion), start + (motion, light, stop),
                       base + (motion, stop), start[1:] + (motion, stop)):
            with self.assertRaises(RuntimeError):
                check(records(stream), base, True)


if __name__ == "__main__":
    unittest.main()
