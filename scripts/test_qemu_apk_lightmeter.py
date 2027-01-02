"""Replay reviewed guest frames. Never launch an APK or a network request."""
from pathlib import Path
import runpy
import unittest

from PIL import Image

HERE = Path(__file__).resolve().parent
meter = runpy.run_path(str(HERE / "qemu-apk-lightmeter.py"))


class Meter(unittest.TestCase):
    @staticmethod
    def read(name):
        path = HERE.parent / "docs/media" / f"orbita-jan02-70-lightmeter-{name}.webp"
        with Image.open(path) as im:
            return im.convert("RGB").tobytes()

    def test_reviewed_activity_keeps_the_value_but_updates_extrema_on_hold(self):
        check = meter["visible"]
        for name in meter["EXPECTED"]:
            frame = self.read("unavailable" if name == "still-unavailable" else name)
            self.assertTrue(check(frame, name), name)
        for actual, wrong in [("bright", "dark"), ("dark", "held"), ("held", "peak"),
                              ("peak", "resume"), ("resume", "daylight"),
                              ("daylight", "cleared"), ("cleared", "new"),
                              ("unavailable", "bright")]:
            self.assertFalse(check(self.read(actual), wrong), (actual, wrong))

    def test_controls_alone_are_not_evidence_of_a_reading(self):
        frame = self.read("bright")
        self.assertFalse(meter["visible"](frame[:-1], "bright"))
        for _, top, _, bottom, _ in meter["AREAS"]:
            wrong = bytearray(frame)
            start, end = top * 1440, bottom * 1440
            wrong[start:end] = b"\xff" * (end - start)
            self.assertFalse(meter["visible"](wrong, "bright"), top)

    def test_without_a_source_there_are_no_sensor_instructions(self):
        events = meter["ALLOWED"]
        unavailable = meter["NO_SENSOR"]
        self.assertEqual(len(events), len(unavailable) + 1)
        self.assertNotIn(events[-1], unavailable)
        self.assertEqual(sum(calls for calls, _ in (*unavailable, meter["PAUSE"])), 71)
