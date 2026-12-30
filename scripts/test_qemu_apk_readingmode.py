"""Host checks for the ReadingMode guest scenario, without launching a guest."""
from contextlib import redirect_stdout
import hashlib
import io
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import Mock, patch
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
try:
    case = runpy.run_path(str(HERE / "qemu-apk-readingmode.py"))
finally:
    sys.path.pop(0)
trace = case["trace"]
OPEN = ((7, 7), (2, 2), (7, 9))
DAY = ((5, 5), (2, 2), (28, 42))
NIGHT = ((5, 5), (2, 2), (28, 43))
CACHED = ((5, 5), (2, 2), (10, 15))
DONE = ((2, 2),)
EVENTS = (OPEN + DAY + DONE + ((13, 15),) + CACHED + DONE
          + OPEN + NIGHT + DONE + ((13, 14),) + OPEN + DAY)


def serial(arm, events):
    lines = (["ARM64 APK EL0 ready SVC=ok kernel=private text=RX slots=RW-NX guard=ok"]
             if arm else ["UEFI entry reached", "android offloaded to AP worker"])
    for pid, (calls, steps) in enumerate(events, 24):
        event = f"code=2288 calls={calls} steps={steps}"
        lines.append("ARM64 APK EL0 " + event if arm else
                     f"native: Android ring3 pid={pid} {event} elapsed_ms=2")
    return "\n".join(lines)


class ReadingModeTests(unittest.TestCase):
    def test_verified_sample_and_guest_options(self):
        apk = case["APK"]
        self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), case["SHA256"])
        with ZipFile(apk) as archive:
            first, second = archive.read("classes.dex"), archive.read("classes2.dex")
            for mod in (first, second):
                for literal in (b"ReadingModeApplication;", b"DisplayOptions;", b"night"):
                    self.assertIn(literal, mod)
            for literal in (b"<clinit>", b"getBoolean", b"getSharedPreferences", b"SDK_INT"):
                self.assertIn(literal, second)
            self.assertIn(b"putBoolean", first)
        for arm in (False, True):
            check = Mock()
            cmd = ["readingmode", "--out", "target/readingmode"] + (["--arm"] if arm else [])
            with patch.dict(trace.release, check=check), patch.object(sys, "argv", cmd):
                case["main"]()
            check.assert_called_once()
            options = check.call_args.kwargs
            self.assertEqual(check.call_args.args[2], apk)
            self.assertEqual(options["runner"].keywords, {"arm": arm})
            self.assertEqual(options["seed"], "seed-android-readingmode")
            self.assertEqual(options["source"], "/home/user/Загрузки/ReadingMode.apk")
            self.assertEqual(options["saved"], "/home/user/Android/dev.orbita.readingmode.apk")

    def test_only_one_initialization_per_process_in_both_targets(self):
        self.assertEqual(tuple(event for step in case["STEPS"] for event in step[-1]), EVENTS)
        for arm in (False, True):
            with redirect_stdout(io.StringIO()):
                records = trace.audit(serial(arm, EVENTS), arm, EVENTS)
                self.assertEqual(tuple(r[1:] for r in records), EVENTS)
                for bad in [EVENTS[1:], OPEN + CACHED + EVENTS[6:],
                            EVENTS[:8] + DAY + EVENTS[11:], EVENTS[:-3] + NIGHT]:
                    with self.assertRaises((RuntimeError, ValueError)):
                        trace.audit(serial(arm, bad), arm, EVENTS)

    def test_same_width_previous_home_screen_is_not_a_save_confirmation(self):
        bits = set(range(200))
        status = "Evening saved"
        result = {status: bits}
        with patch.object(trace, "visible", return_value=result):
            self.assertIsNone(case["visible"](None, "home", status, {case["HOME"]: bits}))
            self.assertEqual(case["visible"](None, "home", status,
                                            {case["HOME"]: set(range(200, 400))}), result)

    def test_private_records_and_delayed_flush(self):
        snapshot, record = case["snapshot"], case["record"]
        self.assertEqual(record(True)[-16:], b"\x07display\x05night\x01\x01")
        self.assertEqual(record(False), record(True)[:-1] + b"\x00")
        self.assertIn(bytes.fromhex(case["SHA256"]), record(True))
        read = Mock(return_value=None)
        for stage in ["review", "installed", "opened", "preview-day", "returned"]:
            self.assertIsNone(snapshot(read, stage))
        for stage, before, wanted in [("saved-evening", None, True), ("saved-day", record(True), False)]:
            read = Mock(side_effect=[before, record(wanted)])
            with patch.object(case["time"], "sleep") as delay:
                actual = snapshot(read, stage)
            delay.assert_called_once()
            self.assertEqual(actual["night"], wanted)
            self.assertEqual(actual["sha256"], hashlib.sha256(record(wanted)).hexdigest())
        for stage, wrong in [("preview-day", record(False)), ("reopened", record(False)),
                             ("saved-day", b"partial"), ("preview-reset", record(True))]:
            with self.assertRaises((RuntimeError, ValueError)):
                snapshot(lambda path: wrong, stage)


if __name__ == "__main__":
    unittest.main()
