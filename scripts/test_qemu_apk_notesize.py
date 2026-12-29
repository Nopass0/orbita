"""Check the signed Notesize input and the phone evidence contract offline."""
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
    case = runpy.run_path(str(HERE / "qemu-apk-notesize.py"))
finally:
    sys.path.pop(0)
trace = case["trace"]


def frame(width, pattern=3):
    data = bytearray(480 * 1040 * 3)
    for y, span in [(459, width), (513, 66), (575, 100)]:
        for row in range(y - 6, y + 6):
            for x in range(span):
                if x in (0, span - 1) or x % (pattern if y == 459 else 3) == 0:
                    data[(row * 480 + 240 - span // 2 + x) * 3 + 1] = 240
    return data


class Notesize(unittest.TestCase):
    def test_signed_input_and_guest_arguments(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as z:
            dex = z.read("classes.dex")
            for item in (b"Ljava/lang/NumberFormatException;", b"parseInt", b"getString",
                         b"getDefaultSharedPreferences", b"putString", b"apply", b"Size restored"):
                self.assertIn(item, dex)
        for arm in (False, True):
            argv = ["notesize", "--out", "target/notesize"] + (["--arm"] if arm else [])
            check = Mock()
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                case["main"]()
            args = check.call_args
            self.assertEqual((args.args[0].arm, args.args[2]), (arm, apk))
            self.assertEqual(args.kwargs["seed"], "seed-android-notesize")
            self.assertEqual(args.kwargs["runner"].keywords, {"arm": arm})
        launches = [group for _, y, _, _, group in case["STEPS"] if y == 944]
        self.assertEqual(launches, [case["RECOVER"], case["ACCEPT"], case["RECOVER"]])
        self.assertNotEqual(launches[0][0], launches[1][0])

    def test_unchanged_messages_of_overlapping_width_are_rejected(self):
        visible = case["visible"]
        first = visible(frame(101), "main", "Size restored", {})
        self.assertIsNotNone(first)
        for label in ("Size accepted", "Saved invalid"):
            self.assertIsNone(visible(frame(101), "main", label, first))
            self.assertIsNotNone(visible(frame(101, 5), "main", label, first))
        self.assertIsNone(visible(frame(101, 5), "main", "Size restored", first))
        self.assertIsNone(visible(frame(101), "main", "Saved 22", first))
        self.assertIsNotNone(visible(frame(69), "main", "Saved 22", first))
        self.assertIsNotNone(visible(frame(101), "main", "Size restored", first))

    def test_private_text_record_and_exact_previous_write_while_flushing(self):
        record, snapshot = case["record"], case["snapshot"]
        base = (b"ORBPREF\x01\x13dev.orbita.notesize" + bytes.fromhex(case["SHA256"])
                + b"\x01\x1fdev.orbita.notesize_preferences\x04size\x02")
        self.assertEqual(record(b"18"), base + b"\x02\x0018")
        self.assertEqual(record(b"bad"), base + b"\x03\x00bad")
        for stage in ("review", "installed"):
            self.assertIsNone(snapshot(lambda _: None, stage))
            with self.assertRaises(RuntimeError):
                snapshot(lambda _: record(b"18"), stage)
        for stage, before, after in (
            ("opened", None, b"18"), ("saved", b"18", b"22"),
            ("damaged", b"22", b"bad"), ("repaired", b"bad", b"18"),
        ):
            read = Mock(side_effect=[record(before) if before else None, record(after)])
            with patch("time.sleep"):
                observed = snapshot(read, stage)
            self.assertEqual(observed["sha256"], hashlib.sha256(record(after)).hexdigest())
            self.assertEqual(read.call_count, 2)
        for bad in [None, record(b"18"), record(b"bad"), record(b"22") + b"Checked",
                    record(b"22")[:-1], record(b"22").replace(b"size", b"name")]:
            with self.assertRaises(RuntimeError):
                snapshot(lambda _: bad, "accepted")
        self.assertEqual(snapshot(lambda _: record(b"22"), "accepted")["bytes"], len(base) + 4)
        with patch("time.monotonic", side_effect=[0, 46]), self.assertRaises(TimeoutError):
            snapshot(lambda _: record(b"bad"), "repaired")

    def test_private_message_cannot_escape_in_serial(self):
        phone = Mock()
        phone.log.read_text.return_value = "Checked"

        def exercise(*args, snapshot, **kwargs):
            snapshot("review")

        with patch.object(trace, "exercise", exercise), self.assertRaises(RuntimeError):
            case["exercise"](phone, lambda _: None, Mock(), b"", arm=False)


if __name__ == "__main__":
    unittest.main()
