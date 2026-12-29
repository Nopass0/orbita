"""Offline checks for nested preference callbacks in Orbita Phone."""
import hashlib
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import Mock, patch
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
try:
    case = runpy.run_path(str(HERE / "qemu-apk-tune.py"))
finally:
    sys.path.pop(0)
trace = case["trace"]


def frame(width, pattern=3):
    data = bytearray(480 * 1040 * 3)
    for y, span in [(459, width), (513, 100), (575, 116)]:
        for row in range(y - 6, y + 6):
            for x in range(span):
                if x in (0, span - 1) or x % (pattern if y == 459 else 3) == 0:
                    data[(row * 480 + 240 - span // 2 + x) * 3 + 1] = 240
    return data


class Tune(unittest.TestCase):
    def test_signed_input_and_both_guest_targets(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as z:
            dex = z.read("classes.dex")
            for name in (b"Landroid/content/SharedPreferences$OnSharedPreferenceChangeListener;",
                         b"registerOnSharedPreferenceChangeListener", b"unregisterOnSharedPreferenceChangeListener",
                         b"onSharedPreferenceChanged", b"putBoolean", b"putString", b"apply"):
                self.assertIn(bytes([len(name)]) + name + b"\x00", dex)
        for arm in (False, True):
            argv = ["tune", "--out", "target/tune"] + (["--arm"] if arm else [])
            check = Mock()
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                case["main"]()
            args = check.call_args
            self.assertEqual((args.args[0].arm, args.args[2]), (arm, apk))
            self.assertEqual(args.kwargs["seed"], "seed-android-tune")
            self.assertEqual(args.kwargs["runner"].keywords, {"arm": arm})

    def test_nested_write_same_value_and_unregistration_have_distinct_traces(self):
        steps = {step[0]: step[-1] for step in case["STEPS"]}
        self.assertEqual(steps["nested"], ((13 + 13 + 12, 13 + 16 + 17),))
        self.assertEqual(steps["unchanged"], ((13, 13),))
        self.assertEqual(steps["stopped"], ((15, 15),))
        self.assertEqual(steps["changed"], ((13 + 13, 13 + 16),))
        self.assertNotEqual(steps["opened"], steps["reopened"])

    def test_stale_label_cannot_count_as_callback_on_reopen(self):
        visible = case["visible"]
        for width, first, label in [(87, "Heard twice", "Same value"),
                                    (104, "Unsubscribed", "Already heard")]:
            before = visible(frame(width), "main", first, {})
            self.assertIsNotNone(before)
            self.assertIsNone(visible(frame(width), "main", label, before))
            self.assertIsNotNone(visible(frame(width, 5), "main", label, before))
        self.assertIsNone(visible(frame(100), "main", "Waiting", {}))
        self.assertIsNone(visible(frame(90), "main", "Theme changed", {}))

    def test_exact_records_and_no_listener_state_on_disk(self):
        record, snapshot = case["record"], case["snapshot"]
        store = b"\x1bdev.orbita.tune_preferences"
        head = (b"ORBPREF\x01\x0fdev.orbita.tune" + bytes.fromhex(case["SHA256"])
                + b"\x02" + store + b"\x08notified\x01\x01" + store + b"\x05theme\x02")
        self.assertEqual(record(b"dark"), head + b"\x04\x00dark")
        self.assertEqual(record(b"light"), head + b"\x05\x00light")
        for stage in ("review", "installed", "opened"):
            self.assertIsNone(snapshot(lambda _: None, stage))
            with self.assertRaises(RuntimeError):
                snapshot(lambda _: record(b"dark"), stage)
        for stage, before, after in (
            ("nested", None, b"dark"), ("stopped", b"dark", b"light"),
            ("changed", b"light", b"dark"),
        ):
            read = Mock(side_effect=[record(before) if before else None, record(after)])
            with patch("time.sleep"):
                result = snapshot(read, stage)
            self.assertEqual(result["sha256"], hashlib.sha256(record(after)).hexdigest())
            self.assertEqual(read.call_count, 2)
        for bad in [None, record(b"light"), record(b"dark") + b"watch", record(b"dark")[:-1],
                    record(b"dark").replace(b"notified", b"observed"), record(b"dark").replace(
                        b"notified\x01\x01", b"notified\x01\x00")]:
            with self.assertRaises(RuntimeError):
                snapshot(lambda _: bad, "unchanged")
        self.assertEqual(snapshot(lambda _: record(b"light"), "reopened")["bytes"], len(head) + 7)


if __name__ == "__main__":
    unittest.main()
