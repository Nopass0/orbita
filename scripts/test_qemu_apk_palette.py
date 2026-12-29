"""Host-side checks for the isolated Palette fixture and screen predicates."""
import hashlib
from pathlib import Path
import runpy
import sys
from unittest import TestCase
from unittest.mock import Mock, patch
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
case = runpy.run_path(str(HERE / "qemu-apk-palette.py"))
trace = case["trace"]


def frame(word, prefix=False, swapped=False):
    # In-memory masks only. A genuine scanout must still pass both the
    # native event audit and file checks in trace.exercise.
    data = bytearray(480 * 1040 * 3)
    points = case["reference"](word)
    span = max(x for x, _ in points) + 1
    left = 240 - (span + (65 if prefix else 0)) // 2
    right = left + span - 1 + (65 if prefix else 0)
    rows = {(right - x, 453 + y) for x, y in points}
    if prefix:
        rows.update((left + x, y) for x in range(0, 62, 2) for y in range(453, 466))
    for anchor, height in zip((513, 575), ((12, 17) if swapped else (17, 12))):
        rows.update((x, anchor - 6 + y) for x in range(200, 281, 2) for y in range(height))
    for x, y in rows:
        data[3 * (480 * y + x) + 1] = 235
    return data


class Palette(TestCase):
    def test_signed_input_and_isolated_boot_routes(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as archive:
            dex = archive.read("classes.dex")
            self.assertIn(b"getStringArray", dex)
            self.assertIn(b"Custom", dex)
            self.assertNotIn(b"Dark", dex)
            self.assertNotIn(b"Light", dex)
            for name in (b"Dark", b"Black", b"Light"):
                self.assertIn(name, archive.read("resources.arsc"))
        for arm in (False, True):
            argv = ["palette", "--out", "target/palette"] + (["--arm"] if arm else [])
            check = Mock()
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                case["main"]()
            args = check.call_args
            self.assertEqual((args.args[0].arm, args.args[2]), (arm, apk))
            self.assertEqual(args.kwargs["seed"], "seed-android-palette")
            self.assertEqual(args.kwargs["runner"].keywords, {"arm": arm})

    def test_array_labels_and_independent_copy_suffix(self):
        visible = case["visible"]
        first = visible(frame("Dark"), "main", "Dark", {})
        self.assertIsNotNone(first)
        edited = visible(frame("Dark", prefix=True), "main", "Custom/Dark", first)
        self.assertIsNotNone(edited)
        last = visible(frame("Light"), "main", "Light", edited)
        self.assertIsNotNone(last)
        self.assertIsNone(visible(frame("Dark"), "main", "Light", first))
        self.assertIsNone(visible(frame("Light"), "main", "Dark", {}))
        self.assertIsNone(visible(frame("Light", prefix=True), "main", "Custom/Dark", first))
        self.assertIsNone(visible(frame("Dark", swapped=True), "main", "Dark", {}))

    def test_signed_d8_events_have_distinct_button_traces(self):
        steps = case["STEPS"]
        events = tuple(row for step in steps for row in step[-1])
        self.assertEqual(events, ((2, 2), (14, 18), (26, 28), (9, 11), (26, 28), (9, 11)))
        self.assertEqual([s[1] for s in steps], [944, 513, 575, 513, 575])
