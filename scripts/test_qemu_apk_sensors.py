"""Strict event and signed-input checks for qemu-apk-sensors.py."""
import hashlib
import io
import json
from contextlib import redirect_stdout
from pathlib import Path
import runpy
import struct
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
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
    def test_disconnect_drops_replies_and_keeps_values_out_of_diagnostics(self):
        probe = guest["Probe"]()
        first = probe.reply(struct.pack("<4sI", b"OSQ1", 1))
        self.assertEqual(first[:8], struct.pack("<4sI", b"OSN1", 1))
        probe.offline.set()
        self.assertEqual(probe.reply(struct.pack("<4sI", b"OSQ1", 2)), b"")
        probe.offline.clear()
        self.assertEqual(len(probe.reply(struct.pack("<4sI", b"OSQ1", 3))), 64)
        report = probe.report("sensor samples available=false\n"
                              "sensor discontinuity session=3 last_ms=111 now_ms=1822\n"
                              "sensor samples available=true secrets lat=42")
        self.assertEqual(report["queries"], 2)
        self.assertEqual(report["withheld"], 1)
        self.assertEqual(report["availability"], ["false", "true"])
        self.assertEqual(report["interruptions"], [{"session": 3, "last_ms": 111, "gap_ms": 1711}])
        self.assertNotIn("secrets", json.dumps(report))
        self.assertEqual(prefix("disconnect"), prefix("allow"))

    def test_only_a_confirmed_expiry_can_request_one_fresh_guest(self):
        def timeout(*args):
            raise TimeoutError("unchanged screen")

        def malformed(*args):
            raise RuntimeError("unexpected callback")

        with TemporaryDirectory() as folder, redirect_stdout(io.StringIO()):
            phone = SimpleNamespace(log=Path(folder) / "serial", out=Path(folder))
            probe = guest["Probe"]()
            probe.longest_ms = 9999
            for now, error in [(0, TimeoutError), (1800, TimeoutError), (1801, guest["LostSource"])]:
                phone.log.write_text(f"sensor discontinuity session=1 last_ms=200 now_ms={now}")
                with self.assertRaises(TimeoutError) as e:
                    guest["measured"](timeout, probe, phone, None, None, None)
                self.assertEqual(type(e.exception), error)
            with self.assertRaises(RuntimeError):
                guest["measured"](malformed, probe, phone, None, None, None)
            self.assertTrue((Path(folder) / "sensor-health.json").is_file())

    def test_image_is_fixed_and_only_approved_plan_has_a_callback(self):
        self.assertEqual(hashlib.sha256(guest["APK"].read_bytes()).hexdigest(), guest["DIGEST"])
        self.assertEqual(guest["steps"]("allow")[0][-1], ())
        self.assertEqual(guest["steps"]("deny")[0][-1], ())
        self.assertEqual(guest["steps"]("absent")[0][-1], guest["OPEN"])
        self.assertEqual(prefix("deny"), prefix("absent"))
        self.assertNotIn(guest["LIGHT"], prefix("deny"))
        self.assertNotIn(guest["MOTION"], prefix("deny"))
        self.assertEqual(prefix("allow")[-1], guest["LIGHT"])

    def test_conditions_transcript_rejects_wrong_sensor_and_duplicate_on_change(self):
        digest = hashlib.sha256(guest["CONDITIONS"].read_bytes()).hexdigest()
        self.assertEqual(digest, guest["CONDITIONS_DIGEST"])
        check = guest["check_conditions"]
        base = guest["CONDITIONS_OPEN"]
        for idx, (_, _, register, update, continuous) in enumerate(guest["CHANNELS"], 1):
            with self.assertRaises(RuntimeError):
                check(records(base + (register,)), idx)
            base += (register, update)
            check(records(base), idx)
            if continuous:
                base += (update,)
                check(records(base), idx)
            else:
                with self.assertRaises(RuntimeError):
                    check(records(base + (update,)), idx)
        end = base + (guest["CONDITIONS_STOP"],)
        self.assertEqual(len(check(records(end), 6, True)), 6)
        with self.assertRaises(RuntimeError):
            check(records(end + (update,)), 6, True)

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
