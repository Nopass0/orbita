"""Negative checks on the SDK fixture runner. No Android code or devices run here."""
from contextlib import redirect_stdout
import hashlib
import io
from pathlib import Path
import runpy
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
try:
    import apk_phone_trace as trace
    from test_qemu_apk_members import log
    case = runpy.run_path(str(HERE / "qemu-apk-services.py"))
    meridian = runpy.run_path(str(HERE / "qemu-apk-meridian.py"))
    pending = runpy.run_path(str(HERE / "qemu-apk-pending.py"))
finally:
    sys.path.pop(0)


class ServiceTests(unittest.TestCase):
    def test_pinned_inputs_install_privately_on_either_architecture(self):
        for arch in (False, True):
            for name, digest in case["DIGEST"].items():
                apk = case["ROOT"] / name / (name.capitalize() + ".apk")
                self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), digest)
                args = SimpleNamespace(case=name, arm=arch)
                check = Mock()
                with patch.dict(trace.release, check=check):
                    case["run"](args, name, ())
                self.assertEqual(check.call_args.args[2], apk)
                opts = check.call_args.kwargs
                self.assertEqual(opts["source"], f"/home/user/Загрузки/{apk.name}")
                self.assertEqual(opts["saved"], f"/home/user/Android/dev.orbita.{name}.apk")
                self.assertEqual(opts["seed"], "seed-android-" + name)
                self.assertEqual(opts["runner"].keywords["arm"], arch)

    def test_each_native_trace_rejects_missing_or_replayed_event(self):
        paths = [case[name] for name in ("BALLOT", "STOCK", "NOTICES")]
        paths.extend((pending["STEPS"], meridian["STEPS"]))
        paths.extend(case["tactile"](name)[0]
                     for name in ("haptics", "haptics-fixed", "haptics-absent"))
        for script in paths:
            expected = tuple(e for step in script for e in step[-1])
            for arm in (False, True):
                with redirect_stdout(io.StringIO()):
                    trace.audit(log(arm, expected), arm, expected)
                    for wrong in (expected[1:], expected[:-1], expected + expected[-1:]):
                        with self.assertRaises((RuntimeError, ValueError)):
                            trace.audit(log(arm, wrong), arm, expected)

    def test_signed_inputs_before_interaction(self):
        for script, key in ((pending, "DIGEST"), (meridian, "SHA256")):
            self.assertEqual(hashlib.sha256(script["APK"].read_bytes()).hexdigest(), script[key])

    def test_clock_switch_requires_visibly_different_dates_and_restores_original(self):
        from PIL import Image
        def frame(name):
            path = HERE.parent / f"docs/media/orbita-jan02-70-{name}.webp"
            with Image.open(path) as image:
                return image.convert("RGB").tobytes()

        utc, nepal = meridian["UTC"], meridian["NEPAL"]
        first, second = frame("utc"), frame("nepal")
        check = meridian["visible"]
        observed = check(first, "clock", utc, {})
        self.assertIsNotNone(observed)
        self.assertIsNone(check(first, "clock", nepal, observed))
        self.assertIsNotNone(check(second, "clock", nepal, observed))
        self.assertIsNone(check(second, "clock", utc, observed))
        self.assertIsNotNone(check(first, "clock", utc, observed))

    def test_duplicate_or_stale_cards_fail_even_when_the_rest_of_the_shade_changes(self):
        from PIL import Image
        def frame(name):
            path = HERE.parent / f"docs/media/orbita-jan02-70-notice-{name}.webp"
            with Image.open(path) as image:
                return image.convert("RGB").tobytes()

        gone, before, after = (frame(s) for s in ("cancel", "ready", "collected"))
        valid = dict(denied=gone, posted=before, updated=after, cancel=gone, clear=gone)
        verify = case["verify_history"]
        verify(valid)
        extra = bytearray(after)
        extra[480 * 3 * 290:480 * 3 * 380] = after[480 * 3 * 200:480 * 3 * 290]
        for key, value in [("denied", before), ("updated", before), ("updated", extra),
                           ("cancel", before), ("clear", after), ("posted", gone)]:
            with self.subTest(key=key), self.assertRaises(RuntimeError):
                verify({**valid, key: value})

    def test_motor_requires_the_exact_pulse_and_is_quiet_afterwards(self):
        check = case["check_motor"]
        absent, device = case["tactile"]("haptics-absent")
        self.assertIsNone(device)
        self.assertEqual(absent[1][3], "No vibrator")
        for variable in (True, False):
            pulse = (80, 150 if variable else None)
            motor = SimpleNamespace(active=False, variable=variable, pulses=[pulse], queries=1, cancels=0)
            with redirect_stdout(io.StringIO()):
                check(motor)
            for key, value in (("queries", 0), ("active", True), ("pulses", []),
                               ("pulses", [pulse, pulse]), ("pulses", [(81, 150)])):
                with patch.object(motor, key, value), self.assertRaises(RuntimeError):
                    check(motor)

    def test_approval_must_be_tappable(self):
        frame = bytearray(480 * 1040 * 3)
        visible = case["visible"]
        for start, count, ok in ((873, 62, False), (934, 13, False), (923, 42, True)):
            pixels = frame.copy()
            for row in range(start, start + count):
                i = 3 * (480 * row + 398)
                pixels[i:i + 3] = bytes([35, 98, 229])
            self.assertEqual(visible(pixels, "permission", "Post permission", {}) is not None, ok)


if __name__ == "__main__":
    unittest.main()
