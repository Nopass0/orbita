"""Offline checks for typed boolean records and private logs, with no Android execution."""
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
    case = runpy.run_path(str(HERE / "qemu-apk-logbook.py"))
finally:
    sys.path.pop(0)
trace = case["trace"]


def frame(width, pattern=3):
    data = bytearray(480 * 1040 * 3)
    for y, span in [(459, width), (513, 91), (575, 96)]:
        for row in range(y - 6, y + 6):
            for x in range(span):
                if x in (0, span - 1) or x % (pattern if y == 459 else 3) == 0:
                    data[(row * 480 + 240 - span // 2 + x) * 3 + 1] = 240
    return data


class Logbook(unittest.TestCase):
    def test_source_and_guest_arguments(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as z:
            dex = z.read("classes.dex")
            for item in (b"Landroid/util/Log;", b"Starting a session", b"New note",
                         b"getDefaultSharedPreferences", b"putBoolean", b"getBoolean"):
                self.assertIn(item, dex)
        for arm in (False, True):
            argv = ["logbook", "--out", "target/logbook"] + (["--arm"] if arm else [])
            check = Mock()
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                case["main"]()
            args = check.call_args
            self.assertEqual((args.args[0].arm, args.args[2]), (arm, apk))
            self.assertEqual(args.kwargs["seed"], "seed-android-logbook")
            self.assertEqual(args.kwargs["runner"].keywords, {"arm": arm})

    def test_status_requires_a_different_result_when_width_is_equal(self):
        visible = case["visible"]
        saved = visible(frame(85), "main", "Note saved", {})
        self.assertIsNotNone(saved)
        self.assertIsNone(visible(frame(85), "main", "Note found", saved))
        self.assertIsNotNone(visible(frame(85, 5), "main", "Note found", saved))
        self.assertIsNone(visible(frame(103), "main", "Note saved", {}))
        self.assertIsNone(visible(frame(96), "main", "Ready to write", {}))

    def test_exact_boolean_and_pending_flush(self):
        record, snapshot = case["record"], case["snapshot"]
        key = b"dev.orbita.logbook"
        store = key + b"_preferences"
        base = (b"ORBPREF\x01" + bytes([len(key)]) + key + bytes.fromhex(case["SHA256"])
                + bytes([1, len(store)]) + store + b"\x07written\x01")
        for flag in (False, True):
            self.assertEqual(record(flag), base + bytes([flag]))
        for bad in (record(False), record(True) + b"New note", base + b"\x02", None):
            with self.assertRaises(RuntimeError):
                snapshot(lambda _: bad, "found")
        with patch("time.sleep"):
            read = Mock(side_effect=[record(True), record(False)])
            self.assertEqual(snapshot(read, "new-session")["bytes"], len(base) + 1)
            self.assertEqual(read.call_count, 2)
        self.assertEqual(len([s for s in case["STEPS"] if s[1] == 944]), 2)

    def test_app_debug_content_must_not_escape_in_serial(self):
        phone = Mock()
        for value in ("Starting a session", "New note"):
            phone.log.read_text.return_value = value
            def exercise(*args, snapshot, **kwargs):
                snapshot("review")
            with patch.object(trace, "exercise", exercise), self.assertRaises(RuntimeError):
                case["exercise"](phone, lambda _: None, Mock(), b"", arm=False)


if __name__ == "__main__":
    unittest.main()
